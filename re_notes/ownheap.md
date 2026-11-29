# The title's write-combined general heap onto card memory of ours (`fast/ownheap`, 2026-11-28)

Started from `fast/submitpath` `84780e92c`. Marks: **read** (code or the title's image, by
address), **measured** (named file), **derived** (from what), **assumed**. Addresses are
image offsets of build 1.0.2.1 (`title+0x...`); nothing of the image is copied here.

## 1. What the heap is (read in the title's image)

- **It is the engine's "Game Physical" pool**, the third of nine pools the routine
  `title+0x1e1cf60` makes once at start. The pool names are the table at `title+0x6188cb0`:
  Game Virtual, Resource Virtual, Game Physical, Resource Physical, Unused, Pool, (unnamed),
  Game External, OS External. The sizes come from a table of two rows of ten words at
  `title+0x6186258`, one row per console model, copied to `title+0x71bf9b0` by the routine
  ahead of `title+0x1e1cf60`. Row 0, the one the series-s runs use (**measured**: the log's
  `0x4fd00000`): Game Virtual `0x48a00000`, Game Physical `0x4fd00000`. Row 1 (the other
  model, **derived**): Game Virtual `0x49400000`, Game Physical **`0x89700000` (2,199 MB)**.
  The heap's size is not a constant of the title: it follows the console model.
- **The call**: `XMemVirtualAlloc(0, size, 0x20003000, 0x283, 0x2404)`. `0x20003000` is
  `MEM_2MB_PAGES | MEM_COMMIT | MEM_RESERVE` (`xmem.h:42`); the brief's "kind 0x203000" is the
  host's kind as `xmem.rs` logs it (page-size bit taken off, `MEM_WRITE_WATCH` added). `0x283`
  is `XMEM_GRAPHICS | XMEM_GPU_OPTIMAL_BANDWIDTH_REQUIRED` (`xmem.h:60`, `:69`). `0x2404` is
  read-write, write-combined, graphics read-write. **No address-width flag is set**
  (`xmem.h:81-87` would be bits 12-14): the 1 TiB limit is the console's rule for all
  graphics memory (`graphics-memory-overview.md:21`), supplied on our side by
  `xmem::address_range` (`flags >> 12 & 7 == 0` gives 40 bits). The title did not ask for it.
- **The allocator keeps nothing in the heap.** The object is `title+0x71c2808` (function table
  `title+0x61883a0`), made by `title+0x5b1a7d0(object, size, base, 0x20000, title+0x71c28b0)`:
  base at `+0x20`, the bookkeeping's memory at `+0x28`, size at `+0x30`. The bookkeeping
  (`title+0x554f680`) is a table of `0x20000` nodes of 20 bytes in the image's own data at
  `title+0x71c28b0`, with a hash of 1,024 heads in front. A free (`title+0x53ea050`) takes a
  32-bit offset from the base, finds its node through the hash, and joins neighbours by node
  numbers. Offsets and sizes are 32 bits, the base is kept in 64. **Derived**: the allocator
  never reads or writes the heap's memory and works over a base at any address.
