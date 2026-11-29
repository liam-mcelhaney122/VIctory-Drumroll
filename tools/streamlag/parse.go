package main

// Pure parsing and statistics for the streaming log (VICTORY_DSTORAGE_LOG)
// and for the run log's frame lines. Nothing here reads files.

import (
	"errors"
	"math"
	"sort"
	"strconv"
	"strings"
	"time"
)

// Request is one `R` line of the streaming log: times are Unix milliseconds.
type Request struct {
	Lane, Seq             uint64
	File                  string
	Offset                uint64
	Src, Dst              uint32
	Options               uint64
	Enq, Sub, Start, Done int64
	Failed                bool
}

// ParseR parses an `R` line (tab separated, the leading "R" included).
// Columns: R lane seq file offset src dst options(hex) enq sub start done hr(hex).
func ParseR(line string) (Request, error) {
	f := strings.Split(line, "\t")
	if len(f) != 13 || f[0] != "R" {
		return Request{}, errors.New("not an R line of 13 fields")
	}
	var r Request
	var err error
	u := func(s string, base int) uint64 {
		if err != nil {
			return 0
		}
		var v uint64
		v, err = strconv.ParseUint(s, base, 64)
		return v
	}
	i := func(s string) int64 {
		if err != nil {
			return 0
		}
		var v int64
		v, err = strconv.ParseInt(s, 10, 64)
		return v
	}
	r.Lane = u(f[1], 10)
	r.Seq = u(f[2], 10)
	r.File = f[3]
	r.Offset = u(f[4], 10)
	r.Src = uint32(u(f[5], 10))
	r.Dst = uint32(u(f[6], 10))
	r.Options = u(f[7], 16)
	r.Enq = i(f[8])
	r.Sub = i(f[9])
	r.Start = i(f[10])
	r.Done = i(f[11])
	hr := u(f[12], 16)
	r.Failed = hr != 0
	if err != nil {
		return Request{}, err
	}
	return r, nil
}

// Mapping is one `M` line: the title's mapping calls in the second before At.
type Mapping struct {
	At                      int64
	Calls, Pages            uint64
	Ms, LongestMs, WaitedMs uint64
}

// ParseM parses an `M` line: M at calls pages ms longest waited ... (18 counts).
func ParseM(line string) (Mapping, error) {
	f := strings.Split(line, "\t")
	if len(f) < 7 || f[0] != "M" {
		return Mapping{}, errors.New("not an M line")
	}
	var v [6]uint64
	at, err := strconv.ParseInt(f[1], 10, 64)
	if err != nil {
		return Mapping{}, err
	}
	for k := 0; k < 5; k++ {
		v[k], err = strconv.ParseUint(f[2+k], 10, 64)
		if err != nil {
			return Mapping{}, err
		}
	}
	return Mapping{At: at, Calls: v[0], Pages: v[1], Ms: v[2], LongestMs: v[3], WaitedMs: v[4]}, nil
}

// Seen is one `P` line: a status entry written at Written, first seen by the title at Seen.
type Seen struct{ Written, Seen int64 }

func ParseP(line string) (Seen, error) {
	f := strings.Split(line, "\t")
	if len(f) != 4 || f[0] != "P" {
		return Seen{}, errors.New("not a P line")
	}
	w, err1 := strconv.ParseInt(f[2], 10, 64)
	s, err2 := strconv.ParseInt(f[3], 10, 64)
	if err1 != nil || err2 != nil {
		return Seen{}, errors.New("bad P line")
	}
	return Seen{w, s}, nil
}

// Frame is a frame line of the run log: when (Unix ms) and draws a frame.
type Frame struct {
	At    int64
	Draws float64
}

// StripANSI removes terminal colour codes.
func StripANSI(s string) string {
	var b strings.Builder
	for k := 0; k < len(s); k++ {
		if s[k] == 0x1b && k+1 < len(s) && s[k+1] == '[' {
			j := k + 2
			for j < len(s) && (s[j] == ';' || (s[j] >= '0' && s[j] <= '9')) {
				j++
			}
			if j < len(s) && s[j] == 'm' {
				k = j
				continue
			}
		}
		b.WriteByte(s[k])
	}
	return b.String()
}

