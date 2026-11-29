# Stage B: the two askers nobody had taken (`fast/pool0`, 2026-11-29)

Started from `fast/combined8` `5c59adcaf`. Marks: **read** (our code at that commit, file:line;
the title's image of build 1.0.2.1 by offset, from the Ghidra export under
`C:\Users\Liam\tools\ghidra-projects` and, for instruction bytes, the image file read in place),
**measured** (a named run's `run.log`, the line named), **derived** (from what), **assumed**.
Nothing of the image or the export is copied here; addresses only. Nothing here ran in a title
process.

Runs read: 8 `20261129-054523-combined8`, 8a `...-063326-combined8a`, 8b `...-072221-combined8b`,
8c `...-081152-combined8c` (all under `%LOCALAPPDATA%\DexNom Runtime\bench`).

## 0. The result

- **The submission's asking over the coherent region (pool 0) is not the vertex ring.** The
  ring of `title+0x5836440` is given back the moment it is made and lives in the graphics
  reservation (section 2, read). What the submission asks about there are mostly **host copies
  in card memory of buffers read through heap views**: 39.7 of the region's 53.8 refreshes a
  frame in run 8 (section 1, measured). Which buffers, by maker, no line of runs 8 to 8c says;
  the census built here does (section 4).
- **`memory.rs`'s asking over the write-combined heap is six pages a frame of memory nothing
  builds**: the by-address path holds 6 pages in one arena all film, its 13-28 reading dispatches
  a frame name them, and the builder's stages are dropped (section 3, measured). Whether those
  six pages lie in the title's ray-tracing structure block is not in any log; the census says it.
- **Built**: the census (`VICTORY_POOL0_CENSUS=1`, diagnostics) and the structure block off the
  watch (`VICTORY_STRUCTURE_MEMORY=1|check`), section 5. **Not built**: any form for pool 0's
  buffers (no rule is derivable yet, section 6), and announcements for the other structure
  takers (no global names their blocks).

## 1. Pool 0 in the logs (measured)

Means over the account lines after "the world began" (run 8 `run.log` line 17,267 on, 234
one-second lines; `rows.awk` in the session's scratch folder, not kept). Columns: refreshes,
MB asked, KB copied, ms; a frame.

| row (`x900000000-gfx-coherent.` copy kind . read) | refreshes | MB asked | KB copied |
|---|---|---|---|
| card-copy.heap-view | 39.75 | 0.521 | 222.7 |
| card-copy.table-view | 4.15 | 0.125 | 4.6 |
| window.heap-view | 2.95 | 2.639 | 58.7 |
| title-buffer.other | 2.92 | 0.000 | 0.0 |
| card-copy.root-view | 1.42 | 0.131 | 80.4 |
| window.index | 0.94 | 0.292 | 3.9 |
| window.table-view | 0.82 | 0.330 | 2.6 |
| card-copy.other | 0.46 | 0.001 | 0.8 |
| window.vertex | 0.37 | 0.275 | 5.6 |
| card-copy.vertex / .index | 0.05 / 0.02 | 0 | 0.1 |

- The `[watch]` row `none.other` (the submission's own asking): 2.53 askings for 0.083 MB of
  ranges, **21.5 kernel askings walking 34.0 MiB a frame**. The walk is 65 times what the
  refreshes ask for: the submission joins ranges closer than 8 MiB (`watch.rs` `AHEAD_GAP`), so
  one asking walks the gaps between pool-0 buffers too (derived from the proof's first-seen
  lines, e.g. 26 askings from `0x913f60000` of 401,024 KiB: 15 MiB each).
- `[send]` 20.8 ranges, 106 KB a frame up to card copies; `[land]` read-back 6.25, 191 KB (the
  56 small read-back buffers, `fast/cardua2`'s).
- **The four runs** (the asking census's last five-second lines before the close request, since
  the world, a frame; `askers.awk`, scratch): submission over pool 0 19.6 / 18.9 / 19.9 / 18.0
  askings, 33.8 / 22.6 / 24.2 / 26.6 MiB walked; refused 0 in all. (The brief's 20.4 and 35 MiB
  are the same run read at the close request; the difference is the last seconds.)
- **Buffers of the title's other allocator** (kinds 2 and 3 without unordered access, run 8's
  `card UA buffers a frame` lines, `asked_without_unordered_access_since_start`): 1,664 KB at the
  first line, 17,390 KB 40 s later (load), then 232 buffers at the world's start and 8,432
  buffers, 18,127 KB at the end: **about 8,200 buffers of about 90 bytes each made during the
  film** (17,401 to 18,127 KB for 1,497 to 8,432), about 1.6 a frame (derived). Their maker is
  not in the log.
- What no line can tell: the buffer behind each row (its maker), whether the 39.7 card-copy
  refreshes are a few buffers rewritten every frame or many written once, and which
  submissions would stop asking if pool 0 were taken.

## 2. The makers read in the image

- **The in-place creation `title+0xb69420`** (41 callers; read): `(object, count, stride, kind,
  initialiser, usage, memory flags)`, passing kind as the fourth argument to `+0x320090`, which
  keeps `kind & 3` in bits 0-1 of the object's `+0x10`. Constant kind 3 at two calls
  (`+0x5836440`, `+0xb69130`); kind as a variable at `+0x1add5f0` (usage `(kind != 3) * 8 + 2`:
  an index buffer, also shader-readable unless kind 3), `+0x5bb9320` (kind `x + 1`), `+0xf83e00`
  (kind `param_3 + 1`, usage 9: vertex and shader resource); the other calls pass 0 or 1, or pass
  through (`+0x11bf2e0`, `+0x1e09d50`). `+0x320090` is also called directly by `+0x19f48e0`
  (kind 2, usage 0, tag `0x2d`), `+0x164db0` (kind a variable), `+0x320020`, `+0x2496d00` and
  `+0x1e86440` (kind 1).
- **The vertex ring is not pool 0's (correction to `heapbufs.md` 11).** `+0x5836440` makes its
  0x20000-byte vertex buffer of kind 3 with an initialiser of zeros (no data). Its only caller
  `+0x1b4d9f0` then calls `+0x4fafdb0` on the object, which builds the release record (resource
  `+0x20`, card address `+0x38`, kind, processor memory `+0x18` if the object owns it) and calls
  `+0x4fafe10`: `+0x108660` (the resource) and `+0x1086b0` (the title's free) — the pool-0
  memory goes back at once. `+0x1b4d9f0` then sets the object's `+0x20` to `[title+0x75df108]`,
  `+0x38` to `[title+0x75df138]` and `+0x18` to 0. Those two globals are written by
  `+0x1e86440`: it reserves one range in five parts (protections `0x1004`, `0x1404`, `0x8404`,
  `0x2404`, `0x2004`), maps physical pages under them, places one buffer over parts 3 to 5
  (device method `+0x428`) and keeps its resource at `0x75df108` and part 3's start at `0x75df138`.
  So the ring is a view of **the graphics reservation's third part** (the emulator's moved
  reservation, `res-pool`; derived from the five parts in `ownbuf/account.rs` `REGION`), already
  owned by `ownbuf`. Who writes into it and where each context's slot (`+0x12300`, from the bit
  mask `[title+0x75ddb7c]`) lies in it: **not read** (not pool 0's, so not this task's).
- **`+0xb69130`** (from `+0xb69070`, made once behind `[title+0x9164fa0]`, two arrays of
  `+0x930910()` buffers kept at `[title+0x9164f68]` and `[title+0x9164f78]`): kind 3, stride 4,
  usage 1, memory flags 1, with an initialiser of 0x60 bytes (a description `+0xb69280` writes)
  for a buffer of `(first word + slots * 0xfc0) / 4` elements. The two arrays are read only at
  their making and teardown under those names (grep of the export); the readers go through
  another pointer: **later writes not read**.
- **Kind 2 for the ray-tracing builder** (`+0x2477fe0`, called from `+0x75480`): copies a
  template buffer, sets usage bit `0x100`, forces kind 2, creates with the caller's initialiser.
  Later writes **not read**.

## 3. `memory.rs`'s asking (read in the code, measured in the logs, read in the image)

- **Who asks (read)**: `Memory::possible` (`memory.rs`, a page not held yet: `watch::writes` only
  to know the page is watched title memory) and `Memory::bring` (pages held in arenas, once a
  frame each, from `ready` before a dispatch and from `look_again`'s sweep over `SWEEP` frames).
  Both tag `askcensus::Caller::Memory`.
- **What runs in the film (measured, runs 8 to 8c, the `title memory by address` lines)**: 6
  pages (0 MB) in 1 arena, 1 copy, all film; 13 to 28 dispatches a frame that read by address, 0
  that build; 0 pages without a copy, 0 turned down, 0 results back; 4 to 6 pages looked at a
  frame; 10.1 KB changed once at the start, then 0.0; 0 packed structures ever; the six pages
  came as "others" (a view that is not written) at the start. The builder's stages are dropped
  every frame: the `dropped .../frame without a host pipeline: a stage of the ray-tracing
  structure builder, which is off` lines average 211-239 a frame in 8a, 8b, 8c (47-49 lines).
  The asking census: `memory` over the heap 3.62 / 3.65 / 3.52 / 3.44 askings a frame, 0.3 MiB.
- **The structure memory in the image (read)**: `+0x75440(bytes, which)` takes `bytes` of the
  heap (`+0x221ad20`, 256-aligned) with `which = 1`, or of the sub-allocator `[title+0x8420808]`
  with `which = 0`. `+0x5b1a6e0(size)` makes that sub-allocator: when the size differs from
  `[title+0xa943970]` it gives the old block back, takes a new one with `+0x56abf90` (=
  `+0x75440(size, 1)`, trapping on none), stores it at `[title+0x75a47e8]` (instruction at
  `+0x5b1a723`), builds the allocator over it (`+0x5b1a7d0`), stores the size into
  `[title+0xa943970]` last (`+0x5b1a78e`). **The three `which = 0` calls, read**: `+0x75240`
  (and the same code inline in `+0x291a00`): a structure's compacted size from `+0x51aab0`, memory
  for it, the entry queued for a compaction on the card; the old memory freed two frames later.
  `+0x503b340`: memory of the size the prebuild query gave, then the builder `+0x75480`. None of
  the three writes into the memory; each keeps the pointer. **Derived**: no code of the title read
  so far writes the sub-allocator's block with the processor; its bytes are the card's (built,
  compacted). Not read: `+0x22c990` and `+0x5c0c3b0`'s blocks (from the heap with `which = 1`,
  no global keeps them), the file's block of `+0x248e070` (written by a file read, `ownheap.md`
  12.8).
- **Not known from any log**: whether the six pages lie in that block (the census says).

## 4. The census (`VICTORY_POOL0_CENSUS=1`, diagnostics builds, `crate::pool0`)

- **Refreshes** (`host.rs` `Batch::update`, beside `ownheap::left`): a refresh whose first page
  lies in a region declared graphics-coherent (`askcensus::class_at`) is booked to the row of the
  buffer behind it: `port_classes::way_at_processor` (creation's return place `<` the place
  above, usage, memory flags, initialiser, table) and its class, or `no buffer`; then the copy
  kind and the read that asked last (the account's `under`). Columns: refreshes, KiB asked, KiB
  copied, refreshes that copied nothing; up to 8 buffer starts named per row with their counts,
  the rest counted. Needs the buffer table (`VICTORY_PORT_CLASSES=1`, in the combined set);
  without it every row is `no buffer`.
- **Submissions** (port line, before `watch::ask_once` in `Host::submit`): `asking_submissions`
  (any range), `pool0_submissions` (one in pool 0), `pool0_only` (all there: those stop asking
  with pool 0 taken), `pool0_ranges`, `pool0_kib`. A range is classed by its first page.
- **`memory.rs`'s askings** (`possible` and `bring`): rows by asker, place (`structure block`,
  `partly the structure block`, or the account's region) and the buffer there: askings, KiB,
  pages held, pages written since taken, whether the kernel or its journal was asked.
- **Written** at the close request and at a normal end (`portline::line` with any `when` but the
  five-second one): `pool0 census (VICTORY_POOL0_CENSUS): the ray-tracing sub-allocator's block
  now block=.. known=..`, then `pool0 census refresh row: <key> | refreshes= kib_asked= kib_copied=
  copied_nothing= unused= | buffers=[start:count ..] other_buffers=`, and `pool0 census memory
  asking row: ...`. At most 256 rows a table, then one `rows_full` row.
- **Cost (derived)**: with the switch, one `declared::row` read lock and one table lock per
  refresh and per range of a submission's asking (about 50 refreshes in pool 0 and a few
  thousand ranges a frame), a `String` key per pool-0 refresh. Off: one flag load per seam.

## 5. Structure memory off the watch (`VICTORY_STRUCTURE_MEMORY`, off by default)

- **The rule, derived from section 3**: the sub-allocator's block is written by the card only, so
  an asking of `memory.rs` wholly inside it is answered "nothing written since taken".
- **`1`**: `bring` over pages wholly inside the block answers from no kernel (a fresh asking
  number, no page written): a page never taken is still taken whole; `possible` takes a committed
  page of the block as the title's without asking. Port line `struct_answers`, `struct_pages`.
- **`check`**: the kernel (or the journal) is asked as before and its answer is used (nothing
  changes in what is drawn); `1`'s answer for the same asking is compared with it page by page
  (`pool0::misses`): a page held and taken before, that the kernel's answer has written since,
  is a miss (`struct_misses`, on the port line's run rule `S`, the first 16 and powers of two
  named by page, offset in the block and the block). For `possible`, a committed page of the
  block the watch does not know is a miss.
- **The block**: read at every asking from `[title+0x75a47e8]` and `[title+0xa943970]` (size,
  start, size; a pair that changes in between reads as none), only if the 7 bytes at
  `+0x5b1a723` and `+0x5b1a78e` are the two stores read in this build and reach those globals
  (`pool0::stores_match`, tested), and only if plausible (`block_of`: 256-aligned, under 4 GiB,
  under 40 bits).
- **Tests** (`pool0::tests`): the three forms of the switch; the stores' check; the block's
  plausibility and `inside`; the misses' rule on planted answers; **a write planted in
  write-watched memory after a taking, asked of the kernel through `watch::writes`, is named a
  miss, and the same pages unwritten give none**; the port line counts a check's misses; the
  tables' bounds and lines.
- **What a run must show if it works** (with `check` and the census): the block line names a
  block (`known=true`, `block=0x..+0x..`); the census's `bring` and `possible` rows say
  `structure block` for the askings that matter; `struct_checks` above 0 and `struct_misses` 0
  over the film and since the start. Then with `1`: `struct_answers` about the `bring` rows' rate,
  `ask_memory` falling by as much (3.4-3.7 a frame in runs 8 to 8c), the by-address line
  unchanged (pages, 0.0 KB changed), the picture as before. **If the census puts the six pages
  outside the block, the switch removes nothing and this rule does not cover them**: their
  memory is then something else the walkers read, to be named from the row's buffer or region.

### 5.1 As built and tested (through the queue; outputs in the session's scratch folder, not kept)

- `fast/combined8`'s tip was still `5c59adcaf` before the tests: the merge was "already up to
  date".
- `test --locked --profile diag -p victory-gpu --features diagnostics`: 958 passed, 1 failed, 50
  ignored. The failure is `timeline::report::tests::real_waits_are_recorded_with_who_ended_them`
  (`timeline/report.rs:1232`: it records a real 20 ms lock wait and wants its waker named; it
  got none), in no file this branch changes; **alone it passed** (1 passed). All seven
  `pool0::tests` passed, among them the planted write against the kernel.
- `go test ./...` in `tools/bench/portline`: ok.
- `build --locked --release -p victory --features diagnostics --bins`: finished (warnings only
  in `texsites.rs`, `viewstore.rs`, `dstorage_lag.rs`, not this branch's).
- Not run: the other crates' suites and xtask (the integrator's matrix). The notes name only
  switches the Rust sources quote (`xtask` switches test).

## 6. What is not built, and why

- **Pool 0's buffers**: an announcement at our `memcpy` wrapper (`port_descriptors::copied`) in
  place of the watch needs, per maker, the reading that its bytes come only from the creation's
  initialiser or from one known writer. Read: the ring is not pool 0's; `+0xb69130`'s later
  writes are not found by the arrays' names; kind 2's later writes not read; the 8,200 small
  film buffers' maker unknown. The rows of the census name the makers by place; the reading
  follows them. No rule derived, nothing built.
- **The bind's range of the ring into an upload arena**: the ring lies in the reservation (owned
  by `ownbuf`), not in pool 0; not needed for this asker.
