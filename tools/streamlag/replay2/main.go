// replay2: what the drive's slow tail depends on, without the title: queue
// depth, read size and order, the buffered or unbuffered path, the file.
//
//	go run ./replay2 -log dstorage.log -game <game folder> -other <large file> [-from ms -to ms]
//
// Every phase reads back to back (closed loop) with its number of reads in
// flight, for its seconds, from its own ninth of every file's offsets (the
// phases never read the same bytes; the share of reads under 50 us says what
// the file cache answered). Kinds:
//
//	small   the stretch's request sizes at random offsets (buffered, as our workers)
//	seqN    N-byte pieces one after the other from a random start, 64 MiB a run
//	title   the stretch's batches as the title asked them, each batch moved
//	        by one random amount (its gaps and order kept)
//	merged  the same batches with a batch's ranges of one file joined when the
//	        gap between them is at most -near bytes
//	direct  as small, unbuffered (FILE_FLAG_NO_BUFFERING), 4 KiB aligned
//	other   as small, in -other (one file outside the game's folder)
//	plan    the read commands of -plan (written by the emulator's own joining
//	        code, dstorage_merge.rs plan_a_streaming_log), each batch moved
//	        as in title
//	alone   the same for -alone (the same batches, every request alone)
//
// title, merged, plan and alone read their list once and stop (before
// 2026-11-28 they went round again, from the file cache); the phase line
// "# ... first pass" gives the time it took.
//
// Per second: reads, MB/s, read time p50/p95/max, share over 50 and 100 ms,
// share under 50 us, the disks' counters. Per phase: the most slow reads
// (over 100 ms) in flight at once and the share of time one was. Nothing of
// what is read is kept or written.
package main

import (
	"bufio"
	"flag"
	"fmt"
	"math"
	"math/rand"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"
	"unsafe"
)

type rng struct {
	file string
	off  int64
	size int
}

type stat struct {
	n, fast, over50, over100 int
	bytes                    int64
	us                       []float64
}

type slow struct{ a, b time.Time }

var (
	mu     sync.Mutex
	cur    = &stat{}
	slows  []slow
	bands  = 9
	sizeOf = map[string]int64{}
)

func band(file string, k int) (int64, int64) {
	s := sizeOf[file]
	return s * int64(k) / int64(bands), s * int64(k+1) / int64(bands)
}

