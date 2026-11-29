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

- **Per draw, `+0x248c2a0`** (and `+0x32130`; compute `+0x248c6b0`): for each of **four** root
  table classes (the loop runs `0x8f3c` to `0x8f3f`, read again in the export 2026-11-29; corrected
  from "three") whose dirty bit is set, it takes `slots * 32` bytes from the frame allocator
  (`+0x2484aa0` / `+0x248ca60`, bumping down a block of the pool: 128 KiB in this title,
  `alloc.md` 3.1; corrected from "256 KiB", the default) and calls the filler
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
| **making views readable** (unified memory) | `readable`, `readable_noted`, `known_ready` (buffer copies refreshed, textures uploaded and put in the read state; the readiness a list keeps per view is stored beside its `ListViews` entry, `listed.ready`, but `ListViews` itself, and portline's `list_views_made`, count host descriptors made per list, row one; the list's epoch throws it away at every texture transition and copy) | per (list, view, epoch) | own entries made readable 18.1, made-afresh made readable 10.8 ms (11-27 line); with binding by holder 20-28 ms of 42 (`bindholders.md` 8) |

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

Also built (`21ec21efc`): the line `condition (A) per frame, descriptor work for draws' tables`:
host descriptors made inside `State::tables` (any making a draw's tables asked for: `mirror`,
`make_listed`, `make_listed_all`, `make_at`), copies from a view's place, tables made afresh in
dynamic slots, tables hashed by their records (`own_table`, the made-afresh key loop) and the
records read for it. Condition (A) of `plan.md` P.goal is all four at 0 (binding by holder counts
in its own line). Counted always; no switch.

## 5. The end form asked for (2026-11-28 about 21:40), read against the title

### 5.1 A record that names its place (possible; one title writer to keep apart)

- Our device writes 12 bytes of a record (`descriptor.rs` `record`: the tag and two words, into a
  slot "at least 16 bytes"); the title's fillers copy 32 bytes as plain memory (`+0x4d9efd0`,
  read); the second filler copies through our device's `CopyDescriptorsSimple`
  (`bindholders.md` 10.3). So the fourth word (bytes 12-15) is free in every record and is copied
  with it: **a place's index fits there**, written by `record` when the view is created. A reader
  checks the place's own copy of the two words (one load, no hash).
- Who else reads or writes record bytes (read): the compute maker `+0x4eeccb0` writes 16 raw bytes
  of the console's own form into a record on one branch (`bindholders.md` 1.1; never seen in the
  censuses, where every record was ours). Such a record has no place and keeps the slow path,
  counted. Our layer reads 12 bytes everywhere (`ownbuf::record_words`) and compares changed
  records as bytes in `sync_heaps`; a fourth word changes nothing there. **Not verified**: whether
  any translated program reads the view heap's memory as data. I know of none (the translator
  turns descriptor loads into host heap handles); check it in the translator before the word is
  used.

### 5.2 The ring maps by arithmetic only if the title's pool is made smaller (a title patch)

- Measured (`alloc.md` 3.1, census run of 2026-11-26): the ring of per-draw tables **is** the
  frame allocator's pool: 216 blocks of 128 KiB (4,096 slots each), title slots 360,448 to
  1,245,183. 87.5-92 blocks are taken a frame (101 at most), and the pool goes round in about 2.5
  frames. A block is taken again only after the card has passed the fence of the submission that
  carried its lists (read, `alloc.md` 1.3: `+0x5c280` under the pool's lock, `+0x24749d0` /
  `+0x1f75eb0` at submit). `tables.md` 15's "once a second" was read from slot parts and is
  superseded by this.
- The host's heap holds 1,000,000 views on this card; one to one would need 1,245,184. The ring
  alone is 884,736 slots. With the title's persistent slots below 360,448 mirrored, there is room
  for about 156 blocks, or about 148 with 33,000 dynamic slots kept for root views bound as tables.
- **The form that needs no table of ours**: patch the pool's block count (set in `+0x5c5ff00`:
  blocks `0x20` unless `[image+0xa943914]`, bytes of a block from `[image+0xa943910]`, read in
  `alloc.md` 1.1; this title sets 216 blocks of 128 KiB) down to what fits, for example 144 blocks
  (18 MiB, about 1.6 frames of the 11.2-11.8 MB a frame takes). Then keep host slot = title slot
  one to one up to the end of the smaller ring. The title's own fence then guarantees that a host
  slot is not written again before the card has read it, as it already does for its own memory.
  Cost: the title waits at a block's take whenever the card is more than about 1.6 frames behind
  (it already waits there, `alloc.md` 1.3). To verify first: that the view heap's slots past the
  smaller pool are used for nothing else, and how the pool's memory lies in the heap (the pool's
  base is the third placeholder of `+0x1e86440`).
- Without the patch: a map of ours from title block to host block, given at the take and given
  back when the host submission that carried the block's lists has finished. With 216 title blocks
  and about 150 host blocks, a take finds no host block whenever more than about 150 are in flight
  (about 1.6 frames). Those tables then go the old way (counted, so condition (A) fails then).

### 5.3 At the filler: the host table written by plain copies (agreed; no store)

At the existing return hooks of the three fill calls (`victory_loader::table_fill`,
`+0x248c413`, `+0x321d3`, `+0x248c7d3`), per named slot: the holder's record pointer (as
bindholders' `from_holders` does), the record's fourth word, the place, and one
`CopyDescriptorsSimple` into the host slot of the table's title slot. A place not ready at this
epoch gives a null now, and the bind's old path makes it (counted). Derived cost on the title's
threads: 6.5 copies and 6.5 cache lines a table, about 0.3-0.6 us (to be measured), against
4.1-9.9 us for bindholders' fill. Bindholders' time went to its hashed store of (holder, 32
bytes) and the views' lookups; **that store is not needed once a record names its place**, so I
agree with the coordinator's reading. A slot still needs a hold of its resource until the card has
read it: per host block, a list of the places' resources copied into it, dropped when the block is
given back (no lock a slot). Outside tables (`+0x4fd29e0`: about 40 fills a frame, about 170
distinct tables): our device's copies already see every slot write, and the copy comes from the
place there. Tables with constant buffers: constants are root views (`VICTORY_ROOT_CONSTANTS=2`);
their slots are null and need nothing.

