// writetail: does a long write bring this drive's slow read tail, and for how
// long? Without the title.
//
//		go run ./writetail -log dstorage.log -game <game folder> -dir <scratch folder> [-from ms -to ms]
//
//	 1. A reference read phase: the stretch's request sizes (source bytes) at
//	    random offsets in the packages, six reads in flight, closed loop,
//	    buffered read-only handles (the pattern of replay2's "small").
//	 2. The write: about -gb GiB as the unpacked store's conditioning writes it
//	    (dstorage_store.rs `append`): one thread, per piece a 24-byte header and
//	    the piece (the stretch's destination sizes, in turn) appended to 256 MiB
//	    segment files, and a 48-byte entry appended to the segment's index file;
//	    buffered, never flushed. Stops at -gb or after -writecap seconds.
//	 3. The reference phase again at each of -after minutes after the write's
//	    last call returned, idle in between.
//
// Every read phase reads its own band of every package, inside the last
// 22 % of each file (earlier replays on 2026-11-28 read bands in the first
// 78 %): no phase reads bytes an earlier one read. Per second and per phase:
// reads, MB/s, read time p50/p95/max, shares over 50 and 100 ms and under
// 50 us (file cache), the disks' read and write MB/s, time per read and per
// write, queue. During the write: MB/s written by this tool, the time of its
// write calls, the disks' counters, GB so far. The process list is recorded at
// the start and before every phase (-procs). The scratch files are deleted at
// the end (and on a failure after they were made); free space before and after
// is printed. Nothing is read from the packages but through read-only handles,
// and nothing of them is kept or written.
//
// -dry: reads the log, opens every package, prints the plan and the process
// list, and exits (no reads of the packages' data, no writes).
package main