func main() {
	logPath := flag.String("log", "", "streaming log")
	game := flag.String("game", "", "game folder")
	other := flag.String("other", "", "a large file outside the game's folder")
	from := flag.Int64("from", 0, "first R line done time, Unix ms")
	to := flag.Int64("to", math.MaxInt64, "last, Unix ms")
	near := flag.Int64("near", 64<<10, "merged: join ranges whose gap is at most this")
	planPath := flag.String("plan", "", "plan: read commands, path<TAB>offset<TAB>bytes<TAB>batch<TAB>requests")
	alonePath := flag.String("alone", "", "alone: as -plan")
	phases := flag.String("phases", "small:1:60,small:6:60,small:32:60,seq1048576:6:60,seq4194304:6:60,title:6:60,merged:6:60,direct:6:60,other:6:60", "kind:depth:seconds,...")
	flag.Parse()

	reqs, batches := readLog(*logPath, *game, *from, *to)
	for _, r := range reqs {
		if _, ok := sizeOf[r.file]; !ok {
			st, err := os.Stat(r.file)
			if err != nil {
				fail(err.Error())
			}
			sizeOf[r.file] = st.Size()
		}
	}
	if *other != "" {
		st, err := os.Stat(*other)
		if err != nil {
			fail(err.Error())
		}
		sizeOf[*other] = st.Size()
	}
	var big []string
	for f, s := range sizeOf {
		if s > 1<<30 && f != *other {
			big = append(big, f)
		}
	}
	sort.Strings(big)
	planBatches := readPlan(*planPath, *game)
	aloneBatches := readPlan(*alonePath, *game)
	for _, bs := range [][][]rng{planBatches, aloneBatches} {
		for _, b := range bs {
			for _, r := range b {
				if _, ok := sizeOf[r.file]; !ok {
					st, err := os.Stat(r.file)
					if err != nil {
						fail(err.Error())
					}
					sizeOf[r.file] = st.Size()
				}
			}
		}
	}
	if planBatches != nil {
		fmt.Printf("# plan %s: %d reads in %d batches, %.1f MB\n", *planPath, count(planBatches), len(planBatches), float64(sumBytes(planBatches))/1e6)
	}
	if aloneBatches != nil {
		fmt.Printf("# alone %s: %d reads in %d batches, %.1f MB\n", *alonePath, count(aloneBatches), len(aloneBatches), float64(sumBytes(aloneBatches))/1e6)
	}
	mergedBatches, before, after, extra := merge(batches, *near)
	fmt.Printf("# %d requests in %d batches over %d files; merged (gap <= %d B): %d ranges -> %d, %.1f MB -> %.1f MB (%.1f %% more read)\n",
		len(reqs), len(batches), len(sizeOf), *near, before, after, float64(sumBytes(batches))/1e6, float64(sumBytes(mergedBatches))/1e6, 100*float64(extra)/float64(sumBytes(batches)))
	disk := newDisk()
	fmt.Println("phase\tdepth\tt\treads\tMB/s\tms p50/p95/max\tover50%\tover100%\tunder50us%\tdisk read MB/s\tdisk read ms\tqueue")

	for k, ph := range strings.Split(*phases, ",") {
		p := strings.Split(ph, ":")
		kind := p[0]
		depth, _ := strconv.Atoi(p[1])
		secs, _ := strconv.Atoi(p[2])
		var next func(r *rand.Rand, w int) rng
		var mu2 sync.Mutex
		switch {
		case kind == "small" || kind == "direct":
			next = func(r *rand.Rand, _ int) rng { return randomIn(r, reqs, k) }
		case kind == "other":
			next = func(r *rand.Rand, _ int) rng {
				q := reqs[r.Intn(len(reqs))]
				return randomIn(r, []rng{{*other, 0, q.size}}, k)
			}
		case strings.HasPrefix(kind, "seq"):
			piece, _ := strconv.Atoi(strings.TrimPrefix(kind, "seq"))
			type cursor struct {
				file     string
				off, end int64
			}
			curs := make([]cursor, depth)
			next = func(r *rand.Rand, w int) rng {
				c := &curs[w]
				if c.file == "" || c.off+int64(piece) > c.end {
					f := big[r.Intn(len(big))]
					lo, hi := band(f, k)
					start := lo + r.Int63n(hi-lo-(64<<20))
					*c = cursor{f, start, start + 64<<20}
				}
				out := rng{c.file, c.off, piece}
				c.off += int64(piece)
				return out
			}
		case kind == "title" || kind == "merged" || kind == "plan" || kind == "alone":
			src := map[string][][]rng{"title": batches, "merged": mergedBatches, "plan": planBatches, "alone": aloneBatches}[kind]
			if len(src) == 0 {
				fail(kind + ": no batches (-plan / -alone not given?)")
			}
			r0 := rand.New(rand.NewSource(int64(1000 + k)))
			var flat []rng
			for _, b := range src {
				flat = append(flat, moved(r0, b, k)...)
			}
			i := 0
			// Once through, then the readers stop (size -1).
			next = func(_ *rand.Rand, _ int) rng {
				mu2.Lock()
				defer mu2.Unlock()
				if i >= len(flat) {
					return rng{size: -1}
				}
				x := flat[i]
				i++
				return x
			}
		default:
			fail("unknown kind " + kind)
		}
		slows = nil
		started := time.Now()
		stop := make(chan struct{})
		var wg sync.WaitGroup
		for w := 0; w < depth; w++ {
			wg.Add(1)
			go func(w int) {
				defer wg.Done()
				reader(kind == "direct", next, w, int64(k*100+w), stop)
			}(w)
		}
		finished := make(chan struct{})
		go func() {
			wg.Wait()
			close(finished)
		}()
		var passed time.Duration
		var passReads int
		var passBytes int64
		for t := 1; t <= secs; t++ {
			last := false
			select {
			case <-time.After(time.Second):
			case <-finished:
				last = true
				passed = time.Since(started)
			}
			mu.Lock()
			passReads += cur.n
			passBytes += cur.bytes
			s := cur
			cur = &stat{}
			mu.Unlock()
			d := disk.sample()
			a, b, c := quant(s.us)
			fmt.Printf("%s\t%d\t%d\t%d\t%.1f\t%.1f/%.1f/%.1f\t%.1f\t%.1f\t%.1f\t%.1f\t%.1f\t%.1f\n", kind, depth, t, s.n, float64(s.bytes)/1e6,
				a/1e3, b/1e3, c/1e3, pct(s.over50, s.n), pct(s.over100, s.n), pct(s.fast, s.n), d[0]/1e6, d[2]*1e3, d[4])
			if last {
				break
			}
		}
		close(stop)
		<-finished
		if passed > 0 {
			fmt.Printf("# %s depth %d: first pass done, %d reads, %.1f MB in %.2f s\n", kind, depth, passReads, float64(passBytes)/1e6, passed.Seconds())
		} else if kind == "title" || kind == "merged" || kind == "plan" || kind == "alone" {
			fmt.Printf("# %s depth %d: first pass not done in %d s (%d reads, %.1f MB)\n", kind, depth, secs, passReads, float64(passBytes)/1e6)
		}
		mu.Lock()
		cur = &stat{}
		most, busy := overlap(slows, started, time.Now())
		fmt.Printf("# %s depth %d: %d reads over 100 ms; at most %d of them in flight at once; one or more in flight %.0f %% of the time\n", kind, depth, len(slows), most, 100*busy)
		mu.Unlock()
	}
}