### 5.4 The bind

The table's offset is the host slot of its title slot: arithmetic, nothing read. What stays per
draw is readiness (5.5), not descriptors.

### 5.5 Where (A) meets (B)

- **Which host copies are let go, and why** (read; the 19.5-28.9 a frame of `bh-s5t` are not split
  by kind in any log I found):
  1. buffer **windows** of title memory outside buffer objects (`shadow::let_go_idle`, the `LOOSE`
     table): let go when nothing but the table holds them, no slot views them, and they were idle
     4 frames and `IDLE_MS` (shorter in the RAM bands Watch and High). These are the copies behind
     views of placed memory, the largest class of slots (14,900-26,200 a frame, `drawcensus.md`
     6.3), in the title's heaps (the write-combined heap at `0x948a00000` is `fast/ownheap`'s);
  2. copies in place of memory that is about to show something else or be given up
     (`shadow::in_place_let_go`): the title remaps or decommits it (streaming pools);
  3. texture host copies idle 4 frames with nothing else holding them (`resource::let_go_idle`,
     `VICTORY_TEXTURE_SWEEP`): the memory policy of lazy textures;
  4. texture copies replaced by ones with more levels (`REPLACED`: mips streaming in);
  5. a title texture released (`resource.rs` drop): a real release.
  Kinds 1 and 2 go with memory owned on the card (B). Kinds 3 and 4 go with owned textures made
  whole once (ownres, tiles). Kind 5 stays, and is rare (0.5-5.5 a frame, `bh-s5t` "releases of
  viewed resources").
- **So (A) can be complete before (B) only if places are made again where a copy goes, not where
  a draw asks**: keep, per host copy, a list of the places that name it, and remake them on a
  thread of ours at the let-go (or drop the place and make it at the fill), so that no draw makes
  one. With (B), places stand for the view's life and the question goes away.
- **Readiness with every resource owned and its state tracked per resource** (derived from
  `draw.rs` `readable` and `listcost`): buffer refreshes go (the title's writes land in card
  memory), and texture uploads go (owned textures are written at the title's moments). What
  stays is a resource's state where its use changes (render target or depth to shader read,
  unordered access to read), plus the tested-depth read. That is per resource and per change, not
  per draw, if the transitions follow the title's own barriers or a per-resource last use. Whether
  the title's own barriers are enough to drive that is not read here (a question for stages C and
  B).

## 7. The proposed run (one, riding in a combined run; not made)

- Set: the combined run's own (run 5's `combined5-env.txt` or its successor), plus
  `VICTORY_VIEW_PLACES_CHECK=64`, and `VICTORY_VIEW_PLACES` named in `VICTORY_AB` (with other
  switches named there the phases cycle through their combinations: read by bit). The places can
  alternate: each making reads the switch, places made in an on phase are only served while their
  epoch holds, so nothing of an off phase depends on an on phase.
- Read, by bit, in the quiet-driver stretches:
  1. `view places per frame`: served by a copy against made and placed; misses by reason; the
     epoch's moves a frame; the check (compared; bytes, twins, resource, not made: **must be 0**).
  2. `condition (A) per frame`: host descriptors made for draws' tables, on against off (the fall
     is what the places took); copies; tables made afresh; tables hashed.
  3. The bind split's tables part and the indirect cost line's bind; the list threads' running
     time (`list::thin`); the path behind the present in the timeline windows.
  4. Private bytes and left to commit (a place holds its resource up to 4 frames).
  5. Captured frames of on and off phases at the same film places.
- What each outcome means:
  - check not 0: something a making depends on is not in the epoch; the first logged difference
    names the view; places stay off until it is in.
  - served small and "the same view at another epoch" large: the global epoch (copies let go 20-29
    times a frame) throws places away faster than views repeat; places help only with per-copy
    validity (5.5) or with stage B.
  - served large, makings for tables down, list threads unchanged: the making is not where the
    list threads' time is; the per-slot bookkeeping (look, note, keep) and readiness are, as
    `viewstore.md` 4 found for its store.
  - private bytes up by more than a few hundred MB: lower `VICTORY_VIEW_PLACES_CELLS`.
- The frame is read and reported, not expected to move: stage A is judged by the condition (A)
  line, and the places alone do not bring it to 0 (made-afresh tables and hashing stay until the
  ring form of 5.2-5.4).

## 8. Concerns about the existing code (separate from the result)

1. **`make_listed_all` with `VICTORY_FRAME_VIEWS`** (`descriptor/host.rs`, the `full` loop at about
   3404-3430): when the thread's views fill inside a table, `views.made.clear()` runs and new views
   are made from position 0 while `from[k]` of the table's earlier slots still point at positions
   that now hold other views. A wrong picture if that switch is ever on. Known since 11-26
   (`plan.md` W8 note) and still there. Sure (read).
2. **`host::copies_gone` is one count for every host copy** (`host.rs` 724-739, bumped by every
   `retire`, and by `levels_changed`): `ListViews::stays`, bindholders' store and these places all
   treat any copy let go anywhere as "every descriptor may be stale". Correct but coarse; it is why
   `VICTORY_FRAME_VIEWS` kept only about 30 % (`tables.md` 10). A per-copy generation would let each
   view's descriptor stand until its own copy goes. Sure of the coarseness, not of its cost.