import (
	"bufio"
	"flag"
	"fmt"
	"math"
	"math/rand"
	"os"
	"os/exec"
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

var (
	mu     sync.Mutex
	cur    = &stat{}
	sizeOf = map[string]int64{}
)

// The read bands: [regionLo, 1) of every file split into `bands` parts.
const regionLo = 0.78

var bands int

func band(file string, k int) (int64, int64) {
	s := float64(sizeOf[file])
	w := (1 - regionLo) / float64(bands)
	return int64(s * (regionLo + w*float64(k))), int64(s * (regionLo + w*float64(k+1)))
}

func main() {
	logPath := flag.String("log", "", "streaming log (request sizes)")
	game := flag.String("game", "", "game folder")
	dir := flag.String("dir", "", "scratch folder for the write (made; must not exist yet)")
	from := flag.Int64("from", 0, "first R line done time, Unix ms")
	to := flag.Int64("to", math.MaxInt64, "last, Unix ms")
	gib := flag.Float64("gb", 20, "GiB to write")
	refSecs := flag.Int("ref", 60, "seconds of each reference read phase")
	afterList := flag.String("after", "0,2,5,10,20,30", "minutes after the write's end at which a reference phase starts")
	writeCap := flag.Int("writecap", 600, "seconds the write may take at most")
	procs := flag.String("procs", "", "file for the process lists")
	dry := flag.Bool("dry", false, "plan only")
	sizesPath := flag.String("sizes", "", "with -log: write the stretch's sizes here and exit; without: read the sizes from here instead of a log")
	refOnly := flag.Bool("refonly", false, "a read probe: one reference phase of -ref seconds in band -band, no write; exit 0 if it passes (cold seconds: p95 under 10 ms, no read over 100 ms), 3 if not")
	bandK := flag.Int("band", 0, "with -refonly: the band read")
	bandsN := flag.Int("bands", 0, "the number of bands of the last 22 % of each file (0: one per phase)")
	flag.Parse()

	var after []float64
	for _, a := range strings.Split(*afterList, ",") {
		v, err := strconv.ParseFloat(strings.TrimSpace(a), 64)
		if err != nil {
			fail("-after: " + err.Error())
		}
		after = append(after, v)
	}
	bands = len(after) + 1
	if *bandsN > 0 {
		bands = *bandsN
	}
	if *refOnly && (*bandK < 0 || *bandK >= bands) {
		fail("-band outside the bands")
	}
	var reads []rng
	var pieces []int
	if *sizesPath != "" && *logPath == "" {
		reads, pieces = readSizes(*sizesPath, *game)
	} else {
		reads, pieces = readLog(*logPath, *game, *from, *to)
	}
	if *sizesPath != "" && *logPath != "" {
		// Save the stretch's sizes (package name, source bytes, destination
		// bytes; no offsets) so the test needs no streaming log.
		f, err := os.Create(*sizesPath)
		if err != nil {
			fail(err.Error())
		}
		w := bufio.NewWriter(f)
		for i, r := range reads {
			rel, err := filepath.Rel(*game, r.file)
			if err != nil {
				fail(err.Error())
			}
			fmt.Fprintf(w, "%s\t%d\t%d\n", rel, r.size, pieces[i])
		}
		w.Flush()
		f.Close()
		fmt.Printf("# sizes of %d requests written to %s\n", len(reads), *sizesPath)
		return
	}
	if len(reads) == 0 || len(pieces) == 0 {
		fail("no requests in the stretch")
	}
	for _, r := range reads {
		if _, ok := sizeOf[r.file]; !ok {
			f, err := os.Open(r.file)
			if err != nil {
				fail(err.Error())
			}
			st, err := f.Stat()
			f.Close()
			if err != nil {
				fail(err.Error())
			}
			sizeOf[r.file] = st.Size()
		}
	}
	gameAbs, _ := filepath.Abs(*game)
	dirAbs, _ := filepath.Abs(*dir)
	if !*refOnly && (*dir == "" || strings.HasPrefix(strings.ToLower(dirAbs), strings.ToLower(gameAbs)) || strings.Contains(strings.ToLower(dirAbs), `dexnom runtime\cache`)) {
		fail("-dir must be named, outside the game folder and the installed cache")
	}
	if _, err := os.Stat(dirAbs); err == nil && !*refOnly {
		fail("-dir exists already: " + dirAbs)
	}
	var total int64
	for _, p := range pieces {
		total += int64(p)
	}
	fmt.Printf("# %d read sizes (p50 %d B) and %d piece sizes (mean %.0f B) from the stretch, %d files, %d bands of %.1f %% of each file from %.0f %%\n",
		len(reads), median(reads), len(pieces), float64(total)/float64(len(pieces)), len(sizeOf), bands, 100*(1-regionLo)/float64(bands), 100*regionLo)
	fmt.Printf("# plan: reference %d s; write %.1f GiB into %s (at most %d s); reference %d s at %s min after the write\n", *refSecs, *gib, dirAbs, *writeCap, *refSecs, *afterList)
	free0 := freeBytes(filepath.VolumeName(dirAbs) + string(filepath.Separator))
	fmt.Printf("# free before: %.1f GB\n", float64(free0)/1e9)
	if running := processes(*procs, "start"); running["victory.exe"] {
		fail("a victory.exe runs: no test")
	}
	if *dry {
		fmt.Println("# dry: nothing read or written")
		return
	}

	if *refOnly {
		disk := newDisk()
		fmt.Println("phase\tt\treads\tMB/s\tms p50/p95/max\tover50%\tover100%\tunder50us%\tdisk read MB/s\tdisk read ms\tdisk write MB/s\tdisk write ms\tqueue")
		lo, hi := band(firstFile(), *bandK)
		fmt.Printf("# probe band %d of %d: [%.4f, %.4f) of each file (first file bytes %d-%d)\n", *bandK, bands,
			regionLo+(1-regionLo)*float64(*bandK)/float64(bands), regionLo+(1-regionLo)*float64(*bandK+1)/float64(bands), lo, hi)
		cold, p95, worst := readPhase("probe", *bandK, reads, *refSecs, disk, *procs)
		pass := cold > 0 && p95 < 10 && worst <= 100
		fmt.Printf("# probe verdict: %v (cold seconds %d, p95 %.1f ms, worst %.1f ms; passes at p95 under 10 ms and no read over 100 ms)\n", pass, cold, p95, worst)
		if !pass {
			os.Exit(3)
		}
		return
	}
	disk := newDisk()
	fmt.Println("phase\tt\treads\tMB/s\tms p50/p95/max\tover50%\tover100%\tunder50us%\tdisk read MB/s\tdisk read ms\tdisk write MB/s\tdisk write ms\tqueue")
	readPhase("ref-before", 0, reads, *refSecs, disk, *procs)

	if err := os.MkdirAll(dirAbs, 0o755); err != nil {
		fail(err.Error())
	}
	cleanup = func() {
		if err := os.RemoveAll(dirAbs); err != nil {
			fmt.Printf("# scratch NOT deleted: %v\n", err)
		} else {
			fmt.Printf("# scratch deleted: %s\n", dirAbs)
		}
		fmt.Printf("# free after: %.1f GB (before %.1f GB)\n", float64(freeBytes(filepath.VolumeName(dirAbs)+string(filepath.Separator)))/1e9, float64(free0)/1e9)
	}
	defer cleanup()
	processes(*procs, "write")
	end := writePhase(dirAbs, pieces, int64(*gib*float64(1<<30)), *writeCap, disk)

	for k, m := range after {
		at := end.Add(time.Duration(m * float64(time.Minute)))
		// Idle until then, the disks' counters each second (the cache's flush shows).
		for time.Now().Before(at) {
			time.Sleep(time.Second)
			d := disk.sample()
			fmt.Printf("idle\t%.0f\t\t\t\t\t\t\t%.1f\t%.1f\t%.1f\t%.1f\t%.1f\n", time.Since(end).Seconds(), d[0]/1e6, d[2]*1e3, d[1]/1e6, d[3]*1e3, d[4])
		}
		processes(*procs, fmt.Sprintf("ref+%gmin", m))
		readPhase(fmt.Sprintf("ref+%gmin", m), k+1, reads, *refSecs, disk, *procs)
	}
}

// readPhase: six readers, closed loop, for secs, in band k.
func readPhase(name string, k int, reads []rng, secs int, disk *diskCounters, procs string) (int, float64, float64) {
	stop := make(chan struct{})
	var wg sync.WaitGroup
	started := time.Now()
	mu.Lock()
	cur = &stat{}
	mu.Unlock()
	disk.sample()
	for w := 0; w < 6; w++ {
		wg.Add(1)
		go func(w int) {
			defer wg.Done()
			reader(reads, k, int64(k*100+w+7), stop)
		}(w)
	}
	all := &stat{}
	cold := 0
	var dr, dw, dq []float64
	for t := 1; t <= secs; t++ {
		time.Sleep(time.Second)
		mu.Lock()
		s := cur
		cur = &stat{}
		mu.Unlock()
		d := disk.sample()
		a, b, c := quant(s.us)
		fmt.Printf("%s\t%d\t%d\t%.1f\t%.1f/%.1f/%.1f\t%.1f\t%.1f\t%.1f\t%.1f\t%.1f\t%.1f\t%.1f\t%.1f\n", name, t, s.n, float64(s.bytes)/1e6,
			a/1e3, b/1e3, c/1e3, pct(s.over50, s.n), pct(s.over100, s.n), pct(s.fast, s.n), d[0]/1e6, d[2]*1e3, d[1]/1e6, d[3]*1e3, d[4])
		// The summary takes cold seconds only: once the file cache holds
		// the band (at the drive's good speed within seconds), a second
		// measures memory, not the drive.
		if pct(s.fast, s.n) >= 10 {
			continue
		}
		cold++
		all.n += s.n
		all.fast += s.fast
		all.over50 += s.over50
		all.over100 += s.over100
		all.bytes += s.bytes
		all.us = append(all.us, s.us...)
		dr = append(dr, d[2]*1e3)
		dw = append(dw, d[1]/1e6)
		dq = append(dq, d[4])
	}
	close(stop)
	wg.Wait()
	a, b, c := quant(all.us)
	el := float64(cold)
	_ = started
	fmt.Printf("# %s (band %d), %d cold seconds (under 10 %% from the cache): %.0f reads/s, read p50 %.2f ms p95 %.1f ms worst %.1f ms, over 100 ms %.2f %%, under 50 us %.1f %%, disk ms a read (mean of seconds) %.1f, disk write MB/s (mean) %.1f, queue (mean) %.1f\n",
		name, k, cold, float64(all.n)/el, a/1e3, b/1e3, c/1e3, pct(all.over100, all.n), pct(all.fast, all.n), mean(dr), mean(dw), mean(dq))
	return cold, b / 1e3, c / 1e3
}

// firstFile: the first package by name (for printing a band's bytes).
func firstFile() string {
	names := make([]string, 0, len(sizeOf))
	for n := range sizeOf {
		names = append(names, n)
	}
	sort.Strings(names)
	return names[0]
}

func reader(reads []rng, k int, seed int64, stop chan struct{}) {
	r := rand.New(rand.NewSource(seed))
	handles := map[string]*os.File{}
	buf := make([]byte, 16<<20)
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
		q := reads[r.Intn(len(reads))]
		lo, hi := band(q.file, k)
		size := q.size
		if size > len(buf) {
			size = len(buf)
		}
		span := hi - lo - int64(size)
		if span <= 0 {
			continue // a file too small for its band: skipped
		}
		off := lo + r.Int63n(span)
		h := handles[q.file]
		if h == nil {
			f, err := os.Open(q.file) // read-only
			if err != nil {
				fail(err.Error())
			}
			h = f
			handles[q.file] = h
		}
		start := time.Now()
		n, _ := h.ReadAt(buf[:size], off)
		took := time.Since(start)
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
		}
		mu.Unlock()
	}
}

