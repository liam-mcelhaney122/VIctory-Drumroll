package main

import (
	"regexp"
	"strconv"
	"strings"
	"time"
)

// RunRule are the figures whose rule is zero over the run, not over the film
// (the line's ` | S name_since_start=N` section; crate::portline::RUN_RULE).
var RunRule = []string{"unwatched_asks", "announced_partial", "announced_misses", "tex_unannounced", "struct_misses", "announced_late", "announced_early"}

// IsRunRule says whether `name` is one of RunRule.
func IsRunRule(name string) bool {
	for _, n := range RunRule {
		if n == name {
			return true
		}
	}
	return false
}

// Stamp is the time at the head of a log line, if it has one.
func Stamp(s string) (time.Time, bool) {
	head, _, _ := strings.Cut(s, " ")
	t, err := time.Parse(time.RFC3339Nano, head)
	return t, err == nil
}

// driverLine is the driver's background line: its milliseconds of processor
// time a frame.
var driverLine = regexp.MustCompile(`driver background threads: \d+ threads, ([\d.]+) ms CPU per frame`)

// DriverMs reads a driver background line.
func DriverMs(s string) (float64, bool) {
	m := driverLine.FindStringSubmatch(s)
	if m == nil {
		return 0, false
	}
	f, err := strconv.ParseFloat(m[1], 64)
	return f, err == nil
}

// Fig is one figure of the port line: its name, the condition it belongs to,
// what it counts and what it cannot see (the same words as
// crates/victory-gpu/src/portline.rs).
type Fig struct {
	Name, Cond, Counts, Blind string
}