func reader(direct bool, next func(*rand.Rand, int) rng, w int, seed int64, stop chan struct{}) {
	r := rand.New(rand.NewSource(seed))
	handles := map[string]*os.File{}
	raw := make([]byte, (16<<20)+4096)
	pad := int(4096 - uintptr(unsafe.Pointer(&raw[0]))%4096)
	buf := raw[pad%4096 : pad%4096+(16<<20)]
	defer func() {
		for _, h := range handles {
			h.Close()
		}
	}()
	for {
		select {
		case <-stop:
			return
		default:
		}
		x := next(r, w)
		if x.size < 0 {
			return
		}
		h := handles[x.file]
		if h == nil {
			h = open(x.file, direct)
			handles[x.file] = h
		}
		off, size := x.off, x.size
		if direct {
			end := (off + int64(size) + 4095) &^ 4095
			off &^= 4095
			size = int(end - off)
		}
		if size > len(buf) {
			size = len(buf)
		}
		start := time.Now()
		n, _ := h.ReadAt(buf[:size], off)
		end := time.Now()
		took := end.Sub(start)
		mu.Lock()
		cur.n++
		cur.bytes += int64(n)
		cur.us = append(cur.us, float64(took.Microseconds()))
		if took < 50*time.Microsecond {
			cur.fast++
		}
		if took > 50*time.Millisecond {
			cur.over50++
		}
		if took > 100*time.Millisecond {
			cur.over100++
			slows = append(slows, slow{start, end})
		}
		mu.Unlock()
	}
}

func open(path string, direct bool) *os.File {
	if !direct {
		f, err := os.Open(path)
		if err != nil {
			fail(err.Error())
		}
		return f
	}
	p, _ := syscall.UTF16PtrFromString(path)
	const noBuffering = 0x20000000
	h, err := syscall.CreateFile(p, syscall.GENERIC_READ, syscall.FILE_SHARE_READ, nil, syscall.OPEN_EXISTING, noBuffering, 0)
	if err != nil {
		fail(err.Error())
	}
	return os.NewFile(uintptr(h), path)
}

// randomIn: a random request's file and size at a random offset in phase k's band.
func randomIn(r *rand.Rand, reqs []rng, k int) rng {
	q := reqs[r.Intn(len(reqs))]
	lo, hi := band(q.file, k)
	if hi-lo <= int64(q.size) {
		lo, hi = 0, sizeOf[q.file]
	}
	span := hi - lo - int64(q.size)
	if span <= 0 {
		return rng{q.file, 0, q.size}
	}
	return rng{q.file, lo + r.Int63n(span), q.size}
}

