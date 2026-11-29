// portline: what a run's log says of the port's conditions (plan.md section
// P): for each figure of the "port conditions:" line its per-frame mean over
// the film, what it counts and what it cannot see, and for each condition
// zero, not zero or not known; then the frame time by interval and by stretch.
//
//	go run . -log run.log [-close 2026-11-29T05:44:19.19Z] [-old]
//
// The log is read once, streaming. The film ends at the harness's close
// request: the port line "at the close request" (builds that print it, on the
// window's WM_CLOSE), else -close (the harness's own time: result.json's
// meta.close_posted_utc, or for older runs the time world-window.png was
// written, a moment before the close was posted). Lines after it are left out:
// the harness waits up to 45 s for the title, which draws on meanwhile.
//
// The end figure is the last port line of the world at or before the close:
// total since the world began / frames since then. Figures whose rule is
// zero over the run (RunRule) are judged by their totals since the start.
// Frame times come from the lines' interval frames and time stamps, each
// interval with the driver's background line beside it (busy: 1 ms or more a
// frame). A log without port lines (builds before the line) is read from the
// old per-second lines as far as they say the figures (-old forces that).
package main

import (
	"bufio"
	"flag"
	"fmt"
	"os"
	"sort"
	"strings"
	"time"
)

func main() {
	path := flag.String("log", "", "a run's run.log")
	old := flag.Bool("old", false, "read the old lines even if port lines are there")
	closeAt := flag.String("close", "", "when the harness posted the close (RFC 3339, UTC), if the log does not say it")
	flag.Parse()
	if *path == "" {
		fmt.Fprintln(os.Stderr, "need -log")
		os.Exit(2)
	}
	var cut time.Time
	if *closeAt != "" {
		t, err := time.Parse(time.RFC3339Nano, *closeAt)
		if err != nil {
			fmt.Fprintln(os.Stderr, "-close:", err)
			os.Exit(2)
		}
		cut = t
	}
	f, err := os.Open(*path)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	defer f.Close()
	r := Read(bufio.NewReaderSize(f, 1<<20), cut)
	if r.Err != nil {
		fmt.Fprintln(os.Stderr, r.Err)
		os.Exit(1)
	}
	if r.Last != nil && !*old {
		printNew(r)
		printFrames(r)
	} else {
		printOld(r)
	}
}

// Driver is one driver background line.
type Driver struct {
	At time.Time
	Ms float64
}

// Result is what one pass over a log found.
type Result struct {
	Lines    int
	Last     *Line
	Port     []Line
	Drivers  []Driver
	PortSeen int
	World    bool
	// The close: when, and how it was known ("" if not).
	Close   time.Time
	CloseBy string
	Dropped int
	OldSum  map[string]float64
	OldN    map[string]int
	Err     error
}

// Read streams a log once. `cut` (zero: none) is the close if the log does
// not say it.
func Read(in *bufio.Reader, cut time.Time) Result {
	r := Result{OldSum: map[string]float64{}, OldN: map[string]int{}}
	if !cut.IsZero() {
		r.Close, r.CloseBy = cut, "-close"
	}
	worldLine := false
	closed := false
	for {
		s, err := in.ReadString('\n')
		if len(s) > 0 {
			r.Lines++
			s = Clean(s)
			at, stamped := Stamp(s)
			// (At or after the close: left out.)
			if !closed && stamped && !r.Close.IsZero() && !at.Before(r.Close) {
				closed = true
			}
			if closed {
				r.Dropped++
			} else if l, ok := ParseLine(s); ok {
				r.PortSeen++
				r.Port = append(r.Port, l)
				if l.World || r.Last == nil || !r.Last.World {
					lc := l
					r.Last = &lc
				}
				if l.When == "at_the_close_request" {
					// The log says it: the film ends with this line.
					r.Close, r.CloseBy = l.At, "the line at the close request"
					closed = true
				}
			} else if ms, ok := DriverMs(s); ok && stamped {
				r.Drivers = append(r.Drivers, Driver{at, ms})
			} else if strings.Contains(s, "the first frame of 500 draws or more") {
				if !worldLine {
					// From here on only: what came before was not the film.
					r.OldSum, r.OldN = map[string]float64{}, map[string]int{}
					worldLine = true
					r.World = true
				}
			} else if m := ParseOld(s); m != nil {
				for k, v := range m {
					r.OldSum[k] += v
					r.OldN[k]++
				}
			}
		}
		if err != nil {
			if err.Error() != "EOF" {
				r.Err = err
			}
			return r
		}
	}
}

func printNew(r Result) {
	l := r.Last
	how := "not known: every line read (pass -close)"
	if r.CloseBy != "" {
		how = fmt.Sprintf("%s by %s, %d lines after it left out", r.Close.Format(time.RFC3339Nano), r.CloseBy, r.Dropped)
	}
	fmt.Printf("port lines: %d; the close: %s\nthe end figure: world=%v, %d frames over %.1f s since the world began (when=%s)\n\n", r.PortSeen, how, l.World, l.Frames, l.Since, l.When)
	frames := float64(l.Frames)
	if frames == 0 {
		frames = 1
	}
	v := func(n string) float64 {
		if IsRunRule(n) {
			if s, ok := l.Start[n]; ok {
				return float64(s)
			}
		}
		return float64(l.Total[n]) / frames
	}
	has := func(n string) bool { _, ok := l.Total[n]; return ok }
	printFigs(func(n string) float64 { return float64(l.Total[n]) / frames }, has, "total since the world / frames")
	fmt.Println("\nzero over the run (totals since the start, which the verdicts use):")
	for _, n := range RunRule {
		if s, ok := l.Start[n]; ok {
			fmt.Printf("  %-22s %d since the start, %d since the world\n", n, s, l.Total[n])
		} else {
			fmt.Printf("  %-22s since the start not in the log (an older line: judged since the world)\n", n)
		}
	}
	printVerdicts(Judge(v, has))
}