- **Who takes memory from it** (every use of the pool getter `title+0x4fc99c0(0, 2)`, nine
  places, and of the scoped switch `title+0x4fc9930(.., 2)`, one place):
  - `title+0x221ad20(bytes, alignment)`, the pool's allocation, called by
    `title+0x2474690(memory flags, kind, bytes, alignment)` when `kind < 2` (`kind` is bits 0-1
    of the object's byte `+0x10`; 2 and 3 go to `title+0x24746d0`), by `title+0x248e070` and
    by `title+0x75440`.
  - `title+0x2474690` has two callers: **the buffer creation `title+0x6dc20`** (the call at
    `title+0x6dce2`, 16-byte alignment) and **the texture creation `title+0x193de10`** (a
    texture laid out from bytes at its making).
  - `title+0x5b67c80` takes one block directly; `title+0x2472ef0`, `title+0x2482c60` and
    `title+0x56a6db0` give memory back; `title+0x291a00`, `title+0xbfaea0` and `title+0x54933c0`
    only ask whether a pointer is the pool's (function at `+0xc0`).
- **What the buffer creation puts there** (`title+0x6dc20`): bytes = elements times stride,
  rounded to 16 for vertex, index and constant buffers; the usage word at object `+0xe` is the
  bind flags (1 vertex, 2 index, 4 constant, 8 shader resource, 0x80 unordered access). The
  address goes to the device's method at `+0x428` as it is, is kept at object `+0x18`
  (processor) and `+0x38` (card); for a constant buffer a 16-byte view record is written:
  `address + (1 << 52)` and `size / 16 | 0x2403c00000000`. An initialiser's bytes are copied
  in with `memcpy` (`title+0x6dd0b`).
- **How the card uses it** (**measured**, `combined3` `run.log`, account lines of the world,
  a frame): constant buffers bound as root views 580-870 (400-620 KB, each a fill of upload
  memory on our side today); buffers read through tables and directly indexed views (about
  1,000 refreshes, 4-6 MB copied); indirect arguments 65-95 refreshes; vertex and index data a
  handful; written by shaders or by copies on the card and landed: 125-140 landings, 0.8-1.8
  MB (class unknown), read-back class 8-10 landings, 150-195 KB; title copy commands into it
  out of the transient pool 7-16.
- **Whether the title's processor reads it** (**measured**, `combined3-census.txt`, one window
  of 20 frames at world second 236): 3.5 first reads of a page a frame.
  - 1.0 is `title+0xb96b8f` (a 4-byte float load, `vmovss xmm0, [rax+4]`) called from
    `title+0x17be292`, on bytes the title wrote.
  - **2.5 are the title's own `memcpy`, not our layer.** `victory.exe+0x44b3cb` resolves (the
    run's binary `victory-52d48490a.exe` with its PDB) to `victory_gpu::port_descriptors::copied`,
    the wrapper the title's `memcpy` and `memmove` imports are bound to. The three instructions
    (`VCRUNTIME140+0x1af3e`, `+0x1af42`, `+0x1afae`) are loads from the source. So the title
    copies 0x80 bytes or more out of pages holding landed read-back bytes, 2.5 pages a frame.
    The earlier correction (submitpath.md 9: "the layer's own code") is wrong; the title's P is
    3.5, still under the rule's 7. Which title routine calls the copy is one frame further up
    the stack, which the census does not walk.
- **Answer to "upload heap, or split by use"**: it is a general heap of the title's own buffer
  and texture objects, of every bind kind, some written by the card and read back in small
  pieces. A PC port would split it by use. The title's declaration (write-combined) says its
  processor writes and seldom reads; the census agrees for one window.

## 2. Addresses above 1 TiB

- The mapping of a buffer in card memory the processor maps has no address argument and has
  lain between `0x158_...` and `0x279_...` in every run and test so far (**measured**,
  ownbuffer.md 27 and submitpath.md 9): always above 1 TiB. I found no way to put it lower
  short of changing how the whole process lays out its memory. **Not possible as things are.**
- The title's own packing found on the paths the heap's pointers take: the constant view
  record keeps the address below bit 52; `title+0x291a00` keeps a pointer in 48 bits beside a
  16-bit field. Both hold any address a program can have. **Not searched**: every other holder
  of a pointer into the heap (the 345,786 functions were not swept for 40-bit masks). The
  check is the one the reservation's redirect used: the place a pointer cut to 40 bits would
  name is reserved without access, so a use faults at its instruction.
- **Our own layer cuts it.** `descriptor.rs` names a view of placed memory in its record by 40
  address bits (`PLACED_ADDRESS_BITS`), with the top 64 GiB of that field standing for the
  moved reservation (`PLACED_MOVED`). A placed view anywhere else above 960 GiB is a table
  entry: the slow form that made 10.6 to 12.2 million entries a film before the reservation
  got its span (the comment at `descriptor.rs:1199`). The heap needs a span of its own.

## 3. Three things the plan of submitpath.md 9 did not have

1. **The host device does not exist when the heap is allocated.** `combined3` `run.log`: the
   heap's call is logged at 00:49:21.880, the host adapter at 00:49:22.397. `host::host()`
   makes the device on first use, so the answer at the allocation makes it half a second
   earlier, on the title's thread, inside the title's start-up. **Not run.**
2. **Our own 40-bit record** (section 2).
3. **A second owned region already exists.** `cardua.rs` (`VICTORY_CARD_UA`) is a pool in card
   memory the processor maps, answered by one copy in place, with a seam of four lines in
   `shadow.rs`. So a second region does not need the 66 functions of `ownbuf` made generic:
   most of them serve the mirror (tellings, arenas, the check), which a region the title
   writes itself never uses. What it needs is listed in section 5.

