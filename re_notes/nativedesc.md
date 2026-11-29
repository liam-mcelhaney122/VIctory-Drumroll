# Descriptors the port's way: what the title writes once, what it writes per draw, what we redo (`fast/nativedesc`)

Branch `fast/nativedesc` off `fast/drawbind` `b676976e9`, worktree `.worktrees/nativedesc`.
Every figure is marked **read** (in code or in the title's image, with where), **measured** (in a
named file), **derived** (from what) or **assumed**. Image offsets are of
`game_scarlett_master.exe` 1.0.2.1. Nothing here was run in the title by this branch.

## 1. The title's side

### 1.1 Where views are written (read, earlier notes checked against the decompiled export)

- The title has **one** view heap of 1,245,184 slots (read: run 4's log, `port_descriptors` and
  `descriptor::host` lines at 02:04:50-52; also `tables.md` 15). The host's view heap is capped at
  1,000,000 on this card: title slots `[0, 720,001)` one to one, 279,998 dynamic slots, the null
  slot (read, same log line `reach=720000 dynamic=279998`).
- Views are written by our device's `create_*` (the title calls them with a record address; our
  device writes a 32-byte record of ours: tag `vVIE`, then either a views-table index and
  generation (views of resource objects, samplers), or the view whole (constant buffers: address
  and size; views of placed memory: address and shape number), `descriptor.rs` 1157-1300, read).
  So the title's records are already ours; nothing converts the console's own descriptor bytes.
- The records a table is filled from are **holders' records**, written once per view:
  - holders outside the render context (run 0 at `ctx+0x40`, run 1 at `ctx+0x39c0`, run 2 at
    `ctx+0x5540`; record pointer at the holder's `+0x18`, `+0x18`, `+0x38`): 2,200-3,100 distinct a
    frame, 92 % also seen the frame before, a kept holder's record bytes never changed in two
    census runs (measured, `drawcensus.md` 6.3, run 2 of that census);
  - three fixed default records in the image (`image+0x75e7540`, `+0x75e7570`, `+0x75e7598`),
    taken for a null holder (read: the filler below);
  - the context's own holders (`ctx+0x321a0+n*32` graphics, `ctx+0x31d20+n*32` compute, run 2 at
    `ctx+0x7440+n*64`): their record is written **again in place for a draw** when the title makes
    a constant or a buffer view anew from bytes (`+0x4d9f200`, `+0x4d9f510`, compute twins
    `+0x4eecb40`, `+0x4eeccb0`; `drawcensus.md` 2, `bindholders.md` 1.1, read there).

### 1.2 Where tables are written (read)

- **Per draw, `+0x248c2a0`** (and `+0x32130`; compute `+0x248c6b0`): for each of up to three root
  table classes whose dirty bit is set, it takes `slots * 32` bytes from the frame allocator
  (`+0x2484aa0` / `+0x248ca60`, bumping down a 256 KiB block, `alloc.md` 1.3) and calls the filler
  once (`+0x248c413`, `+0x321d3`, `+0x248c7d3`; `tablefill.md` 1). Read again here in the
  decompiled export (`index.tsv`: `+0x4d9efd0` called only from the thunk `+0x4d9efc0`; `+0x248c2a0`
  calls `+0x2484aa0` and `+0x4d9efc0`).
