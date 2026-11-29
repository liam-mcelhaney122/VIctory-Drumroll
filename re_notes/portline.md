# The port's conditions line, our upload arenas, processor-only memory (`fast/portline`, 2026-11-28 night)

Marks: **read** (code at `fast/combined` `5da77eb12`, file:line), **measured** (named file),
**derived** (from what), **assumed**. Nothing here was run in the title.

## 1. The line (`crates/victory-gpu/src/portline.rs`)

Printed by the meter thread every five seconds (`host.rs`, with the other five-second lines) and
at a run's end (`pipeline::save_pipeline_cache`; a bench run never gets there: its last
five-second line is its end figure). Form:

```
port conditions: world=1 frames=N since_world_s=S interval_frames=n thin=1 | A name=total/mean ... | B ... | C ... | when=every_five_seconds
```

`total` counts from the world's first frame (the first frame with 500 draws or more, the rule
of `capture::frame_drew`, here always on; the line "port conditions: the world began" marks it);
`mean` is per frame over the interval since the line before. Counters: per-thread cells written
only by their thread (load and store, no locked add), summed by the line's thread; exact.

| figure | counts (read at) | cannot see |
|---|---|---|
| A fresh_asked / fresh_again / tables_made / table_slots / root_tables_made / own_tables_read | `draw.rs` `table_count`, the same events as the per-second "descriptor tables" lines | paths `fast/nativedesc` adds (`VICTORY_VIEW_PLACES`) until it counts them |
| A runs_bound | `State::tables`, a holder run bound (`bindholders`) | |
| A slots_mirrored | `HostHeap::mirror(.., for_draw = true)` calls plus slots `mirror_buffers` made | heap-sync mirroring (records the title copied as bytes) |
| A list_views_made | `make_listed`, `make_listed_all` (the `FRAME_VIEWS[0]` sites) | |
| B watch_asks / watch_kib_walked / watch_refused | `watch::kernel_written`, every `GetWriteWatch` | how much of the walk was asked for |
| B unwatched_asks / unwatched_kib | the tripwire in `kernel_written` | |
| B guard_blocks / guard_blocks_tabled / guard_faults | `protect_alias`, `protect_views`, `protect_here` (tile table), `open_faulted` | diagnostics' guards (`readsites`, `writers`, `ownres` check, `cardua`), counted apart: seals, card-only |
| B refreshes / refresh_bytes | `Prepared::update` (host.rs), bytes copied | texture refreshes (own path) |
| B landed_{card_only, written_once, read_back, dynamic, unknown} | `watch::landing`, by `port_classes::class_at` | whether unknown or dynamic bytes are read |
| B seals_made / seal_bytes / seal_answers / seals_opened | `seal.rs` beside `MADE[0..2]`, `OPENED` | |
| B card_only_closed / card_only_bytes | `cardonly.rs` after a closing | |
| B arena_kib_walked / arena_refreshes / arena_refresh_bytes | askings and refreshes touching our upload arenas | |
| B ours_kib_walked | askings touching any allocation of `upload::reserve` (arenas, `memory.rs` directory and arenas) | |
| C lists_submitted | `queue.rs` `execute`, non-null lists | |
| C lists_replayed / calls_replayed | `list/thin.rs` `Recording::run` | lists replayed only in part |
| C host_lists_submitted | nothing yet (0); `fast/hostlists` is to add | |

Reader: `tools/bench/portline` (`go run . -log run.log`). Verdicts: A zero iff every A figure but
the two sub-counts is 0; B1 watch_asks + unwatched_asks; B2 guard figures + seals_made +
card_only_closed; B3 landed card-only + written-once (dynamic or unknown > 0 makes "not known");
C lists_replayed = calls_replayed = 0 and host_lists_submitted = lists_submitted.

## 2. Run 4 by the old lines (measured, `20261128-210448-combined4\run.log`, reader `-old`)

