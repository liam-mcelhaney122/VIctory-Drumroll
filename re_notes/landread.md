# Landed only where the title's code reads (`fast/landread`, 2026-11-28 night)

Marks: **read** (code at `fast/combined` `5da77eb12` unless named, file:line), **measured** (named
file), **derived**, **assumed**. Nothing here was run in the title; the switch is untested there.

## 1. The landing path as read

- The relay thread (`host.rs` `relay_worker`, `Host::relay_land`) takes, in line order, every flight
  the card has run and what follows it (bottom-of-pipe writes `Late::Write`, the title's fence
  signals `Late::Signal`). For the whole batch it (1) fetches, once per byte, the pieces the card's
  compare flagged in the declared ranges of copies in the card's memory (`relay_card_back`: one
  list on the copy queue with `VICTORY_RELAY_COPY=1`, waited for) and merges them into title memory
  and the copy's processor side (`Shadow::land_card` -> `land::piece` -> `safecopy::merge`: where the
  fetched bytes differ from the processor side they are a shader's and go into both); (2) merges
  copies in the PC's memory (`relay_hand_back`, `Shadow::land_back`); (3) closes the flights'
  declared ranges (`copy_back_done`); then (4) for each item in order: list read-backs
  (`read_backs`: texture read-backs and buffer read-backs of read-back heaps), `card_done`, the
  bottom-of-pipe writes, and the fence signals. **So every fence of a batch is set after every
  landing of the batch, its own flight's and every later flight's in the batch** (read,
  host.rs `relay_land`).
- What is declared: `card_before` (host.rs, ~5381) joins each copy's declared shader-write ranges,
  cuts card-only interiors (`cardonly::to_fetch`) and makes `CardRange`s for the compare.
- Run 4 (**measured**, `run.log` 02:07:00-02:07:03, three one-second lines): the relay was 9.7-21.9 ms
  a frame landing; of it the fetch wait 2.1-2.6 ms, merging fetched pieces 1.4-3.0 ms, opening or
  noting guards 0.4-0.8 ms, gather 0.3-0.4 ms, ranges done 0.2-0.3 ms, read-backs 0.1-0.2 ms, and
  "the rest" 1.3-6.3 ms, which is after the title was told (`FINISHED`, `bury`,
  `texwait::kick_flips`, `log_messages`) and is not landing. About 3 ms a frame are in none of
  the line's items (derived: the total less their sum).
- Classes (`port_classes.rs`): the loader's `CLASS_SITES` is empty (read,
  `victory-loader/src/buffer_sites.rs:619`); card-only rows come from the buffer port's
  shaders-only places (`apps/victory/src/run.rs:317`). **Read back is set only by the title's own
  lock** of a buffer with unordered access (`port_classes::locked`), dynamic by a lock of one
  without. "Unknown" is everything else with an object. The table is keyed by the **card's**
  address (the title's translation words `title+0x9e1dac0`); `class_at` is asked with the
  processor's address by the account (`ownbuf/account.rs:192`) and by the read census
  (`readsites.rs` `landing`), untranslated, and for a landing's first byte only.
- `victory.exe+0x906abb` in run 4's binary (`bench\rootlayout-exe\victory-3cbacc9b6.pdb`; the exe
  itself was replaced by combined5's staging at 21:34): module 117's `S_LPROC32`
  `victory_gpu::port_descriptors::copied` at RVA 0x906aa0 (code size 511), +0x1b (read with
  `llvm-pdbutil dump --section-contribs` / `--symbols --modi=117`). `copied` is the wrapper the
  layer puts in place of the title's imported `memcpy` and `memmove` (`port_descriptors::import`,
  under `VICTORY_PORT_DESCRIPTORS`, on in run 4): **the read is the title's own memcpy**, not a
  copy of the layer's. So the heap's 168 KB of read-back landings are read by the title
  (derived; which title function calls memcpy there is not named: the census notes the faulting
  instruction, not the caller beyond one frame).

## 2. What is built

