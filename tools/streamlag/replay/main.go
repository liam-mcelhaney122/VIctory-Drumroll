// replay: the drive alone under the title's read pattern at a cut, with and
// without a writer beside it that imitates the capture. No title runs.
//
//	go run ./replay -log dstorage.log -game <game folder> -scratch <folder> [-from 1795815534202 -to ...]
//
// Reads: the sizes and files of the requests a streaming log holds between
// -from and -to (Unix ms), each at a new random offset in its file (so the
// system's file cache is unlikely to hold it), asked at -rate a second into
// a queue served by -workers threads, each with a handle of its own opened
// for reading, buffered, as our DirectStorage workers read (Io::Handles).
// Bytes read are thrown away; nothing of the packages is written anywhere.
//
// Writer (phases "w1", "w2"): as the capture writes: per frame a 64-byte
// header and a 388,800-byte picture appended to one stream file, unflushed;
// every 16th frame a new 0.5 MB file written whole and closed. At -fps1 or
// -fps2 frames a second. Everything it wrote is deleted at the end; it stops
// at -write-most bytes in all.
//
// Per second: reads asked, done, MB, read time and queue wait (p50/p95/max),
// share of reads under 50 us (served from memory), the writer's MB and write
// times, and the system's disk counters (as the lag line).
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
	"sync/atomic"
	"syscall"
	"time"
	"unsafe"
)

type ask struct {
	file string
	size int
}

type second struct {
	asked, done, fast, failed int
	bytes                     int64
	readUs, waitUs            []float64
	wrote                     int64
	writeUs                   []float64
}

var (
	mu  sync.Mutex
	cur = &second{}
)

