# The title's 174 MB graphics buffer owned by the layer (`VICTORY_OWN_BUFFER=1`)

## TAKE-OVER (second agent, 2026-11-27 evening): the lighting fault

Words: **read** (the image with capstone, or the decompiled C in
`C:\Users\Liam\tools\ghidra-projects\decomp\`), **measured** (a run, named), **derived**, **assumed**.

### What I found before any run of mine (read and measured in the first agent's runs)

1. **The census of run 4 names a part of the buffer the processor writes and nothing tells of**
   (measured, `20261127-173359-ownbuf-check4-fills`, the lines `own buffer check
   (VICTORY_OWN_BUFFER_CHECK) per frame` and `untold at submissions in ... first written by`): "the
   fourth placeholder, outside arenas 4-5": **10-42 KB a frame** at the submissions, first written by
   **`title+0x4f66a2d`** and by the C runtime's copy (`0x7ffb699aaf93`, `...aaf11`, `...ab02f`,
   `...ab043`, `...ab057`). The hand-over's table of causes does not have this row: it leaned on the
   tripwire (reads the layer resolves through a refresh), which does not see these reads.
2. **What that memory is** (read, decompiled C, then the instructions with `dis.py`):
   - `+0x4f669b0` (holds `+0x4f66a2d`): a material's texture is set. It stores the texture's
     **descriptor slot number** (`(record - [image+0xa943aa8]) >> 5`) as a dword into the material's
     block of slot numbers; if the block's second word (a stamp) is set, it first takes a new block,
     copies the old one into it (the C runtime's copy) and frees the old one three frames later
     (`+0x4fb0200`).
   - `+0x4f966a0`: a material gets its blocks: one for **each of its constant buffers** (sizes from
     the shader's table at `+0x18`, filled with the material's own copy of the constants) and one of
     **4 bytes for each texture** (`byte [[material]+0xcfd]` of them), filled with slot numbers.
   - `+0x4f96890`: a material parameter is set: the processor's copy, then the block (4 or 16 bytes
     in place, or a new block as above). `+0x249a790`: the slot numbers built anew.
   - The blocks come from **a heap of 16-byte units with a bitmap** (`+0xf9f00` takes, `+0x4fb0330`
     frees; base `[image+0x760e158]`, bytes `[image+0x760e160]`, bitmap object `image+0x760e170`).
   - **Where the heap lies** (read, `+0xcc884e` in the arenas' set-up `+0xcc8170`): `lea rcx,
     [r15+rbp]` / `mov [image+0x77ae388], rdx` / `mov [image+0x77ae380], rcx` / `vzeroupper` / `call
     +0x5acf0e0`, which calls `+0x5acf100(base rcx, bytes rdx)`: `mov [image+0x760e158], rcx` / `mov
     [image+0x760e160], rdx`. So it is the "further fixed range in the 4th placeholder"
     `[image+0x77ae380]` of `writers-buffer.md` 2.1, behind arenas 4 and 5: **write-combined memory,
     no `clwb`, no write-back, so none of the three hooks ever names it**.
3. **Derived**: every material made, and every parameter or texture set, after `B` was made (2 s
   into the run, when 12 bytes of the buffer were not zero) reads **zeros** on the card: constants
   zero and every texture slot number 0. That fits the picture (surfaces black, only speculars, hair
   and emissive parts left) and it is on the card side, where the hand-over's first experiment would
   have pointed. With port 1 the card read the title's pages, so the reference never had the fault.
4. Other paths read, **not yet measured** (run 8 counts them, changing nothing):
   - `HostList::place_copy` (`host/place.rs`): a title copy at its place whose **source** lies in `B`
     takes its bytes from the title's memory at the submission (`shaders_own` refuses a copy in
     place), which lacks what shaders wrote in `B`; one whose **destination** lies in `B` is done on
     the CPU at submission and told.
   - `Shadow::gpu_writes` on a view's own copy (`shadow::exact`) over memory of `B`: what shaders
     write there lands in the **title's memory**, not in `B` (`Step::GpuWrite`, the relay), and the
     next list fills the copy from `B` again.
   - `copy_memory` (`CopyMemoryToMemoryX`) into `B` when not placed: done by a deferred closure on
     the CPU and **not told**.

### Runs of mine

| # | run folder | commit | switches | for (written before the run) | result |
|---|---|---|---|---|---|
| 8 | `20261127-183516-ownbuf-8-heap` | `03de6efe9` | `VICTORY_OWN_BUFFER=1`, `VICTORY_OWN_BUFFER_LOOK=4`, frames `cap8` | **Is the lighting fault the material heap never reaching `B`?** One change of behaviour: the heap `[image+0x77ae380]` of `[image+0x77ae388]` bytes is compared whole and sent up at each submission (`heap` in `VICTORY_OWN_BUFFER_AT_SUBMIT`, on by default). Passive beside it: counters of the paths of point 4 (`own buffer: beside B per frame`) and, every 4 s, the title's memory of the whole buffer compared with the mirror by MiB (`own buffer look`), to see what else the processor writes that nothing tells of. | **Yes: the picture is right** (section "Run 8" below) |
| 9 | `20261127-184511-ownbuf-9-check` | `f414aac8b` | `VICTORY_OWN_BUFFER_CHECK=1`, `VICTORY_OWN_BUFFER_LOOK=4`, frames `cap9` | **With the heap compared only over the units its bitmap says are taken, and `B`'s span set before its first telling: is the picture still right, what do the tripwire and the census count now (the fourth placeholder above all), and what does the heap's telling cost?** Two changes against run 8: (a) the heap's compare walks the title's bitmap (`[image+0x760e170]`: a set bit is a free unit, read in `+0x4fb0330` and `+0x1d2c900`) and compares the 512-byte groups that hold a taken unit, whole heap if the bitmap is not as read; (b) `SPAN` is stored before the whole-buffer telling at `B`'s making, so a write-back that comes during that compare is not counted "outside the buffer" and lost (run 8's look: 2.9 KB of set-up data at `+0x9380000..+0x9400000`, static through the run). | Picture right; heap 13 ms a frame; tripwire 3.2 KB a frame (section "Run 9" below) |
| 10 | `20261127-185434-ownbuf-10-reads-ab` | `63b4ba1e2` | `VICTORY_OWN_BUFFER_CHECK=1`, `VICTORY_OWN_BUFFER_LOOK=4`, `VICTORY_AB=8,VICTORY_OWN_BUFFER_READS,VICTORY_OWN_BUFFER_ARENAS_WHOLE`, `VICTORY_CAPTURE_DENSE=all`, frames `cap10` | **The user saw "random triangles for one frame" in a run of mine (8 or 9, relayed 18:50). Are there one-frame faults with the owned buffer, and do they go away when (a) every stretch of `B` a submitted list reads is told at that list's submission, (b) arenas 1-3 are compared over all they have handed out at each submission?** Both are new, each a switch that changes while the title runs (8 s phases, all four combinations in turn), so one run compares on against off in the same film. Every presented frame is captured small (`dense.vfr`) for `tools/bench/flashes.py`, which counts flashes per switch. The tripwire's count is taken before the reads' own telling, so it still says what the title's tellings missed, phase by phase. Also in this build, changing nothing: the tripwire compares the sources of the fills done on the card (they were outside it: that is why it was silent about the heap), and the look names the static bytes nothing tells of (2.9 KB at `+0x9380000..`, still there in run 9, so not the window I closed). | Stray triangles with both tellings on too; the same kind in a capture without the owned buffer (section "The one-frame triangles" below) |
| 11 | `20261127-190544-ownbuf-11-off-dense` | `63b4ba1e2` (the same staged binary) | **no** `VICTORY_OWN_BUFFER`; `VICTORY_CAPTURE_DENSE=all`, frames `cap11` | **Do the one-frame stray triangles appear with this same binary when the buffer is not owned, and how often, counted the way run 10 was counted?** No change of code. It is also the reference without the switch from the same build for the lighting. | **None in 4,653 frames** (6 in run 10's 2,053): the owned buffer's fault. Lighting on and off alike. Frame 54 ms against 109-160 with the switch. |


### The cause of the lighting fault (measured, runs 8 and 9)

**The material heap never reached `B`.** It is 18 MiB at `+0x2d00000` of the buffer (measured, run
8's log: `base=0x236e0000 bytes=18874368 offset=0x2d00000`), in the fourth placeholder behind arenas
4 (16 MiB at `+0x1b00000`) and 5 (2 x 1 MiB at `+0x2b00000`). The processor writes materials'
constant blocks and texture slot numbers into it; it is write-combined, so the title writes nothing
back, and none of the hooks names it. With port 1 the card read the title's pages and saw it; with
`B` the card read zeros for every material made after `B` (constants zero, every texture slot 0):
skin, walls and seats black, speculars and hair left.

Evidence: (1) read, section above; (2) measured before the fix, run 4's census: 10-42 KB a frame
written there and never told; (3) measured, run 8: with the heap compared and sent up at each
submission, and nothing else changed, **the lighting is right through the whole cutscene**:
`cap8\frame-1934.png` (the two with raised hands: skin lit, where `cap7` has black skin),
`cap8\frame-2134.png` (the man's arm and the woman at the car, lit), `cap8\frame-2390.png` (the man
in the car, face lit red, the shot of the reference's `frame-3968.png` that was dark in runs 1-7),
`cap8\frame-2598.png` (the woman in the car). Sheets: `ref-vs-7.png` (before), `ref-vs-8.png`,
`ref-vs-9.png` in my scratchpad
`C:\Users\Liam\AppData\Local\Temp\claude\0a4fa67e713e57f0\be5d99b2-cf10-4962-bfba-8ecb7fa383b4\scratchpad`
(left the reference `...a055fb1c...\cap1`, right the run; `pairs.py` pairs by seconds after the
first world frame). The film runs at another pace when frames are slow, so the pairs are the same
scenes, not the same frames: **shots were compared by eye, not frame against frame.**

Why the tripwire was silent about it: the heap's `+0x2d00000..+0x3400000` are the "root-constant
sources" of `writers-buffer.md` (materials' constant blocks bound as root constant buffers). The
layer copies those as fills (`Step::Fill`, on the card from `B` since run 4), not through a refresh,
and the tripwire noted refreshes only. (**Derived**; from run 10's build on it compares the fills'
sources too.) They are **processor-written, not shader-written**, as `writers-buffer.md` 4 had
derived from a block map: run 8's look finds the title's memory and what the heap's telling took
equal there, and run 9's census names their writers.

### Run 8 (`20261127-183516-ownbuf-8-heap`, `03de6efe9`, no `being made` drops, driver threads low)

- Picture: right (above). Frame 160 ms (run 7: 109): the whole-heap compare cost **48 ms a frame**
  (19.9 tellings of 18 MiB, 358 MB looked at, median; it sent 0-61 KB a frame).
- The paths of point 4, counted over the whole run (`own buffer: beside B per frame`): title copies
  at their place out of the buffer up to 45.6 a frame (314 KB), title copies out of it on the CPU
  up to 14 a frame (104 KB), **every one with its source in the pool** (0 past the pool, in every
  line): processor bytes, which the title's memory has. **No** shader writes declared on another
  copy over the buffer's memory, **no** landing into its title memory, **no** `CopyMemory` into it
  (those kinds never appear). So none of them is a fault in the cutscene (measured); they stay
  wrong by reading for a source past the pool.
- The look (`own buffer look`, every 4 s, 74 lines): in the world nothing of the fourth placeholder
  differs from what was told any more (arena 5 0.0-0.1 KB, lagging). What stays for the whole run:
  **2.3 KB in `+0x9300000..+0x9400000` and 0.6 KB in `+0x9400000..+0x9500000`**, there from the
  menus on (behind arena 3's slices, where the identity matrices and the set-up's 48-byte ranges
  lie), and 0.4 KB in arena 1 near `+0x5a00000`. The rest lags (held pool blocks, arena 1).

### Run 9 (`20261127-184511-ownbuf-9-check`, `f414aac8b`, check run, no `being made` drops)

- Picture: right (`ref-vs-9.png`: nine pairs, every shot lit as the reference's).
- The heap by its bitmap: 80 MB looked at a frame (about 4 MB of taken groups, 20 submissions),
  **13 ms a frame** (median; most 24), never compared whole (the bitmap read as expected).
- Census, "the fourth placeholder, outside arenas 4-5", at the submissions: **0.8 KB a frame**
  (mean; run 4: 10-42), first written by the C runtime's copy, `title+0x4f96798` (in `+0x4f966a0`)
  and `title+0x4f66a2d`: stores that fell between a submission's compare and the census's, taken
  by the next submission (derived).
- **Tripwire** (reads the layer resolves, compared at each list's submission), world lines: mean
  **3.2 KB a frame**, median 1.4, most 29.6: pool blocks still held 1.9 (most 19.4), **arena 3 1.1
  (most 13.8)**, the slab tail 0.06, the fourth placeholder 0.06 (the second slab at `+0x3f00000`),
  arena 5 0.001. That is what run 4 had (0.4-2.3 KB): the heap never showed there.
- The static 2.9 KB of the look are still there: the window at `B`'s making that I closed was not
  their cause (or not their only one). **Open**; run 10's build names the bytes.

### Run 10 (`20261127-185434-ownbuf-10-reads-ab`, `63b4ba1e2`, check run, 8 s phases)

- By phase (world phases only; `own buffer check, the tripwire` and the frame line, sorted by the
  `victory_gpu::ab` lines):

  | switches on | phases | untold bytes the lists read, KB a frame (pool held / arena 3 / rest) | arenas at submission | the reads' telling |
  |---|---|---|---|---|
  | none | 8 | 2.73 (1.57 / 1.05 / 0.11) | 30 MB looked at, 6.6 ms | - |
  | `READS` | 7 | 2.79 (1.20 / 1.44 / 0.15) | 27 MB, 6.0 ms | 5.7 MB looked at, 1.6 KB sent, 1.6 ms |
  | `ARENAS_WHOLE` | 7 | 4.78 (3.03 / 1.63 / 0.12) | 72 MB, 11.9 ms | - |
  | both | 8 | 2.60 (1.30 / 1.23 / 0.06) | 74 MB, 12.8 ms | 5.8 MB, 1.3 KB sent, 1.6 ms |

  (The tripwire counts before the reads' own telling, so it does not fall with `READS`: it says
  what the title's tellings and the compares at submission missed. With `READS` those bytes then
  go up ahead of the list: 1.3-1.6 KB a frame sent.)
- **`VICTORY_OWN_BUFFER_ARENAS_WHOLE` gains nothing** (arena 3 untold with it as without) and costs
  6 ms a frame: made opt-in after the run. Derived: the bytes a list finds untold lie in a slice
  that is no longer current at the list's submission.
- **`VICTORY_OWN_BUFFER_READS` (on by default)**: every stretch of `B` a submitted list read through
  a refresh the layer left out is told at that submission, 1.6 ms a frame. Limits (read): a read
  without a length or longer than 64 KiB is told over its first 64 KiB only (225 a frame); a table
  a draw binds without going through its views again (`VICTORY_READS_ONCE`, `VICTORY_TABLE_FILL`)
  notes no read.
- The fills' sources (new in the tripwire): 1,700-1,900 fills a frame from `B`, **0.000 KB untold**.
- The look's static 2.9 KB are named: dwords `0x33160270`, `0x33160450`, ... at `+0x9390090`,
  `+0x9390270`, ... (0x1e0 apart, each the address of the next): **the free links of a pool of
  480-byte elements**, the processor's own; where told the mirror has zeros there. Not card data.
  Closed.

### The one-frame triangles (the user, relayed 18:50: "random triangles for one frame", minor)

- **Which run**: 8 or 9 was on screen (18:35-18:40, 18:45-18:50); both carry the heap's telling.
  My saved PNG frames are every 8th world frame: too coarse for a one-frame fault, so I did not look
  for it there. Run 10 and run 11 saved **every** frame small (`dense.vfr`, 480x270).
- **Seen** (measured, run 10, `cap10\dense.vfr`; strips in my scratchpad `iso10-*.png`,
  `big10-*.png`, sheet `thumbs10.png`): a large dark or green translucent wedge or fan, or a black
  quad, for exactly one frame, at frames 1696, 1860, 2085, 2181, 2253, 2375, 2484, 2486 (the man in
  the car at 2085 and 2484/2486, the car door at 2253, the two with raised hands at 1860).
- **How counted** (the same for every capture; `oneframe.py`, `thumbs.py` in my scratchpad): a frame
  with 2 % or more of the picture apart from both neighbours where those two agree, not brightening
  (the film's own flashes brighten), then judged by eye on one sheet. By that rule:

  | capture | build, switch | frames | candidates | clear stray geometry |
  |---|---|---|---|---|
  | run 10 `cap10` | `63b4ba1e2`, owned buffer on (check, A/B) | 2,053 | 69 | **6** (1696, 1860, 2085, 2253, 2484, 2486) |
  | run 11 `cap11` | **the same binary, switch off** | 4,653 | 47 | **0** |
  | `bench\flash-capture\ab1` (run `flash-ab-s-1`, 2026-11-26) | the installed build of that day, no owned buffer | 4,152 | 85 | 3 (2743, 2763, 2780: one shot) |

- **So it is the owned buffer's fault on today's build** (0 in 4,653 frames off against 6 in 2,053
  on; a like fault existed in one shot of the build of the day before, cause not known).
- **It is not what I tested**: by phase the six fall 2 with both switches off (1860, 2085), 1 with
  `ARENAS_WHOLE` alone (1696; also 2181 and 2375 outside the rule), 3 with both on (2253, 2484,
  2486), none with `READS` alone. Telling the reads the layer resolves at their submission does
  not remove it, and neither does comparing arenas 1-3 whole.
- **Not known: the cause.** What is left, by reading, none tested:
  1. Reads the reads' telling does not see: tables bound without their views being gone through
     again (no read noted), views longer than 64 KiB and root views (first 64 KiB only: the arenas'
     matrices are read by index through one view over all three slices of arena 3, 30 MiB).
  2. Pool bytes written after their block's give-back (census, run 9: 28 KB a frame, the C
     runtime's copy among the writers): told only if a resolved read names them.
  3. The compare itself: a telling sends only what differs from the mirror (the processor's side
     as last told). Where a shader wrote `B` since and the processor now stores the value the
     mirror already holds, nothing goes up and `B` keeps the shader's bytes (arena 1's top ends are
     written by both: `writers-buffer.md` 4).
  The next run I would make: one switch, in-run, that compares the **whole pool** at each submission
  (slow, a test only): if the triangles are gone in its on-phases the stale bytes are pool bytes
  (1 or 2), and the fix is the held blocks' handed-out ranges at each submission; if not, look at 3
  and at the arenas' slices that are not current.

### Run 11 (`20261127-190544-ownbuf-11-off-dense`, the same staged binary `63b4ba1e2`, switch off)

- No stray geometry (above). **Lighting, switch on against switch off on one binary**: for nine
  frames of run 10 spread over the film the nearest frame of run 11 (by a 30x30 picture) lies
  0.7-3.8 of 255 away on average, the mean brightness within 2 (`off11-vs-on10.png`: left off,
  right on; looked at: the same shots, lit alike, skin, walls and the car's inside).
- **Frame time: 54 ms with the switch off against 109 ms (run 7), 160 ms (run 8), 132-135 ms (runs
  9 and 10, check runs) with it on.** The owned buffer as built costs about twice the frame. Where
  (run 9's frame line, per frame, summed over threads): give-backs 75 ms on the title's submitting
  threads (23 MB compared, 89,000 pieces: one piece a dword), other write-backs 171 ms (3,100
  tellings, one lock for all), the batch 100 ms on the submitting thread (100,000 copies recorded
  a frame), arenas at submission 7 ms, the heap 13 ms. Not tuned by me; the lighting came first.

### State at hand-back (2026-11-27, about 19:20)

- Code: `fast/ownbuffer`, commits `03de6efe9` (the heap, whole), `f414aac8b` (the heap by its
  bitmap, span before the first telling), `63b4ba1e2` (reads told, arenas whole, tripwire over
  fills, the look's names), then the last one (arenas whole opt-in, these notes). Nothing changes
  with the switch off. The staged binary is built from the last commit.
- Defaults with `VICTORY_OWN_BUFFER=1`: `VICTORY_OWN_BUFFER_AT_SUBMIT` = `1,2,3,4,5,slabs,heap`;
  `VICTORY_OWN_BUFFER_READS` on; `VICTORY_OWN_BUFFER_ARENAS_WHOLE` off. That set ran as the
  `READS`-alone phases of run 10 (7 phases of 8 s), not as a whole run.
- **Fixed, shown by runs 8, 9, 10 against 11**: the lighting.
- **Not fixed**: the one-frame stray triangles (the owned buffer's, cause not known); the cost
  (about twice the frame).
- **Still a compare, not a moment the title names**: the heap at each submission (13 ms a frame).
  The title's stores into it are in four functions that all take the material in `rcx`
  (`+0x4f966a0`, `+0x4f96890`, `+0x4f669b0`, `+0x249a790`; read). An entry hook on each could note
  the material and its blocks be told at the next submissions (`[material+0x30]`: 16 bytes a
  block, the pointer first; sizes `word [[[material]]+0x18 + 2*i]` and `byte [[material]+0xcfd]
  * 4`; read in the decompiled C, **not checked in the disassembly**). Whether those four are every
  store into a block is **not proven** (a holder of a block's pointer can store by itself).
- Shared files I touched (small, separate places): `shadow.rs` (one line in `gpu_writes`),
  `host.rs` (one line in `run_deferred`), `host/place.rs` (two counts in `place_copy`), `watch.rs`
  (one line in `landing`), `list.rs` (one line in `copy_memory`), `apps\victory\src\run.rs` (five
  fields). Not `draw.rs`, `tablefill.rs`.
- Tests at the last commit (`diag`, `--features diagnostics`, through `cargo_slot.py`): `victory-gpu` 679 passed, 0 failed, 44 ignored; `victory-loader` 77 passed, 0 failed (the new ones: `ownbuf::tests::the_heap_is_compared_where_units_are_taken`, and the heap's sites in `own_buffer::tests::the_globals_are_the_ones_the_instructions_name`).

## STAGE 2 (second agent, 2026-11-27 night): the cost and the stray geometry, prepared without a run

No title run was made for this stage (the turn is elsewhere). Everything below is **read** or taken
from the counts of runs 8-11; what the code does is **not measured** until run 12. Commit
`af7d9011f` and the notes commit behind it; every new path is **off unless its switch is set**.

### A. The cost: what was weighed

Where the 55-80 ms a frame go (measured, run 9's frame line): 3,300 tellings a frame each take
one lock, compare and copy **on the title's threads** (give-backs 75 ms on its submitting threads,
write-backs 171 ms summed over its job threads; the times are taken from before the lock, so most
of it is the threads waiting for one another), and the batch records **100,000 copies** a frame on
the submitting thread (100 ms). The bytes are small: 3-4 MB a frame. Of the copies 89,000 are the
pool's, 17 bytes each: the pool goes up by dwords since run 6, a test that changed nothing.

1. **The title writing straight into our memory** (not built). What reading says:
   - **Card memory the processor maps is not there on this PC**: `GPU upload heap ...
     supported=false` in the logs of run 10 and of the reference run (`Host::mapped_card_memory`,
     `D3D12_HEAP_TYPE_GPU_UPLOAD`; the layer has the path already, `VICTORY_WC_BAR`). So memory the
     title writes directly is the PC's memory, and the card reads it over the bus each time: the
     installed path's 33-41 ms of card time against 23-29 ms. (With a resizable BAR switched on in
     the firmware this would be another question: the user's to decide.)
   - **The buffer cannot be split between two resources as it is used**: seven pipelines bind all
     of it for unordered access about twelve times a frame (measured earlier, `pool_cpu.rs` header,
     run `pools-map-2`), and arena 3's matrices are read by index through one view over its three
     slices. A view names one resource. The build counts asks that lie across the pool's end or the
     fifth placeholder's start (`asks with a length across ...`), to say how many there are.
   - **The processor reads parts of it** (measured, run 5's read sites): the slabs' free links, the
     identity matrices, the allocator's nodes in the pool; and the heap's writers copy a block's old
     bytes when they move it (read, `+0x4f669b0`, `+0x4f96890`). Mapped card memory is slow to read.
   - A lead, not followed: the title keeps the card's base (`[image+0x75df138]`) apart from the
     processor's (`[image+0x75df1b8]`) in at least one path (`+0x4da8e70`, `writers-buffer.md` H3).
     Whether every path does is not read.
2. **Tell less often, copy once** (built: `VICTORY_OWN_BUFFER_MARKS=1`,
   `VICTORY_OWN_BUFFER_POOL_LINES=1`). A telling is a note in a list of the thread's own part: no
   compare, no copy, no shared lock on the title's threads. At a submission the notes are taken,
   joined with what is compared there anyway (arenas, slabs, heap), and told as **one** telling on
   the submitting thread, which reads each byte once. The pool goes up by 64-byte lines, changed
   runs nearer than 256 bytes joined (`VICTORY_OWN_BUFFER_POOL_GAP`): no shader writes the pool
   (measured, `pools-map-2`), so a line or a gap of unchanged bytes is the processor's on both sides.
   **Share of the copies this removes, measured in the runs I have**: run 4 had the pool by lines
   (no joining), run 9 by dwords, both check runs, world lines averaged: the batch recorded **3,978
   copies a frame in 22 ms against 70,466 in 74 ms**, the give-backs made 310 pieces in 10.6 ms
   against 66,070 in 54.6 ms, and sent 2.07 MB against 1.16 MB. So lines alone take away 94 % of the
   copies; of the 4,000 left 3,100 are the write-backs' (one a telling) and about 1,000 the arenas',
   which joining at the submission merges where they touch. Copying only what a submission's lists read was **not** chosen as the only telling: the
   reads the layer resolves are 6,100 stretches, 6.8 MB a frame, but a read longer than 64 KiB is
   seen over its first 64 KiB only, and the card's fills are no reads; it stays what it was, a
   telling beside the others (`VICTORY_OWN_BUFFER_READS`).
3. **The material heap by its writers** (built: `VICTORY_OWN_BUFFER_HEAP_HOOKS=1`). Four entry hooks,
   byte-checked (`victory_loader::own_buffer::HEAP_WRITERS`: `+0x4f966a0`, `+0x4f96890`,
   `+0x4f669b0`, `+0x249a790`; each begins with pushes, the material in `rcx`), note the material;
   at a submission the blocks of the materials noted since the submission before the last are
   compared. The layout is now **read in the disassembly** (`+0x4f669b0`, `+0x4f966a0`): kind
   `[material]`, shader `[kind]`, `byte [shader]` constant buffers with sizes `word [[shader+0x18] +
   2*i]`, `byte [kind+0xcfd]` slots of 4 bytes, the blocks 16 bytes each at `[material+0x30]`.
   **That those four are every store into a block is not shown by reading** (any holder of a block's
   pointer can store): so a net stays, a sixteenth of the heap's taken units compared at each
   submission (all of it every 16 submissions, under a frame), told apart (`the net under the heap's
   writers`): what it sends is a store the four did not make, plus the stores that fall between a
   writer's entry and the submission. A net that sends nothing over a run is the proof.

**Choice: 2 and 3 together**, because they take the work off the title's threads and the lock out of
the write-back path without moving a byte the card reads out of the card's memory, and because 1
cannot keep the card's reads in the card's memory on this PC. What 2 leaves on the submitting
thread, by the counts: about 23 MB a frame of pool blocks compared (the same blocks are named again
at each give-back while held), 30 MB of arenas, a few MB a frame of the heap with 3; expected under
15 ms a frame, **not measured**. If the pool's 23 MB matter, the next cut is the holder's top
(`writers-buffer.md` H4: compare `[top, end)` of a held block only).

| what | run 9, dwords (measured, world mean) | run 4, lines (measured) | with 2 and 3 (expected, not measured) |
|---|---|---|---|
| title's threads, give-backs | 54.6 ms a frame, 66,070 pieces | 10.6 ms, 310 pieces | notes only |
| title's threads, write-backs | 130 ms summed, one lock | 78 ms summed, one lock | notes only, a lock per thread's part |
| submitting thread, batch | 74 ms, 70,466 copies | 22 ms, 3,978 copies | one joined telling; under 4,000 copies |
| heap | 13 ms (80 MB compared) | (not told then) | the noted blocks and a sixteenth of the taken units |

(The 75, 171 and 100 ms of my first report were single late lines of run 9; these are means over
its world lines.)

### B. The stray geometry: what reading closed, and the switches

- **Tables bound without their views gone through again: closed, not a hole.** `VICTORY_READS_ONCE`
  and `VICTORY_OWN_TABLES_ONCE` skip a view only when **the same list** went through it before with
  nothing changed since (read, `listcost.rs` header, `draw.rs` 4748, 5967); that first pass noted
  the read, and the reads are told at the list's submission. Constant buffers in tables are fills
  (out of the pool on the processor at the submission, past it on the card from `B`: 0.000 KB of
  their sources untold in run 10).
- **Views past 64 KiB: open, and the likeliest.** The tripwire's arena 3 bytes all lie at
  `+0x7580000..`, the first 64 KiB of arena 3's first slice: that is where a read of the view over
  all three slices is cut, so the same staleness further in is neither seen nor told (derived).
  Arena 3 is the matrices. Why they are stale: the title's processor moves to the next slice while
  lists that read the one it left are still to be submitted, and what it handed out of that slice
  after our last look goes up only with the bulk write-back, a job nothing waits for (derived).
  Switches: `VICTORY_OWN_BUFFER_ARENAS_LEFT=1` (the slice an arena has just left is compared whole
  at the first submission behind the change, told apart: what it sends is what was missing),
  `VICTORY_OWN_BUFFER_ARENAS_WHOLE=1` (run 10), `VICTORY_OWN_BUFFER_READS_FULL=1` (a read with a
  length is told over its first 1 MiB).
- **Pool bytes late**: `VICTORY_OWN_BUFFER_POOL_WHOLE=1` (the whole pool compared at each
  submission behind every other telling, told apart: what it sends is what was missing; 27 MB a
  submission, a test).
- **The mirror compare skipping a store: it can happen, but only where shaders write.** A telling
  sends what differs from the mirror (the processor's side as last told). If a shader wrote `B` at
  an address since and the processor now stores the bytes the mirror already holds there, the
  title's memory does not change, nothing goes up, `B` keeps the shader's bytes; on the console the
  store lands. Not in the pool or the heap (no shader writes them); in the arenas' top ends it can
  (arena 1's are written by both, `writers-buffer.md` 4), a slice coming round every second or
  third frame with much the same bytes (derived). Switch: `VICTORY_OWN_BUFFER_FORCE=1`: the ranges
  the title writes back one by one right after writing them go up whatever the mirror holds (they
  are 128-byte aligned allocations the processor just wrote: read, `writers-buffer.md` 2.1), and so
  does what an arena handed out since the last submission. Its line counts the bytes it sent in
  lines the mirror held already (run 9: write-backs looked at 0.79 MB a frame and sent 0.69, so
  about 0.1 MB a frame was left by the compare).
- **A check that does not wait for six events a run**: `VICTORY_OWN_BUFFER_VERIFY=1`. Behind each
  batch's uploads the card copies the stretches the submitted lists read (4 MiB a submission at
  most) out of `B` into a buffer of ours; when the card has run the batch they are compared with
  what the mirror held. In the pool and the heap any difference is a fault of ours (an upload that
  did not arrive, or out of order) and is named; elsewhere it is counted by part (a shader's bytes
  are expected there). `VICTORY_OWN_BUFFER_CHECK=reads` is the tripwire without the census (no
  write watch on the buffer, so the frame is not slowed by it).

### Run 12, as I want it (one run; written before it is made)

```
VICTORY_OWN_BUFFER=1  VICTORY_OWN_BUFFER_CHECK=reads  VICTORY_OWN_BUFFER_VERIFY=1
VICTORY_CAPTURE=<cap12>  VICTORY_CAPTURE_WORLD=1  VICTORY_CAPTURE_DENSE=all
VICTORY_AB=6,VICTORY_OWN_BUFFER_MARKS+VICTORY_OWN_BUFFER_POOL_LINES+VICTORY_OWN_BUFFER_HEAP_HOOKS,VICTORY_OWN_BUFFER_POOL_WHOLE,VICTORY_OWN_BUFFER_READS_FULL+VICTORY_OWN_BUFFER_ARENAS_WHOLE+VICTORY_OWN_BUFFER_ARENAS_LEFT,VICTORY_OWN_BUFFER_FORCE
```

Four switches, 16 sets of 6 s, 96 s a round, about 2.4 rounds in the world.

| bit | switches | what its phases answer |
|---|---|---|
| 0 | `MARKS+POOL_LINES+HEAP_HOOKS` | **A**: frame ms and the per-kind ms of the frame line with it against without it, in the phases where bits 1-3 are off (2-3 phases of 6 s a side); copies a batch; whether `verify` stays at 0 in the pool and the heap with it (the new path's uploads arrive); what the heap's net sends (0 is the proof for the four writers) |
| 1 | `POOL_WHOLE` | what the whole-pool compare sends a frame (pool bytes every other telling missed); stray frames with it against without |
| 2 | `READS_FULL+ARENAS_WHOLE+ARENAS_LEFT` | what the left slices send a frame; whether the tripwire's arena 3 goes to 0; stray frames |
| 3 | `FORCE` | bytes sent in lines the mirror held; stray frames |

Over the whole run: `verify` by part (the pool and the heap must be 0), what the lists read by part
(what the card reads of which part: decides what could ever be mapped), asks across the parts.
Stray frames are counted as in run 10 (`oneframe.py`, `thumbs.py`), by phase. **Limits known
beforehand**: with about 6 stray frames a run, a switch that removes them all shows 0 against
about 3: weak by itself; the counts of what each switch sent are the stronger evidence. The
`POOL_WHOLE` phases are slow (27 MB a submission). The staged binary is new: its first runs' times
are disturbed (`drivercomp.md`); the comparison is inside the run.

## STAGE 3 (second agent, 2026-11-27 late): card memory the processor maps, and writing straight into it

The PC was restarted at 20:42 with Resizable BAR on. No title run was made for this stage.

### 1. Is it there now (measured, no title)

- The default device: `CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS16)` gives
  `DynamicDepthBiasSupported=1 GPUUploadHeapSupported=1` (`scratchpad\gpuupload.py`, a device and one
  question). Before the restart the layer logged `supported=false` (run 10, the reference run).
- Through the layer's own device (`ownbuf::tests::card_memory_the_processor_maps`, ignored, run with
  `--ignored --nocapture`): `GPU upload heap supported: true`; a buffer of 182,452,224 bytes with
  unordered access made (`heap type 5 ... flags 0x4`), mapped at `0x1581e2e0000` (above 4 GiB, on a
  64 KiB border); the card copied out of it what the processor wrote, and the processor read
  through the mapping what the card copied into it (both true); and **as `B` is made** (`make_as`:
  a heap of that kind, buffers only, a buffer placed in it with unordered access, mapped): made.
- A compute program of the script's own (`scratchpad\gpuupload_uav.py`, a root unordered-access view
  on a 16 MiB buffer in that heap, state COMMON): the shader **read what the processor wrote through
  the mapping and wrote it back changed, and the processor read the shader's words through the
  mapping** (`[7, 10, 13, 16]` wanted and got). The card copied into the buffer and the processor
  read that too. (A first try passed flag 8 for unordered access by mistake and creation still
  succeeded: creation alone proves nothing, the shader's write does.)
- **What the processor's access costs here** (two measurements, a script with numpy and the Rust
  test):

  | | through the mapping | the PC's own memory |
  |---|---|---|
  | writes in a row | 2.7-21 GB/s | 7 GB/s |
  | 100,000 stores of 64 bytes at scattered places | 0.3 ms | the same order |
  | **reads in a row** | **13-42 MB/s** | GB/s |
  | **a read of 8 bytes at a scattered place** | **0.8-3.4 us** | 0.01-0.02 us |
  | a read of 256 bytes | 7 us | |

  Writing is free; **reading is about five hundred times slower**: 1 MB read a frame is 24-77 ms.

### 2. What the documentation says (read; quotes are the pages')

- `https://microsoft.github.io/DirectX-Specs/d3d/D3D12GPUUploadHeaps.html`: "the page property for
  GPU upload heaps is the same as upload heaps, which is D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE"; on
  a discrete card the pool is `D3D12_MEMORY_POOL_L1`; "We usually do not want to read any of this
  memory back from GPU, because such reads are inefficient"; "Use the resource directly, you do not
  necessarily need to copy the resource to another resource with a default heap"; "GPU upload heaps
  can be used only if GPUUploadHeapSupported is true"; shared heap flags are not supported; over
  budget "we may have to fall back to system memory, which can lead to performance regression".