3. **A texture made whole from the store did not move any validity count** (`texture.rs` at
   `copy.prefilled.store`): a descriptor made before it shows fewer levels; `mirror`'s quick path
   keeps such a slot until something else remakes it. I added `viewplace::changed()` there for
   the places only; whether slots made before need remaking too is not checked. Medium.
4. **`mirror(.., for_draw = true)` is also called by the heap passes** (`draw.rs` 1341, 3840-3884)
   and `mirror_after`: "for a draw" in the code means "now, not later", not "by a draw's tables".
   Counts that use it as "for a draw" mix the two (I count by `State::tables`' scope instead).
   Sure (read); naming only.
5. **Two notes disagree on how fast the ring turns**: `tables.md` 15 ("about once a second", from
   slot parts) against `alloc.md` 3.1 (the pool read whole: about 2.5 frames). Design work that
   took the first (the fold of 15) rests on the wrong figure. Sure (both read).
6. **The only cost split of the tables is a day-old line of another switch set** (11-27,
   `VICTORY_TABLE_COSTS`); this design's sizes and the earlier agents' rest on it. Run 5's split
   should replace it before anyone sizes stage A's remainder.
7. **`HostHeap::mirror` holds the slot's stripe lock through the making and `note_buffer`**
   (`descriptor/host.rs` 4142-4300), which takes the heap's `textures` mutex: title threads wait
   behind one another there (`bindholders.md` 10.29 measured 2-10 ms a frame). The places shorten
   the hold on a hit, not the design. Sure (read and measured by others).
8. **Places hold resources** (mine): up to `VICTORY_VIEW_PLACES_CELLS` resources for up to 4 frames
   after last use, which can delay `let_go_idle` by that long. Bounded, untested in the title.

## 6. Tests (measured, through the machine queue; logs in the session's temp folder `nativedesc-logs`)

Tested tip `e520ee2b5`: `fast/combined` `441269a81` merged (`adbb7a045`), `fast/portline`
`afb5b5adf` merged (`1404ed59f`), the places' two figures in the port-conditions line. Profile
`diag`, `--features diagnostics`, `tools/bench/drawbind/suites.sh`:

- victory-gpu: 869 passed, 0 failed, 50 ignored. None of the four known flaky tests failed in this
  pass. The five `viewplace` tests pass (the device test returns early without a host device; the
  log does not say which it did).
- The pass before, on `adbb7a045`: 860 passed, 1 failed: my
  `cells_lie_in_the_store_and_forms_part_one_key` (alone: 0 passed, 1 failed). It found a real
  defect: the cell hash let neither the form nor the record's second word reach the cell. Fixed by
  a full 64-bit mixer (`50b053f14`); the test now also covers the second word.
- victory-loader 105 + 2 + 1 passed; victory-hle 196 + 1 + 1 (+1 filtered run), 8 ignored.
- xtask: 7 passed, 2 failed, the same two as on the base: the policy check (scripts and data under
  `re_notes/drivercomp-scripts`, `mergedreads-data`, `ownres-scripts`, `tools/bench/*.py`, and
  now `tools/bench/portline/*.go` brought in by `fast/portline`) and switches named in other
  branches' notes that no source reads. The three switches of this branch are read in code.
- `go test` of `tools/bench/portline` (after adding the two figures): ok.
- `cargo build --profile diag -p victory --features diagnostics --bins`: exit 0.

Not tested: anything in the title.

## 9. Revision after run 6 and stage A2 (2026-11-29)

`fast/tablesfill` (A2) at `324a8468c` merged (`c09569763`). Figures are marked as in sections 1-8.

### 9.1 What run 6 says of the places (measured, `bench\20261129-003930-combined6\run.log`, 234 lines of `view places per frame`, means of the lines; `combined6-portline.txt`)

| per frame | mean | share of the askings |
|---|---|---|
| makings asked | 16,489 | |
| served by a copy | 9,684 | 58.7 % |
| missed, empty cell | 4,119 | 25.0 % |
| missed, the same view at another epoch | 1,292 | 7.8 % |
| missed, another view in the cell | 1,240 | 7.5 % |
| the epoch moved | 34.0 times | |

Check: 0 differences in every line (31,117 compared over the run, the coordinator's sum).

**The epoch's movers by reason (what the log can and cannot tell).** The epoch of run 6 was
`copies_gone + promotions + answers_moved + forgets + ours`; the line printed only the sum's moves.
What other lines give: host copies of textures let go 78,579 (6,780 MB) and made again 11,865
since the start (`copystat`, the last line); windows outside buffers let go **0** for the whole
run; staging buffers 807; copies closed card-only 0.01 a frame (`card_only_closed`, portline).
**Derived**: over about 6,000 frames of the whole process (5,063 since the world in 238 s, and
about 90 s before it), texture copies let go are about 13 a frame of the 34 moves; promotions are
nearly nothing; the rest (levels shown from another level, other buffer objects over memory,
resources released, the staging buffers' retires, which also move `copies_gone`) is not split
in any line of run 6. Not tellable from the log: how many moves each of those made, and how many
"empty cell" misses were places swept stale (the sweep of run 6 did not count why) rather than
views never made.

**What validity per copy (9.2) removes, derived:** the 7.8 % "another epoch" misses, as far as
they were caused by a copy other than the view's own (texture copies let go cannot be the view's
own copy while its place holds it: a copy is let go only when nothing else holds its resource);
and the part of the 25 % "empty" that was swept stale for the same reason. Not removed: views new
to the store (own holders' views made anew per draw at new addresses, part of the 25 %), and moves
of the remaining global counts. Item 4 (9.3) removes the 7.5 % "another view in the cell" except
when a set is full. So at most about 15 % of the askings plus the swept share, at least the part
of the 7.8 % that was not levels or answers; the new line splits it.

### 9.2 Validity per host copy (built)

- A place records the resource its descriptor names (the host copy's buffer or texture; what the
  making returns as held) and that resource's generation in a table of 2^16 counters by the
  resource's address; it is served only while that generation stands
  (`viewplace::Entry::valid`). `viewplace::copy_gone(resource)` moves it, called where a copy stops
  being what a making finds: a window let go (`shadow::let_go_idle`), an in-place copy taken out
  (`shadow::in_place_let_go`), a texture copy replaced by one with more levels (`resource.rs`, the
  `REPLACED` push, and its twin), a texture copy let go idle, a title texture released (and its
  twin), a texture made whole from the store (`texture.rs`, `prefilled`).
- What stays one count for every place (`viewplace::epoch`): promotions, other buffer objects over
  memory, placed textures shown from another level (`viewplace::levels_moved`, from
  `levels_changed` and `levels_changed_after`). These name memory, not a copy.
  `crate::descriptor::forgets` is no longer in it: a released resource's views get a new
  generation, so their records' words differ, and its copy's going is a `copy_gone`.
- A making during which any copy went (`GONE` read before and after) is not placed.
- Tests: `a_copy_gone_stales_its_own_places_only` (a copy going stales the places over it and no
  other; a place made after it stands; the epoch stales all) and
  `a_place_over_a_copy_stands_until_that_copy_goes` (on the device: served with its resource until
  `copy_gone` of that resource, then made again; another copy's place stays served; the fill copies
  the place made again). The check still compares the resource a making names with the place's, so
  a place that outlived its copy shows as "another resource".
- **What A2 had to change with it:** `fill_into` and `placed_bytes` now ask the place's own
  validity, not one epoch; `AtFill::Other` is gone (a set holds every live view, 9.3), so
  `HostHeap::fill_slot` maps `Empty` alone to `Slot::NoPlace`, and `Epoch` (stale: its copy went or
  the epoch moved) to `Slot::PlaceStale`. A2's bind rule is unchanged: its own `moves()` check
  (promotions and answers since the fill) already sends a moved table the old way.

### 9.3 No eviction between live views (built)

Places lie in sets of 4 ways, 2^17 places (32,768 sets) unless `VICTORY_VIEW_PLACES_CELLS`. A new
place goes to the view's own stale way, an empty one, or one not live (stale, or unused for 4
frames); when all 4 are live it is not placed and counted "set full". So "no place" at the fill is a
view not made since its copy came, or a full set, counted apart. Memory: 2^17 places x two
descriptors x 32 bytes = 8 MiB of a heap the card does not see, and 2^17 entries
(`size_of::<Option<Entry>>()` is logged at the store's making; about 170-180 bytes **assumed** by
the largest `View`), about 23 MiB: about 31 MiB in all. Derived load: about 5,000 places made a
frame live 4 frames, about 20,000-40,000 live places in 131,072 (a load of 0.15-0.3 a way); a set
is full when more than 4 live views fall into it, under 1 % of sets at that load (Poisson,
derived). Test: `a_live_place_is_not_put_out`. The record's bytes 12-15 are not used (A2 did not;
a set by a fixed calculation needs no index there).

### 9.4 The 892 MB (derived; not mine by the figures)

What the places hold, at run 6's size (2^16 cells): 4 MiB of descriptors, 2^16 entries (about 11
MiB), and the resources they hold for up to 4 frames after their last use. A held resource keeps a
texture copy from being let go (the layer lets go only copies nothing else holds) for those 4
frames longer: at about 13 copies let go a frame of 86 KB on average (6,780 MB / 78,579), about 52
copies, 4-5 MB. Windows were never let go in run 6, so holding them changed nothing. **Bound for
the places: about 20 MB at 2^16 cells, about 35 MB at 2^17, plus the let-go rate x 4 frames x the
average copy.** Run 6 also carried `VICTORY_OWN_HEAP=1` with `VICTORY_OWN_HEAP_MB=1024` (its pool
of 1,024 MB; `re_notes/combined.md` 11) and the texture check: the 892 MB (private median 22,786
against 21,894 MB) is the size of that pool, not of the places. Not proven: a run with the own heap
and without the places would say it; or the places' line now logs its own bytes at start.