// writePhase: as the store's conditioning writes; returns when its last call returned.
func writePhase(dir string, pieces []int, want int64, capSecs int, disk *diskCounters) time.Time {
	const segment = 256 << 20
	data := make([]byte, 4<<20)
	x := uint64(0x9e3779b97f4a7c15)
	for i := range data {
		x ^= x << 13
		x ^= x >> 7
		x ^= x << 17
		data[i] = byte(x)
	}
	header := make([]byte, 24)
	entry := make([]byte, 48)
	var seg, idx *os.File
	var segBytes, written int64
	n := 0
	started := time.Now()
	last := started
	var secWritten int64
	var calls []float64
	slowAt := -1.0
	fmt.Println("write\tt\tGB so far\tMB/s ours\tcall ms p50/p95/max\tdisk write MB/s\tdisk write ms\tdisk read MB/s\tqueue")
	for i := 0; written < want; i++ {
		p := pieces[i%len(pieces)]
		if p <= 0 {
			continue
		}
		if p > len(data) {
			p = len(data)
		}
		if seg == nil || segBytes+24+int64(p) > segment && segBytes > 0 {
			if seg != nil {
				seg.Close()
				idx.Close()
			}
			var err error
			if seg, err = os.Create(filepath.Join(dir, fmt.Sprintf("%d.seg", n))); err != nil {
				fail(err.Error())
			}
			if idx, err = os.Create(filepath.Join(dir, fmt.Sprintf("%d.idx", n))); err != nil {
				fail(err.Error())
			}
			n++
			segBytes = 0
		}
		at := (i * 7919) % (len(data) - p + 1)
		t0 := time.Now()
		_, e1 := seg.Write(header)
		_, e2 := seg.Write(data[at : at+p])
		_, e3 := idx.Write(entry)
		took := time.Since(t0)
		if e1 != nil || e2 != nil || e3 != nil {
			fmt.Printf("# write failed at %.2f GB: %v %v %v\n", float64(written)/1e9, e1, e2, e3)
			break
		}
		calls = append(calls, float64(took.Microseconds()))
		segBytes += 24 + int64(p)
		written += 24 + int64(p) + 48
		secWritten += 24 + int64(p) + 48
		if now := time.Now(); now.Sub(last) >= time.Second {
			d := disk.sample()
			a, b, c := quant(calls)
			mbs := float64(secWritten) / 1e6 / now.Sub(last).Seconds()
			fmt.Printf("write\t%.0f\t%.2f\t%.1f\t%.2f/%.2f/%.1f\t%.1f\t%.1f\t%.1f\t%.1f\n", now.Sub(started).Seconds(), float64(written)/1e9, mbs, a/1e3, b/1e3, c/1e3, d[1]/1e6, d[3]*1e3, d[0]/1e6, d[4])
			if slowAt < 0 && now.Sub(started) > 5*time.Second && mbs < 200 {
				slowAt = float64(written) / 1e9
			}
			last, secWritten, calls = now, 0, nil
			if now.Sub(started) > time.Duration(capSecs)*time.Second {
				fmt.Printf("# write stopped at the time cap (%d s)\n", capSecs)
				break
			}
		}
	}
	if seg != nil {
		seg.Close()
		idx.Close()
	}
	end := time.Now()
	el := end.Sub(started).Seconds()
	fmt.Printf("# write: %.2f GB in %.1f s (%.0f MB/s ours, buffered; the cache flushes after), %d segments; first second under 200 MB/s ours after 5 s: %s\n",
		float64(written)/1e9, el, float64(written)/1e6/el, n, map[bool]string{true: fmt.Sprintf("at %.2f GB", slowAt), false: "none"}[slowAt >= 0])
	return end
}