// Figs are the port line's figures in its order.
var Figs = []Fig{
	{"fresh_asked", "A", "tables made afresh that draws asked for (records read and hashed)", "paths fast/nativedesc adds until it counts them here"},
	{"fresh_again", "A", "of them found again by that hash in the list", ""},
	{"tables_made", "A", "tables made in dynamic slots", ""},
	{"table_slots", "A", "their slots", ""},
	{"root_tables_made", "A", "root views bound as one-view tables, made", ""},
	{"own_tables_read", "A", "tables of the title's own slots a draw read (hashed, or found by the fill's note)", ""},
	{"runs_bound", "A", "tables bound from the run the title's fill left (descriptors copied into dynamic slots)", ""},
	{"slots_mirrored", "A", "HostHeap::mirror calls for a draw plus slots mirror_buffers made", "the heap-sync mirroring of records the title copied as bytes (not for a draw)"},
	{"list_views_made", "A", "host views made per list from a record (ListViews)", ""},
	{"places_served", "A", "of the descriptors draws' tables asked for, copied from a view's place (VICTORY_VIEW_PLACES)", ""},
	{"places_made", "A", "of them made by a draw's tables and put in a place (a place missed)", ""},
	{"tables_at_fill", "A", "tables bound as the title's fill wrote them (VICTORY_TABLES_AT_FILL): nothing read, made or hashed", ""},
	{"tables_fell_back", "A", "tables that went the old way while tables at fill was on, all reasons", "tables bound while the switch is off"},
	{"fell_not_filled", "A", "of them: no fill noted at the table (tables given from outside)", ""},
	{"fell_no_place", "A", "of them: a slot whose view had no place at the fill", ""},
	{"fell_place_stale", "A", "of them: a slot whose place was of another epoch at the fill (host copies let go)", ""},
	{"fell_moved", "A", "of them: a buffer gone to the card or another buffer over the memory since the fill", ""},
	{"fell_shader", "A", "of them: constants read through the table (before fell_index: or slots picked by an index)", ""},
	{"fell_other", "A", "of them: a record not ours, a slot a list has, a slot changed since the fill, another heap", ""},
	{"fell_index", "A", "of them: a slot picked by an index that the fill did not write, or VICTORY_TABLES_REST's picked part off", ""},
	{"outside_at_write", "A", "tables given from outside bound as our device wrote them (VICTORY_TABLES_REST): nothing read, made or hashed", ""},
	{"sampler_tables_bound", "A", "sampler tables bound at the title's offset (VICTORY_TABLES_REST): nothing made at the draw", ""},
	{"picked_bound", "A", "tables bound as filled or written whose shader picks slots by an index", ""},
	{"fell_outside", "A", "tables given from outside that went the old way with VICTORY_TABLES_REST on (also in tables_fell_back)", ""},
	{"fell_samplers", "A", "sampler tables that went the old way with VICTORY_TABLES_REST on (also in tables_fell_back)", ""},
	{"rest_outside_seen", "A", "VICTORY_TABLES_REST outside: slots of the outside range our device wrote plus its tables bound (0 with the part on: no range, see the start line)", ""},
	{"rest_samplers_seen", "A", "VICTORY_TABLES_REST samplers: tables of the sampler heap at a bind", ""},
	{"rest_picked_seen", "A", "VICTORY_TABLES_REST picked: tables whose shader picks slots by an index, at a bind", ""},
	{"rest_pool_asks", "A", "VICTORY_TABLES_REST pool: the view heap's fallback asked with the pool left out", ""},
	{"notfilled_outside", "A", "of fell_not_filled: tables given from outside (an outside object's table) that no other path took", ""},
	{"notfilled_other", "A", "of fell_not_filled: in no outside object's table (the pool or elsewhere): no writer known in the image", ""},
	{"notfilled_unclassed", "A", "of fell_not_filled: not classed (the outside objects not read yet)", ""},
	{"moves_copy_kept", "A", "VICTORY_TABLE_MOVES: tables taken as they stand that only the global sum called moved (kept by the per-copy rule; with check still in fell_moved or fell_outside)", ""},
	{"moves_copy_only", "A", "VICTORY_TABLE_MOVES: tables the per-copy rule called moved and the global sum did not (a copy let go or shown from another level)", ""},
	{"moves_missed", "A", "VICTORY_TABLE_MOVES_CHECK: slots the per-copy rule took that hold another resource than a making names now (must be 0)", "tables not checked (every n-th)"},
	{"outside_in_flight", "A", "VICTORY_OUTSIDE_REUSE=check: outside slots rewritten while a list that bound them was not submitted or not finished (must be 0)", "slots of tables bound by index past the farthest named"},
	{"outside_reuse_checked", "A", "VICTORY_OUTSIDE_REUSE=check: our device's writes into outside slots looked at", ""},
	{"watch_asks", "B", "kernel askings of the write watch (every caller)", ""},
	{"watch_kib_walked", "B", "KiB the answered askings walked (the kernel's range); refused ones in watch_refused_kib (lines before fast/heapbufs counted them here too)", "what part of it was asked for"},
	{"watch_refused", "B", "of the askings, refused by the kernel", ""},
	{"unwatched_asks", "B", "askings of memory allocated without the watch (tripwire, answered all written)", ""},
	{"unwatched_kib", "B", "KiB of them", ""},
	{"guard_blocks", "B", "64 KiB blocks made read-only for the guards (a block again counts again)", "diagnostics' guards; seals and card-only closings are their own figures"},
	{"guard_blocks_tabled", "B", "blocks noted guarded without a call (tile table, no view)", ""},
	{"guard_faults", "B", "guard faults that opened a block", "faults of seals, card-only copies and diagnostics"},
	{"refreshes", "B", "refreshes of host copies at submissions", "texture refreshes (their own path)"},
	{"refresh_bytes", "B", "bytes they copied", ""},
	{"landed_card_only", "B", "bytes landed into card-only buffers (the processor does not read them, by class)", ""},
	{"landed_written_once", "B", "bytes landed into written-once buffers (not read back, by class)", ""},
	{"landed_read_back", "B", "bytes landed into read-back buffers", ""},
	{"landed_dynamic", "B", "bytes landed into dynamic buffers", "whether the processor reads them"},
	{"landed_unknown", "B", "bytes landed where no class or no buffer object is known", "whether the processor reads them"},
	{"landed_unread", "B", "bytes landed into buffers no title code is known to read (never locked, no sibling locked, not seen read; crate::landread)", "a read with no lock outside the read census"},
	{"left_on_card", "B", "bytes of shader writes left on the card instead of landed (VICTORY_LAND_READ_ONLY)", ""},
	{"brought_back", "B", "bytes brought back from the card after being left there (a write, a lock, another copy...)", ""},
	{"seals_made", "B", "seals made (a copy's pages made read-only)", ""},
	{"seal_bytes", "B", "bytes they made read-only", ""},
	{"seal_answers", "B", "refreshes a seal answered", ""},
	{"seals_opened", "B", "seals taken off", ""},
	{"card_only_closed", "B", "copies closed card-only (PAGE_NOACCESS)", ""},
	{"card_only_bytes", "B", "bytes of them", ""},
	{"arena_kib_walked", "B", "KiB walked by askings touching our upload arenas", ""},
	{"arena_refreshes", "B", "refreshes of copies of our upload arenas", ""},
	{"arena_refresh_bytes", "B", "bytes they copied", ""},
	{"announced_answers", "B", "askings of memory.rs's directory and arenas answered from their writers' announcements, no kernel (VICTORY_MEMORY_ANNOUNCED=1)", "a write nobody announced: only =check sees it"},
	{"announced_kib", "B", "KiB of them", ""},
	{"announced_partial", "B", "askings crossing announced memory and other memory, refused", ""},
	{"announced_writes", "B", "writes announced by memory.rs", ""},
	{"announced_checks", "B", "=check: askings whose kernel answer was compared with the announcements", ""},
	{"announced_misses", "B", "=check: 4 KiB parts the kernel found written that nothing announced (named in the log)", "the writer: the kernel names none"},
	{"announced_extra", "B", "=check: announced pages the kernel did not find written (harmless)", ""},
	{"announced_joined_checks", "B", "=check: of the askings compared, those over regions side by side (=1 answers them whole)", ""},
	{"announced_late", "B", "=check: missed parts announced later (=1 sends them late; by frames in the close line)", ""},
	{"announced_early", "B", "=check: parts =1 sent that the kernel found written only at a later asking (early, or a second write unannounced)", "which of the two"},
	{"announced_writers_caught", "B", "=check: writers caught at guarded missed parts (named in the close line)", "writes after the first to a part (it is guarded once)"},
	{"ours_kib_walked", "B", "KiB walked by askings touching any memory of ours from upload::reserve (arenas, the directory by address and its arenas)", ""},
	{"watch_refused_kib", "B", "KiB named by refused askings (not walked)", ""},
	{"submissions_asking", "B", "submissions whose own asking had any range (those with nothing to refresh by asking are not counted)", ""},
	{"ask_submission", "B", "answered askings by the submission's one asking (watch::ask_once)", ""},
	{"ask_ahead", "B", "answered askings by a flush's asking ahead (watch::ask_ahead)", ""},
	{"ask_settle", "B", "answered askings by the asking again after flights were settled", ""},
	{"ask_memory", "B", "answered askings by memory.rs's directory and arenas", ""},
	{"ask_refresh_heap_view", "B", "answered askings by a host copy's refresh asked for by a heap view", ""},
	{"ask_refresh_table", "B", "answered askings by a refresh asked for by a table", ""},
	{"ask_refresh_indirect", "B", "answered askings by a refresh asked for by indirect arguments", ""},
	{"ask_refresh_other", "B", "answered askings by a refresh asked for by another read (vertex, index, constants, root views, fills)", ""},
	{"ask_landing", "B", "answered askings by a landing's merge under the title's writes", ""},
	{"ask_seal", "B", "answered askings by a seal's own asking", ""},
	{"ask_texture", "B", "answered askings by a texture refresh", ""},
	{"ask_owned", "B", "answered askings by the owned buffer's placing", ""},
	{"ask_check", "B", "answered askings by a diagnostics check", ""},
	{"ask_other", "B", "answered askings by no tag and no refresh under way", ""},
	{"walk_ours", "B", "KiB answered askings walked, first page in ours (arenas, memory.rs)", "a joined asking is booked whole to its first page's region"},
	{"walk_tiled", "B", "KiB answered askings walked, first page in the tiled heap's sides", "a joined asking is booked whole to its first page's region"},
	{"walk_reservation", "B", "KiB answered askings walked, first page in the moved reservation", "a joined asking is booked whole to its first page's region"},
	{"walk_gfx_wc", "B", "KiB answered askings walked, first page in the title's write-combined graphics regions", "a joined asking is booked whole to its first page's region"},
	{"walk_gfx_coherent", "B", "KiB answered askings walked, first page in the title's coherent graphics regions", "a joined asking is booked whole to its first page's region"},
	{"walk_gfx_cached", "B", "KiB answered askings walked, first page in the title's cached graphics regions", "a joined asking is booked whole to its first page's region"},
	{"walk_other", "B", "KiB answered askings walked, first page in other memory", "a joined asking is booked whole to its first page's region"},
	{"guard_attempts", "B", "64 KiB blocks the guards tried to make read-only (guard_blocks: made and kept)", ""},
	{"guard_tile_cpu", "B", "blocks kept read-only in the tiled heap's processor side", ""},
	{"guard_tile_card", "B", "blocks kept read-only in the tiled heap's card side", ""},
	{"guard_view_heap", "B", "blocks kept read-only in the reservation's first part (descriptor view heap)", ""},
	{"guard_gfx_cached", "B", "blocks kept read-only in cached graphics regions (0x9b6000000)", ""},
	{"guard_other", "B", "blocks kept read-only in other memory", ""},
	{"guard_tried_tile_cpu", "B", "blocks tried in the tiled heap's processor side", ""},
	{"guard_tried_tile_card", "B", "blocks tried in the tiled heap's card side", ""},
	{"guard_tried_view_heap", "B", "blocks tried in the reservation's first part (descriptor view heap)", ""},
	{"guard_tried_gfx_cached", "B", "blocks tried in cached graphics regions (0x9b6000000)", ""},
	{"guard_tried_other", "B", "blocks tried in other memory", ""},
	{"proof_asks", "B", "write-watch askings after the world began, counted by VICTORY_PROOF (with =trip refused, so not in watch_asks)", "askings while the switch is off"},
	{"proof_guards", "B", "blocks guards were to make read-only after the world began (VICTORY_PROOF)", "guards while the switch is off"},
	{"proof_asks_tripped", "B", "of the askings, refused by VICTORY_PROOF=trip (answered nothing written)", ""},
	{"proof_guards_tripped", "B", "of the blocks, noted guarded with no protection by VICTORY_PROOF=trip", ""},
	{"tex_announced", "B", "announcements kept for textures (VICTORY_OWN_TEXTURES)", ""},
	{"tex_announced_detiled", "B", "taken textures detiled because their memory was announced", ""},
	{"tex_announced_kib", "B", "KiB they read", ""},
	{"tex_held", "B", "taken textures answered held, nothing announced", ""},
	{"tex_old_path", "B", "texture refreshes that went the old way (watch, guards, hash)", "textures outside the tiled heap stay there by design in this stage"},
	{"tex_watch_asks", "B", "texture refreshes that asked the write watch", ""},
	{"tex_guard_asks", "B", "texture refreshes that asked and guarded (view memory)", ""},
	{"tex_hashed_kib", "B", "KiB hashed for textures (refreshes, fingerprints)", ""},
	{"tex_looks", "B", "fingerprints at uploads and looks after upload (texture pass)", ""},
	{"tex_changes_announced", "B", "=check: changes the old path found that an announcement covered", ""},
	{"tex_unannounced", "B", "=check or =observe: changes the old path found that nothing announced (once per address in the log, per address in the own textures line)", "a change in a texture neither sampled nor on the old path"},
	{"tex_excluded_kib", "B", "KiB of tiled-heap memory the title locked, left on the old path", ""},
	{"tex_announced_elsewhere", "B", "announcements repeated at another address showing the same bytes (the tiled heap's twin view, the runtime's views)", ""},
	{"tex_writer_traps", "B", "=observe or =check: tiled-heap textures with an unannounced change and no writer, guarded once to name it", ""},
	{"heap_window_locks", "B", "=check (VICTORY_OWN_HEAP_CHECK): locks of pool buffers by the title while a submission that read the buffer had not run on the card", "a write outside any lock"},
	{"heap_window_reuses", "B", "=check: pool room handed out again while a submission that read its earlier buffer had not run", ""},
	{"heap_compared", "B", "=check, level 2 and up: fills and ranges read in place whose bytes at the submission's preparation were compared with the card's", "what is not sampled"},
	{"heap_differing", "B", "=check: of them, the ones that differed with no card copy into them (named in the log)", ""},
	{"ua_heap_made_kib", "B", "KiB of the write-combined heap's buffers with unordered access made in the own heap's pool (VICTORY_CARD_UA_HEAP=1)", ""},
	{"ua_heap_copy_bytes", "B", "bytes the title's memcpy read out of those buffers (streamed out of the pool with =1, out of title memory with =check)", "reads without memcpy (plain loads) are not counted"},
	{"ua_heap_differences", "B", "=check (VICTORY_CARD_UA_HEAP=check): title locks and memcpy reads of those buffers while shaders' writes declared on their copy were not landed (named in the log; to be 0 before =1)", "plain loads; with =1 the own heap check's lag stands for it"},
	{"asking_submissions", "B", "VICTORY_POOL0_CENSUS: submissions whose one asking had any range", ""},
	{"pool0_submissions", "B", "of them, with a range in the coherent graphics region (pool 0, 0x900000000)", ""},
	{"pool0_only", "B", "of them, with every range there (they stop asking with pool 0 taken)", ""},
	{"pool0_ranges", "B", "their ranges in the coherent region", ""},
	{"pool0_kib", "B", "KiB of those ranges", "a range is classed by its first page's region"},
	{"struct_answers", "B", "VICTORY_STRUCTURE_MEMORY=1: askings of memory.rs inside the ray-tracing structure block answered with no kernel", "a processor write into the block: only =check sees it"},
	{"struct_pages", "B", "pages of them", ""},
	{"struct_checks", "B", "=check: askings whose kernel answer was compared with =1's", ""},
	{"struct_misses", "B", "=check: pages =1 would have left that the kernel found written since taken (named in the log)", "the writer: the kernel names none"},
	{"lists_submitted", "C", "lists the title submitted", ""},
	{"lists_replayed", "C", "recordings our list threads replayed to the end", "lists replayed only in part"},
	{"calls_replayed", "C", "calls they replayed", ""},
	{"host_lists_submitted", "C", "submitted lists that were host lists already", "nothing counts it yet (fast/hostlists is to)"},
}