- **The filler `+0x4d9efd0`** (read in the export, function of 529 bytes): for each layout entry
  (`layout+0x18`, three runs counted at `layout+0xb`, `+0xd`, `+0xf`), the holder's record pointer
  (or the default record) and **a plain 32-byte copy** (four qword stores) to
  `table + ((e >> 11) & 0x7fe0)`. For run 0 the "make anew" word `[ctx-0x12780+0x6200+n*2]` first
  calls `+0x4d9f1f0` (the own holder's constant made anew). Nothing else is computed.
- **Tables given from outside** (`+0x4fa8620(state, k, object)`: `[state+0x32160+k*8] =
  [object+0x10] + base`): persistent objects filled by a second filler `+0x4fd29e0` (callers
  `+0x102830`, `+0x123950`, `+0x4d5880`), 166-180 a frame (measured, `drawcensus.md` 6.3), copies
  through our device's `CopyDescriptorsSimple` (`bindholders.md` 10.3, read there).
- **Where in the heap**: tables made afresh lie in title slots 327,680 to 1,245,183, spread evenly;
  the title goes round those 917,504 slots about once a second (measured, `tables.md` 15,
  `VICTORY_TABLE_PLACES` run of 2026-11-26). The host mirrors 392,321 of them (43 %).
- **How many**: 4,600-7,700 graphics and 240-300 compute fills a frame, 36,000-53,500 slots
  (measured, `drawcensus.md` 6.3); 5,815-7,534 fills, 6.5 slots a fill (measured, `bh-s5t`,
  `bindholders.md` 10.26 and its run log 16:19:47-49 UTC). A filled table is not changed after its
  fill while a list that names it can run (census of every bind: 0, `tablefill.md` 1; `bh-m1`,
  `bh-l1`: 0 stale records beyond card-only promotions, `bindholders.md` 10.2, 10.29).
- **Distinct against built**: first binds of a table by a list and fills are about one to one
  (8,400 against 6,700-9,500 a frame, derived in `tablefill.md` 2 and 5.1). A table is bound by
  one list for a few draws. The census of tables made afresh found 3,500 distinct sets of views
  among 5,500 tables made (measured, `tables.md` 16), so a set of views does repeat, but at
  another ring address each time.

### 1.3 So: is "written once" possible for this title? (derived from 1.1 and 1.2)

**For views, yes; for tables, no, and the title does not do it either.** The title's own model is
already the PC port's model: descriptors are made once where a view is created (the holders'
records), and every draw's table is a fresh copy of those records into a ring of 917,504 slots,
the way a PC renderer copies from a CPU-only heap into a shader-visible ring with
`CopyDescriptors`. What a native form can reach is therefore "one host descriptor per view, made
once; one descriptor copy per table slot at the fill or the bind; the bind sets an offset", not "a
table written once and bound by offset for the rest of its life". A table's identity does not
survive the ring: the same set of views comes back at another address.

