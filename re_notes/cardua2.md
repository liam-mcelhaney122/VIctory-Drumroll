# The heap's shader-written buffers that `VICTORY_CARD_UA` refuses (`fast/cardua2`, 2026-11-29)

Started from `fast/combined8` `a832743b8`. Marks: **read** (code at that commit, file:line, or
the title's image by offset, build 1.0.2.1), **measured** (a named log), **derived** (from what),
**assumed**. Nothing here was run in the title. Run 8 had not run when this was written; its
census is not read here (section 7 says what it adds).

Run 7's repeat (`20261129-041633-combined7c`, `run.log`) averaged over its world lines from
09:18:00 UTC to the close (232 one-second lines; the port line's first `world=1` is 09:17:52),
by awk over the named lines (not kept).

## 1. What is left in the heap, by class (item 1)

**Measured, a frame** (`ownheap` "what the pool did NOT take" and the account's `x948a00000-gfx-wc`
rows):

| what | count | KB asked | KB copied / landed | line |
|---|---|---|---|---|
| refreshes of card-written buffers' copies (`Left::CardWritten`) | 538.8 | 1,200,728 (1.15 GiB) | 752.9 | ownheap left |
| refreshes of never card-written small buffers (`Left::Missed`) | 52.1 | 34,912 | 200.1 | ownheap left |
| account refresh rows, card copies: heap views / table views / indirect / other | 170.9 / 167.3 / 33.7 / 1.0 | 115.5 / 410.9 / 0.2 / 5.7 MB | 469.4 / 463.4 / 19.6 / 0.6 | `[refresh]` |
| kernel askings of the write watch (row `none.other`) | 118.7 (95.2 askings) | 4.35 MB asked | 281.5 MB walked | `[watch]` |
| landings, class unknown / read-back / card-only | 95.3 / 7.7 / 4.6 | | 387.6 / 147.0 / 69.9 | `[land]` |
| bytes landed into buffers no title code is known to read | | | 1,465 (one line, 09:20:17) | landread |

- **The two refresh counts disagree** (measured): the own heap's census counts 591 refreshes
  and 1.2 GiB asked, the account's card-copy rows 373 and 532 MB; the bytes copied agree
  (953 KB). Both are booked in `Host::update` (`host.rs` 10165-10171). Not settled (section 9).
- **The pool's refusals since the start** (measured, card UA line 09:21:10): unordered access with
  `VICTORY_CARD_UA` off **498 buffers, 203,007 KB**; the title's other allocator 8,453 (18 MB,
  without unordered access); 9,008 made (104 MB). `asked` is 0.1 a frame in the world: **the
  unordered-access buffers are made at load and kept** (derived).
- **Size (derived)**: 1.2 GiB asked over 539 refreshes is about 2.2 MB a refresh, and 498
  buffers hold 203 MB (408 KB on average): most bytes are in buffers over 1,024 KiB, which
  `VICTORY_CARD_UA`'s rule refuses for size whatever else. The run `ownres-check-ua-split` took
  4.15 MB of unordered buffers by its write-combined rule and its per-frame refusal means could
  not show single big refusals (`ownheap.md` 12.4), which fits.
- **The title's processor on these pages (measured, read census of run 7c, `readsites` frame
  4956, the heap only, first touch of a page in a frame inside the windows):** 3 pages read
  first by the title, 167 pages **written** first. Writers: `VCRUNTIME140.dll+0x1d8e0..+0x1d97d`
  (the runtime's set/copy routines: 80+ pages), `title+0x75885` (13; inside `+0x75480`, the
  ray-tracing structure builder by `ownheap.md` 12.8), `+0x325936e`/`+0x325955c`/`+0x3259358`/
  `+0x3259546` (in `+0x3259290`), `+0x55bb139` (in `+0x55baf60`), `+0x501eb50..+0x501ebc7` (the
  record reset in a rotating-lock buffer, `landread.md` 8), `+0x50e23ed`/`+0x50e2408`,
  `+0x544b0a7`. Readers: `VCRUNTIME140.dll+0x1af3e/+0x1af42 < victory.exe+0x3ea5cb` (the
  title's `memcpy` through our wrapper; 0.95 pages a frame, read-back class 0.90) and
  `title+0xb96b8f` (1.0 a frame, the title's own bytes).
- **Which buffers those pages belong to is not in the log**: the census names pages and
  instructions, not buffers or ways; the account names regions and classes; no line gives a way
  of making with its size, locks and refreshes together.

**So by class, what the log can and cannot say:**

| class | what run 7c says | what tells it |
|---|---|---|
| locked by the rotating lock (kind 2) | exists: `+0x501eb50` resets records in such a buffer every frame (read) | `VICTORY_CARD_UA_HEAP=check`: locks by kind per buffer (new, section 4) |
| locked by the read-back lock (kind 1, `+0x524dab0`) | landings classed read-back 7.7 a frame (147 KB); read by `memcpy` (0.95 pages) | the same; run 8's `makers.txt` (locks per way) |
| read by `memcpy` without the class saying so | the read census: 0.05-0.20 of the memcpy pages carried unknown-class landings (`landread.md` 8) | `ua_heap_copy_bytes` and per-buffer `memcpy reads` (new) |
| read by plain loads | `title+0xb96b8f`, its own bytes (not shader-written) | per-buffer `reads the census saw` (new, needs `VICTORY_READ_SITES`) |
| written by the processor outside a lock | 167 pages a frame first written, most by the runtime's routines | not separable from locked writes in any line; the form does not need it separated (section 3) |
| over 1,024 KiB | most of the 203 MB (derived) | per-buffer size in the new lines; `refused_since_start size` |
| refused for another reason (never card-written, small) | 52.1 refreshes, 200 KB | not unordered: the own heap's `Missed` class; who makes them: not known (other takers, `ownheap.md` 12.8) |

**Run 8's census (to be read when its notes appear):** `VICTORY_CARD_UA_CENSUS=1` writes
`card-ua\makers.txt` into the run's cache folder: per way of making with unordered access,
buffers made, buffers locked, reads by the processor. What it adds: which ways are locked at all
(the read-back and rotating ones by name), and reads, **but its reads miss most `memcpy` reads**
(read: `landread::title_copies` gives a copy to `port_classes::title_read` only when its source
meets bytes `VICTORY_LAND_READ_ONLY` would leave, `landread.rs` 500-525; `readsites` sees only a
page's first touch inside its windows and books the wrapper's reads to the layer, `landread.md`
8). It carries no sizes and no refreshes per way. `VICTORY_ASK_CENSUS=1` splits askings by
caller and region, not by buffer.

## 1a. Run 8's census (measured by the run 8 integrator, `re_notes/combined.md` 14.1-14.2 on `fast/combined8` `97b5b1601`; table `bench\rootlayout-exe\combined8-readings\card-ua-makers.txt`, read here)

- 281 ways of making with unordered access, 668 buffers, 291 s of film. **11 ways locked, 1 read
  (92 reads), all made at `title+0x6ebb35`**, placed from `+0x226c559` (2 ways: flags `0x168d`
  24 made 16 locked, `0x1c8d` 3 and 3), `+0x236eeb5` (8 ways, usage 0x88 or 0x188, 3 to 36 made,
  every one with locks; the read one is flags `0x1695`, initialiser 0, **3 made, 3 locked, 92
  reads**) and `+0x35dda04` (usage 0x188, flags `0x168d`, 4 and 4). The other 270 ways: 0 locks,
  0 reads (within the census's limits: plain reads of pool memory unseen, reads only inside the
  windows, and concern 1 below).
- Not taken by the own heap's pool (median a frame): card-written 561 refreshes (881 KB), small
  ones refused for another reason 65.9 (203 KB).

**The family in the image (read):**
- `title+0x6ebaa0` (63 callers) is the title's general maker of a buffer with unordered access:
  usage `param_5 | 0x80`, the description by `+0x52a40a0` and `+0x320090`, the creation
  `+0x6dc20` (the call at `+0x6ebb35` returns there); with usage bit 8 it also makes a view
  (`+0x4ec5bb0`). The way of making is therefore told apart only by its placing caller.
- `+0x226c500` and `+0x236ee70` are thunks taken by pointer: `+0x226c500` by `title+0x15e6800`
  (20 callers), which frees and remakes **three buffers into a holder's slots 0, 1 and 2**
  (`param_1[0..2]`); `+0x236ee70` by `title+0x1d40f90` (19 callers), which makes buffers through
  `+0x1adc2c0` into a holder's slots 0-2 and their views at slots `0xb..0xd`. A holder of three
  buffer pointers at `+0`, `+8`, `+0x10` is what the rotating lock `+0x5121550` indexes
  (`holder[frame % 2 or 3]`); the read-back ring `+0x524dab0` indexes its slots the same way
  (`param_1 + slot * 8`). **Which of the two locks each of the 11 ways goes through is not read**
  (it is in the lock record's kind, which `VICTORY_CARD_UA_HEAP` counts per buffer: section 4).
- `+0x35dd9b0` (from `+0x35dd8e0`) makes one buffer of `[+0x20]` elements of 4 bytes, usage
  `0x108`, kept by its caller.
- **The way that is read** (3 buffers, all locked, read 92 times): a set of three, so a rotating
  set or a ring of three. The reader named in runs 7 and 7c is `title+0x82c770` (`memcpy` of
  `[title+0x7676594] * 8` bytes out of the ring object at `[title+0x8d7a9c8]`, after
  `+0x53f1950` and `+0x524dab0`): it reads a slot two or more frames old, after the frame end
  waited for the frame before last (section 2). That the read way is that ring is **likely, not
  shown** (the census does not name the reader; the per-buffer line of section 4 does).

**What it changes:** (1) with `VICTORY_CARD_UA=1` alone, these buffers are made at load before
any of their way is locked, so its write-combined rule **already takes them into the pool**
(as in `ownres-check-ua-split`, where the locked buffer was `+0x6ebb35 < +0x226c559`); later
buffers of a way once locked are refused (`Refusal::Locked`, 9 of 11 ways remake buffers). In the
pool the title's locks and the ring's `memcpy` read the card's memory through the bus: correct by
the title's order, slow, warned as "touches". (2) The form here is what makes that deliberate:
it takes what card UA then refuses (the later buffers of locked ways, read-back and dynamic rows,
over 1 MiB), books every buffer of the family by lock kind and read, and streams the `memcpy`.

## 2. How the title orders its accesses (item 2, read in the image)

- **The frame end, `title+0x2474740`** (callers `+0x126880`, `+0x24846d0`): keeps this frame's
  fence value in a ring of two (`[title+0x75ddb60 + (n & 1) * 8]`), then while more than one frame
  is outstanding waits for the oldest through `+0x4fb0a50(value, 1)` > `+0x4fb0a90` >
  `+0x4fb0ad0` (the poll of `ownheap.md` 12.10). So when the title goes on into frame n+1, the
  card has finished frame n-1; at most one frame is unfinished. It then advances the frame
  counters at `title+0xa9437ac` and `title+0xa9437b0` (the second wraps at `title+0xa9437b4`),
  runs a ring of deferred jobs (`title+0x75d5b60`, 4,096 entries) and calls `+0xbfb010(0)`.
  This answers `ownheap.md` 12.10's open question: the title lets the card be one frame behind.
- **The lock, `title+0x5121690`**: for a description of kind `0x1600` (a buffer without a
  resource object) the pointer is the description's card address translated by the title's
  words (`title+0x9e1dac0..`), no call at all; otherwise the resource's method at `+0x40`
  (`ID3D12Resource::Map`; `d3d12_xs.h:17989-17994` in the Scarlett kit, `Unmap` `:17997`) with
  the record as the place of the pointer. On unified memory both hand out the buffer's own
  memory: **a lock is not a copy on the console**, it is the address.
- **The rotating lock, `title+0x5121550`** (kind 2, record `+0x3c = 2`): picks
  `holder[(frame) % (3 - ((flags & 2) == 0))]`, frame from `title+0xabce29c` (or a per-thread
  one), i.e. a set of two or three, then the lock. Written by the processor in frame n, read and
  written by the card in frame n, used again at n+2 or n+3: the frame end above guarantees frame
  n done before n+2 begins. **Explicit**: sound in card memory while the card is at most one
  frame behind (the own heap check's lag figure). `title+0x501ea20` (records reset a frame,
  `landread.md` 8) is of this class. **Not read**: that `title+0xabce29c` (copied from
  `title+0xa94378c` at `+0x22264d0`) advances in step with `title+0xa9437ac`.
- **The read-back ring, `title+0x53f1950` / `title+0x524dab0`** (17 callers each, among them
  `+0x82c770`, `+0x55798b0`, `+0xa9aad0`, `+0x3277b10`, `+0xfbf540`, `+0x1073490`): `+0x53f1950`
  is called when the frame's lists that write the buffer are recorded: it moves the object's
  slot on (`+0x50`, 16 slots by `+0x4f244b0`) and stamps the slot with `frame * 2 + 1`; with flag
  8 of `+0x54` it also waits for the fence right there (`+0x9796d0` > `+0x4fb0a50`).
  `+0x524dab0` locks for reading (record `+0x3c = 1`) the slot whose stamp is at least
  `4` (or `6`, by a thread flag) half-frames old, that is **two or three frames after the card
  was given it**, else nothing (or, with flag 2, the newest anyway). The reader
  `title+0x82c770` (called by `+0xcef7f0`) is: `+0x53f1950`, `+0x524dab0`, then `memcpy` of
  `[title+0x7676594] * 8` bytes out of the locked pointer into `[title+0x7676598]`, then the
  unlock `+0x4e8abd0`. **Explicit**: by the frame end the card finished the slot's frame before
  the title reads it. Our fences are told after the card ran (`ownheap.md` 12.10), never
  earlier, so the order holds here too.
- **Writes outside a lock** (the runtime's set/copy routines, `title+0x3259290`,
  `+0x55baf60`, `+0x50e2160`, `+0x544ad90`): not read one by one. Assumed to follow the same
  frame order (they write memory the title got from a lock or keeps from one); the check's
  differences do not see a plain store (section 4).
- **What is not explicit**: a plain load of shader-written bytes that comes neither from the
  ring nor after a fence. None is named in run 7c's census (its reads are the ring's `memcpy`
  and `+0xb96b8f` of the title's own bytes); the census sees first touches inside windows only.

## 3. The route (item 4): the pool's mapping is the PC form, and a staging read-back is not needed for correctness

The brief's PC form is the buffer on card memory, locks for writing answered with staging (or
the mapped upload memory) copied up in order, reads answered by a read-back fetched when the
title's fence is reached. **What the reading shows:**

- The own heap's pool is a `D3D12_HEAP_TYPE_GPU_UPLOAD` heap mapped once (`cardua.rs` 606-656):
  the title's pointer is card memory. A processor write there is in card memory when written
  (write-combined, as the title declared the heap: `ownres.md` 18.5), so "copied up at the
  unlock, ordered before the lists submitted after it" holds with no copy: the title writes,
  then submits. This is the form the own heap runs for 9,008 buffers without unordered access
  (run 7c: lag 0 or 1 frames, `heap_window_reuses` 0; `ownheap.md` 12).
- What shaders write stays there, and the title's read of it after its own order (the ring's age
  of two frames, the frame end) reads the card's finished bytes through the mapping. Correct
  by the title's order; slow per load (0.8-3.4 us a load on this PC, measured by an earlier
  agent). A staging read-back at the fence would buy speed only.