### 9.5 Concern 2 of A2 (real; fixed)

**Read:** `HostHeap::mirror`'s quick look, `fill_slot`'s, `mirror_buffers`' and `quick_shows`
compared only the slot's record key; a slot made from a record before a buffer went to the card or
another buffer object came over memory kept its descriptor (the slow path too: `shown == key`
made nothing). Bindholders' check measured that such a descriptor can differ from a making after
the promotion (run `bh-check2`, 4 a frame, commit `33d7c17fa`; the mechanism, which copy
`shadow::find` gives after a promotion, I did not read to its end). Under A2's layout the slots
720,001 to 950,271 are title slots and go through that look. **Fixed:** each slot keeps
`tablesfill::moves()` from when its quick key was set (`quick_at`, 4 bytes a slot, 3.8 MiB for
the 999,999 slots); the quick look holds only while it stands (`quick_holds`), and a draw's look
at a buffer view made before a move makes it again. A pass's look leaves it (passes make no buffer
views). Test: `a_slot_made_before_a_buffer_moved_is_made_again_for_a_draw`. Residual race: a move
between a making and its quick key is taken for after it (the slot is stamped with the newer
value); the bind rule of A2 and the checks would see its effect.

### 9.6 Exact interval figures (built)

The places' counts are per thread, each written by its thread alone, and summed at the line (the
port line's way): exact for the line's interval up to a count being added while the line reads it.
The line now also prints copies gone, the epoch's movers (promotions, other buffers over memory,
texture levels) and the old `copies_gone` sum for comparison, and sweeps split stale and unused.

### 9.7 One branch for stage A, and the next combined run