- `https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_heap_type`: the rule
  "must be created with ... GENERIC_READ and cannot be changed away from this" is stated for
  `UPLOAD` only; the page has no entry of its own for `GPU_UPLOAD`.
- `https://devblogs.microsoft.com/directx/agility-sdk-1-613-0/`: needs "Windows 11 Insider Preview
  Build 26080 or later" (this PC: 26300).
- **Not stated in any of them**: which states and flags a buffer there may have (unordered access
  above all), alignment, placed resources, the mapping's address. Those are measured above instead.

### 3. Built now, off unless set: `B` in that memory, tellings written straight into it

- `VICTORY_OWN_BUFFER_MAPPED=1` (read once, when `B` is made): `B`'s heap is of that kind and `B` is
  mapped for good. If the heap or the mapping is refused, `B` is made in the card's own memory as
  before and a line says so. Everything else is unchanged: lookups, shaders' writes, the fills from
  `B`, the batch.
- `VICTORY_OWN_BUFFER_DIRECT=1` (changes while the title runs; acts only with a mapped `B`): a
  telling copies the runs that changed **from the mirror straight into the mapping**: no upload
  memory, no copy command, no batch for them. The mirror and the compare stay (the title still
  writes its own pages); only the way up changes. A telling goes the old way while something told
  earlier still waits for its copy on the card, unsent or in a batch the card has not run (that
  copy would land behind the direct write and put older bytes over it): so after a change from
  copies to direct in a run, the first tellings still copy.
- What changes beside the cost (derived): the bytes are in `B` when told, not behind the lists
  already sent. That is the console's order and the installed in-place path's; run 11 (in place, no
  stray geometry in 4,653 frames) is the evidence that the title's own rules cover it. `VERIFY`
  checks it in the run.
- This is **not yet the end state** the user named (the title's own stores landing in the card's
  memory, no mirror): it is the step that needs no patch of the title and no reader gone.

### 4. The end state: what it takes (read; nothing built)

- **Where the title takes the buffer's bases** (`tools/title/riprefs.py` over the image; list in
  `scratchpad\baserefs.txt`): **55 instructions** name the seven globals. `+0x1e86440` writes the
  pool's base `[+0x75df140]` and **the card's base `[+0x75df138]`** from one register (`+0x1e86513`,
  `+0x1e8651a`), the fourth and fifth placeholders' bases from two more (`+0x1e86547`,
  `+0x1e86578`); a routine of its own, `+0x247ac20(rcx)`, writes **the processor's base
  `[+0x75df1b8]`**. The users take offsets (`sub reg, [+0x75df1b8]`, `sub reg, [+0x75df140]`, some
  with the base's low dword only) and build the card's address as `[+0x75df138]` + offset
  (`+0x378fb`/`+0x37901`, `+0x4c13b`/`+0x4c141`). So the title already keeps the two bases apart
  and reaches the card through offsets: redirecting the processor's side is a handful of stores,
  **if** everything derived inside `+0x1e86440` from its registers follows (not read to the end).
- **What ties the parts together** (derived): the arenas align and index by the offset from the
  pool's base (`writers-buffer.md` 2.1) and shaders index the whole buffer, so pool, fourth and
  fifth placeholder move as one; and the pool's records are descriptor slots numbered from the view
  heap's base in the placeholders below it (`(address - [image+0xa943aa8]) >> 5`; the pool is slots
  360,448-1,245,183), so those placeholders must stay at the same distance below the pool: either
  the whole reservation lies in the mapping (the layer's and the title's reads of descriptor
  records would cross the bus), or they are PC memory mapped just below the address the driver
  chose for the mapping (possible only if that range is free; not tried).
- **The title's records hold 47 or 48 bits of address** (read, `descriptor.rs` `constant_words`,
  `book.rs` `decode`), so an address above 4 GiB fits them; whether the title's own code cuts an
  address of this buffer to 32 bits anywhere is **not read** (it asks for 32-bit memory).
- **The readers, at 0.8-3.4 us a load.** The title's: the M13 list (`re_notes/gfxalloc.md`: slab
  free links, the frame pool's nodes, the matrix pools' links, and processor data read back:
  matrices, arena 1's lower part, arena 2), counted in pages a frame only. **The layer's own, which
  that list does not have**: fills out of the pool on the processor, 600-2,100 a frame, 0.2-0.7 MB
  (measured, runs 7-10); title copies out of the pool, 250-420 KB a frame (run 8); the title's
  tables' records read by the translator (not counted); the telling's own compare (gone with the
  mirror). At 13-42 MB/s each megabyte read a frame is 24-77 ms, so **the pool cannot lie in mapped
  memory before the layer stops reading it on the processor**.
- **Order of work I would take** (derived): (1) the layer's own reads of the pool off the processor
  (records taken at the fill, which the binding-by-holder work does; fills and copies out of the
  pool done on the card from `B`, as `card_fill` and `card_copy` already do past the pool); (2) the
  allocators' bookkeeping out of the buffer (M13, `fast/gfxalloc`); (3) the title's readers of its
  own data (arena 2, the matrices) patched or given a processor-side copy; (4) the bases
  redirected and the lower placeholders placed; (5) the mirror, the tellings and the hooks removed.
- **The count that is missing** (reads of the buffer per site per frame): `VICTORY_READ_SITES=owned`
  guards the buffer past its pool; `VICTORY_OWN_BUFFER_READ_SITES_POOL=1` (new) adds the pool, and
  the diagnostic's line then also says how many pages the layer's own code touches there. Pages per
  site per frame, not reads; it slows the frames it guards, so it runs in a window of its own
  (`VICTORY_READ_SITES_AT`, `_FRAMES`).

### 5. The runs I want now

**Run 12 as planned above, on `B` in the card's own memory** (not mapped): its answers on the cost
and on the stray geometry are not put on a kind of resource no title run has used here.

**Run 13 right behind it, `B` mapped**:

```
VICTORY_OWN_BUFFER=1  VICTORY_OWN_BUFFER_MAPPED=1
VICTORY_OWN_BUFFER_CHECK=reads  VICTORY_OWN_BUFFER_VERIFY=1
VICTORY_CAPTURE=<cap13>  VICTORY_CAPTURE_WORLD=1  VICTORY_CAPTURE_DENSE=all
VICTORY_AB=8,VICTORY_OWN_BUFFER_MARKS+VICTORY_OWN_BUFFER_POOL_LINES+VICTORY_OWN_BUFFER_HEAP_HOOKS,VICTORY_OWN_BUFFER_DIRECT
VICTORY_READ_SITES=owned  VICTORY_OWN_BUFFER_READ_SITES_POOL=1  VICTORY_READ_SITES_AT=225  VICTORY_READ_SITES_FRAMES=40
(and the switch run 12 named for the stray geometry, set for the whole run, if it named one)
```

Two switches, four sets of 8 s, 32 s a round, seven rounds in the world:

| set | what it is | what it answers |
|---|---|---|
| neither | stage 1: each telling compares and copies where made, copies on the card | the base, on a mapped `B` |
| notes | stage 2: notes, lines, the heap's writers, copies on the card | the same question as run 12's bit 0, now on a mapped `B` |
| direct | tellings where made, written straight into `B` | what the copies on the card cost |
| both | notes joined at the submission and written straight into `B` | the cheapest telling there is before the title writes it itself |

Over the run: frame ms by set (and against run 12's sets of the same switches: mapped against the
card's own memory, across two runs, so only a large difference counts); `verify` by part (0 in the
pool and the heap, with direct too); stray frames by set; the read sites' window at 225 s (behind
the rounds that count): pages a frame per site, the pool with them. **Decided by frame time and
captured frames only.** If the mapped `B` shows a wrong picture or loses the device, run 13 says so
and run 12 stands.

## STAGE 4 (second agent, 2026-11-27, 22:00): the layer's own processor reads of the buffer

No title run was made for this stage. Counts are from run 10's log (`ownbuf-10-reads-ab`, lines of
its later 60 %: median, and 10th to 90th percentile in brackets) unless another run is named.

### 1. Where the layer's processor reads bytes of the buffer

What makes the pool special (**measured**, run 10's start lines; **read**, `rootcb.rs`, `pool_cpu.rs`):
the title's view heap starts at `0x292d0000` and has 1,245,184 slots of 32 bytes; the pool is its
slots 360,448-1,245,183. The title's tables are blocks of its frame allocator, so **a table's
records lie in the pool**, beside the constants the records name. The host's view heap reaches the
title's slot 720,000, so the lower 11 MiB of the pool are also "the title's own slots".

| # | where (file, function) | a frame | why it reads |
|---|---|---|---|
| 1 | `host.rs` `HostList::root_constants_held` makes `Step::Fill`; `run_deferred` does it with `copy_mapped` at the submission (worker threads with wide fills; at the recording with `VICTORY_POOL_EARLY` or `VICTORY_ROOT_EARLY`). Asked by `draw.rs` `State::table_constant` and the rest table (line 2446) | out of the pool 1,262 fills [691-1,915] (**measured**), 136-381 KB (**measured** in `p1-census` and `next-all` of 27 Nov, 330-2,180 copies there); past the pool 2,007 [290-2,769], 595 KB [104-916], **on the card since stage 1** | a table's constant buffer is bound as a root constant buffer view (form 1, installed): its address must lie on 256 bytes and what a shader reads past its size must be zeros, so each is copied into the list's upload memory |
| 2 | the other makers of `Step::Fill`: `defer_constants` (`draw.rs` 4401, 4880, 5006: a constant buffer a slot shows), `fill_scratch`/`defer_fill` (`draw.rs` 1151: a root view off its alignment), `defer_fill_buffer` (`list.rs` 1546) | inside row 1's count of fills out of the pool; their share was **not counted apart** (the new line does) | the same copy, for a view in a slot or a root view |
| 3 | title copies with a source in the buffer: `host.rs` `run_deferred` `Step::Copy`, and `host/place.rs` `Placed::prepare` | 6.0 of 36.7 KB on the processor and 18.8 of 157.7 KB at their place (run 8: 32-46 and 6-14, 250-420 KB); **all out of the pool** | the title's own `CopyBufferRegion` from a frame block; the layer takes the source's bytes from title memory |
| 4 | port 2, `descriptor.rs` `sync_heaps` (`changes_in_place`) | 50,206 slots told [22,441-63,801], each record read and compared, 0.6 ms; 16 pages read whole by the fallback (64 KB) | the title's six patched stores say which slot changed, not what was stored |
| 5 | tables at draws: `draw.rs` `State::tables` (4703, 4868, 5066), `still_shown`, `own_table`; `descriptor::record_at`, `descriptor::view`; `tablefill.rs` `note_now`, `note_from` | 3,770 tables asked, 2,721 made with 17,889 slots [5,036-25,431]; 46,725 buffer views and 29,293 texture views gone through (31,630 and about 20,000 skipped) | 12 bytes of each record (the layer's tag, index, generation) to find the view a slot shows |
| 6 | the tellings' compare (`ownbuf.rs` `changed_runs`) | looked at: give-backs 16.3 MB, bulk write-back 17.1 MB, arenas 30.1 MB, material heap 35.8 MB, lists' reads 7.2 MB | to find what the title changed; **gone with the mirror** |
| 7 | `draw.rs` `State::rectangles` (`defer_host_read`, `read_into`) | not counted | a rectangle list's vertices are expanded on the processor |
| 8 | `texture.rs` 789 (`ownbuf::texture_read`) | 0 (no line in run 10) | a texture upload out of the buffer |

Not processor reads: exact copies of ranges in the buffer (`shadow::exact`, 387 asked, 133 made a
frame) are taken from `B` on the card (`from_owned`); refreshes of `B` are left out (`is_owned`).
Diagnostics only: tripwire, census, look, verify, `slots_text`, `print_4k`, `describe`, the read
sites. The layer's stores into the buffer (`queue.rs` `cpu_wrote`, `watch.rs` landing) are writes.

How many of rows 4 and 5 fall on pool addresses and how many on the heap's lower 11.5 MiB is **not
counted**; `VICTORY_OWN_BUFFER_READ_SITES_POOL=1` gives the layer's pages in the pool (run 13).

What it would cost through the bus (**derived** from stage 3's 7 us for 256 bytes and 0.8-3.4 us
for a load): row 1 about 9 ms a frame, row 4 40-170 ms, row 5 14-61 ms for the made slots alone. So
rows 4 and 5, not the fills, are what forbids a mapped pool first.

### 2. What replaces each read

- **Row 1, built: `VICTORY_OWN_BUFFER_FILLS_CARD=1`.** A fill out of the pool is a copy from `B`
  on the card in the batch ahead of the submission's lists, as fills past the pool already are; its
  source is told at that submission first (`take_batch`), and the tripwire compares it. Row 2's
  `defer_constants` fills stay on the processor (`FillTo::Slot` is not a buffer the batch writes).
- **Row 1, the end: no copy.** A constant buffer becomes an address in `B`. **Needed from P4**:
  the translation that reads constants as raw bytes (form 2, or port 5) in a library built for it,
  because the title allocates constants on 16 bytes (**read**, `writers-buffer.md`; the new line
  counts those on 256 and off 16) and form 1 needs 256. **Needed in the layer**: the bind through
  `B`'s read path (`read_by`, `B`'s state in that list), not `rootcb::placed` as it stands, which
  only keeps the buffer alive; and the copy kept where a shader reads past the buffer's size (470 a
  frame in run 10). Not built: it changes the translation and cannot be checked without a run.
- **Root constants, the answer asked for.** Nearly all fills out of the pool are root constants:
  1,262 fills a frame in run 10 against 330-2,180 root constants' copies out of the pool in the two
  runs that counted them (**derived**, across runs; the new line counts both in one run). The title
  has the values in processor memory at the store in three of four writers (**read**,
  `writers-buffer.md` 116-119, 268-270): `+0x4d9f200` (source `r12`, size `r14`, destination `rbx`
  at `+0x4d9f272`), `+0x4d9f510` (source `r15`, size `rbx`, destination `r14` at `+0x4d9f551`),
  `+0x378c0` (`memcpy` at `+0x378f6`, source `r8`, size `r9`). The fourth, `+0x248d6d0`, lets a
  callback write the destination: there is no source, only `+0x4da8e70`'s entry (offset in `r9d`,
  size at `[rsp+0x28]`). A record kept at those stores would cost a second copy of 136-381 KB a
  frame on the title's threads; with P4 none is needed, so I would not build it.
- **Row 3, built: `VICTORY_OWN_BUFFER_COPIES_CARD=1`.** A title copy whose source lies in the
  buffer is done on the card from `B` at its place in the list (`place.rs` `shaders_own`).
- **Rows 4 and 5: a record kept where it is written.** This is `fast/bindholders` (host descriptors
  made at the filler `+0x4d9efd0`/`+0x4eec8e0`, a table bound as a run) and `VICTORY_TABLE_FILL`; I
  build nothing there. **What the end state asks of them** (**read**, `bindholders.rs` 556 at the
  fill and 179 at a bind; `tablefill.rs` 279, 318, 328): they read the 32 bytes back out of the
  table, which is the pool. The filler copies each record from its holder (pointer at the holder's
  `+0x18` or `+0x38`; `bindholders.rs` 788 reads it there in its check), so the same bytes are in
  processor memory at the fill; and the check at a bind must compare a kept value, not the
  table's. Port 2's stores must hand over the value they store.
- **Row 6**: gone with the mirror. **Row 7**: a card-side expansion or a kept copy; count it first.

### 3. Showing the cost in a run

- **Run 13 gets one more variable: `VICTORY_OWN_BUFFER_BUS_PROBE=250-262`** (seconds since `B` was
  made; acts only with a mapped `B`). In that window every read of rows 1 to 3 that the processor
  makes is made once more **through `B`'s mapping**, timed, compared with the title's bytes and
  thrown away. The picture cannot depend on it. The frames of that window are slower, so the two
  phases it overlaps are left out of the sets' times; it lies behind the read sites' window (225 s),
  which lies behind the rounds that count. Its line gives KB and ms a frame, MB/s, us a read, and
  the KB that differed (meaningful in the direct sets only: with copies the mapping lags a batch).
- **Not offered: reading the fills from the mapping for real.** `run_deferred` runs ahead of
  `take_batch` (**read**, `host.rs` 6566, 6651), so with notes the mapping lacks the bytes when the
  fill reads; the picture would change.
- **Run 14: `VICTORY_AB=8,VICTORY_OWN_BUFFER_FILLS_CARD+VICTORY_OWN_BUFFER_COPIES_CARD`** on the
  base run 13 chooses, with `VICTORY_OWN_BUFFER_CHECK=reads`, `VERIFY` and the dense capture. Not in
  run 13: a third bit would halve the rounds of its four sets.
- Without any switch, runs 12 and 13 now print the bytes of the fills out of the pool, the root
  constants' share of them and their alignment.
- **Staged for runs 12 and 13**: `%LOCALAPPDATA%\DexNom Runtime\bench\ownbuffer-exe\victory.exe`
  is built from `0ade337a1` (diag, diagnostics). `victory-gpu` 687 passed, `victory-loader` 77
  passed, the check without diagnostics has no error. Nothing of this stage has run in the title.

### 4. The end state as I now see it

1. **Mapped card memory the title writes into**: one buffer `B` in a GPU upload heap, all 174 MB in
   one piece (arenas and shaders index from the pool's base). Written and never read back by the
   title: the pool's constants and tables, arenas 4 and 5 and the material heap (write-combined on
   the console; their bookkeeping lies outside, `gfxalloc.md`).
2. **Must stay ordinary memory, or lose its reader**: the view heap's lower 11.5 MiB (the layer's
   records, at the same distance below the pool); in the buffer, what the title's processor reads:
   the slab pools' free links, the frame pool's 0x18-byte nodes (`+0x4e9b480`, `+0x50b8970`), the
   matrix pools' links (`+0x1f95ff0`, `+0x26785e0`), and data read back (`+0x3261fd0`, `+0x21f9b10`,
   `+0x4eea460`; `+0x51fc252` may read what shaders wrote).
3. **Open**: the fifth placeholder cannot simply stay ordinary memory beside a mapped pool, because
   offsets are taken from one processor base (`[+0x75df1b8]`) and shaders index the whole buffer.
   Either every reader in it is patched or moved (M13 and the readers of item 2), or those ranges
   keep today's mirror and telling. Per-site reads a frame decide (run 13's read sites).