- **Announcements at the streaming's end for packed structures**: the film streams none in
  (0 packed structures in all four runs, measured), and the file's block of `+0x248e070` has no
  global; not built.

## 7. For the next combined run

- Add `VICTORY_POOL0_CENSUS=1` and `VICTORY_STRUCTURE_MEMORY=check` (both inert for the picture:
  the census counts, `check` uses the kernel's answer). Keep `VICTORY_PORT_CLASSES=1` (the
  census's buffer names need its table).
- Read at the close request: the block line; the refresh rows (busiest first) for the makers of
  the card-copy heap-view refreshes; `pool0_only` against `pool0_submissions` and
  `asking_submissions`; the memory-asking rows' place; `struct_checks`, `struct_misses`.

## 8. Concerns about the code and notes read

- `heapbufs.md` 11 reads the 0x20000-byte ring as pool 0's "from its shape"; the image says its
  memory is freed at once and the object points into the reservation (section 2).
- `heapbufs.md` 2's list of kind-2/3 makers misses `+0x19f48e0` (kind 2 directly through
  `+0x320090`) and the variable kinds of `+0x1add5f0`, `+0x5bb9320`, `+0xf83e00`, `+0x164db0`; it
  says so for variables, but the direct callers of `+0x320090` are not mentioned.
