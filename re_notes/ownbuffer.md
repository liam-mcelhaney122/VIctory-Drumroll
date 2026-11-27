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
| 9 | (below) | (below) | `VICTORY_OWN_BUFFER_CHECK=1`, `VICTORY_OWN_BUFFER_LOOK=4`, frames `cap9` | **With the heap compared only over the units its bitmap says are taken, and `B`'s span set before its first telling: is the picture still right, what do the tripwire and the census count now (the fourth placeholder above all), and what does the heap's telling cost?** Two changes against run 8: (a) the heap's compare walks the title's bitmap (`[image+0x760e170]`: a set bit is a free unit, read in `+0x4fb0330` and `+0x1d2c900`) and compares the 512-byte groups that hold a taken unit, whole heap if the bitmap is not as read; (b) `SPAN` is stored before the whole-buffer telling at `B`'s making, so a write-back that comes during that compare is not counted "outside the buffer" and lost (run 8's look: 2.9 KB of set-up data at `+0x9380000..+0x9400000`, static through the run). | Picture right; heap 13 ms a frame; tripwire 3.2 KB a frame (section "Run 9" below) |
| 10 | (below) | (below) | `VICTORY_OWN_BUFFER_CHECK=1`, `VICTORY_OWN_BUFFER_LOOK=4`, `VICTORY_AB=8,VICTORY_OWN_BUFFER_READS,VICTORY_OWN_BUFFER_ARENAS_WHOLE`, `VICTORY_CAPTURE_DENSE=all`, frames `cap10` | **The user saw "random triangles for one frame" in a run of mine (8 or 9, relayed 18:50). Are there one-frame faults with the owned buffer, and do they go away when (a) every stretch of `B` a submitted list reads is told at that list's submission, (b) arenas 1-3 are compared over all they have handed out at each submission?** Both are new, each a switch that changes while the title runs (8 s phases, all four combinations in turn), so one run compares on against off in the same film. Every presented frame is captured small (`dense.vfr`) for `tools/bench/flashes.py`, which counts flashes per switch. The tripwire's count is taken before the reads' own telling, so it still says what the title's tellings missed, phase by phase. Also in this build, changing nothing: the tripwire compares the sources of the fills done on the card (they were outside it: that is why it was silent about the heap), and the look names the static bytes nothing tells of (2.9 KB at `+0x9380000..`, still there in run 9, so not the window I closed). | (below) |


## HAND-OVER (2026-11-27, 18:20): read this first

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