// Interval is the time between two port lines.
type Interval struct {
	From, To  float64 // seconds of the film at its start and end
	Seconds   float64
	Frames    uint64
	Driver    float64
	HasDriver bool
}

// Intervals are the port lines' intervals inside the world, in order, each
// with the last driver background line at or before its end (within 6 s).
func Intervals(port []Line, drivers []Driver) []Interval {
	var out []Interval
	d := 0
	for i := 1; i < len(port); i++ {
		a, b := port[i-1], port[i]
		if !a.World || !b.World || !a.HasAt || !b.HasAt || b.IntervalFrame == 0 {
			continue
		}
		iv := Interval{From: a.Since, To: b.Since, Seconds: b.At.Sub(a.At).Seconds(), Frames: b.IntervalFrame}
		for d+1 < len(drivers) && !drivers[d+1].At.After(b.At) {
			d++
		}
		if d < len(drivers) && !drivers[d].At.After(b.At) && b.At.Sub(drivers[d].At) <= 6*time.Second {
			iv.Driver, iv.HasDriver = drivers[d].Ms, true
		}
		out = append(out, iv)
	}
	return out
}

// Busy is the driver's background time a frame from which an interval is
// marked busy.
const Busy = 1.0

// Stretch is the frame time over the intervals that lie wholly in [from,
// to): all of them, and those not busy.
func Stretch(ivs []Interval, from, to float64) (ms float64, n int, quietMs float64, quiet int) {
	var s, f, qs, qf float64
	for _, iv := range ivs {
		if iv.From < from || iv.To > to {
			continue
		}
		s += iv.Seconds
		f += float64(iv.Frames)
		n++
		if !(iv.HasDriver && iv.Driver >= Busy) {
			qs += iv.Seconds
			qf += float64(iv.Frames)
			quiet++
		}
	}
	if f > 0 {
		ms = s * 1000 / f
	}
	if qf > 0 {
		quietMs = qs * 1000 / qf
	}
	return
}

func printFrames(r Result) {
	ivs := Intervals(r.Port, r.Drivers)
	if len(ivs) == 0 {
		return
	}
	fmt.Println("\nframe time by interval (film seconds; driver background ms CPU a frame, * busy):")
	for _, iv := range ivs {
		drv := "      -"
		if iv.HasDriver {
			mark := " "
			if iv.Driver >= Busy {
				mark = "*"
			}
			drv = fmt.Sprintf("%6.1f%s", iv.Driver, mark)
		}
		fmt.Printf("  %6.1f-%6.1f s  %4d frames  %6.1f ms  %s\n", iv.From, iv.To, iv.Frames, iv.Seconds*1000/float64(iv.Frames), drv)
	}
	end := ivs[len(ivs)-1].To + 1
	fmt.Println("\nframe time by stretch (intervals wholly inside; quiet: without busy ones):")
	for _, st := range [][2]float64{{21, 113}, {113, 155}, {178, end}} {
		ms, n, q, nq := Stretch(ivs, st[0], st[1])
		to := fmt.Sprintf("%.0f", st[1])
		if st[1] == end {
			to = "the close"
		}
		fmt.Printf("  %3.0f to %-9s %6.1f ms over %d intervals; quiet %6.1f ms over %d\n", st[0], to, ms, n, q, nq)
	}
}

func printOld(r Result) {
	if r.World {
		fmt.Printf("old lines (no port line): from the world's first frame on, %d log lines\n\n", r.Lines)
	} else {
		fmt.Printf("old lines (no port line), no world line: every line, %d log lines\n\n", r.Lines)
	}
	v := func(n string) float64 {
		if r.OldN[n] == 0 {
			return 0
		}
		return r.OldSum[n] / float64(r.OldN[n])
	}
	has := func(n string) bool { return r.OldN[n] > 0 }
	printFigs(v, has, "mean of the lines' per-frame values")
	if has("old_refresh_range_bytes") {
		fmt.Printf("\n  (old copystat) bytes of refresh ranges a frame (their length, not what was copied): %.0f\n", v("old_refresh_range_bytes"))
	}
	if has("other_region_kib_walked") {
		fmt.Printf("\n  (old account) KiB the write watch walked a frame in askings starting in the region 'other': %.0f (%d lines)\n", v("other_region_kib_walked"), r.OldN["other_region_kib_walked"])
	}
	printVerdicts(Judge(v, has))
}

func printFigs(v func(string) float64, has func(string) bool, how string) {
	fmt.Printf("per frame (%s):\n", how)
	for _, f := range Figs {
		val := "not in the log"
		if has(f.Name) {
			val = fmt.Sprintf("%.2f", v(f.Name))
		}
		blind := ""
		if f.Blind != "" {
			blind = "; cannot see: " + f.Blind
		}
		fmt.Printf("  %s %-22s %14s  %s%s\n", f.Cond, f.Name, val, f.Counts, blind)
	}
}

func printVerdicts(vs []Verdict) {
	fmt.Println("\nconditions:")
	for _, x := range vs {
		why := ""
		if len(x.Why) > 0 {
			w := append([]string(nil), x.Why...)
			sort.Strings(w)
			why = " (" + strings.Join(w, ", ") + ")"
		}
		fmt.Printf("  %-30s %s%s\n", x.Cond, x.State, why)
	}
}