// ParseFrame reads a run-log frame line ("... N draws/frame, ..."), with its UTC stamp.
func ParseFrame(line string) (Frame, bool) {
	line = StripANSI(line)
	sp := strings.IndexByte(line, ' ')
	if sp < 20 {
		return Frame{}, false
	}
	k := strings.Index(line, " draws/frame,")
	if k < 0 {
		return Frame{}, false
	}
	j := strings.LastIndexByte(line[:k], ' ')
	d, err := strconv.ParseFloat(line[j+1:k], 64)
	if err != nil {
		return Frame{}, false
	}
	t, err := time.Parse(time.RFC3339Nano, line[:sp])
	if err != nil {
		return Frame{}, false
	}
	return Frame{At: t.UnixMilli(), Draws: d}, true
}

// WorldZero is the first frame line with at least 500 draws (the earlier
// tables' world second 0 before their shift), or -1.
func WorldZero(frames []Frame) int64 {
	for _, f := range frames {
		if f.Draws >= 500 {
			return f.At
		}
	}
	return -1
}

// Quantiles of xs (sorted in place): median, 95th percentile, worst.
func Quantiles(xs []float64) (p50, p95, max float64) {
	if len(xs) == 0 {
		return math.NaN(), math.NaN(), math.NaN()
	}
	sort.Float64s(xs)
	at := func(q float64) float64 {
		k := int(math.Ceil(q*float64(len(xs)))) - 1
		if k < 0 {
			k = 0
		}
		return xs[k]
	}
	return at(0.5), at(0.95), xs[len(xs)-1]
}

// Outstanding counts, at each instant of `at` (sorted), the requests
// submitted at or before it and not done by then (a request done at the
// instant counts as done).
func Outstanding(reqs []Request, at []int64) []int {
	subs := make([]int64, len(reqs))
	dones := make([]int64, len(reqs))
	for k, r := range reqs {
		subs[k], dones[k] = r.Sub, r.Done
	}
	sort.Slice(subs, func(a, b int) bool { return subs[a] < subs[b] })
	sort.Slice(dones, func(a, b int) bool { return dones[a] < dones[b] })
	out := make([]int, len(at))
	for k, t := range at {
		s := sort.Search(len(subs), func(i int) bool { return subs[i] > t })
		d := sort.Search(len(dones), func(i int) bool { return dones[i] > t })
		out[k] = s - d
	}
	return out
}

// Steps is one `T` line: a request's worker wall time, its cycle count and
// the nanoseconds of each step (read, inflate, BCPack, fill, destination,
// scatter; fill and destination hold the steps inside them).
type Steps struct {
	Lane, Seq             uint64
	WallNs, Cycles        uint64
	Read, Inflate, Bcpack uint64
	Fill, Dest, Scatter   uint64
}

// ParseT parses a `T` line: T lane seq path intermediate wall cycles read inflate bcpack fill dest scatter.
func ParseT(line string) (Steps, error) {
	f := strings.Split(line, "	")
	if len(f) != 13 || f[0] != "T" {
		return Steps{}, errors.New("not a T line of 13 fields")
	}
	var v [13]uint64
	for k := 1; k < 13; k++ {
		if k == 3 {
			continue
		}
		x, err := strconv.ParseUint(f[k], 10, 64)
		if err != nil {
			return Steps{}, err
		}
		v[k] = x
	}
	return Steps{Lane: v[1], Seq: v[2], WallNs: v[5], Cycles: v[6], Read: v[7], Inflate: v[8], Bcpack: v[9], Fill: v[10], Dest: v[11], Scatter: v[12]}, nil
}

// RangeKey names a file range as the title asks for it.
type RangeKey struct {
	File   string
	Offset uint64
	Dst    uint32
}