// moved: a batch moved by one random amount per file into phase k's band (or
// anywhere in the file when it does not fit), gaps and order kept.
func moved(r *rand.Rand, b []rng, k int) []rng {
	lo, hi := map[string]int64{}, map[string]int64{}
	for _, x := range b {
		if v, ok := lo[x.file]; !ok || x.off < v {
			lo[x.file] = x.off
		}
		if e := x.off + int64(x.size); e > hi[x.file] {
			hi[x.file] = e
		}
	}
	shift := map[string]int64{}
	for f := range lo {
		span := hi[f] - lo[f]
		blo, bhi := band(f, k)
		if bhi-blo <= span {
			blo, bhi = 0, sizeOf[f]
		}
		room := bhi - blo - span
		if room <= 0 {
			shift[f] = 0
			continue
		}
		shift[f] = blo + r.Int63n(room) - lo[f]
	}
	out := make([]rng, len(b))
	for i, x := range b {
		out[i] = rng{x.file, x.off + shift[x.file], x.size}
	}
	return out
}

// merge joins, within a batch and a file, ranges whose gap is at most near.
func merge(batches [][]rng, near int64) ([][]rng, int, int, int64) {
	var out [][]rng
	before, after := 0, 0
	var extra int64
	for _, b := range batches {
		before += len(b)
		s := append([]rng(nil), b...)
		sort.Slice(s, func(i, j int) bool {
			if s[i].file != s[j].file {
				return s[i].file < s[j].file
			}
			return s[i].off < s[j].off
		})
		var m []rng
		for _, x := range s {
			if n := len(m); n > 0 && m[n-1].file == x.file {
				end := m[n-1].off + int64(m[n-1].size)
				if x.off-end <= near {
					if gap := x.off - end; gap > 0 {
						extra += gap
					}
					if e := x.off + int64(x.size); e > end {
						m[n-1].size = int(e - m[n-1].off)
					}
					continue
				}
			}
			m = append(m, x)
		}
		after += len(m)
		out = append(out, m)
	}
	return out, before, after, extra
}

func count(bs [][]rng) int {
	n := 0
	for _, b := range bs {
		n += len(b)
	}
	return n
}

// readPlan: read commands by batch from a plan file (path as the title
// names it, mapped into game as readLog does); nil without a path.
func readPlan(path, game string) [][]rng {
	if path == "" {
		return nil
	}
	f, err := os.Open(path)
	if err != nil {
		fail(err.Error())
	}
	defer f.Close()
	var out [][]rng
	index := map[string]int{}
	sc := bufio.NewScanner(f)
	for sc.Scan() {
		p := strings.Split(sc.Text(), "\t")
		if len(p) != 5 {
			continue
		}
		off, _ := strconv.ParseInt(p[1], 10, 64)
		size, _ := strconv.Atoi(p[2])
		name := filepath.Join(game, strings.TrimPrefix(strings.TrimPrefix(p[0], "G:\\"), ".\\"))
		k, ok := index[p[3]]
		if !ok {
			k = len(out)
			index[p[3]] = k
			out = append(out, nil)
		}
		out[k] = append(out[k], rng{name, off, size})
	}
	return out
}

func sumBytes(bs [][]rng) int64 {
	var n int64
	for _, b := range bs {
		for _, x := range b {
			n += int64(x.size)
		}
	}
	return n
}

// overlap: the most intervals at once and the share of [a, b] covered.
func overlap(xs []slow, a, b time.Time) (int, float64) {
	type ev struct {
		t time.Time
		d int
	}
	var evs []ev
	for _, x := range xs {
		evs = append(evs, ev{x.a, 1}, ev{x.b, -1})
	}
	sort.Slice(evs, func(i, j int) bool {
		if evs[i].t.Equal(evs[j].t) {
			return evs[i].d < evs[j].d
		}
		return evs[i].t.Before(evs[j].t)
	})
	most, n := 0, 0
	var covered time.Duration
	var since time.Time
	for _, e := range evs {
		if n == 0 && e.d > 0 {
			since = e.t
		}
		n += e.d
		if n > most {
			most = n
		}
		if n == 0 && e.d < 0 {
			covered += e.t.Sub(since)
		}
	}
	return most, covered.Seconds() / b.Sub(a).Seconds()
}