Unweighted mean of per-second lines from the world line on (heavy and quiet stretches together,
so higher than the inventory's quiet-stretch figures). A: 3,700 fresh tables asked, 2,559 made
(16,170 slots), 1,661 one-view root tables, 6,380 own tables read, 4,461 list views a frame;
mirror and holder-run counts are in no old line. B: 198 kernel askings over 794 MiB a frame
(16.6 refused); 109 blocks guarded, 47.7 guard faults; 3.8 seals made, 4,345 answers; landed
68 KiB card-only and 4.8 KiB written-once a frame (both "nothing reads it" by class), 341 KiB
read-back, 697 KiB unknown. C: 213 recordings and 24,820 calls replayed a frame. Every
condition: not zero.

## 3. The region `other` is not (only) the upload arenas (derived; checked by the next run)

The inventory (W3) took the 284 MB a frame walked in the account's `other` region to be the 15
upload arenas. Against it: each arena is its own 4 MiB `VirtualAlloc2` (read: `upload.rs`), so a
joined asking across two is refused and split, and no asking over an arena walks more than 4 MiB;
run 4's `[watch]` row has `other.card-copy.other` at about 30 MB asked about per asking, and
`other.none.other` 8 askings over 320 MB in one sample (measured, the 02:07:30 line). `memory.rs`
takes write-watched memory from `upload::reserve` too: the directory of title memory by address
(2^21 entries of 8 bytes = 16 MiB, read: `memory.rs:227`, `MEMORY_PAGES` in
`victory-shader/src/emit/shader.rs:78`) and 64 MiB arenas (`memory.rs:393`), both card copies
(`shadow::by_address`). Those fit 30-40 MB askings; the upload arenas do not. So the 284 MB is
most likely `memory.rs`'s, which `VICTORY_UPLOAD_OWN` does not touch. The new line tells them
apart (`arena_kib_walked` against `ours_kib_walked`).

## 4. `VICTORY_UPLOAD_OWN` (off by default)

`1`: an arena is allocated without `MEM_WRITE_WATCH` (and put in the tripwire's set), opened as a
host heap on its own pages (`OpenExistingHeapFromAddress`, whole allocation), and the copy the
layer keeps for it (`shadow.rs`, the lookup that makes a title buffer's copy) is a buffer placed
over it (`Shadow::placed`, the form of `port.rs`): refreshes and sends do nothing for it. The
title keeps the same processor address in [4 GiB, 2^37); the card reads the same pages at the
placed buffer's host address, through every path that finds copies (root views, tables, indirect
arguments, the directory by address). `check`: in place but still watched. A refused opening
leaves a copy (logged); with `1` that copy's askings are the tripwire's and copy whole.
What `allocate_upload` puts into the stream (read: `list/thin.rs` about 574 and 764): one `UPLOAD`
op carrying the block, so its ownership goes with the recording to the host list (freed with
`Detached` once the list ran, read: `list.rs` 190-199). It stays: in place the block must live
until the card read it. The op resets `before`, so an indirect execution after it is not
"following" one; that is the list path's (`fast/hostlists`), left alone.

## 5. `VICTORY_UNWATCHED_CPU` (off by default)

Rule (`xmem.rs` `processor_only`): XMem flags' low two bits `XMEM_CPU` (1) and no GPU protection
bit (0x800-0x40000). Source: the kit's `xmem.h` lines 59-61 (`XMEM_CPU` 0x1, `XMEM_GRAPHICS` 0x3,
`XMEM_GRAPHICS_32BIT_ADDRESS` 0x7) and line 32 (`PAGE_GRAPHICS_NOCACHE`). Run 4's regions by it:
`0x9b4c00000` (20 MB) and `0xabce50000` (33 MB), 0x4 / 0x181, processor only; `0x998800000`
(194 MB, 0x22004 / 0x183) and `0xaaea00000` (4 MB, 0x2004 / 0x283) are graphics memory the
card may read, so they stay watched. Tripwire: an asking of an unwatched region is counted
(`unwatched_asks`), named in the log (first 16 and at powers of two), and answered "every page
written" if it lies in the region (refused if it crosses into other memory, as the kernel would).
A whole release takes the region out of the set.

## 6. `memory.rs`'s memory out of the watch: `VICTORY_MEMORY_ANNOUNCED` (off by default)

Who asks, and why (read): `Memory::bring_up` (`memory.rs` about 746) calls `Shadow::refresh`
over the directory's whole span (16 MiB) and over every arena (64 MiB each) for every list that
reads memory by address; the copies are `shadow::by_address` card copies whose processor side is a
separate staging buffer, so a refresh asks the write watch which pages of our memory changed to
copy and send only those. That memory is written by nobody but `memory.rs` itself: the directory
by `fill`/`close` (`map`, `hold`, `opens`) and the zeroing in `gone`; the arena pages by `take`
and by `bring` (`merge`). Before this branch only `take` (and `place`'s entry) announced, through
`watch::wrote`, which the journal drops unless a submission's asking stands (`watch.rs` `wrote`):
not a record a refresh can be answered from.

What is done: every one of those writers calls `watch::announce`; the memory comes from
`upload::reserve_announced` and is noted in `watch::ANNOUNCED`; `kernel_written` answers an
asking wholly inside it from the parts announced since the last asking of those pages (`1`: the
memory is allocated without the watch and the kernel is never asked; an asking that crosses into
other memory is refused, as the kernel would refuse it, counted `announced_partial` and named).
`check` keeps the watch, asks the kernel, and compares: a 4 KiB part the kernel found and no
announcement (nor a landing there) covers is a miss, counted `announced_misses`, the first ones
named by address and offset in the region; the kernel names no writer, so "named" is the place;
the answer given is the kernel's joined with the announcements. Port line: `announced_answers`,
`announced_kib`, `announced_partial`, `announced_writes`, `announced_checks`,
`announced_misses`, `announced_extra`; with `1`, `ours_kib_walked` minus `arena_kib_walked` is
the walk left over this memory and should read 0.

What the next run must confirm: that `ours_kib_walked` (without the switch) is about the old
`other` row's 278 MiB a frame and `arena_kib_walked` small, which settles section 3; with the
switch, `ours_kib_walked - arena_kib_walked` 0 and the picture whole. The account's `[watch]`
text now says that a kernel asking is booked whole to its first page's region (a per-region split
was not done: region boundaries are not cheap to walk per asking).

## 7. Revision after combined6 (2026-11-29)

Run 6 (measured by the coordinator, `combined6-*.txt`): `ours_kib_walked` 494 MiB a frame of
804, `arena_kib_walked` 0: section 3 holds, the old `other` row is `memory.rs`'s memory.
`announced_misses` 0 over the film, two misses 0.15 s before the world: the first askings of a
64 MiB arena (1,018 pages) and of the 16 MiB directory (256 pages, 4,094 parts).

**The misses' cause (measured on this PC, test `upload::tests::the_first_touch_of_fresh_memory_is_reported_written`):**
fresh committed watched memory is reported unwritten while untouched, but every page that is
first touched, by a read too, is reported written (a 4 MiB region read whole: 1,024 of 1,024
pages). Whole regions were "written" on their first asking with no write: the refresh reads
them. **Fix**: in the check form `upload::settle` touches each page once and resets the watch
when the memory is reserved, so the comparison starts with writes only (same test: a read after
settling reports 0 pages, one write 1). Off form unchanged. **Why `=1` is right for those first
askings anyway**: their bytes are zeros, and the copy's card side and staging are committed
resources made without `CREATE_NOT_ZEROED` (`host.rs` `uav_buffer_once`, `shared_buffer_once`),
which Direct3D 12 zero-initialises; announcements alone send nothing for them, and nothing
needs sending.

**Start totals**: `RUN_RULE` (`unwatched_asks`, `announced_partial`, `announced_misses`,
`tex_unannounced`) are printed since the start in ` | S name_since_start=N`; the reader judges
them by these. `tex_unannounced` (fast/owntex's check miss) is now in the B1 verdict.

**The close**: `lifecycle.rs` `window_proc` sees the harness's `WM_CLOSE` (passed on unchanged)
and prints "port conditions: the window was asked to close" and a port line
`when=at_the_close_request`; `bench.py` records `meta.close_posted_utc`. For older runs the
reader takes `-close` (the harness writes `world-window.png` right before it posts the close:
run 6's at 05:44:19.193Z, its log ends 45 s later). The reader prints frame time per interval with
the driver background line (busy at 1 ms a frame or more) and the stretches 21-113, 113-155,
178-close. Run 6 cut there: 50.2 ms (quiet 52.3) over 21-113, 46.0 over 113-155, 34.7 over
178-close (2 intervals only).

**`VICTORY_UPLOAD_OWN`**: a host copy of an arena is made only when a draw or dispatch names an
arena address on the card side (a root or table view, indirect arguments) or `memory.rs` maps a
page of it for a by-address reader; fills of root constants read upload memory on the processor
at the submission, no copy. Run 6's by-address line: 0 builds, "upload memory 0", 13 dispatches
reading by address. So in this film the switch only allocates the arenas unwatched (which then
nobody asks about). The in-place path is not dead for the title: a top-level structure build
reads its instances in upload memory (`memory.rs` `named_in_upload`), and a root view into
upload memory would make a copy. Kept, untested in the title.

**The joined asking over the directory and the arena** (derived by `fast/heapbufs`,
`re_notes/heapbufs.md` `df0cc3927`: the directory `0xb353c0000` + 16 MiB ends where the arena
`0xb363c0000` begins; the 8 MiB gap rule joins them, the kernel refuses, the range is halved).
Checked against the misses (read): the check form compares only an asking that lies wholly in
one announced region (`kernel_written`, `Some((region, true))`); the joined one goes to the
kernel, is refused (nothing reset, nothing compared) and its pieces, each inside one region, are
compared. So no comparison was made against a partial answer; the misses are the first-touch
reports (their counts are whole regions, as the test shows). But `=1` had a flaw the joined
asking exposes: an asking over announced regions side by side was counted `announced_partial`
(a run-rule tripwire) and refused, some 7.6 a frame by that note's count. Fixed (`8a4f6eb1d`):
a range wholly covered by announced regions together (`Ranges::covers`) is answered from the
announcements. With `=1` nothing asks the kernel about this memory at all: the first askings
take what was announced (their zero pages need nothing: the card side starts zeroed), a joined
one likewise. The port line's counting of refused askings (`watch.rs` about 742) is
`fast/heapbufs`'s change; not made here.

## 8. The sunset grade and the check that tests `=1` (2026-11-29, after combined8b and 8c)

The integrator measured (`re_notes/combined.md` 14.1-14.4 on `fast/combined8`): the sunset beach
shot (film 160-163 s) is graded more orange in runs 8, 8a, 8b (`=1`) than in 6, 6a, 7, 7w, 7c,
8c (`check`); 8b and 8c are one binary and one set but this switch; runs 2 and 4 (no switch) are
orange too.

**What can differ between `=1` and the old check, read in code (`watch.rs`, `memory.rs`):**
1. Joined askings over the directory and the arena after it: `=1` answers them whole in
   `ask_ahead_held`. The old check let the kernel refuse them; `ask_run`'s halves of one piece
   are not asked ("a piece alone is left to `writes`"), so no cut is ever noted
   (`whole == (true, true)` is never reached) and the same joined asking is refused at every
   submission that refreshes this memory; `ask_rest` then asks each region alone (compared there)
   under a later asking number. Same pages, same submission, no frame between.
2. The answers: old check = kernel's joined with the announcements; `=1` = announcements. Equal
   while no write goes unannounced; 8c `announced_misses` 0 since the start.
3. Seals: our copies are sealable in both forms (`seal::try_seal` takes the copy's state through
   `ask_now`, which `=1` answers from the announcements, so it is not refused as unwatched).
4. Landings into this memory: none possible without stores by address (0 builds, run 6's and 8's
   by-address lines); with one, `=1` would not send the landed bytes back up (they are on the card
   already) where the old check did.
5. `upload::settle` (check only, since `a7ef3beb6`): about 80 MB touched and made resident at
   reservation, before the world. Runs 6 and 6a had no settle and were not orange.
6. Timing on the submitting thread: the check walks 160 MiB a frame of this memory (8c
   `ours_kib_walked` 163,840 KiB a frame; 8b 0) and makes one more refused asking (8.55 against
   7.46 a frame).

**What this memory did in the films (measured, `run.log` of 8b and 8c):** `memory.rs`'s
by-address lines say 6 pages held in one arena, 4-6 looked at a frame, and bytes changed only in
the first window around the world's start (7.4 KB in 8b, 9.8 KB in 8c), 0.0 KB in every window
after it. `announced_writes` 0 since the world in both (the integrator's "announced no writes at
all" is that since-world figure; the writes there were at the world's start). So during the
film neither form had anything of this memory to send: the bytes it gives the card are the same
in both, and the frame times by five seconds at the shot are the same (160-166 s: 49 frames at
108-109 ms in both). **By the code and these counts, the switch cannot change the grade through
this memory's content; it changes timing (items 1, 5, 6).** A grade that follows timing fits runs
2 and 4 too. Not proven: no figure shows the grade's input.

**Point 3 (a later or an earlier answer under `=1`):** a write made before an asking and
announced after it would reach the card one submission later under `=1` than under the watch.
Every writer announces right after its write, on the same thread, under `memory.rs`'s lock; the
lists that read the bytes are submitted after that. No such path was found; the new check counts
it (`announced_late`), and its opposite (`announced_early`), instead of assuming it.

**The new check (`watch/oneform.rs`, `=check`):** the memory stays watched; every asking that
touches announced memory is answered as `=1` answers it, cut as `=1` cuts (whole inside one region
or inside regions side by side: the announcements; crossing into other memory: refused and counted
`announced_partial`). For the same range the kernel is asked allocation by allocation and the
answers are compared by 4 KiB part:
- a part the kernel found and the announcements (and landings) do not hold is a miss: counted on
  the line, in a table by region and asker (`crate::askcensus`'s tag) with the frames since that
  region was asked before (the write lies in them), and the part is made read-only (16 at once, 64
  in all) so that its next writer faults into `oneform::trap`, which notes the instruction and the
  return addresses and gives the part back (read-only again if a seal took it meanwhile);
- a missed part announced later is late (frames between, by 0/1/2/3+);
- an announced part the kernel finds written only at a later asking, no announcement between, is
  early (sent before the write, or a second write unannounced: the kernel cannot tell).
The caller gets both answers joined, so the run goes `=1`'s way (joined askings answered) and loses
nothing. Line: `announced_checks`, `announced_joined_checks`, `announced_misses`, `announced_late`,
`announced_early`, `announced_extra`, `announced_partial`, `announced_writers_caught`; the zero-
over-the-run figures in the ` | S` section. The tables at the close request and the run's end
("announced memory, the check of =1's answers ..."). Tests: an unannounced write under a joined
asking over two allocations side by side is a miss of the second region by its asker with its
window, its later announcement late by two frames; a range crossing into other memory refused; an
announced part written after its answer early; a guarded part's write caught with its address and
let through.

**What the next run's lines must show (with `=check`):** `announced_joined_checks` above 0 (the
joined askings are now compared); `announced_misses`, `announced_late`, `announced_early`,
`announced_partial` 0 since the start; `watch_refused` lower than 8c's by about one a frame (the
joined asking no longer refused). If the grade then is orange with `=check`, the timing account
weakens and the check's own flow is the suspect; if it stays as 7c's, timing remains the account.

**Point 4:** the logs on disk cannot name the grade's input: the capture folders hold per-draw
ops (tables, views, constants) only for frames 2, 6, 30 and 80 after the world's first. One figure
in the next run would: `VICTORY_CAPTURE_WORLD_ALSO` with two frames inside the beach shot (frames
since the world's first at film 160-163 s: about 2,780-2,810 in 8b's port lines, 2,685-2,700 in
8c's, so no one pair hits both: four, `2690,2700,2785,2800`, and the two whose pictures show the
beach are compared), and in a run of each form; the last
full-screen pass before the present names its tables (a 3D texture would be the lookup table),
constants and buffers, and the two runs' ops say which of them differ.
