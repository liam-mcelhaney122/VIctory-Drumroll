package main

import (
	"bufio"
	"strings"
	"testing"
	"time"
)

// A line as crates/victory-gpu/src/portline.rs writes it (its test
// `the_line_has_a_total_and_a_mean_per_figure_by_condition` holds the form).
func lineWith(world string, frames int, set map[string]string) string {
	var b strings.Builder
	b.WriteString("2026-11-29T02:07:30.505101Z  INFO victory_gpu::portline: port conditions: world=" + world + " frames=")
	b.WriteString(strings.TrimSpace(strings.Repeat(" ", 0)) + itoa(frames) + " since_world_s=42.0 interval_frames=100 thin=1")
	part := ""
	for _, f := range Figs {
		if f.Cond != part {
			part = f.Cond
			b.WriteString(" | " + part)
		}
		v, ok := set[f.Name]
		if !ok {
			v = "0/0"
		}
		b.WriteString(" " + f.Name + "=" + v)
	}
	b.WriteString(" | when=every_five_seconds")
	return b.String()
}

func itoa(n int) string {
	if n == 0 {
		return "0"
	}
	s := ""
	for n > 0 {
		s = string(rune('0'+n%10)) + s
		n /= 10
	}
	return s
}

func TestALineIsReadWithItsTotalsAndMeans(t *testing.T) {
	l, ok := ParseLine(lineWith("1", 1000, map[string]string{"tables_made": "12345/4.50", "watch_asks": "7/0.0300"}))
	if !ok || !l.World || l.Frames != 1000 || l.Since != 42.0 || l.IntervalFrame != 100 || l.When != "every_five_seconds" {
		t.Fatalf("%+v", l)
	}
	if l.Total["tables_made"] != 12345 || l.Mean["tables_made"] != 4.5 || l.Total["watch_asks"] != 7 {
		t.Fatalf("%+v", l.Total)
	}
	if len(l.Total) != len(Figs) {
		t.Fatalf("%d figures, want %d", len(l.Total), len(Figs))
	}
	if _, ok := ParseLine("some other line"); ok {
		t.Fatal("not a port line")
	}
	// The messages beside the port line share its prefix but are not port
	// lines (combined8's log; the film is cut at the port line printed with
	// when=at_the_close_request, not at the message).
	for _, s := range []string{
		"2026-11-29T10:49:48.520491Z  INFO victory_gpu::portline: port conditions: the window was asked to close (WM_CLOSE); the film ends here",
		"2026-11-29T10:46:32.054155Z  INFO victory_gpu::portline: port conditions: the world began (the first frame of 500 draws or more); totals count from here frame=1776",
	} {
		if _, ok := ParseLine(s); ok {
			t.Fatalf("taken for a port line: %s", s)
		}
	}
}

func TestAllZeroIsZeroAndOneFigureIsNot(t *testing.T) {
	l, _ := ParseLine(lineWith("1", 10, map[string]string{"lists_submitted": "50/5", "host_lists_submitted": "50/5"}))
	v := func(n string) float64 { return float64(l.Total[n]) }
	has := func(n string) bool { _, ok := l.Total[n]; return ok }
	for _, x := range Judge(v, has) {
		if x.State != "zero" {
			t.Fatalf("%+v", x)
		}
	}
	l.Total["slots_mirrored"] = 3
	l.Total["landed_unknown"] = 100
	l.Total["host_lists_submitted"] = 49
	got := Judge(v, has)
	if got[0].State != "not zero" || got[3].State != "not known" || got[4].State != "not zero" {
		t.Fatalf("%+v", got)
	}
	l.Total["landed_card_only"] = 1
	if Judge(v, has)[3].State != "not zero" {
		t.Fatal("a landing into card-only memory is one nobody reads")
	}
}