// Line is one port line read.
type Line struct {
	World         bool
	Frames        uint64
	Since         float64
	IntervalFrame uint64
	When          string
	Total         map[string]uint64
	Mean          map[string]float64
	// Totals since the start of the run, for RunRule's figures.
	Start map[string]uint64
	// The line's time stamp, if it had one.
	At    time.Time
	HasAt bool
}

// ansi matches the log's colour escapes.
var ansi = regexp.MustCompile("\x1b\\[[0-9;]*m")

// Clean takes the colour escapes out of a log line.
func Clean(s string) string {
	if strings.IndexByte(s, 0x1b) < 0 {
		return s
	}
	return ansi.ReplaceAllString(s, "")
}

// ParseLine reads a port line, or false if `s` is none.
func ParseLine(s string) (Line, bool) {
	i := strings.Index(s, "port conditions: world=")
	if i < 0 {
		return Line{}, false
	}
	l := Line{Total: map[string]uint64{}, Mean: map[string]float64{}, Start: map[string]uint64{}}
	l.At, l.HasAt = Stamp(s)
	for _, tok := range strings.Fields(s[i+len("port conditions: "):]) {
		k, v, ok := strings.Cut(tok, "=")
		if !ok {
			continue
		}
		switch k {
		case "world":
			l.World = v == "1"
		case "frames":
			l.Frames, _ = strconv.ParseUint(v, 10, 64)
		case "since_world_s":
			l.Since, _ = strconv.ParseFloat(v, 64)
		case "interval_frames":
			l.IntervalFrame, _ = strconv.ParseUint(v, 10, 64)
		case "when":
			l.When = v
		case "thin":
		default:
			if base, ok := strings.CutSuffix(k, "_since_start"); ok {
				if n, err := strconv.ParseUint(v, 10, 64); err == nil {
					l.Start[base] = n
				}
				continue
			}
			t, m, ok := strings.Cut(v, "/")
			if !ok {
				continue
			}
			n, err1 := strconv.ParseUint(t, 10, 64)
			f, err2 := strconv.ParseFloat(m, 64)
			if err1 == nil && err2 == nil {
				l.Total[k] = n
				l.Mean[k] = f
			}
		}
	}
	return l, true
}

