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