`fast/nativedesc` now holds A2 (`fast/tablesfill` `324a8468c`), A3 (`fast/tablesrest` `5c0203e92`,
merged `e744fe8de`), `fast/combined` up to `959b163a8` (merged `bf07f1e08`; its only change
to the places, the sweep's size rule of `a334b29e4`, is kept in the sets, with its size bound per
place) and this revision. A3's outside tables reach the places only through `HostHeap::fill_slot`,
so they follow the per-copy validity and the moved-slot rule of 9.2 and 9.5 without a change of
their own.

Settings for the next combined run (on top of its own set): `VICTORY_VIEW_PLACES=1`,
`VICTORY_VIEW_PLACES_CHECK=64`, `VICTORY_VIEW_PLACES_CELLS` unset (2^17), `VICTORY_TABLES_AT_FILL`
and `VICTORY_TABLES_REST` as their notes ask, with their checks. Read: in `view places per frame`,
served against made, misses by reason (no place, the epoch moved, its copy went, another view),
"set full", copies gone and the epoch's movers by name; the check (must be 0, "another resource"
above all: a place that outlived its copy); A2's fall-backs "no place" and "place stale" against
run 6; the port line's (A) figures; private bytes against run 6 with the same own heap (the
store logs its bytes at start).

### 9.8 Tests of the revision (measured, through the machine queue)

- `db2d1171a` (the revision before the merges): victory-gpu 897 passed, 0 failed, 50 ignored;
  victory-loader 108 + 2 + 1; victory-hle 196 + 1 + 1, 9 ignored; xtask the two known failures;
  build exit 0.
- `e744fe8de` (with `fast/combined` and A3): victory-gpu 926 passed, 2 failed: the known
  `timeline::report::tests::real_waits_are_recorded_with_who_ended_them` (alone: failed too) and my
  `a_fill_copies_a_place_of_the_epoch_now_and_nothing_else` (alone: passed). Cause, mine: the
  test read the epoch after the making, and the places' device tests move the store's epoch
  (`changed`) in parallel. Fixed in `7659a4a8d` and `9dbdf1a6f`: epoch and copies gone read before
  the making, the device tests one at a time behind a lock.
- `9dbdf1a6f`: victory-gpu 926 passed, 2 failed, 50 ignored:
  `list::tests::pooled_lists_are_reopened_handed_out_and_freed_when_idle` (known; alone: passed)
  and `watch::tests::what_the_kernel_writes_through_is_not_guarded_for_another_view` (not mine,
  neither file is changed by this branch; alone: passed). The `viewplace` tests alone five times:
  11 passed, 0 failed each time. victory-loader, victory-hle, the Go reader, the build: as above on
  `e744fe8de` (loader 108 + 2 + 1, hle 196 + 1 + 1, go ok, build exit 0).
- `git merge-tree` of `fast/combined` `36113bba8` over this branch: no conflict.

## 10. Second revision after run 7 (2026-11-29)

Run 7: `bench\20261129-030510-combined7\run.log` (read-only), the binary of `fast/combined` with A2
and the places at 2^19 cells and the old global epoch. Figures marked as before.

### 10.1 What the fill's misses are (measured where said; the rest derived or read)

The fill's line of run 7 at 08:08:56 UTC (one line, measured): fills 6,787, slots named 51,880,
written from a place 11,466 (987 shown already), constant records 11,236, **no place 19,922**,
place of another epoch 9,257; 28.8 ms of the title's threads; binds 13,655, bound as filled 374.
The places line at the same place: 9,479 makings asked, 5,200 served, 2,874 made and placed;
missed: 2,562 empty cell, 1,427 another epoch, 207 another view; the epoch moved 494 times.

**What the log cannot tell**: the kind of a missed view, the memory it names, whether its key was
seen before, and whether its place was swept. Nothing in run 7 counts them.

**What the code and the image say (read):**
- The per-draw views of the context's own holders: `+0x4d9f200` (read again in the decompiled
  export today) takes memory of the frame allocator (`+0x4d9f3e0`), copies the constant's bytes
  there, and calls our device's `+0x230` (a view of placed memory) with the holder's own fixed
  record `[ctx+0x12780+0x1fa38+n*0x20]`, then returns the holder `ctx+0x12780+0x1fa20+n*0x20`; the
  filler `+0x4d9efd0` copies that record into the table right after. The view names memory of
  the pool at a new address for each draw: its key (address and shape) is new, our device writes
  its record once, and the first thing that asks for it is the fill. **So it never has a place
  at the fill**, whatever the store's size or validity. By the draw census of 11-27
  (`drawcensus.md` 6.3), views of placed memory are 14,900-26,200 slots a frame, two thirds of
  them not from outside holders: **derived**, this class is most of the 19,922.
- The rest of "no place": views whose first use in the store is a fill (a holder's view not drawn
  through the old path since its copy came), and places swept unused (4 frames).

**The census, built** (`VICTORY_VIEW_PLACES_CENSUS=1`, read once, off by default; when off a fill
miss costs one load of a once-read bool): at each fill-time miss (also at the early stop, 10.4),
the view's kind (texture, buffer of a resource, unordered texture or buffer, placed texture or
buffer, gone), its region (the owned buffer's account rows: the moved reservation's parts, among
them the pool; the tiled heap's two sides; the title's declared regions; below 4 GiB; other; and
"no address" for views of texture objects), the frames since our device wrote the record (same
frame, 1-3, 4 or more, not seen written: a table of 2^18 by key written in `descriptor::record`),
and what became of the key's place before (never placed, placed, let go stale, let go unused, put
out for another view: a table of 2^18 written by the store). A line `view places census of the
fills' misses per frame` beside the places line. Tested: the kinds it names without a resource
(`the_census_names_a_missing_view_and_other_kinds`); the tables are census-only.

