# Stage A2: host tables written at the title's fill (`fast/tablesfill`)

Branch `fast/tablesfill` off `fast/nativedesc` `cbca8a60f` (= `e520ee2b5` plus notes), worktree
`.worktrees/tablesfill`. Every figure is marked **read** (in code or in the title's image, with
where), **measured** (in a named file), **derived** (from what) or **assumed**. Image offsets are of
`game_scarlett_master.exe` 1.0.2.1. Nothing here was run in the title.

## 1. The three open points, verified before building

### 1.1 (a) Who reads a record's bytes 12 to 15, or the view heap's memory

- **Translated shaders never read the title's heap memory** (read, `crates/victory-shader`):
  descriptor loads become host heap handles; the only reads "of a descriptor as data" are
  `descriptor_data` (`emit/lower.rs` about 7095-7110), which rebuilds an image's sizes or a
  buffer's record count from the **host view's** dimensions and stops the translation for anything
  else ("a descriptor's address or format read as data"). Per-slot words a program reads come from
  the host's own table by host slot (`SLOT_STRIDES` and `VIEW_ADDRESSES`, `emit/shader.rs` 20-50;
  `slot_word`, `heap_view_address`, `emit/lower.rs` 3623-3660, 8441-8480), not from title memory.
- **Our layer reads 12 bytes of a record everywhere** (read): `ownbuf::record_words`
  (`ownbuf/records.rs` 247-258, also through the side store), `descriptor::record` writes 12 bytes
  (`descriptor.rs` `record`: tag and two words) and puts 12 into the side store (`side_put`). Our
  device's descriptor copies move 32 bytes (`source_record`, `descriptor.rs` about 1912) and the
  title's patched filler stores put 32 into the side store, so a fourth word would travel with a
  record but nothing reads it.
- **So bytes 12 to 15 are free. I did not use them** (my decision, against the brief's wording):
  a place is found by its record's key with a fixed mixer (`viewplace::cell_of`, the store is
  direct-mapped), which is the same arithmetic a place index in the record would save, with no
  lookup structure and no view looked up. Writing an index there would need a place reserved at
  every `create_*` (the context's own holders are written again per draw for constants and views
  made from bytes, `nativedesc.md` 1.1), and the side store and `record_words` carry 12 bytes. What
  the direct mapping costs instead: two live views in one cell evict each other (a miss, counted
  as "no place", the table goes the old way and the place is made again there). With 2^16 cells and
  8,000-10,000 views a frame (derived, `nativedesc.md` 3.A), about one view in seven shares its cell
  (derived: `1 - (1 - 2^-16)^10,000`); `VICTORY_VIEW_PLACES_CELLS=1048576` lowers that to about 1 %
  for 64 MiB of a heap the card does not see (derived). The run says which.

### 1.2 (b) The pool's block count (`+0x5c5ff00`)

All **read** in the decompiled export and the image's bytes unless marked.

- `+0x5c5ff00` (one caller, the graphics set-up `+0x2478440`, at its start of the pool) loads the
  bytes of a block from `[image+0xa943910]` at `+0x5c5ff34` (into `edx`; 0: 256 KiB) and the blocks
  from `[image+0xa943914]` at `+0x5c5ff62` (`8b 05 ac 39 ce 04`, into `eax`; 0: 32), rounds a block
  up to 64 KiB, and passes blocks times bytes as the third of the five sizes of `+0x1e86440`. Both
  globals are in `.data` past the file's raw bytes (zero at load): the title sets them at run time
  (216 and 128 KiB, measured in `alloc.md` 3.1); I did not find the writer (a copy of a settings
  block, most likely; not followed).
- `+0x1e86440` reserves one range for the five sizes and splits it in order: views, samplers, the
  pool, a fourth and a fifth part (`[image+0x75df188]` start, `+0x75df140`/`+0x75df138` the pool,
  `+0x75df148`, `+0x75df150`). So a smaller pool moves the fourth and fifth parts down; every
  pointer into them is worked out from the globals (the owned buffer's redirect says the same,
  `ownbuf/redirect.rs` 1-30; `gfxalloc.rs` reads the sizes from the globals).