// processes: the process list now, to the file (with a label); the names seen.
func processes(path, label string) map[string]bool {
	out, err := exec.Command(`C:\Windows\System32\tasklist.exe`, "/fo", "csv", "/nh").Output()
	seen := map[string]bool{}
	count := map[string]int{}
	for _, line := range strings.Split(string(out), "\n") {
		name := strings.Trim(strings.SplitN(strings.TrimSpace(line), ",", 2)[0], `"`)
		if name != "" {
			seen[strings.ToLower(name)] = true
			count[name]++
		}
	}
	var names []string
	for n, c := range count {
		names = append(names, fmt.Sprintf("%s:%d", n, c))
	}
	sort.Strings(names)
	watch := []string{}
	for _, n := range []string{"victory.exe", "cargo.exe", "rustc.exe", "link.exe", "go.exe", "python.exe", "msbuild.exe"} {
		if seen[n] {
			watch = append(watch, n)
		}
	}
	fmt.Printf("# processes at %s %s: %d (err %v); of note: %v\n", label, time.Now().Format("15:04:05"), len(names), err, watch)
	if path != "" {
		if f, err := os.OpenFile(path, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o644); err == nil {
			fmt.Fprintf(f, "--- %s %s\n%s\n", label, time.Now().Format("15:04:05"), strings.Join(names, " "))
			f.Close()
		}
	}
	return seen
}