func TestTheLastWorldLineIsTheEndFigure(t *testing.T) {
	log := strings.Join([]string{
		lineWith("0", 100, nil),
		"\x1b[2m2026-11-29T02:06:01Z\x1b[0m INFO victory_gpu::capture: the first frame of 500 draws or more: frames 1797",
		lineWith("1", 200, map[string]string{"tables_made": "10/1"}),
		lineWith("1", 300, map[string]string{"tables_made": "30/1"}),
		lineWith("0", 5, nil),
	}, "\n") + "\n"
	r := Read(bufio.NewReader(strings.NewReader(log)), time.Time{})
	if r.PortSeen != 4 || r.Last == nil || r.Last.Frames != 300 || r.Last.Total["tables_made"] != 30 {
		t.Fatalf("%+v", r.Last)
	}
}

func TestLinesFromTheCloseOnAreLeftOut(t *testing.T) {
	log := strings.Join([]string{
		lineWith("1", 200, map[string]string{"tables_made": "10/1"}),
		strings.Replace(lineWith("1", 300, map[string]string{"tables_made": "30/1"}), "02:07:30.505101Z", "02:08:10.000000Z", 1),
	}, "\n") + "\n"
	r := Read(bufio.NewReader(strings.NewReader(log)), time.Date(2026, 11, 29, 2, 8, 0, 0, time.UTC))
	if r.PortSeen != 1 || r.Dropped != 1 || r.Last == nil || r.Last.Frames != 200 {
		t.Fatalf("%d %d %+v", r.PortSeen, r.Dropped, r.Last)
	}
	r = Read(bufio.NewReader(strings.NewReader(log)), time.Time{})
	if r.PortSeen != 2 || r.Dropped != 0 || r.Last.Frames != 300 {
		t.Fatalf("without -close: %d %d", r.PortSeen, r.Dropped)
	}
	// A line stamped at the close itself is left out too.
	r = Read(bufio.NewReader(strings.NewReader(log)), time.Date(2026, 11, 29, 2, 8, 10, 0, time.UTC))
	if r.PortSeen != 1 || r.Dropped != 1 {
		t.Fatalf("at the close: %d %d", r.PortSeen, r.Dropped)
	}
}

func TestOldLinesGiveWhatTheySay(t *testing.T) {
	log := strings.Join([]string{
		"2026-11-29T02:06:00Z INFO victory_gpu::draw: views of lists' tables per frame: 9999 made, 0 kept",
		"2026-11-29T02:06:01Z INFO victory_gpu::capture: the first frame of 500 draws or more: frames 1797 and 1801 are captured frame=1795",
		"2026-11-29T02:06:02Z INFO victory_gpu::draw: descriptor tables per frame: 4458 tables made afresh asked by draws, 981 of them the list's own again, 3477 made (0 holding a constant buffer) with 18464 slots, 18014 of those copied from views the list made before; 2369 root views bound as tables, 2058 made",
		"2026-11-29T02:06:02Z INFO victory_gpu::draw: views of lists' tables per frame: 5574 made, 0 kept from an earlier list",
		"2026-11-29T02:06:03Z INFO victory_gpu::draw: views of lists' tables per frame: 5576 made, 0 kept from an earlier list",
		"2026-11-29T02:04:53Z INFO victory_gpu::host: asking about title memory per frame, all threads: 197 kernel askings over 800 MB (2.3 ms, 2103 pages of 4 KiB found written, 13 askings refused); 0 questions about holes; view ranges: 0 answered by their bits, 0 by the guards whole, 0 block by block; 84 blocks made read-only, 0 opened by ourselves",
		"2026-11-29T02:04:53Z INFO victory_gpu::list::thin: list calls translated by threads of ours per frame (VICTORY_THIN): 50000 in 54.8 ms (all threads), 29.3 lists, 29.3 pieces; left in the middle 0.00",
		"2026-11-29T02:07:30Z INFO victory_gpu::ownbuf::account: own buffer account [land] per frame (landings into title memory, count/KB by region and the title buffer's class there): x900000000-gfx-coherent.read-back=6.53/193.69; x948a00000-gfx-wc.unknown=138.20/885.05; x948a00000-gfx-wc.card-only=7.20/142.90",
		"2026-11-29T02:07:30Z INFO victory_gpu::ownbuf::account: own buffer account [watch] per frame (write watch): res-low.none.other=0.13/1.467/0.00/0.000; other.card-copy.other=0.47/29.867/0.00/0.000; other.none.other=0.00/0.000/8.00/320.000; x900000000-gfx-coherent.none.other=1.67/0.053/22.20/26.163",
	}, "\n") + "\n"
	r := Read(bufio.NewReader(strings.NewReader(log)), time.Time{})
	if !r.World || r.Last != nil {
		t.Fatal("old lines, with a world")
	}
	mean := func(n string) float64 { return r.OldSum[n] / float64(r.OldN[n]) }
	if mean("list_views_made") != 5575 {
		t.Fatalf("views %v: the line before the world is left out", mean("list_views_made"))
	}
	if mean("fresh_asked") != 4458 || mean("tables_made") != 3477 || mean("root_tables_made") != 2058 {
		t.Fatal("tables")
	}
	if mean("watch_asks") != 197 || mean("watch_kib_walked") != 800*1024 || mean("guard_blocks") != 84 || mean("watch_refused") != 13 {
		t.Fatal("asking")
	}
	if mean("calls_replayed") != 50000 || mean("lists_replayed") != 29.3 {
		t.Fatal("thin")
	}
	if mean("landed_card_only") != 142.90*1024 || mean("landed_read_back") != 193.69*1024 || mean("landed_unknown") != 885.05*1024 {
		t.Fatal("land")
	}
	if mean("other_region_kib_walked") != 320*1024 {
		t.Fatalf("other %v", mean("other_region_kib_walked"))
	}
}