func pct(a, b int) float64 {
	if b == 0 {
		return 0
	}
	return 100 * float64(a) / float64(b)
}

func quant(xs []float64) (float64, float64, float64) {
	if len(xs) == 0 {
		return math.NaN(), math.NaN(), math.NaN()
	}
	sort.Float64s(xs)
	at := func(q float64) float64 { return xs[int(math.Ceil(q*float64(len(xs))))-1] }
	return at(0.5), at(0.95), xs[len(xs)-1]
}

// readLog: the stretch's requests read from files, and its batches (requests
// of one queue submitted in the same millisecond).
func readLog(path, game string, from, to int64) ([]rng, [][]rng) {
	f, err := os.Open(path)
	if err != nil {
		fail(err.Error())
	}
	defer f.Close()
	names := map[string]string{}
	var reqs []rng
	byBatch := map[string][]rng{}
	var order []string
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 1<<20), 1<<20)
	for sc.Scan() {
		p := strings.Split(sc.Text(), "\t")
		switch {
		case len(p) == 3 && p[0] == "F":
			names[p[1]] = filepath.Join(game, strings.TrimPrefix(strings.TrimPrefix(p[2], "G:\\"), ".\\"))
		case len(p) == 13 && p[0] == "R":
			done, _ := strconv.ParseInt(p[11], 10, 64)
			opts, _ := strconv.ParseUint(p[7], 16, 64)
			if done < from || done > to || opts&(1<<22) != 0 {
				continue
			}
			name, ok := names[p[3]]
			off, _ := strconv.ParseInt(p[4], 10, 64)
			size, _ := strconv.Atoi(p[5])
			if !ok || size <= 0 {
				continue
			}
			x := rng{name, off, size}
			reqs = append(reqs, x)
			key := p[1] + "/" + p[9]
			if _, seen := byBatch[key]; !seen {
				order = append(order, key)
			}
			byBatch[key] = append(byBatch[key], x)
		}
	}
	var batches [][]rng
	for _, k := range order {
		batches = append(batches, byBatch[k])
	}
	return reqs, batches
}

func fail(why string) {
	fmt.Fprintln(os.Stderr, why)
	os.Exit(1)
}

type diskCounters struct {
	query    uintptr
	counters [5]uintptr
	collect  *syscall.LazyProc
	value    *syscall.LazyProc
}

func newDisk() *diskCounters {
	pdh := syscall.NewLazyDLL("pdh.dll")
	open := pdh.NewProc("PdhOpenQueryW")
	add := pdh.NewProc("PdhAddEnglishCounterW")
	d := &diskCounters{collect: pdh.NewProc("PdhCollectQueryData"), value: pdh.NewProc("PdhGetFormattedCounterValue")}
	if r, _, _ := open.Call(0, 0, uintptr(unsafe.Pointer(&d.query))); r != 0 {
		return d
	}
	for i, path := range []string{
		`\PhysicalDisk(_Total)\Disk Read Bytes/sec`,
		`\PhysicalDisk(_Total)\Disk Write Bytes/sec`,
		`\PhysicalDisk(_Total)\Avg. Disk sec/Read`,
		`\PhysicalDisk(_Total)\Avg. Disk sec/Write`,
		`\PhysicalDisk(_Total)\Current Disk Queue Length`,
	} {
		p, _ := syscall.UTF16PtrFromString(path)
		add.Call(d.query, uintptr(unsafe.Pointer(p)), 0, uintptr(unsafe.Pointer(&d.counters[i])))
	}
	d.collect.Call(d.query)
	return d
}

func (d *diskCounters) sample() [5]float64 {
	var out [5]float64
	if d.query == 0 {
		return out
	}
	d.collect.Call(d.query)
	for i, c := range d.counters {
		if c == 0 {
			continue
		}
		var v struct {
			status uint32
			_      uint32
			value  float64
		}
		if r, _, _ := d.value.Call(c, 0x200, 0, uintptr(unsafe.Pointer(&v))); r == 0 {
			out[i] = v.value
		}
	}
	return out
}
