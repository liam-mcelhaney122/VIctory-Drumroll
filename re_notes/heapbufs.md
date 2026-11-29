# Stage B's remainder after run 6: what the write watch and the guards are still for (`fast/heapbufs`, 2026-11-29)

Started from `fast/combined` `9854ad002` (contains `30b89527b`). Marks: **read** (code at that
commit, file:line; the title's image by offset), **measured** (run 6's log, named lines),
**derived** (from what), **assumed**. Nothing was built and nothing was run for this note: the
brief says to report first if the reading shows another route than the one it assumes, and it
does (section 0).

Measured means are over run 6's account lines from world 05:41:03 to the harness's close
05:44:18 (log lines 18,591-57,406 of `20261129-003930-combined6\run.log`, 188 one-second lines),
by a scratch awk script that averages every row's fields (not kept in the repository). Account
MB are MiB (`ownbuf/account.rs:349`).

## 0. The result: pool 0 is a small part of the remainder

| what was asked of the kernel, a frame | askings | MiB walked | where it comes from |
|---|---|---|---|
| `0x948a00000` Game Physical (the own heap's region) | 123.9 | 287.8 | host copies still kept there: card copies read through heap views (171 refreshes), tables (174), indirect arguments (35); 98 landings of class unknown (417 KB), 8.5 read-back (170 KB), 4.8 card-only (76 KB); 63 sends (437 KB) |
| `0x900000000` pool 0, Game Virtual | 18.5 | 26.3 | card copies read through heap views 43 (236 KB copied), tables 5, root views 1, windows 4.4; 6.3 read-back landings (192 KB, the 56 small buffers); 23.6 sends (67 KB) |
| `memory.rs`'s directory and arenas (account row `other`) | 6.7 | 267.8 | `Memory::bring_up` (portline.md 6) |
| refused askings (not walked; port line only) | about 7.6 | about 222 | derived: almost all touch `memory.rs`'s memory (below) |
| **port line `watch_asks` / `watch_kib_walked`** | **152.1** | **804** | |

- **Read**: the port line adds `WatchAsks` and `WatchKibWalked` before the call
  (`watch.rs:742-743`); a refused asking returns at `watch.rs:780-784`; the account books
  `kernel_asked` only after a successful one (`watch.rs:798`). The host's own line ("asking
  about title memory", e.g. log line 23,409: 148 askings over 582 MB, 9 refused) agrees with the
  account. So **804 MiB is about 582 MiB walked plus about 222 MiB of refused ranges**.
- **Derived**: `ours_kib_walked` (494 MiB) less the account's `other` row (268 MiB) is about
  226 MiB, the refused walk. The two misses named before the world (combined.md 11) place the
  directory at `0xb353c0000` (16 MiB) and an arena at `0xb363c0000`: the directory ends exactly
  where the arena begins. Two allocations side by side are joined by the 8 MiB gap rule
  (`watch.rs` `AHEAD_GAP`) into one range across two reservations, which the kernel refuses;
  `ask_run` then retries in halves (`watch.rs:1557-1574`). `VICTORY_MEMORY_ANNOUNCED=1` takes
  both away (portline.md 6).
- **The "310 MiB not ours"** of the brief is the heap's 288 plus pool 0's 26.
- **Every kernel asking is booked to copy kind `none.other`**: they are made outside a
  refresh's own context, i.e. by the submission's `ask_once` (`host.rs:6691`), a flush's
  `ask_ahead` (`host.rs:10331`, `10627`), `settle_stale` (`host.rs:6513`, `6523`) or
  `memory.rs`. The log cannot tell these apart (section 3).

**So the brief's premise does not hold as stated.** The buffers of kinds 2 and 3 in pool 0 are
12 % of the askings and 3 % of the walk; the largest remainder of the watch is still in the
Game Physical heap, from buffers `VICTORY_OWN_HEAP` does not take, and the second is our own
memory, which `VICTORY_MEMORY_ANNOUNCED=1` removes. Building the pool-0 form first would leave
(B) about where it is.

## 1. What the heap's remainder is

- **Read** (`cardua.rs:292-326`, `ownheap.md` 6-7): with `VICTORY_OWN_HEAP=1` every buffer
  without unordered access made at `title+0x6dce2` with allocator kind below 2 goes to the pool;
  run 6 refused none for size, full pool or a creation not told (**measured**, `cardua` lines,
  e.g. log line 50,048). What stays: buffers **with** unordered access (`VICTORY_CARD_UA`, unset
  in the combined set), textures, and the other takers (`title+0x248e070`, `+0x75440`,
  `+0x5b67c80`).
- **Derived**: the heap's 98 landings of class unknown a frame are shader writes, so buffers with
  unordered access; the 345 refreshes of card copies in the heap are of buffers that are not in
  the pool, so (by the rule) with unordered access or from the other takers. Textures ask the
  watch through their own path (`tex_watch_asks` 1.27 a frame), not through the submission's
  asking. **Not known from the log**: the split of the heap's 124 askings between unordered
  buffers and the other takers (section 3 names the line that tells it).
- **What already exists for it**: `VICTORY_CARD_UA` (`ownres.md` 18.1, 20.2). Its write-combined
  rule takes an unordered buffer in write-combined memory that no buffer of its way was locked,
  no row names read back or dynamic, up to 1,024 KiB. The heap is write-combined
  (`ownheap.md` 1). It is unset because its check run found the title locking one pool buffer
  0.67-0.93 times a frame (`ownres.md` 18, "Patch 1 misbehaved"), and the revision waits for a
  census (`VICTORY_CARD_UA_CENSUS=1`) and a check run with 0 touches (`ownres.md` 20.4). That
  run has not been made. `ownres.md` 18 also derived that the landers of its run were not in
  write-combined memory; run 6's rows put 98 a frame in the write-combined heap. The two
  disagree, and I have not settled which is right.

## 2. Pool 0 as read in the image (build 1.0.2.1)

- **The object's byte `+0x10`** is written by `title+0x320090(object, count, stride, kind, usage,
  memory flags, a, b)`: bits 0-1 the allocator kind, bits 3-4 the memory flags, bits 7-12 a
  six-bit field (**read**). `title+0x6dc20` reads both back for `title+0x2474690(memory flags,
  kind, bytes, 16)`; with an initialiser it copies the bytes in with the imported `memcpy`
  (`title+0x6dd0b`), which our `port_descriptors::copied` sees (**read**).
- **Who asks for kind 2 or 3** (**read**, call arguments in the decompiled export, a lower bound:
  calls whose arguments the decompiler shows as variables are not counted):
  - the two general creators `title+0xad0ad0` (usage as given) and `title+0x6ebaa0` (usage with
    `0x80` added) pass kind 0 or 1 at every call with a constant (276 + 13 with 1, 27 + 10
    with 0);
  - `title+0xb69420` (an in-place creation) passes 3 at two calls: `title+0xb69130` (stride 4,
    usage 1: vertex, memory flags 1) and `title+0x5836440` (0x20000 bytes, stride 1, usage 1,
    memory flags 1);
  - `title+0x2477fe0`, called only from `title+0x75480` (the ray-tracing acceleration-structure
    builder: it imports `GetRaytracingAccelerationStructurePrebuildInfo`), copies a template
    buffer's fields and **forces kind 2** (`(flags & 0xffe4) + 2`).
  - Run 6 counted 7,571-7,593 buffers without unordered access of "the title's other allocator"
    since the start (18,121 KB, about 2.4 KB each) and up to 28.8 asked in one second's frames
    (**measured**, `cardua` lines). Which of the makers above they come from is **not known**.
- **How the title writes them**: the console header gives a title `Map`/`Unmap`
  (`d3d12_xs.h` 17989, 17997), `WriteToSubresource` (18016) and the inline `D3DFlushCpuCache`
  (4390: `clflush` loops, no call anyone can see). The region is graphics-coherent
  (`0x22004`, mirrorlist 0), so the title needs no flush at all and its processor writes are
  plain stores. Beyond the initialiser's `memcpy`, **where** each of the makers above writes its
  buffer later (lock and unlock through our device, plain stores, a filler) is **not read yet**:
  that was the next step and is only worth taking if pool 0 is the next target (section 0).

## 3. What the log cannot tell, and the line that would

- **Which path of ours asked** the kernel (submission's asking, a flush's asking ahead, a
  settle, `memory.rs`, a texture refresh, a seal, a single refresh's `writes`), by region, with
  refused askings apart: a thread-local tag set by each caller and read in `kernel_walk`, booked
  into a small table printed with the port line (totals since the start and since the world).
  Small; not built (section 0). The proof switch of the brief's item 4 needs the same tag.
- **For whom a heap range is asked**: the buffer object behind each `Step::Refresh` range in
  `ask_once` (unordered or not, the maker's way, the allocator kind), per frame. Small with the
  tag above: `ask_once` already walks the shadows (`host.rs:6655-6686`).

## 4. The guards (measured, run 6)

| region (account `[guard]`) | blocks asked read-only | faults |
|---|---|---|
| `tiled-cpu` (tile pages, processor side) | 34.3 | 7.7 |
| `tiled-card` | 23.6 | 0 |
| `x9b6000000-gfx-cached` | 21.0 | 0 |
| `res-low` (the moved reservation's descriptor view heap) | 5.6 | 5.6 |
| all, account | 84.6 | 13.4 |
| all, port line (kept protections only) | 37.9 (+12.0 tabled) | 10.5 |

- **Read**: the account books every attempt (`watch.rs:3592`, `3694`, before or regardless of
  whether `VirtualProtect` succeeded and was kept), the port line only kept protections
  (`watch.rs:3587`, `3689`), so the two differ by blocks the kernel refused or that were not
  ours to guard. Per region the account cannot give the kept count.
- **No guard is placed in pool 0 or in the Game Physical heap**: both are write-watched. The
  guards are the tile pages' (textures and buffers of the tiled heap: `fast/owntex` and the
  unowned tile buffers, mirrorlist G1) and the view heap's (stage A, G2).

## 5. What I would build, in order, once the route is agreed

1. The asking census of section 3 (counts by caller, region and buffer kind; refused apart).
2. The proof switch (brief item 4) on top of it: `VICTORY_PROOF=1` counts and names every
   asking and every guard placed after the world began by caller and class; `=trip` refuses
   them (the asking answered "every page written" as the unwatched tripwire does,
   `watch.rs:830-846`; the guard not placed). It extends `VICTORY_UNWATCHED_CPU`'s tripwire and
   `VICTORY_LAND_READ_ONLY=trip` rather than adding a third.
3. For the heap's remainder: the run `VICTORY_CARD_UA` is waiting for (census plus check), not
   a new form; the census line of 1 names any way that is neither.
4. Pool 0's buffers only after that: 18.5 askings, about 60 refreshes and 330 KB a frame.

## 6. Concerns about the existing code and notes

- Port line `watch_asks` and `watch_kib_walked` include refused askings (`watch.rs:742-743`
  before `:780`); `ours_kib_walked` too. Sure (read).
- Account `[guard]` counts attempts, the port line kept blocks (section 4). Sure (read).
- The account row `other` mixes `memory.rs`'s memory with the own heap's pool (above 1 TiB):
  `[fill] other` 782 a frame and `[root] other.object` 779 are pool buffers, the `[watch]`
  `other` row is `memory.rs`. Sure for the fills (read, `account.rs:84-93`), derived for the
  watch.
- `memory.rs`'s directory and first arena lie side by side as two allocations, so a joined asking
  over both is refused every time and retried in halves (derived from the logged addresses).
- `ownres.md` 18 ("the remaining landers lie in memory that is not write-combined") against run
  6's 98 unknown landings a frame in the write-combined heap: one of the two is wrong.
- The brief's 152 askings and 804 MiB are the port line's; the account and the host's line say
  148-149 askings and 582 MiB walked.

## 7. The asking and guard census (built, `crate::askcensus`)

Asked of me by the coordinator after section 0 (2026-11-29). Always counted, an atomic add per
kernel asking and per guard (about 150 and 100 a frame); the detailed lines only with
`VICTORY_ASK_CENSUS=1`.

- **Callers** (a tag per thread, `askcensus::by` / `unless_tagged`; else the refresh under way,
  `ownbuf::account::under`, which `host.rs` sets on every build at a host copy's refresh):
  `submission` (`watch::ask_once`), `ahead` (`watch::ask_ahead`), `settle`
  (`Host::settle_stale`, which outranks the submission's tag it goes through), `memory`
  (`memory.rs` `possible` and `bring`), `refresh_heap_view`, `refresh_table`, `refresh_indirect`,
  `refresh_other` (by the read that asked for the copy last: vertex, index, constants, root
  views, fills), `landing` (`Shadow::merge_under_writes` from `host.rs`), `seal` (`seal.rs`
  `take_asked_now`), `texture` (`Staging::refresh_timed`), `owned` (`ownbuf.rs` `place`),
  `check` (`host::upcheck`), `other`. **A send asks nothing of its own**: it follows a refresh,
  whose asking carries the refresh's tag. Askings handed to the landing threads
  (`VICTORY_ASK_SPREAD`) carry the tag across.
- **Places**: `ours-upload-arenas` and `ours-memory` (`upload::ARENA_RANGES`, `upload::OURS`)
  first, then the account's regions (the reservation's four parts, below 4 GiB, the tiled heap's
  two sides, other, every region the title declared, by base and kind).
- **The change at `watch.rs` 742-743**: `watch_asks` still counts every kernel call; the walk
  (`watch_kib_walked`, `arena_kib_walked`, `ours_kib_walked`) only answered askings; the range of
  a refused asking goes to `watch_refused_kib`. From this branch on `watch_kib_walked` reads
  about 580 MiB where run 6 printed 804 for the same work (section 0).
- **Guards**: `guard_blocks` (kept, as before) and `guard_attempts` (tried) on the port line; by
  target `guard_tile_cpu`, `guard_tile_card`, `guard_view_heap`, `guard_gfx_cached`
  (`0x9b6000000`), `guard_other`, each with a `guard_tried_` twin. The account's `[guard]` row
  has the same two figures: `guard_attempts/guard_blocks (kept)/MB attempted/guard faults`.
- **Port line**: `watch_refused_kib`; `ask_<caller>` (answered askings); `walk_ours`,
  `walk_tiled`, `walk_reservation`, `walk_gfx_wc`, `walk_gfx_coherent`, `walk_gfx_cached`,
  `walk_other` (KiB answered, by the class of the first page's region: the heap is `gfx_wc`,
  pool 0 `gfx_coherent`); the guard figures above. The Go reader knows every name; its verdicts
  are unchanged (B1 by `watch_asks`, B2 by kept guards).
- **Census lines** (`VICTORY_ASK_CENSUS=1`, with each port line): `write watch census: caller=..
  place=.. since_start answered= kib= refused= refused_kib= | since_world ...`, one per caller
  and place ever counted, and `guard census: place=.. since_start guard_attempts= guard_blocks=
  guard_faults= | since_world ...`.
- **Limits**: a joined asking is booked whole to its first page's region (as in the account); the
  tag names our code path, not the title buffer behind each range of a submission's asking.

## 8. `0x9b6000000` (read in the image and run 6's log)

- **What it is (read)**: the title's `XMemVirtualAlloc(.., kind 0x42000, flags 0x23, protection
  0x2004)` of 3,977 MB (`0xf8900000`), run 6's log line 226. Its size is set by
  `title+0x2479690`: `0xf8900000` when `title+0x75140` answers yes, `0x185c00000` otherwise, into
  `[image+0x9c3e060]`, beside the neighbouring sizes `[image+0x98d26e0]` to `[image+0x98d2728]`.
  `title+0x19f4df0` calls it, then `title+0x5c4ceb0` (to `title+0x1e6c110`). The bound checks
  against `[image+0x9c3e060]` (in `title+0x221c0c0` and `title+0x14c640`) set the flag
  `[image+0x98d26d0]`, which `ownres.md` 18 calls the tiled heap's chunk allocator's failure
  flag, with 3,977 MB as its limit. So it is **the tiled heap's chunk range**, the engine's
  reservation for streamed resources mapped page by page; not one of the nine pools of
  `title+0x1e1cf60`.
- **Which code of ours guards it**: `watch::protect_alias` (`watch.rs` about 3553, read): a block
  is made read-only because another view of its page is being guarded
  (`inplace::shown_elsewhere`). Run 6's guard rows move with `tiled-cpu` line by line (1,314.7
  against 1,304.2 at the world's first second; 21.0 against 34.3 a frame over the film) and it
  has 0 faults (measured), so it shows the tile views' physical pages (derived). The 21 blocks a
  frame are attempts; the census gives the kept ones.
- **Who removes it**: whoever removes the tile pages' guards (mirrorlist G1 and G1b, the tile and
  texture stage): with no guarded view of a tile page `protect_alias` has nothing to follow.

## 9. `VICTORY_CARD_UA` for the heap's unordered buffers

- **The disagreement (derived; not proved)**: in `ownres-check-ua-split`
  (`20261128-144742`, `VICTORY_CARD_UA=check`, no own heap) every creation with unordered access
  the hook saw was taken (4.15 MB, all by the write-combined rule; refusals 0 for every reason but
  "no unordered access"), and landings of class `unknown` stayed at 720 KB a frame (measured, its
  `cardua` lines and `ownres.md` 18). That note derived that the landers are not in
  write-combined memory. The reading run 6 supports instead: the landers then were mostly buffers
  **without** unordered access that the card writes by copies (`decide` refuses `NotUnordered`
  before any rule, `cardua.rs:293`); `VICTORY_OWN_HEAP` takes those in run 6, and what still
  lands in the write-combined heap (98 a frame, 417 KB, row `x948a00000-gfx-wc.unknown`, where
  `unknown` is a buffer object without a class, not `no-object`) is shader writes into buffers
  with unordered access, for which card UA is off in every combined set. No line of either run
  names the landers' usage words; the census below names them by way.
- **Its check form is blind to plain reads (read)**: `VICTORY_CARD_UA=check` makes the pool's
  pages inaccessible after each frame, but `VirtualProtect` on the card-memory mapping fails with
  error 87, so it counts the title's locks only (`check_guarding=false` in that run). This cannot
  be fixed in the check: the mapping cannot be guarded. A read of pool memory is never wrong,
  only slow (0.8-3.4 us a load), so what the check guards against is time, not the picture.
- **What the waiting was for** (`ownres.md` 20.4): a census filling the maker table and a check
  run with 0 touches. The heap's ways are write-combined, so the write-combined rule takes them
  without the table; for them the census matters only for what refuses a way: a lock or a read by
  the title.
- **Settings (run 7's census serves it)**: add `VICTORY_CARD_UA_CENSUS=1` beside run 7's
  `VICTORY_LAND_READ_ONLY=check` and `VICTORY_READ_SITES=0x948a00000+0x4fd00000` with its
  windows. `readsites` gives every guarded read to `port_classes::processor_read`
  (`readsites.rs:547`), counted per way whatever the range form; the hooks at the creation and
  the lock are put in by the census itself (`ownres.md` 20.2; the lock's is in for
  `VICTORY_PORT_CLASSES=1` anyway); the census needs no `VICTORY_CARD_UA`. It
  writes `card-ua\makers.txt` into the run's cache folder every ten seconds. Then a run with
  `VICTORY_CARD_UA=1` (`VICTORY_CARD_UA_MB=64` is enough by the 4.15 MB of the check run) must
  show: the heap's `[land] unknown` and its refreshes of card copies near 0, `touches_locks` 0,
  `walk_gfx_wc` falling, device and picture whole.
- **Census windows**: reads are seen only inside `VICTORY_READ_SITES_AT`'s windows, while the
  maker table's seconds are wall seconds from the first frame (`cardua.rs` `census_seconds`): a
  way read only outside the windows is listed. For the write-combined heap that does not matter
  (its rule does not use the list); for other memory it does. A concern, not changed.

## 10. The proof switch (built, `crate::proof`, `VICTORY_PROOF=1|trip`, off by default)

- **What it does (read, my code)**: after the world began (`askcensus::world_began`, from the
  port line's first frame of 500 draws), every kernel asking (`watch::kernel_walk`, before the
  call) and every guard (`protect_alias` and `protect_views`, before `VirtualProtect`) is counted
  (`proof_asks`, `proof_guards` on the port line) and named: one warning line per (caller or
  `guard`, region, first page's 64 KiB block) the first time it is seen, with the whole table and
  a count per entry at the run's end (at most 65,536 entries, the rest counted in one line).
- **`=1`**: the old means still act. **`=trip`**: the kernel is not asked and the asking is
  answered "nothing written"; the block is not made read-only but noted guarded (and clean, in
  `protect_views`, as the tile table's lazy path does), so a later write through it is not seen.
  `proof_asks_tripped` and `proof_guards_tripped` count them. Before the world nothing is counted
  or refused (pure `proof::decide`, tested).
- **What it extends rather than doubles**: `VICTORY_UNWATCHED_CPU`'s tripwire (askings of memory
  allocated without the watch, answered every page written, `unwatched_asks`) is untouched and
  read beside it; landings are `VICTORY_LAND_READ_ONLY=trip`'s. A proof run sets both trips plus
  `VICTORY_ASK_CENSUS=1`.
- **The reader**: B1 is "not zero" while `proof_asks` is above 0, B2 while `proof_guards` is (a
  trip keeps the old means from acting, not from being asked for); tested.
- **What a trip run is for**: the picture with the old means refused. A wrong picture names a
  class the old means still carried; the warning lines say which caller and region. It is a
  picture run, never a time.
- **Not covered**: seals and card-only closings protect pages of their own (`crate::seal`,
  `crate::cardonly`); they have their own port-line figures (`seals_made`, `card_only_closed`)
  and are not refused by the trip.

## 11. Pool 0 (`0x900000000`), the rest of the reading

- **Where the kinds 2 and 3 makers write later (read, partial)**: `title+0x5836440` (from
  `title+0x1b4d9f0`) makes a 0x20000-byte vertex buffer of kind 3 inside a per-context object
  (`+0x12698`), with a slot index from a lock-free bit mask kept at `+0x12300`: a per-context
  ring for vertices the processor writes as it draws (derived from its shape; who writes into it
  is **not read**). `title+0xb69130` (from `title+0xb69070`) makes one of stride 4 with an
  initialiser (bytes copied by the creation's `memcpy`). The ray-tracing builder's kind-2 buffers
  (`title+0x75480` through `title+0x2477fe0`) are its instance and input data; their later
  writes are **not read**.
- **The 56 small read-back buffers** (`readers.md` 4) land 6.3 times a frame (192 KB, measured)
  and the title reads them: landing them is what a PC renderer does too (a read-back copy before
  the fence), so they are not against (B)'s third clause. Their refreshes and askings are.
- **My assessment**: at 18.5 askings and about 60 refreshes a frame (run 6), a form for pool 0
  is not worth building before the census of a run says which callers they are. If the census
  shows them as `submission` askings over buffers whose bytes come only from the creation's
  initialiser, an announcement at our `memcpy` wrapper (`port_descriptors::copied`, which sees
  every title `memcpy`) for destinations inside a pool-0 buffer object covers them without a new
  hook. The per-context vertex ring needs the bind's range copied into an upload arena of ours,
  as `VICTORY_PORT_CONSTANTS` does for constants. Neither is built.

## 12. After runs 8 and 8a (revision, 2026-11-29)

Run 8 (`20261129-054523-combined8`) carried the census, `VICTORY_PROOF=1` and the card-UA census;
readings in `bench\rootlayout-exe\combined8-readings\`, the coordinator's notes `combined.md` 14.1-14.2.

- **The proof switch's fault (read, my code)**: the first form kept one entry per (caller,
  region, first 64 KiB block) and wrote each new entry at the next port line. Guards of the tile
  pages touch a new block almost every time, so the table filled its 65,536 entries and wrote
  65,554 warning lines through the film (about 330 a second; 165,194 more overflowed), which made
  both runs' times unclean. **Fixed**: the counting form writes nothing while the film runs. The
  table is one row per (caller or guard, region), at most `(CALLERS + 1) x PLACES` rows, each
  with its count and amount and at most 32 distinct first blocks with their counts; sightings
  beyond those are counted in the row (`other_blocks_count`, `other_blocks_kib` or
  `_blocks`). It is written at the window's close request (`portline::close_requested`, the
  same moment as the port line's own) and again at a normal exit (`pipeline::save_pipeline_cache`
  through the port line's "at the run's end"): `proof row: caller=.. place=.. count=.. kib=..
  blocks_named=.. blocks=[block:count/amount ...] other_blocks_count=.. other_blocks_kib=..`.
  Its lock is taken once per asking or guard after the world began (about 250 a frame) and only
  with the switch on.
- **`memory.rs` over the write-combined heap, 3.77 a frame (read)**: not `Memory::bring_up`, which
  refreshes our own directory and arenas (off the watch with `VICTORY_MEMORY_ANNOUNCED=1`), but
  `Memory::bring` and `possible` (`memory.rs` about 283 and 506): the by-address reader for the
  console's ray-tracing structures and the programs that walk them asks once a frame which title
  pages the processor wrote before it brings them up into an arena. The pages lie in the heap
  because the structure memory comes from `title+0x75440` (`ownheap.md` 12.5: structures are
  written by the builder's programs on the card and read by address). **Whose**: the own-heap
  agent's revision of the other takers: if `title+0x75440`'s memory is ours on the card at its
  allocation, there is no title copy to bring; the packed structures the title streams in are
  then announced at the streaming's end (`watch::filled`) rather than asked for.
- **The card-UA table** (run 8, `card-ua-makers.txt`, 291 seconds, one run): 281 ways, 668
  buffers. By the allocator kind in the low bits of the key's memory-flags field (**assumed**:
  that field is the object's `+0x10` half-word, whose bits 0-1 `title+0x320090` writes as the
  kind): kind 1 (the heap) 268 clean ways with 516 buffers and 4 locked or read with 34; kind 2
  (pool 0) 1 clean with 3 and 7 locked or read with 72; kind 0 1 clean with 43. So
  `VICTORY_CARD_UA=1` takes nearly all of the heap's unordered buffers and almost nothing of pool
  0's: pool 0's unordered buffers are the read-back family (`title+0x6ebb35` from `+0x226c559`,
  `+0x236eeb5`, `+0x35dda04`), `fast/cardua2`'s.

### 12.1 What the askings would become (derived; for reading the next run's census against)

Run 8, a frame since the world (measured, the census at the close request over 3,573 frames):

| caller and region | run 8 | with `VICTORY_CARD_UA=1` (270 ways) | and the read-back family taken (`fast/cardua2`) | who takes the rest |
|---|---|---|---|---|
| submission, heap | 117.7 answered, 290 MiB | at most about 62-70: the heap's copies left are the class "never card-written, small enough" of `ownheap::left` (62 to 70 refreshes a frame in run 8), and the 4 read-back ways | the same, less the read-back ways' share | the own-heap agent: why those buffers were refused or never asked at creation (its refusals since the start); with them 0 |
| submission, coherent region | 20.4, 35 MiB | about the same (card UA takes 1 way of 3 buffers there) | lower by the read-back family's share (7 ways, 72 buffers): not known how much | pool 0's buffers without unordered access (section 11); `ownheap::left` covers write-combined memory only, so the coherent region's split is not counted by any line |
| submission, tiled-card (refused) | 1.74 | the same | the same | the tile stage; a refused asking walks nothing but is still a kernel call |
| memory, heap | 3.77 | the same | the same | the own-heap agent (`title+0x75440`), above |
| refresh by heap view, tiled-card (refused) | 3.65 | the same | the same | the tile stage |
| texture, heap / tiled-card (refused) | 1.24 / 5.71 | the same | the same | the texture stage |
| landing, heap / coherent | 1.78 / 1.56 | heap: towards 0 (pool buffers do not land) | coherent: towards 0 | `fast/cardua2` for the read-back family |
| seal | 0.15 | towards 0 | towards 0 | the seals go with the refreshes they answer |

- **One asking serves a whole submission's joined ranges**, so a submission stops asking only
  when none of its refreshed ranges is left in any watched region. Which submissions those are
  no line said in run 8. **Added for that**: `submissions_asking` on the port line, the
  submissions whose own asking had any range (a settle's asking through `ask_once` is not
  counted). Read against `ask_submission`: askings a submission (joined groups); against the
  frame's submissions (about 67, `hostlists.md`): the share with something left.
- What would leave the submissions with nothing to ask (derived from the table): a submission
  whose lists refresh only card-UA buffers of the 270 ways, buffers the pool already takes, our
  own memory and nothing on the tile pages. Submissions of passes that read pool 0's buffers, the
  heap's refused ones, or textures through tables keep asking.

### 12.2 Settings for the next combined run

- `VICTORY_CARD_UA=1` with the census on (`VICTORY_CARD_UA_CENSUS=1`) and its cache folder's
  `card-ua\makers.txt` from run 8 kept (that table lists the 270 ways; the heap's ways are taken
  by the write-combined rule anyway, pool 0's one clean way only by the table);
  `VICTORY_CARD_UA_MB=64`.
- `VICTORY_PROOF=1` (the silent form of this revision) and `VICTORY_ASK_CENSUS=1`.
- Read: `touches_locks` 0 for the pool's buffers; the heap's `[land] unknown` and its card-copy
  refreshes near 0; `ask_submission` over the heap against 12.1; `submissions_asking`; the proof
  rows at the close request.
