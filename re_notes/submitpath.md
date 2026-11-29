# The submitting thread and the two waits behind the present (`fast/submitpath`, 2026-11-28)

Sources: run `20261128-170207-combined2` (binary `b5a90a352`), its `combined2-timeline-rank.txt`,
`combined2-account.txt`, `tl-combined2/timeline.200.txt`, `run.log`; code at `d0484f74c`.
The driver was busy in that run (118.5 ms a frame of background threads): every figure is a
size, not a clean time. Marks: **read** (code), **measured** (named file), **derived**.

## 1. Two measures that the brief joined

The ranking file gives two different things for the submitting thread (**measured**,
`combined2-timeline-rank.txt`):

- on the chain behind the present: 9.78 ms a frame. Of it: the line's present 3.21, the
  lists' steps 2.36, refreshes in front (gathering) 0.53, refreshes of copies 0.45, title
  bytes under flights' writes 0.38, gathering what to ask about 0.34, outside spans 0.27,
  spread over threads 0.24. Kernel `GetWriteWatch` is 0.71 ms of the whole chain.
- the thread's own spans, summed over all its time (thread time, nested spans counted in
  each parent): waiting for flights 7.35, refreshes ahead of writes 6.94, the lists' steps
  6.90, the present 4.73, asking the write watch 3.36, copies in the card's memory 3.35,
  waiting for the heaps' records 3.00, sending 2.75.

A wait of the submitting thread is not on the chain as its own time: the chain goes on into
the thread that ended it (the relay, the card). So "waiting for flights" 7.35 ms does not
appear among the 9.78 ms; it appears as relay landing and card time.

## 2. The steps (read in `host.rs` `Host::submit`, about lines 6420-6720)

| step | what it does | mirror only? |
| --- | --- | --- |
| waiting for flights it reads from | `late_blocked` then `relay_wait(WHY_READ)` until no flight in the air declares a write the submission's CPU steps read; ended by the relay thread (`LINE_LANDED`, after `relay_land`) | yes (see 3) |
| refreshes ahead of writes | `Batch::refresh_front` (on because `VICTORY_JOIN_PARTS=8`): every host copy the submission's lists name is brought up to date from title memory before the steps | yes |
| the lists' steps | `HostList::run_deferred`: fills of upload memory (root constants: 483 a frame, 441 KB, 419 of them out of the write-combined heap at 0x948a00000), title copies, textures, sends of copies in card memory, refreshes in groups | mostly; fills out of title memory exist because the bytes are in processor memory |
| the present | `Job::Present` on the line, `present_planes` | no: see 4 |
| asking the write watch | `watch::ask_once`: one asking per submission of everything it refreshes; ranges closer than 8 MiB are joined (`AHEAD_GAP`) | yes |
| copies in the card's memory | `card_before`: sends of what changed on the CPU side of copies kept in card memory, and the compare list behind | yes |
| waiting for the heaps' records | `drop(heaps_synced)`: the descriptor heaps' sync begun before (`descriptor::begin_sync_heaps*`, port journal), ended by the heap-sync thread | no: descriptors, not memory |
| sending | `ExecuteCommandLists` and the line's bookkeeping | no |

## 3. What the flights' wait waits for (**measured**, `run.log` blame lines, whole run)