// Verdict is a condition's state by the figures: "zero", "not zero" or
// "not known", with the figures that keep it from zero.
type Verdict struct {
	Cond, State string
	Why         []string
}

// Judge says for each condition whether the figures are zero. `v(name)` is a
// figure's value (a per-frame mean or a total), and `has(name)` whether the
// log says it at all.
func Judge(v func(string) float64, has func(string) bool) []Verdict {
	check := func(cond string, names []string, unknownIfOnly []string) Verdict {
		out := Verdict{Cond: cond, State: "zero"}
		missing := false
		for _, n := range names {
			if !has(n) {
				missing = true
				out.Why = append(out.Why, n+" not in the log")
				continue
			}
			if v(n) > 0 {
				out.State = "not zero"
				out.Why = append(out.Why, n)
			}
		}
		if out.State == "zero" {
			for _, n := range unknownIfOnly {
				if has(n) && v(n) > 0 {
					out.State = "not known"
					out.Why = append(out.Why, n+" (whether read is not known)")
				}
			}
			if missing {
				out.State = "not known"
			}
		}
		return out
	}
	a := check("A tables for draws", []string{"fresh_asked", "tables_made", "root_tables_made", "own_tables_read", "runs_bound", "slots_mirrored", "list_views_made", "places_served", "places_made"}, nil)
	// (Logs of builds before tables at fill have no fall-backs to count: only
	// judged where the line has them.)
	if has("tables_fell_back") && v("tables_fell_back") > 0 {
		a.State = "not zero"
		a.Why = append(a.Why, "tables_fell_back")
	}
	bw := check("B1 write watch asked", []string{"watch_asks", "unwatched_asks", "announced_partial", "announced_misses", "tex_unannounced", "struct_misses", "announced_late", "announced_early"}, nil)
	bg := check("B2 title pages guarded", []string{"guard_blocks", "guard_blocks_tabled", "guard_faults", "seals_made", "card_only_closed"}, nil)
	// (A proof run's trip keeps the old means from acting, not from being
	// asked for: what it refused keeps its condition from zero.)
	if has("proof_asks") && v("proof_asks") > 0 {
		bw.State = "not zero"
		bw.Why = append(bw.Why, "proof_asks")
	}
	if has("proof_guards") && v("proof_guards") > 0 {
		bg.State = "not zero"
		bg.Why = append(bg.Why, "proof_guards")
	}
	// (With crate::landread's figure in the log, the bytes it finds unread count too.)
	b3 := []string{"landed_card_only", "landed_written_once"}
	if has("landed_unread") {
		b3 = append(b3, "landed_unread")
	}
	bl := check("B3 copied back unread", b3, []string{"landed_unknown", "landed_dynamic"})
	c := Verdict{Cond: "C host lists, no second pass", State: "zero"}
	for _, n := range []string{"lists_replayed", "calls_replayed"} {
		if !has(n) {
			c.State = "not known"
			c.Why = append(c.Why, n+" not in the log")
		} else if v(n) > 0 {
			c.State = "not zero"
			c.Why = append(c.Why, n)
		}
	}
	if has("lists_submitted") && has("host_lists_submitted") {
		if v("host_lists_submitted") < v("lists_submitted") {
			c.State = "not zero"
			c.Why = append(c.Why, "host_lists_submitted below lists_submitted")
		}
	} else {
		if c.State == "zero" {
			c.State = "not known"
		}
		c.Why = append(c.Why, "lists_submitted or host_lists_submitted not in the log")
	}
	return []Verdict{a, bw, bg, bl, c}
}