func TestTheRestOfTheTablesBoundAreNoWorkAndTheirFallBacksAreNotZero(t *testing.T) {
	zero := map[string]string{"lists_submitted": "50/5", "host_lists_submitted": "50/5", "tables_at_fill": "9000/90",
		"outside_at_write": "1700/17", "sampler_tables_bound": "300/3", "picked_bound": "40/0.4"}
	l, ok := ParseLine(lineWith("1", 10, zero))
	if !ok {
		t.Fatal("not parsed")
	}
	for _, n := range []string{"fell_index", "outside_at_write", "sampler_tables_bound", "picked_bound", "fell_outside", "fell_samplers"} {
		if _, ok := l.Total[n]; !ok {
			t.Fatalf("%s not read", n)
		}
	}
	v := func(n string) float64 { return float64(l.Total[n]) }
	has := func(n string) bool { _, ok := l.Total[n]; return ok }
	if got := Judge(v, has)[0]; got.State != "zero" {
		t.Fatalf("tables bound as written or at the title's offset are no (A) work: %+v", got)
	}
	// A fall-back of an outside table is in tables_fell_back too.
	l.Total["fell_outside"] = 3
	l.Total["tables_fell_back"] = 3
	if got := Judge(v, has)[0]; got.State != "not zero" {
		t.Fatalf("%+v", got)
	}
}

func TestTablesThatFellBackAreNotZeroAndOldLogsAreNotJudgedOnThem(t *testing.T) {
	zero := map[string]string{"lists_submitted": "50/5", "host_lists_submitted": "50/5", "tables_at_fill": "9000/90"}
	l, _ := ParseLine(lineWith("1", 10, zero))
	v := func(n string) float64 { return float64(l.Total[n]) }
	has := func(n string) bool { _, ok := l.Total[n]; return ok }
	if got := Judge(v, has)[0]; got.State != "zero" {
		t.Fatalf("tables bound at the fill are no (A) work: %+v", got)
	}
	l.Total["tables_fell_back"] = 2
	if got := Judge(v, has)[0]; got.State != "not zero" {
		t.Fatalf("%+v", got)
	}
	// A line of a build before the figure: judged as before.
	delete(l.Total, "tables_fell_back")
	if got := Judge(v, has)[0]; got.State != "zero" {
		t.Fatalf("%+v", got)
	}
}

func TestAProofRunsTripKeepsItsConditionFromZero(t *testing.T) {
	l, _ := ParseLine(lineWith("1", 10, map[string]string{"lists_submitted": "50/5", "host_lists_submitted": "50/5", "proof_asks": "7/0.7", "proof_asks_tripped": "7/0.7"}))
	v := func(n string) float64 { return float64(l.Total[n]) }
	has := func(n string) bool { _, ok := l.Total[n]; return ok }
	got := Judge(v, has)
	if got[1].State != "not zero" || got[2].State != "zero" {
		t.Fatalf("askings refused by the trip are still askings: %+v", got)
	}
	l.Total["proof_guards"] = 2
	if Judge(v, has)[2].State != "not zero" {
		t.Fatal("guards refused by the trip are still guards")
	}
}