Summed over the frame lines that named it: a fill of upload memory of 0xd0 bytes at
0x9967bfe10 783 ms-lines (152 lines, about 5.2 ms a frame where it appears), 0xb0 at
0x97cb5f8e0 212 (77 lines), 0x220 at 0x961a8fb00 85, 0x230 at 0x961bcfd00 56; synchronous
submission or present 121; lists in the air 79. Every fill named was refused by the card
steps with "no host copy holds all of it", and the declared shader write it waited for was
exactly the fill's bytes. All addresses lie in the write-combined heap (0x948a00000 to
0x998700000). **Derived, not proven:** a write declared over exactly 0xb0-0x230 bytes is what
a title copy done on the card at its place declares for its destination (`host/place.rs`,
`card_steps` copies); the fill of a later submission reads that destination and waits for its
landing. The refusal has two causes in `card_steps::holder`; they are split from
`fast/submitpath` on ("its host copy is title memory in place" or "no host copy holds all of
it") so the next run names which.

## 4. The present on the submitting thread is the capture (**read** and **measured**)

`present_planes` reads a saved frame (`capture::wanted`: every 8th world frame with
`VICTORY_CAPTURE_WORLD`, the seconds of `VICTORY_CAPTURE_FULL`) with `read_now`: the present's
list is not sent ahead, `execute` settles every flight, and the PNG is made on the submitting
thread. Timeline window 200 (film 124 s): one present 35.15 ms, of which the host's Present
0.44 ms; that frame 80.6 ms. Built: `VICTORY_CAPTURE_ASIDE=1` (see 6). A timing run without
capture does not have it.

## 5. The fence (**read**)

The title's fence signals (`Job::Signal` → `late_signal`) stand in the line behind the
flights before them (`Late::Signal`). `relay_worker` takes the first items once the host
fence has reached them; `relay_land` then fetches card copies' differing pieces (a second
card round trip, `relay_card_back`), merges the declared ranges into title memory, does
read-backs, and only then sets the fences in order. The title's render thread waits in
`fencewait::poll` for the frame before last; 24.22 ms a frame ended by the relay.

