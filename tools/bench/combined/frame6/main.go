// frame6: the frame of a run by the port-conditions line's interval frames (every frame counted,
// one line every five seconds), against the driver's background line, in film seconds.
//
//	go run . -log run.log [-close 2026-11-29T05:42:02Z] [-quiet 10]
//
// Film second 0 is the line "port conditions: the world began". The mean frame time of an
// interval is the wall time between two port lines over the frames presented between them
// (interval_frames of the later line). An interval is quiet when every driver background line
// inside it (plus the nearest one before) is at most -quiet ms of CPU a frame. Stretch medians
// are taken over quiet intervals that end before -close (the harness's WM_CLOSE: later frames
// are measured while the window closes). One pass over the log, streaming.
package main

import (
	"bufio"
	"flag"
	"fmt"
	"os"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"
)

var (
	ansi     = regexp.MustCompile(`\x1b\[[0-9;]*m`)
	stamp    = regexp.MustCompile(`^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z`)
	portRe   = regexp.MustCompile(`port conditions: world=(\d) frames=(\d+) since_world_s=([\d.]+) interval_frames=(\d+)`)
	driverRe = regexp.MustCompile(`driver background threads: (\d+) threads, ([\d.]+) ms CPU per frame`)
	frameRe  = regexp.MustCompile(`([\d.]+) fps, ([\d.]+) ms/frame .*?, (\d+) draws/frame, dropped (\d+) without a host pipeline \((\d+) being made\)`)
)

type port struct {
	t      time.Time
	world  bool
	frames int
	inter  int
}

type point struct {
	t time.Time
	v float64
}

type interval struct {
	from, to float64 // film s
	frames   int
	ms       float64
	driver   float64 // worst driver line in it (or the nearest before); -1 unknown
	closed   bool    // ends after the close
}

func main() {
	path := flag.String("log", "", "run.log")
	closeAt := flag.String("close", "", "the harness's WM_CLOSE, RFC3339 UTC (optional)")
	quiet := flag.Float64("quiet", 10, "driver ms a frame at most for a quiet interval")
	flag.Parse()
	f, err := os.Open(*path)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	defer f.Close()
	var closeT time.Time
	if *closeAt != "" {
		if closeT, err = time.Parse(time.RFC3339, *closeAt); err != nil {
			fmt.Fprintln(os.Stderr, "-close:", err)
			os.Exit(2)
		}
	}
	var ports []port
	var drivers, oldFrames []point
	var world time.Time
	beingMade := 0
	r := bufio.NewReaderSize(f, 1<<20)
	for {
		s, err := r.ReadString('\n')
		if len(s) > 0 && (strings.Contains(s, "port conditions") || strings.Contains(s, "driver background") || strings.Contains(s, " fps, ")) {
			s = ansi.ReplaceAllString(s, "")
			m := stamp.FindStringSubmatch(s)
			if m != nil {
				t, perr := time.Parse("2006-01-02T15:04:05.999999999", m[1])
				if perr == nil {
					if strings.Contains(s, "port conditions: the world began") && world.IsZero() {
						world = t
					} else if p := portRe.FindStringSubmatch(s); p != nil {
						fr, _ := strconv.Atoi(p[2])
						in, _ := strconv.Atoi(p[4])
						ports = append(ports, port{t: t, world: p[1] == "1", frames: fr, inter: in})
					} else if d := driverRe.FindStringSubmatch(s); d != nil {
						v, _ := strconv.ParseFloat(d[2], 64)
						drivers = append(drivers, point{t, v})
					} else if fm := frameRe.FindStringSubmatch(s); fm != nil {
						v, _ := strconv.ParseFloat(fm[2], 64)
						oldFrames = append(oldFrames, point{t, v})
						if n, _ := strconv.Atoi(fm[5]); n > 0 {
							beingMade++
						}
					}
				}
			}
		}
		if err != nil {
			break
		}
	}
	if world.IsZero() {
		fmt.Println("no world line: nothing to say")
		return
	}
	film := func(t time.Time) float64 { return t.Sub(world).Seconds() }
	fmt.Printf("world began %s UTC; %d port lines, %d driver lines, %d old frame lines (%d with draws being made)\n",
		world.Format("15:04:05.000"), len(ports), len(drivers), len(oldFrames), beingMade)
	if !closeT.IsZero() {
		fmt.Printf("harness close at film %.1f s\n", film(closeT))
	}
	var ivs []interval
	for i := 1; i < len(ports); i++ {
		a, b := ports[i-1], ports[i]
		if !a.world || b.inter == 0 {
			continue
		}
		iv := interval{from: film(a.t), to: film(b.t), frames: b.inter, driver: -1}
		iv.ms = b.t.Sub(a.t).Seconds() * 1000 / float64(b.inter)
		for j, d := range drivers {
			if d.t.After(a.t) && !d.t.After(b.t) || (!d.t.After(a.t) && (j+1 == len(drivers) || drivers[j+1].t.After(a.t))) {
				if d.v > iv.driver {
					iv.driver = d.v
				}
			}
		}
		iv.closed = !closeT.IsZero() && b.t.After(closeT)
		ivs = append(ivs, iv)
	}
	fmt.Println("\nfilm s       frames  mean ms  driver  ")
	for _, iv := range ivs {
		tag := ""
		if iv.driver > *quiet {
			tag = " busy"
		}
		if iv.closed {
			tag += " after-close"
		}
		fmt.Printf("%6.1f-%6.1f %6d %8.1f %7.1f%s\n", iv.from, iv.to, iv.frames, iv.ms, iv.driver, tag)
	}
	fmt.Println("\nstretch      quiet intervals  frames  median ms  mean ms (frame-weighted)  busy  after-close")
	for _, st := range [][2]float64{{21, 113}, {113, 155}, {178, 211}, {155, 190}} {
		var ms []float64
		frames, busy, after := 0, 0, 0
		var sum float64
		for _, iv := range ivs {
			if iv.from < st[0] || iv.to > st[1] {
				continue
			}
			if iv.closed {
				after++
				continue
			}
			if iv.driver < 0 || iv.driver > *quiet {
				busy++
				continue
			}
			ms = append(ms, iv.ms)
			frames += iv.frames
			sum += iv.ms * float64(iv.frames)
		}
		med, mean := 0.0, 0.0
		if len(ms) > 0 {
			sort.Float64s(ms)
			med = ms[len(ms)/2]
			if len(ms)%2 == 0 {
				med = (ms[len(ms)/2-1] + ms[len(ms)/2]) / 2
			}
			mean = sum / float64(frames)
		}
		fmt.Printf("%3.0f-%3.0f s    %15d  %6d  %9.1f  %24.1f  %4d  %11d\n", st[0], st[1], len(ms), frames, med, mean, busy, after)
	}
}