func TestTheHeapFormsFiguresAreReadAndJudgeNoCondition(t *testing.T) {
	set := map[string]string{"lists_submitted": "50/5", "host_lists_submitted": "50/5", "ua_heap_made_kib": "204800/0", "ua_heap_copy_bytes": "6408/6.4", "ua_heap_differences": "3/0.003"}
	l, ok := ParseLine(lineWith("1", 10, set))
	if !ok || l.Total["ua_heap_made_kib"] != 204800 || l.Total["ua_heap_differences"] != 3 || l.Mean["ua_heap_copy_bytes"] != 6.4 {
		t.Fatalf("%+v", l.Total)
	}
	v := func(n string) float64 { return float64(l.Total[n]) }
	has := func(n string) bool { _, ok := l.Total[n]; return ok }
	for _, j := range Judge(v, has) {
		for _, w := range j.Why {
			if strings.HasPrefix(w, "ua_heap") {
				t.Fatalf("a check figure keeps %s from zero: %+v", j.Cond, j)
			}
		}
	}
}

func TestNotFilledTablesAreSplitByWhereTheyLieAndStayNotZero(t *testing.T) {
	set := map[string]string{"lists_submitted": "50/5", "host_lists_submitted": "50/5", "tables_at_fill": "9000/90",
		"tables_fell_back": "5000/50", "fell_not_filled": "5000/50", "notfilled_outside": "4900/49", "notfilled_other": "60/0.6", "notfilled_unclassed": "40/0.4"}
	l, ok := ParseLine(lineWith("1", 100, set))
	if !ok {
		t.Fatal("not parsed")
	}
	for _, n := range []string{"notfilled_outside", "notfilled_other", "notfilled_unclassed"} {
		if _, ok := l.Total[n]; !ok {
			t.Fatalf("%s not read", n)
		}
	}
	if l.Total["notfilled_outside"]+l.Total["notfilled_other"]+l.Total["notfilled_unclassed"] != l.Total["fell_not_filled"] {
		t.Fatalf("the split is of fell_not_filled: %+v", l.Total)
	}
	v := func(n string) float64 { return float64(l.Total[n]) }
	has := func(n string) bool { _, ok := l.Total[n]; return ok }
	if got := Judge(v, has)[0]; got.State != "not zero" {
		t.Fatalf("not-filled tables went the old way: %+v", got)
	}
}

// The table moves' figures are read and keep no condition from zero by
// themselves: they are a rule's counts and two checks, not work for draws.
func TestTheTableMovesFiguresAreReadAndJudgeNoCondition(t *testing.T) {
	set := map[string]string{"lists_submitted": "50/5", "host_lists_submitted": "50/5", "moves_copy_kept": "700/70", "moves_copy_only": "3/0.3", "moves_missed": "1/0.1", "outside_in_flight": "2/0.2", "outside_reuse_checked": "1700/170"}
	l, ok := ParseLine(lineWith("1", 10, set))
	if !ok || l.Total["moves_copy_kept"] != 700 || l.Total["moves_missed"] != 1 || l.Total["outside_in_flight"] != 2 || l.Mean["outside_reuse_checked"] != 170 || l.Mean["moves_copy_only"] != 0.3 {
		t.Fatalf("%+v %+v", l.Total, l.Mean)
	}
	v := func(n string) float64 { return float64(l.Total[n]) }
	has := func(n string) bool { _, ok := l.Total[n]; return ok }
	for _, j := range Judge(v, has) {
		for _, w := range j.Why {
			if strings.HasPrefix(w, "moves_") || strings.HasPrefix(w, "outside_in") || strings.HasPrefix(w, "outside_reuse") {
				t.Fatalf("a table moves figure keeps %s from zero: %+v", j.Cond, j)
			}
		}
	}
}
