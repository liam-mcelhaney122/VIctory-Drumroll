# P3: host descriptors made at the title's table fill, bound as a run. Notes of the `fast/bindholders` agent

Written 2026-11-27 by the implementation agent (Opus), worktree `.worktrees\bindholders`, branch
`fast/bindholders` off `fast/next` `83e1cf8a5`. Words: **read** (in `game_scarlett_master.exe`
1.0.2.1 with `dis.py`, in the decompiled C's caller lines, or in our source, with where),
**measured** (a run or test, named), **derived** (from what), **assumed**. Title addresses are
image offsets.

## 0. State (end of the run turn, 2026-11-28 ~00:30)

- Branch `fast/bindholders` tip `18d9fcbcc` (8 commits on `fast/next` `83e1cf8a5`); staged binary of
  it in `bench\bindholders-exe\`; cache of my own `bench\bindholders-exe\cache-own`. 8 title runs
  used (section 6), plus one warm step. Results in section 8. The text below "parked" is kept as
  written at the time.

## 0.0 (parked for a restart, 2026-11-27 evening)

- **Built and committed**: `fast/bindholders` tip `c83e35e25` (three commits on `fast/next`
  `83e1cf8a5`), worktree clean, nothing half done in any file. **Tested**: victory-gpu 675 passed /
  0 failed / 44 ignored, victory-loader 75 / 0 (diag profile, diagnostics), at `c83e35e25`.
- **Staged binary** of `c83e35e25` (diag, diagnostics): `%LOCALAPPDATA%\DexNom Runtime\bench\bindholders-exe\victory.exe`
  (+ `.pdb`); not installed. Reproducible: `python tools/bench/cargo_slot.py build --profile diag
  -p victory --features diagnostics` in the worktree, copy `target\diag\victory.exe` and `.pdb`
  there. Nothing else of mine lives only in a temp folder (the scratch patch scripts are applied
  and committed; `dis.py` is the parent's, at the path the brief names).
- **No title run yet**: runs are taken one agent at a time; order was owned buffer, owned
  resources, root layout, then this branch. Sections 6 and 7 are to be filled from the runs.

### 0.1 Next, exactly (when the run turn is given)

1. Rebuild only if the tip changed; else use the staged binary (do not rebuild between measuring
   runs: a new binary disturbs the driver for two or three runs, `drivercomp.md`).
2. **Check run** (counts only): `python tools/bench/cargo_slot.py --all -- python tools/bench/bench.py run --label bh-check --console series-s --exe "%LOCALAPPDATA%\DexNom Runtime\bench\bindholders-exe\victory.exe" --sample 150 --env VICTORY_AB=8,VICTORY_BIND_HOLDERS --env VICTORY_BIND_HOLDERS_CHECK=1`
   (check `cargo_slot.py --help` for the exact `--all --` form). Read the `bind holders per frame`
   lines of on phases: `differ` must be 0 (outside / own / default; bytes, words, views, gone);
   note `records changed since the fill` (stale), `store full`, `places in use`, `again (copies
   gone)` and `host copies let go` (if entries are made again every frame, revisit the
   `copies_gone` rule in `slot_of`), fill ms of the title's threads, tables / slots bound against
   gone the old way by reason, and the own-holder gap attribution (made / copied / moved / unseen,
   graphics against compute) for section 1.1. Any `differ` above 0: find the kind, fix, test,
   rebuild, check again before timing.
3. **A/B runs** (2-4, same binary): `--label bh-ab<N> --sample 240 --env VICTORY_AB=8,VICTORY_BIND_HOLDERS --env VICTORY_CAPTURE=<folder outside the repo, e.g. %LOCALAPPDATA%\DexNom Runtime\bench\bindholders-frames\abN> --env VICTORY_CAPTURE_WORLD=1`;
   one of them with `--env VICTORY_TABLE_COSTS=1` for the parts ("bound by runs" against own
   entries mirrored / made readable). Read with `tools/bench/abphases.py` (list-thread ms a frame,
   µs per list call), `rffit.py` / `ab_fit.py` (frame = base + per-1,000-draws + switches); drop
   phases with `without a host pipeline: being made`; a run whose `summary.txt` driver background
   is above ~100 ms a frame gives counts, not times. Picture: `tools/bench/picdiff.py --run <run>
   --frames <capture folder> --sheets <out>`, and look at the sheets.
4. Fill sections 6 (runs, counters table) and 7 here, report with `[VXNQR]` first.

## 1. What the title does at the fill (read)

- Every table a draw or dispatch takes is filled by one of three calls (`+0x248c413`, `+0x321d3`
  graphics into `+0x4d9efd0`; `+0x248c7d3` compute into `+0x4eec8e0`); `victory_loader::table_fill`
  already hooks their return, byte-checked (`tablefill.md` 1, 3). Nothing new is patched in the
  title for this change.
- Layout: slot count at `layout+8` (u16), counts of three runs at `+0xb`, `+0xd`, `+0xf`, entries
  as dwords from `+0x18`: holder slot `e & 0x7ff`, byte offset `(e >> 11) & 0x7fe0`
  (`drawcensus.md` 2).
- **The compute filler reads the same holder arrays of the same context** (read, `+0x4eec8e0`
  listing: `rcx` is the context plus 0x12300; holders at `[rcx-0x122c0+n*8]` = `ctx+0x40`,
  `[rcx-0xe940]` = `ctx+0x39c0`, `[rcx-0xcdc0]` = `ctx+0x5540`; make-anew words at `[rcx-0xc100]`
  = `ctx+0x6200` and `[rcx-0xb240]` = `ctx+0x70c0`, the graphics filler's own; defaults
  `image+0x75e7540`, `+0x75e7570`, `+0x75e7598`).
- **The own holders' records are rewritten in place** (read, `+0x4d9f200`): the constant made anew
  is described to our device's `0x230` (`create_placed_srv`) with the record handle
  `r9 = [ctx+0x321b8+n*32]`, the holder's own fixed record (`r14 = ctx+0x321a0+n*32` is returned
  and stored in the slot). So an own holder's record pointer stays and its bytes change at each
  make; its earlier records never come again (a constant made anew lies at a new address in the
  frame allocator).

### 1.1 The census's gap (own records changed against makes counted), by reading

- The compute filler's makers are `+0x4eecb20` (`add rcx, 0x12300` / `jmp +0x4eecb40`) and
  `+0x4eecb30` (`jmp +0x4eeccb0`) (read). **Their only caller is the compute filler** (decompiled
  C's caller lines: `+0x4eecb40` called from `+0x4eecb20` only, which is called from `+0x4eec8e0`
  only; likewise `+0x4eeccb0`). The census hooked only the graphics makers `+0x4d9f200`,
  `+0x4d9f510`.
- `+0x4eecb40` is `+0x4d9f200`'s twin on the compute allocator: same copy, same device `0x230`
  call, but with `rdi` = `ctx+0x12300`, so its own holders lie at `ctx+0x31d20+n*32`, record at
  `[ctx+0x31d38+n*32]` (read: `lea r14, [rdi+rsi+0x1fa20]`, `mov r9, [rdi+rsi+0x1fa38]`).
  **Derived:** the compute own holders lie 0x480 (36 slots) below the graphics ones: compute
  holder `n+36` is graphics holder `n`, the same 32 bytes and the same record. A compute make
  therefore changes records that graphics fills then copy, and the census counted those changes
  with no make it had hooked.
- `+0x4eeccb0` (compute views from bytes) writes either 16 raw bytes into the record directly
  (`mov [r8], rdx` / `mov [r8+8], rdx`, `r8 = [holder+0x38]`) or calls our device's `0x88`
  (`CreateConstantBufferView`) on another branch (read). The census saw every record as one of
  ours (index, constant, placed: `drawcensus.md` 6.3), so the raw-bytes branch did not run there
  (**derived**; which branch condition holds is not read).
- Whether the compute makers account for the **whole** gap is not settled by reading: compute
  tables are 170-460 a frame (`tablefill.md` 4), and the gap is 3,600-6,400 records a frame. The
  check mode measures it (section 4.4): every write of a record through our device is counted by
  the slot's address, and at each fill an own holder's changed record is put down to the writer
  whose count moved since that holder's last fill (made, copied, none seen), by fill kind.

## 2. The design

### 2.1 Store (`crates\victory-gpu\src\bindholders.rs`)

- A CPU-only descriptor heap of ours (`VICTORY_BIND_HOLDERS_PLACES`, default 65,536 places, 2 MiB
  at 32 bytes; place 0 a null view). One host descriptor per **(holder pointer, the 32 bytes the
  filler wrote)** (the census: a holder's address is reused, so never the pointer alone). Null
  holders key as holder 0 with the default record's bytes.
- Index: 256 stripes by holder (a mutex and a hash map each), so all records of one holder are in
  one stripe; the context's own holders keep only their latest record (the earlier one's place is
  given back `AGE` frames later). Before the stripe, a per-thread direct-mapped front of 4,096
  answers valid within the frame: a holder bound 6-7 times a frame (census) goes through its stripe
  once per thread and frame. **Lookup cost: to be measured** (`FillCycles`, the fill's whole time
  per frame on the title's threads).
- Validity (all from the code's own rules, `descriptor/host.rs` `ListViews`, `host.rs`
  `COPIES_GONE`, `descriptor.rs` `forget`):
  - the record names the same view: index views carry the view table's generation; a released
    resource moves `descriptor::forgets()` (new counter), and an entry seen after that is compared
    with what its record names now (`descriptor::view`), else made again;
  - the host copy behind it is the one a making would find: the entry holds what its descriptor
    names (so `shadow::let_go_idle` and `texture::let_go_idle`, which take only copies nothing
    holds, cannot let it go); any copy let go and any placed texture shown at other levels moves
    `host::copies_gone()`, and an entry seen after that is made again **in a new place** (the old
    place stays readable for runs made before, given back `AGE` frames on).
  - Age: an entry not seen for `AGE` = 240 frames gives its place back (a sweep per stripe at most
    every 32 frames). Runs live 8 frames, so a run never names a place given back.
- Places are written under a stamp (odd while written, even after); a run keeps the stamp of each
  place; the bind checks stamps before and after its copy.

### 2.2 At the fill (the title's threads)

`tablefill::filled` (the existing hook) calls `bindholders::filled` when the switch is set at start
(in both phases of an A/B). For each slot `0..slots` of the table (holders from the layout's
entries, 0 for a slot no entry names): not a view record: the null place; a constant buffer's
record (named whole, or a table entry that is a constant buffer view): the null place and the run
marked "holds constants"; else the store's place (found or made). A run is kept by table address
only if every slot got one (store full: none, counted). Runs: 64 stripes of maps by table, pruned
by age.

### 2.3 At the bind (`draw::State::tables`, list threads, with and without `VICTORY_THIN`)

`State::bind_run`, before the own and made-afresh paths, per table group:

- taken only where a run can stand for the table: constants are root views (`plan.rooted`, no
  constant buffer read through the heap, no `VICTORY_PORT_CBV`, no card constants), the shader
  picks no slot by index, the table is in a view heap, a run exists, covers the slots the shader
  reads (`max_dword/8 + 1`), and its first and last records still equal the run's (every record in
  the check);
- `n` dynamic slots taken (as tables made in one go: `batched`, made to read nothing when given
  back), **one `CopyDescriptors`** of the run's places into them (`HostHeap::put_run`), slot words
  for the table of element strides written after the copies (P6: the word was computed once at
  the making, `slot_word`), the run held by the list until it gives its slots back (it holds every
  descriptor's resource); a run the list copied already is bound in the same slots again;
- the table's offset points at those slots (`made`, as a table made afresh);
- the title's own slots of the table marked a table's, texture slots out of the queue of textures
  picked by index once per recording, made where they are when read (`mirror_after`): what a table
  made afresh does;
- **what stays per draw**: per entry the shader reads, the readiness in the list: `known_ready`
  (`VICTORY_READS_ONCE`) else `readable_noted` (buffer copies refreshed, textures uploaded, put in
  the read state). **Where the P1/P2 test sits**: in `bind_run`'s readiness loop, before
  `known_ready`: a view whose resource is owned by the host (no refresh, no upload) would be
  skipped there, and its slot's per-draw work would then be the copy alone.

### 2.4 Root layouts (`fast/rootlayout`)

The run's offset goes out through `made`, as a table made afresh, so it reaches the shader by
whatever the bind does with `made` (today the user-data dword; under `VICTORY_TITLE_ROOTS=1`
`b<i> space 3`, `rootlayout.md` 2). Under `VICTORY_TITLE_ROOTS=1` `VICTORY_ROOT_CONSTANTS` is off,
so `plan.rooted` is false and every table goes the old way (counted `NotRooted`): nothing of this
change acts there until constant buffers are root views under that layout too.

### 2.5 Tables given from outside the fill (`+0x4fa8620`)

Left on today's path: a table without a run (`NoRun`, table and slots counted). The bind cannot tell
them from tables bound past a fill's first slot (the same as `tablefill.md` 7).

## 3. Shared files touched (small, separate places)

- `crates\victory-gpu\src\draw.rs`: two `State` fields and a third for slots of runs, their release
  in `release_dynamic_slots`, the frame line, the run pass at the head of `tables` and its skips in
  the own and direct loops, `bind_run`, one test.
- `crates\victory-gpu\src\tablefill.rs`: `wanted()` also for this switch, `hooked()` and `filled()`
  tell `bindholders`, `descriptor_size_ok` made `pub(crate)`.
- `crates\victory-gpu\src\descriptor\host.rs`: `HostHeap::put_run`, `make_beside`, `null_beside`.
- `crates\victory-gpu\src\descriptor.rs`: `forgets()` (bumped in `forget`), device-write counts
  for the gap (diagnostics, check on only).
- `crates\victory-gpu\src\tablecosts.rs`: part "bound by runs".
- `crates\victory-gpu\src\lib.rs`: the module.
- `crates\victory-loader`: nothing (the existing byte-checked fill hook is used).

## 4. Switches, counters, check

- `VICTORY_BIND_HOLDERS` (set at start, or named in `VICTORY_AB`; `crate::opted!` inside the run).
  Off: nothing is hooked or made unless `VICTORY_TABLE_FILL`/`VICTORY_DRAW_CENSUS` hook the fill
  for themselves; the bind path is not entered.
- `VICTORY_BIND_HOLDERS_CHECK=1` (diagnostics): every record of a run compared at the bind (a
  change since the fill: `Stale`, the table goes the old way); every slot of a newly bound run made
  again from the table's record now, as the old way makes it, into a scratch place and compared
  byte for byte with the store's descriptor and slot word; differences counted by holder kind
  (outside, own, default) and by what differed (bytes, word, view, gone). Also the gap census
  (1.1).
- `VICTORY_BIND_HOLDERS_PLACES`: store size.
- The frame line `bind holders per frame (...)`: fill (tables, runs kept, slots by holder kind,
  makes by holder kind, remade by reason, store full, evicted, places in use, ms of the title's
  threads), bind (tables and slots bound by a run, of them bound again, tables and slots gone the
  old way by why, readiness asked and skipped, ms of the list threads in the run binds), check, gap.
- With `VICTORY_TABLE_COSTS=1`, `State::tables` time is split into parts; the run binds are the
  part "bound by runs".

## 5. Tests (measured, 2026-11-27, diag profile, diagnostics)

- `draw::in_place_tests::a_table_bound_by_its_run_is_the_table_made_from_its_records` (host
  device): a table written as the filler does (a constant buffer, five placed buffer views, one
  twice, a slot with nothing) under a test layout and context; the fill makes five descriptors, a
  second fill of the same records by the same holders makes none; the bind copies the run into
  dynamic slots whose bytes equal the old making slot by slot, the constant buffer and the empty
  slot read nothing, a second bind in the same list takes the same slots; given back, the slots read
  nothing; a record rewritten after the fill keeps the run from being bound.
- `bindholders::tests` (3: counters, front slots, stripes).
- `victory-gpu`: 675 passed, 0 failed, 44 ignored. `victory-loader`: 75 passed, 0 failed.

## 6. Runs

(To come: check run first; then `VICTORY_AB=8,VICTORY_BIND_HOLDERS` with saved frames.)

## 7. What is not proven

- Everything about the title's behaviour under the change: no run yet.
- That a stored descriptor equals a making at the bind in the title (the check measures it; the
  test shows it for placed buffer views only).
- That `copies_gone` does not move so often that entries are made again every frame (counted).
- That the compute makers explain the census's gap (counted in the check run).

## 6. Runs (turn given 2026-11-27 ~21:45, after the restart at 20:42)

Binary `c83e35e25` (diag, diagnostics) at `bench\bindholders-exe\victory.exe`; cache of my own
`bench\bindholders-exe\cache-own` (a copy of the installed `cache\` taken 21:5x, so the installed one
is never written); `warm.py` there (the warm step with bench.py's environment).

- **Warm step** (before any run): `victory.exe warm --jobs 4 --used` into `cache-own`, installed
  settings plus `VICTORY_AB=8,VICTORY_BIND_HOLDERS` (shaders do not change with the switch): fills
  the binary's driver cache emptied by the restart and the library. Output `bench\bindholders-exe\warm.txt`.
  Result: 3,255 pipelines made in 725 s (7 without a host pipeline), all 3,255 in the library.
- **Run 1, `bh-check`**: for the check's counts (all must be 0 before any time counts), the
  store's behaviour (full, made again, places), what share of slots runs cover, the own-holder gap.
  `VICTORY_AB=8,VICTORY_BIND_HOLDERS`, `VICTORY_BIND_HOLDERS_CHECK=1`, frames every 8th world
  frame to `bench\bindholders-exe\frames-check`. Change carried: all of `c83e35e25`.
  Result (`20261127-222512-bh-check`, **measured**, medians of the 113 on-phase lines): check
  compared 33,184 slots a frame, **0 differed in every line** (outside, own, default; bytes, words,
  views, gone); runs bound 5,896 tables / 38,792 slots a frame, 5,576 binds without a run; stale
  0 median (1,395 summed over lines: runs left at an address whose new fill was not kept, the store
  being full, fixed in `0dcaff08b`); store full from ~03:28 (65,536 places: 3,600 own views made a
  frame plus 700 made again after host copies were let go, each place held 10 frames); fill 58 ms of
  the title's threads a frame (both phases: the fill ran in both); gap: own records changed 6,727
  graphics + 428 compute a frame, **all with a device write at the record seen since the holder's
  last fill (made 7,114, copied 0, record moved 0, none unseen 0)**. Pipelines: 7 compute refused
  (`The parameter is incorrect`), 79-694 draws a frame dropped without a host pipeline in both phases,
  "being made" only in the first ~2 minutes. Counts only, no times.
- **Run 2, `bh-check2`**: binary `0dcaff08b` (fill only while used, stale-run drop, 262,144 places,
  make time apart, no-run-past count): check again (0 differences needed), store no longer full,
  what share of the slots is covered, where no-run binds come from; also warms the new binary's
  driver cache. Same switches as run 1, frames to `frames-check2`.
  Result (`20261127-224239-bh-check2`, measured, on-phase medians): store full 0 (places up to
  100,475), stale 0, tables without a run 5,437 binds a frame and **none lies past a run's start**
  (so they are tables no fill wrote: those given from outside), bound 6,555 tables / 47,605 slots a
  frame; check 39,370 compared a frame, **4 a frame differed in one second (03:46:39, outside
  holders, bytes)**, 0 in every other line. Cause (read in the log): that second follows a burst of
  buffer copies put in the card's memory (`cardonly` promotions: a view is then made on another
  copy, and `copies_gone` does not move). Fixed in `33d7c17fa`. Fill 55 ms of the title's threads a
  frame, of it 10.5 ms making (check on). Driver background 113 ms a frame: no times.
- **Run 3, `bh-check3`**: binary with promotions in the entries' and runs' validity: the check
  again, all differences must be 0. Same switches, frames to `frames-check3`.
  Result (`20261127-225534-bh-check3`, measured): **check 39,753 compared a frame (median of 120
  on-phase lines), 0 differences in every line, all kinds**; stale 0; promotions happened (runs
  sent the old way for it: 1,001 summed over lines); bound 6,759 tables / 47,966 slots a frame; no
  run 5,586 binds a frame; fill 54.5 ms of the title's threads a frame (11.5 making; check on).
  Driver background 117 ms a frame: no times.
- **Run 4, `bh-ab1`**: binary `33d7c17fa`, no check: the timing (frame, list threads, submitting
  thread, the fill on the title's threads, binds) on against off in one run, and the picture.
  `VICTORY_AB=8,VICTORY_BIND_HOLDERS`, 240 s, frames every 8th world frame to `frames-ab1`.
  Result (`20261127-230147-bh-ab1`, measured; driver background median 97 ms a frame; 7 refused
  compute pipelines and 46-1,537 draws a frame dropped without a host pipeline in both phases;
  "being made" in the first minutes only): `abphases.py` each on phase against its off
  neighbours (20): **µs per list call x0.837 (17 lower), list-thread ms x0.828 (15), frame median
  x0.982 (11)**; pairs (21): frame x0.962 (15), µs a call x0.831 (17). `abmore.py` (23 on phases):
  frame x0.994 (14), **CPU user x0.959 (15)**, kernel x0.952 (13), submitting thread x1.039 (10).
  On phases: fill 57.8 ms of the title's threads a frame (13.3 making), run binds 48.9 ms of the
  list threads; tables made afresh x0.003, own tables read x0.73. Coverage (on medians): fill
  41,169 slots in runs (16,665 outside holders, 13,992 own, 3,005 default, plus 8,940 constant
  slots that read nothing); bound 6,693 tables / 47,051 slots, 978 of them a run bound again; no
  run 5,420 binds. Picture: 568 frames in phases, 285 off / 283 on; strongly green 0.001 / 0.002 %
  max, flat saturated 0 / 0; sheets `bindholders-exe\sheets-ab1` looked at: whole shots, cards with
  whole text, figures and cars on both sides; the club's low-detail figures and a washed daylight
  frame occur on both sides.
- **Run 5, `bh-ab2`**: binary `c02aff596` (counts added in place: the old count copied a 460-byte
  array twice a call, several calls a slot): the same A/B again, for the fill's and the binds' cost
  without that, and a second timing. Frames to `frames-ab2`.
  Result (`20261127-232639-bh-ab2`, measured; **driver background median 16 ms a frame: a clean
  run**; 7 refused compute pipelines, 46-1,346 draws a frame dropped in both phases): `abphases.py`
  (20 on phases against their neighbours): **µs per list call x0.865 (19 lower), list-thread ms
  x0.847 (17), frame median x0.965 (12)**; pairs (21): x0.838 (18), x0.859 (18), x0.984 (11).
  `abmore.py` (23): frame x0.981 (13), **CPU user x0.920 (18), kernel x0.889 (17)**, submitting
  thread x0.994 (12); medians on / off: frame 48.7 / 49.0 ms, submitting 44.8 / 44.5 ms. Fill 53-56
  ms of the title's threads a frame (12 making): the counts were not its cost. Run binds 45.5 ms
  of the list threads. Coverage as run 4 (38,757 slots in runs; bound 6,395 tables / 45,711 slots;
  no run 5,319 binds). Picture: 641 frames, 313 off / 328 on; green 0.003 / 0.003 % max, flat 0 / 0;
  sheets `sheets-ab2` looked at; the on sheet's empty card (2173) is the title card before its
  logo draws in (frames 2181 empty, 2197 the logo's outline).
- **Run 6, `bh-ab3`**: binary `4f92699b1` (the fill's and the binds' time split by part; no
  behaviour changed): where the 55 ms of the title's threads and the 45 ms of the list threads
  go (stack samples are ruled out with the fill hook's stubs), and a third timing. Frames to
  `frames-ab3`.
  Result (`20261127-234509-bh-ab3`, measured; driver background median 0 ms a frame: clean):
  `abphases.py` (20): µs a call x0.927 (13 lower), list-thread ms x0.907 (15), frame x0.971 (12);
  pairs (22): x0.906 (16), x0.905 (17), x0.998 (11). `abmore.py` (23): frame x0.984 (13), CPU user
  x0.951 (14), kernel x0.941 (15), submitting x1.014 (8). **The fill's 55-60 ms of the title's
  threads a frame**: making ~10, the store's lookups ~18-22 (29,000 of 41,000 slots answered by
  the thread's front), **keeping runs ~19-22 ms** (3 µs a table), the rest ~5. **The run binds'
  ~45 ms of the list threads**: copying ~5, marking the title's slots ~5, **readiness 20-28 ms**
  (P1/P2, per draw by design), the rest (finding the run, its check of the first and last
  records, the dynamic slots) ~10.
- **Run 7, `bh-ab4`**: binary with runs keeping a copy of each slot's view instead of a count on
  the store's entry (per-slot reference counts were taken on title threads and given back on list
  threads), and runs dropped outside the map's lock: the fill's cost and the timing again. Frames
  to `frames-ab4`.
  Result (`20261128-001155-bh-ab4`, measured; driver background median 0: clean): `abphases.py`
  (20): **µs a call x0.877 (18 lower), list-thread ms x0.875 (15), frame x0.983 (11)**; pairs (21):
  x0.887 (17), x0.858 (17), frame x0.958 (13). `abmore.py` (23): frame x0.994 (13), CPU user x0.961
  (15), **kernel x0.885 (19)**, submitting x1.004 (11). Fill ~53 ms of the title's threads a frame
  (making ~10, lookups ~20 beyond the making, keeping runs ~13: was ~20), run binds ~42 ms of the
  list threads. Picture: 680 frames, 333 off / 347 on, green 0.003 / 0.001 % max, flat 0 / 0;
  sheets `sheets-ab4` looked at (whole shots, cards with whole text; the on sheet's empty card is
  the title card before its logo, as in run 5).
- **Run 8, `bh-check4`**: the final binary `18d9fcbcc` with the check: the shipped code's
  disagreement counts (all kinds must be 0) and coverage. Frames to `frames-check4`.
  Result (`20261128-002012-bh-check4`, measured; driver background median 0): **check 39,944
  compared a frame (median of 120 on-phase lines), 0 differences in every one of the run's 241
  lines, all kinds** (outside, own, default; bytes, words, views, gone); store full 0; runs sent the
  old way after a buffer copy went to the card: 493 summed over lines; own records changed 6,746
  graphics + 387 compute a frame, all with a device write seen (unseen 0).

## 8. What it comes to (derived from section 6)

- **Correctness**: the check compared about 40,000 run slots a frame against the old making in
  four runs; two causes of difference were found and fixed (runs left at an address whose new fill
  was not kept: `0dcaff08b`; buffer copies put in the card's memory: `33d7c17fa`); on the final
  binary 0 in every line. Pictures of the five frame-saving runs after the first: no fault on
  either side.
- **Coverage** (run 8, medians a frame): the fill leaves a complete run for every table it fills
  (about 6,400 tables; 42,800 slots: 16,900 of outside holders, 13,900 of the context's own, 3,200
  default records, 9,800 constant buffers that read nothing because they are root views). Draws
  bind about 6,800 tables a frame by a run (49,500 slots), about 1,000 of them a run the list had
  copied already. About 5,700 binds a frame find no run: none lies past a fill's start, so they are
  tables no fill wrote (the persistent tables given from outside, `+0x4fa8620`: about 170 distinct a
  frame by the census, bound again and again). Of the entries draws read through tables, about
  33,000 a frame come through runs and about 57,000-68,000 still go the old way, nearly all of them
  in those outside tables (whose readiness the old path mostly keeps: `OWN_TABLES_ONCE`).
- **Time** (clean runs 5-7, each on phase against its off neighbours): list threads x0.85-0.91 a
  frame, microseconds a list call x0.87-0.93, CPU user x0.92-0.96, kernel x0.89-0.94, frame
  x0.97-0.99 (11-14 of 20-23 phases lower: **not resolved**), submitting thread x0.99-1.01 (not
  resolved). On the on side the fill costs the title's threads ~53 ms a frame (final binary:
  making ~10, store lookups ~20, keeping runs ~13), the run binds ~42 ms of the list threads, of it
  readiness 20-28 ms (P1/P2, per draw by design), copying ~5, marking the title's slots ~5.
- **Pipelines in every run** (not this change's): 7 compute pipelines refused by the host (`The
  parameter is incorrect`, shaders `2da4beb386509b77`, `369cbe906ea72764`, `02384a60fda6f2d0`,
  `6b82bc7d22016cb5`, `5dc3b25986622949`, `6f225b641c5b0708`, `926c46bab3b86bd6` in run 1), 46-1,537
  draws a frame dropped without a host pipeline in both phases; "being made" only in the first two
  minutes of run 1.

### 8.1 What is left at bind time only because of how the console lays memory out

- **Finding the run by the table's address, and comparing its first and last records**: the title
  binds a table by its card address only; the fill and the bind are not tied together. The title
  moment that removes it: the fill's own call site already knows which root table it fills
  (`[ctx+0x479e0+k*8]`, `tablefill.md` 1); a run handed over there (by context and class, or by
  the address, which the allocator does not reuse while a list that names it can run: `alloc.md`)
  needs no compare. The compare guards only against an address an earlier fill used; tables given
  from outside get the same from a hook of `+0x4fa8620` (their own runs, by object).
- **The store's lookup at the fill (holder, 32 bytes)**: records are bytes the title copies about,
  without identity. The moment that removes it is where the record is written: our device's
  `create_*` already runs there (`descriptor::record`); a store entry made there, keyed by the
  record's address (the holder's record pointer), would make the fill's lookup one read of
  `[holder+0x18]` (or `+0x38`).
- **Readiness per draw** (20-28 ms of the list threads): P1/P2, not descriptors; the test that
  skips it for an owned resource sits at the head of `bind_run`'s readiness loop.

### 8.2 The owned buffer's end state (reads of table memory over the bus)

- **Never read a record back out of the table**: not done yet. The fill reads each slot's 32 bytes
  from the table right after the filler wrote them (`fill_now`), and a bind reads the first and last
  records (all of them in the check: `Run::current`). The same bytes are at the holder's record
  pointer in ordinary memory (outside holders' records, the context's own fixed records, the
  image's three defaults): reading them there takes changing one line of `fill_now` (the record
  pointer from `RUNS[run].1`, as `own_record_seen` already does for own holders), and a slot no
  layout entry names would need its record from the default. The bind's compare goes as in 8.1
  (the run kept by us is the table of ours keyed by slot).
- **Port 2's stores handing over the value**: not in this design; `sync_heaps` is untouched. The
  tables bound by runs no longer need their slots synced, but the old path does.
- **A per-site count of reads of table memory**: not there; the line counts slots filled and
  records compared at binds, not the old path's reads (`own_table`, `still_shown`, `record_at`,
  `view`, `tablefill`).

## 9. What is not proven

- Outside the opening cutscene: nothing run.
- The frame effect (not resolved in four clean A/B runs) and the submitting thread's.
- That a resource a run's descriptor names outlives every list that copied it rests on the host's
  `retire_resource` delay (`bury_lag`, 64 submissions by default) against runs bound within 8
  frames of their fill (derived, `SlotView`'s comment); not tested under a short `VICTORY_BURY_LAG`.
- That nothing else gives a buffer view another copy than `copies_gone` and `cardonly` promotions
  say: the check found none after the fix, in two runs.

## 10. Stage 2: no reads of table memory (built and unit-tested, commit `f54cfc47f`; no title run yet)

Why (from the parent, measured by the owned-buffer agent): the graphics buffer's end state is card
memory the title writes into through a mapping; a read through it costs 0.8-3.4 µs a load. The
title's tables lie in that buffer's pool. Every switch below is under `VICTORY_BIND_HOLDERS`, off by
default, `crate::opted!` (so `VICTORY_AB` alternates each in one run).

### 10.1 Records from the holders (`VICTORY_BIND_FROM_HOLDERS`)

- The fill takes each slot's 32 bytes from where its holder has them: `[holder+0x18]` (runs 0, 1),
  `[holder+0x38]` (run 2), or with no holder the default record `[image+0x75e7540+8*i]` (run 0),
  `[image+0x75e7570+8*i]` (run 1), `i` bits 12-13 of the entry or 4 if bit 15 is set,
  `[image+0x75e7598]` (run 2) (**read**: the `+0x4d9efd0`/`+0x4eec8e0` listings, `+0x4fd2b50`,
  `+0x4fd2c60`, `+0x4fd2bf0` in the decompiled C). A slot no layout entry names gets nothing (null).
- The check (`VICTORY_BIND_HOLDERS_CHECK=1`) still reads the table (site "fill (check)") and counts
  holder records not equal to the table's bytes, and unnamed slots that hold a view.
- Not read from the table on this path: the record bytes. Still read from the title: the layout,
  the context's holder arrays, the holder's pointer, the image's default pointers (**assumed** not in
  the pool: the engine's own memory; the count of 10.5 shows any read inside the view heap).

### 10.2 The run handed over without a compare (`VICTORY_BIND_NO_COMPARE`)

- The bind finds the run by the table's address (a map of ours, no read of the table) and binds it
  without reading the first and last records. What tells that the kept run is still the one bound:
  (a) the frame allocator hands a table's address out again only after the lists recorded from it
  have run (`re_notes/alloc.md` 1.3, read there); (b) a newer fill at the address replaces the run,
  an incomplete one drops it; (c) runs live 8 frames; (d) buffer copies gone to the card since the
  fill send the table the old way (`cardonly::promotions`, no read). **Measured** (check runs 3 and
  8, every record of every bound run compared): records changed between fill and bind beyond those
  promotions: **maximum 0 in every line** (stale at most 860 and 216 a second, all promotions). The
  check keeps comparing every record with this switch on.
- "At the call site" as such: the fill's call site passes only `(context, layout, table)`; the root
  table's class `k` is a register of `+0x248c2a0` not passed. The address is the hand-over: unique
  while any list can bind it (a), so the map by address is that hand-over without a compare.

### 10.3 The tables given from outside (`VICTORY_BIND_OUTSIDE`)

- **Read**: they are filled by a second filler, `+0x4fd29e0(context, object)` (decompiled C): layout
  `[object+8] & !3`, table `[object+0x10]`, run counts the sums of the layout's bytes `+0xa`+`+0xb`,
  `+0xc`+`+0xd`, `+0xf`, holder slot `e & 0x7ff` of the same holder arrays (make-anew words too),
  the record's place `(e >> 16) & 0x3ff` descriptors; the copy is 32 bytes, or our device's
  `CopyDescriptorsSimple` (`0xc0`) when a byte of the device object (`[DAT_148759d00]+0x18`) is set
  (**read**; ours holds 1 there, so **derived**: through our device). `+0x4fa8620` only binds the
  object's table to a draw. The filler's only callers: `+0x102830`, `+0x123950`, `+0x4d5880`;
  `+0x4fd29c0` picks the object from `DAT_147650d90[id*2 + DAT_147651188]` (double-buffered).
- Hook: the three calls (`+0x1029d2`, `+0x123ac3`, `+0x4d5a17`), windows byte-checked
  (`victory_loader::table_fill::OUTSIDE_SITES`), applied all or none (`apply_all`: a site that
  differs puts back those patched before it; test `sites_applied_all_or_none`), the fill's stub with
  kind 2: the layer gets the object and the context. Runs are kept by `[object+0x10]`.
- What tells that such a table's records changed: the filler runs again (a new run replaces the
  old at that address). Whether the title writes them any other way between fills is **not known**;
  the check compares every record at every bind and will count it.

### 10.4 Descriptors by the record's address (`VICTORY_BIND_AT_RECORD`, with 10.1)

- A table of 2^18 cells (address, place and stamp), shared by all threads without a lock; each
  place's side (what it shows, the record words, the epochs it was made under) behind its own
  `RwLock`, read shared. A fill's slot: one read of the holder's record pointer (10.1), one cell, one
  shared read of the side, the words compared (ordinary memory). Missing or stale: made and put in
  the cell; the place the cell named before goes back once no run can name it.
- Made where written: our device's `record` (every `create_*`) and `copy_simple` call
  `bindholders::record_written` / `copied_record`: a record written at an address the table knows
  is made again there and then, on the writing thread (counted "made where written").
- Aging: one 240th of the cells a frame; a place not asked for in 240 frames is let go.
- **Expected** (not measured): the store's lookups (~20 ms of the title's threads) and the per-thread
  front's refills go; keeping runs (~13 ms) stays. Measured by the line's fill parts.

### 10.5 Reads of table memory by site (`VICTORY_TABLE_READS=1`, diagnostics)

`crate::tablereads`: per frame, records (32-byte units) and KiB read inside the adopted view heap by:
fill, fill (check), bind, `own_table`, `still_shown`, `record_at`, `view`, `tablefill`, made
afresh, `sync_heaps`. Exit for this stage: fill and bind at 0 with 10.1 and 10.2 on (outside the
check); the rest named.

### 10.6 `sync_heaps` and port 2 (`VICTORY_BIND_UNMARK`, the skip; the rest a proposal)

- **Read**: `sync_heaps` takes port 2's marks (`port_descriptors::take`: a byte a slot, set by the
  fillers' six patched stores and by our own calls), reads the marked records and compares them with
  the last seen (`host::Copied::changes` / `changes_in_place`); a changed record in a slot a draw's
  table holds (`copied_tabled`) is left to the draw; others are made in the host's title slot.
- The skip (built): a table kept as a run has its slots' marks cleared at the fill
  (`port_descriptors::unmark`), so sync never reads them. Safe because draws bind those tables'
  runs (dynamic slots); a draw that still binds such a table the old way makes what it reads itself
  (`table_entry` / `mirror` from the record); shaders that pick slots by index take no runs, and their
  tables are made for them (`selected`). The cost: the "last seen" copy of those slots goes stale,
  so a later mark there is taken as a change (made or left, as any change).
- The rest (proposal, not built): the six stores hand over the 32 bytes they store, not a byte: a
  ring per thread of (slot, 32 bytes) written by the patched store sequence beside the mark (stores
  are free in the end state), drained by `sync_heaps` instead of reading the heap. With 10.1 and 10.3
  covering every filled table, the ring is needed only for slots no run covers.

### 10.7 Root signatures

Nothing here takes a table's contents from a root signature: what each slot holds and how many slots
a table has come from the filler's layout entries; how many a bind covers from the program's list of
what it reads (`group.max_dword`, the translator's).

### 10.8 Tests (measured, 2026-11-28, diag, diagnostics)

victory-gpu 675 passed, 0 failed; victory-loader 77 passed, 0 failed.
`a_table_bound_by_its_run_is_the_table_made_from_its_records` also fills the table from holders (by
holder and record, then by record address): the same descriptors, made once, then found.

### 10.9 The pipelines (from `20261128-002012-bh-check4`, read)

Refused by the host (`The parameter is incorrect`, 0x80070057), all compute: `2da4beb386509b77`,
`369cbe906ea72764`, `6b82bc7d22016cb5`, `02384a60fda6f2d0`, `5dc3b25986622949`, `6f225b641c5b0708`,
`926c46bab3b86bd6`. The per-reason lines put the dropped draws on a stage of the ray-tracing structure
builder, which is off (43 a frame in a second of 46), and 1 a frame each on `02384a60...`,
`2da4beb3...`, `369cbe90...`; the other four refused were seen once each. Most dropped draws are not
the refused pipelines'.

### 10.10 The one run asked for

`bh-s2`: binary `f54cfc47f` (staged), cache `cache-own`, `--console series-s`, 240 s,
`VICTORY_BIND_HOLDERS=1`, `VICTORY_BIND_HOLDERS_CHECK=1`, `VICTORY_TABLE_READS=1`,
`VICTORY_AB=8,VICTORY_BIND_FROM_HOLDERS,VICTORY_BIND_NO_COMPARE,VICTORY_BIND_OUTSIDE,VICTORY_BIND_AT_RECORD,VICTORY_BIND_UNMARK`,
frames to `frames-s2`. Reads: check differences 0 in every phase; reads by site by switch set (fill
and bind at 0 with 10.1 and 10.2); runs of the second filler's tables and binds without a run; holder
records against the table's; the fill's parts with and without 10.4. Times from a second run without
the check, if this one is clean.

### 10.11 Stage 2 runs (turn given 2026-11-28 morning)

- **Run `bh-s2`**: for the check of stage 2 (0 differences in every phase), the reads of table memory
  by site under each switch set, the second filler's runs, the fill's parts. Binary `f54cfc47f`,
  `VICTORY_CACHE_DIR=bench\bindholders-exe\cache-own` (as every run of this branch: passed with
  `--env`, which `bench.py` applies after its own default; the installed `cache\pipelines` was last
  written 01:23, after this branch's last run at 00:20, by another run). `VICTORY_BIND_HOLDERS=1`,
  `VICTORY_BIND_HOLDERS_CHECK=1`, `VICTORY_TABLE_READS=1`,
  `VICTORY_AB=8,VICTORY_BIND_FROM_HOLDERS,VICTORY_BIND_NO_COMPARE,VICTORY_BIND_OUTSIDE,VICTORY_BIND_AT_RECORD,VICTORY_BIND_UNMARK`,
  240 s, frames to `frames-s2`.
  Result (`20261128-031541-bh-s2`, measured; driver background median 0; 312 lines of the bind
  holders line, 32 sets of switches): **check differences 0 in 310 lines; 2 lines not 0**: 4 a frame
  (08:19:44, all five on) and 33 a frame (08:22:08, from holders, no compare, outside, at record on),
  both "outside holders, bytes"; both in sets with `OUTSIDE` and `AT_RECORD` and `FROM_HOLDERS` on
  together, 0 in every set without that combination. `FROM_HOLDERS` alone: fill reads of the table 0
  (median), holder records against the table's 0 differing. `OUTSIDE`: binds without a run 2,250-2,900
  a frame -> 148-480, but 2,000-5,700 binds a frame found stale (records changed between the second
  filler's fill and the bind) go the old way; with `FROM_HOLDERS` 19-34 holder records a frame are
  not the table's. `AT_RECORD`: 20,000-40,000 answers a frame from the record table, 7,100 made where
  written (more than the fill made before, ~3,900). Bind reads cannot show 0 here: the check
  compares every record at every bind (counted as site "bind").
- **Run `bh-s2t`** (timing, no check): `VICTORY_AB=8,VICTORY_BIND_HOLDERS`, with
  `VICTORY_BIND_FROM_HOLDERS=1`, `VICTORY_BIND_NO_COMPARE=1`, `VICTORY_BIND_UNMARK=1` fixed (the three
  clean in every set), `OUTSIDE` and `AT_RECORD` off, `VICTORY_TABLE_READS=1`: frame, list threads,
  submitting thread, CPU, the fill's cost, and the reads by site with stage 2 on against the old path.
  Frames to `frames-s2t`.
  Result (`20261128-032404-bh-s2t`, measured; driver background median 0: clean; the same seven
  compute pipelines refused, dropped draws 46-522 a frame in both phases, not this change's):
  `abphases.py` (20 on phases against their neighbours): **µs a list call x0.884 (18 lower),
  list-thread ms x0.883 (13), frame x1.009 (9)**; pairs (21): x0.875 (18), x0.853 (13), frame x1.046
  (9). `abmore.py` (25): frame x1.0 (medians on 44.4 / off 43.8 ms), CPU user x1.019 (11), kernel
  x1.000 (9), submitting x1.009 (11). The fill: 56.8 ms of the title's threads a frame (making 13.6,
  store lookups with the making 37.6, keeping runs 10.9). The run binds: 40.2 ms of the list
  threads (copying 5.6, marking 5.0, readiness 21.3). Picture: 685 frames, 341 off / 344 on, green
  0.001 % max, flat 0 / 0; sheets `sheets-s2t` looked at: whole shots, cards with whole text.

  **Reads of table memory by site, records (KiB) a frame, medians of the on / off phases**:

  | site | stage 2 on (binding by holder with from holders, no compare, unmark) | off (the old path) |
  |---|---|---|
  | fill | 0 (0) | 0 (the old path has no fill) |
  | bind | 0 (0) | 0 |
  | `own_table` | 65,731 (770) | 72,287 (847) |
  | `record_at` | 57,930 (679) | 99,631 (1,168) |
  | `view` | 19,282 (226) | 19,175 (225) |
  | made afresh | 0 (0) | 47,039 (551) |
  | `still_shown`, `tablefill` | 0 | 0 |
  | `sync_heaps` | 14,690 (459) | 37,466 (1,171) |

### 10.12 What stage 2 comes to (derived from 10.11)

- Items 1, 2, 6 (the skip) work and are clean: with them the fill and the bind read nothing of
  the view heap, sync reads 61 % less, and the check found 0 differences in every phase that does
  not have `OUTSIDE` and `AT_RECORD` together. List threads x0.85-0.88, frame not changed
  (x1.0-1.05, not resolved), CPU and submitting thread not changed.
- Item 3 (`OUTSIDE`) does not work yet: the second filler's tables get runs (binds without a run
  2,600 -> 150-480 a frame) but 2,000-5,700 of their binds a frame find records changed since the
  fill, so they go the old way; and with records taken from the holders, 19-34 of its slots a frame
  are not the table's bytes. So something else writes those tables between the second filler and
  the bind. **Candidate, not read**: `+0x4fd2cf0` (520 bytes), called by each of the three callers
  right after `+0x4fd29e0`.
- Item 4 (`AT_RECORD`) answers 20,000-40,000 slots a frame from the record table, but makes 7,100
  descriptors a frame where records are written (more than the ~3,900 the fill made), and with
  `OUTSIDE` on together the check saw 37 descriptors differ in two seconds (outside holders, bytes):
  **not safe to use yet**. Cause not found.
- What still reads the view heap with stage 2 on, and what would remove it:
  - `own_table` (65,700 a frame), `record_at` (57,900), `view` (19,300): the old path's tables,
    nearly all those given from outside (5,740 binds a frame without a run): item 3 working (find
    and hook the second writer of those tables). Part of `record_at` and `view` is other callers
    (the heaps' sync making slots, the textures picked by index): not split by caller here.
  - `sync_heaps` (14,700): the marks the unmark does not clear (tables without a run, our own
    calls' marks); with item 3 working, only those; for the rest, port 2's stores handing over
    what they store (10.6).
- The card's reads of the pool that the layer does not note: nothing in these counts tells them
  (they count our processor reads only). Read in the code: a run's descriptors in dynamic slots name
  the host copies the store found, not the pool; tables left on the old path are made from their
  records into the host heap the same way. Nothing here has the card read the pool through a table.

### 10.13 Building after the turn (commit `ea1acc7fa`, staged; no run)

- **The second writer of the outside tables** (**read**, decompiled C): `+0x4fd2cf0` writes no table
  (it clears flag bits of `DAT_148fcf880[tls 0x1294 + tls 0x1110]`). The writer is `+0x4e310f0`
  (callers `+0x102830`, `+0x123950`, `+0x25f07c0`, `+0x4d5880`, `+0x4e308e0`) > `+0x4e31b30`
  (finds the run-0 entry with bit 15 set whose holder slot is asked) > `+0x4e31bb0`: a placed view of
  a buffer made by our device's `0x230` into the thread's scratch record
  `[image+0x75e75a0 + 8*(tls 0x1294 + flag)]`, then copied into the object's table at that entry's
  slot `(e >> 16) & 0x3ff`, by our device's `CopyDescriptorsSimple` (the device object's byte set,
  ours is). That is the stale binds (records changed after the fill) and the holder records not the
  table's (the run had the default record, the table the copied view).
- Built: `copy_simple` tells `bindholders::copied_into(dst, src)`; a `dst` in a table of the second
  filler that has a run (kept by its range) whose slot holds other words has that slot made anew
  from the source record (read: the scratch record, never the table), the run replaced. No title
  patch. Test: the device test fills an object's table as the second filler does, then copies a
  new view into slot 6 from a scratch record: the run shows the copied view, the other slots as
  before.
- **Item 4's fault** (37 wrong descriptors with `OUTSIDE`, `AT_RECORD`, `FROM_HOLDERS`): **not placed**.
  What was ruled out by reading: the scratch records of the second writer are not the defaults'
  pointers (`+0x75e75a0..` against `+0x75e7540..+0x75e7598`); a cell's two words read apart are
  guarded by the side's words (a mismatch is a miss; equal words name the same view); a place given
  back is reused only after every run that names it is too old, and a run's copy checks its stamps.
  Not ruled out: a record our device's `0x230` writes at a known address while a fill reads it (the
  words read before the making, the view at the making). Why 7,100 makings where written against the
  fill's 3,900: every device write at an address the record table knows makes again (own holders'
  records are written at each making anew: 7,100 a frame measured, `own changed ... made by our
  device`); the fill made only the records a table then took. Not by caller here. So
  `AT_RECORD` makes more than it saves, and is not to be used before its fault is found.
- **The fill's lookups** (37.6 ms of the title's threads a frame in `bh-s2t`): per slot now one read of
  the holder's record pointer, 32 bytes at the record, the thread's front (a hash, a compare of 40
  bytes, the place's stamp, two epochs), or the stripe's lock and map. The front answered only
  within a frame: each thread asked each stripe again every frame (about 12,000 lookups under a lock
  a frame). Built: a front answer stands 64 frames (stamp and epochs checked at each use, the stripe
  asked again after, well within the 240-frame aging). The floor is the holder's pointer, the record's
  words and one front cell: two to three cache lines a slot, no lock.
- **`record_at` and `view` by caller**: `#[track_caller]`; the line prints the twelve callers with the
  most reads of the view heap a frame.
- **The one run this build needs** (`bh-s3`): `VICTORY_BIND_HOLDERS=1`, `VICTORY_BIND_HOLDERS_CHECK=1`,
  `VICTORY_TABLE_READS=1`, `VICTORY_BIND_FROM_HOLDERS=1`, `VICTORY_BIND_NO_COMPARE=1`,
  `VICTORY_BIND_UNMARK=1`, `VICTORY_AB=8,VICTORY_BIND_OUTSIDE` (`AT_RECORD` off), cache `cache-own`,
  240 s, frames: the check 0 everywhere with the outside tables' runs, their stale binds near 0, binds
  without a run near 0, `own_table` / `record_at` / `view` with the switch on against off, the callers
  of what is left, the fill's cost with the longer front.

### 10.14 bh-s3 (staged `ea1acc7fa`, run `20261128-063939-bh-s3`, check run; measured)

- Gates: warm `--again` 3264 pipelines, 3264 in the library (7 without a host pipeline: the WaveSize 64
  compute ones); driver background threads median 0.5 ms a frame (max 9); last `slow_loads` 4; pipelines
  "being made" only in the menu's first frame line (68), 0 after.
- Check, by A/B phase (lines within 1 s of a phase start left out): `VICTORY_BIND_OUTSIDE` on, 270 lines:
  differences 0 (max 0); off, 288 lines: median 0, two lines with outside-holder differences (9 and 210
  slots, 11:43:25 and 11:45:57), one more right after a phase start (99).
- **Stale binds with the outside runs on: median 1660 tables a frame (max 4559)**, with the copy patch
  making 351-422 slots anew a frame and dropping no run. Off: median 0. So the second writer's copies
  are not the only writes into the second filler's tables after the fill; without the check (no compare)
  these binds would show the fill's descriptors. Not clean by the parent's bar: no timing run made.
- Reads with outside on against off: `own_table` 16858 against 64849 a frame (-74 %), `record_at` 71647
  against 96301, `view` 76373 against 60459, `sync_heaps` 13163 against 15160; the bind's reads (check
  only) 643334. Fill 58.1 ms of the title's threads a frame (12.3 making, 33.0 lookups, 11.2 keeping runs)
  against 64.2 off; the run binds 134.3 ms of the list threads (111.8 off).