func freeBytes(dir string) uint64 {
	k := syscall.NewLazyDLL("kernel32.dll").NewProc("GetDiskFreeSpaceExW")
	p, _ := syscall.UTF16PtrFromString(dir)
	var free, total, all uint64
	k.Call(uintptr(unsafe.Pointer(p)), uintptr(unsafe.Pointer(&free)), uintptr(unsafe.Pointer(&total)), uintptr(unsafe.Pointer(&all)))
	return free
}

// readLog: the stretch's file reads (path, source size) and piece sizes (destination sizes).
func readLog(path, game string, from, to int64) ([]rng, []int) {
	f, err := os.Open(path)
	if err != nil {
		fail(err.Error())
	}
	defer f.Close()
	names := map[string]string{}
	var reads []rng
	var pieces []int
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
			size, _ := strconv.Atoi(p[5])
			dest, _ := strconv.Atoi(p[6])
			if !ok || size <= 0 {
				continue
			}
			reads = append(reads, rng{name, 0, size})
			pieces = append(pieces, dest)
		}
	}
	return reads, pieces
}

// readSizes: as readLog, from a file -sizes wrote.
func readSizes(path, game string) ([]rng, []int) {
	f, err := os.Open(path)
	if err != nil {
		fail(err.Error())
	}
	defer f.Close()
	var reads []rng
	var pieces []int
	sc := bufio.NewScanner(f)
	for sc.Scan() {
		p := strings.Split(sc.Text(), "\t")
		if len(p) != 3 {
			continue
		}
		size, _ := strconv.Atoi(p[1])
		dest, _ := strconv.Atoi(p[2])
		if size <= 0 {
			continue
		}
		reads = append(reads, rng{filepath.Join(game, p[0]), 0, size})
		pieces = append(pieces, dest)
	}
	return reads, pieces
}

func median(rs []rng) int {
	s := make([]int, len(rs))
	for i, r := range rs {
		s[i] = r.size
	}
	sort.Ints(s)
	return s[len(s)/2]
}

func mean(xs []float64) float64 {
	if len(xs) == 0 {
		return math.NaN()
	}
	t := 0.0
	for _, x := range xs {
		t += x
	}
	return t / float64(len(xs))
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

// cleanup, once set, deletes the scratch files; fail runs it.
var cleanup func()

func fail(why string) {
	fmt.Fprintln(os.Stderr, why)
	fmt.Printf("# failed: %s\n", why)
	if cleanup != nil {
		c := cleanup
		cleanup = nil
		c()
	}
	os.Exit(1)
}

type diskCounters struct {
	query    uintptr
	counters [5]uintptr
	collect  *syscall.LazyProc
	value    *syscall.LazyProc
}

// The disks' counters: read B/s, write B/s, s a read, s a write, queue.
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