// Old lines: what builds before the port line print, per frame over a second
// or five, as far as they say the figures.
type oldPattern struct {
	re    *regexp.Regexp
	names []string
	scale []float64
}

var oldPatterns = []oldPattern{
	{regexp.MustCompile(`descriptor tables per frame: ([\d.]+) tables made afresh asked by draws, ([\d.]+) of them the list's own again, ([\d.]+) made \([\d.]+ holding a constant buffer\) with ([\d.]+) slots, [\d.]+ of those copied from views the list made before; [\d.]+ root views bound as tables, ([\d.]+) made`),
		[]string{"fresh_asked", "fresh_again", "tables_made", "table_slots", "root_tables_made"}, []float64{1, 1, 1, 1, 1}},
	{regexp.MustCompile(`views of lists' tables per frame: ([\d.]+) made`), []string{"list_views_made"}, []float64{1}},
	{regexp.MustCompile(`tables of the title's own slots per frame \([^)]*\): ([\d.]+) read by draws`), []string{"own_tables_read"}, []float64{1}},
	{regexp.MustCompile(`asking about title memory per frame, all threads: ([\d.]+) kernel askings over ([\d.]+) MB \([\d.]+ ms, [\d.]+ pages of 4 KiB found written, ([\d.]+) askings refused\).*?; ([\d.]+) blocks made read-only`),
		[]string{"watch_asks", "watch_kib_walked", "watch_refused", "guard_blocks"}, []float64{1, 1024, 1, 1}},
	{regexp.MustCompile(`copies per frame: [\d.]+ submissions; [\d.]+ title copies [\d.]+ MB; ([\d.]+) refreshes ([\d.]+) MB.*?; ([\d.]+) guard faults;`),
		[]string{"refreshes", "old_refresh_range_bytes", "guard_faults"}, []float64{1, 1e6, 1}},
	{regexp.MustCompile(`sealed copies \(VICTORY_SEAL_COLD, on now\): [\d.]+ copies of [\d.]+ MB are sealed; per frame: ([\d.]+) refreshes answered by a seal \([^)]*\), ([\d.]+) copies sealed \(([\d.]+) MB, [\d.]+ ms\), ([\d.]+) seals broken by a write of the title's, ([\d.]+) by a write of ours`),
		[]string{"seal_answers", "seals_made", "seal_bytes", "seals_opened", "seals_opened"}, []float64{1, 1, 1e6, 1, 1}},
	{regexp.MustCompile(`list calls translated by threads of ours per frame \(VICTORY_THIN\): ([\d.]+) in [\d.]+ ms \(all threads\), ([\d.]+) lists`),
		[]string{"calls_replayed", "lists_replayed"}, []float64{1, 1}},
}

