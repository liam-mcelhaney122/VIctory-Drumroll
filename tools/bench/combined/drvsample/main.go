// drvsample: the processor time of a title process and of its driver's background shader
// threads, read from outside once a second. A plain build (no `diagnostics` feature) writes no
// "driver background threads" line (`victory-gpu` `copystat`, a diagnostics module); this finds
// the same threads the same way (`victory-gpu/src/background.rs`: name "D3D Background
// Thread*" by GetThreadDescription, times by GetThreadTimes on handles kept open, so an ended
// thread keeps its time).
//
//	drvsample -exe <full path of victory.exe> -out <tsv> [-wait 3600]
//
// With -captions, the runtime's frame-rate caption (fps, ms/frame, draws/frame of the last
// second, set in every build) is read 4 times a second and each change written with its time.
//
// Waits up to -wait seconds for a process with that image path, then writes one line a second
// until it ends: unix_ms, process user+kernel ms since its start, driver threads' user+kernel ms
// (sum since first seen), driver threads found. The thread list is refreshed every 5 s (a system
// thread snapshot); at most 8192 threads are held.
package main

import (
	"bufio"
	"flag"
	"fmt"
	"os"
	"strings"
	"syscall"
	"time"
	"unsafe"
)

var (
	k32                   = syscall.NewLazyDLL("kernel32.dll")
	pCreateSnapshot       = k32.NewProc("CreateToolhelp32Snapshot")
	pProcess32First       = k32.NewProc("Process32FirstW")
	pProcess32Next        = k32.NewProc("Process32NextW")
	pThread32First        = k32.NewProc("Thread32First")
	pThread32Next         = k32.NewProc("Thread32Next")
	pOpenProcess          = k32.NewProc("OpenProcess")
	pOpenThread           = k32.NewProc("OpenThread")
	pGetThreadDescription = k32.NewProc("GetThreadDescription")
	pGetThreadTimes       = k32.NewProc("GetThreadTimes")
	pGetProcessTimes      = k32.NewProc("GetProcessTimes")
	pQueryFullImageName   = k32.NewProc("QueryFullProcessImageNameW")
	pGetExitCodeProcess   = k32.NewProc("GetExitCodeProcess")
	pLocalFree            = k32.NewProc("LocalFree")
	pCloseHandle          = k32.NewProc("CloseHandle")
	u32                   = syscall.NewLazyDLL("user32.dll")
	pEnumWindows          = u32.NewProc("EnumWindows")
	pGetWindowPid         = u32.NewProc("GetWindowThreadProcessId")
	pInternalGetText      = u32.NewProc("InternalGetWindowText")
)

// captions: the texts of the top-level windows of pid holding the runtime's frame-rate caption
// (victory-gpu host.rs: " | VIctory <fps> fps <ms> ms/frame <draws> draws/frame", set once a
// second in every build). InternalGetWindowText reads the stored text: no message is sent.
var capPid uint32
var capTexts []string
var enumCallback = syscall.NewCallback(func(hwnd, _ uintptr) uintptr {
	var owner uint32
	pGetWindowPid.Call(hwnd, uintptr(unsafe.Pointer(&owner)))
	if owner != capPid {
		return 1
	}
	buf := make([]uint16, 1024)
	n, _, _ := pInternalGetText.Call(hwnd, uintptr(unsafe.Pointer(&buf[0])), uintptr(len(buf)))
	if t := syscall.UTF16ToString(buf[:n]); strings.Contains(t, " | VIctory ") {
		capTexts = append(capTexts, t)
	}
	return 1
})

func captions(pid uint32) []string {
	capPid, capTexts = pid, capTexts[:0]
	pEnumWindows.Call(enumCallback, 0)
	return capTexts
}

const (
	snapProcess       = 0x2
	snapThread        = 0x4
	queryLimited      = 0x1000 // PROCESS_QUERY_LIMITED_INFORMATION
	threadQueryLimitd = 0x0800 // THREAD_QUERY_LIMITED_INFORMATION
	stillActive       = 259
	maxThreads        = 8192
)