Switch `VICTORY_LAND_READ_ONLY` (`crate::landread`), off by default, read once: `1`, `check`,
`trip`. The module's head says the whole model; in short:

- **Rule** (`port_classes::unread_runs`): a run of a declared shader write is left on the card when
  it lies in a buffer object that the title never locked, nor any buffer made the same way (its
  way of making, `Made`), that is not classed read back or dynamic, and whose way of making the
  read census never saw read (`Kind::reads`); translated to the card's address. Memory outside
  every object is landed (nothing says who reads it). Copies in the PC's memory are landed as
  before.
- **Only when the copy is alone** over that memory (`Shadow::alone_over`: a card copy, not a
  window, not in place, not card-only already, no other host copy at its address or at another
  view of its pages, no texture read from it).
- **What it does to later refreshes, and the cure**: title memory and the processor side keep their
  older bytes; refreshes in copy mode (run 4's: `VICTORY_SEND_CHANGED`, `VICTORY_WRITTEN_COMPARE`
  off) mark whole refreshed ranges to go up, which would put those older bytes over the card's.
  So the left ranges are cut from what goes up (`card_take` -> `landread::cut_sends`), after a
  compare of title memory with the snapshot taken when the range was left (from the processor
  side): a difference is a write of the title's, and the range is **brought back** first.
- **Bringing back** (`bring_back`): the copy's bytes are read from the card
  (`Host::card_only_fetch`, behind what is on the queue), and title memory and the processor side
  get the title's dwords where title memory differs from the snapshot, the card's elsewhere; the
  title's dwords are sent up again; the range is never left again in the run. Causes: a title
  write found; the title's lock (`port_classes::locked`); another host copy of the memory given
  to a list (`Shadow::refresh`, next to `cardonly::asked`); the title buffer released
  (`shadow::unregister`); a title buffer copy done on the processor reading it (`run_deferred`);
  a texture read from it; a second view mapped or its mapping changed (`watch.rs`).
- **Snapshots** take what an earlier flight lands (flights declared before the range was left
  still land it: not a title write).
