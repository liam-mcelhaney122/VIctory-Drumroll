// portline: what a run's log says of the port's conditions (plan.md section
// P): for each figure of the "port conditions:" line its per-frame mean over
// the film, what it counts and what it cannot see, and for each condition
// zero, not zero or not known.
//
//	go run . -log run.log [-old] [-close 2026-11-29T05:44:28Z]
//
// With -close (the harness's WM_CLOSE, RFC3339 UTC), port lines stamped at or
// after it are left out: the end figure is the last line before the close, so
// frames the title drew while its window closed are not in the means.
//
// The log is read once, streaming. With port lines, the last one of the
// world is the end figure (a bench run's close never reaches the end of a
// run, so its last five-second line is it): total since the world began /
// frames since then. A log without them (builds before the line) is read
// from the old per-second lines as far as they say the figures (-old forces
// that): the unweighted mean of their per-frame values from the world's
// first frame on (the line "the first frame of 500 draws or more", when the
// run printed it; else every line). Figures no old line says are "not in the
// log".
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

// CloseAt is -close: port lines stamped at or after it are left out (zero: none).
var CloseAt time.Time

// Stamp is the time a log line begins with (RFC3339, as tracing writes it).
func Stamp(s string) (time.Time, bool) {
	f, _, _ := strings.Cut(strings.TrimSpace(s), " ")
	t, err := time.Parse(time.RFC3339Nano, f)
	return t, err == nil
}

func main() {
	path := flag.String("log", "", "a run's run.log")
	old := flag.Bool("old", false, "read the old lines even if port lines are there")
	closeAt := flag.String("close", "", "the harness's WM_CLOSE, RFC3339 UTC: port lines from it on are left out")
	flag.Parse()
	if *closeAt != "" {
		t, err := time.Parse(time.RFC3339Nano, *closeAt)
		if err != nil {
			fmt.Fprintln(os.Stderr, "-close:", err)
			os.Exit(2)
		}
		CloseAt = t
	}
	if *path == "" {
		fmt.Fprintln(os.Stderr, "need -log")
		os.Exit(2)
	}
	f, err := os.Open(*path)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	defer f.Close()
	r := Read(bufio.NewReaderSize(f, 1<<20))
	if r.Err != nil {
		fmt.Fprintln(os.Stderr, r.Err)
		os.Exit(1)
	}
	if r.Last != nil && !*old {
		printNew(r)
	} else {
		printOld(r)
	}
}

// Result is what one pass over a log found.
type Result struct {
	Lines    int
	Last     *Line
	PortSeen int
	// Port lines left out by -close.
	AfterClose int
	World      bool
	OldSum     map[string]float64
	OldN       map[string]int
	Err        error
}

// Read streams a log once.
func Read(in *bufio.Reader) Result {
	r := Result{OldSum: map[string]float64{}, OldN: map[string]int{}}
	worldLine := false
	for {
		s, err := in.ReadString('\n')
		if len(s) > 0 {
			r.Lines++
			s = Clean(s)
			if l, ok := ParseLine(s); ok {
				if t, stamped := Stamp(s); !CloseAt.IsZero() && (!stamped || !t.Before(CloseAt)) {
					r.AfterClose++
					continue
				}
				r.PortSeen++
				// The world's last line wins; one at the run's end wins over all.
				if r.Last == nil || l.World || !r.Last.World {
					if !(r.Last != nil && r.Last.When == "at_the_run's_end" && l.When != "at_the_run's_end") {
						lc := l
						r.Last = &lc
					}
				}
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
	fmt.Printf("port lines: %d; the end figure: world=%v, %d frames over %.1f s since the world began (when=%s)\n", r.PortSeen, l.World, l.Frames, l.Since, l.When)
	if !CloseAt.IsZero() {
		fmt.Printf("(-close %s: %d port lines at or after it left out)\n", CloseAt.Format(time.RFC3339), r.AfterClose)
	}
	fmt.Println()
	frames := float64(l.Frames)
	if frames == 0 {
		frames = 1
	}
	v := func(n string) float64 { return float64(l.Total[n]) / frames }
	has := func(n string) bool { _, ok := l.Total[n]; return ok }
	printFigs(v, has, "total/frames")
	printVerdicts(Judge(v, has))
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
