// streamlag: per stretch of world time, what a run's streaming log
// (VICTORY_DSTORAGE_LOG) says of the title's requests: how many finished,
// their bytes, the time from the title's submit to completion (median, 95th
// percentile, worst), the wait for a worker, the time from enqueue to the
// title's submit (the title's own mapping of the batch lies there), the
// requests outstanding, status entries written to seen by the title, the
// title's mapping calls, ranges asked again, and the frame lines' draws.
//
//	go run . -log dstorage.log -run run.log [-shift s] [-bin s] [-from s] [-to s]
//
// World second 0 is the run log's first frame line with 500 draws or more,
// plus -shift (the earlier tables' alignment to run 24's film). Counts and
// times only: nothing of the title's data is read.
package main

import (
	"bufio"
	"flag"
	"fmt"
	"math"
	"os"
	"sort"
	"strings"
)

func main() {
	logPath := flag.String("log", "", "streaming log (VICTORY_DSTORAGE_LOG)")
	runPath := flag.String("run", "", "the run's run.log (frame lines)")
	shift := flag.Float64("shift", 0, "seconds added to world time (alignment)")
	bin := flag.Float64("bin", 5, "seconds a row")
	from := flag.Float64("from", -60, "first world second")
	to := flag.Float64("to", 260, "last world second")
	flag.Parse()
	if *logPath == "" || *runPath == "" {
		fmt.Fprintln(os.Stderr, "need -log and -run")
		os.Exit(2)
	}
	frames := readFrames(*runPath)
	zero := WorldZero(frames)
	if zero < 0 {
		fmt.Fprintln(os.Stderr, "no frame line of 500 draws in the run log")
		os.Exit(1)
	}
	zero -= int64(*shift * 1000)
	world := func(ms int64) float64 { return float64(ms-zero) / 1000 }
	nb := int(math.Ceil((*to - *from) / *bin))
	idx := func(ms int64) int {
		w := world(ms)
		if w < *from || w >= *to {
			return -1
		}
		return int((w - *from) / *bin)
	}

	type acc struct {
		n, failed, repeats  int
		dst, src            uint64
		lat, wait, run, enq []float64
		seen                []float64
		mapMs, mapWait      uint64
		mapLongest          uint64
		mapPages            uint64
		draws               []float64
		// T lines of the row's requests: wall, cycles, read, inflate, BCPack, destination (ns)
		tn                int
		tWall, tCycles    uint64
		tRead, tInfl, tBc uint64
	}
	rows := make([]acc, nb)
	var reqs []Request
	asked := map[RangeKey]struct{}{}

	f, err := os.Open(*logPath)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 1<<20), 1<<20)
	bad := 0
	lastRow := -1
	for sc.Scan() {
		line := sc.Text()
		if line == "" {
			continue
		}
		switch line[0] {
		case 'R':
			r, err := ParseR(line)
			if err != nil {
				bad++
				continue
			}
			key := RangeKey{r.File, r.Offset, r.Dst}
			_, again := asked[key]
			asked[key] = struct{}{}
			reqs = append(reqs, Request{Sub: r.Sub, Done: r.Done})
			k := idx(r.Done)
			lastRow = k
			if k < 0 {
				continue
			}
			a := &rows[k]
			a.n++
			if r.Failed {
				a.failed++
			}
			if again {
				a.repeats++
			}
			a.dst += uint64(r.Dst)
			a.src += uint64(r.Src)
			a.lat = append(a.lat, float64(r.Done-r.Sub))
			a.wait = append(a.wait, float64(r.Start-r.Sub))
			a.run = append(a.run, float64(r.Done-r.Start))
			a.enq = append(a.enq, float64(r.Sub-r.Enq))
		case 'T':
			st, err := ParseT(line)
			if err != nil {
				bad++
				continue
			}
			if lastRow >= 0 {
				a := &rows[lastRow]
				a.tn++
				a.tWall += st.WallNs
				a.tCycles += st.Cycles
				a.tRead += st.Read
				a.tInfl += st.Inflate
				a.tBc += st.Bcpack
			}
			lastRow = -1
		case 'P':
			p, err := ParseP(line)
			if err != nil {
				bad++
				continue
			}
			if k := idx(p.Seen); k >= 0 {
				rows[k].seen = append(rows[k].seen, float64(p.Seen-p.Written))
			}
		case 'M':
			m, err := ParseM(line)
			if err != nil {
				bad++
				continue
			}
			if k := idx(m.At); k >= 0 {
				a := &rows[k]
				a.mapMs += m.Ms
				a.mapWait += m.WaitedMs
				a.mapPages += m.Pages
				if m.LongestMs > a.mapLongest {
					a.mapLongest = m.LongestMs
				}
			}
		}
	}
	f.Close()
	for _, fr := range frames {
		if k := idx(fr.At); k >= 0 {
			rows[k].draws = append(rows[k].draws, fr.Draws)
		}
	}
	ends := make([]int64, nb)
	for k := range ends {
		ends[k] = zero + int64((*from+float64(k+1)**bin)*1000)
	}
	out := Outstanding(reqs, ends)

	fmt.Printf("# %s; world 0 at unix ms %d (shift %.2f s); %d requests; %d lines not read\n", *logPath, zero, *shift, len(reqs), bad)
	fmt.Println("# lat = submit to done, wait = submit to a worker's start, run = start to done, enq = enqueue to the title's submit, seen = status written to the title's first look: ms (p50/p95/max); out = requests submitted and not done at the row's end; map = the title's mapping calls in the row: ms, ms waiting for the lock, longest call ms, pages")
	fmt.Println("# worker s = wall seconds of the row's requests on their workers: in all / reading / inflating / unpacking BCPack / the rest (destination, page writes, notices); cyc/ns = cycle count over wall time (time-stamp counter cycles: a worker that ran through its whole request shows the counter's rate; less: it was off the processor inside the request)")
	fmt.Println("world\tdraws\treqs\trepeat\tfail\tMBout\tMBin\tlat p50/p95/max\twait p50/p95/max\trun p95/max\tenq p50/p95/max\tseen p95/max\tout\tmap ms/wait/longest/pages\tworker s all/read/inflate/bcpack/rest\tcyc/ns")
	q3 := func(xs []float64) string {
		a, b, c := Quantiles(xs)
		if math.IsNaN(a) {
			return "-"
		}
		return fmt.Sprintf("%.0f/%.0f/%.0f", a, b, c)
	}
	q2 := func(xs []float64) string {
		_, b, c := Quantiles(xs)
		if math.IsNaN(b) {
			return "-"
		}
		return fmt.Sprintf("%.0f/%.0f", b, c)
	}
	for k := range rows {
		a := &rows[k]
		draws := "-"
		if len(a.draws) > 0 {
			sort.Float64s(a.draws)
			parts := make([]string, len(a.draws))
			for i, d := range a.draws {
				parts[i] = fmt.Sprintf("%.0f", d)
			}
			draws = strings.Join(parts, ",")
		}
		cyc := "-"
		if a.tWall > 0 {
			cyc = fmt.Sprintf("%.2f", float64(a.tCycles)/float64(a.tWall))
		}
		steps := a.tRead + a.tInfl + a.tBc
		rest := uint64(0)
		if a.tWall > steps {
			rest = a.tWall - steps
		}
		fmt.Printf("%.0f\t%s\t%d\t%d\t%d\t%.1f\t%.1f\t%s\t%s\t%s\t%s\t%s\t%d\t%d/%d/%d/%d\t%.1f/%.1f/%.1f/%.1f/%.1f\t%s\n",
			*from+float64(k)**bin, draws, a.n, a.repeats, a.failed, float64(a.dst)/1e6, float64(a.src)/1e6,
			q3(a.lat), q3(a.wait), q2(a.run), q3(a.enq), q2(a.seen), out[k], a.mapMs, a.mapWait, a.mapLongest, a.mapPages,
			float64(a.tWall)/1e9, float64(a.tRead)/1e9, float64(a.tInfl)/1e9, float64(a.tBc)/1e9, float64(rest)/1e9, cyc)
	}
}

func readFrames(path string) []Frame {
	f, err := os.Open(path)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	defer f.Close()
	var frames []Frame
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 1<<20), 8<<20)
	for sc.Scan() {
		line := sc.Text()
		if !strings.Contains(line, "draws/frame") {
			continue
		}
		if fr, ok := ParseFrame(line); ok {
			frames = append(frames, fr)
		}
	}
	return frames
}