### 10.2 Places made where the title creates a view (built, `VICTORY_VIEW_PLACES_AT_CREATE`)

- In our device's record write (`descriptor::record`, every `create_*`, on the title's thread),
  after the record is written and before the slot's mirror: if the switch is on (and the places),
  the view's place is made in the form the fill copies (no twin, the thread's staged place,
  `descriptor::host::place_at_create`). Nothing if a valid place stands already.
- For which classes the host resource is known then: whatever `make_twinned` can make at that
  moment. Buffers of any region (the pool, the own heap, the upload arenas, windows: the buffer
  lookup makes a window on first ask, so the window is made at the view's creation instead of at
  its first draw); textures that have their host copy. **Not known then**: a texture without its
  host copy (lazy textures: the copy is made at its first use; `VICTORY_LAZY_TEXTURES=0` makes each
  at the texture's creation). Such a making returns nothing and is counted "not made"; the view is
  placed at its first use as before.
- Lifetime: a place made at creation is valid as the per-copy rule says (9.2), and is kept while it
  is used, let go after 4 frames unused. How a place learns that its record died: it does not need
  to. A view's key is never asked again once its record is gone (a released resource's views get
  a new generation; a view named whole by its record, as these per-draw views are, has its own key,
  and the holder's record overwritten names another key), so the old place ages out within 4
  frames, its resource retired. A place is not swept while it is used (each fill and making sets
  its frame).
- Cost: one making a view on the title's threads where today the list threads make it per slot or
  per list (1.3-2.5 us a buffer view, `viewstore.md` 3-4). The line `view places made where the
  title creates a view per frame` gives asked, placed, there already, not made, and the ms of the
  title's threads (the processor's cycle counter around each).
- Not tested on the device here: a making at creation needs a title buffer or texture; the pieces
  it uses (`made`, `placed_now`) are tested (`a_probe_says_what_a_fill_would_find`).

### 10.3 Views created anew for every draw

As 10.1 reads: the title creates them in its holder's record (ordinary memory of the context), not
in a table's memory, and the filler copies them into the table. So the form is "a place made at the
`create_*`, which the fill copies", which is 10.2 for these views: neither the fill nor the bind
falls back for them once the switch is on, unless their host resource is not known at creation
(buffers always are). Condition (A) counts our conversion per draw: what remains for these views is
the title's own per-draw write and one making at it, as a PC port writes a descriptor per draw.

### 10.4 The fill's cost when the bind falls back (read; the early stop built)

Per slot the fill (`HostHeap::fill_slot`) takes the slot's stripe lock, looks at its quick key,
then the place's set lock and one descriptor copy; for a written slot also a hold of the resource
(the slot's own mutex, and the previous resource of that ring slot retired: a push on the host's
retire queue under its lock, at every written slot since a ring slot gets a new view each time
round), the stride table's word and view address, the buffer sets, the table mark, and a note.
51,880 slots a frame at 28.8 ms is about 0.55 us a slot. With 95 % of tables falling back, the
written slots of those tables are not thrown away wholly (their quick keys let the old path skip
them), but the holds, retires and notes of every written slot of a table that falls back are paid
twice in effect, and nothing stops a table at its first slot without a place.

**Built** (`VICTORY_TABLES_AT_FILL_STOP`, off by default, `opted!`): before any write, each named
slot is looked at (`HostHeap::fill_probe`: atomics and the place's set only: not ours, a constant
buffer, a slot a list has, shown already, a valid place, else no place or stale); at the first that
cannot be written the table is noted at every named slot with that reason and the fill returns.
Counted: "fills stopped at their first slot without a place". A table whose unwritable slot its
shader does not read was taken before and now falls back: the count of tables bound as filled says
whether that matters. Tested: `a_fill_probe_says_why_a_slot_would_not_be_written`.

### 10.5 What run 8's places line must show, and what the run after it should carry

Run 8 carries `cafebb880` (the integrator's word): per-copy validity and the sets, without 10.1-10.4.
Its places line must show "missed: its copy went" and "the epoch moved" small beside run 7's 1,427
"another epoch"; "another view" near 0 and "set full" small; the epoch's movers by name; the check
0. A2's fill line: "place of another epoch" (run 7: 9,257 slots) well down; "no place" (19,922)
about as before, since nothing in `cafebb880` places a view before its first fill.

The run after it should carry this branch's tip with `VICTORY_VIEW_PLACES_AT_CREATE` named in
`VICTORY_AB` (so the fill's "no place" and the title threads' cost of the making are read against
its off phases in one film), `VICTORY_TABLES_AT_FILL_STOP=1` for the whole run (or in the same
`VICTORY_AB`), and `VICTORY_VIEW_PLACES_CENSUS=1` (with the places at creation off the census names
what is missed; with them on, what is still missed). Read: the census line by kind, region, age and
history; the creation line's ms of the title's threads; the fill's no place, the tables bound as
filled and the fill's ms; condition (A)'s figures in the port line.

### 10.6 Tests (measured, through the machine queue)

Tested tip `02639c4ff`: `d124e04a8` with `fast/combined8` `7b4824135` merged (it already held
`cafebb880`). victory-gpu 943 passed, 0 failed, 50 ignored; the places' and the probe's tests alone
14 passed, 0 failed; victory-loader 108 + 2 + 1; victory-hle 196 + 1 + 1, 9 ignored; `go test` of
the port line's reader ok; xtask the two failures of the base (the policy check of other branches'
scripts and data, switches named only in other branches' notes); the diag build exit 0. Not tested:
anything in the title; the place made at creation on the device (it needs a title resource).

## 11. The writers that keep the view heap guarded outside the pool (2026-11-29)

Run 7's repeat `combined7c` (`20261129-041633-combined7c`, `re_notes/combined.md` 13.2 on
`fast/combined`) confirms run 7's counts (499 tables a frame taken at the fill, 10,702 fallen back;
no place 37 %, place stale 9 %; the fill 28.5 ms of the title's threads): section 10 stands on it.