type processEntry struct {
	Size            uint32
	Usage           uint32
	ProcessID       uint32
	DefaultHeapID   uintptr
	ModuleID        uint32
	Threads         uint32
	ParentProcessID uint32
	PriClassBase    int32
	Flags           uint32
	ExeFile         [260]uint16
}

type threadEntry struct {
	Size           uint32
	Usage          uint32
	ThreadID       uint32
	OwnerProcessID uint32
	BasePri        int32
	DeltaPri       int32
	Flags          uint32
}

type filetime struct{ Low, High uint32 }

func (f filetime) ms() float64 { return float64(uint64(f.High)<<32|uint64(f.Low)) / 1e4 }

func closeH(h uintptr) { pCloseHandle.Call(h) }

func imagePath(h uintptr) string {
	buf := make([]uint16, 1024)
	n := uint32(len(buf))
	r, _, _ := pQueryFullImageName.Call(h, 0, uintptr(unsafe.Pointer(&buf[0])), uintptr(unsafe.Pointer(&n)))
	if r == 0 {
		return ""
	}
	return syscall.UTF16ToString(buf[:n])
}

// find: the process whose image is exe (case-insensitive), its handle.
func find(exe string) (uint32, uintptr) {
	snap, _, _ := pCreateSnapshot.Call(snapProcess, 0)
	if snap == uintptr(syscall.InvalidHandle) {
		return 0, 0
	}
	defer closeH(snap)
	var e processEntry
	e.Size = uint32(unsafe.Sizeof(e))
	for r, _, _ := pProcess32First.Call(snap, uintptr(unsafe.Pointer(&e))); r != 0; r, _, _ = pProcess32Next.Call(snap, uintptr(unsafe.Pointer(&e))) {
		if !strings.EqualFold(syscall.UTF16ToString(e.ExeFile[:]), "victory.exe") {
			continue
		}
		h, _, _ := pOpenProcess.Call(queryLimited, 0, uintptr(e.ProcessID))
		if h == 0 {
			continue
		}
		if strings.EqualFold(imagePath(h), exe) {
			return e.ProcessID, h
		}
		closeH(h)
	}
	return 0, 0
}

var prefix string

type thread struct {
	handle uintptr
	driver bool
	looks  int
}

func description(h uintptr) string {
	var p *uint16
	r, _, _ := pGetThreadDescription.Call(h, uintptr(unsafe.Pointer(&p)))
	if int32(r) < 0 || p == nil {
		return ""
	}
	defer pLocalFree.Call(uintptr(unsafe.Pointer(p)))
	var s []uint16
	for i := 0; i < 256; i++ {
		c := *(*uint16)(unsafe.Add(unsafe.Pointer(p), 2*i))
		if c == 0 {
			break
		}
		s = append(s, c)
	}
	return syscall.UTF16ToString(s)
}

// refresh: threads of pid not seen before are opened; threads not yet named a driver thread
// are asked their name again (for their first 12 refreshes: a name set after creation).
func refresh(pid uint32, known map[uint32]*thread) {
	snap, _, _ := pCreateSnapshot.Call(snapThread, 0)
	if snap == uintptr(syscall.InvalidHandle) {
		return
	}
	defer closeH(snap)
	var e threadEntry
	e.Size = uint32(unsafe.Sizeof(e))
	for r, _, _ := pThread32First.Call(snap, uintptr(unsafe.Pointer(&e))); r != 0; r, _, _ = pThread32Next.Call(snap, uintptr(unsafe.Pointer(&e))) {
		if e.OwnerProcessID != pid {
			continue
		}
		t, ok := known[e.ThreadID]
		if !ok {
			if len(known) >= maxThreads {
				continue
			}
			h, _, _ := pOpenThread.Call(threadQueryLimitd, 0, uintptr(e.ThreadID))
			if h == 0 {
				continue
			}
			t = &thread{handle: h}
			known[e.ThreadID] = t
		}
		if !t.driver && t.looks < 12 {
			t.looks++
			t.driver = strings.HasPrefix(description(t.handle), prefix)
		}
	}
}

