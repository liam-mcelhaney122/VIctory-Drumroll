# Stage A3: the tables A2 leaves on the old path by construction (`fast/tablesrest`)

Branch `fast/tablesrest` off `fast/tablesfill` `324a8468c`, worktree `.worktrees/tablesrest`. Every
figure is marked **read** (in code, in the title's image or the decompiled export, with where),
**measured** (in a named file), **derived** (from what) or **assumed**. Image offsets are of
`game_scarlett_master.exe` 1.0.2.1. Nothing here was run in the title.

## 1. Tables given from outside (`title+0x4fa8620`, filled by `+0x4fd29e0`)

### 1.1 Read

- **Where their memory lies.** At set-up `+0x1a0ddb0` (one caller, `+0x1eb9fd0`) walks the 62 ids of
  `image+0x61ffaa0`; `+0x1a0e040` sums their layouts' slot counts (`[layout+8]`, each rounded up to
  0x80 bytes over the descriptor size) and doubles the sum; `+0x1a0e030` -> `+0x5cabe50` takes that
  many slots from the main view heap's own linear allocator (`image+0x75e7378`, the object
  `+0x5cabb00` makes over views, samplers and the pool; the bump `+0x156c240`) and keeps the range's
  start at `[image+0x75e7c20]` (`mov [rip+0x193bd92], rax` at `+0x5cabe87`) and its end at
  `[image+0x75e7c28]` (`mov [rip+0x193bd7d], rsi` at `+0x5cabea4`), with a bump allocator of its own
  at `image+0x75e7c18`. Then for each id two objects (`+0x1a0df50` -> `+0x156c190` ->
  `+0x156c1c0`), each taking its table of `[layout+8]` slots from that range on 0x80 bytes
  (`[object+0x10]`), stored at `image+0x7650d90 + 16*id` and `+8` (the two buffers).
- **How long they live.** For the program's life: the only code that lets them go is
  `+0x25e0a00` (all 62 pairs released and cleared; called from `+0x3750cf0`, the shutdown path by
  its place; not followed further). `image+0x75e7c18`'s only other user is `+0x156c1c0`.
- **Who fills them and when.** `bindholders.md` 10.15 (read there, confirmed in the export here):
  `+0x4fd29e0(context, object)` once a frame per id by the first thread that binds the id (the byte
  `image+0x7651190+id`, cleared and the buffer index `[image+0x7651188]` flipped each frame by
  `+0x25e0ac0`); later writers `+0x4e310f0` (two forms) in the same callers. Every slot store goes
  through our device's `CopyDescriptorsSimple` (`[device]+0xc0`) or a view made in the slot
  (`[device]+0x230`), because the device object's byte `+0x18` is set (read in the copiers).
  `bindholders.md` 10.18 measured no writer outside our device in its check run (`bh-s5`).
- **What guards reuse.** Double-buffered by frame: a table is written again two frames after it was
  last written (derived from the flip). Nothing else guards it in the code read here; on the
  console the title must keep the card no more than about two frames behind its processor for
  this to be safe (**not read**: which wait does that).
- **How they are bound.** `+0x248c2a0`'s loop over four table classes (`ctx+0x479e0..+0x479f8`,
  read: `0x8f3c..0x8f40`, not three as `nativedesc.md` 1.2 says) takes `[ctx+0x32160+k*8]` when it
  is set instead of allocating from the ring.

### 1.2 Built (part `outside` of `VICTORY_TABLES_REST`)