## 4. What really sets the size: the processor-side consumers lose their order

With the mirror, a step of ours that reads title memory on the processor (a constant fill, a
title copy done at submission, a texture upload) is made right by the flights: writes of the
card are declared, landed into title memory, and the step waits for them. That wait is the
blamed wait of submitpath.md 3. With the heap in card memory nothing is declared and nothing
lands, so:

- a processor read of the heap at submission is **slow** (0.8-3.4 us a load) and **can be
  early**: the card may not have run the earlier submissions that write those bytes;
- a processor write into the heap at submission (what `Placed::prepare` does for a title copy)
  **is seen by lists still in the air**, which on the console read the old bytes.

So every such step has to move into the queue's order. This is the work, not the count of
`ownbuf` call sites. For each consumer:

| consumer | today | with the heap on the card |
|---|---|---|
| constant fill out of the heap | processor copy at submission, waits for flights | a copy on the card in a list of ours ahead of the submission's lists (after every earlier flight by the queue's order); if a title copy of the same submission writes its source, taken from that copy's source instead |
| title copy into the heap | on the card at its place, and title memory written at submission | on the card at its place only; nothing written at submission |
| title copy out of the heap | source read on the processor, or on the card if shaders wrote it | always on the card at its place; the destination lands like any shader's write |
| refresh, write watch, guard, landing, send | per range | none: the copy is the heap |
| texture upload out of the heap | processor read | processor read through the bus: counted, to be 0 or moved out at creation |
| the title's own reads | ordinary memory | through the bus after its own fence wait: 3.5 pages a frame in one window |

## 5. The routes, weighed

**A. The `ownbuf` places made generic over regions.** Removes everything, but rewrites the
reservation's working code for a region that needs a twelfth of it. Rejected.

**B. The whole range as one owned buffer, answered at the title's own allocation call
(chosen).** The title's `XMemVirtualAlloc` for the pool is answered with the mapping of one
buffer in card memory the processor maps; the title's allocator runs on it unchanged (section
1). This is also the "title takes card memory we hand out" route in its smallest form: the
one call is where the title asks, and no instruction of the title's is changed.
- Removes: refreshes, sends, write watch, guards and landings for the range; the waits for
  flights before fills (nothing in the range is ever in the air).
- Leaves: the fills themselves (a copy on the card each, until constants are bound in place);
  the title's own reads through the bus.
- Can go wrong: section 4's order; a title pointer cut to 40 bits; the early host device;
  textures or other classes the layer reads on the processor (counted from the first run);
  one resource used for reading and writing in one list (as the reservation's `B` already is).
- Card memory: 1,278 MB on series-s (**measured**, the test of submitpath.md 9), 2,199 MB on
  the other model (**derived** from the size table). `combined3` peaked at 7,911 MB in use of
  an 11,316 MB budget (**measured**, `summary.txt`); plus the heap 9,189 MB, plus 440 MB for
  the top texture level (the earlier agent's figure, not verified) 9,629 MB. Host copies of
  the heap's buffers that lie in card memory today go away; how many MB is not measured.
- Work: stage 1 below is built; stages 2 and 3 are each a few hundred lines and a run.

**C. A patch of the title's allocation by use** (the buffer creation's call at
`title+0x6dce2`, as `VICTORY_CARD_UA` does for one class). Leaves the watch and the landings
for everything not taken, needs a rule per class, and the first such rule gained little
(ownres.md 19). Kept as **the exit for a class that reads too much through the bus**: such a
class is answered with ordinary memory at its creation and stays mirrored.

**D. Only the classes that put waits on the path.** The waits are fills of constant buffer
objects written by a title copy on the card. Their makers are not known without a census run.
Route B removes the same waits without knowing them.

## 6. Stages

1. **Built** (section 7): the module, the answer at the allocation with its fall-backs, the
   lookups, the record span, the title's later calls on the mapping, fills and copies in the
   queue's order, counters of everything the layer still reads out of the range.
2. After the first run: whatever the counters name (textures, copies left to the processor),
   and the fills bound in place where the address allows (`constplace`, `rootlayout`).
3. Classes the title reads too much: ordinary memory at their creation (route C's hook).

## 7. What is built

See the commits on `fast/ownheap` and the module's own documentation
(`crates/victory-gpu/src/ownheap.rs`). This section is filled in as the stages land.