func main() {
	exe := flag.String("exe", "", "full image path of the process")
	out := flag.String("out", "", "tsv written")
	capOut := flag.String("captions", "", "tsv of the frame-rate caption's changes (read 4 times a second)")
	wait := flag.Int("wait", 3600, "seconds to wait for the process")
	testPid := flag.Int("pid", 0, "a self-test: sample this process instead, and count threads whose name starts with -prefix")
	flag.StringVar(&prefix, "prefix", "D3D Background Thread", "thread name prefix of the driver threads")
	flag.Parse()
	if *exe == "" || *out == "" {
		fmt.Fprintln(os.Stderr, "need -exe and -out")
		os.Exit(2)
	}
	deadline := time.Now().Add(time.Duration(*wait) * time.Second)
	var pid uint32
	var ph uintptr
	if *testPid != 0 {
		pid = uint32(*testPid)
		ph, _, _ = pOpenProcess.Call(queryLimited, 0, uintptr(pid))
	}
	for pid == 0 {
		pid, ph = find(*exe)
		if pid != 0 {
			break
		}
		if time.Now().After(deadline) {
			fmt.Fprintln(os.Stderr, "no such process in time")
			os.Exit(1)
		}
		time.Sleep(500 * time.Millisecond)
	}
	f, err := os.Create(*out)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	w := bufio.NewWriter(f)
	fmt.Fprintf(w, "# pid %d image %s\nunix_ms\tprocess_cpu_ms\tdriver_cpu_ms\tdriver_threads\n", pid, *exe)
	var cw *bufio.Writer
	if *capOut != "" {
		cf, err := os.Create(*capOut)
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		defer cf.Close()
		cw = bufio.NewWriter(cf)
		fmt.Fprintf(cw, "# pid %d: the caption's text at each change, the part after the last ' | VIctory '\nunix_ms\tcaption\n", pid)
		defer cw.Flush()
	}
	last := ""
	known := map[uint32]*thread{}
	next := time.Now()
	for tick := 0; ; tick++ {
		if cw != nil {
			for _, t := range captions(pid) {
				i := strings.LastIndex(t, " | VIctory ")
				t = t[i+len(" | VIctory "):]
				if t != last {
					last = t
					fmt.Fprintf(cw, "%d\t%s\n", time.Now().UnixMilli(), t)
					cw.Flush()
				}
				break
			}
		}
		var code uint32
		pGetExitCodeProcess.Call(ph, uintptr(unsafe.Pointer(&code)))
		if code != stillActive {
			break
		}
		next = next.Add(250 * time.Millisecond)
		time.Sleep(time.Until(next))
		if tick%4 != 0 {
			continue
		}
		if tick%20 == 0 {
			refresh(pid, known)
		}
		var c, x, k, u filetime
		pGetProcessTimes.Call(ph, uintptr(unsafe.Pointer(&c)), uintptr(unsafe.Pointer(&x)), uintptr(unsafe.Pointer(&k)), uintptr(unsafe.Pointer(&u)))
		process := k.ms() + u.ms()
		driver, n := 0.0, 0
		for _, t := range known {
			if !t.driver {
				continue
			}
			var tc, tx, tk, tu filetime
			if r, _, _ := pGetThreadTimes.Call(t.handle, uintptr(unsafe.Pointer(&tc)), uintptr(unsafe.Pointer(&tx)), uintptr(unsafe.Pointer(&tk)), uintptr(unsafe.Pointer(&tu))); r != 0 {
				driver += tk.ms() + tu.ms()
				n++
			}
		}
		fmt.Fprintf(w, "%d\t%.0f\t%.0f\t%d\n", time.Now().UnixMilli(), process, driver, n)
		w.Flush()
	}
	w.Flush()
	f.Close()
	for _, t := range known {
		closeH(t.handle)
	}
	closeH(ph)
}
