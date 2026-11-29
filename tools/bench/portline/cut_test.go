package main

import (
	"bufio"
	"math"
	"strings"
	"testing"
	"time"
)

// stamped is a port line with a time stamp, a film second, interval frames
// and extra tokens (as crates/victory-gpu/src/portline.rs prints it).
func stamped(at string, since float64, interval int, extra string, when string) string {
	return at + "  INFO victory_gpu::portline: port conditions: world=1 frames=100 since_world_s=" +
		strings.TrimRight(strings.TrimRight(ftoa(since), "0"), ".") + " interval_frames=" + itoa(interval) +
		" thin=1 | A tables_made=1/1 | B watch_asks=1/1 announced_misses=0/0" + extra + " | when=" + when
}

func ftoa(f float64) string {
	whole := int(f)
	frac := int(math.Round((f - float64(whole)) * 10))
	return itoa(whole) + "." + itoa(frac)
}

func TestStartTotalsAreReadAndDecideTheRunRule(t *testing.T) {
	l, ok := ParseLine(stamped("2026-11-29T05:42:04.873055Z", 62.6, 67, " | S unwatched_asks_since_start=0 announced_partial_since_start=0 announced_misses_since_start=20382 tex_unannounced_since_start=0", "every_five_seconds"))
	if !ok || l.Start["announced_misses"] != 20382 || l.Total["announced_misses"] != 0 || !l.HasAt {
		t.Fatalf("%+v", l)
	}
	if _, ok := l.Total["announced_misses_since_start"]; ok {
		t.Fatal("a start total is no figure of its own")
	}
	if !IsRunRule("announced_misses") || IsRunRule("watch_asks") {
		t.Fatal("run rule")
	}
}

func TestTheFilmEndsAtTheCloseGivenOrTheLineAtIt(t *testing.T) {
	lines := []string{
		stamped("2026-11-29T05:44:09.000000Z", 190.0, 100, "", "every_five_seconds"),
		stamped("2026-11-29T05:44:14.000000Z", 195.0, 100, "", "every_five_seconds"),
		"2026-11-29T05:44:15.000000Z  INFO victory_gpu::copystat: driver background threads: 4 threads, 0 ms CPU per frame (51058 ms since the start)",
		stamped("2026-11-29T05:44:19.000000Z", 200.0, 100, "", "every_five_seconds"),
		stamped("2026-11-29T05:44:24.000000Z", 205.0, 100, "", "every_five_seconds"),
	}
	log := strings.Join(lines, "\n") + "\n"
	cut, _ := time.Parse(time.RFC3339Nano, "2026-11-29T05:44:19.19Z")
	r := Read(bufio.NewReader(strings.NewReader(log)), cut)
	if r.Last == nil || r.Last.Since != 200.0 || r.Dropped != 1 || r.CloseBy != "-close" {
		t.Fatalf("cut by -close: %+v %d %s", r.Last, r.Dropped, r.CloseBy)
	}
	// The line at the close request ends it by itself.
	lines[2] = stamped("2026-11-29T05:44:15.500000Z", 196.5, 30, "", "at_the_close_request")
	r = Read(bufio.NewReader(strings.NewReader(strings.Join(lines, "\n")+"\n")), time.Time{})
	if r.Last == nil || r.Last.When != "at_the_close_request" || r.Dropped != 2 || r.CloseBy == "" {
		t.Fatalf("cut by the line: %+v %d", r.Last, r.Dropped)
	}
}

func TestIntervalsGiveFrameTimesAndBusyOnesAreMarked(t *testing.T) {
	at := func(s string) time.Time { x, _ := time.Parse(time.RFC3339Nano, s); return x }
	port := []Line{
		{World: true, Since: 20, At: at("2026-11-29T05:40:00Z"), HasAt: true, IntervalFrame: 1},
		{World: true, Since: 25, At: at("2026-11-29T05:40:05Z"), HasAt: true, IntervalFrame: 100},
		{World: true, Since: 30, At: at("2026-11-29T05:40:10Z"), HasAt: true, IntervalFrame: 50},
		{World: true, Since: 35, At: at("2026-11-29T05:40:15Z"), HasAt: true, IntervalFrame: 125},
	}
	drivers := []Driver{{at("2026-11-29T05:40:09Z"), 12}, {at("2026-11-29T05:40:14Z"), 0}}
	ivs := Intervals(port, drivers)
	if len(ivs) != 3 || ivs[0].HasDriver || !ivs[1].HasDriver || ivs[1].Driver != 12 || ivs[2].Driver != 0 {
		t.Fatalf("%+v", ivs)
	}
	// 21 to 113 holds the last two: 10 s over 175 frames; quiet the last alone.
	ms, n, q, nq := Stretch(ivs, 21, 113)
	if n != 2 || nq != 1 || math.Abs(ms-10000.0/175) > 1e-9 || math.Abs(q-40) > 1e-9 {
		t.Fatalf("%v %d %v %d", ms, n, q, nq)
	}
}