### 10.15 Handover turn (Fable, 2026-11-28): the second filler's tables by our device's writes, the record cells, what still reads the heap (built; no title run yet)

Words as in the header. Nothing in this section is measured in the title unless it names run `bh-s3`.

**1. What `bh-s3` says about the stale binds (measured, read again in its `run.log`, line by line).**

- `VICTORY_BIND_OUTSIDE` on, a frame: 38-43 fills of the second filler, 35-39 runs kept, 4-5 "too long"
  (a slot index of 256 or more, or an implausible layout or table: no run, the old way); **16-46 slots
  whose holder record was not the table's 32 bytes at the fill's own hook**; 400-430 slots "made anew
  where our device copied a record into one"; 1,000-3,300 binds with records changed since the fill.
- **Derived:** the 400-430 are nearly all the second filler's own slot copies, not the second writer.
  Every slot copy of `+0x4fd29e0` is our device's `CopyDescriptorsSimple` (read, below), so
  `copied_into` ran for each: it patched the run the table had from two frames before (the tables are
  double-buffered and a run lives 8 frames) slot by slot, and the hook then replaced that run with the
  one made from the layout's holders. So that count never showed the second writer being caught.
- **Derived:** the 16-46 differences arise at the hook, that is before `+0x4e310f0` runs (its call is
  behind the filler's in all three callers, read), so the second writer does not explain them either
  (10.13 said it did).
- The three lines with check differences (11:43:25 off, 9 slots; 11:45:57 off, 210; 11:45:58 on, 99):
  all "outside holders, bytes" (the same view, another descriptor), in the run's seconds with the
  most host copies let go (64.5 and 436.5 a frame against a median of 7-8 over the run's lines). Card-only copies were made
  in one of the three seconds only (11:43:25: 13 "card-only in the transient row"), so they are not the
  common cause. **Derived:** a run's bind looked at buffer copies gone to the card since its fill
  (`cards`) but not at host copies let go since (`crate::host::copies_gone`); the store makes such an
  entry again at its next fill, and a run kept before went on naming the copy let go. Draws are
  translated by threads of ours behind the title's recording (`VICTORY_THIN`), so a copy can go
  between a fill and its bind. Not proven: 11:43:27 had 425 let go a frame and no difference (it takes
  a copy that a kept run names).

**2. The second filler's tables, read (decompiled C, `C:\Users\Liam\tools\ghidra-projects\decomp`).**

- `+0x4d5880(x, id)`, `+0x102830(x, id)`: `if (byte [image+0x7651190+id] & 1) == 0`: the object
  `+0x4fd29c0(id)` = `[image+0x7650d90 + 8*(2*id + dword [image+0x7651188])]`; the id's own function
  `[image+0x6202af0 + 8*id]()` sets holders in the thread's context (`[tls+0x12a8]`); if it returns
  true: `+0x4e31500(context)` (sets up to two run-0 holders), **`+0x4fd29e0(context, object)`**, then,
  if the id's bit in `[image+0x7651178]` is set, `+0x4e310f0(context, object, 0)` and `+0x4fd2cf0()`;
  the byte is set to 1. Then the table is bound (`+0x4fa8620` / `+0x4fa9380`). `+0x123950()` does the
  same for id 0x10 after flipping the buffer index, with `+0x4e310f0(context, object, [image+0x76511d0])`.
- `+0x25e0ac0` (called from `+0x2246990`) clears the 62 bytes at `image+0x7651190` and flips the
  index `[image+0x7651188]`: **derived:** a table is filled once a frame, by the first thread that
  binds its id, and bound by every thread for the rest of the frame; the flag is tested and set
  without a lock (two threads arriving together both fill, each from its own context).
- Writers of an object's table found by reading, all of them our device's `CopyDescriptorsSimple(1,
  slot, record, 0)` (`[device]+0xc0`, taken because the device object's byte at `+0x18` is set):
  1. the filler's three copiers `+0x4fd2b50` (run 0), `+0x4fd2c60` (run 1), `+0x4fd2bf0` (run 2): the
     holder's record `[holder+0x18]` / `[holder+0x38]` or a default record's;
  2. `+0x4e310f0` with a null third argument, if bit 3 of the thread's flag word is set:
     `+0x4e31b30(object, word [image+0x8fcf924])` finds the run-0 entry with bit 15 set whose holder
     slot is that word `>> 2`, `+0x4e31bb0` makes a view of a 0x7fc-byte block in the thread's scratch
     record `[image+0x75e75a0 + 8*i]` (`[device]+0x230`) and copies it into the entry's slot;
  3. `+0x4e310f0` with a third argument: `+0x317a0(object, word [image+0x8fcf924], holder)` finds
     the run-0 entry whose holder slot is that word `>> 2` (any bit 15) and calls `+0x4fd2b50`: the
     record `[holder+0x18]` copied into the entry's slot. **This one was not named before.** It writes
     another holder's record than the context has for that entry, which a run made from the layout's
     holders cannot know; a run kept from the device's copies has it.
- Not found by reading: any store into an object's table that does not go through our device. Not
  searched: code that reaches `[object+0x10]` by another way than these functions (a text search of
  the decompiled C cannot find a field offset).

**3. What was not placed by reading, and what was ruled out.**

- Which slots the 1,000-3,300 stale binds a frame differ in, and why 16-46 records a frame differ at
  the hook: **not placed without a run.** `bh-s3`'s line has only sums.
- Ruled out by reading: the hook's order (the stub calls the filler, then the layer, with the
  context and the object as the title passed them); the entry's slot `(e >> 16) & 0x3ff` and the
  three default record pointers (the same in the copiers and in `record_of`); `+0x4fd2cf0` (flag
  bits only); `titlewrite::put` (copies all 32 bytes); our device's increment (32).
- Candidates left, each told apart by the check as built now: (a) the hook's compare was of 32
  bytes, and our device writes 12 (a run-2 record is a 16-byte description beside the next one's:
  the bytes past the words can differ with no change of what is shown); (b) slots no entry names
  that hold bytes which are no view's record (the run has zeros there: the same null descriptor);
  (c) writer 3 above; (d) two threads filling one table together; (e) a writer that does not go
  through our device.

**4. Built (commit of this turn; unit-tested, see 6).**

- **A table of the second filler is kept from our device's writes** (`OutsideTable`, `Last`): each
  `CopyDescriptorsSimple` into a slot of a known table notes the 32 bytes copied and their source
  (`copied_into`; read at the copy, which reads them anyway), each view made in a slot itself the view
  (`made_into`, from `descriptor::record`: no read). Kept in every phase of an A/B. The fill's hook
  takes each slot from that; a slot our device has not written since the table is known comes from
  the layout's holder as before (the first fill). A write after the hook brings the run up to date
  (`patch_run`). Tables are found by address in a sorted list behind a read lock, after two loads
  that turn away a write outside the span the tables lie in.
- **A run is not bound across a host copy let go** (`VICTORY_BIND_GONE`, off unless set; `Run.gone`,
  `Run::current`: counted, the table goes the old way); a run of the second filler's tables is made
  up again from the device's writes instead (`refreshed`, on the binding thread), since such a run
  is bound all through its frame. A switch of its own: `copies_gone` says that some copy went, not
  whose, and it moves a median of 7-8 times a frame in `bh-s3` (measured with `bh4lines.py`), so the
  test may send many tables the old way to catch a few slots; the run prices it. The exact test
  (which of a run's descriptors names the copy that went) needs the copy's resource told where it
  is let go (`host::retire` takes any object): not built.
- **The check names the cause of every changed record** (`stale_causes`, the line's "records changed
  since the fill by cause" and one more line by the title's caller of our device, the twelve
  largest, each with a sample slot): neither a view; a device write the run has not, before or
  after the hook; not what our device last wrote there (a writer outside our device); never
  written by our device; no table of the second filler. Records that are no view's on both sides no
  longer count as changed (both make the null descriptor). The hook's compare is of the words; bytes
  past them are counted apart; the first 96 differences are logged whole (table, slot, run, entry,
  holder, record address, what the table holds, what the run has).
- **`VICTORY_BIND_AT_RECORD` is a different thing now** (the eager store by address is removed: it
  made a descriptor at every device write, 7,100 a frame against the 3,900 the fills took, and its
  37 wrong descriptors were not placed). A slot's answer is kept by the record's address in a table
  of the filling thread's own (8,192 cells), valid while a counter of device writes for that address
  (2^18 counters, bumped in `descriptor::record` and `copy_simple` after the write) has not moved: a
  slot costs the holder's record pointer, one cell, one counter, no lock, and the record is not read.
  A miss reads the record once and asks the store as before (so nothing is made that a fill does
  not take). A cell's view stands across the release of a resource that is not its own
  (`descriptor::forgotten_since`: the last 64 released resources by name), where a thread's front
  answer is asked again after every release. A record made by this thread's own device call (the
  context's own constants, made anew right before their fill) is taken from what that call wrote,
  not read (`record_made`).
- **The store never reads a record twice** (`slot_with`): the view comes from the words already read
  (`descriptor::view_of`), not from a second read of the record or the table. Read: the old code read
  the words, then the view again from the same address (`descriptor::view(handle)`); a device write
  between the two gave an entry whose words and view were not of one record. **Derived:** this is a
  way the 37 wrong descriptors of 10.11 could arise (not proven), and it was 256-1,092 reads of the
  view heap a frame (`view bindholders.rs:504` in `bh-s3`).
- **A draw's constant buffers come from the table's run** (`State::constant_from_run`, with
  `VICTORY_BIND_NO_COMPARE`): the record's words the run kept, not a read of the table
  (`view draw.rs:2381`, 16,900-17,800 reads a frame in `bh-s3`). The check compares with the table.
- The fill's reads of holders' records that lie in the view heap are counted now (site "fill");
  they were not (only the table's slots were), so "fill 0" of 10.11 was 0 reads of tables, not
  of the heap.

**5. What still reads the view heap, by calling line (`bh-s3`, outside runs on, medians a frame;
the check's own reads left out), and what removes each.**

| reads a frame | where (line numbers of `ea1acc7fa`) | what | removed by |
|---|---|---|---|
| 16,900-17,800 | `view` `draw.rs:2381` `table_constant_at` | a draw's constant buffers' records | **built**: from the run (4) |
| 16,300-23,700 | `own_table` `draw.rs:4393` | tables bound the old way, each entry's record | runs for the second filler's tables without stale binds (1); left then: the 4-5 too-long tables a frame, tables of shaders that pick by index |
| 8,700-10,650 | `record_at` `draw.rs:752` `heap_look` | the heap pass's line of counts | diagnostics builds only: not in a release build |
| 4,300-9,500 | `record_at` `draw.rs:4177` | readiness of old-way tables' entries | as `own_table` |
| 0-18,700 (not every frame) | `sync_heaps` | marked slots read and compared | below |
| 1,150-1,200 | `view` `host.rs:2558` `mirror_after` | a table's texture slots shown after an upload | the run's slot view (not built) |
| 256-1,092 | `view` `bindholders.rs:504` | the store's second read of a record | **built**: `view_of` (4) |
| 200-610 | `view` `function.rs:250` (the reader passed as a function: `draw.rs:2928`, `3194`, `3213`, `3243`, `3983`, `3998`) | heap slots of textures picked by index | the index path, not tables: the record handed over where our device writes the slot (as for `sync_heaps`) |
| 123-128 | `view` `draw.rs:1824` `view_address` | a view's address for a root view | the run's slot (not built) |
| 8-100, 4 | `view` `draw.rs:3269`, `3668` | textures picked by index | the index path, not tables |
| not counted before | fill, holders' records in the heap | from-holders reads of records that lie in the heap | **built**: counted; cells and `record_made` leave the misses |

**`sync_heaps` and the ring at port 2's six stores: judged not the way.** Read: the six patched
stores are the first fillers' record stores, and with `VICTORY_BIND_UNMARK` every table they fill is
taken out of the marks at its fill (108,000 slots a second in `bh-s3`); a ring fed by them would
hold records nobody drains. What sync still reads is marked by **our own device calls** (`mirror`
from `record` and `copy_simple`: "5004 marked by our calls" of 1,516 told a frame) and by the
fallback's page compares. For those our device has the record in hand when it marks: the hand-over
that removes the read is `mirror` passing (slot, words) to the sync, which then compares against
its last-seen copy without touching the heap. Not built: `sync_heaps` reads marked runs through
`host::Copied::changes_in_place` (pages, parts, a compare in place), and changing what it compares
needs a run to prove; proposed as the next step with a check of its own.

**6. Tests (measured, 2026-11-28, `diag` profile, `--features diagnostics`, through `cargo_slot.py`).**

- `victory-gpu`: 729 passed, 0 failed, 45 ignored (three times, the third after the
  `VICTORY_BIND_GONE` switch went in; the count is the merged `fast/next`'s).
  `victory-loader`: not run again (nothing of it changed; 77 passed at 10.8).
- `draw::in_place_tests::a_table_bound_by_its_run_is_the_table_made_from_its_records` (host device;
  it says "ran whole" under `--nocapture`, and did), new in it: by record cells the first fill asks
  the store and makes nothing, the second is answered by the cells; a record our device writes again
  at the same address is made once and the other slots answered; the second filler's table filled
  again with nothing copied meanwhile keeps what our device last wrote (slot 6 the scratch record's
  view, not holder 6's); a view made in a slot of the table itself is in the run with no read, and
  in the next fill's; every slot's words in the run are the table's.
- Not covered by a test: `Run.gone` and `refreshed` (the tests share one process, and another
  test's host copies let go would send this one's run the old way: the test of `gone` is left out
  under `cfg(test)`); `State::constant_from_run` (it needs `VICTORY_BIND_HOLDERS` and
  `VICTORY_BIND_NO_COMPARE` on); the check's causes (`stale_causes`); two threads at one table.

**7. The one run this build needs (`bh-s4`, a check run; script `bench\bindholders-exe\s4chain.sh`).**

Binary of this commit staged at `bench\bindholders-exe\victory.exe` (the one of `ea1acc7fa` kept
beside it as `victory-ea1acc7fa.exe` / `.pdb`), a warm step with `--again` into `cache-own`, then:
`--console series-s`, 240 s, `VICTORY_CACHE_DIR=bench\bindholders-exe\cache-own`,
`VICTORY_BIND_HOLDERS=1`, `VICTORY_BIND_HOLDERS_CHECK=1`, `VICTORY_TABLE_READS=1`,
`VICTORY_BIND_FROM_HOLDERS=1`, `VICTORY_BIND_NO_COMPARE=1`, `VICTORY_BIND_UNMARK=1`,
`VICTORY_BIND_GONE=1`, `VICTORY_AB=8,VICTORY_BIND_OUTSIDE,VICTORY_BIND_AT_RECORD` (four sets, 8 s each, 7 times),
frames to `frames-s4`. Read with `bench\bindholders-exe\bh4lines.py <run.log>` (its sums of the
cause line by caller were tried on a made-up line of the format only: no log has that line yet):

- outside on: records changed since the fill by cause and by caller (the writers, if any are
  left: this is item 1's answer), the check's differences (0 needed), slots taken from the device's
  writes against copied from another record than the layout's, binds without a run, host copies let
  go between fill and bind (old way / made up again: what `VICTORY_BIND_GONE` costs), and no line
  with a "bytes" difference at the film seconds where `bh-s3` had them (its support, or not);
- at record on against off, in the same run: the fill's ms by parts (naming, finding with making,
  keeping), cells answered / asked / not their record's words (0 needed), the "fill" reads of the
  view heap (holders' records that lie there), records taken as this thread wrote them;
- every set: constant buffers taken from the run and those not the table's (0 needed); the reads
  of the view heap by site and caller.

Then, only if the check is 0 with both on, the timing run without the check (binding by holder
with its working parts against the old path, `VICTORY_AB=8,VICTORY_BIND_HOLDERS`, frames saved).

### 10.16 Check run `bh-s4` (2026-11-28): no slot our device never wrote; several title threads fill one table together; the check is not 0 in three lines

Run `20261128-090228-bh-s4`, binary of `327f9edb4` at `bench\bindholders-exe\victory.exe` (sha256
begins `298a825965b84358333d2c5a`), warm step with `--again` directly before (3,265 pipelines made,
7 without a host pipeline, 0 not saved), settings of 10.15 point 7. Everything below is measured in
its `run.log` unless it says read or derived. Readers: `bench\bindholders-exe\bh4lines.py`, and beside it
`s4diff.py` (lines with differences), `s4samples.py` (the hook's samples),
`s4direct.py` (the cause lines' samples).

**Gates: clean.** Driver background threads 0.6 ms a frame mean, 0.0 median, 10.0 most (47 frame
lines); last `slow_loads` 5 (864 ms); draws dropped "being made": 0 in the world (three lines before
it: 169, 3, 3). The headline (61.19 ms a frame) is a check run's: no time result. 321 lines of the
bind holders line; 278 in the four sets with each set's first second left out (outside on / at
record on 69, off / off 72, on / off 69, off / on 68). The picture was not judged: in a check run a
table whose records changed goes the old way, so its frames show the checked path only.

**1. Changed records of the second filler's tables, by cause (slots a frame, medians; outside on).**

| cause | at record on | at record off | most in a line |
|---|---|---|---|
| never written by our device since the table is known | 0 | 0 | 0 in all 321 lines |
| neither record a view's | 0 | 0 | 0 in all 321 lines |
| in no table of the second filler | 0 | 0 | 0 |
| the table holds our device's last write, written before the table's latest fill hook, the run has not | 11 | 7 | 6,259 |
| the same, written after the hook | 1 | 1 | 391 (outside on) |
| the table holds something else than our device's last write there | 50 | 126 | 2,186 |
| binds found stale for it | 98 | 167 | 2,186 (was 1,610 median, 4,559 most in `bh-s3`) |
| records not the table's at the fill's own hook | 4 | 5 | 16 (was 31 median, 76 most) |

By the title's caller of our device (the last write our device noted at the slot; slots a frame
averaged over the 69 lines of outside on / at record on; the call chain is our device's caller, its
caller, and that one's: `0x7ffb42230014` and `0x7ffb42160014` lie in no module and are two of the
fill hook's three stubs):

| slots a frame | cause | chain |
|---|---|---|
| 440.7 | before the hook, the run has not | `+0x4fd2bdd` (copier `+0x4fd2b50`) < `+0x4fd2a3f` (filler) < stub `…230014` |
| 93.5 | not our device's last | the same chain, stub `…160014` |
| 35.6 | not our device's last | the same chain, stub `…230014` |
| 28.5 | before the hook | the same chain, stub `…160014` |
| 19.5 | not our device's last | `+0x4e31d5e` (the block view's copy, `+0x4e31bb0`) < `+0x102a0b` (`+0x102830`) < `+0x47df94` |
| 9.2 | after the hook | the same |
| under 1.5 each | after the hook / not our device's last | `+0x4e31d5e` < `+0x4d5a53` (`+0x4d5880`) < twelve callers |

The records are views of placed memory in nearly every sample (kind 2: 40 bits of address, a shape
number). Over the 207 samples of "not our device's last write" in the 175 cause lines: the table's
record is the same placed address with another shape (143), or the same shape with another address
(55; shape `0x4edb` is the 0x7fc-byte block's, whose address moves by 0x800 or 0x1000 a use), 9
others; in 190 of 207 the run has exactly what our device noted last. So the table holds a record of
the very form our device's two writers put in that slot, and our note is of another write.

**2. Several threads of the title fill one table together (measured at the first fills; read: the
flag is tested and set without a lock).** The hook's 96 samples all fall in the first 27 ms of the
world, all at table `0x3f400000` (26 slots): 25 of the 31 moments (one slot within 1 ms) have 2-4
samples, each sample with its own holder and its own record address (holders 0x20 apart within one
thread's array, the threads' arrays far apart), within 14-1,100 us of each other: four threads were
in the fill hook of one table at once, each having copied its own context's holders. All four
holders showed one record (say placed `0x493c2710`, shape `0x4ede`) and the table another (shape
`0x4eff`; the table's shape number is 0x21 above the holder's in 80 samples and 0x1e in 12, the
address differs in 4): **derived:** a fifth
filling thread whose context holds views of the same memory made with another shape wrote last. In
steady state 140-165 of the 3,970-4,000 slots a frame that the hook takes from our device's writes
were last copied from another record than this thread's holder has (in 69 of 69 lines).

**3. Verdict on a writer outside our device: none shown, and none needed; not excluded by proof.**
- Shown: no changed slot of a bound table was one our device had never written (0 in 321 lines);
  every device path that writes a view record tells the layer (read: `record`, `copy_simple`,
  `copy` through `copy_simple`; `titlewrite::put` has this one caller); the copiers' direct store
  (taken when the device object's byte at `+0x18` is 0) is not taken (3,970-4,000 slots a frame
  come from the device's notes).
- The class an outside writer would fall in (the table holds something else than our last note)
  is not empty: 50-126 slots a frame. **Derived, not proven:** it is the order of two threads'
  writes. Our device stores the 32 bytes, then notes them under the table's lock (`copied_into`);
  two threads writing one slot can store in one order and note in the other, and the table then
  holds the first note's record until the next fill. The samples fit (the table's record has the
  form of a device write to that slot; the run agrees with the note), an outside writer storing a
  view of the same address with another shape does not suggest itself.
- The same race explains the other two classes: `patch_run` and the hook's `keep_run` read a run,
  change it and keep it with no order between threads (a run kept from an older snapshot replaces a
  newer one: "before the hook, the run has not", in bursts, since such a run is then bound all
  frame), and `refreshed` on a list thread does the same against a title thread's hook.
- What proves it: store and note under one lock for a slot of a known table, and a count of writes
  for the table that a run carries (10.16 point 7). With that, "the table holds something else than
  our last note" can only be an outside writer.

**For a side store of records fed at our device's descriptor calls** (the owned buffer's): the
store's order of writes is not the memory's where two title threads write one slot, unless the two
are written under one lock (or one seqlock) for the slot. A compare against the memory then shows
differences that are no outside writer: 50-126 slots a frame here, all in tables of the second
filler; none seen in tables of the first fillers (own records changed "no device write seen": 0, as
in 10.13). Either order is one the title's own race allows.

**4. The check of bound runs.**
- Outside on (138 lines, both sets): 44,100-49,700 slots compared a frame, **0 differences in every
  line**, all kinds. The check counts only runs it bound: a table found stale goes the old way.
- Record cells (at record on, 137 lines): 25,500-30,600 slots a frame answered by the thread's cell,
  8,900-10,200 asked of the store, **0 cells not their record's words in every line**; 6,400-8,200
  records taken as this thread's device call wrote them.
- Constant buffers from the run: 10,700-15,200 a frame, **0 not the table's in every line**.
- **Not 0: three lines, all "outside holders, bytes"** (the same view, another descriptor), all in
  sets with outside off: 14:06:22 (off / off; 2 slots), 14:08:45 and 14:08:46 (off / on; 10 and 89).
  They are 234 s and 377-378 s after the launch (169 s and 312-313 s after the harness saw the
  world); `bh-s3`'s three lines were 226 s and 378-379 s after its launch (156 s and 308-309 s):
  **about the same two places of the film in both runs** (derived: within 1-13 s by either clock;
  the film's start against either clock is not fixed), in whatever set of switches was on then.
- **`VICTORY_BIND_GONE` did not remove them** (it was on: in those seconds it sent 2,758, 1,094 and
  3,423 tables a frame the old way, and 2, 10 and 89 slots still differed). So 10.15's derived cause
  (a host copy let go between a run's fill and its bind) is not the cause, or not all of it. The
  switch costs 560-1,240 tables a frame sent the old way of 5,150-10,300 bound, and 18-24 runs made
  up again; it has shown no gain: off again until a cause is placed.
- Candidate (derived, not looked into): a view whose resource gets its first host copy after the
  store made its descriptor: nothing is let go, so no count moves, and a making now gives another
  descriptor. Both places are cuts of the film. What places it: the check logging the first
  differences whole (the view, its resource, whether the store's descriptor is the null one, the
  counts at the entry's making and now).

**5. The fill by parts, at record on against off (ms of the title's threads a frame, medians; the
check is on in all of it, so these are not the fill's costs in a timing run).**

| | outside on: cells / no cells | outside off: cells / no cells |
|---|---|---|
| the fill | 50.3 / 58.3 | 51.7 / 57.1 |
| making | 10.8 / 13.4 | 8.6 / 12.5 |
| finding what the slots show, with the making | 28.7 / 34.7 | 29.0 / 35.8 |
| keeping runs | 9.5 / 10.6 | 9.7 / 10.6 |
| naming slots | 4.9 / 5.8 | 5.7 / 5.7 |
| reads of the view heap by the fill (holders' records that lie there) | 1,914 / 23,883 | 2,137 / 22,002 |
| entries made again because a host copy was let go | 1,266 / 1,125 | 620 / 815 |

The cells take 6-8 ms of 57-58 and nine tenths of the fill's reads of the heap. Three quarters of
the slots are answered by a cell and the finding fell by a sixth only: the check reads every
answered record to compare it (51,000-61,000 reads a frame, site "fill (check)"), so the part is
not measured here. Not at the floor: 620-1,270 entries a frame are made again after any host copy
was let go (the store's count is as coarse as the run's).

**6. Reads of the view heap, records a frame (medians; the check's own left out: the bind's
compare 527,000-633,000, "fill (check)", `bindholders.rs:1733` / `1747`, `draw.rs:2427`).**

| where | outside on, cells on | outside off, cells off |
|---|---|---|
| the fill (holders' records in the heap) | 1,914 | 22,002 |
| `own_table` (tables bound the old way) | 5,034 | 66,834 |
| `record_at` `draw.rs:4217` (readiness of old-way tables) | 3,825 | 47,445 |
| `view` `draw.rs:2387` (constant buffers of tables without a run) | 255 | 3,690 |
| "made afresh" | 7,033 | 6,301 |
| `sync_heaps` | 11,313 | 18,480 |
| `record_at` `draw.rs:756` (the heap pass's counts: diagnostics builds only) | 12,743 | 13,182 |
| `record_at` `draw.rs:5121`, `4997` | 2,176, 2,038 | 2,376, 1,516 |
| `view` `function.rs:250`, `host.rs:2558` | 842, 592 | 900, 584 |
| `view` `draw.rs:5000`, `5189`, `3309`, `1828`, `3708` | 412, 258, 136, 104, 4 | 388, 241, 153, 96, 4 |

Binds without a run: 197 a frame (5,742 with outside off); entries of tables gone the old way 9,900
a frame (74,300).

**7. Next build (proposed; not built).**
1. Store and note under the table's lock for a slot of a known table of the second filler, with a
   count of the table's writes; a run carries the count of its snapshot; a run is kept only over
   one of a lower count; `patch_run` goes (a bind whose run's count is not the table's makes the run
   up again from the notes). A bind then needs no read of the table to know its run is current,
   which is what the redirect needs. In the check the table is compared with the notes under the
   lock: a difference there is an outside writer, nothing else.
2. The check logs the first byte differences whole (point 4).
3. `VICTORY_BIND_GONE` stays a switch, off.
Then one check run of the same form (`VICTORY_AB=8,VICTORY_BIND_OUTSIDE,VICTORY_BIND_AT_RECORD`,
without `VICTORY_BIND_GONE`), and the timing run only after it.

### 10.17 The second filler's tables: store and note under one lock, a count of writes a run carries (built 2026-11-28; unit-tested; run `bh-s5` to follow)

Decided by the orchestrating agent after 10.16: built on `fast/bindholders` for the proof; the merge
target is the owned buffer's side store (one store, the redirect's), with runs, cells and the count
on top of it. So the lock and the count sit at the device's write, not in the run.

**Built.**
- **At our device's write** (`descriptor::copy_simple`, and `copy` through it; `descriptor::record`
  for a view made in a slot itself): a record that goes into a slot of a known table of the second
  filler is stored and noted under that table's lock (`bindholders::copy_noted`, `made_noted`). The
  32 bytes are read from the source once, stored from that copy and noted from it (before, the note
  read the source a second time after the store). The table's count of writes (`OutsideTable.writes`)
  moves under the lock when the slot holds other bytes than before; the same bytes again, from the
  same record or another, move nothing. A table is never made anew (it grows in place), so a count
  and a write under way are always one table's.
- **A run carries the count it was taken at** (`Run.outside`: the table and the count, read under
  the lock with the notes). A bind knows its run is the table's from one load (`Run::behind`), with
  no read of the table, with or without `VICTORY_BIND_NO_COMPARE`. A run behind is made up again from
  the notes at the bind (`made_up`: slots whose note is the run's record keep what the run has).
  `patch_run` is gone (it read a run, changed it and kept it with no order between threads). A run
  is kept only over one taken at a lower count (`keep_run`): hooks of several threads and binds make
  runs of one table.
- **A fill keeps no run while a slot its layout names has no note** (the table's first fill: its
  copies came before the table was known; `bh-s4`: such runs had this thread's holders' records where
  the table held another thread's). The table goes the old way until its next fill.
- **A draw's constant buffers** are not taken from a run the table has left behind.
- **The check, exact now.** At every fill hook and at every bind of a table of the second filler,
  under the table's lock (no write of our device under way) and at the run's count: the table's
  record at every noted slot against the note, and the run's slot against the note. The table not
  being the note can only be a writer that does not go through our device ("not the note" at hooks,
  "the table's record not our device's note under the table's lock" at binds; the first 64 of each
  logged whole with the note before it and the noted writer's callers). The run not being the note
  is a fault of the run's keeping. "Before / after the hook" are gone as causes.
- **The lock's cost is counted in every run** (a second line, "the second filler's tables as our
  device writes them"): takes by our device's writes, those that waited and for how long, ms in the
  noted writes (store and note), other takes that waited; binds that found their run behind, runs
  made up again, runs not kept over a later one, fills that kept no run. In a check run the check
  itself holds the lock at every bind and hook, so its waits are an upper bound; the timing run's
  line has the lock as it would ship. The notes are kept in every phase of an A/B (as before), so
  both sides of a timing pay the noted write.
- **The first 64 byte differences of bound runs are logged whole** (`check_run`): the view, the
  resource the descriptor made now names and its description, the resource the stored one names
  (its address, kept with the run's slot in diagnostics builds), both descriptors' bytes, and the
  run's and the present frame and counts (copies let go, copies gone to the card, releases).
- `VICTORY_BIND_GONE` stays a switch, off (10.16).

**Tests** (`diag`, `--features diagnostics`, through `cargo_slot.py`): `victory-gpu` 733 passed, 0
failed, 45 ignored; new: four threads writing one table through `copy_noted` leave in every slot
what was noted last, and the count is the number of writes that changed a slot; the count does not
move for the same bytes and the table known longer is the same table; a run is kept only over one
of a lower count; a run is behind once another record is written. The device test (ran whole): the
first fill of the second filler's table keeps no run, the next one does; a copy after the fill and
a view made in a slot are in the run a bind gets (made up again from the notes). The build without
`diagnostics` compiles. Not covered by a test: the check under the lock (`outside_checked`, the
hook's compare), the byte samples, `made_up` under several threads.

**Read, on the question whether the title itself reads a table's record bytes** (decompiled C):
in the second filler's family (`+0x4fd29e0`, its copiers `+0x4fd2b50` / `+0x4fd2c60` / `+0x4fd2bf0`,
`+0x4e310f0`, `+0x4e31b30`, `+0x4e31bb0`, `+0x317a0`, the callers `+0x4d5880`, `+0x102830`,
`+0x123950`, the binds `+0x4fa8620` / `+0x4fa9380`) a table's slot is only ever a destination: the
copiers pass it to our device (`[device]+0xc0`), their direct store (taken when the device object's
byte at `+0x18` is 0: not ours) writes it too, and `+0x4e31b30` reads the layout's entries, not the
table. No read of a slot found. Not a proof: readers that reach the memory another way cannot be
found by a text search. Port 2's warnings "a view record in the title's heap that no store told of"
(10,194 in `bh-s4`, with title instructions named as writers) are not record copies: `+0x18849c`
(in `+0x188430`) and `+0x4e9b4e2` (in `+0x4e9b480`) write 0x18-byte list nodes, `+0x4d9f25f` (in
`+0x4d9f200`) copies a holder's constants, each into memory of the frame allocator, which hands out
the tables' memory too (read). What would prove it: `VICTORY_READ_SITES=<address>+<length>` over the
view heap (`0x3ea00000`, 1,245,184 slots in `bh-s4`) in a mirror build: the title's instructions
that read a page first, each with the address touched. Not run.

### 10.18 Check run `bh-s5` (2026-11-28): no writer outside our device, under the lock; the lock's cost; the byte differences are a title buffer's host copy made anew

Run `20261128-101542-bh-s5` (launched 15:15:42Z), binary of `232d1c971` staged at
`bench\bindholders-exe\victory.exe` (sha256 begins `08d07a27cc28aa62456edec3`), check on
(`VICTORY_BIND_HOLDERS_CHECK=1`), `VICTORY_BIND_GONE` not set, `VICTORY_AB=8,VICTORY_BIND_OUTSIDE,
VICTORY_BIND_AT_RECORD` (four sets), the other parts on for the whole film. Chain: warm step
(`warm.py cache-own`, `--again`; 10:04:20-10:13:33 local, 3,265 pipelines in the library, 0 not
saved), then the run.

**Cache and library.** `VICTORY_CACHE_DIR=bench\bindholders-exe\cache-own`; its
`pipelines\host-pipelines.bin` is 293,650,886 bytes, last written 2026-11-28 03:30:31 local. This
cache is one of those known to band (`re_notes/picture.md` sections 13-15 on `fast/picture`: a
copied library's lineage); the user saw the banding in this run. **Its frames are no picture
result**; the counts and gates are what the run is for. Not re-warmed (decided by the orchestrating
agent); the timing run keeps the same cache.

**Gates (measured): clean.** Driver background threads 0.3 ms CPU a frame in the mean, median 0.0,
max 5.0 (47 lines); last `slow_loads` 4 (604 ms); draws dropped "being made" only at 15:15:58,
before the world (at +77 s); no device removal. Headline 67.84 ms a frame: a check run, not a time.
Lines per set: outside on / at record on 62, off / off 71, on / off 71, off / on 69 (273 in sets;
316 lines in all as `s5diff.py` counts them).

**The verdict on "a writer outside our device": none, proven for this run.** With the store and the
note under one lock and the compare under the same lock:

| compared under the table's lock | slots compared (sum of the per-frame figures of the lines) | not our device's note |
|---|---|---|
| at the fills' hooks, every noted slot of the table | 507,537 | 0 |
| at binds, every slot of the run's table | 67,775,471 | 0 |
| the run's slot against the note at the run's count (a fault of the run's keeping) | the same slots | 0 |
| slots of a bound run our device was never seen to write | the same slots | 0 |

All four are 0 in every one of the 316 lines. So the 50-126 slots a frame of `bh-s4` that "held
something else than the note" were the order of store and note between threads, as derived in
10.16, and nothing writes a slot of these tables without our device. The cause-by-caller table of
10.16 stands as the list of writers: all of them our device's `copy_simple` (called by the
copiers `+0x4fd2b50` / `+0x4fd2c60` / `+0x4fd2bf0` out of `+0x4fd29e0`) and `record` (a view made
in a slot by `[device]+0x230` out of `+0x4d9f200`).

**The lock's cost (measured, per frame, median / max of the lines; this is a check run, whose
check holds the lock at every bind and hook):**

| set | takes by our device's writes | of them waited | ms waited by writes | ms in the noted writes (store and note) | other takes that waited | ms those waited |
|---|---|---|---|---|---|---|
| outside on, at record on | 3,720 / 17,482 | 33.5 / 76 | 1.17 / 3.81 | 6.97 / 34.46 | 199 / 557 | 0.65 / 5.16 |
| outside on, at record off | 3,804 / 4,181 | 35 / 81 | 1.16 / 7.03 | 7.03 / 12.16 | 247 / 493 | 0.70 / 4.44 |
| outside off, at record on | 3,580 / 4,014 | 35 / 72 | 0.14 / 1.96 | 5.59 / 7.69 | 0 | 0 |
| outside off, at record off | 3,526 / 7,788 | 28 / 91 | 0.14 / 1.93 | 5.86 / 12.41 | 0 | 0 |

With the runs off nothing but the device's writes takes the lock: about 1 write in 100 waits, 0.14
ms a frame in all (all title threads together). With the runs and the check on, the check's
compares hold the lock and the writes wait 1.2 ms a frame: an upper bound. The noted write costs
about 1.6 us (5.6-7.0 ms over 3,500-3,800 writes), which in this build includes the diagnostics'
time stamps and the note kept from before. The timing run's line (no check) has the cost as it
would ship.

**The runs of the second filler's tables (measured, sets with them on, per frame):** 41 tables
filled, 36-37 runs kept, 4 fills too long; 22 runs made up again from the notes at a bind (the
table was written after the hook's run: other threads filling the same table); 0 binds that found
their run behind after that; 3 and 4 runs in a whole set not kept over one taken later; cells
answered 26,622 (asked of the store 10,019), 0 not their record's words; constants taken from the
run 12,490-15,614, 0 not the table's.

**What still differs in the check, and where it is placed.**
- `check: stale records` (the table's record at the check's own later read is not the run's): 3
  slots in the set outside on / at record on and 2 in outside on / at record off, of 7.68 million
  compared; 0 in both sets with the second filler's runs off. Derived, not proven: a write of our
  device between the bind's decision under the lock and `check_run`'s read, which is not under the
  lock (the title's own race between a fill and a bind of one table, 10.16).
- **Byte differences: two lines** (three in `bh-s4`). 15:19:36Z (234 s after launch; outside on, at
  record on): 5 slots. 15:22:08Z (386 s; outside off, at record on): 56 slots. Both "outside
  holders, bytes". The 64 samples logged whole (58 at 15:19:35, 6 at 15:22:07): every one an
  `Unordered` view of one of three title buffers, in a table of the **first** fillers (60 tables in
  `0xa2fbfc0..0xadcfd40`, frame-allocated), the record's words and the view the same at fill and at
  bind, run frame == frame, card promotions equal, and the descriptor a making gives now names
  **another host buffer** than the stored one. Copies let go since the run's fill: 64 (52 samples),
  32 (6), **0 (the 6 at 15:22:07)**: so `VICTORY_BIND_GONE` could not have caught those, which is
  why `bh-s4` kept its three lines with the switch on.
- **Placed (measured by time stamps):** each of the three buffers got a host copy made anew just
  before its samples (`shadow::lookup` logs "a buffer's host copy is in the card's memory" when it
  makes one for an entry that has none):

  | title buffer (start, bytes) | host buffer | copies made in the run, at | samples at |
  |---|---|---|---|
  | `0x579e1e000`, 7,856 | 65,536 | 8: ... 15:19:35.149, **15:19:35.476**, ... | 15:19:35.544 (6) |
  | `0x580800000`, 4,545,920 | 4,587,520 | 6: ... **15:19:35.480**, ... | 15:19:35.5 (52) |
  | `0x6fd800000`, 465,600 | 524,288 | 3: 15:22:04.672, 15:22:06.347, **15:22:07.206292** | 15:22:07.206359 on (6): 67 us later |

  126 of 4,976 buffers with a copy in the card's memory had one made more than once in the run.
- **Derived (read, `shadow.rs`, `resource.rs`, `descriptor.rs`):** the copies of title buffers are
  kept by `(start, resource object)`; `lookup` gives the copy of the innermost entry holding the
  range, which among entries of one start is the one with the highest object address. An entry gets
  its copy at its first ask, so a copy made anew means a new entry: another buffer object made over
  the same memory. The view's own buffer object was not released between fill and bind (a release
  frees the view's record and moves its generation, `descriptor::forget`; the words were the same).
  So the title holds more than one buffer object over the same memory, and a new one changes the
  copy every view of that memory is made on; so does its release. Neither moves a count that a
  stored descriptor is tested by: `shadow::unregister` drops an entry's copy without
  `host::retire` (`copies_gone` stands), and `register` counts nothing. The store's entry and the
  runs made before go on naming the old copy until `copies_gone` moves for another reason (13 times
  a frame in the median) and, for a run, until its table is filled again (the next frame).
- **Not measured:** which objects (no line names the entries), and whether the second object is
  made by a unified-memory habit of the title that a patch would remove. Fastest proof: one
  diagnostics line in `lookup` where a copy is made for an entry while another entry over the same
  range has one, naming both objects and where the title made them (`bufsites`).
- **What it is not:** nothing of the second filler's runs, cells or notes (it lies in the first
  fillers' tables and in a set with the second filler's runs off as well); the old way has no such
  window, since it makes each descriptor at the bind.

**Reads of the view heap by the layer (measured, records a frame, median; check run):**

| site | outside on, at record on | outside on, at record off | outside off, at record on | outside off, at record off |
|---|---|---|---|---|
| fill | 2,135 | 22,462 | 2,092 | 22,021 |
| own_table | 2,969 | 5,045 | 58,524 | 66,680 |
| made afresh | 0 | 0 | 0 | 0 |
| sync_heaps | 11,469 | 10,858 | 13,984 | 17,935 |
| fill (check) (the check's own) | 57,144 | 47,917 | 60,648 | 44,341 |

In the first set `record_at` 66,029 and `view` 65,367, of which the check's own are 50,947 and
50,943 (`bindholders.rs:1938`, `:1952`); the largest that remain: `view draw.rs:2432` 12,440,
`record_at draw.rs:756` 10,740, `record_at draw.rs:4222` 1,260, `view host.rs:2558` 945,
`view function.rs:250` 766.

**Port 2's warnings, a correction of 10.17.** "A view record in the title's heap that no store told
of (found by the fallback; made now)": 9,931 in this run, 10,194 in `bh-s4`. 10.17 said they name
title instructions as writers; that holds for a third of them. Counted by writer:

| writer | `bh-s4` | `bh-s5` |
|---|---|---|
| `title+0x18849c` (list nodes, 10.17) | 2,482 | 2,902 |
| `title+0x2474afc` (not read) | 478 | 414 |
| `title+0x4e9b4e2` (list nodes) | 400 | 322 |
| `title+0x4d9f25f` (a holder's constants) | 87 | 31 |
| other title instructions (twelve in all, none above 36) | 136 | 88 |
| "not the title's": `0x7ffbe50caf11`, `0x7ffbe50cb02f`, `0x7ffbe50caf93`, `0x7ffbe50cb08a`, `0x7ffbe50cb06b` and others of `0x7ffbe50c....` | 4,733 | 4,375 |
| "not the title's": `0x7ffb421f0000`, `+0x40`, `+0xc0` | 1,497 | 1,420 |
| "not the title's", in our own image | 3 | 1 |
| no writer in the line | 378 | 378 |

The writers that are not the title's lie at handles of the second filler's tables (`bh-s5`: 1,196
in the 64 KiB at `0xa050000`, 1,137 at `0xa150000`; `bh-s4`: 1,402 at `0x3f500000`, 1,308 at
`0x3f400000`). The modules of those addresses are not resolved. They were as many before the lock
build as after it, so the noted store did not bring them. Derived, not read to the end: writes of
our device (a copy routine of the runtime, and a page of made code) that port 2's fallback finds
before the store is told. Not placed; it belongs to port 2's telling, not to the runs.

**Decision.** The check is 0 for everything of the second filler's runs, and the byte differences
are placed (not theirs): the timing run `bh-s5t` was queued under the orchestrating agent's rule
(`VICTORY_AB=8,VICTORY_BIND_HOLDERS`, parts on, no check, frames saved, same cache).

### 10.19 Timing run `bh-s5t` (2026-11-28): binding by holder with all its parts against the old way, no check

Run `20261128-111656-bh-s5t` (launched 16:16:56Z), the same staged binary (`232d1c971`, sha256
begins `08d07a27cc28aa62456edec3`), `VICTORY_AB=8,VICTORY_BIND_HOLDERS` with from holders, no
compare, unmark, the second filler's runs (`VICTORY_BIND_OUTSIDE`) and the record cells
(`VICTORY_BIND_AT_RECORD`) on, no check, `VICTORY_BIND_GONE` not set, `VICTORY_TABLE_READS=1`, frames
saved to `bench\bindholders-exe\frames-s5t`. Chain `s5tchain.sh`: the warm step waited in the
machine queue from 10:31:32 to about 11:16 local (3,265 in the library, 0 not saved), the run
followed at 11:16:56. Queued under the orchestrating agent's rule after 10.18 (the check 0 for the
second filler's runs, the byte differences placed).

**Cache and library.** `bench\bindholders-exe\cache-own` again; the run loaded
`host-pipelines.bin` of 293,650,886 bytes (the file of 03:30:31, which the warm step left as it
was) and saved it with one pipeline more (293,665,836 bytes, 11:22 local). The cache bands (10.18):
**the frames are no picture result** and were not looked at.

**Gates (measured): clean.** Driver background threads 0.0 ms CPU a frame in every one of 47
lines; last `slow_loads` 1 (242 ms); "dropped while being made: 0" since the start in the last
pipeline line, and no line of drops by reason names a pipeline being made (only the seven compute
pipelines the card refuses and the ray-tracing structure builder); no device removal. One host
pipeline was made in the world (pixel shader `3fcf2e878b000017`, 16:20:45Z; the frame line there
shows 1 pipeline queued, which is the queue's length and no count of draws). Headline 54.59 ms a
frame over the whole film, both sides mixed.

**By pairs over the same film seconds (21 phases of 8 s a side in the world):**

| figure | on against the off phases around it, median ratio | phases lower | median on | median off |
|---|---|---|---|---|
| ms a frame (`abmore.py`) | 0.986 | 15 of 23 | 44.8 | 44.7 |
| ms a frame (`abphases.py`, the world's phases) | 0.981 | 13 of 20 | 47.0 | 46.4 |
| list calls translated by our threads, ms a frame | 0.829 | 17 of 20 | 163.4 | 185.3 |
| microseconds a list call | 0.812 | 17 of 20 | 6.47 | 8.15 |
| CPU user ms a frame, all threads | 0.946 | 14 of 23 | 326.0 | 307.5 |
| CPU kernel ms a frame | 0.922 | 14 of 23 | 56.0 | 52.0 |
| submitting, ms | 1.026 | 8 of 23 | 42.6 | 40.1 |

(The medians of a column are over different film seconds; the ratio is the pair figure.) The list
threads' translation is 17-19 % cheaper; the frame's time does not follow it in a way one run can
show (1-2 % lower, 13-15 phases of 20-23): the card binds the frame on this PC.

**The fill and the bind by parts (measured, per frame, median of 139 lines with the switch on; all
threads added up):** fill on the title's threads 59.5 ms: finding what the slots show 37.7 (of it
making descriptors 11.8), keeping runs 11.8, naming slots 3.3. Bind on the list threads 56.5 ms.
5,984 tables filled, 6,018 runs kept, 4 fills too long; 11,531 tables bound by a run, 250 without;
cells answered 27,112, asked of the store 10,325; constants taken from the run 13,487; of the
second filler's 40 tables 36 runs kept and 22 made up again from the notes at a bind.

**The lock as it would ship (no check; per frame, median / max):**

| | takes by our device's writes | of them waited | ms waited by writes | ms in the noted writes | other takes that waited | ms those waited |
|---|---|---|---|---|---|---|
| binding by holder on | 3,633 / 4,184 | 57 / 215 | 0.55 / 6.69 | 1.05 / 7.59 | 1 / 3 | 0.14 / 3.45 |
| off (the writes are noted all the same) | 3,526 / 4,250 | 71.5 / 240 | 0.20 / 2.35 | 0.91 / 2.98 | 0 | 0 |

The noted write is 0.29 us (store and note). The waits with the switch off are the title's own
threads writing one table together (nothing else takes the lock then): 2 writes in 100. With the
runs on, 0.7 ms a frame is waited in all, against 59.5 ms of fill: not free, small. The per-slot
sequence with a compare-and-swap stays in reserve; these figures do not ask for it.

**Reads of the view heap by the layer (records a frame, median):**

| site | off | on |
|---|---|---|
| fill | 0 | 1,911 |
| own_table | 51,551 | 3,112 |
| made afresh | 43,385 | 0 |
| sync_heaps | 37,501 | 9,881 |
| `record_at` | 77,473 | 13,393 |
| `view` | 14,637 | 2,040 |
| bind | 0 | 0 |
| in all | 224,547 | 30,337 |

Of `record_at` with the switch on, 11,605 are `draw.rs:756` (the heap pass's counts, diagnostics
builds only). What a build without diagnostics still reads, largest first: `sync_heaps` 9,881,
own_table 3,112, the fill 1,911, `record_at draw.rs:4222` 1,320 (`table_entry`'s quick path),
`view host.rs:2558` 892, `view function.rs:250` 633 (textures picked by index), `view draw.rs:2387`
187, `draw.rs:1828` 106, `draw.rs:3314` 93: about 18,100 records a frame.

**`VICTORY_BIND_AT_RECORD`: on (decided from `bh-s5` and this run).** 0 cells not their record's
words in every line of both runs; the fill's reads of the heap fall from 22,000 to 2,100 records a
frame; the fill is 6-12 ms a frame shorter with them (`bh-s5`, check run: 57.9 and 51.2 against
64.0 and 62.9 by sets).

### 10.20 What a merge onto the owned buffer's side store needs (`fast/ownbuffer` at `1832d4df1`; read, a trial merge in memory, nothing built)

`git merge-tree --write-tree fast/bindholders fast/ownbuffer` (tree `7ff735103`): one file with
conflicts, `descriptor.rs`, four hunks; `bindholders.rs`, `draw.rs`, `tablefill.rs`,
`port_descriptors.rs` merge by themselves.

1. **`descriptor::record`** (a view made in a slot): the owned buffer's `side_put(handle, bytes)`
   goes into the `write` closure, so that the mapping's bytes, the side store's bytes and the note
   change under the table's lock (`made_noted`) for a slot of a known table, and without it elsewhere.
2. **`descriptor::copy_simple`**: the source records are read once, as now; where the source lies
   on the mapping they come from the side store (`side_at(src, len)`: 32 bytes a record;
   `record_words` gives 12), else from memory, counted by `records_copy_source`. Each record is
   stored by `titlewrite::put` and `side_copied_as(to, record, from, 32)` inside `put`, under the
   lock. The owned buffer's form (`side_copied` after the put, reading the source again) has the
   order `bh-s4` measured between the store and the note, now between the mapping and the side
   store: two threads copying into one slot can leave the mapping with one record and the side
   store with the other.
3. **`record_at` and `view`**: both changes together (the count by caller, then
   `ownbuf::record_words`).
4. **One store.** The note's 32 bytes (`Last::Copied`, `Last::Made`'s words) are what the side store
   holds; after the merge a note keeps what the side store lacks (the source address of a copy, a
   made view), and the fill hook's snapshot, `made_up` and the check read the side store's bytes of
   the table under the lock. The count of writes moves where the side store's bytes of a slot
   change.
5. **Writers of the side store the count does not see.** The side store is also fed by the title's
   patched stores (stubs, no lock possible), by the title's `memcpy`/`memmove` into the heap, and
   zeroed by `port_descriptors::forget` when the title takes a pool block (run 24). For the second
   filler's tables `bh-s5` measured no write but our device's, so the count holds there; the check
   under the lock (side store against note) carries over as the proof, and `forget` over a known
   table has to drop its notes (or move its count).
6. **Whether the mapping has to agree with the side store at all**: not for the layer once every
   reader takes the side store (the lock then orders side store, note and count; the mapping's write
   can lie outside it). It has to for the title only if the title reads a record's bytes back
   itself: none found by reading the second filler's family (10.17), not proven
   (`VICTORY_READ_SITES` over the heap would).
7. **Readers the check added on this branch** (`outside_checked`, the hook's compare, the fill's
   "read back out of the table") read the table's memory; under the redirect they go through
   `records_run` / `record_words`, counted as the check's.
8. **To do after the merge**: unit tests and the device test, then one check run under
   `VICTORY_OWN_BUFFER_REDIRECT=1` with the side store read: "table against note" becomes "side
   store against note", and the mapping against the side store is the owned buffer's own compare.

### 10.21 A count for buffer objects that share memory, and `VICTORY_BIND_ANSWERS` (built 2026-11-28; unit-tested; not run in the title)

For the byte differences placed in 10.18.

- **`crate::shadow::answers_moved`** (counted in every run, whatever the switch): moves, under the
  write lock of the buffers' table, when a title buffer is registered over memory another buffer
  object has a copy of (`register`), and when one that had its copy is released from memory another
  object holds (`unregister`). From either moment `lookup` gives another copy for that memory. The
  first 64 are logged whole ("a title buffer came over / that had its copy went from memory another
  buffer object holds": start, length, both objects), which is the measurement 10.18 lacks: which
  objects, and how often. The other object is looked for among the 64 entries that start below the
  range's end, as `lookup` walks them (`shares`).
- **`VICTORY_BIND_ANSWERS`** (off unless set): the count is part of the store's epoch
  (`copies_epoch`), so an entry made before it moved is made again; a run carries it
  (`Run.answers`) and is not the table's once it moved (`Run::current`, counted as "binds whose run
  was taken before that"); a run of the second filler is made up again from the notes (`run`,
  `made_up`). Off, nothing changes: the binary behaves as the one `bh-s5t` timed.
- **The second line of the per-frame log** ends with the count's moves a frame, the binds it sent
  the old way, and the switch.
- **Not known:** how often the count moves. It also moves where the new object would not have been
  the innermost for any view (a lower object address at the same start): such a move costs a
  remake and is no fault. If it moves in most frames, the switch costs what `VICTORY_BIND_GONE`
  costs and a narrower test is needed (the move counted only where the innermost entry changes).
- **For a run:** the switch on for the whole film, not inside `VICTORY_AB` (turning it re-makes the
  whole store at every phase).

**Tests** (`diag`, `--features diagnostics`, through `cargo_slot.py`): `victory-gpu` 734 passed, 0
failed, 45 ignored (one new: `shadow::shares_tests::another_object_over_the_same_memory_is_found`);
the device test ran whole; the build without `diagnostics` compiles; `victory` built. Not covered
by a test: `register` and `unregister` moving the count (they need a host copy), the run's test of
it. The staged binary is still the build of `232d1c971`: staged anew only directly before a run.

### 10.22 Check run `bh-s6` (2026-11-28): `VICTORY_BIND_ANSWERS` on for the whole film; which objects share memory; the fill by thread

Run `20261128-124635-bh-s6` (launched 17:46:35Z), binary of `24d77a611` (sha256 begins
`5b3835b4f5dd6f9ffb0d5a5`; before staging: `victory-gpu` 734 passed, 0 failed, 45 ignored, the
device test whole, the build without diagnostics compiles). Granted by the orchestrating agent in
the `s5chain.sh` form: check on, the second filler's runs, the record cells and
`VICTORY_BIND_ANSWERS=1` for the whole film, no `VICTORY_AB`, the cache of before. Added by me:
`VICTORY_BUFFER_SITES=1` (the record of where the title makes its buffers, for the new lines).
Warm step 12:39-12:43:57 local, then a 20-second `cargo check` of the merged tree that stood in the
queue ahead of the run, then the run, launched 12:46:35 local.

**Cache and library.** `bench\bindholders-exe\cache-own`; loaded `host-pipelines.bin` of
293,665,836 bytes (as `bh-s5t` saved it, 11:22 local); nothing made in the run ("host pipelines all
made made=0"). The cache bands: **the frames are no picture result.**

**Gates (measured): clean.** Driver background threads 0.0 ms CPU a frame in the mean and median,
max 1.0 (47 lines); last `slow_loads` 1 (219 ms); no pipeline queued in any frame line, "dropped
while being made: 0"; drops only for the seven refused compute pipelines and the ray-tracing
structure builder; no device removal. Headline 64.14 ms a frame: a check run, not a time.

**The byte differences of 10.18 are gone (measured).** In all 313 lines the check's "differ"
figures are 0 (outside, own, default; bytes, words, views, gone), 17.6 million compared as the sum
of the lines' per-frame figures. (Those figures are per-frame means printed without decimals: one
slot in a line does not show. The samples are exact: each differing slot is logged, the first 64.)
One sample in the whole film, of another kind:
- 17:52:39.99Z, table `0x2c16d780` slot 1, holder own, a view of placed memory (`Placed`, a raw
  view of 128 bytes): the making gives the **same** host buffer as the stored descriptor
  (`0x201e65a9ba0`, 182,452,224 bytes, flags 0x14) at **another place in it** (the descriptor's
  address field differs), run frame == frame, no copy let go, card promotions equal. Derived, not
  read to the end: the view's bytes have a place of their own in that buffer (a copy of the view's
  own bytes, or the owned buffer's window) that was taken anew between the fill and the check's
  making. Not an unordered buffer view and not cured by the switch; once in 410 s.
- `check: stale records` (the check's later read of the table, not under the lock): 11 in 10
  lines (max 2 a frame); as in 10.18.

**The count (measured).** `shadow::answers_moved` moved 26 times in the film (all 26 logged), in 12
of 313 lines: 14 times a buffer object came over memory another has a copy of, 12 times one that
had its copy went from memory another holds. Binds whose run was taken before a move and went the
old way: 4,664 as the sum of the lines' per-frame figures, in 11 lines (the largest 2,016 a
frame in one line), against 3.28 million bound by a run: 0.14 %. The switch costs nothing that
shows.

**Which objects share memory, and how the title made the second one (measured).**
- All 26: the other object lies over **exactly the same range** (start and length). Seven ranges:
  `0x570cdd000` of 7,856 bytes (6 came, 4 went), `0x52c000000` of 4,545,920 (2 and 2),
  `0x50b800000` of 4,745,040 (2 and 2), `0x5e6c80000` of 465,664, `0x647c00000` of 465,600,
  `0x673d00000` and `0x5ccb00000` of 793,296 (1 and 1 each): the kinds of 10.18's three buffers.
  They come in bursts: frames 1673-1685, 1780, 4107-4111, 4194-4198, 7127-7133.
- Every object, old and new, is made at one place, site 395 of the record: `title+0x6dd8b <
  title+0x6ebb35 < title+0x6eb603 < title+0x6eb520 < title+0x6eb19c < title+0x6e9b55 <
  title+0x6e93c6 < title+0x48b1594` (13 of the 14 that came over; one from `title+0x48b1659`
  instead of the last). `+0x6dd8b` is behind the device call in the title's one buffer creation
  (`+0x6dc20`, `crate::port_buffers`). What it asks for: memory at an address of its own (no
  heap of ours), resource flags 0x4 (unordered access), never mapped; the title's buffer object in
  front of the pointer's place: vtable `title+0x61e0360`, the element count (3,928 for the 7,856
  bytes), size word 0x2, usage 0x88, memory flags 0x1c80, and an **index that is another one for
  each object** (0x120e, 0x1296, 0x128f, 0x12b4, ...).
- An object with a copy goes 3 to 5 frames after the new one came in 8 of the 12 goings
  (`0x570cdd000`: the new one in frame 1674, the old one released in frame 1677; `0x5e6c80000`:
  1673 and 1678; the three ranges of frame 4107 in 4111, of 4194 in 4198), and 42 to 176 frames
  after in the other 4 (`0x673d00000` 4194 and 4236; `0x5ccb00000` 7127 and 7277; `0x647c00000`
  7133 and 7274; `0x570cdd000` 1685/1780 and 1861). All 12 from `title+0x4fafe20 <
  title+0x4fafdf6 < title+0x4fafd84 < title+0x4faf66f < title+0x646d8b < title+0x646c25 <
  title+0x21f80e9 < title+0x63e78`. (An object that goes without a copy of its own is not
  counted, so the lines do not say how many objects lie over a range at one time.)
- Derived: the title gives a buffer's memory to a new buffer object at once and lets the old
  resource object go some frames later (a release it puts off). For those frames two of our
  resource objects lie over the same bytes; `lookup` gives the copy of the one with the higher
  object address, so a view of the new buffer is made on the old object's copy until that one
  goes, and on a copy of its own from then on. That flip is what a descriptor stored before does
  not show; in `bh-s5` the copy "made anew" 67 us before the samples was made by the check's own
  making, the first ask after the old object went.
- Not read: the two call chains in the image (whether the release that is put off can be told
  apart, and whether the new object is to show the old one's bytes; on the console both are the
  same memory).

**The fill by thread (measured; check on, so the times hold the check's compares):**
- **Six threads of the title fill tables, and none of them is one of the four threads that run the
  list calls.** The fill's hook runs on the thread that calls the title's filler. With
  `VICTORY_THIN=1` the title's threads only write their list calls down, and
  `copystat`'s "list calls by thread: 4 threads" are the **four threads of ours** that translate
  them (`list::with_state`; ids 12132, 25060, 4320, 9044 in this run). The fill's threads are
  others (14704, 19128, 23368, 24680, 25328, and 20824).
- Per frame, median of the lines of the world: five threads with 9.9, 9.9, 10.0, 10.4 and 10.5 ms
  in 584-985 fills each, and one with 0.6 ms in 6 fills. With binding by holder off the hook
  returns at once: these threads then spend none of it.
- How many at once: of the fills, 17.8 % begin with no other thread in a fill, 25.1 % with one,
  29.1 % with two, 22.5 % with three, 6.9 % with four or more (median of the lines): three threads
  in a fill at once is the usual case.
- **A correction of what I told the orchestrating agent before this run** (not in these notes): the
  per-thread figures of `bh-s5t` (34 ms a frame on, 39 off, 3.5-4.4 ms less on each of four
  threads, 14 of 20 phases lower) are of our four translating threads, not of the title's. So
  binding by holder, as built, takes about 4 ms a frame from each of four threads of ours and puts
  about 10-12 ms a frame on each of five threads of the title (59.5 ms in all in `bh-s5t`, without
  the check). If the title's threads are the frame's chain (the owned buffer's run 24: the present
  waits on the title's own threads, the card idle), that is why the frame's time does not follow
  the translation's.

**As before (measured):** 0 slots that are not our device's note under the table's lock (1.19
million compared at the fills' hooks, 156 million at binds, sums of the lines' per-frame figures),
0 of a run not its note, 0 never written, 0 cells not their record's words, 0 constants not the
table's.

### 10.23 The merge with the owned buffer's redirect (2026-11-28): one write path; built and unit-tested, not run in the title

`fast/ownbuffer` at `d6c042d90` merged into `fast/bindholders` as `d45a0c7cf` (parents `24d77a611`
and `d6c042d90`); conflicts in `descriptor.rs` alone (four hunks), as the trial merge of 10.20 said.
Then `64a0e9eae`: the search of a pool block's take (below). Nothing of the owned buffer's agent's
worktree or staged folder was written.

**What the merged tree does, by the points of 10.20:**

1. **`descriptor::record`** (a view made in a slot): as planned. The `write` closure stores the
   three words and puts the same 12 bytes into the side store (`side_put`); for a slot of a known
   table of the second filler it runs inside `made_noted`, under the table's lock, else as it is.
2. **`descriptor::copy_simple`**: a copy that reaches a known table reads every source record once,
   before any store (`source_record`: out of the side store where the source lies on the mapping
   and the readers take the side store, `ownbuf::records_from_side`; else from memory, counted by
   `records_copy_source`). Then per record, under the table's lock (`copy_noted`):
   `titlewrite::put` of the 32 bytes, `side_put` of **the same 32 bytes**, the note. **Other than
   planned:** `side_put`, not `side_copied_as`. `side_copied_as` takes the bytes from the side
   store's place of the source once more where the source is on the mapping, which is a second
   read of a source that another thread may have written since; with `side_put` the heap, the side
   store and the note get one read's bytes. What it changes in the owned buffer's line: such
   copies count as records put (`SIDE_FED[0]`), not as bytes copied (`SIDE_FED[1]`). Every other
   copy goes the owned buffer's way unchanged (`titlewrite::put`, then `side_copied`).
3. **`record_at` and `view`**: the count by caller (`tablereads::read_by`), then
   `ownbuf::record_words`.
4. **One store: not as planned.** The notes still keep a copy's 32 bytes and a made view's words.
   Reasons: without the redirect there is no side store (it exists only with port 2 on and the
   redirect asked for), so the notes are the only store then; and with it, the note is what the
   side store is held against. In its place: **a fill's snapshot and `made_up` compare, under the
   table's lock, every noted slot with the side store's bytes of it** (`side_agrees`,
   `side_holds`: 32 bytes for a copy, 12 for a made view). A table with a noted slot that is not
   its side-store record **gets no run** (the old way reads the side store) and is counted
   ("tables without a run for a noted slot that is not its record"). So a writer of the side store
   that is not our device (point 5) is not assumed away: it is found at the next fill and costs
   that table's run. Not found by it: such a write between a fill and the binds of the run that
   fill kept (the run stands until our device writes the table); the check counts those (below).
5. **`port_descriptors::forget`** (the title takes a pool block again): after the side store's
   part is zeroed it calls `bindholders::forgotten(base, size)`: every known table with a noted
   slot in the block loses those notes and its count of writes moves, so no run of before is the
   table's (`Run::behind`). Order: the side store first, the notes after, each table under its own
   lock; a fill between the two finds the difference of point 4 and keeps no run.
   - **The search (`64a0e9eae`).** As merged, `forgotten` looked at every known table for each
     block; run 24 measured 81 blocks taken a frame (1.19 ms a frame for the zeroing), on the
     title's threads. Now the tables that can reach the block are found by their order
     (`partition_point` on the first byte, with the longest table known as the reach:
     `OUTSIDE_LONGEST`). Its time and the number of tables known are in the per-frame line ("ms in
     the takes' look for them among N tables known"). Not measured yet: N, and that time.
6. **The mapping's write stays under the lock** (`titlewrite::put` inside `put`). Whether it can
   lie outside it is the question of 10.20 point 6, still open.
7. **The check's reads** of a table's records and of a holder's record go the readers' way
   (`record_read` for 32 bytes, `ownbuf::record_words` for the words): under the redirect with the
   side store read, the check compares the side store with the note and loads nothing through the
   bus; mapping against side store is the owned buffer's own compare (its sentinel).

**The per-frame line** ("the second filler's tables as our device writes them") ends with: the
tables without a run for a side-store difference, the tables whose notes went with a block, the
takes' time, the tables known.

**Tests** (`diag`, `--features diagnostics`, through `cargo_slot.py`), of the merge commit:
`victory-gpu` 746 passed, 0 failed, 46 ignored; the device test
`a_table_bound_by_its_run_is_the_table_made_from_its_records` whole; `victory-loader` 91 + 2 + 1
passed; `cargo check` without `diagnostics` and the build of `victory` finish. Of `64a0e9eae`:
`victory-gpu` 747 passed, 0 failed, 46 ignored; the device test whole; `victory-loader` 91 + 2 + 1;
the check without `diagnostics` and the build finish. Of `7c70cfeb2` (below): `victory-gpu` 747
passed, 0 failed, 46 ignored; the device test whole; the check without `diagnostics` and the build
finish (binary sha256 begins `3662914bbcf39073bf270346`, 21,068,288 bytes; not staged). New tests:
`bindholders::tests::a_note_is_held_against_the_side_stores_bytes`,
`a_block_taken_again_drops_the_notes_of_a_table_in_it`,
`a_block_taken_again_finds_a_table_that_begins_in_front_of_it`.

**The fill is a span of the timeline (`7c70cfeb2`).** The fill's hook runs on the title's threads
and had no span: a run with `VICTORY_TIMELINE` counted its time in the row "the title's own threads
outside our spans", the row run 24 found the present waiting on (run 24 itself had no fill: binding
by holder was off in it). With the span ("bind holders: a table's fill kept as a run") a present's
chain says whether it goes through a fill, and on which thread; the fill-by-thread line of 10.22
gives the same threads' ids in the same run. Thread ids are a run's own: `bh-s6`'s ids cannot be
set against run 24's.

**Not covered by any test, and not run in the title:**
- Everything that needs the side store itself: it exists only in the title with port 2 and the
  redirect (`MARKS.side`). `side_put` inside the two closures, `source_record`'s and
  `record_read`'s side-store branch, `side_agrees` with a store present, `forget` calling
  `forgotten` from the title's stub: read, compiled, not executed.
- Binding by holder under the redirect at all: `VICTORY_BIND_UNMARK` beside the redirect's heap
  pass, the fills' hooks on tables in pool blocks that are forgotten 81 times a frame, the store's
  epoch beside the redirect's card copies.
- `VICTORY_OWN_RESOURCES=1` together with binding by holder: never run together.

**The one run it needs** (asked of the orchestrating agent; not started): a check run, the
redirect on for the whole film, binding by holder alternated in-run.
- Binary of `7c70cfeb2`, staged at `bench\bindholders-exe\victory.exe` (the check run's binary
  kept beside it as `victory-24d77a611.exe`), `warm.py` with `--again` directly before, cache
  `bench\bindholders-exe\cache-own`. Read-only compare of the two caches' lists: every pipeline of
  the owned buffer's `early-pipelines.txt` (3,263) is in this cache's (3,267), so the redirect's
  runs so far used no pipeline this library lacks.
- Run 24's settings: `VICTORY_OWN_BUFFER=1`, `VICTORY_OWN_BUFFER_MAPPED=1`, `_MARKS=1`,
  `_POOL_LINES=1`, `_DIRECT=1`, `_FILLS_CARD=1`, `_COPIES_CARD=1`, `_HEAP_READS=1`, `_WIDE=1`,
  `_FORCE=1`, `VICTORY_OWN_BUFFER_REDIRECT=1`, `VICTORY_OWN_BUFFER_REDIRECT_RECORDS=1`;
  `VICTORY_OWN_RESOURCES` not set (as installed), unless the orchestrating agent wants it on.
- Binding by holder: `VICTORY_AB=8,VICTORY_BIND_HOLDERS`, `VICTORY_BIND_FROM_HOLDERS=1`,
  `VICTORY_BIND_NO_COMPARE=1`, `VICTORY_BIND_UNMARK=1`, `VICTORY_BIND_OUTSIDE=1`,
  `VICTORY_BIND_AT_RECORD=1`, `VICTORY_BIND_ANSWERS=1`, `VICTORY_BIND_HOLDERS_CHECK=1`,
  `VICTORY_TABLE_READS=1`; capture as in `bh-s6` (`VICTORY_CAPTURE_WORLD=1`); timelines as in run
  24 (`VICTORY_TIMELINE=200+208+216+224,8,<file>`: two windows in phases with binding by holder
  on, two off, if the phases fall as in run 24).
- What it is read for: the gates; the film whole with no device removal; the check's counts under
  the redirect (side store against note at the fills' hooks and at binds, the differ figures and
  samples); the two new counts and the takes' time; by phase, the redirect's counted reads of the
  mapping and its sentinel's kinds with binding by holder on and off. With the check on its frame
  times are no time result: the time under the redirect is a second run, without the check.

### 10.24 Check run `bh-m1` (2026-11-28): the merged build under the redirect; the fill on the present's chain

Run `20261128-135048-bh-m1` (launched 18:50:48Z), binary of `7c70cfeb2` (sha256 begins
`3662914bbcf39073bf270346`), staged 13:42:41 local at `bench\bindholders-exe\victory.exe` (the
check run's binary kept as `victory-24d77a611.exe`), warm step `--again` 13:42-13:46:19 (3,267 in
the library in 22 s, 0 not saved), run 13:50:48-13:57:41, exit code 0, the film whole. Granted by the
orchestrating agent: the redirect for the whole film with run 24's settings
(`VICTORY_OWN_BUFFER_REDIRECT=1`, `VICTORY_OWN_BUFFER_REDIRECT_RECORDS=1` on its candidate set),
`VICTORY_OWN_RESOURCES=1` for the whole film, `VICTORY_AB=8,VICTORY_BIND_HOLDERS` with from
holders, no compare, unmark, outside, at record and answers, `VICTORY_BIND_HOLDERS_CHECK=1`,
`VICTORY_TABLE_READS=1`, timelines at 200, 208, 216 and 224 s (8 frames each), run 24's dense
capture set, `--sample 240`. Script: `bench\bindholders-exe\m1chain.sh`.

**Gates (measured): clean.** Driver background threads 0.0 ms a frame in all 45 frame lines; last
`slow_loads` 3 (475 ms); "dropped while being made: 0" in all 74 lines; no device removal; library
loaded 293,665,836 bytes, nothing made. The cache bands: no tone-banding result. A check run: its
frame times are no time (the phases' medians: 65.5 ms with binding by holder on, 53.9 off; the on
phases carry the check's compares).

**Whether the present's chain passes through the fill (measured; the report's "the chain back
through all frames, per frame, by cause", grouped by `scratchpad\tlchain.py`).** The windows lie
in phases 24 to 27 by the log's time stamps: 200 s and 216 s binding by holder off, 208 s and
224 s on.

| window | set | ms a frame | the fill's span on the chain | the title's own threads outside our spans | recording in our list calls + long list calls | the card running | everything else |
|---|---|---|---|---|---|---|---|
| 200 s | off | 54.7 | 0 | 15.8 | 3.9 | 5.4 | 26.9 |
| 208 s | on | 64.7 | **6.3** | 23.9 | 15.3 | 4.6 | 13.2 |
| 216 s | off | 47.6 | 0 | 33.4 | 7.6 | 0.0 | 6.5 |
| 224 s | on | 55.7 | **1.7** | 9.9 | 3.9 | 0.1 | 39.3 (28.4 of it one streaming request) |

- **Yes: with binding by holder on, the present waits on the fill**, 6.3 ms a frame in one window
  and 1.7 in the other (10 % and 3 % of the frame). With it off the hook returns at once and
  no frame's chain holds the span.
- **By thread in the on windows** (the report's "by thread": ms a frame the thread ran, of it in
  the fill): at 208 s five title threads ran 19.6 to 24.0 ms a frame, **6.7 to 10.1 ms of it in the
  fill** (28 to 45 % of what they ran), a sixth ran 32.0 with 1.4 in the fill; at 224 s the six ran
  5.8 to 13.9 ms, 0.6 to 5.7 of it in the fill.
- The chain's wait on the title's own threads outside our spans is 23.9 and 9.9 ms in the on
  windows, 15.8 and 33.4 in the off ones: it differs more between windows of one set than between
  the sets, so two windows a set do not say what the fill does to it. (Our descriptor writes are
  inside that row in this binary: they got their span after it, 10.25.)
- With the check on, the fill's time is about the fill's own (59.9 against 59.5 ms summed, `bh-s6`
  against `bh-s5t`); the binds' time is not (the list threads' calls 57.5-59.0 ms a frame on against
  48.0-50.0 off here, where `bh-s5t` had them 3.5-4.4 ms lower with it on).
- Fills begun with 0 / 1 / 2 / 3 / 4 or more other threads in a fill: 23.9 / 34.9 / 27.0 / 11.3 /
  1.8 % (`bh-s6`, no redirect: 17.8 / 25.1 / 29.1 / 22.5 / 6.9 %).

**The check under the redirect (measured): nothing differs.**
- 0 byte-difference samples in the film; the "differ" figures 0 in all 293 lines (7.98 million
  compared, sum of the lines' per-frame figures); 4 "stale records" of the check's later read.
- Under the tables' lock: 518,187 noted slots compared at the fills' hooks, **0 not the note**;
  68.5 million slots compared at binds; 0 binds found the table written since, 3,173 runs made up
  again from the notes (sums of per-frame figures).
- **Side store against note: 0 tables without a run for a noted slot that is not its side-store
  record**, in every line of both sets. The compare is a real one here: the tables of the second
  filler lie in the marked heap (a sample's table `0x182a0810000`; the heap is
  `0x1829fe10000` + 1,245,184 slots), and the side store got 4,973 records a frame from our calls.
- **No read through the bus by binding by holder:** records read on the heap's part on the mapping
  132,892 a frame from the side store, **0 out of the mapping**, in both sets; by reading site the
  check's reads are the side store's (`bindholders.rs:334` 60,026, `:2167` and `:2181` 49,943 each a
  frame in one line), 0 differing since the start. The layer's counted reads of the mapping: 11
  reads, 37.7 KB, 1.43 ms a frame with binding by holder on, 1.45 off (run 24: 11, 38 KB, 1.5 ms).
- `VICTORY_BIND_ANSWERS`: the count moved 21 times (all the same range as another object, the
  same two call chains as 10.22); 158 binds sent the old way in 2 lines.

**The takes' time (measured): 0.** 74 to 82 tables of the second filler are known, and none lies in
a pool block the title takes again (the takes return at the span's two loads): 0 tables lost their
notes, 0.0000 ms in the takes' look. The bounded search of `64a0e9eae` was not needed for this
film. The forgetting itself (the owned buffer's): 74 blocks and 0.95-1.04 ms a frame.

**The sentinel's kinds by set (measured; sums of the lines' counts):**

| set | sentinel frames | records compared | agreed | kind 1 | kind 2 | kind 3 | kind 4 |
|---|---|---|---|---|---|---|---|
| binding by holder on | 35 | 16,202 | 15,491 | 0 | 569 | 0 | 142 |
| off | 37 | 18,254 | 15,851 | 0 | 1,944 | 0 | 456 |

All of kinds 2 and 4 at the heap pass's reading places (`draw.rs:756` 2,117 and 606 since the start,
`host.rs:3869`, `function.rs:250`, `host.rs:2301`, `draw.rs:3314`, `host.rs:2468`), none at a place
of binding by holder. With it on the pass reads fewer slots (the tables kept as runs are out of
port 2's marks), so fewer of its slots differ.

**Found in the lines of this run and of the owned buffer's runs 24 and 25 (measured): under the
redirect every view of placed memory in the moved reservation is a table entry.** The memory
line at the end: 10,957,018 entries that are views of placed memory, 872,206 placed views named
whole, "distinct views kept: 10,965,096 (0 free) 4,326 MB" (run 24: 12,244,605 and 4,574 MB; run
25: 10,552,436 and 4,245 MB; without the redirect, `bh-s5t`: 0 such entries, 261 MB). Read: a
record names a placed view whole only below 1 TiB (`PLACED_ADDRESS_BITS = 40`), and the moved
reservation lies at `0x182_...`. Each such view took the views' lock alone on the title's thread
and put a 121-byte key into a tree of millions: that is the lock run 25 found the title's threads
waiting for, and 4.3 GB of the 53.1 GB committed at this run's peak (limit 54.1). The cure: 10.25.

### 10.25 The views table off the title's threads (2026-11-28): no shared lock on a view's write, placed views in the moved reservation named whole; built and unit-tested, not run in the title

Asked by the orchestrating agent from the owned buffer's run 25 (`20261128-131656-ownbuf-25-chain-sample`,
`re_notes/ownbuffer.md` section 35 on `fast/ownbuffer` `37211d6b5`): the title's threads spent
35.6 ms a frame of thread time in our descriptor writes (`descriptor::record` under
`create_placed_srv`, called from `title+0x4d9f200` and `title+0x4d9dce0`), 19.5 ms of it waiting for
`VIEWS: RwLock<Views>`, 8.4 ms in our code, 7.7 ms in the system calls that hand the lock over;
none of it a span, so the timeline counted it as the title's own time.

**How the table was used (read, `descriptor.rs` at `de59ae12a`).**

- One `static VIEWS: RwLock<Views>`: the entries (`list`, a `BTreeMap<View, u32>` index, a
  `BTreeMap` by resource, a free list) and the shapes of placed views (`shapes`, a
  `BTreeMap<Shape, u32>`).
- **Writers** (the lock taken alone): `words_for` for a view with no entry yet and for a placed
  view whose shape is not known yet; `forget` (a resource released).
- **Readers** (shared): `words_for` at every view written (the shape's number or the view's entry
  looked up), `view_at` at every record resolved to its view (every slot a draw reads through a
  table, on our list threads; the fill's `view_of` on the title's threads), `records_live`,
  the memory line.
- **What an entry guarantees a reader:** the words `[i, generation]` name one view for as long as
  the entry holds it; a released resource's entries get another generation, so a record written
  before answers to no view. A placed view's words `[address | shape number << 40]` name it whole;
  a shape's number is for good (shapes are never removed).
- **Why a new one needed the whole table:** nothing but the one lock: the index and the list are
  one structure, so a new key in the tree shuts out every reader of every other key.

**How many are new (measured in the logs' memory line, `views kept`).**

| run | redirect | entries that are views of placed memory | placed views named whole in the film | shapes | the table's bytes |
|---|---|---|---|---|---|
| `bh-s6` | no | 0 (9,536 entries in all) | 30,887,006 | 695,735 | 235 MB |
| `bh-s5t` | no | 0 | 36,096,376 | 850,982 | 261 MB |
| owned buffer's run 24 | yes | 12,244,605 | 688,995 | 45,151 | 4,574 MB |
| owned buffer's run 25 | yes | 10,552,436 | 652,521 | 43,886 | 4,245 MB |
| `bh-m1` | yes | 10,957,018 (10,965,096 in all) | 872,206 | 55,635 | 4,326 MB |

(Constant buffer views named whole: 12.7 to 18.2 million a film in all five.)

- Without the redirect one placed view in 42 to 44 is of a shape not seen before (695,735 and
  850,982 shapes a film): some 110 writes a frame with the lock taken alone. (What makes them
  differ is not known: `VICTORY_VIEWS_SHAPES=1` counts the distinct values per word of the new
  shapes. The shapes' numbers have 22 bits, 4.19 million: at this rate full after five to six
  films' time in one session, after which a new shape's views are table entries. Under the
  redirect the shapes stayed at 44 to 56 thousand only because the views that make them were
  entries there; with those views named whole again they will grow as without it.)
- **Under the redirect every view of placed memory in the moved reservation was a table entry.**
  Read: `words_for` named a placed view whole only if `address >> 40 == 0`, and the redirect moves
  the title's graphics reservation to where the system gives room, `0x182_...` in these runs. So
  each view of placed memory there, some 3,000 a frame (derived: `bh-m1`'s 10.96 million entries in
  a film of 412.8 s at 103 ms a frame; the views the title's makers describe for the context's own
  holders, each at a new address in the frame allocator), took the lock shared, found no entry in a
  tree of millions of 124-byte keys, took the lock alone and put one in. Nothing ever freed them:
  4.2 to 4.6 GB a film. This, not the shapes, is the lock run 25 found the title's threads
  waiting for (derived: run 25 ran under the redirect; the counts are its own line's).

**What is built (`descriptor/views.rs`, new; `descriptor.rs`).** Of the three forms offered:
(a) words computed from the view alone is not possible for all of it (a shape is 116 bytes, a
record has 62 bits: a hash that wide cannot be turned back into the view by a reader; a view of
a resource object needs the generation), but it is what the moved reservation needed; (b) is
built; (c) was not needed.

1. **Placed views in the moved reservation are named whole again** (`placed_field`,
   `placed_address`): the top 64 GiB of the 40 address bits (`PLACED_MOVED = 2^40 - 2^36`) stand
   for an offset into the reservation the redirect moved (`ownbuf::redirect_moved`: its low
   placeholder's start and the mapping's end, `redirect::PLACE`). An address below `PLACED_MOVED`
   is itself, as before; one at or above it that is not in the reservation is a table entry.
   **Assumed:** no title memory lies in `[0xF0_0000_0000, 0x100_0000_0000)` (it would still be
   correct there, as entries; the views line counts new entries a frame).
2. **The table in 64 shards with a thread's front before them** (module text of `views.rs`): a
   view or shape the thread has seen takes no lock; an entry's generation is one atomic cell that
   never moves (0: no view), read without a lock; a view or shape not seen by this thread takes
   one shard's mutex (the entry's or shape's number carries its shard in its low six bits); a
   release takes the shards of the resource's entries, one after another.
3. **A span on the write path**: `a view written into a descriptor slot` (`record`),
   `descriptors copied by the device, one range` (`copy_simple`), `descriptors copied by the
   device, ranges` (`copy`), so a chain report shows what is left on the title's threads.
4. **A line** (diagnostics, with the frame line): placed views named by a shape, answered by the
   front, new shapes; views written as entries, by the front, new entries; records resolved.
5. **The switch `VICTORY_VIEWS_FRONT`** (on unless `0`; alternates under `VICTORY_AB`): off is
   the form of before as far as it can be kept over the new table: one reader-writer lock taken
   shared for every look and alone for every new view, new shape and release, no fronts, and a
   placed view in the moved reservation written as a table entry (each one new). What the off
   phase leaves out of the old cost is the tree of 10 to 12 million keys (now 64 hash maps), so
   its waits are a lower bound of the old form's. Records written in either form are read in
   both.

**What a title thread executes per placed view now (read):** `shape_of` (the description without
the address, 29 words), one hash of those words, the thread's front slot compared (116 bytes),
the words written. No lock, no shared cache line written (the counts are the thread's own, added
up every 512). One view in 44 (a shape not seen by this thread): one shard's mutex and a look in
its hash map; if no thread has seen it, a push.

**The bench (measured on this PC, 2026-11-28 14:38, `bench_placed_views_by_five_threads`, run alone
through the machine queue; `words_for` of a placed view, 400,000 views a writer, one in 44 of a
shape nobody has seen, 256 shapes otherwise; four more threads resolving records all the while).**

| | ns a view, by writer (5 at once) | records the 4 readers resolved a second | one thread alone |
|---|---|---|---|
| fronts and shards | 80, 77, 75, 85, 75 and 76, 76, 98, 78, 85 | 123.0 and 108.8 million | 52 ns a view |
| the lock of before (its traffic over the same shards) | 872, 852, 854, 914, 914 and 778, 801, 795, 889, 904 | 5.4 and 5.6 million | 68 ns a view |

So a title thread executes 75 to 98 ns a placed view with four others writing and four reading,
against 778 to 914 ns under the one lock (and that with a table of a few thousand shapes, not the
tree of millions of the redirect's runs).

**The redirect's case in the bench (measured 2026-11-28 15:55, the bench extended: the views'
addresses in a moved reservation, 100,000 views a writer, each at an address of its own).**

| | ns a view, by writer (5 at once) | records the 4 readers resolved a second |
|---|---|---|
| fronts and shards (named whole by offset) | 119, 85, 73, 101, 90 and 83, 79, 78, 73, 80 | 95.2 and 114.1 million |
| the form of before (a new table entry each, the lock taken alone) | 6,731, 6,688, 7,019, 7,108, 6,891 and 6,962, 6,457, 7,432, 7,440, 7,341 | 1.9 and 2.0 million |

At 3,000 such views a frame that is 19 to 22 ms a frame of the title's threads in the form of
before (derived; the same order as run 25's 35.6 ms, which had the tree of millions besides)
against 0.22 to 0.36 ms now. The other rounds of this run: 72 to 159 ns against 832 to 967 ns.
(A first run of the extended bench, 14:54, had its reservation narrower than the addresses it
used, so both forms wrote a new entry a view: 657 to 1,430 ns a view by shards against 6,563 to
8,552 under the one lock. That is what a view costs where it cannot be named whole.)

**What the title's threads now spend in our descriptor writes a frame (an estimate, not measured in
the title).** Views written a frame: 3,000 to 4,800 of placed memory and 1,800 to 2,400 constant
buffer views (derived from two films' totals and their headline frame times: 11.8 and 13.7
million in `bh-m1` at 103 ms a frame, 36.1 and 18.2 million in `bh-s5t` at 54.59 ms, 412.8 s each;
the new line counts them). The naming is then at most 4,800 x 75 to 98 ns = 0.36 to 0.47 ms a
frame added up over the title's threads, with no wait (in the form of before, by the same bench
and without the tree of millions: 3.7 to 4.4 ms, of which the waits are part); the constant
buffer views are a pure function of address and size
(no table, before and now). What the whole write costs beside the naming (the description read,
the record's store, the side store, the note for the fills) is not in the bench: run 25 had 8.4 ms
a frame "in our code", the tree's lookups and inserts among it. The span says it in the run.

**Tests (measured, 2026-11-28, diag profile, `--features diagnostics`).** 750 unit
tests pass, 0 fail (47 ignored: measurements and replays), at the first try; among them the
existing descriptor tests, `views_at_new_addresses_add_no_entries` extended (a placed view at the
moved reservation's start, inside it and at its last bytes is named whole and resolves to itself;
one byte behind its end, and title memory in the offsets' part of the address bits outside a
reservation, are entries), and three new in `descriptor::views`:
`several_threads_recording_the_same_and_different_views` (eight threads, both forms, with
releases), `a_threads_front_follows_a_release_made_elsewhere`,
`shape_numbers_resolve_on_every_thread`. The device test
`a_table_bound_by_its_run_is_the_table_made_from_its_records` ran whole. The check without
diagnostics passes (no warning in the files touched). Built: `target\diag\victory.exe` of
`fb496cb6e`, sha256 begins `983fe189c4d3368318cac899`, kept as `target\diag\victory-fb496cb6e.exe`.

**Not covered:** no title run yet (the one asked for: `VICTORY_AB=8,VICTORY_VIEWS_FRONT` under the
redirect with `VICTORY_OWN_RESOURCES=1`, the timeline on). The shapes still grow by 700 to 850
thousand a film; what varies in them is to be read from `VICTORY_VIEWS_SHAPES=1` in that run.

### 10.26 The fill written down (`VICTORY_BIND_LATE`, `VICTORY_BIND_AHEAD`; 2026-11-28): the title's thread writes the fill down, our threads make the run; built and unit-tested, not run in the title

Asked by the orchestrating agent after `bh-s6` and `bh-m1`: the fill is on six title threads (about
10 ms a frame on each of five), the translation it saves is on our four, and a present's chain
passes through it (10.24: 6.3 and 1.7 ms a frame in the two windows with it on).

**What the fill at the hook costs, by parts (measured, medians of the lines with it on; ms a frame
added up over the title's threads, and per table).**

| | fills a frame | slots a fill | fill | of it naming slots | finding what the slots show | of that making descriptors | keeping runs |
|---|---|---|---|---|---|---|---|
| `bh-s5t` (no check) | 5,815 | 6.5 | 56.7 ms, 9.7 us | 3.2 | 35.9 | 11.4 | 11.0 |
| `bh-m1` (check, redirect) | 5,981 | 6.5 | 51.9 ms, 8.7 us | 6.3 | 31.1 | 6.8 | 7.9 |

Per frame 39,000 slots: 16,000 of holders outside the context, 13,800 of its own, 2,700 default
records, 8,200 constant buffers; 25,000 answered by the thread's cell, 10,000 asked of the store
(the own holders' records made anew, 7,300 to 7,600 taken as this thread's device call wrote
them). Against it stands what binding by holder saves the list threads: 22 ms a frame added up
(163 against 185, `bh-s5t`). **So the work, moved as it is, costs our threads more than twice
what it saves them** (derived): the form has to take it off the title's threads without putting
all of it on the four list threads, whose calls already run 54 to 59 ms of a 65 ms frame
(`bh-m1`, window 208 s, check on).

**What must be captured at the fill's moment (read in the fillers and in our device's write path;
what each depends on).**

| what the run is made from | can it change between the fill and the translation | so |
|---|---|---|
| which holder the context has in each slot the layout names (`ctx+0x40/0x39c0/0x5540 + 8n`) | yes: the title binds others for its next draw | written down (8 bytes a named slot; the holder is the store's key) |
| where the holder has its record (`holder+0x18` or `+0x38`) | the pointer of an own holder stays; any pointer is read by the filler just before | read at the fill, only its record kept |
| the record's 32 bytes | yes: an own holder's record is written in place at its next make (`+0x4d9f200`), and our device may write any record again | **written down** (32 bytes a named slot; taken from this thread's own device call where that wrote it last, else read: ordinary memory, or the side store where the record lies on the mapping) |
| the layout's entries | assumed not while a pipeline lives; read by the filler just before | read at the fill, only what they name kept |
| the table's own slots | not read at all in this form (with `VICTORY_BIND_FROM_HOLDERS`) | nothing |
| which view a record's words name (`descriptor::forgets`, the views table) | a resource released meanwhile: its words name no view | looked at when the run is made: a null descriptor, as the old way makes at the same moment (the fill at the hook kept the resource alive through the store instead) |
| which host copy a view shows (`copies_gone`, `cardonly::promotions`, `shadow::answers_moved`) | yes | looked at when the run is made and again at every bind (`Run::current`), as before; made nearer the bind, the run is taken before such a move less often |
| the store's places | a place made again | the stamps, checked at the copy as before |
| port 2's marks of the table's slots | the heaps' sync reads marked slots on our threads | taken out at the fill (as the fill at the hook does for a run kept); a run that cannot be made marks them again |

The side store is not what this form reads at translation: the records are in the written fill.
(Under the redirect the side store would hold the same bytes at the table's slots until the lists
have run, measured in `bh-m1`: 0 of 68.5 million slots compared at binds differed. Writing the
bytes down costs 32 bytes a slot and makes the form independent of the redirect and of the side
store's forgetting.)

**What is built.**

- `Written` (table, the fill's frame, per slot what the layout names and the record's 32 bytes,
  the run once made) is kept at the table's address in the runs' map in place of a run
  (`Kept::Written`); a later fill of the address replaces it as it replaces a run.
- **On the title's thread** (`write_down`): the naming loop as before (the layout's entries, the
  context's slots, the holders' record pointers), then per named slot the record's bytes, three
  allocations, one lock of the table's stripe of the map, the unmark. No store, no views table, no
  descriptor. A span of its own (`bind holders: a table's fill written down`), and the fill's
  per-thread line counts it.
- **The run is made by whoever asks first** (`built`): `bindholders::run(table)` at a bind (or
  for a draw's constant buffers) finds the written fill and makes the run on its list thread, by
  the same code as the fill at the hook (`run_of`: the store's front, its stripes, the making),
  with the written records in place of the cells. Nobody waits for another's making: two that
  ask at once both make it, the first to finish is the fill's run for all, counted.
- **`VICTORY_BIND_AHEAD=1`: threads of ours ahead of the binds** (`VICTORY_BIND_AHEAD_THREADS`, 2
  unless set, 1 to 4; `victory-bind-ahead-N`): the title's thread also puts the written fill into
  a queue of its own (one more uncontended lock, nothing woken: no system call), and those
  threads take the fills and make their runs; a bind that comes first makes it itself. They sleep
  a quarter of a millisecond when the queues are empty. This is the form that can leave the list
  threads what binding by holder saves them; without it the making is on the list threads.
- **Left at the hook:** the second filler's tables (some 40 fills a frame; their runs come from
  our device's notes under the table's lock, and a bind already makes them up again from the
  notes when they are behind).
- Counts and a line (`bind holders, fills written down ...`): fills written down and their ms and
  us a fill on the title's threads; runs made and their ms and us a run; how many ahead, how many
  asked for by a bind first; made twice, not put at the table, queue full, slots marked again.

**What remains on the title's threads (measured where said, else derived).**

- The written fill itself, without the naming loop (measured on this PC, 2026-11-28 14:55,
  `bench_fills_written_down_by_five_threads`, run alone through the machine queue: a table of 7
  named slots, their records read, the fill kept at an address filled again every 512 fills, a
  frame every 1,200 fills so that old fills age out): **383 ns a fill with five threads writing
  at once** (351 to 393 by thread), 274 ns with one alone.
- The naming loop before it (the layout's entries, the context's slots, the holders' record
  pointers): 0.54 us a fill as the fill at the hook counts it (measured, `bh-s5t`: 3.15 ms in 5,815
  fills; with the check's bookkeeping 1.05 us, `bh-m1`).
- **Together about 0.9 us a fill, against 8.7 to 9.9 us at the hook: 5 to 6 ms a frame added up
  over the title's threads instead of 52 to 57** (derived from the two figures; the line counts
  it in the title as "fills written down ... us a fill", and the fill's per-thread line as ms by
  thread). With `VICTORY_BIND_AHEAD` one more uncontended lock and a push (not in the bench).

**What it costs on our threads (derived from the parts above, to be measured by the line):** the
finding and the keeping, 39 to 47 ms a frame added up (7 to 8 us a run), less what the views'
lock cost inside it (the fill's `view_of` took that lock shared on the title's threads; 10.25).
At the bind that is 10 to 12 ms a frame on each of four list threads against the 5.5 ms each that
binding by holder saves them; with two threads ahead it is about half of each of those two
threads' time, and the list threads keep their saving where the run is made before the bind.

**Tests.** Measured 2026-11-28, diag profile, `--features diagnostics`: 753 unit tests pass, 0 fail
(48 ignored), at the second try; at the first, 752 passed and one failed,
`writers::tests::the_first_write_to_each_page_is_noted_with_its_callers` (a page's protection not
yet read-only: one of the two guard-page timing tests that fail now and then under load; nothing
of it is touched here). New: `a_run_made_of_a_fill_written_down_takes_its_place_unless_the_table_was_filled_again`,
`a_record_is_taken_as_it_stands_at_the_fill`, `a_fill_written_down_keeps_what_the_filler_copied`.
The device test `a_table_bound_by_its_run_is_the_table_made_from_its_records` ran whole with two
new parts: a fill written down makes nothing at the fill; the first ask makes the run, with the
one record not in the store made then, from the record as it stood at the fill (written again
after the fill: the run shows the fill's); a second ask gives the same run; a fill handed ahead
is made by a thread of ours without an ask, and an ask then makes nothing. The check without
diagnostics passes (no warning in the files touched). Commits `93340a2a9` (the views' round
trip, 10.25) and `9ae3bb0b3`.

**Not covered, and what a run has to say.** No title run yet. A run with
`VICTORY_AB=8,VICTORY_BIND_LATE,VICTORY_BIND_AHEAD` (binding by holder on for the whole film; the
four combinations come one after another, two of them the fill at the hook) has the fill at the
hook, the run made at the bind, and the run made ahead in one film; to read: the
written fill's us on the title's threads, the runs' ms by who made them, how many fills are never
bound (written against made), the title threads' and the list threads' time per set in the
timeline, the present's chain per set, the frame per set. The check
(`VICTORY_BIND_HOLDERS_CHECK=1`) compares every bound run with the old making as before and
applies to runs made late; a check run of this form has not been made.

### 10.27 Run `bh-v1` (2026-11-28): the views table's front alternated under the redirect; the first time result of it

Granted by the orchestrating agent: the build of `363e301ce` staged at `bench\bindholders-exe\victory.exe`
(sha256 begins `b6bfd7201aab15c06629008c`), one warm step `--again` directly before (3,267 pipelines
made again, 0 bad, all in the library), cache `cache-own`; run 24's redirect settings with
`VICTORY_OWN_RESOURCES=1`, `VICTORY_AB=8,VICTORY_VIEWS_FRONT`, `VICTORY_VIEWS_SHAPES=1`,
`VICTORY_TIMELINE=200+208+216+224,8`, binding by holder not set (run 25's configuration), no check,
world captures. Result folder `bench\20261128-160637-bh-v1`, log beside the binary `bh-v1.txt`,
timelines `tl-bh-v1`, frames `frames-bh-v1`. Everything below is measured in that run unless said.

**Gates: a time result.** Driver background threads: mean 0.0, median 0.0, p95 0.0, most 1.0 ms CPU
a frame over 46 lines; 16,182 ms since the start at 21:07:31 (before the world), 16,338 ms at the
end: at most 156 ms in the whole film. `slow_loads` 2 (309 ms) when all pipelines were made, 4 (919 ms) at
the save. Library loaded mapped (293,665,836 bytes); 0 made and 3,167 loaded when all were made. No
device removal. Draws dropped "being made": two frame lines before the world (100 and 3 a frame, at
21:06:45 and 21:07:15; the world begins 21:07:43); in the world every frame line says 0, and the
pipeline line's count since the start goes from 0 to 7 between 21:13:04 and 21:13:09, which is
phase 48, the run's last (one pipeline was made in the run). So phases 8 to 47 are clean; phase 48
holds seven dropped draws and is the off neighbour of pair 47 only.

**The frame per set.** Film phases 8 to 48 (8 s each), each on phase's median against the mean of the
medians of the two off phases around it: **20 pairs, median ratio 0.947, 14 lower**; without the
pairs that have a phase with a p90 over 150 ms (the world's first phase and the stalls at the
film's end, phases 41 to 48): 15 pairs, median 0.954, 11 lower. Medians of the phases' medians: on
51.1 ms (20 phases), off 53.0 ms (21 phases). The ratios, sorted: 0.532 0.657 0.791 0.802 0.844
0.854 0.861 0.924 0.935 0.940 0.954 0.956 0.983 0.998 1.036 1.041 1.057 1.123 1.418 1.695.
Headline 61.3 ms a frame (mean of 46 lines; median 54.7). So the front is worth about 5 % of the
frame here, by 14 of 20 pairs: small against what it takes off the title's threads, and the chain
below says why.

**The write spans on the title's threads, on against off** (timeline windows of 8 frames; the
timeline keeps a span of 5 us or more, so these are the long writes, and a write of the new form
that takes no lock is not among them; ms a frame).

| window | set | frame | a view written, all threads | of it waiting | spans kept a frame | by title thread | of it on the present's chain |
|---|---|---|---|---|---|---|---|
| 200 s | off | 53.8 | 30.20 | 22.25 | 164.6 | 4.86, 5.81, 5.99, 6.16, 7.20 | 1.94 |
| 208 s | on | 51.9 | 4.49 | 1.38 | 22.6 | 0.51, 0.52, 0.81, 0.89, 1.69 | 0.11 (with the copies) |
| 216 s | off | 49.4 | 20.14 | 16.50 | 131.1 | 2.77, 2.86, 3.61, 5.02, 5.45 | 1.19 |
| 224 s | on | 40.7 | 0.77 | 0.27 | 16.5 | 0.02, 0.08, 0.12, 0.13, 0.14 (a sixth 0.21) | 0.00 |

- Off, the waits are where run 25 found them: at `descriptor::record < create_placed_srv` from
  `title+0x4d9de06` (9.88 and 7.13 ms a frame in the two off windows) and `title+0x4d9f369` (9.25
  and 7.54), less from `+0x4e31ccb`, `+0x4e32624` and `create_placed_uav < +0x511f267`. Run 25
  measured 35.6 ms a frame of thread time by sampling, 19.5 of it waiting; the off phase here has
  20.1 to 30.2 ms in spans of 5 us or more, 16.5 to 22.3 of it waiting. The off phase reproduces the
  cost.
- On, what is left waits at `views::shape_make` (a shard's lock, for a shape not seen before): 1.32
  ms a frame in 0.9 waits (208 s), 0.13 in 0.4 (224 s). The rest of the on spans is not a wait in
  anything wrapped: 3.1 ms a frame at 208 s and 0.5 at 224 s, in the spans of over 100 us (52 and
  9 of them in the 8 frames). The timeline does not say what those do; the host slot's update
  (`mirror`) runs inside this span. Open.
- **The present's chain passes through these writes for 1.2 to 1.9 ms a frame in the off windows
  and 0.0 to 0.1 in the on windows.** The title's threads spent 20 to 30 ms a frame in them, but
  the five threads each run 4 to 15 ms and wait 33 to 40 ms of a frame of 50: their writes are
  seldom what the present waits for.

**The device's copies on the title's threads (both sets): the next wait of ours there.**
`descriptors copied by the device, one range` is the device's `CopyDescriptorsSimple`, called from
`title+0x4fd2c5c` and `+0x4fd2bdd` (inside the second filler, `+0x4fd29e0`). Spans of 5 us or more:

| window | set | all threads | of it waiting | at `HostHeap::queue_texture < note_buffer < mirror` | at `HostHeap::mirror < descriptor::mirror < copy_simple` | at `descriptor::view_at < HostHeap::mirror` |
|---|---|---|---|---|---|---|
| 200 s | off | 17.76 | 14.21 | 4.08 | 6.70 | 2.89 |
| 208 s | on | 7.53 | 4.49 | 2.45 | 1.41 | 0.11 |
| 216 s | off | 7.59 | 5.99 | 2.05 | 1.80 | 2.05 |
| 224 s | on | 13.76 | 11.72 | 7.86 | 2.49 | 0.00 |

40.9 to 54.1 spans a frame are kept, 0.8 to 4.6 ms a frame on each of five title threads. The wait
at `view_at` is the lock of before on the reading side and goes with the front; the other two are
locks of the host heap (`queue_texture` takes the heap's `textures`), taken by the title's thread
for every slot a copy writes. With the front on, our descriptor writes on the title's threads are
12.0 and 14.5 ms a frame in these spans (208 s: views 4.5, copies 7.5; 224 s: 0.8 and 13.8),
against 48.0 and 27.7 off (200 s, 216 s); on the present's chain they are 0.0 to 0.1 ms.

**The round trip.** 770,080 views checked (every 64th a thread writes), 0 named no view, 0 named
another view than the one written. Two captured frames looked at (off phase 24, on phase 25): the
film whole in both (no picture result: this cache bands).

**The views line by set** (medians of 157 lines a set, per frame).

| | placed views named by a shape | of them by the thread's front | of a shape not seen before | written as entries | new entries | constant buffer views |
|---|---|---|---|---|---|---|
| on | 6,309 | 5,021 | 202.9 | 0 | 0.0 | 3,197 |
| off | 155 | 0 | 4.7 | 6,300 | 2,931.1 | 3,189 |

So a frame has 6,300 placed views and 3,190 constant buffer views (10.25 estimated 3,000 to 4,800
placed views from film totals: too low). On, about 1,290 placed views a frame miss the thread's
front and take their shard's lock, 203 of them for a new shape: one view in 31 is a shape not
seen before.

**Memory.** Entries at the end: 7,379,166, 2,984 MB by the line's estimate, all of them from the
off phases (2,931 new a frame against 0.0 on; 2,343 off frames in the film). `bh-m1` (the form of
before for the whole film): 10,965,096 entries, 4,326 MB; run 25: 10,560,459, 4,245 MB; `bh-s5t`
(no redirect): 9,506, 261 MB. Private bytes, median and most: 26,906 and 28,068 MB (`bh-m1` 27,334
and 29,926; run 25 27,199 and 27,950; `bh-s5t` 25,638 and 26,742). Left to commit on the PC, median
and least: 2,567 and 1,262 MB (`bh-m1` 1,512 and 441); system commit at most 49,862 of 51,109 MB.
A film with the front on throughout holds none of those entries: about 3.0 GB less than this run
and 4.2 to 4.3 GB less than the form of before (derived from the counts; no whole-film run of it
yet). Shapes kept at the end: 619,892 (some 80 MB at 129 bytes each).

**The present's chain with the front on, largest parts** (ms a frame).

| window 208 s (frame 51.9) | | window 224 s (frame 40.7) | |
|---|---|---|---|
| title thread 20832 outside our spans | 14.00 | streaming: a request | 11.59 |
| recording: inside our list calls | 9.29 | a wait nobody seen here ended (Sleep) | 3.53 |
| a long list call | 6.79 | title thread 20832 outside our spans | 2.85 |
| title thread 25088 outside our spans | 3.03 | submit: the lists' steps | 2.83 |
| submit: the lists' steps | 2.17 | a texture's refresh | 2.41 |
| the card running submissions | 1.83 | title thread 25088 outside our spans | 1.96 |
| closing a host list | 1.41 | thread 19248 (of the title's other image) outside our spans | 1.47 |
| woken, not running yet | 1.39 | a copy's refresh | 1.27 |

By groups over the four windows (200 off, 208 on, 216 off, 224 on): title threads outside our
spans 24.2, 19.8, 25.3, 7.3; recording in our list calls with the long list calls 6.1, 16.1, 5.5,
0.0; our descriptor writes 2.2, 0.1, 1.4, 0.0; the card 0.7, 1.8, 3.6, 0.1; woken and not running
3.5, 1.4, 2.0, 1.2. Title thread 20832 runs 23 to 28 ms a frame (13 in the last window) and is on
the chain for 8.4, 14.0, 13.4 and 2.9 ms: with the front on, the largest single part is that
thread outside our spans, then our list calls on the title's threads.

**What `VICTORY_VIEWS_SHAPES=1` showed** (625,042 shapes not seen before since the start; distinct
values by word, counted to 64). 64 or more: the resource's words 1, 4 and 13, the view's words 3,
4, 6, 7 and 9. Fewer: resource 6 (62), 7 (46), 8 (28), 11 (6), 0 (4), 12 (3); view 0 (35), 5 (18),
15 (9), 12 (8), 1 (7), 2, 8 and whether unordered (2 each). Among the values of the resource's
word 1 and the view's words 3, 9 and 15: `0x7ffb` (the high half of a host pointer), `0xffffffff`,
`0x4e87c827`, `0x52f1d52c`, `0xa742df64`. By the kit's layouts those four are words no field lies
in (10.28).

**A slip in the chain.** The copy that keeps the staged binary of before beside the new one failed
(`sha256sum` prints a backslash in front of the digest for a path with backslashes, and the name
made of it is no file name): `bh-m1`'s binary (the build of `7c70cfeb2`, sha256 begins
`3662914bbcf3`) is not kept beside; it can be built again from its commit. The script reads the
file through standard input now.

### 10.28 The shapes of placed views: their descriptions' padding cleared (`VICTORY_VIEWS_PADDING`, on; 2026-11-28); built and unit-tested, not run in the title

**The growth (measured).** Shapes kept after one film: 695,735 (`bh-s6`), 850,982 (`bh-s5t`), 625,042
(`bh-v1`, where only the on half of the film names the moved reservation's views by a shape: 203
new shapes a frame of 6,309 placed views, one in 31). A record numbers a shape in 22 bits:
4,194,304 shapes, 65,536 a shard. Five to six films of one session fill that, and past it a view of
a new shape is a table entry again (its shard's lock taken alone, the entry never freed: the form
10.25 took off the title's threads). A shape is 116 bytes and 13 of index: 80 to 110 MB a film.

**What makes them differ (10.27's list), and what those words are.** Read in the kit's header
(`Microsoft GDK\261000\xbox\include\gen9\d3d12_xs.h`; the title's two methods are
`CreatePlacedRawShaderResourceViewX` and `CreatePlacedRawUnorderedAccessViewX`, lines 22436 and
22442, `(D3D12_RESOURCE_DESC*, D3D12XBOX_..._VIEW_DESC*, handle)`):

| description | words | no field lies in | measured in `bh-v1` (distinct values among new shapes) |
|---|---|---|---|
| `D3D12_RESOURCE_DESC` (line 15028), 56 bytes | 14 | 1 (behind `Dimension`, before `Alignment` on 8 bytes), 13 (behind `Flags`) | word 1: 64 or more (`0x0 0x7ffb 0xffffffff 0x1 0x9 0xa4 ..`); word 13: 64 or more |
| `D3D12XBOX_SHADER_RESOURCE_VIEW_DESC` (16037), 64 bytes | 16 | 3 (behind `Shader4ComponentMapping`, before the union on 8 bytes); 9 (the union's sixth word) for every member but `D3D12_TEX2D_ARRAY_SRV` | word 3: 64 or more (`0x0 0xa4 0x4e87c827 ..`); word 9: 64 or more (`0x0 0x7ffb 0x9 0x52f1d52c ..`) |
| `D3D12XBOX_UNORDERED_ACCESS_VIEW_DESC` (16391), 64 bytes | 16 | 9 (`D3D12_BUFFER_UAV`, the longest member, ends at 28 of the union's 32 bytes), 15 (behind `MemoryType`) | word 15: 9 values (`0x0 0x3 0xfffffffc 0x9 0x10001 0x7ffb`; for a view that is read the same word is `TexturePerfModulation`) |

`ResourceLocation` lies at words 10 and 11 in both, which is where our code has always read the
address. So the title builds the descriptions on its stack and leaves the padding as the stack
had it (`0x7ffb` is the high half of a host pointer: our own calls leave those on the title's
stacks), and each such value made a shape of its own (derived from the layouts and the values;
how many of the 625,042 shapes differ in padding alone is not counted by that run).

**The form.** `tidy_placed` clears those words where the device's two methods take the
descriptions, before the record is made, so everything behind sees one view where the title
passed the same fields: the record's words, the shape, the second filler's notes, the host
slots. No word a field lies in is touched; a view dimension the union has no member for keeps
word 9. `VICTORY_VIEWS_PADDING=0` leaves the words as the title passed them (it alternates under
`VICTORY_AB`).

**What it does not bound by itself.** Words fields lie in vary too: the resource's word 4
(`Width`: 64 or more values), the view's words 4, 6 and 7 (a buffer view's `FirstElement`,
`NumElements` and `StructureByteStride`; a texture view's mips, slice and clamp), each 64 or
more. Textures' shapes are as many as the title has kinds of textures and views of them; a
buffer's shape holds its size and the view's range, and whether those go on growing through a
film is not known. The line says it from the next run on (`VICTORY_VIEWS_SHAPES=1`): placed views
made with padding that was not zero a frame, the new shapes by kind (textures and buffers, read
and written), and how many of the buffers' shapes are distinct without the buffer's size and the
view's first element and count. If the buffers' shapes still grow by the film, the next step is
theirs alone: the view's first element folded into the address the record names (the record
then names where the view begins, and the host copy is found by the range that holds it), which
is host-side work in `descriptor/host.rs` and not built.

**Tests.** Measured 2026-11-28, diag profile, `--features diagnostics`: 754 unit tests pass, 0 fail
(48 ignored). New: `padding_of_a_placed_view_is_no_part_of_it` (the words cleared for a buffer's
view, a 2D texture's, a cube array's, a 2D array's, a dimension the union has no member for and an
unordered access view; nothing changed when not asked to clear; through the device's method two
views that differ in padding alone have one record and one shape, and a view that differs in a
field has another). `views_at_new_addresses_add_no_entries` passes descriptions whose padding is
zero now (what a record gives back). The device test
`a_table_bound_by_its_run_is_the_table_made_from_its_records` ran whole. The check without
diagnostics passes (no warning in the files touched).

**Not covered.** No title run: how many placed views a frame come with padding that is not zero,
how many shapes a film leaves with it cleared, and that the picture is the same (two views that
differed in padding alone are one host slot's view now) are for the next run to say.

### 10.29 Check run `bh-l1` (2026-11-28): the fill written down, at the bind and ahead; the padding cleared; the render thread and our list threads; a hand-over

Granted by the orchestrating agent: the build of `c230f8010` staged at `bench\bindholders-exe\victory.exe`
(sha256 begins `ad902f3fb1ac37f97584b3ee`; the binary of before kept beside it as
`victory-sha-b6bfd7201aab.exe`), one warm step `--again` directly before (3,268 pipelines made
again, all in the library, 0 not saved), cache `cache-own`; `bh-m1`'s settings (run 24's redirect
settings, `VICTORY_OWN_RESOURCES=1`, binding by holder on for the whole film with all parts, the
check with `VICTORY_TABLE_READS=1`, the dense capture set), `VICTORY_AB=8,VICTORY_BIND_LATE,VICTORY_BIND_AHEAD`,
`VICTORY_VIEWS_SHAPES=1`, the padding cleared for the whole film, timelines at 200, 208, 216 and
224 s. Result folder `bench\20261128-164921-bh-l1`, log beside the binary `bh-l1.txt`, timelines
`tl-bh-l1`, frames `frames-bh-l1`. Measured in that run unless said. A check run: its times are a
direction, not a size.

**Gates.** Driver background threads: median 0.0, most 1.0 ms CPU a frame over the summary's 46
samples; in the log 17,387 ms since the start at the last line before the world and 17,918 at the
end: 531 ms in the film, 391 of them in the world's first two lines (4 and 2 ms a frame, 21:50:26
and 21:50:31), every later line 0 or 1. `slow_loads` 2 (224 ms) when all pipelines were made.
Library loaded mapped. No device removal. Draws dropped "being made": one frame line before the
world (122); in the world 0 until 21:55:46, then 2 a frame in the last three frame lines (28 draws
since the start), which are phases 47 and 48, the last two. The known missing content of this
switch set is there: phases 27 to 31 (world seconds about 155 to 187) have 1,326 to 2,991 draws a
frame. Four frames looked at (`frame-2354`, `frame-3610` in a late phase, `frame-3826` in a phase
with both at the start of that stretch, `frame-5122`): the film whole with the tone bands of this
cache; nothing else seen (a look at four frames, not a count of one-frame faults).

**The check: 0 differences in every combination.** Over all 296 lines of the film: stale records
0; differ 0 outside, 0 own, 0 default, 0 bytes; of the noted slots compared at the fills' hooks, 0
not the note; 0 tables without a run for a side-store difference. Compared per frame (medians of
the lines wholly inside one phase): 57,846 slots with neither switch, 61,714 late, 61,111 ahead
alone, 65,099 late and ahead; 544,000 to 614,000 slots a frame compared at binds; 3,600 to 3,700
noted slots at the fills' hooks. Of the fills written down: 0 made twice at once, 0 not put at
the table, 0 not handed ahead for a full queue, 0 slots marked again. The round trip of the
views' naming: 660,932 checked, 0 named no view, 0 named another view.

**Per combination** (film phases 8 to 48; lines wholly inside one phase; per frame, medians).

| | neither (the fill at the hook) | late (the run made at the bind) | ahead alone (the fill at the hook) | late and ahead |
|---|---|---|---|---|
| phases, frames | 11, 1,153 | 10, 983 | 10, 1,113 | 10, 986 |
| frame, median of the phases' medians | 60.3 ms | 69.8 | 66.2 | 65.2 |
| against the hook phases nearest before and after | | 1.048, 2 of 10 lower | | 1.011, 3 of 10 lower |
| the fill on the title's threads, summed | 57.4 ms, 9.44 us a fill | 33.3 ms, 5.10 us | 57.9 ms, 9.40 us | 32.3 ms, 5.35 us |
| on each of the five workers (busiest first) | 13.0, 11.8, 11.2, 10.6, 9.8 | 7.4, 6.8, 6.5, 6.1, 5.5 | 12.6, 12.2, 11.4, 11.0, 10.3 | 7.2, 6.8, 6.2, 5.8, 5.7 |
| on the render thread | 0.63 | 0.67 | 0.71 | 0.60 |
| of it the fills written down | | 26.0 ms in 6,492 (4.09 us) | | 26.9 ms in 5,999 (4.58 us) |
| runs made of fills written down | | 5,848 in 30.5 ms (5.39 us), all asked for by a bind | | 6,010 in 41.5 ms (7.16 us): 5,879 by the two threads ahead in 41.3 ms, 83 asked for by a bind first |
| the list threads in the run binds, summed | 142.2 ms | 172.1 | 150.5 | 142.3 |

- **The form does what it was built for, and less than the bench said.** The fill on the title's
  threads falls from 57 to 32 or 33 ms a frame summed, about 5 ms on each worker. A fill written
  down costs 4.1 to 4.6 us on the title's thread here, not the 0.9 us derived in 10.26 (383 ns in
  the bench plus the naming loop). What the difference is made of is not measured apart; read in
  the code and seen in the timeline: under the check the naming loop takes one mutex for every own
  holder it names (`own_record_seen`'s table: the waits at `fill_now < tablefill::filled`, 0.7 to
  3.9 ms a frame in the windows), and the written fill waits at a lock in `write_down` (the
  table's stripe of the runs' map or the thread's queue: 1.9 to 2.2 ms a frame). So 4.1 to 4.6 us
  is the check run's figure and an upper bound for a run without the check; the lower one is the
  bench's.
- **The frame does not follow.** Late at the bind: 1.048 of the hook phases around it, 2 of 10
  lower (the making, 30.5 ms a frame, lands on the list threads: their run binds go from 142 to
  172 ms summed). Late and ahead: 1.011, 3 of 10 lower (the list threads are back at 142 ms, the
  making is 41 ms a frame on two threads of ours). In this run binding by holder is on with the
  check, which costs the list threads more than it saves them; a timing run without the check
  would say whether late and ahead gains anything, and the chain says the most it can gain: the
  fill at the hook is on the present's chain for 2.0 ms a frame at 216 s here, 6.3 and 1.7 ms in
  `bh-m1`.
- The runs made ahead wait too: in the window with both on (224 s), 7.4 of their 20.2 ms a frame
  (spans of 5 us or more) are waits, 6.7 of them at `shown_of < run_of < built`; the two threads
  ahead carry 11.4 and 8.1 ms a frame of those spans.

**The timeline windows.** They begin where an A/B phase ends, and two of them ran into a stall and
across the switch: window 200 s is 8 frames of 203 ms (the switch to late 0.64 s into it), window
208 s is 8 frames of 160 ms (late for its first 1.1 s, then the switch back to the hook). Clean:
216 s (ahead alone, so the fill at the hook; 62.8 ms a frame) and 224 s (late and ahead; 57.4 ms,
of which 34.8 ms on the chain is a streaming request, as at 224 s in `bh-v1`).

| the present's chain, ms a frame | 216 s, the fill at the hook | 224 s, late and ahead |
|---|---|---|
| a long list call + recording inside our list calls (our four list threads) | 18.61 + 12.74 | 1.71 + 0.2 |
| the render thread outside our spans | 10.86 | 1.56 |
| the fill (bind holders) | 2.04 | 0.28 |
| streaming: a request | | 34.78 |
| workers outside our spans | 6.3 | 4.1 |

- In window 208 s the chain holds 21.7 ms a frame of the fill: **one fill of a table of the second
  filler, at the hook, took 167.3 ms** (thread 20436, from 896 ms into the window; inside it one
  wait of 0.25 ms at `host::retire_resource < shown_of < run_of`, nothing else recorded), and the
  frame it lies in is 179 ms. The second filler's tables stay at the hook in the late form. What
  the 167 ms are is not known (no wait in anything wrapped: the thread running in the making of
  what a slot shows, or standing without a processor). Open, and the largest single thing this
  run shows about the hook.
- The first fills at the hook after a switch back from late take long once (35.6, 16.6 and 13.8
  ms on three threads at the switch in window 208 s): the alternation's own cost, in the phases
  after a late one.

**The render thread (asked: thread 20832 of `bh-v1`).** It is the thread of `title+0x23cefe0`, not
one of the five workers. Read in the decompilation's index (function bounds and callers): its
waits' stacks are `+0x43c3d5d` (in `+0x43c38a0`, 2,191 bytes, whose one caller is `+0x23cf4c0`) <
`+0x23cf4f2` (in `+0x23cf4c0`, one caller `+0x23cf210`) < `+0x23cf2d3` (in `+0x23cf210`, one caller
`+0x23cefe0`, itself called by `+0x23cefb0` alone); the workers wait at `+0x43c421e`, in their
function `+0x43c4140`, called from the thread start `+0x2215ea0`. It is the one thread that polls
with `Sleep` from `+0x4fb0c27` (in `+0x4fb0ad0` < `+0x4fb0a90` < `+0x4fb0a50`: the fence wait of
`fencewait.md`). The timeline names every thread of the title by the common start
`victory-image-..+0x2215ea1`; the stacks tell them apart. In `bh-l1` it is thread 12176. Per frame:

| window | frame | waits for its workers' jobs (in `+0x43c38a0`) | waits at `+0x569f0` from `+0x23cf4c0` | Sleep poll: calls, ms from first to last, of it slept | runs otherwise | on the present's chain |
|---|---|---|---|---|---|---|
| `bh-v1` 200 s | 53.8 | 24.3 ms in 5.6 | 4.5 | 303, 11.2, 5.0 | 13.7 | 8.4 |
| `bh-v1` 208 s | 51.9 | 19.7 in 5.1 | 3.8 | 179, 7.3, 2.4 | 20.9 | 14.0 |
| `bh-v1` 216 s | 49.4 | 20.3 in 6.0 | 3.8 | 113, 4.7, 1.8 | 20.5 | 13.4 |
| `bh-v1` 224 s | 40.7 | 17.4 in 3.5 | 1.2 | 243, 15.5, 12.0 | 6.6 | 2.9 |
| `bh-l1` 216 s | 62.8 | 22.6 in 4.8 | 3.9 | 235, 9.6, 3.9 | 26.5 | 10.9 |
| `bh-l1` 224 s | 57.4 | 20.6 in 3.8 | 1.3 | 431, 24.2, 20.6 | 10.3 | 1.6 |

So it hands jobs to the five workers 4 to 6 times a frame and waits 17 to 24 ms a frame for them,
polls the fence, and runs 7 to 27 ms a frame of its own (title code outside our spans; the poll's
time between two `Sleep`s is 3 to 6 ms of the stretches). What it runs in those ms the timeline
does not say (its sampler follows the presenting thread only).

**"Recording inside our list calls, plus a long list call" (asked: 16.08 ms at 208 s in `bh-v1`).**
It is not on a thread of the title's: with `VICTORY_THIN=1` the title's threads write list calls
down and our four list threads run them, and the chain's two rows are those threads.

| | each list thread runs list calls, of the frame | calls a frame (four threads) | calls of 50 us or more: a frame, summed | the longest call |
|---|---|---|---|---|
| `bh-v1` 208 s (binding by holder not set) | 39.0 to 43.7 ms of 51.9 | 26,853 | 465, 65.0 ms | 12.4 ms |
| `bh-v1` 200 s | 41.4 to 45.3 of 53.8 | 22,329 | 500, 85.9 ms | 10.0 ms |
| `bh-l1` 216 s (binding by holder with the check) | 58.9 to 60.1 of 62.8 | 24,901 | 1,000, 133.0 ms | 8.1 ms |
| `bh-l1` 224 s (the same; the frames with the streaming request) | 41.8 to 44.0 of 57.4 | 9,891 | 501, 134.3 ms | 36.5 ms |

At 224 s in `bh-l1` each of the four list threads has one call of 26.4 to 36.5 ms in the window,
where the chain holds 34.8 ms a frame of "streaming: a request"; what those calls wait for or run
is not read (no run needed: the window's file has it).

By method at 208 s in `bh-v1` (calls of 50 us or more, summed over the threads): `list::execute_indirect`
43.3 ms a frame in 355 calls, calls with no frame of their own under `Recording::run` 19.6 ms in
100, `list::reset` 2.0 ms in 9. Of the 65 ms, 6.9 are waits (at the host heap's locks from
`draw::State::bind` and `tables`: `texture_slot_since`, `texture_slot_tabled`, `queue_texture`,
`view_at`, `mirror`), 3.0 the heap pass over textures; 64 calls in the 8 frames take over 1 ms.
**Our list threads are busy 75 to 84 % of the frame without binding by holder and 94 to 96 % with
it under the check, and the chain passes through them for 16 ms (`bh-v1`, 208 s) and 31 ms
(`bh-l1`, 216 s) a frame: with the render thread's own running, that is what the frame is made of
here.**

**The two locks under the device's copies (asked).** Measured in `bh-v1`'s four windows (who waited,
and who woke it):

- At `HostHeap::mirror < descriptor::mirror < copy_simple`: 2.0 to 9.9 ms a frame, 1.9 to 9.3 of it
  a title thread ended by another title thread. Read: it is the slot's lock (`Made::lock`, one of
  16,384 by the slot's index), held through all of `mirror`, also while `mirror` waits inside
  `note_buffer` for the heap's `textures` lock; the second filler's copiers (`+0x4fd2b50`,
  `+0x4fd2bf0`) write the same tables' slots from several workers. So a title thread stands behind
  another's wait.
- At `HostHeap::queue_texture`: 5.3 to 9.7 ms a frame over all threads; of it a title thread
  ended by a list thread 1.2 to 2.1, a title thread ended by another title thread 0.5 to 5.5 (the
  rest: list threads and the records', views' and aside threads waiting there themselves). Read:
  `textures` is one mutex for the whole heap around the queue of texture slots; every slot written
  takes it (title threads through `mirror`, list threads at every draw's `texture_slot_since`,
  `_done`, `_tabled`, the records' and views' threads), and the heap pass holds it while it walks
  the whole queue (`texture_slots_due`, with some 6,500 to 13,000 slots waiting).
- The form that would end them (not built): the queue's per-slot state in atomics a writer sets
  without a lock (as the slots' keys already are), each thread's newly written slots in a list of
  its own that the pass takes over once a frame, so nobody waits for the pass and the pass for
  nobody; and `mirror` letting go of the slot's lock before the queue step. Beyond that, the
  port's form for the copy itself: the title's thread writes the copy down (destination, source,
  count) and a thread of ours brings the host slots up to date.

**The padding cleared (10.28), in the title.** Shapes kept at the film's end: **43,649**, against
625,042 after half a film of them in `bh-v1` and 695,735 to 850,982 a film before. Per frame
(medians of the film's lines): 7,126 placed views, 6,830 of them made with padding that was not
zero, 6,998 answered by the thread's front (98 %; 80 % in `bh-v1`), 4.7 of a shape not seen before
(203 in `bh-v1`), 6.9 in the film's last quarter: still growing, some 100 a second through the
film (11,213 at the world's start, so a film adds about 32,000). By kind: 2,088 of textures read,
34,995 of buffers read, 6,566 of buffers written, 0 of textures written; **the buffers' shapes
without the buffer's size and the view's first element and count: 88**. So what still varies is
those three numbers of buffer views (as the count leaves them out: the resource's words 4 and 5,
and the view's words 4 to 7 read, 2 to 5 written), and a film fills a hundredth of the 4.19
million. A record that carried them would leave about 2,200 shapes; not built. Entries of the
table at the end: 9,529, 12 MB (10,965,096 and 4,326 MB in `bh-m1`).
Private bytes, median and most: 26,141 and 27,701 MB (`bh-m1`, the same settings but for the
alternated switches: 27,334 and 29,926); left to commit, median and least: 4,314 and 2,680 MB
(1,512 and 441).

**A correction to 10.27.** The device's copies come from the second filler's copiers `+0x4fd2b50`
and `+0x4fd2bf0` (functions of their own beside `+0x4fd29e0`, section 4), not from inside the
filler's own function.

**Hand-over of `fast/bindholders`** (head after this section; new frame-rate work goes to fresh agents).

| what | switch | state |
|---|---|---|
| the views table without a shared lock; placed views of the moved reservation named whole | `VICTORY_VIEWS_FRONT` (on; `0`: the form of before) | merged into `fast/combined` (`363e301ce`); run `bh-v1`: 0.947 of the off phases, 14 of 20 pairs lower; 0 new entries a frame |
| the write path's timeline spans; the round trip of the naming | diagnostics | merged with it |
| the padding of placed views' descriptions cleared | `VICTORY_VIEWS_PADDING` (on; `0`: left) | `c230f8010`, not merged; run `bh-l1` (whole film on): shapes 43,649, round trip 0 faults, no picture fault seen beyond the two known; no run with it alternated |
| binding by holder with its parts, answers, the check | `VICTORY_BIND_HOLDERS=1` and its part switches (off) | in `fast/combined` with the merge of `363e301ce`, every switch unset there; 0 differences in `bh-m1` and `bh-l1`; the fill costs the title's workers 57 ms a frame summed and saves the list threads 22 (`bh-s5t`) |
| the fill written down, the run made at the bind or ahead | `VICTORY_BIND_LATE`, `VICTORY_BIND_AHEAD`, `VICTORY_BIND_AHEAD_THREADS` (off) | `9ae3bb0b3`, in `fast/combined` with the same merge, unset there; check run `bh-l1`: 0 differences; no timing run; the frame did not follow in the check run |

Not in `fast/combined` (read with `git merge-base --is-ancestor` against its head `bcc2f8d2e`):
`2cadb19e9` (notes 10.27), `c230f8010` (the padding, with notes 10.28) and this section's commit.
A trial merge of `c230f8010` with `fast/combined` at `8f95ddb34` had no textual conflict (in
memory, not built; the trunk has moved since).

Open, by what the chain says matters for the frame: (1) our four list threads, 75 to 96 % busy,
16 to 31 ms of the chain (mostly `list::execute_indirect`); (2) the render thread's own running,
7 to 27 ms a frame, and its waits for the workers' jobs; (3) the one fill of a second filler's
table that took 167 ms at the hook; (4) the host heap's two locks under the device's copies and
the draws (the device's copies take 7.5 to 17.8 ms a frame of the title's threads in `bh-v1`,
most of it these waits; 6.9 ms of the list threads' long calls); (5) the buffers' shapes (bounded
in practice, not by construction); (6) what a view's write does in its spans of over 100 us with
the front on (3.1 ms a frame at 208 s in `bh-v1`); (7) a timing run of late and ahead without the
check, if the fill is still wanted off the title's threads; (8) the assumption of 10.25 that no
memory of the title lies in `[0xF0_0000_0000, 0x100_0000_0000)`.