Where a hook or patch could tell us "this table is that persistent set again": only for the
outside tables (`+0x4fa8620`'s object, persistent; about 170 distinct a frame), which bindholders'
`VICTORY_BIND_OUTSIDE` already keys by object. For the filled ones the only identity is the list
of holder pointers the layout names at the fill (`+0x4d9efd0`'s loop), which is what bindholders'
runs already key on.

## 2. Our side (read in `crates/victory-gpu`)

### 2.1 The three kinds of work, separated

| kind | where | per what | figures |
|---|---|---|---|
| **converting a record into a host descriptor** ("making") | `descriptor/host.rs` `make_twinned` (buffer: `shadow::find`, `view_home`, the description, the driver; texture: `resource::host_copy`, levels on demand, the driver), called from `HostHeap::mirror` (a title slot whose record changed), `make_listed` / `make_listed_all` (a table made afresh: per recording, `ListViews`), `make_at` | per **slot** (mirror) or per **(list, record)** (ListViews) | own entries mirrored 13,950 a frame at 1.69 us (23.6 ms); views of lists' tables made 5,700-6,300 a frame (run 4 log, 02:06:26-29); of a made buffer slot about 2.4-2.8 us, the making about 1.3-1.5 us of it (driver 0.47-0.68, before the driver 0.86), the rest look, note, keep, put (measured, `viewstore.md` 3, `vs-ab1`) |
| **finding an equal table again** (hashing) | `draw.rs` `State::tables`: own tables by `own_table` (hash of the records), made-afresh tables by `RecordHash` of every record (`draw.rs` 5574-5586), `OwnTables::ready`, `known_ready`, `bindsplit` (`VICTORY_BIND_SAME`) | per bind, per stage | keys 1.6, own checked 4.0, own tables 2.6, again 0.9, own skipped 6.1 ms (11-27 line) |
| **making views readable** (unified memory) | `readable`, `readable_noted`, `known_ready` (buffer copies refreshed, textures uploaded and put in the read state; `ListViews` / `listed.ready`; the list's epoch throws it away at every texture transition and copy) | per (list, view, epoch) | own entries made readable 18.1, made-afresh made readable 10.8 ms (11-27 line); with binding by holder 20-28 ms of 42 (`bindholders.md` 8) |

(The 11-27 line is `bench\20261127-114322-vs-store\run.log` 16:45:15, another switch set; run 5's
split will replace it.)

### 2.2 Why each exists

- Making per slot: the host heap mirrors the title's slots index for index, and the ring hands a
  slot a new record every time round, so a slot's record changes about once a second; each change
  is a making from scratch (`HostHeap::mirror`'s quick path only skips a slot made from the same
  record). A view used in ten slots is made ten times.
- Making per list: `ListViews` are a thread's CPU-only views per recording; cleared at the next
  recording (or, with `VICTORY_FRAME_VIEWS`, at the next frame or host copy let go). A view used by
  ten lists is made ten times.
- Why a making is not a pure function of the view: a buffer view names whichever host copy of
  title memory answers for its range now (`shadow::find`, `view_home`), which changes when copies
  are let go (`host::copies_gone`, 19.5-28.9 a frame, measured `bh-s5t` line), when a buffer goes to
  the card (`cardonly::promotions`), when another buffer object comes over the memory
  (`shadow::answers_moved`); a texture view names its host copy, which may not exist yet (lazy
  textures), shows levels from the first that has memory (`tiles`), or was made whole from the
  store (`prefilled`). That dependency is unified-memory work, not the descriptor model.
- The per-slot bookkeeping after a making (about 1.1 us a slot, `viewstore.md` 4): the slot's lock
  and the views lookup (look), the texture queue and stride table (note), the slot's hold of its
  resource (keep), the copy into the heap (put). It exists for the texture pass and for shaders
  that pick buffers by index, and because the card may still read the old resource.

## 3. The design (derived; stage A built, see section 4)

### 3.A Views host-ready once: one host descriptor per view, copied into every slot that names it

- **What**: a store of host descriptors in a CPU-only heap of ours, one place per (record, form),
  direct-mapped by the record's 64 bits (no hash map, no stripe lock: a small mutex per cell), kept
  while nothing a making depends on moved: `copies_gone + promotions + answers_moved + forgets`
  (bindholders' rule, checked by its runs: 0 differences in `bh-m1`, `bh-l1`) plus a count of ours
  for what none of those says (a texture made whole from the store). Every `make_twinned` of a
  slot (`mirror`) or of a list's view (`make_listed`, `make_listed_all`) asks it first; a hit is
  one descriptor copy (and the twin's), the hold of the resource the place holds, nothing else.
- **What it removes**: makings of a view already made at the same epoch, across slots, lists and
  threads. Of about 20,000 makings a frame (13,950 mirrored + 5,700-6,300 listed), the views a frame
  has are about 8,000-10,000 (derived: 2,200-3,100 outside holders, the own holders' views made
  anew, 3 defaults; bindholders' store, keyed alike, made 7,800-8,600 a frame in `bh-s5t`); so at
  most about 10,000-12,000 makings a frame, at 1.3-1.5 us, **12-18 ms of the list threads a frame
  at most** (derived), less the store's own cost (one cell and one copy, perhaps 0.1-0.2 us a
  hit: assumed, the line measures it) and less what the epoch costs in hits (a host copy let go
  20-29 times a frame invalidates every place; `VICTORY_FRAME_VIEWS`, a per-thread cache under the
  same rule, kept only 2,600-4,500 of 9,400-13,700 views a list needed, `tables.md` 10). It does
  not touch the bookkeeping after a making (look, note, keep: about 1.1 us a slot) nor readiness.
- **Correctness**: a place is served only for the same record words, the same view (compared
  whole), the same form (twin wanted, twin made in the thread's staged place: `move_raw` only acts
  there), and the same epoch read before its making. The place holds the resource its descriptor
  names, so a hit can never name a freed resource. Constant buffers and samplers are not placed.
- **Check**: `VICTORY_VIEW_PLACES_CHECK=<n>`: every n-th hit makes the view the old way into the
  caller's destination as well and compares the bytes (view and twin) and the resource with the
  place's; differences counted and the first logged; the old making is what the slot gets.
- **Memory**: 2 descriptors a cell (64 bytes on this card), 65,536 cells by default: 4 MiB of a
  CPU-only heap; up to that many resources held, swept when stale.
- **Work**: one module, four call sites, one line in `texture.rs`. Small.

### 3.B Tables known by identity from the title's side

Built already by `fast/bindholders` (`VICTORY_BIND_HOLDERS` with from-holders, no-compare,
outside, at-record, late, ahead; in `fast/combined`, unset): the fill hook keys a run by the
holders the layout names; a bind copies the run with one `CopyDescriptors`. Measured: list threads
x0.83-0.91, frame x0.97-0.99 (`bindholders.md` 8, 10.19); the fill at the hook cost the title's
workers 52-64 ms a frame (8.7-9.9 us a fill), made late 4.1-4.6 us a fill on the title's threads
and 5.4-7.2 us a run on ours (10.29). Its store lookup ((holder, 32 bytes) in a hashed stripe, a
per-thread front, a cell by record address) is where the run's time goes: "finding what the slots
show" 31-38 ms of 52-57. **With 3.A, a run's making is a cell and a copy per slot**; that is where
3.B should be taken up again, not before. Correctness conditions are those it already checks
(rewritten tables: a newer fill replaces the run; late lists: the allocator does not hand an
address out again before its lists ran; heap size: runs go to dynamic slots; constant buffers:
root views, `VICTORY_ROOT_CONSTANTS=2`).

### 3.C Readiness kept across lists

Readiness is per (list, view, epoch) because a list's epoch moves at every texture transition and
copy in it, and because a host copy's refresh is asked of the list that reads it. The port's form
is per resource: a resource's state changes where the title really changes its use, and a buffer's
copy is current because the title's writes land in it (P1/P2: `fast/ownheap`, `fast/ownbuffer`,
`VICTORY_OWN_RESOURCES`). By the figures it is as large as 3.A (18.1 + 10.8 ms in the 11-27 line;
20-28 ms with binding by holder), but it is the unified-memory work other branches own; what this
branch can do is not redo it where the list already did it (`VICTORY_READS_ONCE`,
`VICTORY_MOVED_ONLY`, `VICTORY_BIND_SAME` exist). Not built here.

### 3.D Which is largest, which first

By the 11-27 line: making (3.A's target) about 37.6 ms (23.6 mirrored + 14.0 looked up for tables
made afresh), readiness (3.C) 28.9, finding again (3.B's target beyond 3.A) about 15. 3.A is the
largest piece this branch owns, it is small to build, it can be alternated in one run, and it is
what makes 3.B's runs cheap; so it is first. None of it is promised to move the frame: the path
the present waits on holds 6.52 ms of "indirect: the bind" (run 4), and three earlier fixes of tens
of milliseconds of thread time moved the frame by a few percent or not at all.

## 4. Built: `VICTORY_VIEW_PLACES` (stage 3.A)

Module `crates/victory-gpu/src/viewplace.rs`; `descriptor/host.rs` `make_placed` (wraps
`make_twinned`) at the four makings that know their record: `HostHeap::mirror` (a slot of a draw),
`mirror_buffers`, `make_listed`, `make_listed_all`; `texture.rs`: a texture made whole from the
store moves the places' epoch (`viewplace::changed`: none of the layer's counts said it);
`draw.rs` `table_line`: the frame line.

- Switch `VICTORY_VIEW_PLACES` (off by default; `crate::opted!` at every making, so
  `VICTORY_AB=<s>,VICTORY_VIEW_PLACES` alternates it). Off: one `opted!` a making, nothing else.
- Store: a CPU-only view heap of two descriptors a cell, 2^16 cells unless
  `VICTORY_VIEW_PLACES_CELLS` (4 MiB at 32 bytes a descriptor); direct-mapped by the record's two
  words and the form; each cell a mutex held only to compare and copy, never while a view is made.
- Served when: the same record words, the same form (twin wanted; twin in the thread's staged
  place), the same view (compared whole), the same epoch as at the making (`copies_gone +
  promotions + answers_moved + forgets + ours`, read before the making). Not placed: constant
  buffers, samplers, makings whose destination is not in a heap the card does not see.
- A place holds the resource its descriptor names, and is let go after 4 unused frames or once its
  epoch is stale (a sweep of 256 cells every 256 makings a thread), retired through
  `host::retire_resource`. Why 4 frames: the layer lets a buffer window or a texture copy go only
  when nothing but the copy holds its resource and it was idle 4 frames (`shadow::let_go_idle`,
  `resource::let_go_idle`); a place kept longer would keep copies alive that would have gone.
- Check `VICTORY_VIEW_PLACES_CHECK=<n>`: every n-th hit on a thread is made the old way into the
  caller's destination; view bytes, twin bytes and resource compared with the place's; counted, the
  first of each logged; the old making is what the caller gets.
- Line: `view places per frame (VICTORY_VIEW_PLACES now on|off): asked, served by a copy, made and
  placed; missed: empty cell, the same view at another epoch, another view in the cell; not asked;
  places swept; the epoch moved n times; check: compared, bytes, twins, resource, not made`.