- `tablesrest::span`: the range read from the two globals once both are set, after the 105 bytes of
  `+0x5cabe50` were compared in the mapped image (`SPAN_CODE_BYTES`; a test checks that the two
  stores' displacements reach `+0x75e7c20` and `+0x75e7c28`); accepted only on slots, inside the
  heap, below the pool and at most 2^17 slots. Logged once with its slots.
- `tablesrest::device_wrote(handle)`, called by our device after every view made in a slot
  (`descriptor::record`) and every record copied into one (`copy_simple`), before the usual
  `mirror`: a slot inside the range is written as A2's fill writes a ring slot
  (`HostHeap::fill_slot`: one descriptor copy from the view's place, the slot's bookkeeping) and
  noted with the reserved fill number `tablesfill::OUTSIDE` and what may move its view (`moves()`
  per slot). The usual `mirror` then finds the slot made (quick path).
- `State::bind_rest` -> `bind_outside` (`draw/rest.rs`): a table inside the range is bound at the
  title's offset when every slot the draw reads (and every slot picked by an index) carries the
  outside note `Written` and nothing moved since; what it reads is made ready from the view each
  slot shows, as `bind_filled` does. Otherwise it goes the old way, counted why.
- A slot the renderer port 2 fallback finds with a record nobody told of is forgotten
  (`tablesrest::slot_missed`, from `port_descriptors::missed`): its tables go the old way until our
  device writes it again. (This also covers A2's ring slots.)

### 1.3 What it does not do

- It does not guard the two-frame reuse (1.1); neither does the old path (it reads the title's
  records when our list thread translates the draw, which may be after the title wrote the table
  again). A run with `VICTORY_TABLES_REST_CHECK` compares records at the bind and would show a
  rewrite, not a card that read late.
- A slot whose view has no place when the title writes it (its first use, or a stale epoch) goes
  the old way at every bind of that frame: the place is made by the old path's making at the draw,
  and the next frame's write finds it.

## 2. Sampler tables and the sampler heap

### 2.1 Read

- **One shader-visible sampler heap of 128 slots**: `+0x2478440` calls
  `+0x5a54700(&image+0x75e73c0, 1, 0x80, 1)` -> `+0x1cf3280` (type 1, 128 descriptors, visible;
  no placement), and a CPU-only one of 128 (`&image+0x75e7408`); both are taken whole at start
  (`+0x156c240(&image+0x75e73c0, .., 0x80, 1)` in `+0x2478440`; `+0x1f76f20` for the other),
  `[image+0x75e7010]` = the visible block minus the CPU heap's start.
- **Samplers are made once per distinct state**: `+0x12b9340` hashes a 0x24-byte sampler state
  (`image+0x75b30f0` table, `image+0x75b3118` a counter that only grows) and returns its slot;
  a new one is written by `+0x12b96b0(state, slot)` -> `+0x12b9800`: our device's console sampler
  (`[device]+0x1e8`, `descriptor::create_sampler_x`) into the CPU heap's slot, then `+0x4ecc830`
  copies it with `CopyDescriptorsSimple(1, slot + [image+0x75e7010], slot, SAMPLER)` into the
  visible heap. No other writer of the visible heap was found (`[image+0x75e7010]` has one reader,
  `+0x4ecc830`; the heap object `image+0x75e73d8` is read by `+0x4e4ca80`, which only sets both heaps
  on a list).
- **Our side** (read, `descriptor/host.rs`): the host sampler heap is 2,048 slots with the title's
  slots one for one (`count.min(2047)`), the null sampler at 2,047; `HostHeap::mirror` makes a
  sampler at our device's write (samplers are never "left for a draw": `later` needs a buffer view
  or a waiting texture), so the host slot shows the title's sampler from the moment it is written.
- **The host's limit** (read, Microsoft Learn "Hardware Tiers", invariable limits): "The maximum
  number of samplers in a shader visible descriptor heap is 2048"; static samplers across live
  root signatures at most 2,032. The title's 128 fit with room; no ring is needed, and none of the
  title's sampler slots is rewritten while a list can read it (each is written once).
- **How shaders reach samplers** (read, `victory-shader`): immediate sampler constants become
  static samplers (`register_sampler`; "samplers=N" in run 6's translation lines, most shaders 1 to
  8); a descriptor loaded through a `SamplerHeap` root parameter reads the whole heap from 0
  (`lower.rs` 3295: base 0), nothing bound per draw; only a descriptor loaded through a **table**
  in the sampler heap reaches `State::tables`. How many such tables a frame has is **not known**
  (no line counts them before this branch).
- What the old path did with them (read, `draw.rs`): the own-tables path hashed each one
  (`own_table`, "tables hashed") and called `mirror` per entry for the draw (`slots_mirrored`);
  A2's `bind_filled` sent them back as `Heap` (`fell_other`).

### 2.2 Built (part `samplers`)

`State::bind_samplers`: a table of the sampler heap is bound at the title's offset with nothing
made, read or hashed, when root layouts of the title are off (`VICTORY_TITLE_ROOTS` puts our own
samplers in that heap), every title slot is a host slot, the table lies on a 16-byte slot inside
the title's 128, every entry is a sampler, and every slot picked by an index lies inside. The
check reads each slot's record and compares it with what the host slot shows.

## 3. Slots picked by an index

### 3.1 Read

- The translator records a descriptor loaded at an address it can work out at the draw as a
  `RootIndexedView` (table slot, root constant slot and dword, byte offset, shift); the fresh path
  computes `(byte_offset + (constant << shift)) / 32` (`draw.rs`, the fresh path) and extends the
  table to reach it. These are the only "picked by an index" cases the bind can know of; a shader
  that indexes with a per-lane value reads the heap directly (`heap_index`, `ResourceDescriptorHeap`),
  not through a table's note, and is the texture pass's (not a table's).
- A2's `bind_filled` and bindholders' `bind_run` sent every such table back.

### 3.2 Built (part `picked`)

`State::filled_picks` / `picks_filled` / `picks_ready` (called from `bind_filled`) and the same in
`bind_outside` and `bind_samplers`: the index computed from the root constant as the fresh path
does (`tablesrest::picked_slot`), the slot's note required to be of the table's own fill and
written (`picked_rule`), the slot made ready from its view (its kind from the view). A picked slot
outside the heap or not written by the fill: `Why::Indexed`, on the port line now as `fell_index`
(it was in `fell_shader`).

## 4. The two counters A2 said stay, read at their sites

- **`root_tables_made`** (`draw.rs` `root_uav_table` and `root_srv_table`, `TableCount::RootMade`):
  one per (list, view heap, address) of a root SRV or UAV the title binds as a root descriptor.
  Because a root descriptor has no size and a mesh shader's fetch past a host copy reached freed
  memory and removed the device (`pipeline/host.rs` `bounded_root_srvs`, upstream PR #493), the
  layer binds it as a one-view table instead: a raw view of the buffer's host copy
  (`shadow::find`) made in a dynamic slot for the list. **It is a descriptor made for a draw**, and
  the Go reader counts it in (A) (`root_tables_made` in its list); A2's "it counts root views and
  stays" is therefore not a reason for (A) to tolerate it. What removes it: a view made once per
  host resource and offset and kept across lists, which needs the resource behind the address to
  stay put while the view lives: the host copy of title memory moves when copies are let go,
  promoted or answered by another buffer (the same reason places go stale). **That is stage B's
  dependency** (owned buffers: the title's buffer is a card resource from its creation), plus a
  small store keyed by address after it. `VICTORY_ROOT_SRV_DIRECT=1` removes it at once at the
  price of the device-removal risk it was made for. Not built.
- **`list_views_made`** (`descriptor/host.rs` `make_listed` and `make_listed_all`): a host
  descriptor made in the list's own CPU-only heap (`ListViews`) for a table made afresh in dynamic
  slots. It is **descriptor making for a draw**, not "making views readable" as A2's report puts
  it (readiness is `readable`, counted nowhere on the port line). Under A2's layout no ring table
  lies past the host's slots any more, so what is left is the fresh path's other causes: a table
  whose constant buffer the shader reads through the heap (`group.has_cbv`, A2's `Constants`), and
  `VICTORY_ROOT_FRESH`. What removes it: what removes `Constants` (those constant buffers made root
  views, port 5, or the title's root layouts); nothing of stage B. Not built.

## 5. The view heap's guard (5.6 blocks and 5.6 faults a frame in run 6, `heapbufs.md` 4)

- **Read**: it is renderer port 2's fallback (`descriptor::sync_heaps`): every
  `VICTORY_PORT_DESCRIPTORS_EVERY` frames (8) it asks the heap's tracked range (`watch::track(..,
  true)`, which guards view memory read-only because the moved reservation cannot be write-watched)
  and looks at up to `VICTORY_PORT_DESCRIPTORS_CHECK` pages (16) a frame whole for records no store
  and no call of ours told of. Run 6 set no `VICTORY_ALLOC_HEAP`, so the whole heap was asked.
- **Measured (run 6, `run.log` last port 2 line)**: over the film it found 39 view records nobody
  told of: 32 written by `0x7ffbe50caf11` ("not the title's", a system module's address range by
  its look; slots 333,264 to 337,269), 5 by `0x7ff7119bed1c` ("not the title's"; slots 11 and
  92,867-92,869; whether that is our own `victory.exe` is not settled: the log gives no module base),
  2 by `title+0x4fb05b8`. **All below the pool** (360,448). Read: `+0x4fb05b8` is `mov [rcx], edx`
  in `+0x4fb0580`, the push of a freed descriptor slot onto a lock-free list (head
  `[image+0x75e74f0]`): the title writes the old head's index into the slot's first dword when it
  lets a slot go.
- **So A2 does not make the guard unnecessary as a whole**, but it does for the pool: every ring
  table is written at the fill or made by the draw that binds it on the old path, and the fallback
  found nothing in the pool over a whole film.
- **Built (part `pool`)**: with tables at the fill in use, the fallback asks only the heap outside
  the pool (`tablesrest::pool_unguarded`); asks, bytes asked and the pool's bytes left out are on the
  frame line. `VICTORY_ALLOC_HEAP=1` (built earlier) does the same for the pool by reading the
  title's block records, and takes precedence when set.
- **What removes the rest**: every writer named and told of: the system routine at
  `0x7ffbe50caf11` (find its module and export in a run's module list; if it is a copy routine the
  title imports, wrap it as `port_descriptors::import` wraps `memcpy` and `memmove`), the writer at
  `0x7ff7119bed1c` (if it is ours, a write that does not call `port_descriptors::mark`: a defect to
  fix), and the title's free-list push at `+0x4fb05b8` (a hook that marks the slot, or the slot's
  release told through our device). Then the fallback can run as a check only, or off
  (`VICTORY_PORT_DESCRIPTORS_CHECK=0`), and no heap page is guarded. Not built: the first two need
  a run's module bases.

## 5a. Which paths A2's fill covers (the coordinator's correction from `passkinds.md` 8-11, checked here)

- **Read** (export `index.tsv` callers, the image's bytes, `crates/victory-gpu/src/list.rs` 2796-2799
  for the method slots): `+0x248c2a0` binds through list method `0x118` (our `state::compute_table`)
  after `0x108` (compute root signature), so it binds **compute** root tables; its callers are
  `+0x248ca90`, `+0x248cbe0` and `+0x56a20`. `+0x32130` binds through `0x120`
  (`state::graphics_table`): the **graphics** path (eleven callers). `+0x248c6b0` binds through
  `0x118` too: a second compute path, with the context's other allocator (`+0x248ca60`, ctx+0x12300)
  and the compute filler. So the correction holds: `+0x248c2a0` is not the per-draw graphics routine
  that `nativedesc.md` 1.2, `tablesfill.md` and the stage A entries call it. Whether its callers are
  indirect dispatches I did not read (taken from `passkinds.md`).
- **A2's hooks** (`victory-loader/src/table_fill.rs` `SITES`): `+0x248c413` (in `+0x248c2a0`,
  `call +0x4d9efc0`), `+0x321d3` (in `+0x32130`, `call +0x4d9efc0`), `+0x248c7d3` (in `+0x248c6b0`,
  `call +0x4eec8d0`); bytes read at each: those calls. The two thunks have no other callers
  (`+0x4d9efc0`: `+0x248c2a0`, `+0x32130`; `+0x4eec8d0`: `+0x248c6b0`). **So the fill covers the
  graphics path, both compute paths and the indirect dispatches alike; no path falls back by
  construction for want of a hook.** The fill notes slots and the bind finds them by the table's
  address, whatever the pass.
- What is wrong is a label: `SITES`' `kind` names the **filler** (0: `+0x4d9efd0`'s layout and
  holders, 1: `+0x4eec8e0`'s), and `+0x248c413` is described as "a draw's table filled". Counts
  that read `kind` as graphics against compute (`tablefill`'s `Graphics`/`Compute`, the draw census)
  put the compute tables of `+0x248c2a0` under graphics. Not changed here (other agents' counters;
  the fill's correctness does not depend on it).

## 6. Switches, figures, check

- `VICTORY_TABLES_REST=1|all|<parts>` with parts `outside`, `samplers`, `picked`, `pool` (off by
  default). Acts only while `VICTORY_TABLES_AT_FILL` is in use (`tablesfill::used()`, so
  `VICTORY_AB` naming A2's switch alternates this too).
- `VICTORY_TABLES_REST_CHECK=<n>`: every n-th outside slot written on a thread is also made the old
  way and compared (A2's fill check: its counts are A2's line's "check" figures); every n-th outside
  or sampler bind compares each slot's record as the title has it now with what the host slot
  shows ("records" on this branch's line).
- Port line (A): `outside_at_write`, `sampler_tables_bound`, `picked_bound` (tables bound so: no
  work); `fell_outside`, `fell_samplers` (also in `tables_fell_back`), `fell_index` (A2's
  `Indexed`, out of `fell_shader`). The Go reader knows them (test
  `TestTheRestOfTheTablesBoundAreNoWorkAndTheirFallBacksAreNotZero`).
- Frame line `tables rest per frame (...)`: outside slots written by our device and by outcome, the
  time on the title's threads, binds, bound, fall-backs by reason for each kind, picked tables and
  slots, entries made ready, the binds' time, the check, slots forgotten for the fallback's finds,
  the fallback's asks with the pool's bytes left out.

## 7. Tests (see the report for what ran; nothing in the title)

New tests: `tablesrest::tests` (the switch's parts, the code window against the two globals, the
range's plausibility, the outside rule, the picked slot and its rule); `tablesfill::tests` adjusted
(fill numbers never take `OUTSIDE`); Go: the new figures read, bound tables no (A) work, a
fall-back not zero.

## 8. Concerns about the existing code and notes (separate from what was built)

1. `nativedesc.md` 1.2 says "up to three root table classes"; `+0x248c2a0` loops over four
   (`0x8f3c..0x8f40`). Sure (read). Nothing built depends on three.
2. A2's report calls `list_views_made` "making views readable per list"; it counts host
   descriptors made per list (section 4). Sure (read).
3. A2's report says `root_tables_made` "stays (it counts root views)"; it is descriptor making for
   draws and the reader counts it in (A). Sure (read).
4. A2's `fill_slot` has no way to tell a slot of the ring from any other; this branch reuses it for
   outside slots, so a change of `fill_slot` by the `fast/nativedesc` revision touches both.
5. The fallback's "not the title's" writers: the 5 records written from `0x7ff7119bed1c` may be our
   own code writing the heap without marking (derived from the address range only). Medium.
6. Outside tables are reused two frames later with no guard read on the title's side or ours;
   both the old path and this one would show a later frame's views if our list threads ran two
   frames behind the title. Medium (derived; the pacing is not read).
7. `tablesfill::Notes::moved` is one cell per slot, read as "per table" by A2 for ring first slots
   and "per slot" here for outside slots; they never share a slot (the ring is the pool, the
   outside range lies below it), but nothing enforces it beyond the range's check. Low.
8. `bindholders.md` 10.15's "a run lives 8 frames" for outside tables is not what the image says
   (two buffers, refilled every other frame); it was about their run store. Naming.

## 9. Tests as run (measured, 2026-11-29, through the machine queue; logs in the session's temp folder `logs/suites1`)

Commit `980e91601`, profile `diag`, `--features diagnostics`, `tools/bench/drawbind/suites.sh`:
victory-gpu 898 passed, 0 failed, 50 ignored (893 on `d9801db46`; the five new `tablesrest` tests
pass, the adjusted `tablesfill` test passes); victory-loader 108 + 2 + 1; victory-hle 196 + 1 + 1,
9 ignored; xtask 7 passed, 2 failed, the same two as on the base (`repository_passes_policy`,
`documented_switches_are_read`), neither names this branch's files or switches; `go test` of
`tools/bench/portline` ok; `cargo build --profile diag -p victory --features diagnostics --bins`
exit 0. Not tested: anything in the title, and the bind paths of `draw/rest.rs` (no unit test
reaches `State::tables` with a sampler heap or the outside range; covered only by type-checking and
the pure rules).

## 10. Revision after run 8 (`20261129-054523-combined8`; A3 did nothing in the film)

### 10.1 Why the range came out as one slot (read again in the image; run 8's start lines)

- `+0x5cabe50` (run once: `+0x1a0e030` <- `+0x1a0ddb0` <- `+0x1eb9fd0`, one caller each) takes the
  range from the view heap's linear allocator and makes a **bump allocator** over it at
  `image+0x75e7c18`: `[+0]` the heap object, `[+8]` = `[image+0x75e7c20]` the **next free handle**,
  `[+0x10]` = `[image+0x75e7c28]` the end (the shape `+0x156c240` bumps with a compare-exchange on
  `[+8]`). Section 1.1 called `[+8]` the start: it is the start only until the first object takes its
  table. Right after, in the same function, the 62 ids' 124 objects take theirs (`+0x1a0df50` ->
  `+0x156c190` -> `+0x156c1c0`, table at `[object+0x10]` by `mov [rsi+0x10], rax` at `+0x156c1fd`),
  each moving `[+8]` on.
- Run 8 read the globals at 10:45:27.45, a second after the host heap was laid out (10:45:26.45), at
  the first device write into the heap after that (what triggers the read: `device_wrote`, from
  `descriptor::record`/`copy_simple`): set-up done, all tables taken, so `[+8]` stood one slot short
  of the end (341,783 against 341,784). Derived: the sum `+0x1a0e040` rounds every table up to four
  slots, the bump aligns only where a table begins, so the last table's padding is what is left.
- So the read was not too early but of the wrong global: no moment after the set-up gives the start
  from `[image+0x75e7c20]`.

### 10.2 Why the other parts read 0 too (run 8's port line, last line, totals since the world)

- `sampler_tables_bound=0`, `fell_samplers=0`: every sampler-heap table that reaches the bind either
  binds or falls back, both counted on the port line (exact per-thread cells). **So no draw of the
  film read a sampler table** (measured), with the part on ("in use yes" on its line). The title's
  samplers reach shaders as static samplers or through the whole sampler heap (2.1), not as tables.
  The range's failure did not gate this part (the parts were independent in the code already).
- `picked_bound=0`, `fell_index=0`: **not known whether index-picked tables occurred.** In
  `bind_filled` the picks are computed first, but a table that A2 did not note falls back as
  `NotFilled` before its picked slots are judged; with `VICTORY_TABLES_AT_FILL_STOP` 2,377 fills a
  frame were stopped at their first slot and `fell_not_filled` was 5,813 a frame, so picked tables,
  if any, hide there. Places made at creation (`VICTORY_VIEW_PLACES_AT_CREATE`) change what a
  place lookup finds (`fill_slot`'s outcome), not whether a part of this branch runs.
- The frame line's own figures were 0 even where something happened, for a second reason: the
  per-thread sums were handed to the shared ones only every 512 counts; the fallback counts once in
  eight frames on the submitting thread, so its "asked 0.00 times" never left that thread (derived;
  `guard_view_heap` 5.08 a frame shows it did ask). The port line's figures do not have this flaw.

### 10.3 Fixed

- **The range** (`tablesrest::span`, rule `span_of_tables`, pure): read once the set-up has stored 1
  into `[image+0x765118c]` (`mov byte [rip+0x5c43299], 1` at `+0x1a0deec`, after the loop over all
  62 ids); its end `[image+0x75e7c28]`, its start the lowest of the objects' tables (array at
  `image+0x7650d90`, `lea r14, [rip+0x5c42f8f]` at `+0x1a0ddfa`, 124 qwords: id `n` at `16 n` and
  `16 n + 8`), each table's slots from its layout (`[object+8] & !3`, set by `+0x156c230`; `u16` at
  `+8`). Every table on 0x80 bytes, 1 to 1,024 slots, inside the range; the next free handle between
  the last table's end and the range's end; then inside the heap below the pool. Four code windows
  compared in the mapped image first (`+0x5cabe50` whole, `+0x1a0ddfa..+0x1a0de2d`,
  `+0x1a0dee4..+0x1a0def3`, `+0x156c1c0..+0x156c201`); every title read through `host::read_into`.
  Before the flag: asked again at the next write; a rule that fails: the part off for the run, said
  once with the rule.
- **A start line per part** (`tablesrest::tell_parts`, when the heap is laid out): `part outside ON,
  its range is read once ... | part samplers ON | part picked ON | part pool ON, unless
  VICTORY_ALLOC_HEAP ...`, or `OFF (not asked)`, `OFF (VICTORY_TABLES_AT_FILL not in use)`, samplers
  `OFF (VICTORY_TITLE_ROOTS ...)`. The range's own line: `tables rest, part outside: ON: the N tables
  given from outside lie in the title's slots A to B` with `tables`, `table_slots`,
  `next_free_slot`; or `part outside: OFF for the run: <rule>`.
- **A figure per part on the port line, non-zero whenever the part is on and saw anything**:
  `rest_outside_seen` (slots of the range our device wrote, plus its tables at a bind),
  `rest_samplers_seen` (sampler-heap tables at a bind), `rest_picked_seen` (tables whose shader
  picks by an index, counted when the index is computed, before any other rule), `rest_pool_asks`
  (the fallback's asks with the pool left out). The Go reader knows them.
- **The frame line's counts** go to the shared sums at least once a frame per thread.
- Tests: `the_code_windows_name_the_globals_read` (every `[rip+d]` of the four windows reaches the
  global it is read for), `the_range_is_the_objects_tables_up_to_the_end` (the rule, and run 8's
  reading reproduced as what gave a short range).

### 10.4 Tests as run on the merge (measured, 2026-11-29, through the machine queue; logs `logs/suites2`)

Commit `56bfcd0ad` (`ebd1cb273` with `fast/combined8` `2f632a1e0` merged), profile `diag`,
`--features diagnostics`: victory-gpu 953 passed, 0 failed, 50 ignored (the six `tablesrest` tests
among them); victory-loader 108 + 2 + 1; victory-hle 196 + 1 + 1, 9 ignored; xtask 7 passed, 2 failed,
the same two as before (`repository_passes_policy`, `documented_switches_are_read`), naming none of
this branch's files or switches; `go test` of `tools/bench/portline` ok;
`cargo build --profile diag -p victory --features diagnostics --bins` exit 0. The first chain was
stopped at its two-hour limit while it waited behind a title run; the steps it had not reached ran
again on their own. Nothing run in the title.