Setting the fence before the landing is wrong wherever a flight lands anything: (a) the title
reads read-back buffers after the fence (landed per frame: read-back class 264 KB, unknown
class 546 KB, in nearly every frame); (b) the title writes memory after the fence that a
landing would then overwrite with the card's older value. Where nothing is landed the fence is
already set right after the card's fence is seen. So the idea gains at most the landing time
on the chain (relay and landing 3.45 ms a frame in combined2) and only by giving up
correctness. Built instead: a counter (`SIGNAL_LAG`, line "the title's fences set by the relay
per frame") of fences behind flights with and without anything to land, and the time from the
landing's start to the set.

## 6. Built on `fast/submitpath`

- `VICTORY_CAPTURE_ASIDE=1` (alternable with `VICTORY_AB`): a saved frame is read back in the
  present's list sent ahead; a thread "victory saved frames" waits for that submission to
  finish and writes it; its film second is taken at the present. `VICTORY_CAPTURE_FRAMES`
  frames stay synchronous. Fallback without the thread: settle, then save.
- `SIGNAL_LAG` counter in the relay line.
- The card-steps refusal split in two.

## 7. The read census of the write-combined heap, and the decision rule (written before any run)

**Built** on `crate::readsites` (`VICTORY_READ_SITES`, which already guards named ranges with
`PAGE_GUARD` each frame, notes the first access per page by code that is not the layer's
copies, and guards again what the landings touched before the title is told):

- `VICTORY_READ_SITES_CENSUS=1`: for each title first read of a page in a frame, the
  instruction and the return address above it (stack walk in the handler, as
  `crate::writers` does) are counted in a lock-free table, split by whose bytes the page held:
  the title's own, or landed by the relay, by the title buffer's class there (read-back,
  unknown, other). A page counts as landed from `watch::landing` until the title's first
  write faults on it in a later frame. At the window's end: first reads a frame, distinct
  pages over the window, the split, the top 20 (instruction < caller) pairs, this module's
  handler time per read, and the time to set the guards again per frame.
- `VICTORY_READ_SITES_WORLD=1`: the times of `VICTORY_READ_SITES_AT` are film seconds (from the
  world's first frame, as the fault book's), so a window can lie outside the timeline's.
- New for every `VICTORY_READ_SITES` window: no guard over a file read the kernel makes into
  title memory (`watch::kernel_writing`). Before, such a read into a guarded page failed (the
  module's own documentation said so) and the title took a short read for the file's bytes.

**What it observes and what not.** One guard fault per page and frame. Not observed: loads
after the first in the frame, the width of a load, a second reader of the page in the frame,
a title write after its read in the same frame (the page stays the card's). "Bytes" in the
line are pages times 4 KiB, an upper bound of what was touched.

**Cost.** Per counted read: the system's dispatch of a guard fault (not measured here) plus
the handler's work, which the line gives. Per frame: setting the guards again over the
committed pages of the ranges, which the line gives. Size the first window at 20 frames.
Risks: the card reading pages of the heap in place does not go through the processor's
protection; untried here for the whole 1,277 MB heap. Kernel file reads are now left
unguarded.

**The decision rule.** P = the title's first reads of a page a frame (the census), L = loads
per read page (not measured by the census, from 1 to 256 for 16-byte loads of a whole page),
t = 0.8 to 3.4 us a load from card memory on this PC (measured earlier), G = what the chain
gains (taken as 6 ms; the brief's 6 to 8 ms is all mirroring, of which this heap is the
larger part, derived from the account in 3). Loss when P x L x t > G. Break-even loads a
frame: G / t = 1,765 at 3.4 us, 7,500 at 0.8 us (`census::loads_at_break_even`).

- P at most 7 a frame: no loss even if every page is read whole at the worst cost
  (7 x 256 x 3.4 us = 6.1 ms is break-even). Go ahead.
- P at 1,765 or more: a loss even at one load a page at the worst cost. Do not move the
  heap as it is.
- Between: L decides. Find it for the top instructions of the census (their access width
  and loop in the Ghidra project), or measure it with a census that single-steps the
  readers (not built).

What would be done instead, by where the reads fall:

- Mostly landed read-back pages: those buffers stay out of the redirect and are landed into a
  processor copy beside the card memory (as the twin did for record arrays); the rest moves.
- Mostly the title's own bytes (the title reading back what it wrote): the redirect costs on
  every such read. Exclude those buffers, or patch the few readers in the title
  (`title+0x...` from the census).
- A few instructions in all: patch those readers in the title.

## 8. Placed copies declared written although title memory took their bytes

`HostList::place_copy` (`host/place.rs`) declares the destination written by the card when
it records a copy (`to.gpu_writes`). At submission `Placed::prepare` copies into title memory
too when no flight writes source or destination (`free`). When the source was taken on the
processor (`from` set), the card's copy puts exactly the bytes title memory already holds,
and the declaration makes later fills wait for the landing all the same.

**Counter** (frame line "copies at their place declared written by the card although title
memory took their bytes at submission"): such copies and their bytes; the other placed
copies; fills that waited for flights, and of them those inside such a copy's destination.
That proves or refutes the derivation of section 3 per copy.

**Fix: not built.** The flight's declared writes are joined ranges of every declaration (the
copy's, and any draw or dispatch of the same flight that writes those bytes after it).
Leaving a fill unblocked inside a taken copy's destination is correct only if no other
declaration covers it. That needs the declarations' provenance, which the line does not keep.
If the counter shows most blocked fills inside taken copies, the next step is to keep
provenance for placed copies (or retract the copy's declaration at submission when it was
taken) behind its own switch.

## 9. The write-combined heap onto card memory of ours: what it takes (2026-11-28, evening; not built)

**What combined3 said** (the integrator's reading): census window at world second 236, 20
frames: 3.5 first reads of a page a frame, 8 distinct pages; the title's own bytes 1.0 a frame
(`title+0xb96b8f < title+0x17be292`); landed read-back bytes 2.5 a frame, read by
`VCRUNTIME140` copies called from `victory.exe+0x44b3cb`: **the layer's own code, which the
census counted as the title's**. Fixed: a read whose instruction and caller both lie outside
the title's image counts as the layer's, apart, and not in the rule's P. So the title's P in
that window is 1.0 a frame. Placed copies: 0.00 of 1.62 blocked fills inside a taken copy's
destination: section 8's derivation is refuted. Refusals: all "its host copy is title memory
in place".

**Measured here** (`ownbuf::tests::the_heaps_size_in_card_memory_the_processor_maps`, no title):
a buffer of 0x4fd00000 bytes in card memory the processor maps is made in 0.63-0.67 s, with or
without unordered access; card memory in use 13 MB before, 1,291 MB with it (1,278 MB); mapped
at 0x21a2f960000, **above the 40 bits (1 TiB) the title asks this heap's addresses in** (flags
0x283, `xmem::address_range`); GPU address 0x2e0000000.

**Read:** the heap is one `XMemVirtualAlloc(0, 0x4fd00000, kind 0x203000, flags 0x283,
protection 0x2404)`, committed at once; the layer picks the address (`VirtualAlloc2` with the
title's address requirements, write-watched). The reservation's redirect answered its call
with `B`'s mapping (`ownbuf::redirect_reservation`), so the call site is the same.

**Why it is much larger than the reservation's redirect.** `B` is one buffer whose inside the
layer knows (five parts, a pool of records, arenas, slabs, the title's allocator patched at
`title+0x1e86440`); the layer answers for it through 66 functions of `ownbuf`, called at 160
places in 23 files (host 36, descriptor 28, shadow 11, constplace 11, place 10, watch 9,
rootlayout 9, bindholders 8, ...), each written for `B`. The heap is a general heap of title
buffers with host copies of both kinds (copies in card memory, windows in place), made by an
allocator of the title's not yet read. Moving it means: a second owned region beside `B` at
every one of those places (or the places made region-generic), no host copies for buffers in
it, descriptors and root views turned to its card addresses, the landings, refreshes, write
watch and guards of the range stopped, and the layer's own processor reads of it found and
removed (the reservation's redirect cost 187 ms a frame on its first run for exactly that, and
took runs 22 to 27 to reach parity). The reservation's redirect stood on two days of `B`; this
has to build the second region first. My estimate: several days, and the title's 40-bit
question for this heap is open (the reservation's moved above 1 TiB and ran whole; this
heap's pointer uses have not been searched).

**Answers to the brief's requirements, as planned (not built):**

1. Switch: `VICTORY_OWN_HEAP=1`, off by default. The heap is allocated once at start: two runs
   (or a fixed setting), no in-run alternation.
2. Check: with the title writing card memory directly there is no mirrored form in the same
   process to compare with. The check is between two runs: at fixed film moments, hashes of the
   read-back buffers' bytes and of a sample of what the card reads (constants, records) logged
   in both, plus the picture.
3. Read-back class: the title's own code read 1.0 page a frame in the one window, its own
   bytes; read from card memory that costs at most 1 x 256 x 3.4 us = 0.87 ms a frame, at
   least 3.4 us. The 2.5 a frame on landed read-back bytes were our copies
   (`victory.exe+0x44b3cb`, to be named): with the heap on the card there is no landing, so
   these copies are either gone or must be done on the card. Decision for the first form: read
   from card memory, no processor copy beside; revisit if more windows show the title's own P
   above 7 a frame.
4. Card memory: 1,278 MB measured. With 7.7-7.8 GB in use now, plus about 440 MB for the top
   texture level: about 9.5 GB of the 11.3 GB budget; the Series X profile (7.9 GB measured)
   about 9.6 GB. When the buffer is refused or the budget left is below the heap plus a margin
   at the call, the heap is allocated as today and the run goes on (as `B`'s eight tries do).
5. Census windows for the next combined run: world seconds 20, 52, 100, 112, 157, 165, 177,
   200, 222, 236 (steady stretches and the cuts at 52.3, 99.5, 112.6, 157.0, 164.7, 176.6,
   222.3), avoiding the timeline windows (124-147) and the fault books (152-164).
   Built to cut the re-guarding: `VICTORY_READ_SITES_REARM=touched` guards again only the pages
   the title touched in the frame before, with a full pass every 8th frame.