- The submission joins ranges across 8 MiB gaps (`AHEAD_GAP`): in pool 0 that walks 34 MiB a
  frame for 0.5 MB of refreshed ranges. Correct (a walk is cheap next to a call), but
  `walk_gfx_coherent` then measures the gaps, not the buffers.
- `memory.rs` `possible` asks the write watch, which resets the kernel's bits, only to learn that
  a page is watched; the bits it clears are noted in the journal, so no one loses them, but the
  asking is a kernel call per new page for a yes/no.
- `memory.rs` `bring` is tagged `Caller::Memory` but runs inside a list's recording or a
  submission; if a submission's asking stands, `watch::writes` answers from the journal and the
  census counts that as asked (`kernel_asked=1`). The asking census's `memory` row counts only
  kernel calls; the two differ by design.
- `VICTORY_MEMORY_ANNOUNCED=check` compares only askings wholly inside announced memory
  (`watch.rs` `kernel_written`, mode 2, `overlap` with `whole`): a joined asking crossing into
  other memory is sent to the kernel, refused, and halved, so `=1`'s answer for joined askings is
  never compared — the integrator's reading in `plan.md` (run 8c) agrees with the code.
- `pool0::structure_block` reads two globals the title writes on another thread without a lock;
  the size-start-size read narrows but does not close the window in which the title has given
  the old block back and not yet stored the new pointer (section 3: the free comes first). With
  `=1` an asking in that window would be answered from a block that is no longer one. The title
  changes the block only when the structures' size changes; `check` would name what follows.
- The run-8 census figures in the brief (20.4, 3.77 over 3,573 frames) and mine (19.6, 3.62 over
  3,588) differ by where the line is read; both single runs.