func main() {
	logPath := flag.String("log", "", "streaming log")
	game := flag.String("game", "", "game folder (G:\\ of the log)")
	scratch := flag.String("scratch", "", "folder for the writer's files (same drive)")
	from := flag.Int64("from", 0, "first R line done time, Unix ms")
	to := flag.Int64("to", math.MaxInt64, "last R line done time, Unix ms")
	rate := flag.Float64("rate", 3000, "reads asked a second")
	workers := flag.Int("workers", 6, "reads in flight at most")
	phases := flag.String("phases", "alone:60,w1:60,alone:60,w2:45,alone:60", "name:seconds,...")
	fps1 := flag.Float64("fps1", 20, "writer frames a second, w1")
	fps2 := flag.Float64("fps2", 60, "writer frames a second, w2")
	writeMost := flag.Int64("write-most", 2_000_000_000, "bytes the writer writes at most")
	flag.Parse()

	asks, files := readAsks(*logPath, *game, *from, *to)
	if len(asks) == 0 {
		fail("no requests in the stretch")
	}
	fmt.Printf("# %d requests of the stretch over %d files; sizes: %s\n", len(asks), len(files), sizes(asks))
	disk := newDisk()

	queue := make(chan time.Time, 1<<20)
	var wg sync.WaitGroup
	sizeOf := map[string]int64{}
	for f := range files {
		st, err := os.Stat(f)
		if err != nil {
			fail(err.Error())
		}
		sizeOf[f] = st.Size()
	}
	nextAsk := int64(0)
	var stop atomic.Bool
	for w := 0; w < *workers; w++ {
		wg.Add(1)
		go func(seed int64) {
			defer wg.Done()
			r := rand.New(rand.NewSource(seed))
			handles := map[string]*os.File{}
			buf := make([]byte, 64<<20)
			for asked := range queue {
				a := asks[int(atomic.AddInt64(&nextAsk, 1)-1)%len(asks)]
				h := handles[a.file]
				if h == nil {
					var err error
					h, err = os.Open(a.file)
					if err != nil {
						fail(err.Error())
					}
					handles[a.file] = h
				}
				size := a.size
				if size > len(buf) {
					size = len(buf)
				}
				off := r.Int63n(sizeOf[a.file] - int64(size))
				start := time.Now()
				n, err := h.ReadAt(buf[:size], off)
				took := time.Since(start)
				mu.Lock()
				cur.done++
				cur.bytes += int64(n)
				if err != nil && n < size {
					cur.failed++
				}
				if took < 50*time.Microsecond {
					cur.fast++
				}
				cur.readUs = append(cur.readUs, float64(took.Microseconds()))
				cur.waitUs = append(cur.waitUs, float64(start.Sub(asked).Microseconds()))
				mu.Unlock()
			}
		}(int64(w) + 1)
	}

	// The asker: open loop at -rate.
	askerDone := make(chan struct{})
	go func() {
		defer close(askerDone)
		t := time.Now()
		every := time.Duration(float64(time.Second) / *rate)
		for !stop.Load() {
			t = t.Add(every)
			if d := time.Until(t); d > 0 {
				time.Sleep(d)
			}
			select {
			case queue <- time.Now():
				mu.Lock()
				cur.asked++
				mu.Unlock()
			default:
			}
		}
	}()

	var writing atomic.Value // float64 fps, 0 off
	writing.Store(0.0)
	var wrote int64
	var made []string
	streamPath := filepath.Join(*scratch, "stream.vfr")
	go func() {
		stream, err := os.Create(streamPath)
		if err != nil {
			fail(err.Error())
		}
		made = append(made, streamPath)
		picture := make([]byte, 388_800)
		header := make([]byte, 64)
		png := make([]byte, 500_000)
		rand.Read(picture)
		rand.Read(png)
		frame := 0
		next := time.Now()
		for !stop.Load() {
			fps := writing.Load().(float64)
			if fps == 0 || atomic.LoadInt64(&wrote) >= *writeMost {
				time.Sleep(20 * time.Millisecond)
				next = time.Now()
				continue
			}
			next = next.Add(time.Duration(float64(time.Second) / fps))
			if d := time.Until(next); d > 0 {
				time.Sleep(d)
			}
			start := time.Now()
			_, err1 := stream.Write(header)
			_, err2 := stream.Write(picture)
			took := time.Since(start)
			n := int64(len(header) + len(picture))
			if frame%16 == 0 {
				p := filepath.Join(*scratch, fmt.Sprintf("frame-%d.png", frame))
				s2 := time.Now()
				if err := os.WriteFile(p, png, 0o644); err == nil {
					made = append(made, p)
					n += int64(len(png))
				}
				took += time.Since(s2)
			}
			if err1 != nil || err2 != nil {
				fail("the writer failed")
			}
			frame++
			atomic.AddInt64(&wrote, n)
			mu.Lock()
			cur.wrote += n
			cur.writeUs = append(cur.writeUs, float64(took.Microseconds()))
			mu.Unlock()
		}
		stream.Close()
	}()

	fmt.Println("phase\tt\tasked\tdone\tfast%\tfail\tMB/s\tread us p50/p95/max\twait ms p50/p95/max\twriter MB/s\twrite ms p95/max\tdisk read MB/s\tread ms\tdisk write MB/s\twrite ms\tqueue")
	t := 0
	for _, ph := range strings.Split(*phases, ",") {
		name, secs, _ := strings.Cut(ph, ":")
		n, _ := strconv.Atoi(secs)
		switch name {
		case "w1":
			writing.Store(*fps1)
		case "w2":
			writing.Store(*fps2)
		default:
			writing.Store(0.0)
		}
		for i := 0; i < n; i++ {
			time.Sleep(time.Second)
			t++
			mu.Lock()
			s := cur
			cur = &second{}
			mu.Unlock()
			d := disk.sample()
			fmt.Printf("%s\t%d\t%d\t%d\t%.0f\t%d\t%.1f\t%s\t%s\t%.1f\t%s\t%.1f\t%.1f\t%.1f\t%.1f\t%.1f\n",
				name, t, s.asked, s.done, pct(s.fast, s.done), s.failed, float64(s.bytes)/1e6,
				q3(s.readUs, 1), q3(s.waitUs, 1000), float64(s.wrote)/1e6, q2(s.writeUs, 1000),
				d[0]/1e6, d[2]*1e3, d[1]/1e6, d[3]*1e3, d[4])
		}
	}
	stop.Store(true)
	<-askerDone
	close(queue)
	wg.Wait()
	time.Sleep(200 * time.Millisecond)
	removed := 0
	for _, p := range made {
		if os.Remove(p) == nil {
			removed++
		}
	}
	fmt.Printf("# writer wrote %.2f GB in all; %d of its %d files deleted\n", float64(atomic.LoadInt64(&wrote))/1e9, removed, len(made))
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

func q3(xs []float64, div float64) string {
	a, b, c := quant(xs)
	if math.IsNaN(a) {
		return "-"
	}
	return fmt.Sprintf("%.0f/%.0f/%.0f", a/div, b/div, c/div)
}

func q2(xs []float64, div float64) string {
	_, b, c := quant(xs)
	if math.IsNaN(b) {
		return "-"
	}
	return fmt.Sprintf("%.1f/%.1f", b/div, c/div)
}

func sizes(asks []ask) string {
	xs := make([]float64, len(asks))
	for i, a := range asks {
		xs[i] = float64(a.size)
	}
	a, b, c := quant(xs)
	return fmt.Sprintf("p50 %.0f, p95 %.0f, max %.0f bytes", a, b, c)
}

// readAsks: the R lines' file and source size between from and to, files
// named by the F lines; memory sources (option bit 22) left out.
func readAsks(path, game string, from, to int64) ([]ask, map[string]bool) {
	f, err := os.Open(path)
	if err != nil {
		fail(err.Error())
	}
	defer f.Close()
	names := map[string]string{}
	var asks []ask
	files := map[string]bool{}
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 1<<20), 1<<20)
	for sc.Scan() {
		line := sc.Text()
		p := strings.Split(line, "\t")
		switch {
		case len(p) == 3 && p[0] == "F":
			rel := strings.TrimPrefix(strings.TrimPrefix(p[2], "G:\\"), ".\\")
			names[p[1]] = filepath.Join(game, rel)
		case len(p) == 13 && p[0] == "R":
			done, _ := strconv.ParseInt(p[11], 10, 64)
			opts, _ := strconv.ParseUint(p[7], 16, 64)
			if done < from || done > to || opts&(1<<22) != 0 {
				continue
			}
			size, _ := strconv.Atoi(p[5])
			name, ok := names[p[3]]
			if !ok || size <= 0 {
				continue
			}
			asks = append(asks, ask{name, size})
			files[name] = true
		}
	}
	rand.New(rand.NewSource(7)).Shuffle(len(asks), func(i, j int) { asks[i], asks[j] = asks[j], asks[i] })
	return asks, files
}

func fail(why string) {
	fmt.Fprintln(os.Stderr, why)
	os.Exit(1)
}

// The system's disk counters through PDH (as the lag line): read and write
// bytes a second, seconds a read and a write, queue length.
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
		fmt.Println("# the disk counters could not be opened")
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
		// PDH_FMT_COUNTERVALUE: CStatus u32, padding, then a double.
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