- **What the fallback's "writer" is (read, `port_descriptors.rs`):** `faulted(at, rip)` keeps one
  instruction per 64 KiB block of the heap, the last that faulted there, and `missed` puts every view
  record no store told of on that block down to it. A fault opens the block (the guard's job), so
  every writer after it writes without a fault until the next check guards it again. The names are
  therefore the blocks' openers, not necessarily the records' writers. `VCRUNTIME140.dll+0x1af11`
  (the C runtime's `memcpy`, reached through our wrapper `port_descriptors::copied`) and
  `0x7ff7119bed1c` (an executable's range, ours by its look) may each have opened a block that
  another writer then wrote untold.
- **The third writer, by reading:** of ours, only two paths write the heap's memory directly:
  our device's record write (`descriptor::record`, every `create_*`) and our
  `CopyDescriptorsSimple` (`descriptor::copy_simple`, through `titlewrite::put`); both mark the slot
  right after (`descriptor::mirror` -> `port_descriptors::mark`). So `0x7ff7119bed1c` is most
  likely one of them as an opener, not an unmarked write (derived; run 8's module-base line and the
  run's own binary's symbols would name the function).
- **Built:** `port_descriptors::copied` now marks, outside the pool (below
  `tablesfill::pool_first_slot`), every slot a `memcpy`/`memmove` of the title's touches, whatever its
  first word holds: before, a slot was marked only if the copy wrote its first word and that word
  was a view's tag, so a copy of part of a record went untold. The heaps' sync compares and makes
  only what changed. In the pool the old rule stays (the title copies its constants there, 4.3 MB a
  frame). Counted: "slots outside the pool marked because the title's memcpy/memmove wrote any of
  their bytes". With `VICTORY_PORT_DESCRIPTORS_COPIERS=1` (diagnostics builds) the copies into the
  heap outside the pool are counted by the title's calling instruction (calls and bytes since the
  start; `callers::outside`), so a run names the copiers by call, not by fault.
- **Which title function copies records there:** not found by reading: the export's index lists
  direct callees, and `memcpy` is reached through the import; none of the outside tables' functions
  (`+0x4fd29e0`, its callers `+0x102830`, `+0x123950`, `+0x4d5880`, the copiers `+0x4fd2b50`,
  `+0x4fd2bf0`, `+0x4fa8620`'s callers) calls the thunk `+0x5f40560`. The counter above names them
  in the next run.
- **Whether the guard outside the pool can run as a check only:** not yet by evidence. With this
  marking, A3's handling of the free-list push at `+0x4fb05b8`, and every write of ours marking, every
  writer known is told; the guard can be a check only once one whole-film run with
  `VICTORY_PORT_DESCRIPTORS_COPIERS=1` shows 0 view records no store told of outside the pool (the
  fallback still looks; its opener names then tell the next writer if there is one).
- Tests: victory-gpu 943 passed, 0 failed, 50 ignored with this change (on `3d56507d2` plus it).
  The wrapper itself is not unit-tested (it needs the patched import and the marks set up).
- Suites on `f1043bb30`: victory-gpu 942 passed, 1 failed, 50 ignored: `watch::tests::askings_are_cut_where_one_was_refused` (alone: passed; `watch.rs` is not changed by this branch, a test of the watch family the brief names flaky); victory-loader 108 + 2 + 1, victory-hle 196 + 1 + 1, xtask the two failures of the base, the diag build exit 0. `fast/combined8` at `a832743b8` merges over this branch without a conflict (`git merge-tree`).

## 12. Run 8's failed checks: places that outlived their copy (2026-11-29)

Run 8 (`bench\20261129-054523-combined8`, binary `fast/combined8` `a832743b8`, this branch's
`3d56507d2` with `VICTORY_VIEW_PLACES_AT_CREATE=1`, `VICTORY_TABLES_AT_FILL_STOP=1`,
`VICTORY_VIEW_PLACES_CENSUS=1`): places check "another resource" in 150 of 228 lines (20.5 a frame
in the world's first second, then 0.1-1.4); fill check 53 a frame in the first second only (the
integrator's figures, `re_notes/combined.md` 14.1). Run 8a (the same without the creation path,
`20261129-063326-combined8a`): both checks 0 in every line (14.2). The one logged example of each
(read in run 8's log at 10:46:27): a buffer view of placed memory (`Placed(false, ..)`, shape words
`[39, 1, 5768, ...]`, address `0x7_31ac_5e10`), the place's descriptor and the old making's
differing in the GPU address only: two different host buffers.

### 12.1 The cause (read in `shadow.rs`; the fix's test shows the mechanism, not the run)

The buffer lookup (`shadow::lookup`) answers in this order: the owned graphics buffer, the card
pool of unordered buffers, the innermost title buffer object (its copy, made at its first ask),
else a window (`loose`). Two events change what answers for a memory range without any count
moving:

- **A title buffer object registered over memory a window already holds** (`shadow::register`):
  it moved `answers_moved` only when another *buffer object* with a copy shared the memory
  (`shares(.., with_copy)`), never for a window. From then on the lookup gives the object's copy;
  a descriptor made on the window names a copy nothing brings up to date for that range.
- **A title buffer object released while it had a copy** (`shadow::unregister`): its copy left the
  tables without `viewplace::copy_gone`, and `answers_moved` moved only if another object shared
  the memory.

**Why only with the creation path** (derived; it fits 8a): a place made where our device writes
the record runs the lookup at the view's creation. For a view of placed memory (the census:
placed buffers, the tiled heap's card side) the title creates the view before it registers the
buffer object over that memory, so the lookup makes a window; when the object is registered the
window is not what answers any more, and nothing said so. Made at the first draw instead (run 8a),
the lookup runs after the registration and gives the object's copy. The world's first second is
when most buffers are registered. Not found by reading: another path that changes the answer.

**The other candidates, one by one:**
- A window made at creation let go or replaced before the draw: windows are only let go
  (`let_go_idle`, `in_place_let_go`), both call `copy_gone`, and a window a place holds is not let
  go (`references == 1` fails). Not it.
- A buffer taken into the own heap's pool or promoted between creation and fill: the owned
  buffer and the card pool are fixed ranges looked at first, and promotions move the epoch. Not it.
- The holder's record rewritten for the next draw: the key is the record's content (a placed
  view's address and shape), so the next draw's view is another key, and the fill reads the record
  as it is when it fills. Not it.
- A mover `copy_gone` does not cover: the five reasons of 9.2 checked against every place a copy
  leaves the tables (`LOOSE` removals at `let_go_idle` and `in_place_let_go`; the buffers' entries
  at `in_place_let_go` and `unregister`; texture copies at their release, idle let-go and
  replacement): **`unregister` was the one not covered** (above).
- The three global movers racing with a making: they are read before the making, so a move during
  it leaves the place stale, never valid. Not it.
- The refresh of a submission changing the answering copy: the refresh brings a copy up to date;
  it does not change which copy answers. Not it.

### 12.2 The fix (built)

- `register`: when a window holds some of the new buffer's memory, `answers_moved` moves, the
  windows concerned are `copy_gone`, and a count (`shadow::answer_movers`, "buffers over a
  window").
- `unregister`: when the buffer had a copy, `answers_moved` moves and its copy is `copy_gone`
  ("buffers released with their copy").
- `answers_moved` is what the slots' quick keys (`tablesfill::moves`, 9.5), A2's bind rule and the
  places' epoch read, so the mirrored slots get the same correction (they had the same fault
  before this branch, less often: their makings ran at draws).
- Test `shares_tests::a_buffer_over_a_window_and_a_buffer_let_go_move_the_answers`: fails on the
  code before (neither case moved anything), passes after.

### 12.3 The checks name what they find (built)

Each difference of the places' check and of the fill's check is counted by case: which check,
the view's kind, its region (the census's rows), where its place was made (at creation, at a
making), and which of four movers moved since it was made that no validity rule of the place saw
(host copies let go in all, resources released, buffers over a window, buffers released with
their copy); totals since the start and since the world began, one entry a case, at the places
line: `view places: the checks' differences by case since the start (and since the world began)`.

### 12.4 Could run 8 have drawn with a wrong descriptor? Yes (derived)

The check makes the old way only for every n-th hit (64 in run 8). The others copy the place's
descriptor into the slot or the list's view, and the draw's readiness then brings up to date the
copy the lookup gives now (the object's), not the window the descriptor names: those draws read the
window's bytes as they were when it was last brought up to date. At about 64 times the counted
differences that is of the order of 1,300 views a frame in the world's first second and 6 to 90 a
frame after (derived from the integrator's 20.5 and 0.1-1.4). So run 8's picture is not a picture
result where such views were drawn, above all at the world's start; run 8a's is unaffected by this
(its checks read 0). The same fault existed for mirrored title slots before this branch.

### 12.5 The figures the coordinator asked about

- **"Not seen written" 88 % of the misses' ages:** the census's table of record writes holds 2^18
  keys by a hash, written at every record write of our device (7,000-9,000 a frame): an entry is
  overwritten by other keys after about 30 frames on average. So "not seen written" means written
  more than about 30 frames ago (persistent views: holders outside the context, textures), or never
  by our device's record write (a record our `CopyDescriptorsSimple` or the title's own copy put
  there carries the key of a record written earlier). It is not a defect; a key-exact age would need
  a table as large as the live keys.
- **The epoch moved for 3,407 askings a frame with promotions at 0:** the epoch's movers in run 8
  were other buffers over memory 1.4 and texture levels 2.1 a frame (the places line); each move
  stales every place, and a place made before it is missed once at its next ask. 3.5 moves a frame
  times the views asked again after each is the 3,407. The fix of 12.2 adds two movers to it (their
  rate is in the new line); texture levels, the larger, could be made per copy (`levels_changed`
  names the texture's memory: the places over that texture's copy could be staled alone).

### 12.6 What the next run should carry

`VICTORY_VIEW_PLACES_AT_CREATE` stays off by default. The next run takes it, named in `VICTORY_AB`
with this branch's fix, and `VICTORY_VIEW_PLACES_CHECK=64`, `VICTORY_TABLES_AT_FILL_CHECK` as before,
`VICTORY_VIEW_PLACES_CENSUS=1`. Read: the cases line (it must have no case in the on phases; if it
has, it names the kind, region, path and mover), the places line's new movers ("buffers over a
window", "buffers released with their copy") and the epoch's moves, the fill's fall-backs by reason
and bound as filled by phase, the creation line's ms of the title's threads.

### 12.7 Tests (measured, through the machine queue)

Tested tip `9e9a85c5a`: `dd367b8d6` with `fast/combined8` `5c59adcaf` merged. victory-gpu 952 passed,
1 failed, 50 ignored: the known `timeline::report::tests::real_waits_are_recorded_with_who_ended_them`
(alone: passed); the new `shadow::shares_tests::a_buffer_over_a_window_and_a_buffer_let_go_move_the_answers`
passes (it fails on the code before the fix: neither case moved anything); a place's size stays at
or under 192 bytes beside its descriptors (the check's mover stamps are 16 bits each).
victory-loader 108 + 2 + 1; victory-hle 196 + 1 + 1, 9 ignored; xtask the two failures of the base;
the diag build exit 0. Not tested: anything in the title.