// landRow is one cell of the account's [land] row: region.class=count/KB.
var landRow = regexp.MustCompile(`([\w.-]+)\.(card-only|written-once|read-back|dynamic|unknown|no-object)=([\d.]+)/([\d.]+)`)

// otherWatch is the [watch] row's cells of the region `other`.
var otherWatch = regexp.MustCompile(`(?:^|[ ;])other\.[\w-]+\.[\w-]+=[\d.]+/[\d.]+/([\d.]+)/([\d.]+)`)

// ParseOld reads the per-frame figures an old line gives (adding the cells
// of one figure that several groups give), or nil.
func ParseOld(s string) map[string]float64 {
	out := map[string]float64{}
	for _, p := range oldPatterns {
		m := p.re.FindStringSubmatch(s)
		if m == nil {
			continue
		}
		for i, n := range p.names {
			f, err := strconv.ParseFloat(m[i+1], 64)
			if err == nil {
				out[n] += f * p.scale[i]
			}
		}
	}
	if strings.Contains(s, "own buffer account [land]") {
		for _, m := range landRow.FindAllStringSubmatch(s, -1) {
			kb, _ := strconv.ParseFloat(m[4], 64)
			name := map[string]string{"card-only": "landed_card_only", "written-once": "landed_written_once", "read-back": "landed_read_back", "dynamic": "landed_dynamic"}[m[2]]
			if name == "" {
				name = "landed_unknown"
			}
			out[name] += kb * 1024
		}
		if len(out) == 0 {
			out["landed_unknown"] = 0
		}
	}
	if strings.Contains(s, "own buffer account [watch]") {
		walked := 0.0
		for _, m := range otherWatch.FindAllStringSubmatch(s, -1) {
			mb, _ := strconv.ParseFloat(m[2], 64)
			walked += mb
		}
		out["other_region_kib_walked"] = walked * 1024
	}
	if len(out) == 0 {
		return nil
	}
	return out
}