4. **Title patches**: in `+0x1e86440` the stores of the pool's base (`+0x1e86513`), the fourth and
   fifth placeholders' bases (`+0x1e86547`, `+0x1e86578`), and `+0x247ac20`'s store of the
   processor's base `[+0x75df1b8]`, all to `B`'s mapping; the card's base `[+0x75df138]`
   (`+0x1e8651a`) stays, so the records' 47-48-bit card addresses and the layer's lookup do not
   change. **Unread**: the rest of `+0x1e86440` (what else it derives from those registers, and the
   title's own commit of the old range) and every allocator object that keeps an absolute pointer.
5. **Address width**: the mapping lay at `0x1581e2e0000`. Users that subtract the base's low dword
   stay right (174 MB is below 4 GiB, **derived**). Whether any code keeps a processor pointer of
   the buffer in 32 bits is **not read**. Cheapest test: the title's buffer as ordinary memory
   placed above 4 GiB, today's design otherwise, one run.
6. **M13 allocators that matter for cost**: the three that keep bookkeeping in the buffer (item 2);
   every allocation or release there is a load of 0.8-3.4 us. The arena allocator and the material
   heap do not matter.
7. **Order, and what each step needs measured first**: (a) runs 12 and 13: mapped `B` and direct
   tellings by frame time and frames, the bus probe, pages per site with the pool; (b) run 14: the
   fills and copies on the card; (c) records kept at the fill and at port 2's stores
   (`fast/bindholders`), until the layer's pages in the pool read 0; (d) the address-width run;
   (e) M13, until no title site reads the pool or the fourth placeholder; (f) the readers of the
   fifth placeholder, by their counts; (g) the bases redirected, pool and fourth placeholder's
   writers first, judged by frame time and captured frames against run 11 (no mirror is left to
   verify against, and the read census must be made before, on ordinary memory); (h) the mirror,
   the tellings, the compare and the hooks removed.

### 5. Before the turn: the user's direction, and what is prepared (2026-11-27, 23:00)

- **The user, relayed**: "lets def keep investiagtign that, even iif 12 and 13 are slow, keep
  optimzing". So a slow run 12 or 13 is the start of the next step, not a verdict: say where the
  time goes (by thread and by kind), remove the largest item, measure again. The turn goes on past
  run 13 while a run still answers a question. **Stop**: when no run is needed, or when what is
  left is another branch's work (the table records of `fast/bindholders`, P4's raw constant views,
  M13's allocators) and nothing of mine; then name which one the next gain waits for and how large
  it was measured. "An hour without progress" holds for a fault I cannot place only.
- **Run 13 also records four timelines** (`VICTORY_TIMELINE=168+176+184+192,8,<file>`, 8 frames
  each, aimed at the middle of four phases in a row, one of each set): threads' work and waits per
  frame by set. The timeline binds the title's wait imports for the whole run, so run 13's times
  compare within the run; run 12 stays without it, as agreed.
- **Side request (plan item V7, the picture "looks low resolution ... skin mainly")**: the frames
  `VICTORY_CAPTURE` saves are every other pixel of every other row (**read**, `capture.rs`
  `save_as`: half size, not averaged), too small for skin. New, small, in `capture.rs` (shared):
  `VICTORY_CAPTURE_FULL=<seconds of the world>,..` saves the first frame saved at or after each
  second once more at full size (`full-<frame>-<second>s.png`), its file made by a thread of its
  own. Runs 12 to 14 carry `15,20,40,45,70,75,98,121,126,131,136,151,196,206` (shots with skin near
  the camera in `cap11` by its contact sheet, and 98 s, the shot of `cap11`'s frame 3937). My runs
  have no phase with the owned buffer off, so these frames are with it on.
- **Tools beside the repository** (scratchpad): `go.py <run>` starts a run with the settings
  written here; `after.py <run folder> --skip 250-262` gives frame time by set over the world's
  phases, whether the run is a measurement, and the last verify, tripwire, fills and probe lines.

### 6. Run 12, first try (`20261128-002811-ownbuf-12-cost-stray`, `0ade337a1`): no result

The title exited 61 s after the start, before the world (code 0xC0000005). Two things, both placed:

- **The pipeline library was rejected at the start** (`The blob provided was created for a
  different version of the driver`, 0x887E0002), an empty one was started and saved. The harness
  points a run at the installed cache unless `VICTORY_CACHE_DIR` says otherwise, so **this run wrote
  into the installed `cache\pipelines`**: `host-pipelines.bin` (580 MB before, 22 MB now),
  `early-pipelines.txt`, `slow-pipelines.txt`, all at 00:29:00. Reported to the orchestrator at
  once. **Measured** afterwards (`scratchpad\libcheck.py`, `CreatePipelineLibrary` on a file's
  bytes, writes nothing): the libraries of `cache-cbv` and `cache-rootcb` (26 Nov) are rejected with
  the same code, the one `bindholders-exe\cache-own` made after the restart of 20:42 is accepted.
  So libraries from before that restart are dead on this device; the installed one was not tested
  itself before it was replaced. **From here on every run of mine names a cache of its own.**
- **The crash** (`VCRUNTIME140.dll+0x1b0ea`, a copy of 4 MiB reading past mapped memory, 0.15 s
  after the first phase with `VICTORY_OWN_BUFFER_FORCE` alone began): a forced telling at the
  submission names the arenas' fresh parts, which do not come in the order of their addresses
  (**read**, `at_submission`); `changed_runs` joined a run to one that lay behind it and gave it a
  length below zero, and `put` copied past the mirror's end (the fault address fits the end of a
  182,452,224-byte block). **Fixed in source**: a run is joined only to one that begins at or
  before it (the compared path too, which had the same condition), and a run past the mirror is
  refused and counted; test `runs_out_of_address_order_are_not_joined_backwards`. Not yet shown
  fixed by a run.
- Tests after the fix: a first pass had two failures outside this work
  (`timeline::report::tests::real_waits_are_recorded_with_who_ended_them`,
  `watch::tests::what_the_kernel_writes_through_is_not_guarded_for_another_view`, both timing tests,
  other agents' compilers running); the second pass had none (`victory-gpu` 688, `victory-loader`
  77).
- **Where the harness takes the installed cache** (**read**, `tools/bench/bench.py`, `run()`): line
  621 `state, cache = install / "state", install / "cache"` and line 637
  `"VICTORY_CACHE_DIR": str(cache)` in the environment it starts the title with; only an
  `--env VICTORY_CACHE_DIR=<folder>` given to the run overrides it (the `--env` pairs are applied
  after). A run of a binary other than the installed one that gives none reads and may write the
  installed cache.
- **The runs' own cache** (allowed by the orchestrator, 2026-11-28 00:55):
  `%LOCALAPPDATA%\DexNom Runtime\bench\ownbuffer-exe\cache-own`, a copy of the installed cache's
  `images`, `shaders`, `prepared-shaders.txt`, `known-pipelines.bin` and `known-shaders.bin`, and of
  the library and lists (`host-pipelines.bin`, `warm-*.txt`, `early-pipelines.txt`,
  `slow-pipelines.txt`) of `bindholders-exe\cache-own`, which were made after the restart; then the
  warm step (`scratchpad\warm_own.py`, the staged binary's `warm --jobs 4 --used`) through the
  machine queue. `go.py` gives every run that folder and refuses to start without a library there.

### 7. Run 12, second try (`20261128-012342-ownbuf-12b-cost-stray`, `5db906e6b`): not a measurement

- The warm step before it: `83619 pipelines known, 3255 made before (29052ceff9eaa572), 0 bad; 8 to
  make`, 8 made in 11 s, 8 in the library (0 not saved): the same set as `bindholders`' library.
- The run went to its end (no crash in the forced phases: phases 8-15, 24-31 ran; **the fix held
  in this run**), library `loaded bytes=293547368`, last line `host pipeline library saved bytes=0
  early=3263 made=0 loaded=3246 started_early=3259 slow_loads=953 slow_loads_ms=375014`.
- **Not a time or picture result**: 24 lines with `being made` drops in the world (up to 802 draws)
  and the driver's background threads at 730 ms of processor a frame. No pipeline was made
  (`made=0`), but 953 loads from the library were slow: the library had been warmed by another
  binary (`bindholders-exe\victory.exe`), and the driver compiles again for a program it has not
  seen (**derived** from `bindholders`' own first run after its warm, `bh-check`: `slow_loads=566`,
  then 14 and 3 in its later runs; `rootlayout.md` section 7: the warm step "fills the staged
  binary's driver cache").
- **Run 12, third try, is the same run** (same purpose and settings as written in stage 2 and
  stage 3), now that this binary has loaded every pipeline once. If it still logs `being made` in
  the world it is again no result and the warm is run in full for this binary.

### 8. Run 12, third try (`20261128-013007-ownbuf-12c-cost-stray`, `5db906e6b`), and run 13 as it starts

- **12c**: no `being made` line in the world (4 before it); `host pipeline library saved bytes=0
  early=3263 made=0 loaded=3245 started_early=3252 slow_loads=43 slow_loads_ms=15246`. **But the
  driver's background threads ran at about three cores to the end** (600 s of processor in a run of
  234 s; the log's line every minute: 137 s, 340 s, 542 s since the start), so by the rule **its
  times are not measurements**. `bindholders`' runs after the restart show what to expect: 613, 535,
  479, 566, 325, 158, 109, 38 s of it a run, quiet after about 2,800 s in all; this binary has had
  1,270 s in two runs. The picture, the verifier and the counts of stray frames do not depend on
  it and are read from 12c; the times by set are kept as provisional (a difference of a factor of
  two between sets in every pair of neighbouring phases is not the driver's).
- 12c and 12b were also short by my mistake: the launcher left out `--sample 150`, which runs 8-11
  had (the default is 60 s), so each set had one or two phases in the world. Put right.
- **Run 13 now, as written in stage 3 and stage 4** (mapped `B`; notes and direct tellings as two
  switches, 8 s phases; four timelines; read sites with the pool at 225 s; the bus probe at
  250-262 s; full-size frames), on the runs' own cache. Its picture, verifier, stray frames, probe
  and read-site counts count whatever the driver does; **its times by set count only if the
  driver's background work is below about 100 ms a frame**, and otherwise the cost comparison is
  made again in the run after it, on the configuration this run's verifier and picture allow.

### 9. Runs 12c and 13: what they say (2026-11-28, before 01:45)

Both ran to their end; neither logged `being made` in the world. **The driver's background threads
were busy in both** (12c: 600 s of processor in 234 s; 13
(`20261128-013533-ownbuf-13-mapped-direct`): 617 s in 322 s, four threads at 63 ms each of an 82 ms
frame in the timeline), so **all frame times below are provisional**; counts, the verifier, the probe
and the pictures are not touched by that.

**The mapped `B` works** (**measured**, run 13): `B lies in card memory the processor maps ...
bytes=182452224 at=0x1eb69ef0000`, no device loss, no fault, in all four sets.

**Frame time by set, run 13** (30 phases of 8 s in the world; median of the phases' medians):

| set | phases | ms a frame | per 1,000 draws |
|---|---|---|---|
| neither (tellings where made, copies on the card) | 6 | 200.9 | 61.8 |
| notes (notes joined at the submission, pool lines, heap hooks) | 8 | 82.6 | 29.9 |
| direct (tellings where made, written into the mapping) | 8 | 88.8 | 32.0 |
| both | 6 | 72.8 | 27.2 |

Run 12c (`B` in the card's own memory; one or two phases a set): none 156, notes 86, and every
set with notes at about half its neighbour without. `POOL_WHOLE` and `FORCE` only add time.

**Where the submitting thread's time goes** (**measured**, run 13's four timelines of 8 frames, one
in each set; the span `submit: copies into the owned buffer` is `take_batch`):

| set | frame | `submissions joined` | of it `take_batch` |
|---|---|---|---|
| neither | 165.7 | 154.1 | 86.0 |
| notes | 90.4 | 82.3 | 41.3 |
| direct | 104.0 | 91.1 | 53.6 |
| both | 82.1 | 72.0 | 40.9 |

The card ran 31-38 ms of each frame and stood idle the rest: the submitting thread binds the frame
in all four. In the set with both, `take_batch` is 45.7 ms a frame by the module's own line, of
which the joined telling is 16.1 ms (52 MB compared for 4.5 MB sent), the reads' telling 1.7 and
the net 1.3: **about 26 ms a frame are the run's own diagnostics** (the tripwire comparing 55 MB a
frame, the verifier's copies). So the cost of the path itself is not yet seen: the next run
carries neither.

**The verifier** (pool and heap: any difference is a fault): the pool differed in 4 of about 180
lines of 12c (7.1, 5.7, 2.6, 1.4 KB; sets 4, 8, 15, 1) and in 5 of 255 lines of run 13 (0.6-3.5 KB;
three in notes, one in direct, one in both; none in 63 lines of neither). **Not placed.** With
direct tellings a later write can land between a batch and its read-back, which would be the
verifier's own race; that does not explain the lines without direct.

**Stray frames** (dense capture, candidates looked at on a sheet): run 13 has 12 in about 2,200
world frames: 7 in both, 3 in notes, 1 in direct, 1 in the first second after a phase with both.
**10 of 12 with the notes group on** (1,237 frames on, 985 off): about 8 in 1,000 against 2 in
1,000. 12c is too short to count by switch (3 in 711 frames, all three with `POOL_WHOLE` on, which
says the pool's bytes at the submission are not what is missing). The notes group is three
switches; the one that differs in kind is `HEAP_HOOKS`: with it the material heap is told by its
four writers' notes and a net over a sixteenth a submission, and **the net did send pieces** (2 in
one line of run 13), so a write the hooks do not see exists and reaches `B` up to a frame late
(**derived**; a candidate, not shown).

**The bus probe** (**measured**, run 13, 250-262 s, a light stretch of 1,200-1,600 draws): 670-910
reads a frame of the layer's (fills and copies out of the pool), 353-424 KB, **10.7-12.2 ms a
frame** through the mapping (31-36 MB/s, 12-16 us a read); 0.0 KB differed from the title's bytes.

**Fills** (**measured**, 12c): 1,145-1,379 fills out of the pool a frame on the processor, 307-323
KB; root constants asked out of the pool 1,144-1,389 (305-325 KB): **all of them are root
constants**; 104-176 of them start on 256 bytes, none off 16.

### 10. Run 14 (as it starts): the path's own cost, and which of the notes' switches strays

- **Question 1**: what the best set costs without the run's diagnostics: `B` mapped, notes, pool
  lines and direct tellings on for the whole run, **no tripwire and no verifier**.
- **Question 2**: do the stray frames follow `VICTORY_OWN_BUFFER_HEAP_HOOKS` (bit 0, alone now)?
  Off: the material heap is compared by its bitmap at each submission, as in stage 1.
- **Question 3** (stage 4's run 14): fills out of the pool and title copies out of the buffer done
  on the card from `B` (`FILLS_CARD+COPIES_CARD`, bit 1): frame time and frames.
- Four sets of 8 s; four timelines, one in each; dense capture and full-size frames as before.
  Times count only if the driver's background work is below about 100 ms a frame.

### 11. Run 14: what it says (`20261128-014551-ownbuf-14-cost-hooks-fills`, `5db906e6b`, 2026-11-28, read at 02:00)

Ran to its end; no `being made` in the world; no device loss. **The driver's background threads
were nearly quiet** (per frame: mean 31 ms, median 1, 90th percentile 191: a few busy stretches),
so these are the first times of the owned buffer I take as measurements. Fixed on for the whole
run: `B` mapped, notes joined at the submission, pool lines, direct tellings; no tripwire, no
verifier.

**Frame time by set** (**measured**; 29 phases of 8 s in the world; mean of the phases' medians):

| set | phases | frames | ms a frame | per 1,000 draws |
|---|---|---|---|---|
| neither (heap by its bitmap; pool fills on the processor) | 7 | 613 | 81.6 | 27.4 |
| heap hooks | 8 | 921 | 58.6 | 21.3 |
| fills and copies on the card | 7 | 733 | 65.8 | 23.9 |
| both | 7 | 848 | 53.8 | 21.7 |

For comparison only (another night, the driver's state before the restart): run 11 with the
switch off had 54.3 mean and 52.1 median. **A switch-off time on tonight's driver is still owed**;
until then "the owned buffer costs nothing in the set with both" is **not shown**.

**The submitting thread** (**measured**, four timelines of 8 frames, one in each set):

| set | frame | `submissions joined` | of it `take_batch` | card running |
|---|---|---|---|---|
| neither | 104.1 | 89.7 | 47.8 | 37.4 |
| heap hooks | 69.5 | 61.8 | 25.1 | 31.1 |
| fills on the card | 63.0 | 55.1 | 29.9 | 28.8 |
| both | 60.3 | 50.8 | 24.8 | 32.3 |

The submitting thread still binds the frame in every set (the card runs 29-37 ms and waits the
rest). In the set with both, `take_batch` is 24.8 ms of the 50.8; the module's own lines (median
over the set's lines) say of what:

| per frame | neither | hooks | fills | both |
|---|---|---|---|---|
| joined telling: MB compared | 139.0 | 50.0 | 137.5 | 50.7 |
| joined telling: MB sent | 4.2 | 3.9 | 4.1 | 3.8 |
| joined telling: ms | 27.5 | 13.6 | 27.2 | 13.0 |
| of it the material heap named, MB | 87.0 | 0.01 | 88.2 | 0.00 |
| arenas named, MB | 28.5 | 27.7 | 27.0 | 28.0 |
| the reads' telling: ms | 1.6 | 1.7 | 1.6 | 1.8 |
| fills done on the card from `B` | 2,194 | 2,144 | 4,095 | 3,734 |
| fills out of the pool on the processor | 1,311 | 1,156 | 0 | 0 |

So: **the heap's bitmap compare is 87 MB and about 14 ms a frame** (27.5 against 13.6), and what
is left of the joined telling is 50 MB compared for 3.8 MB sent in 13 ms (arenas 28 MB, give-backs
16 MB, the bulk write-back 17 MB). About 10 ms of `take_batch` in the set with both lie outside
the tellings the lines time (the lists' reads walked, the fills' sources, 3,700 copies recorded);
the line's "ms on the submitting thread" counts only submissions that had a batch, so it is not
that number. **The next build puts spans on `take_batch`'s four parts.**

**Stray frames** (dense capture; candidates looked at on the sheet, each frame's set looked up):
with the heap hooks on 13-15 in 1,756 frames, with them off 3 in 1,503: **about 8 in 1,000 against
2 in 1,000, the same as run 13 showed for the notes group as a whole**. Fills and copies on the
card alone: 2 in 774. So the hooks are what strays, and the fills on the card do not (**measured**,
two runs). The net under the hooks sent pieces in this run too (46 pieces in 27 of the 160 lines
that carry the net): a writer of the material heap the four hooks do not see exists (**derived** from the net's pieces; which writer is **not read**).

The 2 in 1,000 with the hooks off are **not placed** (run 11 with the switch off: 0 in 4,653). A
dark patch in the sky of the beach shot over several frames shows on the sheets of runs 13 and 14
and not on `cap11`'s; not looked at closer yet.

The pipeline library: `loaded bytes=293547368 mapped=true`; this run's log holds no `saved` line.

### 12. Run 15 (as it starts): the material heap told by what is read of it

**The change it carries** (`VICTORY_OWN_BUFFER_HEAP_READS`, off unless set): the heap is neither
compared by its bitmap at each submission nor told by its writers' notes. What the card reads of
it is read (a) as the source of a fill done on the card from `B` (a material's constant block bound
as a root view; 2,100-2,500 fills and about 650 KB a frame past the pool in run 14) or (b) through
a view a list names. (b) is told already by the reads' telling; (a) is new: the sources of a
submission's fills past the pool are compared and told in `take_batch`, before the batch's list is
recorded, like the pool's under `FILLS_CARD`. The net over a sixteenth of the heap a submission
stays behind both. Also new: spans on `take_batch`'s parts (`own buffer: tellings at the
submission`, `... what the lists read`, `... the fills' sources`, `... the batch's list`).

**Assumed, to be shown by the frames**: that (a) and (b) are all the card reads of the heap. If a
third kind exists, the set with reads alone strays more than the bitmap's set.

- **Question 1**: does the heap told by reads stray like the bitmap (2 in 1,000) or like the hooks
  (8 in 1,000)? Sets: bit 0 `HEAP_HOOKS`, bit 1 `HEAP_READS`; with both, the notes are told too.
- **Question 2**: its frame time against the hooks' set (53.8 ms in run 14) and the bitmap's (65.8).
- **Question 3**: where `take_batch`'s remaining time lies, by the new spans, in each set.
- Fixed on: `B` mapped, notes, pool lines, direct tellings, fills and copies on the card. No
  tripwire, no verifier. Four sets of 8 s, four timelines (168, 176, 184, 192 s), dense capture and
  full-size frames as before.

### 13. Run 15: what it says (`20261128-020303-ownbuf-15-heap-reads`, `cd9d0e19e`, read at 02:15)

Ran to its end; no `being made` in the world; no device loss; the driver's background threads
quiet (per frame: mean 13.6 ms, median 0). The warm before it: `83619 pipelines known, 3263 made
before (29052ceff9eaa572), 0 bad; 0 to make`.

**Frame time by set** (**measured**; 30 phases of 8 s in the world; mean of the phases' medians,
and each phase against the mean of its two neighbours):

| set | phases | frames | ms a frame | per 1,000 draws | against neighbours |
|---|---|---|---|---|---|
| bitmap compare | 7 | 612 | 88.7 | 31.6 | 1.224 |
| heap hooks | 8 | 880 | 62.8 | 22.4 | 0.940 |
| **heap by reads** | 8 | 992 | **54.5** | 19.6 | 0.964 |
| hooks and reads | 7 | 884 | 52.1 | 20.5 | 0.840 |

The heap told by reads costs what the hooks cost (the difference of the two medians is the film:
the hooks' set holds the heavy phase at 74-82 s). Its line: 2,300-2,500 fills' sources past the
pool told a frame, 650-730 KB named.

**`take_batch` by its new spans** (**measured**, four timelines of 8 frames; per frame):

| set | frame | `submissions joined` | `take_batch` | tellings at the submission | the batch's list | what the lists read | the fills' sources |
|---|---|---|---|---|---|---|---|
| bitmap | 104.6 | 92.2 | 49.0 | 40.2 | 4.9 | 2.9 | 0.3 |
| hooks | 63.3 | 55.8 | 24.5 | 18.7 | 2.8 | 2.3 | 0.2 |
| reads | 61.4 | 53.5 | 23.1 | 16.4 | 3.2 | 2.4 | 0.5 |
| both | 68.2 | 47.0 | 23.2 | 16.8 | 3.0 | 2.3 | 0.5 |

So telling 2,400 fills' sources costs half a millisecond, and **what is left of `take_batch` is
the compare at the submission: 16.4 ms, of which the joined telling is 13.0 ms for 49.8 MB looked
at and 4.1 MB sent** (arenas 28 MB named, give-backs 16, the bulk write-back 17). The card runs
27-37 ms a frame; the submitting thread binds the frame in every set.

**Stray frames** (87 candidates on the sheet, each looked at, its set looked up):

| set | frames that count | clear | uncertain | per 1,000 |
|---|---|---|---|---|
| bitmap compare | 726 | 3 (4184 a whole green frame, 4193, 4196) | 1 (3198) | 4-5.5 |
| heap hooks | 874 | 7 (2292, 2301, 2352, 2377, 2383, 2396, 3332) | 0 | 8 |
| heap by reads | 985 | 4 (2422, 2446, 3852, 4409) | 1 (3907); 2403 in a phase's first second, behind a hooks phase | 4-5 |
| hooks and reads | 903 | 3 (2103, 2107, 4062) | 2 (3970, 3986) | 3-5.5 |

- **The hooks alone stray at 8 in 1,000 in a third run** (runs 13, 14, 15 together: 30-32 in 3,867
  frames with the hooks and without the reads; 8-9 in 3,214 with the bitmap compare: 2.6 in 1,000).
- **The heap told by reads does not stray more than the bitmap compare, as far as four events can
  say** (4-5 against 4-5.5 in 1,000), and with the reads beside the hooks the hooks' surplus is not
  seen (3-5.5). So the assumption of section 12 is **not contradicted**; it is not shown either.
  (Corrected in section 16: 3332 and 4409 are the film's change of cards, not strays.)
  I take `HEAP_READS` as the heap's telling from here on and leave the hooks off.
- **The base rate is not the heap's**: with every compare on the run strays at 4-5.5 in 1,000 (run
  14: 2 in 1,000; run 10, the first design: 3 in 1,000; switch off: 0 in 4,653). This is the
  one-frame fault of run 10, still not placed. One of this run's is a whole green frame (4184).

**The verifier's "pool" differences are placed** (**read** in the lines of runs 12c and 13, all
eleven): each has its first differing byte at offset `0x1b00000` to `0x1b04200`, the first bytes
of the fourth placeholder; the card holds counted dwords there (`20 00 00 00 21 00 00 00 ...`) and
the processor's side zeros. A read that begins in the pool's last lines and runs past its end is
named after where it begins; what differs is what a shader wrote behind the pool's end, which is
expected there. **No upload into the pool or the heap was ever found missing or out of order.**
(The verifier's naming of a stretch across the boundary is wrong and should be by byte; not
changed, it is a diagnostic.)

### 14. Run 16 (as it starts): the compare spread over threads, and the base rate of the strays

**Changes it carries**: `VICTORY_OWN_BUFFER_WIDE` (off unless set): a telling that looks at 1 MiB
or more reads and compares on the threads kept for wide work (`shadow::wide_each`, three on this
processor) as well as on the calling one, in parts of 512 KiB that share no byte; the runs found
are sent as before. Nothing else is new: the other two switches are stage 2's, which run 12 was to
count and was too short for.

- **Question 1** (bit 0, `WIDE`): how much of the 16 ms at the submission goes; frame time by
  pairs of sets that differ in this bit alone.
- **Question 2** (bit 1, `ARENAS_LEFT`): are the strays the slice an arena has just left (told
  whole at the first submission behind the change)? Stage 2 named this the likeliest: the matrices
  are read by index through one view over all of arena 3, of which a read's telling sees 64 KiB.
- **Question 3** (bit 2, `READS_FULL+ARENAS_WHOLE`): or anything a wider telling of what is read
  reaches (a read's first 1 MiB; arenas 1-3 whole at each submission)?
- **How it is judged**: strays by bit over about 1,750 frames on and 1,750 off each (at 4 in 1,000
  about 7 expected a side); with both fixes right they are left in the two sets with bits 1 and 2
  off only. Eight sets of 8 s, so a set has 3-4 phases: times by set are thin, the pairs of bit 0
  are four.
- Fixed on: `B` mapped, notes, pool lines, direct tellings, fills and copies on the card, **the
  heap by reads**; hooks off. No tripwire, no verifier. Timelines at 200, 208, 216 and 224 s (32 s
  behind those of runs 14 and 15, which fell in phases 20-23: so phases 24-27, the sets 0 to 3:
  `WIDE` off and on without and with `ARENAS_LEFT`). Dense capture and full-size frames as before.

### 15. Run 17 (as it starts): the reference with the switch off

- **Question 1**: the frame time of the same staged binary (built from `4471f0692`) with
  `VICTORY_OWN_BUFFER` unset, on tonight's driver and this cache: runs 14 to 16 have nothing of
  the same night to stand against (run 11 is from before the restart).
- **Question 2**: the stray count of the path in place by the same sheet, on this binary and
  driver (run 11: 0 in 4,653).
- **Beside** (plan item V7): the full-size frames at the same seconds with the switch off.
- No switch of mine is set; no `VICTORY_AB`. Timelines at the same seconds as run 16. It carries no
  change.

### 16. Run 17: what it says (`20261128-021905-ownbuf-17-off-reference`, `4471f0692`, switch off)

Ran to its end; no `being made` in the world; the driver's background threads at 1 ms a frame.

- **Frame time** (**measured**): 53.5 ms mean and median over the harness's 29 lines; 4,833 world
  frames in 247.7 s. Timelines of 8 frames at 208, 216 and 224 s: frame 42.8, 48.7, 48.0 ms,
  `submissions joined` 28.9, 35.2, 31.9 ms, the card running 28.1, 39.6, 29.7 ms (the one at 200 s
  holds a stall: 176 ms a frame, the card idle 131 ms; not used).
- **The film runs on the clock** (**measured**: the world lasts 247.7 s here, 246.5 and 247.6 s in
  runs 15 and 16), so the same milliseconds of the world are the same shots. **A set's time is from
  here on compared with this run over the same windows** (`windows.py` in my scratchpad: window
  over frames in it, the first second of a phase left out):

  | run, set | phases | ms a frame | run 17 in the same windows | ratio |
  |---|---|---|---|---|
  | 14, bitmap compare, pool fills on the processor | 8 | 74.5 | 56.2 | 1.33 |
  | 14, hooks | 8 | 60.9 | 50.3 | 1.21 |
  | 14, fills on the card | 7 | 67.6 | 51.1 | 1.32 |
  | 14, hooks and fills on the card | 7 | 58.2 | 48.0 | 1.21 |
  | 15, bitmap compare | 7 | 68.5 | 51.8 | 1.32 |
  | 15, hooks | 8 | 64.0 | 52.2 | 1.23 |
  | 15, **heap by reads** | 8 | 56.6 | 50.6 | **1.12** |
  | 15, hooks and reads | 7 | 56.0 | 47.0 | 1.19 |

- **Stray frames: none** in 4,833 world frames (54 candidates on the sheet `thumbs17.png`, each
  looked at). Two things on that sheet change how the other sheets are read:
  1. **A title card with a second shape over it is the film's own change of cards** (seen here at
     3805, 5054 and 6486 with the switch off). Run 15's 3332 (hooks) and 4409 (reads) were such
     frames, counted as strays in section 13: **that count is corrected** to 6 with the hooks
     (6.9 in 1,000) and 3 clear with the reads (3-4 in 1,000). Run 14's sheet was looked at
     again: its strays are all in shots of the world, none on a card.
  2. **The dark patch in the sky of the beach shot is there with the switch off too** (5119, 5461,
     5462): it is not the owned buffer's. Closed for this branch.
- The full-size frames with the switch off (plan item V7) are in `cap17` of my scratchpad
  (`full-<frame>-<second>s.png`, 14 of them), beside those of runs 13 to 16 with the switch on.

### 17. Run 16: what it says (`20261128-021313-ownbuf-16-wide-arenas-left`, `4471f0692`)

Ran to its end; no `being made` in the world; no device loss; the driver's background threads at
17.6 ms a frame in the mean, 0 in the median.

**The compare on several threads** (**measured**; per frame, median over a set's lines, and one
timeline in each of sets 0 to 3):

| set | joined telling: MB looked at | ms | tellings at the submission (span) | `take_batch` (span) |
|---|---|---|---|---|
| 0, none | 45.9 | 10.5 | 16.0 | 22.0 |
| 1, `WIDE` | 50.4 | 8.6 | 11.2 | 17.4 |
| 2, `ARENAS_LEFT` | 49.5 | 12.2 | 20.1 | 25.8 |
| 3, `WIDE` and `ARENAS_LEFT` | 51.1 | 8.4 | 13.6 | 20.9 |
| 4, `READS_FULL+ARENAS_WHOLE` | 109.6 | 20.3 | | |
| 5, with `WIDE` | 123.8 | 13.3 | | |
| 6, `ARENAS_LEFT` and bit 2 | 115.5 | 23.0 | | |
| 7, all three | 103.1 | 10.0 | | |

With it 6 tellings a frame are spread, 46 MB in 96 parts. **It takes about 5 ms a frame off the
submitting thread** in the set that counts (16.0 to 11.2 by the span), and 7-13 ms where more is
compared; not the factor of three four threads could give (the compare is 1 million calls of a
64-byte compare a frame and 100 MB of cold memory; which of the two bounds it is **not measured**).

Against run 17 over the same windows (3-4 phases a set, so each ratio is rough): without `WIDE`
1.28, 1.25, 1.34, 1.48; with it 1.00, 1.08, 1.24, 1.26. **In every pair the set with `WIDE` is the
faster one.** The two sets that are the candidate (the heap by reads, `WIDE`, nothing of the tests)
ran at 1.00 and 1.08 of the switch-off run's time in 8 phases together; the same without `WIDE`
at 1.12 in run 15's 8 phases and 1.25-1.28 in this run's 7. A whole run of the candidate is owed
before I name its cost.

**Stray frames** (79 candidates, each looked at, cards left out by run 17's rule):

| set | frames | clear | uncertain |
|---|---|---|---|
| 0, none | 384 | 2 (3749, 3768) | |
| 1, `WIDE` | 426 | 1 (3870) | |
| 2, `ARENAS_LEFT` | 471 | 1 (4002) | 3953 in a phase's first second |
| 3, `WIDE` and `ARENAS_LEFT` | 481 | 0 | |
| 4, `READS_FULL+ARENAS_WHOLE` | 424 | 3 (2269, 2291, 2339) | 3 (2327, 2351, 4289) |
| 5, with `WIDE` | 436 | 1 (3455) | |
| 6, `ARENAS_LEFT` and bit 2 | 340 | 3 (2600, 2604, 2623) | |
| 7, all three | 473 | 1 (2646) | |

- **Neither test removes them** (**measured**): 5-6 with `ARENAS_LEFT` on in 1,765 frames against
  7-10 off in 1,670; 8-11 with `READS_FULL+ARENAS_WHOLE` on in 1,673 against 4-5 off in 1,762; one
  with all three on. So the strays are **not** the slice an arena has left, and **not** what the
  first megabyte of a read or the whole of arenas 1-3's current slices would bring. Stage 2's
  "likeliest" is ruled out as the whole cause.
- **Not to be read as a cause**: more strays with bit 2 on and fewer with `WIDE` (3 in 1,816
  against 9-13 in 1,619). The strays crowd in one stretch of the film (the street and the raised
  hands, the phases at about 90-134 s since `B` was made: 7 of this run's 12 clear ones, and the same stretch in runs 14
  and 15), and a set is in that stretch or not by where its phases fall: phases 12 and 14 (bit 2
  on, `WIDE` off) lay in it. Counts by set are confounded by the shot; the next run uses shorter
  phases for that reason.
- **What is ruled out by now** (strays stayed with each of these on): the whole pool compared at
  each submission (12c), the heap compared whole by its bitmap (14, 15, 16's base before the reads),
  arenas 1-3's current slices whole and a read's first megabyte, the slice just left (16). And no
  upload was ever found missing or out of order by the verifier (section 13). So **what is stale
  in `B` is nothing a wider compare of the processor's side brings**.

### 18. Run 18 (as it starts): bytes a telling takes away, or a store the compare leaves out

**The change it carries**: `VICTORY_OWN_BUFFER_P5_DWORDS` (off unless set, a test): in the fifth
placeholder a telling sends the dwords that differ, not the 64-byte lines they lie in. A line goes
up from the mirror, the processor's side; where a shader wrote other bytes of the same line in `B`
(arena 1's top ends are written by both, `writers-buffer.md` 4), the upload puts the processor's
old bytes over the shader's. On the console both are one memory. The fourth placeholder is sent by
dwords for that reason (**read**, `unit_at`); the fifth never was.

- **Question 1** (bit 0, `P5_DWORDS`): do the strays go when a telling in the fifth placeholder
  no longer carries a line's other bytes?
- **Question 2** (bit 1, `FORCE`, stage 2's switch, run 12c too short to count it): or when the
  ranges the title writes back and what an arena handed out go up whatever the mirror holds (the
  opposite case: a store of bytes the mirror already holds, over bytes a shader wrote since)?
- **How it is judged**: strays by bit; phases of 6 s, so the stretch where they crowd (about 90-134 s since `B` was made)
  holds six or seven phases and every set lies in it at least once. At 4 in 1,000 about 6 a side
  are expected; 0 against 6 or more would be a result, less is not.
- Fixed on: `B` mapped, notes, pool lines, direct tellings, fills and copies on the card, the heap
  by reads, `WIDE`. No tripwire, no verifier. Timelines at 200-224 s as in run 16.
- Tests for this build: `victory-gpu` 689 passed on the third run of the suite; the first two had
  one failure each, a different test each time (`watch::tests::askings_are_cut_where_one_was_refused`,
  `writers::tests::the_first_write_to_each_page_is_noted_with_its_callers`), both passing alone:
  guard-page tests of other modules, not touched by this change. `victory-loader` 77 passed.

### 19. Run 18: what it says (`20261128-023625-ownbuf-18-p5-dwords-force`, `a4cff1dc6`)

Ran to its end; no `being made` in the world; no device loss; **the driver's background threads at
1.1 ms a frame** (as quiet as run 17).

**The candidate's cost** (**measured**; set 0 is the candidate: `B` mapped, notes, pool lines,
direct tellings, fills and copies on the card, the heap by reads, `WIDE`):

| set | phases | ms a frame | run 17 in the same windows | ratio | joined telling: ms | pieces |
|---|---|---|---|---|---|---|
| 0, the candidate | 10 | 54.1 | 48.0 | **1.13** | 7.8 | 2,400 |
| 1, `P5_DWORDS` | 10 | 60.4 | 50.0 | 1.21 | 16.4 | 30,800 |
| 2, `FORCE` | 10 | 57.3 | 52.6 | 1.09 | 8.1 | 780 |
| 3, both | 10 | 60.1 | 53.5 | 1.12 | 8.4 | 1,340 |

Timelines (8 frames; sets 1, 2, 3 at 208, 216, 224 s): frame 54.3, 51.6, 49.9 ms; `submissions
joined` 44.7, 42.5, 42.0; `take_batch` 17.6, 17.6, 16.9; of it the tellings at the submission
10.8, 10.5, 10.5. (The one at 200 s holds one telling of 39 ms; not used.) Against run 17's
29-35 ms of `submissions joined`: **the owned buffer adds about 10-13 ms to the submitting thread
and about 6 ms to the frame.** `FORCE` sends 7.5 MB a frame in place of 3.2 and costs nothing that
shows, the writes into the mapping being what they are.

**Stray frames** (90 candidates, each looked at; cards left out):

| set | frames | clear | uncertain |
|---|---|---|---|
| 0, the candidate | 912 | 1 (3856, with 3861 behind it) | 1 (4247) |
| 1, `P5_DWORDS` | 821 | 3 (3956, 3963 of one phase; 4366) | 1 (3899) |
| 2, `FORCE` | 872 | 0 | |
| 3, both | 826 | 0 | |

- **`P5_DWORDS` does not remove them** (3-4 with it on). The line's other bytes are not the cause.
- **With `FORCE` on: none in 1,698 frames; with it off 4-6 in 1,733** (**measured**). At the rate
  of the frames with it off about 5 were to be expected, so this is a lead and not yet a result.
  It is stage 2's case: a store of bytes the mirror already holds, over bytes a shader wrote
  since, is left out by the compare, and `B` keeps the shader's bytes where the console would hold
  the processor's.
- **The whole run strays less than runs 14 to 16**: 4-6 in 3,431 frames (1.2-1.7 in 1,000) against
  4-5 in 1,000 there, and the shot with the raised hands, which held 7-10 of them in each of those
  runs, holds none here in any set. Two things differ from run 16's sets without `WIDE`: `WIDE`
  is on for the whole run (run 16: 3 in 1,816 frames with it, 9-13 in 1,619 without), and the
  driver's background threads are quiet. **Which of the two it is, is not known**; that a faster
  compare should change the picture has no reason I can give, and I do not claim it.

### 20. Run 19 (as it starts): forced tellings again, and copies taken before a shader's write

**The change it carries**: `VICTORY_OWN_BUFFER_WRITES_FORGET` (off unless set, a test). **Read**
(`shadow.rs` `refresh` and `gpu_writes`, `ownbuf.rs` `from_owned`, `listcost.rs`): a view off its
copy's element size reads a copy of its own bytes, which is taken from `B` at the view's place in
the list, **once a list**; a shader of the same list that writes `B` behind that place leaves the
copy as it was (`gpu_writes` returns at once for a buffer in place), and with
`VICTORY_READS_ONCE=1` (installed) a draw does not ask again until the list writes title memory.
So a draw behind the write can read the bytes from before it. With the switch a shader's write
declared on `B` makes the list forget the copies of the buffer's memory it took, and the draws
ask again. A new line counts the shader writes declared on `B` a frame and at how many of them
the list had such a copy: **if that count is 0 the case does not occur and the question is closed
without counting frames.** Shared files touched: `shadow.rs` (two lines in `gpu_writes`),
`host.rs` (`HostList::owned_written`, new).

- **Question 1** (bit 0, `FORCE`): does run 18's 0 in 1,698 hold in another 1,700 frames?
- **Question 2** (bit 1, `WRITES_FORGET`): does the case occur (the count), and do strays go?
- Fixed on: the candidate of run 18. 6 s phases. No tripwire, no verifier. Timelines as before.

### 21. Run 19: what it says (`20261128-024618-ownbuf-19-force-writes-forget`, `091bbb4de`)

Ran to its end; no `being made` in the world; no device loss; the driver's background threads at
1.2 ms a frame. Tests of its build: `victory-gpu` 689 passed, `victory-loader` 77 passed.

**Stray frames** (96 candidates, each looked at; cards left out):

| set | frames | clear | in a phase's first second | uncertain |
|---|---|---|---|---|
| 0, the candidate | 951 | 4 (2266, 2272, 3901, 4281) | 3 (2245, 2262, 3864) | |
| 1, `FORCE` | 870 | 0 | | |
| 2, `WRITES_FORGET` | 887 | 11 (2509, 2546, 2561, 2565, 2582, 2589, 4520, 4524, 4533, 4537, 4543) | | |
| 3, both | 921 | 0 | | 1 (3801: a dark shape over the window behind the driver for one frame; looked at beside its neighbours, `near3801.png`) |

- **Forced tellings remove the stray frames** (**measured**, runs 18 and 19 together): with
  `FORCE` on **0 clear and 1 uncertain in 3,489 frames**; with it off **19-21 clear in 3,571**
  (and 3 more in a phase's first second behind a phase without it). This is the one-frame fault
  of run 10, placed.
- **What it is** (**derived** from what the switch does and from `writers-buffer.md` 4; the
  addresses were not looked at): a telling sends what differs from the mirror, the processor's
  side as last told. An arena's slice comes round every second or third frame. Where a shader
  wrote `B` in between and the processor then stores the very bytes the mirror still holds from
  the round before (the same matrix, the same constants at the same place), the title's memory
  equals the mirror, nothing goes up, and `B` keeps the shader's bytes where the console holds
  the processor's. It needs a place that is the processor's in one round and a shader's in
  another, which is why it comes with a changing scene and in some shots only, and why no wider
  compare ever found it: the compare is what leaves it out. With `FORCE` what an arena handed
  out since the last submission, and the ranges the title writes back one by one, go up whatever
  the mirror holds. That is safe for a range a shader is yet to write: it was handed out after
  the last submission, so no list that writes it has run.
- **What `FORCE` costs** (**measured**): 7.5 MB a frame written into the mapping in place of 3.2;
  1.09 and 1.12 of run 17's time over the same windows in runs 18 and 19, against 1.13 and 1.10
  without it: nothing that shows.
- **`WRITES_FORGET` does not remove them** (11 with it alone). **The case it is for does occur**
  (**measured**, its line): 100-157 shader writes are declared on `B` a frame, and at 1.4-11.3 of
  them the list had taken copies of the buffer's memory before. No frame shows a gain from
  forgetting them, so those writes do not reach the bytes the copies hold, or nothing reads the
  copies behind them (**not looked at**). The switch stays off and is a test only.
- Frame time by set against run 17 over the same windows (10 phases each): 1.10, 1.12, 1.06, 1.12.
- **About run 18's low count without `FORCE`** (4-6 in 1,733 frames against this run's 15 in
  1,838): the same settings, the same quiet driver. So neither `WIDE` nor the driver explains it;
  the rate without `FORCE` moves that much from run to run, and section 19's guess is withdrawn.

### 22. Run 20 (as it starts): the candidate with forced tellings, whole

- **Question 1**: the candidate's frame time over the whole film against run 17 (every set so far
  had 7-10 phases of it): world frames in the same 247 s, and the timelines' spans.
- **Question 2**: its stray count over a whole run (about 4,400 frames in one piece, where runs 18
  and 19 gave 3,489 in phases): is the one uncertain frame a kind that comes again?
- It carries no change of code: the staged binary is run 19's. No `VICTORY_AB`. Set for the whole
  run: `VICTORY_OWN_BUFFER=1` with `MAPPED`, `MARKS`, `POOL_LINES`, `DIRECT`, `FILLS_CARD`,
  `COPIES_CARD`, `HEAP_READS`, `WIDE`, `FORCE`. No tripwire, no verifier. Timelines at 200-224 s,
  dense capture, full-size frames.

### 23. Run 20: what it says (`20261128-025357-ownbuf-20-candidate-whole`, the binary of run 19)

Ran to its end; no `being made` in the world; no device loss; the driver's background threads at
0.9 ms a frame. One set for the whole run: `VICTORY_OWN_BUFFER=1` with `MAPPED`, `MARKS`,
`POOL_LINES`, `DIRECT`, `FILLS_CARD`, `COPIES_CARD`, `HEAP_READS`, `WIDE`, `FORCE`.

- **Frame time** (**measured**): 4,290 world frames in 241.5 s against run 17's over the same
  241.5 s: **56.3 ms a frame against 51.5, 1.09**. By 30 s of the world: 1.14, 1.14, 1.13, 1.09,
  1.02, 1.14, 1.15, 0.96. The harness's own lines: 60.1 mean and 59.2 median against 53.5.
- **The submitting thread** (**measured**, four timelines of 8 frames): frame 54.0, 62.1, 53.1,
  56.2 ms; `submissions joined` 41.9, 49.9, 43.9, 47.7 (run 17: 28.9, 35.2, 31.9); `take_batch`
  19.7, 20.1, 18.3, 20.2, of it the tellings at the submission 13.4, 12.5, 11.6, 12.8, the batch's
  list 3.0-3.8, what the lists read 2.4, the fills' sources 0.5-0.7. The card runs 26.7-34.2 ms.
  **The frame is still bound by the submitting thread, and what the owned buffer adds to it is
  `take_batch`.**
- **Stray frames: none** in 4,287 frames (113 candidates on the sheet, each looked at; the eight
  with the largest share looked at beside their neighbours at the capture's size: all are cards
  of the film changing or fading). **With forced tellings, runs 18 to 20 together: 0 clear and 1
  uncertain in 7,776 frames; without them 19-21 in 3,571.**

**The set I name as the owned buffer's from here on** is this run's. It is not made the default
of `VICTORY_OWN_BUFFER=1` by me: every one of these stays a variable of its own until that is
asked for.

### 24. Run 21 (as it starts): two more cuts of the compare at the submission

**Changes it carries** (both off unless set):
- `VICTORY_OWN_BUFFER_POOL_READS`: the pool's blocks are not told when their list is given back.
  What the card reads of the pool is the source of a fill done on the card from `B`, told at the
  fill's submission, or a view a list names, told by the reads' telling; the give-backs named
  23-24 MB a frame of the 52-54 MB the joined telling compared in run 19. **Assumed**: nothing
  reads the pool another way (a view past 64 KiB into it, a shader indexing it by address).
- `VICTORY_OWN_BUFFER_NO_NET`: no net under the heap told by reads (5-8 MB and 1.1-1.5 ms a
  frame, for bytes no list has read).

- **Question 1** (bit 0, `POOL_READS`): frame time and the tellings' span with it; and stray or
  wrong frames, which with `FORCE` on are 0 in 7,776 so far: any in its phases is its own.
  The reads' telling's line says what it now has to send that the give-backs brought before.
- **Question 2** (bit 1, `NO_NET`): the same.
- Fixed on: run 20's set. 6 s phases. No tripwire, no verifier. Timelines as before.

### 25. Run 21: what it says (`20261128-030347-ownbuf-21-pool-reads-no-net`, `3950c6a9b`)

Ran to its end; no `being made` in the world; no device loss; the driver's background threads at
0.7 ms a frame. Tests of its build: `victory-gpu` 689 passed, `victory-loader` 77 passed.

- **`POOL_READS` is wrong and is rejected** (**measured**): with the pool's give-backs not told
  the picture breaks, not for one frame but for whole shots (walls and bodies missing, a room
  open to the sky, the car's inside flat green: `poolreads21.png` in my scratchpad, 18 of its
  frames); the one-frame regions the rule counts rise from 129 to 347 in 1,000 frames. The reads'
  telling then sends 0.76-0.85 MB a frame of what the give-backs brought, and that is not all of
  it: **the card reads the pool in a way that is neither a fill of ours nor a read the layer
  notes over its first 64 KiB.** Which way is **not looked at**. The joined telling fell from
  50.5 to 40.0 MB and from 7.9 to 6.4 ms with it, so what it would have saved was 1.5 ms.
- **`NO_NET`**: nothing wrong in its 887 frames alone (22 candidates looked at, none a stray);
  1.06 of run 17's time over the same windows against 1.13 for the set beside it, which is
  inside what ten phases scatter. It saves the net's 1.1-1.5 ms of the submitting thread.
  **Not contradicted, small, and one set of ten phases**: left off, a variable to try in a whole
  run.
- The set without either (run 20's): no stray in its 958 frames (32 candidates looked at).
  **With forced tellings, runs 18 to 21: 0 clear and 1 uncertain in 9,621 frames.**

### 26. State when the turn is given back (2026-11-28, 03:20)

**What the owned buffer is now** (the set of run 20; every part a variable of its own, nothing of
it a default): `VICTORY_OWN_BUFFER=1` with `MAPPED` (`B` in card memory the processor maps),
`DIRECT` (a telling writes it there), `MARKS` and `POOL_LINES` (one joined telling a submission,
the pool by lines), `FILLS_CARD` and `COPIES_CARD` (no processor read of the pool for fills and
title copies), `HEAP_READS` (the material heap told by what is read of it, no hooks, no bitmap
compare), `WIDE` (the compare on four threads), `FORCE` (what the processor just wrote goes up
whatever the mirror holds).

**What it costs** (**measured**, run 20 against run 17, the same binary, driver quiet in both):
56.3 ms a frame against 51.5 over the whole film, 1.09. On the submitting thread, which binds the
frame in both: `submissions joined` 42-50 ms against 29-35; of that `take_batch` 18-20 ms: the
tellings at the submission 11.6-13.4 (the joined compare 7.9 ms for 50 MB looked at and 7.2 MB
sent; the reads' telling 1.9; the net 1.1-1.5), the batch's list 3.0-3.8 (3,100-3,700 fills
copied on the card), the lists' reads walked 2.4, the fills' sources 0.5-0.7.

**How it got there** (ms a frame over the same windows as run 17, ratio):
stage 1's design at 109-160 ms (runs 7-10, another night); mapped with notes and direct tellings
73 ms under a busy driver (run 13, the set with both); with the heap's bitmap compare 1.32-1.33 (runs 14, 15); the
heap by hooks 1.21-1.23 but 8 strays in 1,000 frames; the heap by reads 1.12; with the compare on
several threads 1.10-1.13 (runs 18, 19); with forced tellings 1.09-1.13 in sets of ten phases
(runs 18, 19, 21), 1.09 over the whole film (run 20), and the strays gone.

**The picture** (**measured**): no stray frame in 9,621 frames with forced tellings (1 uncertain);
the lighting as shown by runs 8-11. Not compared frame by frame against run 17 beyond the stray
count; the full-size frames of both are there for that (below).

**Placed in this turn**: the one-frame stray geometry (the compare left out a store of bytes the
mirror already held over bytes a shader had written since: section 21); the verifier's "pool"
differences (a stretch across the pool's end: section 13); the dark patch over the beach and the
cards with a second shape (the film's and the path's in place: section 16).

**Tried and not kept**: the heap's hooks (strays), `ARENAS_LEFT`, `READS_FULL+ARENAS_WHOLE`,
`P5_DWORDS`, `WRITES_FORGET` (none removes a stray), `POOL_READS` (breaks the picture). All
remain switches, off.

**What is left of mine in `take_batch`, by size**: the joined compare (7.9 ms: the give-backs'
23-24 MB cannot go, run 21; the arenas' 28 MB are compared at two submissions each by design;
the bulk write-back's 14 MB lie mostly over the arenas'); the net (1.1-1.5 ms, `NO_NET` is there);
the forced ranges are still compared for a count before they go up (not measured apart; under
1 ms by their 4 MB). None of these is a gain of more than 1-2 ms of the submitting thread.

**What the next gain of size waits for** (it is not mine): the mirror, the tellings and the
compare, 11.6-13.4 ms of the submitting thread a frame, go only when the title writes into `B`'s
mapping itself, and the batch's list of fills (3.0-3.8 ms) only when constants are read where
they lie. In stage 4's order:
1. **Table records taken from the holder, never read out of the table** (`fast/bindholders`,
   stage 2), and port 2's stores handing over the value they store. With the pool in mapped
   memory the layer's own reads of it go through the bus: **derived** 40-170 ms a frame for port
   2's slot compare and 14-61 ms for the records at draws, from **measured** 0.8-3.4 us a load
   (stage 3) and 31-36 MB/s, 12-16 us a read of 400-500 bytes (run 13's probe: 10.7-12.2 ms a
   frame for the 670-910 reads of fills and copies, which are on the card since).
2. **P4's raw constant views** (form 2 or port 5): 1,150-1,400 fills out of the pool and
   2,000-2,500 past it a frame become addresses in `B`.
3. **M13's allocators**: the three that keep their bookkeeping in the buffer; every allocation
   or release would be a load through the bus. Their counts a frame are **not measured** by me.
4. Then the bases redirected (`+0x1e86513`, `+0x1e86547`, `+0x1e86578`, `+0x247ac20`'s store),
   judged by frame time and frames against run 17. Run 21 adds a caution for the census that
   must come before: the card reads the pool in a way the layer does not note today.

**Plan item V7**: full-size frames (1920x1080, `full-<frame>-<second>s.png`, 14 a run at 15, 20,
40, 45, 70, 75, 98, 121, 126, 131, 136, 151, 196, 206 s of the world) lie in my scratchpad:
`cap17` with the switch off, `cap13` to `cap16` and `cap18` to `cap21` with it on. None was
looked at for skin or resolution, as asked.

**Code**: `fast/ownbuffer`, last commit of this turn below this note's. The staged binary
(`bench\ownbuffer-exe\victory.exe`) is built from `3950c6a9b`; the commit after it changes comments
and this note only. Shared files touched in this turn: `shadow.rs` (two lines in `gpu_writes`),
`host.rs` (`HostList::owned_written`, 17 lines), `host/place.rs` and `capture.rs` (stage 4, before
the runs). Nothing changes with `VICTORY_OWN_BUFFER` unset.

**The scripts the counts above were made with** are in `tools/bench/ownbuf/` (copies of my
scratchpad's, paths made relative): `go.py` (each run's variables, the run's own cache),
`warm_own.py`, `after.py` (a run's validity and its sets), `byset.py` (the module's lines by set),
`windows.py` (a capture against a reference over the same milliseconds of the world),
`oneframe.py` and `thumbs.py` (the one-frame rule and its sheet), `verify.py`. The captures
themselves (`cap<run>`, `tl<run>`, the sheets) stay in my scratchpad, outside the repository.

## HAND-OVER of the first agent (2026-11-27, 18:20)

**State in one paragraph.** Branch `fast/ownbuffer` (worktree `.worktrees\ownbuffer`, off `fast/next`
`fbdee31e6`), last commit `ec0b7a04a` (plus this note). Everything compiles; the tests of `victory-gpu`
and `victory-loader` passed at `2fa0bb15e` (677 + 77, diag + diagnostics) and the `ownbuf`/`own_buffer`/
`readsites` tests at the later commits (13 + 6). The staged binary `%LOCALAPPDATA%\DexNom Runtime\bench\
ownbuffer-exe\victory.exe` is built from **`ec0b7a04a`** (diag, diagnostics). **With the switch on,
the picture is wrong in every run made (seven runs): the lighting is broken.** The cause is **not
known**. The machinery itself works as measured: the hooks fire, B answers about 25,000 lookups a
frame, and the tripwire (reads of B by submitted lists compared with what was told) counts 0.4-3.5 KB a
frame of untold bytes, against 24.5 KB before the second slab was handled. That residue is far too
small to explain the picture. The fault lies in something the tripwire does not see.


### 27. The redirect (`VICTORY_OWN_BUFFER_REDIRECT`), 2026-11-28: what was read, what is built

Asked for by the orchestrator: the title's processor base redirected to `B`'s mapping, run as an
experiment before its preconditions are in. Built on `fast/ownbuffer` at `613d3bcc5`, not on the
merge with `fast/next` (that merge is kept as `fast/ownbuffer-next` `3242b83f1`: binaries of the
integration branch keep the driver's background threads busy, the orchestrator's correction).

**Read** (decompiled C of title+0x1e86440 and its disassembly, `dis.py`; uses of the globals by
text search over the decompiled C, each named by its routine):

- title+0x1e86440(five sizes): `XMemVirtualAlloc(0, sum, 0x42000, 7)` at +0x1e8649a; the result to
  `[+0x75df188]`, the first two sizes' sum to `[+0x75df190]`; `VirtualFree(.., 0x8002)` four times
  (the import, bound to the layer's `title_virtual_free`); the third part's start to
  `[+0x75df140]` (+0x1e86513) and `[+0x75df138]` (+0x1e8651a), the fourth's to `[+0x75df148]`
  (+0x1e86547), the fifth's to `[+0x75df150]` (+0x1e86578); five `XMemVirtualAlloc(part, size,
  0x20406000, 0x27)` with protections 0x1004, 0x1404, 0x8404, 0x2404, 0x2004; one
  `XMemAllocatePhysicalPages`, the page numbers copied to `[+0x75df180]`; five
  `XMemMapPhysicalPages` (fourth, fifth, first, second, third part); then the device's method at
  +0x428 with the third part's start and a buffer of the last three parts' bytes (the placed
  resource, kept at `[+0x75df108]`), and `[+0x75df120] = [+0x75df138]`.
- **The title keeps a processor's base and a card's base apart, and turns one into the other by a
  difference of 32 bits**: `card = [+0x75df138] + (uint)(pointer - [+0x75df1b8])` in +0x378c0,
  +0x4c100, +0x248d6d0, +0x248d780, +0x517a290, +0x555e570 (`(int)pointer - (int)base`: the low
  halves subtracted, right for any two addresses less than 4 GiB apart); `offset = pointer -
  [+0x75df140]` with the resource `[+0x75df108]` in +0x248cbe0, +0x248cd20, +0x248d1b0, +0x248d500,
  +0x555e800, +0x4da8e10; `[+0x75df138]` stored whole (8 bytes) in +0x1b4d9f0, +0x4d9f510,
  +0x4eeccb0. Block numbers by `(pointer - [+0x75df1b8]) / [+0x75df1cc]` in +0x188430, +0x2474a90,
  +0x4d9f510, +0x4da9f50. The fourth and fifth parts' bases and sizes are copied once to
  `[+0x77aeb08]`, `[+0x77aeb10]`, `[+0x77aeb18]`, `[+0x77aeb20]` (+0x5eb2480). **No use found that
  keeps one of these addresses in 32 bits**; this is a search of the globals' uses, not of every
  pointer worked out from them (the arenas', slabs' and heap's own globals are 8 bytes each: section
  1 and `own_buffer.rs`).
- The view heap is `FUN_145cabb00([+0x75df188], [+0x75df190] + [+0x75df168])` in +0x2478440: the
  reservation's start, the first two parts' and the pool's bytes. So the pool's records are heap
  slots counted from the reservation's start, and the pool must lie where it lies behind the first
  two parts.
- The shutdown +0x2473090 unmaps and frees each part by its global (`XMemMapPhysicalPages(part, n,
  0)`, `VirtualFree(part, 0, 0x8000)`).

**Why the redirect moves the whole reservation and patches no store** (my decision; it differs
from the brief, which named the stores of the pool's, the fourth's and the fifth's base and kept
the card's base): with the processor's base on the mapping and the card's base where it was, every
place of the layer that reads the title's memory at an address the title gave the card would have
to turn the address first (the records of tables, the fills' sources, the copies, the heap's sync:
the layer takes the two for one address throughout, as the console does), and the view heap would
be two ranges. Moved whole, with the pool directly behind the first two parts as the title's own
arithmetic puts it, **no pointer of the title's is rewritten and none can be missed**; the layer
reads what it read, through the bus. What it costs: the card's addresses leave the low 4 GiB too,
so the address-width question covers them as well. The end state (card addresses those of a
resource of ours, processor pointers into the mapping) has the bases apart; this is the experiment
that says what reads the mapping.

**Measured** (the test `ownbuf::redirect::tests::the_mapping_gets_its_low_part_below_it`, this PC,
three rounds):

- `ID3D12Resource::Map` has no address argument; `B`'s mapping lay at 0x22babe20000, 0x22bc2680000,
  0x22bcdf80000 (and at 0x1581e2e0000, 0x1eb69ef0000, 0x2603f7b0000, 0x279d7400000 in four runs):
  above 4 GiB, on 64 KiB, another place each time.
- The system reports it as one allocation of its own base, 0xae00000 bytes, committed, type
  0x20000 (private), protection 0x404 (read-write, write-combined).
- `VirtualProtect` on it fails for read-only and for the guard flag alike (error 87): its pages can
  be neither protected nor guarded, so no write watch and no read tripwire on it.
- **What can be chosen is what lies beside it.** A placeholder of the first two parts' 11 MiB
  directly below the mapping: the first mapping had other memory below it in all three rounds; with
  a hole for both found first and its low end reserved, the next mapping landed directly behind
  that placeholder in all three (2 tries, 0.2 s). The system puts the mapping at the lowest free
  place that fits (derived from these three).
- The title's second cut of that placeholder is refused (error 487: the part is whole already);
  `xmem` answers it as done.

**Built** (all behind `VICTORY_OWN_BUFFER_REDIRECT`; nothing changes without it):

- `victory_loader::own_buffer::MAKE`: the entry of title+0x1e86440 (19 bytes compared, 5 taken:
  three pushes) tells the five sizes. The one patch of the title's for the redirect; not placed,
  nothing is moved.
- `victory_gpu::ownbuf::redirect` (`ownbuf/redirect.rs`): at the reservation `B` is made in card
  memory the processor maps with the placeholder below it ([`place`], 8 tries, else nothing is
  moved and the run goes on as without the switch), the title is given `mapping - 11 MiB`, and `B`
  stands for the buffer from that moment. Where an address of the reservation cut to 32 or to 40
  bits would lie is reserved without access where free (a use of a cut pointer faults at its
  instruction).
- `xmem`: `VirtualFree`, `VirtualProtect` and `XMemMapPhysicalPages` of the title's on memory of
  the mapping are answered as done and counted; the second cut below it likewise.
- With the reservation on the mapping nothing of the mirror runs: no mirror is allocated, no
  telling (`tell_all`, `told`), no compare, no reads' telling, no fills' sources told, no net; the
  give-backs', write-back's and heap writers' hooks return at once (counted); a submission's batch
  holds only the fills and copies the card does from `B`.
- The view heap's write watch covers the first two parts only (`watched_len`); the pool's records
  are known by the title's patched stores alone (renderer port 2). **A writer of records in the
  pool that those patches miss is not found in this mode.**
- `VICTORY_OWN_BUFFER_REDIRECT=high`: the reservation above 0x30000000000 as ordinary memory,
  everything else as before (for the address-width question alone, without the mapping).

**How the remaining readers are counted in the run:**

- the layer's own reads of the mapping on the processor, per frame, in reads, KB and ms: every copy
  of title memory out of it (`copy_mapped`), of them the fills at the recording, the fills at the
  submission, the title copies at the submission and at their place; descriptor records through
  `record_at` and `view` (every read counted, one in 16 timed). Not counted one by one: the records
  read at the other places of `draw.rs`, `tablefill.rs` and the heap's sync (their time is in the
  timeline's spans and in the sampler);
- the title's reads cannot be counted one by one (no guard on a mapping). **The sampler**
  (`VICTORY_OWN_BUFFER_SAMPLE=<ms>`): every thread stopped for a look every so many ms; a look
  counts for its instruction if a general register holds an address of the mapping, by the part
  that address lies in. A load through the bus is a thousand times an ordinary one, so a thread
  that reads the mapping is found at its loads. Derived, not exact (the module says how it errs);
- the title's allocator routines that read bookkeeping in the buffer count their calls
  (`VICTORY_OWN_BUFFER_ALLOC_COUNT=1`, five byte-checked entries: the two slab pops, the two takes
  of a pool block, the fixed-size pool's take with whether the pool's elements lie in the mapping).
  `VICTORY_GFX_ALLOC=count` of `fast/gfxalloc` is not in this binary (it came with `fast/next`).

**Assumed, not shown:** that what the title's processor stores into the write-combined mapping is
in card memory when the card runs the list that reads it (as every Direct3D 12 program assumes of
its upload memory: a locked instruction or a call into the system empties the processor's
write-combining buffers, and many lie between a store and a submission).

### 28. Run 22, before it is made: the bare redirect, whole film

- What for: the first measurement with the title writing `B` itself. Frame time and the
  submitting thread's time against run 17 (switch off) and run 20 (the mirror's best set); the
  picture by stray frames against both; and the table of what still reads the mapping, by cost:
  the layer's reads (the counters), the title's (the sampler, the allocators' call counts).
- It carries: `VICTORY_OWN_BUFFER_REDIRECT=1` on run 20's set (`MAPPED`, `DIRECT`, `MARKS`,
  `POOL_LINES`, `FILLS_CARD`, `COPIES_CARD`, `HEAP_READS`, `WIDE`, `FORCE`: if the reservation
  cannot be moved the run is run 20 again and says so in its log), `VICTORY_OWN_BUFFER_SAMPLE=10`,
  `VICTORY_OWN_BUFFER_ALLOC_COUNT=1`. No `VICTORY_AB`: one suspect. Not P4's joint, not binding
  by holder (the orchestrator's choice: bare first). Timelines at 200, 208, 216, 224 s as before;
  frames dense and full-size as before; own warmed cache, warmed with `--again` directly before
  the run with the binary staged before the warm.
- What I expect (**derived**, section 26): slow. Renderer port 2 compares about 50,000 slots a
  frame where they lie and the draws read about 18,000 records: at 0.8-3.4 us a load 40-170 ms
  and 14-61 ms a frame. If so, the run says which of the two is the larger and what else is beside
  them; the film runs on the clock, so a slow run has fewer frames, not a longer film.
- What would make it no result: the reservation not moved (log: "nothing is moved"); a fault at a
  cut address (the log names the range; then `VICTORY_OWN_BUFFER_REDIRECT=high` is the next run,
  to tell the address width from the mapping); `being made` drops or busy driver threads.

### 29. Run 22, as it ran: the bare redirect works, and costs 187 ms a frame as it stands

`20261128-080402-ownbuf-22-redirect`, binary `0e542f59f` staged at `bench\ownbuffer-exe\victory.exe`
(the old one beside it as `victory-3950c6a9b.exe`), library warmed with `--again` (3,263 made in
674 s, 7 without a host pipeline; 3,263 in the library), cache `cache-own`, frames in `cap22`,
timeline in `tl22`. Everything below is **measured** in that run unless marked.

**Self-check first.** `being made` drops in the world: 0. Driver background threads: 1.4 ms a frame
(mean of 27 lines, most 8.0); 42,059 ms since the start at the world's beginning and 42,089 ms at
its end, so the driver worked before the world and rested in it. `slow_loads=65`,
`slow_loads_ms=29794` (run 17: 23 and 17,698; run 20: 15 and 2,019; run 21: 24 and 3,441): more
than a handful, all before the world (library saved 13:05:28, the world's first line 13:05:46). No
device loss, exit code 0, the film whole (world 247.3 s). **The instruments were on**: the sampler
(a pass over 135 threads every 12.6 ms, 5.16 ms a pass, one thread stopped at a time), the five
allocator counters, the redirect's counters (one record read in 16 timed). The times are those of
this configuration: an upper bound for the redirect alone, by how much is not measured.

**The reservation was moved.** `0x1d648470000+0xb900000`: the first two parts
`0x1d648470000+0xb00000` in ordinary memory, the pool, the fourth and the fifth placeholder on B's
mapping `0x1d648f70000+0xae00000` (third try, 359 ms; the ignored test needed two). The title's
globals named that buffer two seconds later (`the title's globals name the buffer where the
reservation was moved to`). Its 2 `VirtualFree` and 3 `XMemMapPhysicalPages` on the mapping were
answered as done. The view heap's write watch covers the first two parts only.

**The address width (ask 1).** Both cut images of the reservation were free and reserved without
access (32 bits: `0x48470000+0xb900000`, 40 bits: `0xd648470000+0xb900000`; 189,440 KB each, 0 KB
taken already). The film ran whole without a fault: no instruction this film runs used an address
of the reservation cut to 32 or 40 bits. (Code the film does not run is not covered.) Run `22h`
(`REDIRECT=high`) is not needed for this question any more.

**Frame time** (dense capture, the film on the clock):

| run | world frames | seconds | ms a frame | harness mean | list calls, all threads | per list call |
|---|---|---|---|---|---|---|
| 17 (switch off) | 4,833 | 247.7 | 51.3 | 53.5 | 160.3 ms | 6.1 us |
| 20 (mirror, best set) | 4,290 | 241.5 | 56.3 | 60.1 | 155.4 ms | 5.8 us |
| 22 (redirect) | 1,326 | 247.3 | **186.6** | 206.1 | 407.5 ms | 15.0 us |

By 30 s of the world, run 22: 215.6, 182.4, 187.7, 218.4, 206.6, 200.1, 157.7, 157.8, 143.6 ms.

**The submitting thread** (timeline, 8 frames each at 200, 208, 216 and 224 s of the run; 207.6,
163.1, 248.4 and 178.8 ms a frame there): `submissions joined` 182.2, 146.6, 221.0, 161.5 ms a
frame (run 17: 28.9-35.2; run 20: 42-50). `a copy's refresh` 223.4, 183.5, 263.8, 206.0 ms of span
time a frame, each long one 103-115 ms, on the submitting thread or on one wide thread it waits
for. `own buffer: the batch's list` 5.1, 2.9, 3.1, 2.7 ms (run 20's `take_batch`: 18-20 ms). The
card runs 34.8, 28.1, 29.4, 25.1 ms a frame and is idle 173, 135, 219, 154 ms between submissions.

**The picture.** `oneframe.py`: 230 candidates in 1,323 frames (run 17: 362 in 4,831; run 20: 555
in 4,287); at 5 frames a second two neighbours lie 187 ms apart, so motion counts and the rate is
not comparable. The sheet of the 37 the candidates' rule keeps (`thumbs.py`), viewed: **no stray
region in any**; scenes and credits cards whole, the beach with its known dark patch. The other 193
candidates were not viewed singly. The full frame at 126 s beside run 17's: the same shot, whole,
the tone banding in both (expected from this folder, not counted).

**What still reads the mapping, by cost** (per world frame; means of the log's lines in the world):

| reader | reads | bytes | ms a frame | thread | known by |
|---|---|---|---|---|---|
| six host copies of ranges at the top of the fifth placeholder, refreshed whole (`memory not watched`) | 191 pieces, each range 1.23 times | 5.6 MB (5.9 by the copy's counter) | **202.8** (`copystat`), 210.8 (the copy's counter); 27.5 MB/s | submitting thread, or a wide thread it waits for | measured |
| descriptor records read where they lie (`record_at`, `view`) | 66,539 | 780 KB | **100.5** summed over the threads (1.5 us a read) | the title's recording threads | measured, 1 in 16 timed |
| the view heap's sync (runs of marked slots, port 2) | 2,445 | 508 KB | 12.4 | submitting | measured |
| title copies at their place | 28 | 166 KB | 5.2 | submitting | measured |
| title copies at the submission | 6 | 37 KB | 1.2 | submitting | measured |
| fills (root constants early, fills at submission) | 0 | 0 | 0 | | measured: all done on the card from B |
| the title's own code with a register in the mapping | | | 4.3 at 10 ms a look (5.4 at the passes' 12.6 ms) | title | derived from the sampler |

The six ranges (the same in every line; start in the fifth placeholder, bytes, ms a frame):
`P5+0x5cef384` 3,160,000, 131.7; `P5+0x5c5a9b8` 608,000, 25.7; `P5+0x56ed698` 300,000, 14.0;
`P5+0x54f1224` 280,028, 12.6; `P5+0x5736b68` 104,000, 5.0; `P5+0x54aee88` 80,000, 3.7.

Against what was expected (section 27, derived): port 2's slots 40-170 ms and the records at draws
14-61 ms. Found: the sync 12.4 ms (it reads runs, not slots) and the records 100.5 ms; the largest
reader was not on the list.

**The title's own reads (ask 4)**, by the sampler (336 s since the reservation, 26,627 passes;
3,412,057 looks, 17,384 in the title's code, 571 of them with a register in the mapping; ms a frame
at 10 ms a look over the world's 1,326 frames, so the 90 s before the world are in, and a register
that points into the mapping is not a read: rough): `+0x4f13a50` 2.1 (fifth placeholder; 276 of its
looks at `+0x4f141a9`), `+0x3261fd0` 1.0 (fifth placeholder, 16 places), `+0x35a3b80` 0.15,
`+0x50ebad0` 0.14, `+0x51fc140` 0.11, `+0x4da33f0` 0.09, `+0x5244d50` 0.08, the rest under 0.07
each. **The three allocators (M13)**, calls a frame (mean, median, most): slab pops `+0x4f3f960`
294.5, 259.8, 833.5; the second slab's `+0x4f3fad0` 138.2, 142.0, 378.4; pool-block takes
`+0x4e9b480` 66.5, 68.7, 85.5 and `+0x50b8970` 13.9, 16.5, 20.0; fixed-size pool takes `+0x1377e0`
104.5, 84.3, 719.5, of them 0.5 from a pool whose elements lie in the mapping. In the sampler:
`+0x4f3f960` 0.03, `+0x4e9b480` 0.02, `+0x4f3fad0` 0.02 ms a frame. The layer's functions with a
register in the mapping, same measure: `victory_safe_stream_at` 127.7 (fifth placeholder: the whole
copies), `draw::State::tables` 48.3, `descriptor::record_at` 30.4, `HostHeap::mirror` 18.1,
`draw::State::bind` 15.5, `victory_safe_copy` 4.7, `draw::heap_look` 3.4, `descriptor::view` 2.5,
`victory_safe_changed_at` 1.7, `port_descriptors::copy` 1.3 (all in the pool but the first).

**Where the six copies come from** (read in the code; that this path is theirs is derived, no line
of the log names the copy): `draw::State::heap_buffers` makes every buffer view of the view heap
ready once a frame for shaders that pick a view by a computed index. With `VICTORY_MAPS_ASIDE=1`
(installed) it hands the pass to `HostList::refreshes_coming`, and `take_coming` (`host.rs`) makes
`Step::Refresh` of what the pass found. `Shadow::refresh`, where the owned buffer's two tests stand
(`is_owned`: B itself needs no refresh; `from_owned`: another copy of the buffer's memory is taken
from B on the card), is not passed; the other branch of `heap_buffers` does pass it. In run 20 the
same steps asked the write watch and copied nothing whole (its log: 0 ranges); on the mapping there
is no watch, so `Shadow::update_free` copies the range whole out of card memory. **Not determined**:
whether the six are B's own copy (then each piece is read from the mapping and written back to the
same place, and a title write that falls between the two is undone) or copies beside B (exact
copies). One log line where the steps are made tells. In the mirror's runs the same path copied
title memory into those copies without B's telling (derived, not looked at further).

**What follows** (my reading, for the orchestrator to decide):
- `VICTORY_GFX_ALLOC=check` is not the next run by cost: the allocators read the mapping about 620
  times a frame and stand at under 0.1 ms a frame in the sampler.
- The next run is the redirect again with the heap pass's refreshes passing the two tests (expected
  to take about 200 ms a frame away: derived, to be measured) and the sampler off, the counters
  left on. Then the records are first: 100 ms a frame over the recording threads and 12 ms on the
  submitting thread, and 15.0 against 6 us a list call. Their remedy is port 2's (the pool's
  records, slots 360,448 on, kept where the processor reads cheaply; the first two parts of the
  heap already are ordinary memory).
- Not looked at in this turn: what a folded-in run needs of `fast/next` and of P4's joint.

The lines of this section are added up by `tools/bench/ownbuf/redirect.py` (frames from the capture,
the redirect's and the allocators' lines in the world) and `tools/bench/ownbuf/sampler.py`.

### 30. Run 23, before it is made: the redirect without its two largest readers

**What it is for** (the orchestrator's brief after run 22): the same whole-film run with the two
readers that made run 22 slow taken away, both in one run, and the table of what is left read off
the log instead of derived.

**The change it carries** (on `0e542f59f`; nothing changes without `VICTORY_OWN_BUFFER_REDIRECT=1`):

1. **The six copies.** Settled by reading before the run: they are **copies beside `B`**, not `B`.
   `draw::heap_buffer_pass` keeps one span for each host copy its views show (a map by the copy),
   and `descriptor::host::copy_of` gives a view that is off its elements (`off_elements`: a
   structured view whose offset in its buffer is no multiple of 16 nor of its stride) a copy of its
   own bytes (`shadow::exact`); `B` itself would have come as one span. Naming `B` at its offset
   in the draw is not open to these views as they are (a D3D12 structured view counts its first
   element in elements, read in `off_elements`' reason), so the copy stays, but its bytes no longer
   pass the processor: `HostList::take_coming` asks `ownbuf::coming`, and a copy beside `B` becomes
   a step that queues `CopyBufferRegion(copy, B)` in the list of ours that runs ahead of the
   submission's lists (`ownbuf::card_refresh`, the fills' list); a span of `B` itself becomes
   nothing. 0 bytes read. Every such copy is written out once (`a host copy beside B over the
   buffer's memory`: its start and length, its part of the buffer, what was asked, how it gets its
   bytes, the thread), and a refresh that still reads the mapping whole (`Shadow::update_free`) is
   written out the same way with `READ WHOLE` and counted on the line `copies beside B per frame`.
   Not changed: the mirror's runs (no redirect) go the old way.
2. **The records.** A side store in ordinary memory beside the title's view heap
   (`port_descriptors`: 32 bytes a slot, the heap's length; kept whenever the redirect is asked
   for). Fed by: the title's six patched stores (the stub puts `ymm0` at the slot's offset after
   the heap's store: `descriptor_sites::apply_with`, a fifth cell behind the marks; byte-checked as
   before, the stub tested in code of a test's for all six sites); **our device's descriptor calls**
   (`descriptor::record`: every make-view and make-sampler call; `copy_simple` and with it
   `copy`); the title's `memcpy`/`memmove` imports into the heap (port 2's hook, which no longer
   reads the words back out of the heap); the layer's own copies of title memory into the heap
   (title buffer copies at the submission and at their place). Not fed: any other store of the
   title's into the heap. So the second filler `+0x4fd29e0`, the copying writer `+0x4e310f0` and
   its third way (`+0x317a0` to `+0x4fd2b50`) need no hook of mine: all of them write through our
   device's `CopyDescriptorsSimple` or `0x230` (read in `re_notes/bindholders.md` 10.13-10.15 of
   `fast/bindholders`; **nothing was cherry-picked**, the feed is at our device's calls as the
   binding-by-holder agent's new form has it).
   Readers: every read of a record's three words goes through `ownbuf::records::words` now
   (`record_at`, `view`, and the twelve places that read a slot directly: `descriptor/host.rs` 4,
   `draw.rs` 5, `tablefill.rs` 3), counted by the reading place (`#[track_caller]`), and the heap
   sync's runs through `records::run`. Only the heap's part on the mapping (the pool) goes this
   way; its first two parts are ordinary memory.
   `VICTORY_OWN_BUFFER_REDIRECT_RECORDS` (alternated by `VICTORY_AB`, 8 s phases): **on**, readers
   take the side store and the mapping is not read; **off**, they read the mapping as in run 22 and
   each record read is compared with the side store (three words; the sync's runs slot by slot),
   differences counted by reading place and by range of 4,096 slots, the first 24 written out in
   full. A record that differs is looked at once more after the thread gives up its turn (a patched
   store writes the heap, then the side store): what agrees then is counted apart.
3. **Instruments.** Sampler off, allocator counters off (M13 is not a cost: 0.03 ms each, run 22).
   The by-site counters stay (thread-local, added up every 2,048 reads).

Also in it: a placed title copy whose destination is the mapping is no longer read back to see
whether its memory was there (the mapping is).

**Assumed, to be shown by the run:** the side store starts as zeros and the heap's pool as fresh
card memory (zeros); the trailing 20 bytes of a slot play no part (the layer reads three words).

**What will be read off it, in this order:** driver background figure and `slow_loads`; the
reservation moved and the stores patched with the side store (6 of 6); per set of the switch:
frame time over the same film windows against run 17 (`windows.py`), submitting-thread time, the
line `copies beside B per frame` (read whole: 0 expected), the records' line (reads from the side
store and out of the mapping, their time, differences), strays per phase; the named copies; the
table of remaining readers. If the differences are 0 or in slots no draw uses, the side store
stands; if not, the lines name the reader and the slots, and `REDIRECT=high` with a write watch
is the later run that catches the writer.

### 31. Run 23, as it ran: 54.8 ms a frame with the side store read, against 50.2 without the switch

`20261128-090914-ownbuf-23-redirect-records`, binary `250a252f2` staged at the same path (the two
older ones beside it as `victory-0e542f59f.exe` and `victory-3950c6a9b.exe`), warmed with `--again`
(3,263 made in 32 s, 7 without a host pipeline; 3,263 in the library), cache `cache-own`, frames in
`cap23`, timeline in `tl23`. **Measured** in that run unless marked.

**Self-check.** `being made` drops: only before the world (the last at 14:10:09, 9 draws a frame);
0 in the world's lines. Driver background threads 0.7 ms a frame (mean of 29 lines, most 7).
`slow_loads=50`, 7,595 ms, before the world. No device loss, exit code 0, the film whole (247.2 s).
Sampler and allocator counters off.

**In place.** The reservation `0x169ce540000+0xb900000`, the mapping `0x169cf040000+0xae00000`; the
title's globals named it; 6 of 6 record stores patched, each with the side store; the side store
38 MB beside the heap.

**Frame time by set of the switch, over the same film windows** (`windows.py`, 8 s phases, the
first second of a phase left out):

| set | phases | ms a frame | run 17 there | ratio | run 20 there | ratio |
|---|---|---|---|---|---|---|
| mapping read and compared (switch off) | 15 | 78.3 | 50.4 | 1.55 | 55.4 | 1.41 |
| **side store read** (`VICTORY_OWN_BUFFER_REDIRECT_RECORDS`) | 16 | **54.8** | 50.2 | **1.09** | 55.7 | 0.99 |

Whole film, both sets mixed: 3,815 world frames in 247.2 s (64.8 ms). Run 22 was 186.6 ms.

**The submitting thread** (timeline, 8 frames each): in the two windows at 52.2 and 45.8 ms a frame
(208 and 224 s; the side store's phases by their frame time and by `the heaps' records: pages read
and compared` at 0.7 and 0.9 ms: derived) `submissions joined` is 37.2 and 31.7 ms a frame (run 17:
28.9-35.2; run 20: 42-50; run 22: 147-221), `own buffer: the batch's list` 3.4 and 3.3 ms, the card
runs 26.6 and 27.4 ms and is idle 25.6 and 16.6 ms. In the other two (99.6 and 99.9 ms a frame):
`submissions joined` 64.9 and 36.8, the heaps' records 5.8 and 10.1 ms. `a copy's refresh` is
6.8-12.5 ms a frame of span time in all four, the longest 1.5-1.9 ms (run 22: 184-264 ms, each
103-115 ms).

**Part 1, the six copies: gone as a read.** `copies beside B per frame`: 0.0 refreshes read whole
out of the mapping in every line of the run; 99-119 copies a frame (median by set) given their bytes
from `B` on the card, 4.6 MB a frame; 1.0 refresh of `B` itself left out. 64 copies were named (the
log's limit), all with `from B on the card`, none with `READ WHOLE`: run 22's six among them
(`P5+0x5cef384` 3,160,000 bytes, `P5+0x5c5a9b8`, `P5+0x56ed698`, `P5+0x5736b68`, `P5+0x54aee88`),
smaller ones at the top of the fifth placeholder, many of 4 to 0x214 bytes in the fourth
placeholder and one in the pool (`+0x12df30`, 0x1f8 bytes); the thread that asks is the submitting
one. So the copies of run 22 were copies beside `B` (now also measured, not only read).

**Part 2, the records.** Per frame, median of the lines of each set (`byset.py`):

| | mapping read and compared | side store read |
|---|---|---|
| records read out of the mapping | 165,800, 225.9 ms over the threads (1.36 us each) | 0 |
| records read from the side store | 0 | 163,840, 7.5 ms over the threads |
| the sync out of the mapping | 17.5 ms | 0 (2,427 runs from the side store) |
| all counted reads of the mapping | 168,185 reads, 2.7 MB, 251.5 ms | **29 reads, 182 KB, 6.0 ms** |

(Run 22 counted 66,539 record reads a frame: only `record_at` and `view` were counted then; the
twelve direct reads are in now. The 225.9 ms are summed over the recording threads and the
submitting thread, not a frame's time.)

**The compare** (mapping phases; 149 lines, every record read compared):

- **Every reading place of a draw's or dispatch's table: 0 differences in the whole film.**
  `draw.rs:4703` (20,956 reads a frame), `:4868` and `:4898` (12,303 each), `:4163` (9,844),
  `:2368` (8,602), `:4243` and `:4775` (5,445), `:4778`, `:4966`, `:1811`, `:5156`: all 0.
- **The sync's runs: 0 slots differed.**
- **4,469,655 differences, all at the heap pass's reading places** (the pass that goes over the
  heap's slots in rounds for shaders that pick a view by index, not through a table):
  `host.rs:3827` (`HostHeap::mirror`) 2,232,185; `draw.rs:739` (`heap_look`, the pass's census,
  diagnostics) 2,124,719; `function.rs:250` (the pass's `record_at` in a closure) 43,261;
  `host.rs:2301` and `:2468` (the pass's texture slots) 19,176 and 19,173; `draw.rs:3256`
  (`heap_textures`) 19,114. About 3,000 a frame (derived: the sum over the mapping phases' roughly 1,500 frames) of the 41,600 records a frame these places read. Spread
  evenly over the pool's slot ranges (the twelve largest of range and place all near 30,000).
  201 more agreed at the second look (the store's two writes a few instructions apart).
- **The 24 written out are all of one kind**: the heap holds no view record (`00000000 00000000
  bf800000`: other data of the frame allocator) and the side store holds a view record (first word
  `45495676`, the tag) that one of the fed writers put there earlier. That is port 2's own stated
  assumption ("a slot whose view record the title overwrote with other data keeps showing its old
  view"), now counted. **Not measured: the kinds of the other 4.47 million** (the line counts
  places and ranges, not whether the heap's or the side store's words are a view). A difference
  where the heap holds a view and the side store another would be a writer of records that is not
  fed; none was written out, and no table's read differed, but the count by kind is missing.
- Descriptor copies with their source on the mapping: 0.

**The picture.** `oneframe.py`: 140 candidates in 1,977 frames with the side store read (70.8 per
1,000; run 17: 75), 213 in 1,348 in the mapping's phases (158; fewer frames a second, so motion
counts more). The sheet of the 53 the candidates' rule keeps, viewed: **no stray region**; two are
cross-fades between a scene and a credits card and between two cards (card changes, not faults);
the beach with its known dark patch.

**What still reads the mapping with the side store read** (per frame, median of its lines):

| reader | reads | bytes | ms a frame | known by |
|---|---|---|---|---|
| title copies at their place (source in the mapping) | 24 | 142 KB | 4.65 | measured |
| title copies at the submission | 6 | 37 KB | 1.35 | measured |
| descriptor records, the sync, fills, copies beside `B`, descriptor copies | 0 | 0 | 0 | measured |
| the title's own code | | | 4-5 | run 22's sampler (derived; not measured again) |

**What it comes to.** The redirect with both readers taken away runs the film at 54.8 ms a frame
where run 17 (no owned buffer) has 50.2 and run 20 (the mirror's best set) 55.7: the mirror's cost
is gone and 4.6 ms a frame are left over run 17, of which 6 ms of counted reads are the title's
copies out of the buffer (30 a frame; the card can do them, `card_copy` does so for copies within
`B`). The side store is right for everything a table's reader read in this film. What is open is
the heap pass: with the side store it sees old view records where the heap has other data (about
3,000 slots a frame) and makes them; the next run should count the differences by kind (view or
not, on either side) at the heap pass's places, which settles whether any of them is a record the
side store lacks, and say whether the pass has any business in the pool at all (whether a view a
shader picks by index ever lies in the frame allocator's memory: not read yet).

Scripts: `tools/bench/ownbuf/records.py <run.log>` adds the records' line up by reading place;
`byset.py` has the redirect's lines by set; `windows.py`, `oneframe.py`, `thumbs.py` as before.

### 32. Run 24, before it is made: the last reads, the heap pass, and the account

**What it is for** (the orchestrator's brief after run 23; three parts, one run): (1) the title
copies still read out of `B` on the processor (run 23: 30 a frame, 6 ms) and the heap pass's
differences; (2) a time result for the whole film with the side store read throughout, the compare
replaced by a cheap sentinel; (3) **the account of what unified-memory machinery still runs under
the redirect**, which orders what follows. `fast/next` `35811cb22` is merged (through
`fast/ownbuffer-next` `3242b83f1`, no conflicts), so `VICTORY_OWN_RESOURCES` is in the binary and
is the one switch alternated (`VICTORY_AB=8,VICTORY_OWN_RESOURCES`): the account comes out once
with the owned resources off and once on.

**The change it carries** (on `34eed9fdd`; nothing changes without `VICTORY_OWN_BUFFER_REDIRECT=1`,
except the account's counters with `VICTORY_OWN_BUFFER_ACCOUNT=1`):

1. **The heap pass: decided by reading, the side store forgets a block when the title takes it.**
   **Read** (decompiled C and `tools/title/dis.py`, build 1.0.2.1):
   - The pool's memory is given out in blocks. `+0x5c280` picks a block record off the list at
     `[+0x75df1e0]` (one whose state is `-1`, or for which `+0x4dad000` answers yes); **its only
     callers are `+0x4e9b480` and `+0x50b8970`** (the text search of the decompiled C finds two
     calls).
   - Both takes load the block's base and the block size and store the base for the caller:
     `mov rax, [rdi+0x10]` / `mov r15d, [+0x75df1cc]` / `mov [r14], rax` / `test rbx, rbx` /
     `je +0x22` (file bytes at `+0x4e9b4c7` and `+0x50b89b4`: `48 8b 47 10 44 8b 3d <disp32>
     49 89 06 48 85 db 74 22`).
   - The frame allocator `+0x4d9f450` asks its current block first (`+0x49a0`) and takes a new
     one (`+0x49b0`, which calls the take) only when that gives nothing; it then sets
     `[ctx+0x88]`, `[ctx+0x90]` (base + size) and `[ctx+0x98]`. **Derived** (`+0x49a0` itself was
     not read): inside a block it only moves forward, so the take is the one moment a block's
     memory is given out again.
   - **Not shown by reading:** that no index-picked view ever lies in the pool. So the other
     reading ("keep the heap pass out of the pool") is not taken.
   The hook (`victory_loader::own_buffer::BLOCK_TAKEN`, `apply_block_taken`): at `+0x4e9b4d2` and
   `+0x50b89bf` the six bytes `mov [r14], rax` / `test rbx, rbx` go to a stub (they name no
   address; the `je` behind sees the flags of the `test` the stub runs last; the stack is even
   there; no jump of either routine lands in the six bytes; both called `+0x5c280` before, so no
   register a call may change is live). Every byte of both places and of the two loads ahead of
   them is compared first; both are patched or neither (the first gets its bytes back if the second
   fails). The hook finds the base in `rax` and the block size in `r15` and zeroes the side
   store's bytes for the block (`port_descriptors::forget`); a take whose range is not all in the
   side store is left alone and counted. `VICTORY_OWN_BUFFER_REDIRECT_FORGET=0` turns it off.
   **Tested** (loader): the patched bytes run in a test's own code on both ways of the jump and
   tell base and size; one byte off ahead of the second place leaves both alone.
   **Assumed, to be shown by the sentinel:** a zeroed slot reads as "no record" where the heap
   holds the frame allocator's other data (the layer's readers ask for the view tag in the first
   word), and nothing reads a block's old records after the title took the block again.
2. **Title copies at their place out of the mapping: left to the landing.** A placed copy whose
   source lies on the mapping is already copied on the card (out of `B` into the destination's
   host copy); the processor read the source once more only so that title memory at the
   destination held the bytes at once (`Placed::prepare`: run 23's 24 reads, 142 KB, 4.65 ms).
   Now the destination's title memory is left to the landing, as for a copy with flights in the
   air (the bytes are declared a shader's write and land before the title is told of the
   submission), **unless a step of the same submission reads the destination on the processor**
   (`place::cpu_reads`: the kinds `read_by` knows); then it is read as before, and counted.
   `VICTORY_OWN_BUFFER_REDIRECT_PLACED=0` turns it off. **Left as it is:** the 6 title copies a
   frame done on the processor at the submission (37 KB, 1.35 ms): their destination has no host
   copy, so nothing on the card can take them; the title's copy commands on the card are the
   owned-resources agent's.
3. **Part 2: fixed set.** `VICTORY_OWN_BUFFER_REDIRECT_RECORDS=1` for the whole film (not in
   `VICTORY_AB`), timeline on, sampler off. **The sentinel** (`ownbuf::records`): in every 64th
   frame every 256th record a thread reads from the side store is also read out of the mapping
   and compared (derived from run 23's 165,800 reads a frame: about 650 loads, 0.9 ms, once in
   64 frames), counted only, by
   kind: (1) both hold a device record, not the same (two writes of one slot noted in another
   order than stored, or a copy that is not fed); (2) the mapping holds a device record, the side
   store none (a writer that is not fed); (3) the mapping holds other data, the side store an old
   device record (what run 23's heap pass saw: the forgetting missed it); (4) neither holds a
   device record (the heap's other data against the side store's zeros: no view either way). By
   reading place too. A record that differs is looked at once more after the thread gives up its
   turn, as in run 23.
4. **Part 3: the account** (`ownbuf::account`, diagnostics only, counters only; lines
   `own buffer account [section] per frame`, added up by set with `tools/bench/ownbuf/account.py`).
   Regions: the reservation's first two parts (ordinary memory), its pool, fourth and fifth
   placeholder (on the mapping), below 4 GiB, the tiled heap's processor side and card side
   (`ownres::side_of`; loaded chunks lie on the card side), the general heaps `0x9........`, the
   transient pool `0xa........`, other. Sections:
   - `step`: count, KB and ms by kind of step: title copy commands on the processor, those done
     on the card within `B`, fills by themselves, fills as a batch (the batch's time), fills on
     the card from `B`, copies at their place, those left to the landing, refreshes
     (`Shadow::update`), sends to copies in the card's memory (no time of their own).
   - `copy`: the title's copy commands done on the processor by (source region, destination
     region); `copydst`: by the destination's title buffer class (`port_classes::class_at`),
     whether it lies in the shader-visible heap, whether a host copy holds it. **Not counted:**
     whether the title's processor reads the destination later; the class and the host copy are
     what is known at the copy.
   - `root`: root-constant copies by the source's region, inside a title buffer object or not
     (`port_classes::object_end`), taken at the recording or at the submission; `fill`: all fills
     at the submission by source region.
   - `refresh`: by region, kind of copy (window, title buffer, card copy) and the kind of read
     that asked **last** for the copy (`bufmap::Read`; the heap pass's count as heap views):
     count, MB asked, KB copied, ms. A copy two kinds of read ask for in one submission is
     counted under the later one.
   - `watch`: askings of the write watch by the same three (askings, MB asked about, kernel
     askings, MB the kernel walked); an asking outside a copy's refresh has the copy kind `none`.
   - `land`: landings by region and class; `guard`: blocks made read-only, MB, guard faults by
     region; `send`: ranges and KB sent to copies in the card's memory by region.
   **Not in it:** the owned resources' own kind of a landing's destination, and the relay's and
   the copy-back's time by region (the log's own sums stay).

**Shared files touched:** `own_buffer.rs` (loader: the two places, `apply_block_taken`, tests),
`port_descriptors.rs` (the forgetting), `run.rs` (the takes patched), `host.rs` (`run_deferred`
gets the submission's processor reads; the account's calls in the steps, the batch's update and
fill, the root constants' maker, the heap pass's refreshes, the card sends), `host/place.rs`,
`shadow.rs` (the read that asked last: one cell, three small functions, one line in `refresh`),
`watch.rs` (six counting calls), `bindholders.rs` (its one direct read of a record's words goes
through `record_words`).

**What will be read off it, in this order:** driver background figure and `slow_loads`; the
reservation moved, the stores and both takes patched; by set of `VICTORY_OWN_RESOURCES` and for
the film as a whole: frame time over the same film windows against runs 17 and 20
(`windows.py`); the timeline's verdict on what binds the frame; the redirect's lines (counted
reads of the mapping: the placed copies' share gone or not); the sentinel's counts by kind and
place; the forgetting's blocks, MB and ms; the account's sections; strays.

### 33. Run 24, as it ran: 53.6 ms a frame over the film; the account

`20261128-112633-ownbuf-24-redirect-account`, binary `1832d4df1` staged at the same path (the older
ones beside it as `victory-250a252f2.exe`, `victory-0e542f59f.exe`, `victory-3950c6a9b.exe`), cache
`cache-own` (plain warm: 0 to make; `--again`: 3,263 in the library in 22 s, 0 not saved), frames in
`cap24`, timelines in `tl24`. `VICTORY_OWN_BUFFER_REDIRECT_RECORDS=1` for the whole film,
`VICTORY_AB=8,VICTORY_OWN_RESOURCES`. **Measured** in that run unless marked.

**Self-check.** `being made`: 0 in every frame line (the lines' drops are the pipelines without a
host pipeline, as before). `made=0`. `slow_loads=210`, 68,618 ms, all before the world (run 23:
50, 7,595 ms): the driver's own cache was colder at the start; the driver's background threads
used 22.5 s of processor before the world (most 103 ms a frame in one line there) and 1.8 s over
the world's 215 s (0-5 ms a frame in its lines). No device loss, exit code 0, the film whole.

**In place.** 6 of 6 record stores patched with the side store; both takes of a pool block patched
(`the takes of a pool block tell the side store`); the first block taken: `size=0x20000` (the
pool's block size, 128 KiB = 4,096 slots: measured at the take); the title's globals name the
buffer where the reservation was moved to.

**Frame time.** Whole film: **4,621 world frames in 247.7 s = 53.6 ms a frame** (run 17: 4,833 in
247.7 s = 51.3; run 20: 4,290 in 241.5 s = 56.3; run 22: 186.6; run 23's side-store phases 54.8).
By set over the same film windows (`windows.py`, 8 s phases, the first second left out):

| set | phases | ms a frame | run 17 there | ratio | run 20 there | ratio |
|---|---|---|---|---|---|---|
| owned resources off | 15 | 53.4 | 49.2 | 1.09 | 54.9 | 0.97 |
| `VICTORY_OWN_RESOURCES` | 16 / 15 | 53.6 / 54.2 | 53.3 | **1.01** | 58.0 | 0.93 |

So with the owned resources off the redirect stands where run 23 had it (1.09 of run 17): taking
the placed copies' reads away (below) did not move the frame time. With the owned resources on it
is at run 17's time in the same windows (one run, in-run alternation).

**The timeline** (8 frames each; the windows lie in the last 1.6 s of phases 24-27 by the log's
time stamps: 200 s and 216 s owned resources off, 208 s and 224 s on). The new report follows the
chain back from each present by cause (the title threads' column adds up the report's rows of
its first eighteen):

| window | ms a frame | the title's own threads outside our spans | recording in our list calls + long list calls | streaming request | the card running (in the chain) | steps of the submission (in the chain) | the card: running / idle |
|---|---|---|---|---|---|---|---|
| 200 s (off) | 79.3 | 47.7 | 3.5 | 5.4 | 2.1 | 0.7 | 34.8 / 42.8 |
| 208 s (on) | 49.3 | 25.3 | 5.5 | 7.2 | under 0.3 | 0.9 | 28.3 / 21.0 |
| 216 s (off) | 49.5 | 20.4 | 8.2 | under 0.4 | 1.9 | 1.4 | 27.6 / 21.9 |
| 224 s (on) | 57.7 | 38.3 | 5.1 | under 0.4 | 1.3 | 0.7 | 30.2 / 27.5 |

**Verdict:** what the present waits for is, in all four windows, mostly time of the title's own
threads outside our spans (20-48 ms of 49-79 ms a frame), not the card (1.3-2.1 ms of the chain;
it is idle 21-43 ms a frame) and not the submitting thread's steps (0.7-1.4 ms of the chain;
`the line: submissions joined` is 57.3, 32.0, 31.4, 37.9 ms of span time a frame). **Not
determined:** how much of the title threads' time is the title's code reading `B`'s mapping
(run 22's sampler: 4-5 ms, derived) against its ordinary work: no run without the redirect has
this chain report (run 17's timeline is the older form), and "outside our spans" also holds
whatever of the layer is not wrapped on those threads.

**Part 1a, the placed copies.** Counted reads of the mapping: **11 reads, 38 KB, 1.5 ms a frame**
(run 23: 29, 182 KB, 6.0 ms). 18.0 / 18.5 placed copies a frame (134 / 141 KB) left to the
landing; 5.0 a frame (1.0 KB, 0.04 ms) read on the processor all the same because a step of the
submission reads their destination. Left: the 6 title copies at the submission (36.7 KB,
1.43 ms): by the account their source is the pool and their destination a title buffer in the
general heaps of class "written once" with no host copy, not in the shader-visible heap.

**Part 1b, the heap pass, and part 2's sentinel.** In the lines of the world's phases: 61 sentinel frames, **29,372
records compared, 24,032 agreed, 0 more at a second look**; by kind:

| kind | count | where |
|---|---|---|
| (1) both hold a device record, not the same | **0** | |
| (2) the mapping holds a device record, the side store none | 4,187 | the heap pass's places only |
| (3) the mapping holds other data, the side store an old device record (run 23's kind) | **0** | |
| (4) neither holds a device record | 1,153 | the heap pass's places only |

Since the start, by place: `draw.rs:752` (`heap_look`) kind 2 3,833 and kind 4 1,259;
`host.rs:3869` (`HostHeap::mirror`) 630 and 24; `function.rs:250` 159 and 10; `draw.rs:3269` 86
and 5; `host.rs:2468` 82 and 4; `host.rs:2301` 68 and 11. **No table's reading place has a
difference of any kind** (about two thirds of the compares are theirs: derived from the reads'
shares by place, 34 % at the heap pass's places).
- **Kind 3 is gone**: the pass no longer sees an old view record in the side store where the heap
  has other data. The forgetting: 81 blocks, 10.2 MB, **1.19 ms a frame** (summed over the
  title's threads; 0 takes left alone).
- **Kind 2 is the forgetting's other face, derived, not measured apart:** the heap keeps a taken
  block's old records until the title writes over them, the side store dropped them at the take.
  The ones written out are of that sort (constant-buffer records `45495676 26f994f0 40f001d5`,
  a plain view `45495676 00000e0a 00000001`; the side store zeros): records only our device's
  calls write, which feed the side store in the same call. The sentinel cannot tell them from a
  record some unfed writer put there after the take. What would measure it: the forgetting keeps
  the bytes it drops in a second store, and a kind-2 record is compared with it (equal: from
  before the take).
- **Assumed, held only by the picture:** nothing of ours reads a block's records after the title
  took the block again (the title takes a block only when it is free or its fence passed).
- **The binding-by-holder agent's races (bh-s4):** kind 1 is 0 of 29,372 here, and run 23 compared
  every table read of 15 phases with 0 differing. So no draw read a slot whose two stores stood
  in another order than their two notes. Whether the raced slots are settled before a draw reads
  them or are not read by draws at all is **not determined**; the feed itself orders nothing
  (read: a patched store writes the heap, then the side store, with no lock).

**The picture.** `oneframe.py`: 150 candidates in 1,967 frames with the owned resources off (76.3
per 1,000), 153 in 2,063 on (74.2); run 17: 75. The sheet of the 48 the candidates' rule keeps,
viewed: no stray region; credits cards and their cross-fades (one between a scene and a card at
frame 6841), the room scenes.

**Part 3, the account** (per frame, mean over the lines of each set's phases in the world;
`account.py`; owned resources off | on). The kernel's figures agree with the log's own line
(226.14 askings over 840.26 MB in both).

*(a) Copies to the card, by source.*

| | what | a frame, off | on | processor time |
|---|---|---|---|---|
| in the reservation | root constants out of pool, fourth, fifth placeholder | 3,087 copies, 879 KB | 3,217, 941 KB | none: on the card from `B` |
| | copies beside `B` (views off their elements) | 4.45 MB | 4.44 MB | none: on the card from `B` |
| | title copies at their place out of the mapping | 18.0, 134 KB | 18.5, 141 KB | none; they land |
| | title copy commands on the processor (pool to general heaps) | 6.0, 36.7 KB | 6.2, 36.8 KB | 2.48 ms (the mapping read) |
| outside | **root constants out of title buffer objects in the general heaps** | **1,226 copies, 13.64 MB** | 1,202, 13.24 MB | 0.94 ms (the batch's wall time, several threads) |
| | root constants out of objects on the tiled heap's card side | 37, 4 KB | 30, 3 KB | in the same batch |
| | fills out of region "other" | 3.0, 150 KB | 3.0, 150 KB | in the same batch |
| | **refreshes of windows over the tiled heap's card side** | 99 refreshes, 256 MB asked, **10.01 MB copied** | 108, 278 MB, 12.10 MB | **11.3 ms** / 13.3 ms (summed over threads) |
| | by the read that asked last: heap views / root views / table views | 5.01 / 3.40 / 1.60 MB | 6.04 / 4.37 / 1.69 MB | 5.2 / 4.1 / 2.0 ms |
| | refreshes of card copies in the general heaps | 582, 507 MB asked, 3.47 MB copied | 574, 498 MB, 3.41 MB | 2.0 ms |
| | refreshes of windows in the general heaps (table and heap views; index 190 KB, vertex 24 KB) | 67, 55 MB asked, 2.14 MB copied | 66, 54 MB, 2.20 MB | 0.65 ms |
| | refreshes of card copies in the transient pool `0xa` | 314, 962 MB asked, 0 copied | 314, 940 MB, 0 | 0.06 ms |
| | sends to copies in the card's memory (general heaps) | 115 ranges, 2.11 MB | 113, 2.13 MB | not timed apart |
| | textures (the frame line's own; not in the account, first upload against rewrite not split) | 9.3 MB, 0.29 ms | 5.5 MB, 0.02 ms | |

All refreshes: 1,066 a frame, 1,810 MB asked, 15.6 MB copied, 14.0 ms summed over threads (on:
17.8 MB, 16.1 ms). (MB of copied bytes are the account's KB by 1,024.) **The title's copy commands done on the processor are 8.5 a frame and 37 KB**
(6.0 pool to general heaps, 2.5 within the general heaps of 0.02 KB), not thousands: the "4,237
copies, 14.5 MB" read off run 23 as title copy commands are the fills (the step counter counts
copies and fills in one number: read in `run_deferred`), that is the root-constant copies again
(derived: 4,329 fills of 14.64 MB a frame here against 4,349 root-constant copies of 14.50 MB).

*(b) The write watch.* Askings 1,205 a frame over 660 MB (on: 699 over 446 MB). Kernel askings:
226 a frame walking 840 MB, 3.13 ms, 2,110 pages of 4 KiB found written (8.2 MB: 99 % unchanged);
on: 191, 833 MB, 2.64 ms.

| range | askings | MB asked about | kernel askings, MB walked | who |
|---|---|---|---|---|
| general heaps `0x9`, outside a refresh | 154 (on: 108) | 28.4 | **220.6, 624.5 MB** (on: 185.5, 622.6) | the submission's asking ahead of its refreshes |
| general heaps, card copies | 397 | 55.2 | 0.1 | refreshes for table views (126, 29.2 MB), heap views (229, 24.9 MB), others |
| general heaps, windows | 67 | 54.8 | 0 | refreshes for table views (36, 29.7 MB), heap views (24, 22.0 MB), index, vertex, root views |
| tiled heap's card side, outside a refresh | **488 (on: 21.6)** | 246.5 (on: 10.3) | 0 (view memory: the guards answer) | not a copy's refresh (textures and checks: not split further) |
| tiled heap's card side, windows | 99 | 255.9 | 0 | refreshes for root views (40, 110 MB), heap views (39, 93 MB), table views (19, 53 MB) |
| region "other" | 0 | 0 | 5.4, **215.7 MB** | the asking ahead; the range itself is not named by the account |
| the reservation | 0.13 | 1.4 (its first two parts) | 0 | |

*(c) Guards and the relay.* Blocks made read-only: 198 a frame, 12.4 MB (on: 244, 15.2 MB);
guard faults 119 (on: 132); 3.85 ms waiting for the guards' lock and 2.46 ms changing protections
(on: 4.33 and 2.74; the log's own, all threads).

| region | blocks made read-only | faults |
|---|---|---|
| tiled heap's processor side | 136.5 (8.53 MB) | **113.5** |
| tiled heap's card side | 29.8 (1.86 MB) | 0 |
| transient pool `0xa` | 19.2 | 0 |
| general heaps | 7.5 | 0 |
| the reservation's first two parts | 5.4 (0.34 MB) | 5.4 |

(The account's first number in `guard` counts calls, not blocks, in this binary; the blocks above
are its MB at 64 KiB. Corrected after the run.)
Landings: 147.6 pieces, 1,418 KB a frame (on: 144.6, 1,367 KB), **all into the general heaps**: title
buffers of class unknown 999 KB (123.6 pieces), read back 345 KB (14.0), card-only 70 KB, written
once 4 KB. Landing in all 8.2 ms a frame on the relay thread, copying back 5.6 ms (on: 6.1).

**What the owned resources change under the redirect** (this switch alone): the askings outside a
refresh on the tiled heap's card side fall from 488 to 22 a frame, textures from 9.3 to 5.5 MB and
0.29 to 0.02 ms, kernel askings from 226 to 191; the refreshes of windows over the tiled heap's
card side do **not** fall (99 to 108 a frame, 10.0 to 12.1 MB; the sets' film windows differ), nor
do guards or landings.

**The order the account gives** (off): (1) windows over the tiled heap's card side: 10 MB and
11 ms of refreshes a frame, and 113 of 119 guard faults on its processor side; (2) root constants
out of title buffer objects in the general heaps: 13.6 MB a frame (94 % of the root constants'
bytes; those in the reservation are 0.9 MB and already on the card); (3) the kernel's write
watch: 840 MB walked for 8 MB written, three quarters of it in the general heaps; (4) landings:
1.4 MB, a quarter of it into read-back buffers, 70 % into buffers of unknown class; (5) the title's own copy commands: 37 KB.

**Not in the account** (said before the run): whether the title's processor reads a copy's
destination later; the owned resources' own kind of a landing's destination; textures by first
upload against rewrite; the kernel's askings by the read that needs the answer (they are made
ahead of the refreshes).

Scripts: `account.py <bench folder>` (the account by set), `byset.py` (the sentinel's and the
forgetting's lines, sums beside medians).

### 34. Run 25, before it is made: what the title's threads in the present's chain do

The orchestrator's question, and the only one of this run: **what do the title's threads in the
present's chain do in the 20-48 ms a frame the present waits on them** (section 33: 47.7 / 25.3 /
20.4 / 38.3 ms a frame "outside our spans" on the title's own threads in run 24's four windows, the
card idle 21-43 ms a frame). A profile, not a time result. Not for this run: the heap pass's 4,187
sentinel differences, the six title copies at the submission.

**Offline first, from run 24's files (`tl24`).**

- *Which threads (measured).* 27 threads of the title's: 26 whose start the system reports as
  `title+0x2215ea1`, and `title-main`. The present comes back on one of them (4736 in run 24). The
  title gives them no names the system knows (no thread description; `SetThreadDescription` is not
  in the decompiled text). **Read:** `title+0x2215ea0` is one entry for all of them (`push rsi; sub
  rsp, 0x20; mov rdx, gs:[0x58]; mov rsi, rcx; mov rax, [rcx+0x10]; ...; mov rcx, [rsi+8]; call
  [rsi]`): the thread's own function is the first word of its parameter, that function's argument
  the second. Why the system says `+0x2215ea1` and not `+0x2215ea0` is not explained. Run 25's
  sampler names each thread's function from its unwound stack (the function called from that
  entry), without a patch.
- *What the chain's "outside our spans" holds (read in `timeline/report.rs`, `record.rs`).* A
  chain goes back from the present through who ended whose wait; a part on a thread between two of
  its waits is "outside our spans" where no span of ours lies. Waits are those through the
  functions the timeline wraps. So that time is: title code running, **our code running on the
  title's thread without a span**, the thread standing without a processor, the kernel working for
  it (a fault, a call), or a wait through something not wrapped.
- *Which of our code on the title's threads is a span, and which is not (read).* Spans on title
  threads: "a fault looked at" (the whole of the write-fault handler), "the title's
  CopyPageMappings", "the title's XMemMapPhysicalPages", "the title's DirectStorage Submit", "the
  title's Present", "the title's frame wait", "the title's ExecuteCommandLists", "the title's queue
  Signal"; runs of list calls are events of their own ("recording: inside our list calls"). **Not
  spans, so counted as the title's own time:** descriptor writes through our device (`record`,
  `record_at`, copies), the stubs of the six patched record stores and of the two block takes (the
  forgetting: 1.19 ms a frame measured in run 24, section 33), the memcpy/memmove hook, every other
  HLE call of the title's (memory, synchronisation, files), the kernel's part of a guard fault
  before and behind the handler, and the write-watch askings where they run on a title thread.
  Rather than give each a span by hand, run 25's sampler says for every sample on a title thread
  whether the instruction was the title's, ours (by function) or the system's; that is the
  measurement of how much of "outside our spans" is ours.
- *The processors (measured, the four windows of run 24).* The threads listed ran 910 / 514 / 523 /
  632 ms a frame in frames of 79.3 / 49.3 / 49.5 / 57.7 ms: **11.5 / 10.4 / 10.6 / 11.0 processors
  busy of 12 logical ones (6 cores).** Of it: the title's threads 274 / 182 / 195 / 215 ms a frame
  (3.4-3.9 processors); `victory-list-0..3` (our translation of the title's list calls, read in
  `list/thin.rs`: they wait on a condition when there is nothing) 238 / 151 / 147 / 178 ms (3.0-3.1
  processors); `victory-submit` 53 / 38 / 37 / 43 ms; our other threads 132 / 86 / 89 / 105 ms;
  the streaming threads 139 / 12 / 1 / 32 ms; and the timeline's own sampler and writer 74 / 46 /
  54 / 52 ms (in the windows alone: the old sampler spins on a processor). **Derived, not
  measured:** with ten to eleven threads busy on six cores, two threads share a core most of the
  time, so the title's code runs slower than its cycles say and may stand without a processor; how
  much of the chain that is, run 25 measures as time found in title code without cycles.

**The change the run carries** (`fast/ownbuffer`, on `d6c042d90`):

- `crates/victory-gpu/src/chainsample.rs` (new, diagnostics): `VICTORY_CHAIN_SAMPLE=<Hz>`. A thread
  of ours looks at every title thread that often: the thread is stopped (`SuspendThread`), its
  registers (`GetThreadContext`), its cycles (`QueryThreadCycleTime`) and up to 64 KiB of its stack
  (`NtReadVirtualMemory` on our own process, so a stack pointer that points nowhere fails the read
  and no more) are taken, and it goes on; nothing in between allocates or locks. The stack is then
  unwound **on the copy** with `RtlLookupFunctionEntry` / `RtlVirtualUnwind` (the title's image is
  loaded as a module, so its own unwind tables are used; what points into the copied range is
  moved into the copy before each step; a frame register that points elsewhere ends the walk). A
  thread found in a system call with the instruction and stack pointer of its last sample is where
  it was: nothing is copied or unwound. The time since the thread's sample before goes to what it
  is found at, with the cycles it used in that time:
  title code by function (`RUNTIME_FUNCTION` beginning) and the next frames; our code by function
  and the next frames that are not the standard library's; the system by the exported function
  nearest below (a wait, or another call) and the first frames of ours or the title's above; an
  exception being dispatched (`KiUserExceptionDispatch*` among the frames).
- For title code, the instruction's memory operand is decoded (`chainsample/operand.rs`: prefixes,
  REX/VEX, ModRM/SIB/displacement, string instructions; a table of which operand is the
  destination; what it does not know is "not decoded") and placed by `ownbuf::account::region`
  (`res-pool`, `res-p4`, `res-p5` are `B`'s mapping; `heaps-9` the general heaps; the stack; the
  image). Beside it one bit: a general register points into the mapping. **A limit, stated
  ahead:** the instruction a stopped thread stands at is the next one to run; a slow load is
  usually seen at the load itself or at the instruction behind it. The register bit is there for
  the second case.
- Guard faults: `watch.rs`'s handler tells the sampler each fault it counts (`chainsample::fault`:
  the faulting instruction, the region, the ticks from the handler's entry to there; a table
  without locks). What the handler cannot time, the kernel's way in and out, is measured once at
  the start: 2,000 writes to a read-only page of our own with a handler in front that goes on
  behind the store.
- The table goes to `VICTORY_CHAIN_SAMPLE_FILE` every 10 s, all of it since the start
  (`tools/bench/ownbuf/chain.py` takes two tables apart: per frame, ms and ms on a processor).
  The process's processor time is in each table's head.
- The timeline: each sample is an event from the thread's sample before to this one
  (`record::sampled`); the summary has a new section, "what the title's threads were found at in
  that chain's parts outside our spans", by kind, by thread, by title function, by our function,
  by wait. With the sampler on, the old `victory-sample` thread (4 kHz, the submitting threads
  alone, a processor of its own in every window) is not started. `STACKS` 65,536 -> 262,144.
- `tools/bench/ownbuf/go.py`: run `25`; a run may now blank `VICTORY_CAPTURE`.

Nothing changes without `VICTORY_CHAIN_SAMPLE` (one load of a cell at the frame's end, in the log's
line and in a counted guard fault). No patch of the title, no new hook.

**Shared files touched:** `lib.rs` (the module), `queue.rs` (one call at the frame's end),
`host.rs` (one call in the log), `watch.rs` (the handler's entry time and one call),
`timeline.rs`, `timeline/record.rs` (`sampled`, the old sampler's start, `STACKS`),
`timeline/report.rs` (the samples by thread, the summary's section, the trace's sample events),
`ownbuf/account.rs` (`region_name`, tests only).

**The run.** `python tools/bench/ownbuf/go.py 25`: run 24's settings with
`VICTORY_OWN_RESOURCES=1` for the whole film and no `VICTORY_AB`; `VICTORY_CHAIN_SAMPLE=1000`;
timelines of 24 frames at 100, 120, 140, 160, 180, 200, 212, 224, 250 and 280 s; capture off (the
orchestrator: off unless free; so no picture judgement from this run, and its frame time is not
comparable to run 24's by the capture alone). Cache `cache-own`, warmed again before it.

**What will be read, in this order.** The self-check (`being made`, `made`, `slow_loads`, the
driver's background threads). Then the timelines' new section: of the chain's ms outside our
spans, how much is title code on a processor, title code without one, our code by function, a
wait by its place, an exception. Then `chain.py` over the world: the 30 largest title functions,
the 20 largest wait places, the title functions touching the mapping, the guard faults by
instruction and region. The sampler's cost: its own thread's ms a frame, and the frame time
against run 24's.

### 35. Run 25, as it ran: one title job that reads `B`'s fifth part, our views table's lock, a poll with `Sleep`

`20261128-131656-ownbuf-25-chain-sample`, binary `a6cca7d1c` staged at the same path (run 24's
beside it as `victory-1832d4df1.exe`), cache `cache-own` (plain warm: 0 to make; `--again`: 3,263
in the library in 21 s, 0 not saved). The sampler's table, the timelines' summaries and the sums
below are kept in `bench\ownbuffer-exe\out\tl25` (`chain.tsv`, `timeline.N.txt`,
`chain25_world.txt`, `chainparts25.txt`, `chainexact25.txt`). **Measured** in that run unless
marked.

**Self-check: the run's times are not measurements.** `being made`: 0 from the world's first
frame line on. No device loss, exit code 0, the film whole. But the driver's background threads
used 51-130 ms of processor a frame through the whole film (run 24: 0-5 in the world; 465 s in all
against 24 s), and `slow_loads=394` (run 24: 210). That is the case `re_notes/drivercomp.md`
knows (the driver making again what it has, cause not found; its rule: run the same binary again
rather than explain the run). **Not determined** whether stopping threads inside driver calls
adds to it; a run of this binary without `VICTORY_CHAIN_SAMPLE` tells. One frame line of 5,360 ms at 232 s (none in run 24);
in the ten seconds around it the title's presenting path stood in `title+0x4fb0ad0` (below).

**What the sampler cost, and what it could not do.**

- It asked for 1,000 looks a second at each thread and made about 250-300: a round over the
  title's threads (24 at the start, 51 from the world on) took 3-4 ms. **Derived:** a thread that
  waits has to be given a processor to be stopped, so every look at a waiting thread is two
  switches of that thread; 963 of the 982 samples a frame found a thread waiting.
- Its own thread used 11.2 ms of processor a frame. The title's threads used 80.5 ms a frame of
  cycles in intervals that ended in a wait (their short runs between two looks, and the stops'
  own cost: not separated).
- 27 % of the threads' time was not counted (more than 20 ms between two looks at a thread: the
  sampler stood waiting for a thread to stop).
- The frame: 62.7 ms mean over 80-220 s since the sampler began (2,240 frames), against run 24's
  53.6 ms over its film. With the driver's threads busy and the capture off this difference is not
  the sampler's price alone.
- **Two things the design got wrong.** (1) The cycles of an interval go to what the thread is
  found at when the interval ends; with runs shorter than the interval that says little, so "on a
  processor" below is a lower bound of little use, and **time standing ready without a processor
  was not measured**. (2) The summary credited a chain part with every sample interval that
  overlaps it, by what the thread was found at afterwards. Corrected after the run
  (`report.rs`, `Trace::sampled`: the samples taken inside the part alone); the run's files were
  taken apart both ways offline (`chainparts25.py`: as the summary did; `chainexact25.py`: samples
  taken inside, parts of 0.15 ms or more).
- The unwinder held on the title's threads for the whole film (no fault of the sampler's own; the
  walk reached the thread's first function often enough to name each thread's function).

**The processors.** The process used 592 ms of processor a frame = 9.45 of 12 logical processors
busy on average (80-220 s), with the driver's threads in it.

**Where the title's threads were, 80-220 s, per frame of 62.7 ms, all 51 added up (wall time by
where a look found them):**

| ms a frame | where |
|---|---|
| 53.5 | title code |
| 35.6 | our descriptor writes: 8.4 in `descriptor::*` itself, 19.5 waiting for its lock, 7.7 in the system's calls that hand the lock over |
| 17.4 | our `Present` waiting for the line of submissions (`queue::behind::Lane::wait_presents`; a span) |
| 3.7 | other code of ours (the card-only check at the present and the write watch 1.2, the audio decoder 1.0, list calls 0.5, owned resources' hooks 0.4) |
| 4.9 | other system calls (under title code 2.1, `xmem` mapping calls 0.8, present 0.9) |
| 1.0 | a guard fault being handled |
| 202 | the title's own `Sleep` calls |
| 2,020 | the title's own waits (idle workers) |

**Title code by function (the largest of 4,442; ms a frame, of it on a processor):**

| ms | on a processor | function < the frames above |
|---|---|---|
| 11.52 | 9.35 | `title+0x3261fd0` < `+0x16ef290` < `+0x93cd30` < `+0x43c4370` |
| 1.19 | 0.01 | `title+0x55ae100` < `+0x2578290` < `+0x25785c0` |
| 1.16 | 0.80 | `title+0x4f13a50` < `+0x2677880` < `+0x26777b0` |
| 0.71 | 0.25 | `title+0x4fb0ad0` < `+0x4fb0a90` < `+0x2474740` |
| 0.48 | 0.19 | `title+0x4d9efd0` |
| 0.42 | 0.06 | `title+0x25d8590` < `+0x47e1b0` |
| 0.40 | 0.15 | `title+0x50ebad0` < `+0x50eb750` |
| 0.34 | 0.09 | `title+0x4e5eb50` < `+0x4e59960` |

All others are under 0.34 ms each and make 32 ms together: beside the first there is no second
large function.

**`title+0x3261fd0` reads `B`'s fifth part through the mapping.** The question run 24 left "not
determined".

- **Read** (disassembly; 16,523 bytes, one caller `title+0x16ef290`, which the job loop
  `title+0x43c4370` of the threads with the function `title+0x43c4140` reaches through
  `title+0x93cd30`): a loop from `+0x326488f` to `+0x326589c` over records of 0x40 bytes (`add
  rbp, 0x40`), their pointer taken from `[object + 0x298]` and their count from `[object + 0x228]`
  (`+0x32644f4`, `+0x3264555`); of each record it loads `+0x20`, `+0x1c`, `+0x00`, `+0x30`,
  `+0x38`, `+0x3c` and does vector arithmetic. Its caller runs it for each of the entries of 0x460
  bytes of a table at `image+0x840a500` (count at `image+0x840a4f4`) that `title+0x4fd8590` says
  yes to. What the records are is not read.
- **Measured:** of its 11.52 ms a frame, 10.2 ms are samples with a register pointing into the
  mapping (inside that loop), and 3.28 ms stand at an instruction that reads `res-p5`: 1.68 ms at
  `+0x32648e6` and 1.29 ms at `+0x3264967`, each the instruction behind a first load of a record
  (`vmovaps xmm0, [rbp+0x20]` at `+0x32648e1`, `vmovss xmm1, [rbp+0x30]` at `+0x3264962`). Two
  instructions of some nine hundred hold a third of the loop's time: the loads from card memory
  are what is slow (memory note: 0.8-3.4 us a load). **Sure** that at least 3.3 ms a frame is
  the mapping's read time; **not determined** how much of the other 6.9 ms in the loop is the same
  stall seen later and how much is the loop's own arithmetic.
- Other title code that reads the mapping is small: `title+0x50ebad0` 0.10, `title+0x4eea4xx`
  (several instructions) 0.4 together, `title+0x4d9d73x` 0.16, `title+0x4e9b480` (the block take)
  0.05 ms a frame.

**In the present's chain** (ten windows of 24 frames; frames of 40.6-93.3 ms). Outside our spans
on the title's threads: 9.3 / 14.7 / 16.4 / 18.8 / 23.6 / 18.6 / 20.5 / 31.5 / 19.9 / 14.5 ms a
frame, mean 18.8 (run 24: 20-48). Window 224's 31.5 holds 357 ms (14.9 ms a frame) that is no
work. 238 ms at its beginning: an idle worker whose wait began before the recording and so was
never recorded (the wrappers record nothing while the timeline is off); the same flaw can stand at
the beginning of any window, run 24's included (its windows 216 and 224 begin with parts of 34.6
and 24.8 ms). And 119 ms in which thread 2808 stood at `title+0x1484dd0`, an instruction that
reads the image's own data, without a processor (0.006 of it on one): **derived, not shown:** a
page of the image fetched from the disk.

- The long parts are single jobs: 15-52 ms on one of the five workers with the function
  `title+0x43c4140` (run 24: 36-52 ms parts in window 200 on its workers; run 25: 15-47 ms on
  3156, 23460, 24992, 15824, 11360).
- By the samples taken inside the parts (4.0 of 14.8 ms a frame covered): title code 67 %,
  `title+0x3261fd0` alone 38 % of all; the idle wait of window 224 27 %; our code 4 %; system
  calls 3 %.
- As the summary credited them (13.7 of 18.8 ms covered; biased towards what follows a part):
  waits 7.6 ms (the title's own 4.3, its `Sleep` 2.2, our descriptor lock 1.1), title code 4.1
  (`title+0x3261fd0` 1.67), our code 1.1 (descriptor writes 0.98), system calls 0.75 (under
  descriptor writes 0.54).
- Beside "outside our spans" the chains hold "a wait nobody seen here ended (Sleep)": 6.7-20.5 ms
  a frame in run 25, 0.4-8.8 in run 24. It is one thread (14800, function `title+0x23cefe0`) that calls
  `Sleep` 47-97 times a frame from `title+0x4fb0c27` (in `title+0x4fb0ad0`, called from
  `+0x4fb0a90` < `+0x2474740` < `+0x24846d0`), 4.7-13.4 ms a frame slept: a poll. **Read:** our
  `Sleep` passes it to the host's unless it is 0 and the quick yield applies. **Not read:** what
  the poll waits for and with which argument.

**Our descriptor writes on the title's threads.** `descriptor::record` under
`descriptor::create_placed_srv`, called from `title+0x4d9f200` (< `+0x4d9efd0`) and
`title+0x4d9dce0` (< `+0x4ebd630`, `+0x35a4d50`, `+0x50cee60`, `+0x4efbd20`, `+0x4e51a90`).
**Read:** `record` makes the record's words in `words_for`, which reads the views table under
`VIEWS: RwLock<Views>` and, for a view not in it, takes the same lock for writing and inserts
into two ordered maps. **Measured:** 35.6 ms a frame of the title's threads' wall time: 8.4 in
our code (`record` 3.6, the lock's slow paths 2.1, `mirror` 0.6, the maps' inserts 0.5), 19.5
waiting for the lock (`NtWaitForAlertByThreadId` under `record` 15.4, under `mirror`'s queue and
`view_at` 4.0), 7.7 in the calls that hand it over. None of it is a span, so in a chain it is the
title's time. The lock's waits are wrapped, so a chain goes through the thread that holds the
lock.

**Guard faults.** 114.4 a frame: 108.8 on the tiled heap's processor side, 5.6 on the
reservation's first two parts. In the handler until it is done with one: 7.41 ms a frame, 64.8 us
a fault (this build's diagnostics in the handler included); the kernel's way in and out of a
fault nothing is done about: 1,966 ns (measured once at the start), so 66.7 us from fault to
resume. The samples found the title's threads in a fault's dispatch 1.0 ms a frame (most of it
waiting for the guards' lock): the two figures do not agree and the difference is not explained.
By faulting instruction (faults a frame, us a fault in the handler): `title+0x4e9d2ae` 30.5 / 81;
`title+0x4dd1d87` 13.4 / 85; `title+0x4e9d821` 9.1 / 169; `title+0x4da6341` 5.8 / 24;
`title+0x4e4e3d4` 4.4 / 23; `title+0x17dc6a` 4.3 / 16; our own `descriptor::record` 3.0 / 20 (on
`res-low`); `title+0x5537db7` 2.8 / 39; `title+0x993e52` 2.8 / 20; the video module
(`victory-image-cb71456919aada87`, 53 instructions) 14.6 together, the largest of them at 44-167;
171 instructions of the title's image in all, the rest in `chain25_world_all.txt`.

**The answer, and how sure.**

1. **The title's own job `title+0x16ef290` -> `title+0x3261fd0`, slowed by reading `B`'s fifth
   part through the mapping**: 11.5 ms a frame of one worker, the chain's long parts; at least 3.3
   ms of it is the mapping's read time (sure), up to 10.2 (not determined). The title's own work,
   not at native speed: on the console and without the redirect those records are ordinary
   memory.
2. **Our descriptor writes**: 35.6 ms a frame of thread time on the title's threads, 19.5 of it a
   wait we cause (the views table's lock). Sure of the size on the threads; in the chain it showed
   as 4-19 % of the sampled time (not sure: the sampling was too coarse for parts under a
   millisecond).
3. **The title's poll with `Sleep`** in `title+0x4fb0ad0`: 6.7-20.5 ms a frame of the chain as a
   named wait of its own. The title's own design; what it costs here depends on how long a
   `Sleep` takes with 9-11 of 12 processors busy. Not determined what it waits for.

Not measured: how much of the chain is a thread standing ready without a processor.

### 36. The record arrays `title+0x3261fd0` reads: the parts' protections, who makes the arrays, the twin; run 26 before it runs

The task (orchestrator, after run 25): end the title's reads of card-mapped memory in
`title+0x3261fd0` (11.5 ms a frame on one worker, 3.3 of it at loads from the mapping). Step 1 was
reading only (decompiled C, disassembly by `tools/title/dis.py`; nothing ran). Each statement is
marked.

**The parts' protections: what the title itself says of each part (read, `title+0x1e86440`; the
constants from the console kit's `xmemvirtualalloc.md:80-137` and `xmem.h:60-61,100-106`).**
`XMemVirtualAlloc` has five parameters; the fifth, the page protection, lies at `[rsp+0x20]`.

- The reservation (`+0x1e8649a`): `(0, the five sizes added, 0x42000, 7, 1)`: `MEM_RESERVE |
  MEM_RESERVE_PLACEHOLDER`, `XMEM_GRAPHICS_32BIT_ADDRESS`, `PAGE_NOACCESS` (`mov dword ptr
  [rsp+0x20], 1` at `+0x1e8648f`).
- The five parts, each `(part, size, 0x20406000, 0x27, protection)`: `MEM_RESERVE |
  MEM_REPLACE_PLACEHOLDER | MEM_64K_PAGES`, `XMEM_GRAPHICS_32BIT_ADDRESS | XMEM_MAPPABLE`:

| part | call | protection | the processor | the card |
|---|---|---|---|---|
| first | `+0x1e8659e` | `0x1004` | cached (`PAGE_READWRITE`) | reads (`PAGE_GRAPHICS_READONLY`) |
| second | `+0x1e865d0` | `0x1404` | **write-combined** | reads |
| pool (third) | `+0x1e86600` | `0x8404` | **write-combined** | executes and reads (`0x8000`) |
| fourth | `+0x1e86630` | `0x2404` | **write-combined** | reads and writes (`PAGE_GRAPHICS_READWRITE`) |
| fifth | `+0x1e8666c` | `0x2004` | **cached** | reads and writes; **not** coherent (no `0x20000`) |

  The fifth call's address is `[rbp+8]`, the value stored to `[image+0x75df150]` at `+0x1e86578`,
  its size `[rbp+0x80]`; the fourth's is `rbx`, stored to `[image+0x75df148]`.
- **Derived:** the fifth part is the kit's cached, noncoherent kind (`graphics-memory-overview.md`
  80-99: supported on this console; "special care" for the two caches). That is why the title
  writes it back with `clwb` before the card may read it (`writers-buffer.md`: `+0x4e4b670`, the
  bulk write-back `+0x2678250`), and it is the title's own word that its processor reads the fifth
  part freely. By the rule "card-mapped only where the title asked for write-combined" the pool,
  the fourth and the second part belong on a mapping, the fifth and the first do not.
- **Why the fifth part is on the mapping all the same (read, section 3):** the title turns a
  pointer into a card address by a 32-bit difference from one base, and `B` is one resource whose
  mapping is one range; the fifth part's addresses are that range's tail. Ordinary memory cannot
  lie there while `B` is mapped whole. So the fifth part off the mapping means either what is
  built here (the processor's readers answered beside it, allocation by allocation), or `B`'s tail
  not written by the title at all (ordinary memory there, the title's write-backs copied to the
  card, the card's writes fetched: the mirror's work for that part again).

**Who makes the array (read).** The reader's object (`[rsp+0xa0]` in `title+0x3261fd0`; a class
with a vtable, count `[object+0x228]`, array `[object+0x298]`, last frame's array `[object+0x2a0]`,
flags `[object+0x33c]`, `[object+0x33d]`) takes the array **anew every frame from an arena**,
through the bottom door `+0x4e333d0(count << 6, kind 4, align 1, arena)`:

| place | routine | arena | when | the count |
|---|---|---|---|---|
| `+0x4f140a7` (stored at `+0x4f140af`) | `+0x4f13a50`, a part added to the object, kind `0xc` | 1 | the object's frame stamp `[object+0x10]` is not this frame's (`+0x4ee1290`) | `[object+0x364]` |
| `+0x4f14390` (stored at `+0x4f14395`) | `+0x4f13a50`, the other kinds | 1 | the same | `[object+0x358]` |
| `+0x793be` (stored at `+0x793c7`) | `+0x792d0` (caller `+0x4eea9a0`) | **2** | flags say so (`[param+0xb4] & 0x3e == 8`, `[object+0x33c] & 2`) | `[[param+0x110]+0x98]` (a word) |

Arena 1 is two slices of 18 MiB, arena 2 three of 2.5 MiB, both in the fifth part
(`writers-buffer.md` 2.2); the reset `+0x26784b0` moves each to its next slice every frame. So an
array lives one frame as the current one; `+0x792d0` keeps the pointer one more frame as
`[object+0x2a0]` (`mov rax,[rsi+0x298]; mov [rsi+0x2a0],rax` at `+0x79378`).

**Who writes it (read).** The processor only, in the frame it was taken: `+0x4f13a50` copies a
part's records from the part's own data (`memcpy(array + first*0x40, [[part+0x110]+0x90],
[[part+0x110]+0x98] << 6)`) or stores a record built on the stack (two 32-byte halves at
`record+0x00` and `record+0x20`, from a box the part's method at vtable `+0x238` gives, through
`+0x4f14830`); `+0x792d0` copies all `count` records from `[[param+0x110]+0x90]`. With flag
`[object+0x33d] & 0x10` clear the reader does not use the array at all but the part's own data at
`[[object+0x220]+0x90]` (`+0x326370a`): memory that is no arena's.

**Who reads it, and whether the card does (read, then derived).**
- The processor: `title+0x3261fd0` (the loop `+0x326488f`..`+0x326589c` and the loop at
  `+0x32632b7`; it hands a record to `+0x4d9d730` at `+0x3265001`), `title+0x16ef290` (through
  `+0x4d9d730`, text_0016 line 217570), `title+0x536d5f0` (through `+0x4d9d730`), `+0x4f13a50` and
  `+0x792d0` themselves (the copies into `[object+0x2a0]`). `+0x4d9d730` turns a record's first
  0x30 bytes into four rows of 16 on the caller's stack.
- What the card gets are those four rows: `title+0x16ef290` writes them to the buffer at
  `[image+0x840dc78]` and writes that back (`+0x4e4b670([image+0x840dc78], n << 6)` at its end).
- **Derived: the card does not read the array where the arena put it.** No routine that uses the
  object's fields (`+0x298` with `+0x228` or `+0x33d`: `+0x792d0`, `+0x4f13a50`, `+0x3261fd0`,
  `+0x16ef290`, `+0x536d5f0`) turns the array's address into a buffer offset or a slot number
  (their uses of `+0x4da8e10` and of `[image+0xa943aa0]` take other pointers), and the reader works
  the same on data that lies in no arena. Not shown: that no other code reaches the array through
  a pointer of its own, or that no view over the whole buffer is indexed into an arena's bottom at
  an array. **No past run's account can say** (asked for by the orchestrator): the accounts name
  views and copies by region, not by address inside the fifth part, and the block map of
  `pools-174-ab` shows nearly every block read through whole-buffer views. **What will say is the
  picture** of a run with the switch on: an array the card reads would be missing where the arena
  put it.

**What else the title's processor reads in the fifth part (measured, run 25, 80-220 s, ms a frame
at instructions whose operand lay in the fifth part; all title threads).** 3.95 ms in all:

| what | ms a frame | where |
|---|---|---|
| the record arrays | 3.06 + part of 0.155 | `+0x32648e6` 1.68, `+0x3264967` 1.29, `+0x3263332` 0.08; `+0x4d9d730` 0.155 (its callers not told apart) |
| transforms at `[object+0x58]` (arena 1's bottom, `gfxalloc.md`) | 0.38 | `+0x4eea460` (callers `+0x4eea140`, `+0x558e1b0`) |
| the 48-byte matrices (arena 3; the card reads them by index) | 0.17 | `+0x3263aef`..`+0x3263b58` in `title+0x3261fd0` |
| not read further | 0.10, 0.05, 0.03 | `+0x50ebafa`/`+0x50ebb01`; `+0x3264343`..`+0x32643be`; the rest |

So the processor does not read much more of the fifth part than this array: the arrays are
three quarters of it. The second choice of the task (a processor-side copy by patching the loop's
loads) and the third (other sub-allocations first) are not taken.

**What is built (`fast/ownbuffer`, off by default).**

1. **`VICTORY_OWN_BUFFER_TWIN=1`** (needs `VICTORY_OWN_BUFFER_REDIRECT=1`; with `VICTORY_AB`
   naming it, on and off in a run). `crates/victory-gpu/src/ownbuf/twin.rs`: ordinary memory as
   long as the fifth part, made when first needed; an address of the fifth part has its twin at
   the same offset. `victory_loader::own_buffer::RECORDS_MADE`: the three stores `mov
   [rsi+0x298], rax` behind the door's call are taken to a stub (`48 89 86 98 02 00 00`, seven
   bytes that name no address; the stack is even at all three; no jump lands on them; each stands
   behind a call). The hook finds the arena's address in the kept `rax` and the object in `rsi`,
   reads the count the title has just stored at `[rsi+0x228]`, and leaves the twin's address in
   the kept `rax`: the title stores that and fills and reads ordinary memory. All three or none:
   every byte of the three places and of what stands ahead of each (the count's store, the
   shift, the arguments, the door's call) is compared first; a place that cannot be patched after
   another was gives that one its bytes back.
   - The arena hands the range out as before and it stays unused, so the twin range is the
     caller's alone for as long as the arena's would be, whichever slice; that is why the switch
     may change while the title runs (**derived** from the arenas' own rule; an array taken before
     a change stays where it was taken until the next frame's).
   - Not moved: `[object+0x2a0]` where it is a fresh copy in arena 1 (`+0x4f143c0`, `+0x4f147d4`,
     `+0x79c57`): `title+0x3261fd0` does not read it. Where it is last frame's pointer it is the
     twin's by itself.
   - Nothing of ours watches or tells the twin.
2. **The timeline's flaw of run 25** (`timeline/hooks.rs`): the wrappers of the waits that may be
   long (the two waits for an object, the two sleeps, the wait on an address, the two sleeps at a
   condition variable, the wait for several objects) note when they began while nothing is
   recorded too, and a wait is recorded if a recording is under way **when it ends**. An idle
   worker's wait that began before a recording is then the chain's part, not "outside our spans".
   The trace file's time begins at the first event that is not a wait (`report.rs`). The locks'
   wrappers stay as they were.
3. **The sampler** (`chainsample.rs`): `VICTORY_CHAIN_SAMPLE_THREADS=<offset>+<offset>` (only the
   title's threads that run one of these functions; a thread whose function is not seen yet is
   looked at every sixteenth time until it is, then let go if it is not one of them),
   `VICTORY_CHAIN_SAMPLE_AFTER=<seconds>` (no thread is stopped before); before each stop the
   scheduler is asked what it has the thread at (`NtQueryInformationThread`, class 40: on a
   processor, ready for one, waiting; context switches), counted per thread as `R` rows: **point
   samples, so their shares are time shares**, which is the ready time run 25 could not give; a
   table is written at each phase of `VICTORY_AB` with the switches' bits in its `S` row.
   `chain.py --ab <bits>` adds up the stretches of one phase kind, `--function` prints one line.

**Run 26, before it runs.** `ownbuf-26-twin-records`, `go.py 26`. **What it is for:** whether the
twin ends the reads of the mapping in `title+0x3261fd0`, and what that does to the chain. **Which
change it carries:** the three items above, on run 25's settings (`CANDIDATE`, the redirect, its
records, `VICTORY_OWN_RESOURCES=1`), `VICTORY_AB=10,VICTORY_OWN_BUFFER_TWIN` (phases of 10 s, off
first), no frames saved.
- 0-166 s after the first present: **no sampler** (the world begins at about 66 s: run 25's log).
  Timelines at 104, 114, 124, 134, 144, 154 s (off, on, off, on, off, on). **The driver's
  background figure per frame line before 166 s against after** answers whether run 25's busy
  driver threads came from the sampler.
- From 166 s: the sampler on the five workers (`title+0x43c4140`) and the presenting thread
  (`title+0x2481e90`), 2,000 times a second. Timelines at 174, 184, 194, 204, 214, 224, 244, 254 s
  (on, off, on, off, on, off, off, on).
- **Read first:** the driver's background per frame line, `slow_loads`, `being made` in the
  world; then the twin's line (arrays a frame by place, KB; "outside the fifth part" must be 0);
  then `chain.py --ab 0` against `--ab 1`: `title+0x3261fd0` ms a frame against run 25's 11.5 (and
  3.3 at the mapping), the samples a thread gets a second (2,000 asked), the `R` rows; then the
  chains of the timelines by phase.
- **What it cannot say:** the picture. No frame is saved, and a missing array would show there
  only. Until a run with frames, "the card does not read the array" stays derived.

### 37. Run 26, as it ran: the twin halves `title+0x3261fd0`; the frame does not follow; the workers stand ready as long as they run

`20261128-152951-ownbuf-26-twin-records`, binary `c420ff0c7` staged at the same path (run 25's
beside it as `victory-a6cca7d1c.exe`), cache `cache-own` (plain warm: 0 to make; `--again`: 3,263 in
the library in 22 s, 0 not saved). Tables kept in `bench\ownbuffer-exe\out\tl26` (`chain.tsv`,
`timeline.N.txt`, `chain26_ab0.txt`, `chain26_ab1.txt`). **Measured** in that run unless marked.
Seconds are since the first present; the world begins at about 66 s; the sampler began at 166 s.

**Self-check: the times are measurements.** `being made`: 0 in every frame line of the world.
`slow_loads=31` (run 25: 394). The driver's background threads: 21, 86, 22 ms of processor a frame
in the first three lines of the menus, 13 and 35 in the world's first ten seconds, then **0-1
through the world before the sampler** (18 lines) and **0-2 with it** but for two lines of 4 and
10 (29 lines).
- **The check asked for (did run 25's busy driver threads come from the sampler):** this sampler
  (6 threads, 910-925 looks a second each) does not make them busy. Run 25's (51 threads from the
  first present) is not shown either way by this run; the two runs differ in nothing else I know
  of (same folder, a newly staged binary and a library warmed `--again` both times), so the wide
  sampler is the likeliest cause (**derived**, not shown).

**The twin's own line.** With the switch on, in the world: 347 arrays a frame on average (127-809),
496 KB a frame (103-1,576); by place `+0x4f140af` 87, `+0x4f14395` 83, `+0x793c7` 178 a frame; the
longest array 5,398 records (345 KB). **0 arrays outside the fifth part** in all 303 lines. The
twin: 100.0 MiB at `0x237c17b0000` beside the fifth part `0x23559b30000..0x2355ff30000`. All
three places patched at the start (the log names each).

**`title+0x3261fd0`, by phase (the sampler's tables at each phase, 170-310 s; 9 stretches off,
7 on; 70 s each).**

| | off | on | run 25 |
|---|---|---|---|
| frames, ms a frame | 1,397, 50.19 | 1,385, 50.45 | 2,240, 62.7 |
| `title+0x3261fd0`, ms a frame found there | **8.54** | **4.05** | 11.52 |
| of it on a processor | 6.94 | 2.90 | 9.35 |
| of it at instructions that touched the mapping | 2.60 | 0.50 | 3.28 |
| `+0x32648e6` / `+0x3264967` / `+0x3263332` | 1.125 / 1.034 / 0.023 | **none found** | 1.68 / 1.29 / 0.08 |
| all title code of the six threads | 29.09 | 24.34 | |
| of it reading the fifth part | 3.16 | 0.94 | 3.95 (51 threads) |
| of it "writes the stack" | 1.60 | 0.60 | |
| the process, processors busy | 8.10 | 8.41 | 9.45 |

- The record loop's loads from the mapping are gone, and the function is 4.5 ms a frame shorter,
  more than the 2.1 ms that stood at those loads (**derived:** a slow load's time was also found
  at the instructions behind it; the stack stores fell by 1.0 ms with it).
- What the function still reads through the mapping with the switch on: arena 3's matrices
  (`+0x3263aef`..`+0x3263b58`, 0.48 ms a frame; the card reads those by index), `+0x4eea460`
  called from it (0.3).
- The sampler: 2,000 looks a second asked, **910-925 a thread a second got** (the timer does not wake
  it sooner; its own thread used 5.2 ms of processor a frame; 12-17 ms a frame of the six threads'
  time not counted).

**The frame does not follow (the phases' own frame times).** The world's phases: off 47.2, 46.5,
50.1, 52.6, 64.8, 64.9, 57.3, 60.4, 50.5, 38.8, 38.5, 54.2 ms a frame (mean 52.2); on 58.9, 52.1,
53.4, 64.5, 74.6, 54.0, 61.6, 66.6, 38.9, 35.5, 50.4 (mean 55.5). The phases see different places
of the film (926-4,097 draws a frame), so 10 s phases do not resolve a few ms either way: **no
gain in the frame is shown, and none is ruled out.** A time needs the switch fixed on in one run
and off in another, compared over the same film stretches.

**The chain (14 timelines of 24 frames, 7 off and 7 on; ms a frame, by what the present waited
on).**

| | off (7) | on (7) |
|---|---|---|
| the frame in the windows | 55.4 | 57.3 |
| the five workers, outside our spans | 21.0 (3.1-46.7) | 16.1 (9.2-22.2) |
| thread 18488 (`title+0x23cefe0`, the one that polls with `Sleep`), outside our spans | 9.3 | 13.7 |
| waits nobody seen here ended (`Sleep` mostly) | 6.8 | 2.7 |
| woken, not running yet | 2.6 | 3.6 |
| our spans | 9.6 | 14.6 |

- In the windows with the sampler, `title+0x3261fd0` inside the chain's worker parts: off 33.0,
  6.5, 6.3, 0.2 ms a frame (184, 204, 224, 244 s); on 2.5, 2.5, 0.8, 0.2 (174, 194, 214, 254 s).
  Different places of the film, seven or four windows a side: a direction, not a size.
- **Thread 18488 is in the chain's largest parts in 10 of 14 windows (6.5-20.5 ms a frame) and
  was not sampled**: it runs `title+0x23cefe0`, not one of the two functions the sampler was
  given. The presenting thread (12000, `title+0x2481e90`, priority 15) is hardly in the chain.
- The timeline's fix works: a recording holds waits that began before it (104 s: 92 of them, the
  longest since 9.6 s; 224 s: one since 43 s).

**Ready time (the scheduler's word just before each look; point samples).**

| thread | on a processor | ready for one | waiting | ready, ms a frame | context switches a frame |
|---|---|---|---|---|---|
| five workers (off phases) | 16.3-21.5 % | 8.8-16.8 % | 67-70 % | 4.4-8.4 | 193-228 |
| five workers (on phases) | 15.1-20.4 % | 9.5-18.2 % | 67-70 % | 4.8-9.2 | 199-234 |
| the presenting thread | 4.0 % | 0.3-0.4 % | 96 % | 0.16-0.18 | 123-126 |

- **A worker stands ready without a processor half as long to as long as it runs**: 31-33 ms a
  frame added up over the five, with 8.1-8.4 of 12 logical processors busy on average.
- Not the title's affinity: it asks `0x1f00` for the five workers (the log), a mask that names a
  processor this PC does not have, and **Windows refuses such a mask** (tried here on a thread of
  a test's own: `SetThreadGroupAffinity` with `0x1f00`, `0x3f00`, `0x3fff`, `0x2000` returns 0,
  error 87, the mask stays `0xfff`; `0xf00` is taken). So the workers may run anywhere. Their
  priority is 0 (asked 0, given 0); the presenting thread's 15.
- What this figure includes that is the sampler's own: each look stops the thread (45 a frame a
  thread), which adds switches and may add ready time behind the stop. Not separated.

**What stays open.** The picture (no frame saved: "the card does not read the arrays" stays
derived). The frame time with the switch (two runs over fixed stretches). What thread 18488 does
in its 6-20 ms a frame of the chain (the queues agent's item; it needs sampling). Why the workers
do not get a processor at once. A small flaw seen: a run of list calls that began before a
recording puts the trace file's time zero seconds before its first frame (the summaries count
from the frames and are not touched).

### What the fault looks like (measured: saved frames against a run without the switch)

Reference without the switch: `C:\Users\Liam\AppData\Local\Temp\claude\0a4fa67e713e57f0\
a055fb1c-8743-46c3-a6da-95cd4e023c2d\scratchpad\cap1` (another agent's run at 15:06; world begins at
frame 2032). Frames are matched by **seconds after the first world frame** (file times;
`scratchpad\bytime.py <capA> <worldA> <capB> <worldB> 70,130`, in my scratchpad
`C:\Users\Liam\AppData\Local\Temp\claude\0a4fa67e713e57f0\809b9480-3481-4d66-a3e4-3f07b61e89fa\scratchpad`).

- **70 s** (the woman at night, pink light): reference `cap1\frame-3064.png` shows her face, skin,
  shoulders and the house behind her lit. With the switch (runs 1-7, e.g. `cap7\frame-2286.png`,
  `cap6\frame-2342.png`, `cap4\frame-2698.png`) **skin and background are black**; only the hair
  (rim light) and the pink straps (emissive or specular) show. Too dark, steadily, not a flicker.
- **130 s** (the man in the car, red light): reference `cap1\frame-3968.png` has his face lit red.
  Runs 1-3: face black and the red light gone (`cap1\frame-3592.png`, `cap2\frame-2843.png`). From run
  4 on (fills done on the card) **the red light on the cap and shirt is back, the face stays dark**
  (`cap4\frame-3530.png`).
- Earlier shot (~50-90 s, two characters in the dark, `cap1\frame-2552.png`): faces unlit, only
  outlines.
- Not seen: frames of light from an earlier frame, or flicker between frames. Not looked at
  systematically: shadows, the credits cards (only a few frames compared, by hand).
- **No run with the switch on had a right picture.** The user, watching run 3, reported "severe
  lighting issues".

### Runs (all `--console series-s`, installed settings including `VICTORY_PORT_CONSTANTS=1`, staged binary)

Run folders: `%LOCALAPPDATA%\DexNom Runtime\bench\<label>`; frames in my scratchpad `cap<n>`; the log
lines to read are `own buffer (VICTORY_OWN_BUFFER) per frame`, `own buffer check, the tripwire`, `own
buffer check (VICTORY_OWN_BUFFER_CHECK) per frame`, `own buffer check: ... untold at submissions`,
`own buffer: fills out of the buffer`, `own buffer: the bulk write-back came`, `read sites`.

| # | run folder | commit | switches | for | tripwire (untold read bytes a frame) | picture |
|---|---|---|---|---|---|---|
| 1 | `20261127-145025-ownbuf-check` | `2fa0bb15e` | `VICTORY_OWN_BUFFER=1`, `_CHECK=1`, `cap1` | first check | broken: 0 reads compared (lists are moved between recording and submission; keyed by address) | wrong (70 s, 130 s) |
| 2 | `20261127-164656-ownbuf-check2` | `42f33bb7e` | check, `cap2` | tripwire keyed by the list's allocator; arenas 1-3 + tail compared at each submission; exact copies of B ranges taken from B | **24.5 KB**, all at buffer+0x3f00000.. (the second slab, P4) | wrong, as run 1 |
| 3 | `20261127-171624-ownbuf-check3` | `2d69fd02a` | check, `cap3` | slabs compared at each submission (second slab `[+0x8f237c8]`) | 0-3.5 KB: held pool blocks 1.2-3.5, arena 3 ~2, tail 0.002 | wrong (user: "severe lighting issues") |
| 4 | `20261127-173359-ownbuf-check4-fills` | `f7095640f` | check, `cap4` | CPU fills (root constants) out of B past the pool done on the card from B | 0.4-2.3 KB (arena 3 ~1, held pool ~1.2, tail 0.02) | red light at 130 s back; skin/background still black |
| 5 | `20261127-174736-ownbuf-5-readers` | `fc2edf6bd` | switch, `VICTORY_READ_SITES=owned`, `_AT=120,200`, `cap5` | which CPU code reads B past the pool | (no check) | as run 4 |
| 6 | `20261127-180151-ownbuf-6-dwords` | `97641548f` | switch, `cap6` | dword (not line) uploads in the write-combined parts | (no check) | as run 4 |
| 7 | `20261127-181102-ownbuf-7-copies` | `ec0b7a04a` | switch, `cap7` | title copies within B on the card | (no check) | as run 4 |

Frame times are not results (check runs are slow by design; runs 6-7 100-109 ms a frame with the
switch, about 85 ms in run 1's check run; drivers' background threads low in run 7). Costs measured
in runs 4 and 7 (per frame): give-backs compare 16 MB and send 0.8-1.6 MB, 7-39 ms on the title's
threads (39 ms with dword pieces: 52,532 pieces, run 7); other write-backs 3,400 tellings, 79-111 ms
summed over threads (lock contention, one lock for all tellings); arenas at submission 30 MB looked
at, 6-9 ms; 22-45 ms on the submitting thread. Not tuned.

### The lighting fault: causes considered

| cause | test | result |
|---|---|---|
| Arena 1-3 bottoms and slab tail reach B too late (bulk write-back is a job nothing waits for) | measured order: the bulk came after 0.1-2.5 of a frame's 15-19 submissions; compared at each submission from run 2 on | tripwire: arena 1-3 untold reads went to ~0-2 KB; **picture unchanged: ruled out as the main cause** (measured) |
| The second slab (P4, `[+0x8f237c8]`) never told | tripwire run 2: 24.5 KB/frame read untold there; compared at each submission from run 3 | untold reads there 0.001 KB; **picture unchanged: ruled out** (measured) |
| CPU fills of root constants (`VICTORY_ROOT_CONSTANTS=1`) read the title's memory, which no longer has what shaders wrote (about 2,500 fills a frame come from B past the pool: shader-written) | run 4: those fills done on the card from B (`ownbuf::card_fill`) | **partly confirmed**: the red light at 130 s came back (measured, picture); skin/background still black. Fills out of the pool (650-730 a frame) stay on the CPU (the processor's bytes, correct by reasoning, not tested) |
| Exact copies (views off their element size, `shadow::exact`) of B ranges filled from the title's memory | from run 2 on, taken from B on the card at their place in the list (`ownbuf::from_owned`, about 110 a frame of 330-370 asks) | picture unchanged; **left open**: an exact copy that is not refreshed again (tables read once: `VICTORY_READS_ONCE`, `VICTORY_OWN_TABLES_ONCE`) keeps what it was made with (title memory, without shader writes); not tested |
| The title's CPU reads shader output in B (with port 1 the title's memory had it) | run 5 read sites over B past the pool | the title reads a few pages a frame there: slab allocations (`+0x4f3f960`, `+0x4f3fad0` reading free links: its own data), `+0x3261fd0` (`+0x3263ae9`, `+0x32648e1`, ...: identity matrices and nearby, processor data by `writers-buffer.md`), `+0x21f9b10`, `+0x4eea460`, VCRUNTIME memcpy; whether any of them reads shader output: **open** (not measured which bytes) |
| Our texture uploads read B's memory | run 5 counter | none (measured): ruled out |
| Line-granular uploads overwrite shader bytes in write-combined memory | run 6: dwords in the pool and P4 | picture unchanged: **ruled out as the cause** (measured) |
| Title buffer copies within B done on the CPU | run 7: B to B on the card | 0 such copies a frame (the 6 a frame that read B have their destination **outside** B): ruled out; the 6 CPU copies out of B to elsewhere are **open** (they read the title's memory) |
| An old host copy of the buffer made before B (descriptors pointing at it) | log: no `large buffer copied`, no port 1 region | ruled out by the log (measured) |
| Port 1 changed | run 2: port 1 opened 0 regions with the switch | (fact, not a cause) |

### What I would try next, with fresh eyes

1. **Separate "card side" from "processor side" in one run**: land what shaders write in B past the
   pool back into the title's memory once a frame (readback of B, write only bytes where B differs
   from the mirror). If the picture becomes right, the fault is a CPU reader of shader output (the
   title's or ours: the 6 CPU copies out of B, the pool fills, the exact copies made once); if not,
   it is on the card (B's contents or order). This one run decides which half to search.
2. If the card side: capture one frame with and without the switch (the layer's replay tooling,
   `crate::replay`) and diff the lighting pass's inputs: the root constants (now card-filled), the
   SRVs into B, and the tables read once. Look first at **tables read once with views of B made
   before the bytes they show were written** (`VICTORY_READS_ONCE`, `VICTORY_OWN_TABLES_ONCE`,
   `VICTORY_TABLE_BATCH`, `VICTORY_TABLES_IN_PLACE`), and at the descriptors made for views off
   their element size (exact copies made from title memory and never refreshed).
3. If the processor side: the 6 copies a frame out of B to elsewhere (`ASKS[4]`, `ownbuf::cpu_copied`):
   log their source and destination and do them on the card from B; and run the read sites over the
   pool too (`owned` covers only P4/P5).
4. Run with `VICTORY_ROOT_CONSTANTS` unset (and the shader cache that goes with it) with the switch,
   to see whether the fault follows the root-constant path; and with `VICTORY_OWN_BUFFER_AT_SUBMIT=none`
   to see whether the compares at submission change anything.
5. Fresh eyes: the fault is "lit only by what is emissive or rim-lit": the deferred lighting's light
   list or the per-light data are empty or zero on the card. Look for where the lighting pass gets
   its light list (a buffer in P4/P5 that a compute pass fills, and a count the processor or a
   copy sets).

### Open points of the reading (with what the tripwire and census counted)

- Writes after a give-back (`writers-open.md` 5.1: narrowed, not excluded): census runs 1-2 counted
  6.9-33 KB a frame of pool writes in blocks not held, first written by `title+0x2474afc`,
  `title+0x18849c`, `title+0x4e9b4e2` (the allocator's own nodes) and VCRUNTIME memcpy
  (`0x7ffb699ab02f`, `...aaf93`); the tripwire saw **no** such byte read by a list (runs 2-4). Run 1's
  classification was wrong for blocks in the middle of a take (fixed in `42f33bb7e`).
- Reads while a pool block is still held (not given back yet): 1.2-3.5 KB a frame read untold (runs
  3-4). Derived: a list reads bytes another context wrote and has not given back; the give-back is not
  the moment for those. Fix to try: compare held blocks' handed-out range at each submission.
- Arena 3: ~1-2 KB a frame read untold (runs 3-4), first written by `title+0x534dde1` (census run 1).
- Arenas 4 and 5: compared at each submission (default); census and tripwire: ~0 untold (arena 5
  0.000 KB). The processor writes nearly nothing there in the cutscene (measured).
- The third filler `+0x4fd29e0`'s tables: not looked at.
- Write-backs of `+0x4e4b670` outside the buffer: none (runs 1-7).
- Tail: 0.002-0.028 KB a frame read untold since the tail is left to the bulk write-back (run 3 on).

### Design as built (files)

- `crates\victory-loader\src\own_buffer.rs`: byte-checked entry hooks H4 `+0x24749d0`, H4b `+0x1f75eb0`,
  H6 `+0x4e4b670` (stub of `buffer_hook`), and the checked globals (extent `+0x24730a0`, bulk
  `+0x2678250`, reset `+0x26784b0`, slabs `+0xcc108a`, `+0xcc1385`); wired in `apps\victory\src\run.rs`.
- `crates\victory-gpu\src\ownbuf.rs`: `B` (`make`, default heap, placed buffer), `lookup` (called first
  by `shadow::lookup` and `shadow::peek`), `tell` (compare with the mirror, dwords in pool and P4,
  lines in P5, copy to upload chunks), hooks `given_back` / `write_back`, `at_submission` (arenas
  1-5 since the submission before last, slabs, `VICTORY_OWN_BUFFER_AT_SUBMIT`), `take_batch` / `sent`
  (one list of copies, executed in its own `ExecuteCommandLists` on the one host queue just before
  each submission's lists in `Host::submit`; uploads, then card fills and B-to-B copies in step order
  with transitions), `card_fill`, `card_copy`, `from_owned` (exact copies), the check (`checking`:
  `read_by`/`reads` = the tripwire, `now` = the census), `log`.
- Shared files touched, small and separate: `shadow.rs` (lookup, peek, refresh, exact, `owned`),
  `host.rs` (submit, fills, copies, `HostList::key`, root constants' early path, log; `mod place`
  made `pub(crate)`), `host/place.rs` (`wait_for_all` `pub(crate)`), `queue.rs`, `watch.rs`,
  `port_alloc.rs`, `readsites.rs`, `texture.rs`, `lib.rs`, `victory-hle\src\lib.rs`,
  `victory-loader\src\{lib,buffer_hook}.rs`, `apps\victory\src\run.rs`. Not `draw.rs`.
- Order against the title's five queues: the host has **one** queue (`Host::queue`) for all of
  them; each submission (in the title's order, with `VICTORY_ASYNC_SUBMIT` too) is preceded by our
  batch; so everything told before the title's `ExecuteCommandLists*` of a list is in B before that
  list runs, whatever title queue it was for (derived from `queue.rs`/`host.rs`; the tripwire agrees
  for the reads it sees).

---

## The design note (written before the runs; section 7 is the run log as kept)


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

## 7. Runs (log)

| run | binary (commit) | for | switches |
|---|---|---|---|
| 1 `20261127-145025-ownbuf-check` | `2fa0bb15e` | first check | `VICTORY_OWN_BUFFER_CHECK=1`, frames `cap1` |
| 2 `20261127-164656-ownbuf-check2` | `42f33bb7e` | tripwire keyed by allocator; arenas 1-3 + tail at submission; exact copies from B | check, `cap2` |
| 3 `20261127-171624-ownbuf-check3` | `2d69fd02a` | slabs (second slab in P4) at submission | check, `cap3` |
| 4 | `see git log` | is the lighting fault CPU fills (root constants) out of shader-written memory of B? fills now done on the card from B | check, `cap4` |
| 4 `20261127-173359-ownbuf-check4-fills` | `f7095640f` | fills on the card from B | check, `cap4`: red light back, skin and background still unlit |
| 5 | (this commit) | does any CPU code (the title's, or our texture uploads) read the buffer past its pool, which no longer shows what shaders wrote? | switch only, `VICTORY_READ_SITES=owned`, `cap5` |
| 5 `20261127-174736-ownbuf-5-readers` | `fc2edf6bd` | readers | picture as run 4; title reads a few pages past the pool (slab allocs, +0x3261fd0); no texture read from it |
| 6 | (this commit) | is it whole-line uploads clobbering shader bytes in write-combined memory (pool, P4)? dwords there now | switch only, `cap6` |
| 6 `20261127-180151-ownbuf-6-dwords` | `97641548f` | dwords in WC parts | picture as run 4: no change |
| 7 | (this commit) | is it the title copies within the buffer done on the CPU from stale title memory? now B to B on the card | switch only, `cap7` |
| 7 `20261127-181102-ownbuf-7-copies` | `ec0b7a04a` | B-to-B copies | 0 such copies; picture as run 4 |