- The volume the title reads (measured): about one page a frame first-read by `memcpy` from the
  heap (0x1908 bytes a copy, `landread.md` 8) and 147 KB of read-back landings a frame. So the
  form answers the title's `memcpy` out of such a buffer with **streaming loads** (`movntdqa`,
  whole lines per bus read, the way write-combined memory is read fast) inside our wrapper, and
  times it (`streamed_ms`). If a run shows that time to matter, the staging read-back
  (a copy into a read-back heap appended to the flight that wrote the range, answered from it
  once the flight's fence passed) is the next step; it is **not built**.
- A title patch of the creation flags (another route the brief names) would not help: the
  creation passes no memory type at `+0x6dce2` (`ownres.md` 18.5), and the buffers are already
  in write-combined memory by the title's own declaration; the layer's cost is the mirroring,
  which the pool removes.

**So the class split of section 1 does not change what is built**: every buffer with unordered
access that the title asks its write-combined heap for, up to the own heap's biggest, is taken,
whether its way is locked, named read back or dynamic, or big; the split matters for how fast
the title's reads are and for the check.

## 4. What is built (`crate::uaheap`, `VICTORY_CARD_UA_HEAP`, off by default)

- **Rule** (`uaheap::decide`, pure, tested): usage bit 0x80; allocator argument below 2 (the
  write-combined heap, `cardua::HEAP_KINDS`); the creation told; size up to
  `VICTORY_OWN_HEAP_MOST` (16 MiB). Locks, read-back and dynamic rows and the 1 MiB limit are no
  bar. Decided at the creation (`cardua::allocating`), never by address, **after**
  `VICTORY_CARD_UA`'s own rule: the form takes what that rule refuses, and a buffer that rule
  places is kept in the form's table as placed (`uaheap::taken_by_card_ua`), so both can be on in
  one run. `=1` needs `VICTORY_OWN_HEAP=1` (its pool); without it the form is off and
  says so.
- **`=1`**: the buffer is made in the own heap's pool (`cardua::Rule::Heap`, `Pool::note_heap`);
  nothing of the copy path changes (the pool is a copy in place: no refresh, watch, guard or
  landing). A title lock of it is counted apart (`locks_of_heap_form` in the card UA line), not
  as a touch and without the warning. The title's `memcpy`/`memmove` out of one such buffer
  whole, not overlapping its destination, is done by `uaheap::copy_out` with streaming loads
  (`port_descriptors::copied`), counted and timed.
- **`=check`** (diagnostics builds; `1` in others): nothing is placed (`Refusal::HeapCheck`),
  the old path runs; each buffer the form would take is kept by its address with its way
  (`uaheap::Table`, filled at the creation's end, `port_classes::made`, emptied at its
  destructor). Per buffer, since its making (and per way for those ended): refreshes of its copy
  (count, KB asked, KB copied: `Host::update`), landings into it (count, KB: `watch::landing`),
  title locks by kind (read-back, rotating, other: `port_locks`), `memcpy` reads (count, KB:
  the wrapper), reads the read census saw (`port_classes::processor_read`), and **differences**:
  a lock or `memcpy` read while shaders' writes declared on its copy are not landed
  (`Shadow::pending_over`, the declared ranges `copy_back_done` has not closed). There the old
  path shows the title the bytes before the writes and the form the card's of the moment. The
  first 16 are named in the log.
- **Lines** (with the card UA line, diagnostics builds): every second `card UA heap a frame`
  (decided and refused since the start by reason, buffers alive and placed, totals since the
  start and since the world, streamed copies a frame with KB and ms); every ten seconds one line
  per buffer with a count (the 24 most touched, differences first) and per way of the ended ones
  (8).
- **Port line** (B): `ua_heap_made_kib`, `ua_heap_copy_bytes`, `ua_heap_differences`; the Go
  reader knows them (`tools/bench/portline/parse.go`) and judges no goal condition on them.
- **Tests**: the rule, the switch, the table's booking over ranges and ended buffers, the
  streaming copy over alignments and lengths, the totals since the world; the reader's test of
  the three figures; the port line's name test.

**What the check cannot see**: a plain store of the title into such a buffer while the card
uses it (in title memory the old path's snapshot hides it; neither form's bytes are compared);
a plain load outside the read census's windows; with `=1` a difference at all (one memory:
the own heap check's lag stands for it).

## 5. What a run must show before `=1` leaves its check form

One whole-film run with `VICTORY_CARD_UA_HEAP=check` beside run 8's set (`VICTORY_OWN_HEAP=1`,
`VICTORY_OWN_HEAP_CHECK=1`, `VICTORY_READ_SITES=0x948a00000+0x4fd00000` with its windows,
`VICTORY_PORT_DESCRIPTORS=1`):
- `ua_heap_differences` 0 over the film, and the per-buffer lines' `differences 0 at locks and 0
  at memcpy reads`;
- the per-buffer lines account for the heap's card-written refreshes: their refreshes since the
  world, divided by frames, near the own heap census's 539 a frame (if far below, the rest are
  buffers the form does not take: other allocator, over 16 MiB, or not made through
  `+0x6dce2`; the refusal counts say which);
- `decided_since_start` against the card UA line's 498 refused unordered buffers;
- `memcpy reads` and `reads the census saw` per buffer: the volume `=1` will read through the bus.

Then one run with `=1`: the heap's refresh rows of card copies, its `[land] unknown`,
`read-back` and `card-only` rows and its kernel askings falling; `locks_of_heap_form` as the
check's locks; `streamed_ms` per frame; the own heap check's lag columns 2 and 3+ at 0;
`heap_window_*` at 0; the own heap line's "the layer's own reads of the pool" at 0 (the layer
reads indirect arguments, tables and texture uploads on the processor where it does: a pool
buffer read there is through the bus); device and picture whole.

## 6. Settings for the next combined run

The coordinator's intended set (`VICTORY_CARD_UA=1`, `VICTORY_LAND_READ_ONLY=1`) plus
`VICTORY_CARD_UA_HEAP=check`: it can go into the same run. It needs beside them:
`VICTORY_PORT_DESCRIPTORS=1` (the `memcpy` wrapper), `VICTORY_PORT_CLASSES=1` (the made hook), a
diagnostics build, `VICTORY_READ_SITES` over the heap if plain reads are to be counted, and
`VICTORY_OWN_HEAP=1` for `=1` later. In that run the family's load-time buffers are placed by card
UA's write-combined rule (counted by lock kind and read, `memcpy` streamed, no difference seeable:
one memory) and its later buffers, refused by card UA for the lock, stay on the old path under the
check (differences seeable). Then `=1`.

## 7. What still keeps (B) at "not zero" in the heap after this, and what removes each

- **Buffers the form refuses**: unordered buffers of the title's other allocator (pool 0, the
  coherent region: its read-back family of 56, `readers.md` 4) and over 16 MiB: the pool-0
  stage (`heapbufs.md` 11) and a bigger `VICTORY_OWN_HEAP_MOST` if the check names big ones.
- **The never card-written small buffers** still refreshed (52 a frame, 200 KB): buffers not
  made through `+0x6dce2` or before the hook; the other takers (`ownheap.md` 12.8: a texture,
  the file's block, the structure memory) need announcing where they are taken. Not built.
- **Textures in the heap** (`tex_watch_asks`): the texture stage.
- **The askings themselves**: one asking serves a submission's refreshes in the heap; they go
  only when no refresh in the heap is left for a submission (`ownheap.md` 12.6). `VICTORY_ASK_CENSUS`
  in run 8 names the callers.
- **The layer's own processor reads of pool buffers**, if `=1` shows any: each such reader
  moves to the card or to a read-back of its own.

## 8. Tests run (through `tools/bench/cargo_slot.py`)

Logs in the session's scratch folder (not kept).
- On `9f7b0aeef` (the form before the order fix): victory-gpu with diagnostics 957 passed, 0
  failed; plain 828 passed, 2 failed that pass alone
  (`list::tests::a_list_parked_past_the_bound_gives_its_host_list_to_the_pool`,
  `watch::tests::what_is_put_in_beside_the_guards_is_told_at_every_view`); victory-loader 108 + 2
  + 1; victory-hle 196 + 1 + 1 (9 ignored); xtask the two known failures (policy, switches: it
  names `VICTORY_BIND`, `VICTORY_HELPER_NORMAL`, `VICTORY_WARM`, not this stage's switch); the
  reader's `go test` ok. The build of that chain was stopped by the task's time limit while it
  waited in the queue (nothing built).
- On `6bc00c4fb` (the order fix, `fast/combined8` `c1214d289` merged): victory-gpu with
  diagnostics 957 passed, 0 failed; plain 830 passed, 0 failed; `build --profile diag -p victory
  --features diagnostics --bins` exit 0; the reader's `go test` ok. Loader and hle were not
  run again: the fix and the merge touch no file of theirs.
- The known `writers` failure did not show in either diagnostics run.
- **Not run: the title.** The creation seam, the made hook's table, the lock kinds, the wrapper's
  streaming copy on the mapped pool and `Shadow::pending_over` at a real flight are read, not
  exercised.

## 9. Concerns about the existing code and notes

1. **`port_classes::title_read` and the census undercount `memcpy` reads** (read, sure): only
   copies meeting bytes `VICTORY_LAND_READ_ONLY` would leave are booked (`landread.rs` 500-525),
   so run 8's `makers.txt` can list a way as never read that the title copies out of every
   frame. `cardua`'s listed rule would then take it; harmless in card memory (a slow read), wrong
   for `VICTORY_LAND_READ_ONLY=1` (stale bytes). The wrapper should book every copy whose source
   lies in a buffer of a way, not only those it would leave.
2. **The two refresh counts in run 7c disagree** (measured, not explained): own heap census 591
   refreshes and 1.2 GiB asked a frame against the account's 373 and 532 MB, with equal bytes
   copied. The plan's run 7 entry says the two "agree"; on run 7c's world lines they do not.
   Both are booked at `Host::update`; the account's `refreshed` may skip or join some. Medium
   confidence that one of them miscounts.
3. **"0 ways of making" for 83 read-back and 225 dynamic objects** (measured, port classes line):
   the class is set per object at its lock (`port_classes::locked`), while the per-way class counts
   come from the table's rows; a reader of that line can take "0 ways" as "none". Low impact.
4. **`cardua::locked` warns "no more buffers of its way go to the pool"** for any locked pool
   buffer outside the written set, but only the decision's `way.locks` stops a way, and only for
   later creations; made-at-load ways are all made before any lock. The warning reads as a
   cure it is not (read).
5. **The card UA check is blind to plain reads** (`VirtualProtect` error 87 on the mapping,
   `ownres.md` 19): this form's `=1` has the same blindness; its check form reads in title
   memory instead, which is why the check runs on the old path.
6. **`ownheap.md` 12.2 "nothing in our code bounds the card's lag"** is right for our code; the
   title's frame end (section 2) bounds it to one frame, which is the bound its rotating sets need.
   12.10 left this open.
7. **`ownres.md` 19's derivation** "the remaining landers lie in memory that is not
   write-combined" stands corrected by `heapbufs.md` 9; adding here: its 4.15 MB taken were the
   small unordered buffers; the big ones were refused for size and its per-frame means could not
   show it (derived from run 7c's 203 MB).
8. **The ring's flag 2** at `+0x524dab0` hands out the newest slot when none is old enough:
   a read of a slot the card may still write (read). Whether any reader sets it is not read; the
   check's differences would show it as reads with pending writes.
