# The title's 174 MB graphics buffer owned by the layer (`VICTORY_OWN_BUFFER=1`)

Branch `fast/ownbuffer` off `fast/next` (`fbdee31e6`), worktree `.worktrees/ownbuffer`. Written
2026-11-27. First implementation step of the user's goal (the title on Direct3D 12 directly, no
unified memory): every byte the card reads of this buffer is uploaded by us, into a resource we own,
at a moment the title's own code names.

Words as in the other notes: **read** (seen in `game_scarlett_master.exe` 1.0.2.1 with capstone, or
in the decompiled C of `C:\Users\Liam\tools\ghidra-projects\decomp\`; image offsets), **measured**
(a run, named), **derived**, **assumed**. No title run was made for this note (runs paused); nothing
below is measured unless a run is named.

## 1. What was checked in the image before anything was written (read)

| site | bytes found | agrees with `writers-buffer.md` |
|---|---|---|
| H4 `+0x24749d0` | `41 56 56 57 55 53 48 83 ec 20` | yes |
| H4b `+0x1f75eb0` | `41 57 41 56 56 57 53 48 83 ec 20` | yes |
| H6 `+0x4e4b670` | `48 8d 44 0a ff 48 83 e1 c0 0f 1f 80 00 00 00 00 66 0f ae 31` | yes; a leaf of two arguments (`lea rax,[rdx+rcx-1]; and rcx,-0x40; clwb [rcx]` loop, `ret`) |
| H5 `+0x4d9f483` | `4d 8b be 88 00 00 00` | **no: the note has `4c`** (a typo: `mov r15,[r14+0x88]` needs REX.WRB `0x4d`). H5 is not placed. |
| bulk `+0x2678250` | 89 bytes, four calls of H6 | yes; return addresses `+0x2678266`, `+0x2678278`, `+0x267828a`, `+0x267829d` |

New, read:

- **The two give-backs differ.** `+0x24749d0` puts the fence (r9) on every retired block (r8 list).
  `+0x1f75eb0` puts it only on retired blocks whose `+0x54` bit 0 is set (submitted while in use);
  the others get state `-1` (free) at once, no fence. Both set bit 0 on the held blocks (rdx list).
  So after H4b a block can be taken again at once; our copy of it was taken at the hook, before.
- **The buffer's extent is in globals** (read in `+0x1e86440`, which makes it, and in the shutdown
  routine `+0x2473090`, which frees it): pool `[+0x75df140]` (= `[+0x75df138]` = `[+0x75df1b8]`,
  `port_alloc`'s pool base) of `[+0x75df168]` bytes, P4 `[+0x75df148]` of `[+0x75df170]`, P5
  `[+0x75df150]` of `[+0x75df178]`; the buffer is `[pool, P5 + P5 size)`. The sizes come from
  settings at run time; the code reads them at run time and checks that the parts follow one another.
- **Arena globals** (read in the reset `+0x26784b0` and the bulk `+0x2678250`): slice bases
  `+0x77ae1d0 + i*0x18`, slice bytes `+0x77ae260 + i*4`, counts `+0x77ae280 + i*4`, current base
  `+0x77ae310 + i*8`, bottom/top `+0x77ae340 + i*8`, slab tail `[+0x77ae390]` of `[+0x77ae398]`.
- **The bulk write-back is a job without a wait** (decompiled C of `+0x624cb0`): it clears
  `+0x77ae3a4`, calls `+0xa82990(0)` and `+0x302810`, and posts the record `+0x77ae3a8` through
  `+0x50f6bb0`, a general job post (67 callers) that only bumps a counter of a job queue. Nothing in
  it orders the write-back against the render thread's submissions. **Open**; the run's census says.
- `+0x2a42d0` (one caller of H4) walks submission records, calls `+0x55ac580` (a per-queue sequence
  check), then H4, then `+0x4da9930`; where the title's `ExecuteCommandLists` call lies relative to
  it was not read to the end (callers `+0x24846d0`, `+0x57300`, `+0x60780`). `alloc.md` 4 derives
  that the give-back comes first. **The tripwire (section 4) is what proves it for the bytes read.**

Corrections from the parent session (read by `writers-resources.md`, not by me): the `clwb` loops of
`+0x532f140` (H8) write back Bink's video planes, and `+0x50f75c0` (H9) is the "done" point of a
loaded resource. Neither is this buffer's; branch `fast/ownres` owns them. Not hooked here.

## 2. The design

**`B`**: a heap of ours (`D3D12_HEAP_TYPE_DEFAULT`, buffers only, made zero) of the buffer's size,
one placed buffer at its start with unordered access. A title address `a` in `[start, end)` is
`B.gpu + (a - start)`. `B` stands in the layer as one `Shadow` shaped like memory in place
(`Shadow::owned` -> `Shadow::placed`), so every path that binds, views, keeps or declares writes on a
copy works on it unchanged, and every path that copies does nothing (`update`, `gpu_writes`).

**The address map** (`ownbuf::lookup`): `shadow::lookup` (behind `find` and `find_any`) and
`shadow::peek` ask it first: two relaxed atomic loads (the span), one range test, one sharded counter
and an `Arc` clone. No lock, no map, no refresh. An ask that crosses `B`'s end is answered as before
(counted). Every user of `find`/`find_any`/`peek` gets `B` for the buffer: vertex and index views,
root views, root constants' sources, constant buffers in tables (port 5 binds them raw in `B`),
buffer views in tables (`descriptor/host.rs`), indirect arguments (`resource::buffer_bytes` ->
`find_any`), the memory directory. `Shadow::refresh` returns at once for `B` (no step, no keep: `B`
lives for good).

**The mirror**: a vector of the buffer's size holding the processor's bytes as last told. A telling
of `[a, a+n)` reads the title's bytes (through `safecopy`, 64 KiB at a time), compares them with the
mirror by 64-byte line, and for each run of lines that differ copies the bytes into upload memory
of ours and notes a copy into `B`; the mirror takes them. Two reasons for lines and not the range:
(1) `clwb` writes back only dirty lines, so a range the title writes back whole on the console never
overwrites a line the processor did not write, which a shader may have written in `B` (arena
bottoms written back whole once a frame, a retired pool block taken whole); (2) the bytes the card
needs are far fewer than the bytes named (`alloc-census`: 11 MB of blocks taken, 2 MB changed a
frame). Unchanged lines between runs are not joined unless `VICTORY_OWN_BUFFER_GAP` says so.

**The tellings** (hooks placed by `victory_loader::own_buffer`, byte-checked, entry stubs of the
`buffer_hook` form; the layer gets the fifteen general registers and the stack pointer):

| hook | site | what it tells |
|---|---|---|
| H4 | `+0x24749d0` entry | each record of rdx (held, next `+0x30`) and r8 (retired, next `+0x38`): the whole block (128 KiB), compared |
| H4b | `+0x1f75eb0` entry | the same; retired blocks freed at once are counted |
| H6 | `+0x4e4b670` entry | `[rcx, rcx+rdx)`; by its return address the bulk write-back (`+0x2678250..+0x26782a9`) or another; ranges outside the buffer are counted by caller and not handled |
| at submission | none (globals) | arenas 4 and 5 (write-combined, no write-back exists): `[base, base+bottom)` and `[base+top, base+size)` of the current slice, compared at each submission (`VICTORY_OWN_BUFFER_AT_SUBMIT`, `4,5` unless set) |
| ours | `host.rs` `Step::Copy`, `queue::Written::write` | a title buffer copy the layer does on the CPU, a bottom-of-pipe write, into the buffer |
| made | `ownbuf::owned` | the whole buffer once, when `B` is made (lines not zero) |

Why whole blocks at a give-back and no allocator top: a held block's bytes below the context's top
are not handed out and hold what they held, so they compare equal and cost a compare only; a block
being written by its context at the moment of the give-back (another thread) may go up half
written, but it is compared again at its next give-back, which comes before the list that reads it
(the mark of `writers-buffer.md` 6 would have lost those bytes). H5 is not needed for exactness; it
would only cut the compare of retired blocks.

**The uploads and their order.** The told copies collect in pieces of upload memory of 4 MiB
(`upload_buffer`, mapped). At every submission (`Host::submit`, behind the lists' steps, so the CPU
copies of the submission are told; before its lists go to the queue) `ownbuf::take_batch` closes one
direct list of `CopyBufferRegion`s into `B`, and `submit` executes it in an
`ExecuteCommandLists` of its own on the host queue, then the submission's lists. The host has
**one queue for all the title's queues** (`Host::queue`; `queue/behind.rs`: "one line for all
queues, kept in the order of the title's calls"), so:

- everything told before the title called `ExecuteCommandLists` for a list is in `B` before that
  list runs, whichever title queue it was for, with `VICTORY_ASYNC_SUBMIT` too (our thread submits
  in the title's order; a telling that comes later is still taken by an earlier submission of
  ours, which is earlier, never later);
- a copy of a batch runs after every list of earlier submissions (an `ExecuteCommandLists`
  boundary; `B` is a buffer, promoted to the copy state and back to common at the boundary);
- the batch's memory and list are reused when the host fence passes the value of the submission's
  first signal (`*submitted + 1`), checked at each later submission.

**A range told twice before a submission**: the later telling only sends what changed after the
first (the mirror); where two pieces of one batch overlap, `last_told` keeps the later one and cuts
the earlier, so no two copies of a list overlap (copies in one list are not ordered). **A block given
back, taken again after its fence and given back again**: sent again as it compares, lines that
changed only. **An arena slice told again `N_i` frames later**: its copy runs behind every earlier
list on the one queue; the title rotates slices without a fence (read), relying on the frame
pacing, which `VICTORY_ASYNC_SUBMIT` bounds too (`frames_most`).

**What shaders write** stays in `B` (copies in place declare and land nothing). The processor of the
title reads none of this buffer back as far as the reading goes (derived: `readers.md` lists every
copy fetched back in five runs; none is below 4 GiB). If it did, it would read the processor's bytes
(the title's memory no longer gets the card's writes). Not proven for menus, photo mode or play.

## 3. What the switch changes elsewhere

- **Port 1** (`VICTORY_PORT_CONSTANTS=1`): nothing of the buffer reaches `port::place_for` any more.
  A region of the 32-bit heap is still opened if something else of the reservation (P1, P2: the
  view heap below the pool) is asked for as a buffer or window; the frame-rate line of port 1 says
  how many regions there are. With the switch the card reads none of the buffer in system memory.
- **The write watch**: no asking about the buffer from refreshes (none happen). Port 2's fallback
  over the view heap still guards the pool's part of the heap (its records of descriptor tables are
  read by the CPU) unless `VICTORY_ALLOC_HEAP=1`; the line `the write watch asked about N MB of the
  buffer` counts every asking that touches it.
- `VICTORY_POOL_CPU`, `VICTORY_POOL_EARLY`, `VICTORY_ALLOC_FILLS`: their fills read the title's
  memory on the CPU as before; correct (the processor's bytes), and no longer needed for the card.
- **Exact copies** (`shadow::exact`, views off their element size): still made from title memory
  and refreshed; they would not see what shaders wrote in `B`. Counted on the line.
- **CPU copies out of the buffer** (a title copy whose source lies in it and that the layer does on
  the CPU, or `place_copy`'s scratch): read the processor's bytes, not what shaders wrote. Counted.
- `port_alloc::wanted()` is true with the switch (the launcher reads the pool's description).

## 4. The check: `VICTORY_OWN_BUFFER_CHECK=1` (diagnostics builds)

Two parts, both per frame on the frame-rate line.

1. **The tripwire (the proof)**: every read of `B` a host list makes (its refresh, left out, is
   noted by list) is compared, at that list's submission, after the batch's tellings, with the
   mirror. A byte that differs was written by the title and never told: the card would read a stale
   byte. Counted by where it lies, the first runs named by address. Reads without a length (root
   views) are compared over 64 KiB. Zero over a whole run is the switch being right for every read
   the layer resolves.
2. **The census**: the write watch is asked about the whole buffer at each submission and each
   present (the watch's guards; this is the only asking of the buffer with the switch); every
   64 KiB block written since is compared with the mirror. Untold bytes by where they lie: a held
   pool block (pending, expected), a given-back pool block (**a late write**; distinct blocks
   counted), arenas 0-5, the slab tail, the rest of P4 and P5; at submissions by the instruction
   that first wrote the block after it was guarded (the watch's fault handler tells
   `ownbuf::faulted`), at presents apart (bytes of arenas 1-3 and the tail still untold at a present
   are bytes the bulk write-back had not told by then). The bulk write-back's place among the
   frame's submissions is on its own line.

## 5. Counters (frame-rate line, `own buffer (VICTORY_OWN_BUFFER) per frame`)

Lookups answered by `B`; refreshes of `B` left out; asks across its end and before it was made;
per kind of telling (give-backs, bulk write-back, other write-backs, arenas at submission, our
copies and writes, made): tellings, MB looked at, MB sent, pieces, ms on the telling threads (the
title's submitting threads for give-backs, its job threads for the bulk, its own for the other
write-backs, ours for arenas at submission); give-backs, of them the other one, held and retired
blocks named, blocks freed at once; batches, copies, MB, MB told twice, ms on the submitting thread;
write-backs outside the buffer and by caller; MB of the buffer the write watch was asked about;
exact copies and CPU copies out of it; tellings dropped before `B`, bytes unread, upload pieces.

## 6. Not proven, open

- No title run yet: nothing above is measured. The hooks' bytes are read; that they fire as read
  is not seen.
- The order of the give-back against the title's `ExecuteCommandLists` (derived, `alloc.md` 4); the
  tripwire proves it for the reads the layer resolves.
- The order of the bulk write-back against the submissions that read arenas 1-3 and the slab tail.
  If it comes after them, the fix is the submission as their moment (as arenas 4-5 here:
  `VICTORY_OWN_BUFFER_AT_SUBMIT=1,2,3,4,5`), no rebuild needed.
- Whether the card reads processor bytes in arenas 4 and 5 (they are compared at each submission
  anyway) and in P4 outside them (`+0x2bf0000`, `+0x2cf0000`, `+0x38e0000` in `pools-174-ab`):
  nothing tells of the latter; the census says whether the processor writes there.
- Writes into a pool allocation after its list was given back: the census counts them.
- Programs that read memory by address with a computed index, and reads the layer does not
  resolve through `find`/`peek` (if any): the tripwire does not see them.
- The third table filler `+0x4fd29e0` (its records are descriptors the CPU reads; if they lie in
  the pool they go up with their block and are translated by the CPU as before).
- The second slab at `+0x3f00000` (its memory's owner not read): census.
- `exact` copies and CPU copies out of `B` miss shader writes in `B` (counted).
- Tellings serialise on one lock (the bulk write-back holds it for its compare).