- **The title's view heap ends with the pool**: `+0x2478440` calls `+0x5cabb00(start, views and
  samplers bytes + pool bytes)`, which makes the heap object at `image+0x75e7378` with that byte
  count over the descriptor size. With 216 blocks: 360,448 + 884,736 = 1,245,184 slots, the count
  measured (`nativedesc.md` 1.1). With N blocks: 360,448 + 4,096 N. **Nothing of the title's heap
  lies past a smaller pool.** (That 360,448 is "views and samplers" is derived from the measured
  pool start, `alloc.md` 3.1: the heap starts at the reservation and the pool 11 MiB in.)
- **Who else reads the count**: `+0x247ac20` keeps the pool's own copies (`[+0x75df1c8]`,
  `+0x75df1cc`, `+0x75df1d0`), consistent by construction; `+0x247af60` (called by `+0x2478440`
  after `+0x5c5ff00`, decompiled lines' order) copies `[image+0xa943914]` (if not 0) into
  `[image+0x6cee310]`, whose half is each context's budget of held blocks, tested by `+0x4e88f60`
  from about 400 call sites. The patch therefore writes the lowered count back into
  `[image+0xa943914]`, so the budget is what a title set to that many blocks would have.
  `[image+0x6cee310]` has a second writer, `+0x43c38a0` (from `[image+0x9c3d7f0]`), not followed.
- **When the smaller ring is full**: the take `+0x49b0` waits (`+0x10a2a0`, `+0x92eca0(1)`) and tries
  again until a fence has passed (read in `alloc.md` 1.3; I did not read it again). A wait, never a
  failure.
- **How fast the ring turns** (concern 5 of `nativedesc.md`): `alloc.md` 3.1 read the pool's
  records whole (216 blocks given back and waiting at every present, 87.5-92 taken a frame, 101 at
  most): about 2.5 frames. `tables.md` 15's "about once a second" was read from slot parts. I take
  `alloc.md`'s; with 144 blocks the ring is about 1.6 frames (derived).
- **Whether the fence guards our host slots too** (the premise of slot for slot, not in the brief):
  the title takes a block again only after its fence passed; our layer sets the title's fences
  only when the card has run the work: `queue.rs` 1-2 ("submitted lists run on the host GPU and are
  waited for"), and with `VICTORY_LATE_WAIT` `host.rs` 2930-2935 ("what the title is told ... when
  the card has really run the work, later than before and never earlier"; `late_signal`). Read, not
  measured. The same premise already carries the title's own constants in the pool under
  `VICTORY_OWN_BUFFER_REDIRECT` (the card reads them in place).
- **The patch** (`crates/victory-loader/src/pool_blocks.rs`): the 86 bytes from `+0x5c5ff34` to
  `+0x5c5ff8a` (the `edx` load to the `cmovne r14d, eax` that takes the count) compared whole; the
  six bytes of the load become `call stub; nop`. The stub loads the same dword, notes it and `edx`
  for the log, and only if a block is 128 KiB and the count is above N hands N back and stores it
  into `[image+0xa943914]`. Registers and stack as the title had them (`rcx` pushed and popped; the
  flags are set again before the title reads them). A window that differs: nothing written, the
  log says so, the layer's switch stays off. N is `VICTORY_TABLES_AT_FILL_BLOCKS` (33-215), 144 by
  default.
- **Fits** (derived, `tablesfill::tests`): this card's host heap is 1,000,000 with the null slot at
  999,999 (`nativedesc.md` 1.1). 144 blocks: title heap 950,272, 49,727 dynamic slots beside.
  148 is the most with 32,768 dynamic slots kept.

### 1.3 (c) The routine that writes a console-format record (`+0x4eeccb0`)

- Read (decompiled): `+0x4eeccb0(context, slot, bytes, size)` copies `size` bytes of constants into
  the compute allocator's block, then builds a **constant buffer** record in the compute holder's
  record `[ctx-0xaec0+slot*0x40+0x38]`: if the byte at `+0x18` of the device object is 0 it stores
  the console's 16 raw bytes (address `| 0x10000000000000`, size units `| 0x2403c00000000`), else it
  calls the device's slot `0x88` (`CreateConstantBufferView`). Its only caller is the jump
  `+0x4eecb30`, called only by the compute filler `+0x4eec8e0` (`bindholders.md` 1.1, index
  checked again). The same test of the device's byte `+0x18` makes the image's third default
  record (`image+0x75e7598`, set in `+0x2478440`).
- **Our device's byte `+0x18` is not 0**: `device.rs` 493-495 asserts it ("the title tests byte
  0x18 before inlining a device call"). So the raw branch does not run with our device: every such
  record is one of ours, made by `CreateConstantBufferView`. This agrees with the censuses (every
  record ours, `drawcensus.md` 6.3).
- How often in a run: no existing log line counts calls of `+0x4eeccb0`. The fill counts every
  named slot whose record is not ours ("not ours" in the line); with the above it should read 0.
  Its records are constant buffers anyway: with `VICTORY_ROOT_CONSTANTS=2` a table's constant
  buffers are root views and are not needed in the table (the fill leaves such slots alone).

None of the three changes the route, so no first report was sent.

## 2. Built (`VICTORY_TABLES_AT_FILL=1`, off by default)

Needs `VICTORY_VIEW_PLACES=1` (the places it copies from). Read at start: the pool's patch and the
host heap's layout; then per fill and per bind through `crate::opted!` (so `VICTORY_AB` can name it;
with it off the fill writes nothing and binds go the old way; the pool and the layout stay).

- `victory_loader::pool_blocks` (1.2) and in `apps/victory/src/run.rs` before the table fill's
  hooks: applied, the result told to `tablesfill::pool_patched`.
- The fill's hooks are the table fill's (`victory_loader::table_fill::SITES`, the three byte-checked
  call sites `+0x248c413`, `+0x321d3`, `+0x248c7d3` of `bindholders.md`/`tablefill.md`; wanted
  whenever `VICTORY_TABLES_AT_FILL` is), applied all or none (`tablefill::hooked` tells
  `tablesfill::fills_hooked`).
- The host heap (`descriptor/host.rs` `HostHeap::new`): for the title's main view heap (more slots
  than `title_reach()`), with the pool patched and no raw twins, `one_to_one` lays it out slot for
  slot: every title slot a host slot of the same number, what is left past it dynamic (49,727 with
  144 blocks), at least `FLOOR` (32,768) or the old layout. The log line "tables at fill: the
  title's view heap is the host's slot for slot" names the count, the dynamic slots, and what the
  pool asked (blocks, bytes a block) and has.
- **At the fill** (`tablesfill::filled`, on the title's thread, first in `tablefill::filled`): the
  table's slots by the layout (`+8` the slot count, runs at `+0xb/+0xd/+0xf`, entries from `+0x18`,
  slot `(e >> 11 & 0x7fe0) / 32` as the filler writes), each record read where the title just wrote
  it (`record_words`, through the side store on the mapping), and `HostHeap::fill_slot`: under the
  slot's stripe lock (the same as `mirror`'s), a record not ours, a constant buffer's or a slot a
  list has for itself is left; a slot that shows the record already is left as it is; otherwise
  `viewplace::fill_into` copies the place of the record's key at the epoch now (`CopyDescriptorsSimple`
  from our CPU-only heap into the shader-visible slot) and the slot gets what `mirror` gives a made
  slot: the record (`made`, `quick`), the hold of the place's resource, its stride word and view
  address, the buffer sets, out of the placed spans, the frame it was a table's. No making, no view
  looked up, no hashing, no store keyed by bytes. Per slot a note (the fill's number and what became
  of the slot) and per table its first slot's note and the count of buffer moves at the fill
  (`Notes`, 12 bytes a title slot, never freed).
- **At the bind** (`State::bind_filled`, before everything else of `State::tables` but bindholders'
  runs): a table whose first slot has a fill's note, whose every entry read (constant buffers aside,
  which are root views) was written by that fill, and under which no buffer moved, is bound at the
  title's own offset (the caller's default) and put in the mask that every later loop of
  `State::tables` skips: no `own_table` hash, no `table_entry`, no `mirror`, no table made afresh.
  What it reads is made ready in the list from the view each slot shows (`shown_view`: the slot's
  record key and the views table), as `table_entry`'s and `bind_run`'s readiness does
  (`known_ready` / `readable_noted` with `VICTORY_READS_ONCE`, else `readable`; textures out of the
  queue of those picked by index).
- **Fall-backs, per table at its bind** (`tablesfill::Why`), each with what removes it:

| reason | what it is | what removes it |
|---|---|---|
| not filled | no fill note at the table: tables given from outside (`+0x4fa8620`, filled by `+0x4fd29e0`, about 170 a frame), tables of another heap, tables filled while the switch was off | the outside filler hooked the same way (its tables live in the title's persistent slots, which our device's copies already mirror slot by slot: a note per object table at `CopyDescriptors*`); not built here |
| constants through the table | the shader reads a constant buffer through the table (`has_cbv`), or constants are not root views | `VICTORY_ROOT_CONSTANTS=2` covers the rest; such shaders' tables: their constant buffers made views in place of the ring slot (port 5), or the title's root layouts |
| picked by index | the shader picks slots by an index it computes from a constant (`group.indexed`) | the fill writes every slot the layout names, so the index's slot is written too if the layout names it; lifting the rule needs the bind to compute the index (as the fresh path does) and check that slot's note: not built, kept as bindholders kept it |
| moved since the fill | a buffer gone to the card, or another buffer object over the memory, between the fill and the bind (bindholders' rule) | **stage B** (owned buffers: a view names a card resource that does not move) |
| no place | a slot whose view had no place at the fill: its first use, or its cell taken by another view | the place made at the view's creation instead of at first use (needs the host copy at creation: **stage B**), or more cells |
| place stale | a slot whose place was of another epoch: any host copy let go, a buffer promoted, a release, a texture made whole since the place was made (one global count, concern 2 below) | **stage B** (no host copies to let go), or a validity per copy instead of one global count |
| not ours | a record not ours, or a slot a list has for itself (`VICTORY_CONSTANTS_IN_PLACE`) | 1.3 says the first should be 0; the second goes with constants in place |
| changed | a slot written since the fill, or whose view is gone | should be 0 (the title rewrites a ring slot only after its fence) |
| heap | sampler tables, another heap, a table past the heap | sampler tables are not written at the fill (not built) |

- **Figures**: the line `tables at fill per frame (VICTORY_TABLES_AT_FILL now on|off)` (fills, slots
  by outcome, the fill's time on the title's threads, binds, bound as filled, entries made ready,
  the binds' time, fall-backs by reason, the check); the port-conditions line gets `tables_at_fill`,
  `tables_fell_back` and six of its parts `fell_not_filled`, `fell_no_place`, `fell_place_stale`,
  `fell_moved`, `fell_shader`, `fell_other`; the Go reader knows them and counts any fall-back as
  "not zero" for (A) (only where the line has the figure: old logs are judged as before).
- **The check** (`VICTORY_TABLES_AT_FILL_CHECK=<n>`): every n-th fill on a thread, each slot written
  is also made the old way (`make_twinned` into a CPU-only descriptor of ours) and its bytes and
  resource compared with the place's (differences: "bytes", "resource", "not made"; the first of
  each logged with the view); every n-th bind on a thread, each entry's record as the title's table
  has it now is compared with the record the slot shows ("records"). The first compares what the
  card reads with what the old making would have put there at the fill; the second, that nothing
  rewrote the table or the slot between fill and bind. A difference of either kind is a wrong
  picture.

## 3. What the stage does not do (said, not worked around)

- Sampler tables and the outside filler's tables stay on the old path (counted).
- Readiness stays per bind and per entry (stage B's): the bind still looks up each entry's view and
  asks `known_ready`/`readable`. That is not descriptor work for condition (A), but it is work per
  draw.
- The fill does not queue textures for the texture pass and does not keep a stale placed view
  showing while a new one waits (`mirror`'s `keep_views`, `show_new_later`): those are for slots
  shaders pick by index; a ring slot is read through its table only (assumed: no shader picks a
  ring slot from the whole heap; the stride and address words are written all the same).
- `root_tables_made` (root views bound as one-view tables) is not of the title's tables and stays.

## 4. Tests and checks as run (measured, through the machine queue; logs in the session's temp folder `logs/suites1`)

Tested tip `d9801db46` (`fast/tablesfill` with `fast/combined` `674661b2a` merged). Profile `diag`,
`--features diagnostics`, `tools/bench/drawbind/suites.sh`:

- victory-gpu: 893 passed, 0 failed, 50 ignored (869 on `e520ee2b5`). The six new tests pass: five in
  `tablesfill::tests` (slot arithmetic, a table on a slot and inside the heap, the layout entry's
  slot, the notes, the fall-back rule) and `viewplace::tests::a_fill_copies_a_place_of_the_epoch_now_and_nothing_else`
  (a device test: it returns early without a host device, and the log does not say which it did).
  None of the known flaky tests failed in this pass, so none was run alone.
- victory-loader: 108 + 2 + 1 passed (105 before): the three `pool_blocks` tests, among them the
  stub run as code (lowered and stored back only for 128 KiB blocks above N; `rcx` kept) and a
  window of another build left untouched.
- victory-hle: 196 + 1 + 1 passed, 9 ignored.
- xtask: 7 passed, 2 failed, the same two as on the base (`policy::tests::repository_passes_policy`,
  `switches::documented_switches_are_read`); neither names this branch's files or switches.
- `go test` of `tools/bench/portline` (with the new figures and a test that a fall-back makes (A)
  "not zero" and that old logs are judged as before): ok.
- `cargo build --profile diag -p victory --features diagnostics --bins`: exit 0.

Not tested: anything in the title. The fill, the bind's fast path, the check, the pool's patch on
the real image and the heap's layout have run only as far as the unit tests above reach.

## 5. The proposed run (one; not made)

- **Set**: `tools/bench/combined/combined6-env.txt` (`fast/combined`) as it is (it has
  `VICTORY_VIEW_PLACES=1`, `VICTORY_VIEW_PLACES_CHECK=64`, `VICTORY_ROOT_CONSTANTS=2`,
  `VICTORY_READS_ONCE=1`, `VICTORY_TABLE_SLOT_WORDS=1`, `VICTORY_PORT_DESCRIPTORS=1`,
  `VICTORY_OWN_BUFFER_REDIRECT=1`) plus `VICTORY_TABLES_AT_FILL=1` and
  `VICTORY_TABLES_AT_FILL_CHECK=64`, the whole film, a cache folder of its own warmed with this
  binary. **Not** alternated in `VICTORY_AB`: the pool and the heap's layout are set at start, so an
  off phase is the old path over a smaller pool and a moved heap, not run 6.
- **Read, in this order:**
  1. The start: "pool blocks: ... at most 144" and "tables at fill: the title's view heap is the
     host's slot for slot" with `asked_blocks=216 block_bytes=131072 blocks=144`,
     `count_is_views_plus_pool=true`, `count=950272`. Anything else: stop there.
  2. The device: removed or not (DRED if it was); "no free dynamic descriptor slots" and copystat's
     dynamic refusals. With 49,727 dynamic slots this is the first risk; if it shows, the next run
     sets `VICTORY_TABLES_AT_FILL_BLOCKS=128` (115,263 dynamic, a ring of about 1.4 frames).
  3. The check: fills checked, slots, bytes, resource, not made; binds checked, records. **Every one
     must be 0.** A difference is a wrong picture; the first is logged with its view.
  4. `tables at fill per frame` and the port line: `tables_at_fill` against `tables_fell_back` and
     its parts; slots by outcome at the fill. (A)'s own figures are 0 for the tables that took the
     path by construction (they skip every counting site); what stays is what fell back.
  5. Running time: the fill's ms on the title's threads, the binds' ms, the list threads
     (`list::thin`) and the title's recording threads in the timeline windows; the title's own
     fence waits (`fencewait`; a smaller ring waits sooner).
  6. The film whole at 155 to 190 s by the captures, against run 6's.
  7. The frame, as measured.
- **What each outcome means:**
  - check 0, fall-backs mostly "place stale": the global epoch throws places away faster than views
    repeat (concern 1); the stage is right, (A) waits for stage B or a validity per host copy.
  - check 0, mostly "no place": too few cells or first uses; next `VICTORY_VIEW_PLACES_CELLS=1048576`.
  - check 0, "moved since the fill" large: promotions or answers moving between fill and bind (B).
  - "not ours" or "changed" above 0: a writer or rewrite this reading did not find; the first
    logged names the slot.
  - check not 0: off until the first difference is understood.
  - the frame down and the title's fence waits up: the ring is too small for how far the card lags;
    more blocks cost dynamic slots one for one.

## 6. Concerns about the existing code (separate from the result)

1. **Places go stale on any host copy let go anywhere** (`viewplace::epoch`, `host::copies_gone`,
   nativedesc concern 2): the fill can copy only a place made at the epoch now. What the run shows
   as "place stale" is this. Sure of the rule, not of its size.
2. **The old path never remakes a title slot when a copy moves** (`HostHeap::mirror`'s quick path
   checks the record's key only): a slot made before a buffer promotion keeps naming the old copy
   until its record changes; bindholders checked promotions at its bind for this reason, the
   own-slot path does not. Under the layout this path also covers slots 720,001 to 950,271, which
   were tables made afresh before. Medium: I read no remaking by resource for promotions beyond
   `descriptor.rs` about 1620.
3. **The fill trusts the title's fence for our host slots** (my premise, read in `queue.rs` 1-2 and
   `host.rs` 2930-2935, not measured). Nothing checks it; the bind check would show a rewrite, not a
   card that read late. A cheap guard (host submissions finished at the block's take against those
   of its last binding list) is not built.
4. **Dynamic slots shrink from 279,998 to 49,727** under the layout; root views bound as one-view
   tables (about 2,000 made a frame by an old line) and the constants' rest tables still take them,
   and a refusal makes a draw read slots never made for it (`DYNAMIC`'s comment: the card stopped).
   Sure of the shrink, not of the demand.
5. **The heap pass and port 2 still mirror the filler's marked slots** (`sync_heaps`): they find a
   filled slot made and return, but read every marked record; per-slot work the port line's
   `slots_mirrored` does not see (`for_draw=false`). Sure (read).
6. **`TITLE_REACH`** (720,000, "the highest view slot the title's own heap reaches") is the measured
   end of mirrored slots, not of the title's heap (the ring reaches 1,245,183). Naming; sure.
7. **`suites.sh` knows three flaky tests, the brief six**: the other three would be reported as
   "UNEXPECTED" and run alone; nothing failed this time. Naming.

## 7. What I could not verify

- Anything in the title (no run granted): the patch on the real image, the heap's count, the fill's
  cost, the fall-backs' sizes, the check.
- Who sets `[image+0xa943914]` to 216, and the second writer of `[image+0x6cee310]` (`+0x43c38a0`).
- That our fences are set only after the card ran the work in every mode of the combined set.
- That no shader picks a ring slot from the whole heap by an index (assumed; the fill writes the
  stride and address words, not the texture queue).
- Whether the viewplace device test reached the card in the test process.