- **The fence**: with `1` or `trip`, `relay_land` tells the bottom-of-pipe writes and fence
  signals of the leading flights of a batch that land nothing (`lands_nothing`: no card range to
  fetch, no PC-memory copy's declared write, no texture or buffer read-back) before the batch's
  landing. A flight with something to land still waits for the batch, as before (per-flight
  fetches were not built: one fetch per batch is kept).
- **check**: everything lands as before; landings the rule would leave out (by class only, the
  copy's aloneness is not asked) mark their pages in the read census (`readsites.rs`, bit 0x80 of
  the page's landed byte); a title instruction's first read or write of such a page in a frame is
  counted and named (`landread::hit`, lock-free). Needs `VICTORY_READ_SITES` over the memory.
- **trip**: as `1`, the left pages marked; hits are named, and at the frame's end the buffer is
  brought back and never left again. The read that tripped saw the older bytes.
- **Counter line** (every frame-rate line, `landread::log`): bytes landed into buffers no title code
  is known to read; left on the card by class; not left (not the only copy, no room, brought back
  before); sends cut; bring-backs by cause, bytes, ms, failures; fences told before their batch's
  landing; census hits (reads, writes) by instruction. The relay's existing lines give the
  landing time and the fences behind landings.

## 3. What is not done, and limits

- With `1` the "bytes landed that no title code reads" figure is not zero by construction: copies
  that are not alone (windows, aliases) still land; the line says how much and why.
- A read by the title's processor with no lock of a buffer of an unread way of making sees older
  bytes. Only `check`/`trip` find it, and only in the read census' ranges and only at a page's
  first touch in a frame.
- A title write of the very value the snapshot held is not seen as a write (it is lost under the
  card's bytes at a bring-back). A write between the refresh and the snapshot of the first
  leave-out can be lost the same way (derived from the order in `card_before`).
- Bring-backs fetch synchronously on the thread that asks (a title thread at its lock, the
  submitting thread in `card_take`), behind what is on the queue.

## 4. With `VICTORY_CARD_UA` and `fast/ownheap` (read: `cardua.rs` head, `fast/ownheap` `re_notes/ownheap.md` 4, 9, 10)

- Both use the same signal: a way of making (`Made`) the title never locked is one it does not
  read. `cardua` acts at the allocation: the buffer's memory is card memory the processor maps,
  so nothing is landed and a misjudged read is still right (slow). This stage acts on buffers
  already in title memory: what `cardua` does not take (made before it, bigger than its 1 MiB,
  pool full, none of its three rules met, not made by `title+0x6dc20`). A pool buffer's copy is
  a copy in place, which `Shadow::alone_over` refuses, so the two never act on one buffer.
- Must stay landed (both refuse): buffers of a locked way (the heap's read-back family read
  through memcpy, the coherent region's 56), dynamic ones, memory with no buffer object.
- Can live on the card: unordered-access buffers of never-locked ways; better through `cardua`
  (no copy, reads correct), else with their landings left out here (reads would see older bytes;
  a later lock brings them back).

## 5. The port-conditions line (`fast/portline`, merged)

Three figures added after `landed_unknown`: `landed_unread` (bytes landed into buffers the rule
finds unread; counted with the switch off too), `left_on_card`, `brought_back`. The reader's B3
counts `landed_unread` towards "not zero" when the log has it. What stays "not known" is
`landed_unknown` and `landed_dynamic` as that line classes them (first byte, untranslated
address): with this stage, never-locked buffers in them are either left on the card or counted
in `landed_unread`; the rest is memory with no buffer object and buffers of locked ways, which
this stage lands and takes as read.

## 6. Tests (run 2026-11-28 night on `1cacb7221` = this branch with `fast/combined` `883569bea`)

`cargo_slot.py test --profile diag --features diagnostics`: victory-gpu 888 passed, 0 failed;
victory-loader 105 (+2, +1); victory-hle 196 (+1, +1); `check -p victory-gpu` without
diagnostics clean; `go test` of `tools/bench/portline` ok. On the earlier merge (`28be16bbb`)
`timeline::report::tests::real_waits_are_recorded_with_who_ended_them` failed once in the suite
and passed alone on `1cacb7221` (and in the suite there).

## 7. The proposed runs (not made)

On top of `combined5-env.txt` (or whatever the next combined set is):
1. Timing: `VICTORY_LAND_READ_ONLY=1`. Read: the `landed only where read` line (left by class,
   not alone, sends cut, bring-backs by cause and their ms, fences told early); the port line's
   B3 figures; the relay's landing time and "fences set by the relay ... behind flights with
   something to land"; device not removed; the film whole at 155-190 s; the picture where
   read-back feeds it (what the 56 buffers feed is not named here; the frames to compare are
   the full captures of the existing set).
2. Check: `VICTORY_LAND_READ_ONLY=check` with the census of run 4
   (`VICTORY_READ_SITES=0x948a00000+0x4fd00000`, `VICTORY_READ_SITES_CENSUS=1`): census hits on
   marked pages must be 0 reads; any instruction named is a buffer the rule gets wrong.
3. Trip, only if 2 names something: `VICTORY_LAND_READ_ONLY=trip` with the same census.

## 8. Run 7's check, read (2026-11-29; `20261129-030510-combined7\run.log`, read-only)

Run 7 carried `VICTORY_LAND_READ_ONLY=check` with the census over the heap. My line said 0.31-0.50
reads and 0.15-0.21 writes a frame on marked pages, from `title+0x501eb50` x8 and `0x7ffbe50caf42`
x17 (its per-instruction list did not tell reads from writes: my fault).

- **`0x7ffbe50caf42` is `VCRUNTIME140.dll+0x1af42`** (**read** in the log: `r10=0x7ffbe50b0000` in
  the census' register dumps, and the census names `VCRUNTIME140.dll+0x1af3e` / `+0x1af42 read`
  with the same register values). It is the C runtime's `memcpy` the title's import is pointed
  at through our wrapper: the census' stacks read `VCRUNTIME140.dll+0x1af42 < victory.exe+0x3ce0bb
  < title+0x82c84f < title+0xcef950 < title+0x43c4591`, copying `0x1908` bytes (`r8`) from the
  heap (`rdx`/`rsi`) into the general heap (`rdi`, `0x915a84000`). `title+0x82c84f` is the
  read-back family's reader the inventory named (`readers.md` 4). These are **loads**, by the
  fault. The census books them under "the layer's own code" because the frame above the faulting
  instruction is `victory.exe` (`port_descriptors::copied`, the wrapper): that is the wrong
  owner, and it is why the way's `reads` stayed 0. The census' whose-bytes line for this
  site: pages whose landings were classed read-back 0.30 a frame and **unknown 0.60 a frame**
  (first byte of the landing, untranslated address: not exact).
- **`title+0x501eb50` is a store** (all 12 full records: `wrote`, the address in `rdi`). It lies
  in `FUN_14501ea20` (588 bytes, reached through the thunk `+0x164470`; read in the decompiled
  export): a per-frame reset of 128 records of 0x5c0 bytes in a buffer obtained through
  `thunk_FUN_145121550(DAT_14ab1a5b8)`, the title's rotating lock (`port_locks.rs:6-7`: it goes
  through `+0x5121690`, which `port_locks` hooks): ids, `0xffffffff`, floats 1.0, and a zeroed
  0x400 per record. The census's "reads" from it are not reads.
- **Why pages of locked buffers were marked** (derived from my code): `readsites::landing` marked
  every page of a landing span when any byte of it was unread, and pages are shared at 4 KiB. A
  buffer the title locks every frame is excluded by `unread_runs` (its way has locks), so its
  marks came from neighbours in the same span or page.

What this means for the rule: the stores are not reads (no change to the rule). The memcpy
loads are reads of shader-written bytes: of the read-back class (excluded by the rule; marked
through neighbours) and, by the census' own whose-bytes figure, of unknown-class bytes too. That
the rule let some through is probable: the reads go through `memcpy` with no lock seen for those
buffers, and the census never counted them for the way (it booked them as the layer's). Which
of `unread_runs`' conditions let them through cannot be read from run 7: the old report did not
keep the touched byte's buffer.

## 9. The revision (`fast/landread`)

- Marks only the pages of the unread runs of a landing (`would_leave` returns the runs).
- Each census hit on a marked page is kept (a ring of 256, lock-free in the handler): address,
  instruction, the fault's access, the instruction's first bytes, the word at the stack pointer.
  At the report it is judged by the byte touched: inside a buffer the rule finds unread, or not
  (a page shared with another buffer), with the buffer's class, card address and way of making.
  The instruction is decoded (`access_of`: load, store, both, no memory operand, unknown; moves,
  string moves, ALU forms, SSE and VEX moves; tested). Lines: totals since the start
  (`loads_inside_unread` is what must be 0 for `=1`), and one line per site (module+offset,
  access, loads, stores, inside, inside loads, outside, buffers, `returns_to`).
- The title's `memcpy`/`memmove` wrapper (`port_descriptors::copied`, on with
  `VICTORY_PORT_DESCRIPTORS`) reports its source (`landread::title_copies`; two loads when nothing
  is near): with `check` a copy from bytes `=1` would leave is counted and its buffer named; with
  `=1`/`trip` what is left there comes back first and the way counts as read from then on
  (`port_classes::title_read`). This is not limited to the census windows or a page's first touch.

## 10. The next combined run

`VICTORY_LAND_READ_ONLY=check` again with the same census
(`VICTORY_READ_SITES=0x948a00000+0x4fd00000`, `VICTORY_READ_SITES_CENSUS=1`). `=1` needs these at 0:
`loads_inside_unread` in the totals line, and the per-frame "title copies ... whose source met
bytes =1 would leave" (and its buffers line empty). If only the copies are not 0, `=1` is still
correct by construction for those (they are brought back), at the cost of a fetch each, once
per way; `trip` is the run that shows that cost.
