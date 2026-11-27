# Where the card's time goes on a 32-lane host (RTX 3080 Ti)

Two investigations of 2026-11-26 on one PC (Ryzen 5 5600X, RTX 3080 Ti 12 GB, 32-lane waves,
Windows 11), both by replaying one captured frame of the title's opening cutscene
(`docs/replay.md`). The evening's (this first part) asks why the frame takes what it takes and
is of the frame the installed build draws now; the morning's (below it, "The morning's
capture") ranked the pipelines of an earlier frame and measured what the lowering to 32-lane
waves adds. Every number was measured there; where something was read in the code, derived or
assumed, it says so.

## The frame of the evening

Captured with the installed settings as they stand (the title's own upscaler,
`VICTORY_UPSCALER=6`, rendering 1280x720 and showing 1920x1080; card-only buffers, the tiles
table, the seal), binary of `fast/main` `f5afdb32e`, 190 s after the device was made, the
smaller console model: run `20261126-201303-cardfloor-record`, capture
`bench\cardfloor-capture\capture-1`. It is another shot than the morning's (a face in a car).

- 66 submissions, 332 lists, 1,234 pipelines, 2,334 MB of the card's memory.
- 5,815 commands run a pipeline: 1,932 dispatches (1,360 of the title's, 168 argument clamps
  and 404 hash passes of ours), 3,327 indirect executions (964 dispatches, 1,920 mesh
  dispatches, 443 draws), 347 mesh dispatches, 209 draws. 2,403 of them run another pipeline
  than the one before; 110 times a list goes from compute to drawing or back.
- 1,977 barrier calls: 825 are the title's syncs alone (an unordered-access barrier of no
  resource), 168 the same with a move of a clamp's scratch buffer, 984 moves of resources
  between states (1,729 moves; 534 of them between unordered access and shader resource).
- **Its lists take 23.2-24.4 ms on the card** (median of 8 loops; six runs of the unchanged
  frame), the copies that stand for what the CPU wrote 4.1-4.8 ms more (the replay's, not the
  title's).

### Where the 23.3 ms go

Each figure is a difference between two runs of one ladder (`--variant`: the frame unchanged and
as each variant says, turn by turn, 8 loops each; two runs of the same frame differ by 0.1-0.3
ms). The first block splits the frame in two halves and each half in what was measured of it;
the second lists what is inside those rows and could be taken out.

| cause | ms | the experiment and its figures | how sure | what would remove it |
|---|---|---|---|---|
| **The compute passes** (1,360 dispatches and 964 indirect ones of the title, 572 of ours), run alone | **13.3** | `records=direct,leave=draws`: 13.34, 13.35 against 23.2-23.7 | measured | |
| of them: the title's compute shader code | 8.4 | the same with an empty shader in place of each of 657 compute pipelines (`tools/bench/handwritten/empty.py`): 4.91 | measured | faster code for the same work: see "translated against hand-written" and "what stands in the way" |
| ... of that, the first thread group of each pass | 3.7 | one group each, real shaders 7.55, empty ones 3.86 | measured: 2.8 microseconds for each of about 1,300 passes that do something | fewer passes; nothing of ours |
| ... of that, their other groups | 4.7 | 13.35 - 7.55 less 4.91 - 3.86 | derived | faster code |
| of them: compute that kept its code in that run | 2.2 | timestamps: the title's upscaler `22f4971293b8fdcc` 0.58 (one dispatch over 1920x1080), an unnamed pass 0.28, programs not in the title's files, our clamps 0.9 and hash passes 0.3 | timestamps (sums) | the clamps: below |
| of them: starting about 1,300 passes with nothing in them, and the title's syncs between them | 1.1 | 4.91 less 2.2 and the 1.6 below; without the syncs 0.4 less (4.52) | derived | - |
| of them: the frame's commands, copies, clears | 1.6 | `leave=runs`: 1.56 (barriers alone 0.02; the 2,531 pipeline binds 0.47) | measured | - |
| **The draws** (556 direct ones, 2,363 indirect; 1,468 of them draw something) | **9.4-10.4** | the frame less the compute passes alone (the draws alone cannot be run: without the compute passes they work on what the frame before left and take 24.7 ms) | derived | |
| of them: pixels | 3.4-4.4 | `no-pixels` (every scissor rectangle one texel): 19.36 against 22.78 with direct calls, 23.71 unchanged; in the least-work frame 12.33 against 15.96 | measured (what follows the draws then works on empty targets) | fewer pixels: the render size is the title's |
| of them: starting the draws and their vertex and mesh stages | 4.2 | the draws of the least-work frame without pixels: 4.15 ms by timestamps, 2.8 microseconds for each draw that draws something | timestamps (sums) | (the mesh draws started with empty mesh shaders: to be measured) |
| of them: their other groups and instances | 1.2 | draws 8.63 ms in the frame, 7.39 with one group each (timestamps) | timestamps (sums) | - |

Inside those rows:

| cause | ms | the experiment and its figures | how sure | what would remove it |
|---|---|---|---|---|
| the argument clamps of ours | 1.2 | `records=kept,drop-clamps` 21.96 against `records=kept` 23.11; `records=direct,drop-clamps` 22.02 against 22.66 (168 passes, 402 barrier calls of their scratch buffers) | measured | no clamp where arguments cannot be wild (not knowable today: 116-158 draws a frame are dropped for want of a pipeline, and what they would have written stays as it was), or a clamp that is not a pass with two waits of its own |
| the title's own syncs, as full waits | 1.45 | `no-barriers` (825): 21.33 against 22.78; in the least-work frame 1.96, between empty passes 0.4 | measured; **not a change one can make**: the picture differs without them (39.7 dB) | nothing: a wait costs what is still running when it is reached |
| 66 submissions instead of one | 1.0 | `--one-submit`: 23.18 against 24.14 | measured | more lists a submission (`VICTORY_JOIN_PARTS`, the processor side's) |
| our moves of resources between shader states (963: unordered access to shader resource and back) | 0.4 | `no-shader-moves`: 22.39 against 22.78, **the picture unchanged**; in the least-work frame with the syncs out 1.5 | measured | textures that shaders both read and write kept in one layout (enhanced barriers); the driver reads what was written without the moves, which the old barrier model does not promise |
| the hash and compare passes of ours | 0.1-0.2 | `--skip-hash-passes` (404 dispatches): 23.36 against 23.59 | inside what two runs differ by | - |
| everything of ours and the title's syncs together | 3.5 | `records=live,drop-clamps,no-barriers,skip-hash-passes,one-submit`: **20.20** against 23.71 | measured (picture 39.6 dB: the syncs) | - |
| indirect executions in place of direct calls | 0.0-0.5 | `records=direct` 22.66 against `records=kept` 23.11; with the clamps out 22.02 against 21.96 | measured: nothing | - |
| the 2,296 executions of nothing (845 of 964 indirect dispatches, 339 of 443 indirect draws, 1,112 of 1,920 indirect mesh dispatches) | 0.1 | `records=live,drop-clamps` 21.90 against `records=direct,drop-clamps` 22.02 | measured: nothing | - |
| the commands themselves with nothing run through them | 2.2 | `work=none` 2.21: of it 0.96 copies, clears and resolves, 0.65 the 5,815 executions of nothing, 0.47 pipeline binds, 0.11 root arguments and targets, 0.02 the 1,977 barrier calls | measured | - |
| the card's clocks | 0 | P0, 1,965 MHz in every sample of 60 loops, as with the frames back to back; `--awake` 23.90 against 23.70 | measured | - |
| the driver compiling in the background | 0 | the replay's process uses 0.3-0.6 of a core while the frame loops | measured | - |

**Reading it.** The frame is 5,815 passes, 3,519 of which do something, and the card's time
is the sum of what each takes to run through, one after another: a pass with a single thread
group still costs 2-3 microseconds (the same pass sent again right behind itself costs 0.1 to
0.3: `repeat`), and the title waits between most of them. That is why a card with several
times the console's arithmetic does not draw the frame several times faster: more shader
cores shorten a pass that has many groups, not a pass that has one, and two thirds of the
frame's passes are small. The card says the same from outside: it runs the frame in its top
power state at full clocks and draws 180 W, about half of what it draws when its shader cores
are full (the card's rating: **assumed**, not measured here).

What is ours in the frame is 3 ms at the most (clamps 1.2, the submissions 1.0, state moves
0.4, hash passes 0.2); with all of it gone the frame is 21 ms.

#### Translated against hand-written

Six of the title's simplest compute passes written by hand in HLSL from what their translations
do (`tools/bench/handwritten/*.hlsl`, bound the same way), each sent 400 times in place of once
(`repeat=<hash>*400`), translated and by hand turn by turn; what the 399 more runs add, ms:

| pass | what it does | translated | by hand | ratio |
|---|---|---|---|---|
| `4763147331717b20` | alpha to a power, in place (1 dispatch a frame) | 10.17 | 10.17 | 1.00 |
| `53bf43a0abccda0e` | the largest of four texels, 1920x1080 (1) | 5.02 | 3.46 | 1.45 |
| `947b28df8f05e62f` | a mip level copied (18) | 2.40 | 2.19 | 1.10 |
| `9146291b38ea9ce1` | record heads of a buffer set (39) | 1.84 | 1.43 | 1.29 |
| `2c3592e9bbad543f` | a texture copied inside a size (5) | 4.68 | 4.58 | 1.02 |
| `5741294cf872ffb9` | a flag for each tile through group-shared memory (1) | 3.88 | 4.03 | 0.96 |

The translation of such a pass is what one would write: the same loads and stores, the view
taken from the heap by the same index (with a clamp to the null slot, one `umin`), no loop
added. What it adds is the console's exact float forms: a product that is zero where a factor
is (two compares and a select beside the multiply), maxima and minima that keep the sign of
zero (an or, an and, a compare and a select beside each): the pass that is three maxima and
little else is the one at 1.45. Over the 150 costliest pipelines of the morning's frame the
host's own forms in their place gained 0.3 ms of 32. So for passes whose job is plain,
translated work does not cost several times native work; it costs the same.

(Passes not looked at this way: the large ones, 3,000 to 44,000 instructions, where a
hand-written version is not a matter of an evening. For them the translation's clean-up passes
are the measure: the frame with shaders translated without them, 21 million instructions in
place of 12, is the batch still to run.)

### By the size a pass scales with

`tools/bench/passes.py` over the commands of the frame run with direct calls (timestamps: a
command's time runs from the end of the one before, so these are shares of lists, and only sums
are to be trusted: 786 of the 1,479 dispatches that do something have no time of their own):

| class | ms | commands | of it |
|---|---|---|---|
| neither size (lists, buffers, shadow maps, cube faces) | 11.1 | 1,738 | 1,256 dispatches 9.0, 482 draws 2.0 |
| the render size 1280x720 and its halvings | 6.9 | 1,029 | 948 draws 5.7, 81 dispatches 1.2 |
| the output size 1920x1080 and its halvings | 1.3 | 54 | the title's upscaler `22f4971293b8fdcc` 0.58 (one dispatch of 240x135 groups), 53 others 0.76 |
| ours | 1.3 | 572 | clamps 0.94, hash passes 0.32 |
| of nothing | 0.1 | 2,296 | |

Dispatches by size, same timestamps: 584 of one group 1.6 microseconds each, 264 of 2-8 groups
2.8, 235 of 9-64 3.9, 184 of 65-512 14.3, 176 of 513-4,096 23.0, 36 larger 66.9.

### The replay's picture

The replayed picture of this capture is not the title's: the skin of the face is black
(25.1 dB against the recorded picture; the picture of the frame before, left untouched, is
37.8 dB). Cause, **read** in the recorder and in the capture's listing: the host's copies of
title textures without their largest level (`VICTORY_TEXTURE_SKIP_MIPS=1`) are reserved
textures, which the recorder did not see made; it took each for a swap chain's buffer where a
view of it was first made and kept no contents for it. 725 material textures of this frame are
zeros in the replay. The morning's capture had the same fault (its replayed picture shows a
field of lights where the recorded one is a dark car) and its write-up did not say so. What it
does to the times is **assumed** small (the same draws run the same shaders over the same
pixels, and sample zeros), and is to be measured on a capture made with the recorder mended
(`create_reserved` in `replay/record.rs`).

## The morning's capture

Measured 2026-11-26 on one PC (Ryzen 5 5600X, RTX 3080 Ti 12 GB, 32-lane waves,
Windows 11), in the title's opening cutscene, by replaying one captured frame
(`docs/replay.md`). Every number below was measured there; where something was
read in the code or is assumed, it says so.

### The frame

Recorded 190 s after the device was made (the steady stretch), smaller console
model, the installed settings, branch `fast/main` at `055bf466f` (before the
wait-loop change of `af14e5813`: the int8 network layers `477b52e7...`,
`8b437ab6...`, `17af85f1...` were still dropped and `8e614708143ef917` ran to
its loop limit of 512).

- 65 submissions, 325 lists, 1,233 pipelines; 2,409 MB of the card's memory.
- Commands that run a pipeline: 1,971 dispatches (1,247 of the title's compute
  programs, 724 of ours), 3,344 indirect executions (1,007 compute, 1,923
  mesh, 414 vertex), 344 mesh dispatches, 253 draws. 696 different compute
  pipelines, 184 mesh ones.
- 2,005 barrier calls; 1,011 of the barriers are unordered-access barriers of
  no resource (all of them the title's own pipeline syncs, `list.rs` `sync`:
  five shapes of flags, each without an address).

A second capture with the merged translator failed: the title ended with an
access violation while the capture was written, with the PC's commit at 54.7
of 55.4 GB (the first capture ran at 48.9 of 50.0 GB). Not repeated.

### What the replay says

`victory replay <capture> --loops 6 --timing detailed --top 3000`, medians:

| | ms |
|---|---|
| the frame on the card, per loop (after the first two) | 31.8-33.9 |
| of it: the submissions' lists | 27.9-29.1 |
| of it: copies that stand for what the CPU wrote (the replay's, not the title's) | 3.4-4.2 |

By kind of command (a command's time is from the end of the one before to its
own end, so a share of its list):

| kind | ms | commands |
|---|---|---|
| dispatches | 10.33 | 1,271 |
| indirect mesh draws | 6.09 | 1,923 |
| draws (with mesh dispatches) | 3.61 | 597 |
| indirect dispatches | 3.35 | 1,007 |
| copies of buffers, PC to card | 1.68 | 139 |
| indirect draws | 1.03 | 414 |
| argument clamps (ours) | 0.97 | 178 |
| hash and compare passes (ours) | 0.91 | 522 |
| barriers | 0.41 | 2,005 |

By stage of the pipeline: compute 13.08 ms in 2,254 commands of 696 pipelines,
mesh 8.78 ms in 2,267 commands of 206, vertex 2.04 ms in 665 commands of 321,
ours 2.50 ms in 767 commands.

**No pipeline stands out.** The costliest takes 1.06 ms; 6 pipelines take
0.5 ms or more (4.97 ms together), 18 take 0.2-0.5 (5.79), 36 take 0.1-0.2
(5.05), 73 take 0.05-0.1 (4.78), 153 take 0.02-0.05 (3.97) and 979 take less
(1.84). The whole table: `tools/bench/shaderrank.py` (below).

The smallest dispatches cost 0.2-0.5 microseconds each as measured this way
(133 dispatches of `e30970f1727063fd` in 0.03 ms), so a fixed price per
command is not what the frame costs either: it is about 900 passes that each
do real work.

### What the lowering for 32-lane waves adds

The frame's shaders translated for a 32-lane host and for a 64-lane one
(`--retranslate --host-wave 32` and `64`, `VICTORY_SHADER_CENSUS=1`), the
translated modules' instructions counted by kind:

- Of 679 compute programs (17 more were not in the title's files and were
  taken from the pipeline book later), 395 are console wave32: both forms
  are the same.
- Of the 284 console wave64 programs, 192 come out the same.
- 92 differ: the 32-lane form has 1 to 148 group barriers the 64-lane form
  has not (the exchange of the two host waves, a barrier before each access
  to group-shared memory, the count of host waves at the entry), more guard
  selects (the forms without early-outs and skips), and a few more wave
  operations.
- **Those 92 programs take 3.16 ms of the frame together, in 318 commands.**
  The costliest are `55679a0547649d0b` (0.43 ms in 11 dispatches; 6 barriers
  added, guard selects 36 -> 201), `a64f464c720ebaed` (0.22 ms; 4 barriers
  before group-shared accesses), `17af15c4015cb4b6` (0.17 ms in 10; the one
  barrier of the count of host waves), `71883e40620a567a` (0.15 ms; 28
  barriers).
- Mesh and pixel programs are not split (read in the code: no wave size is
  declared for them, reductions are taken per host wave).

So the split in two host waves is not where this card's time goes: removing
everything it adds could not gain more than a part of 3.16 ms of about 29.

What the barriers alone cost in those programs is not measured. The one way
tried is no measure: with their waits turned into plain fences
(`VICTORY_GROUP_SYNC=0` for the 92) the frame takes 6.35 ms more (32.05 ->
38.40), because the halves then exchange what the other has not written yet
and loops run to their limits (`1f1fbd86759b3da2` 0.05 -> 2.12 ms,
`b1317a69b11072be` 0.02 -> 1.07). Candidates left untried, each exact and each
worth at most a share of the 3.16 ms: one barrier for a run of group-shared
reads instead of one before each read (`lower.rs` `split_lds`; e.g.
`488b12f581b37bfc` has 27 barriers for 18 loads and 2 stores), the host waves
taken as waves of their own where the program's wave operations are the
allocation idiom even when the exchanging form translates
(`lower::wave_local`, tried only for programs that are stuck), and an
early-out the whole group takes together in place of the body walked with
no lane left.

### What of ours costs on the card (replay, turn by turn with the unchanged frame, 8 loops)

| left out | change of the frame, ms |
|---|---|
| unordered-access barriers (`--no-barriers`; not a change one could make: they are the title's syncs) | -1.94 |
| hash and compare passes (`--skip-hash-passes`) | -1.01 |
| submissions sent as one (`--one-submit`) | -0.93 |
| barrier calls joined (`--merge-barriers`) | -0.16 |
| argument clamps (`--skip-clamps`) | not measured: the replay refuses it for a capture made with `VICTORY_INDIRECT_BATCH=2`; by the timestamps 0.97 ms |
| all buffers in the card's memory (`--buffers vram`, one run of 8 loops against the others) | about -1 (32.1 against 32.0-33.0) |

### Tried on every shader

The 150 costliest pipelines (195 shaders, 19.23 ms of the frame) translated
another way and run turn by turn with the current translation, 8 loops each
(`--compare --shaders <current> --shaders-b <other>`):

| the other translation | change of the frame, ms |
|---|---|
| the dwords of one console load read by one call for every four (`VICTORY_SHADER_OPT=127`; 38 % fewer buffer loads in the modules) | +0.19 (32.07 -> 32.27) |
| the console's float instructions as the host's one operation (`VICTORY_HOST_RDNA=1` forms on 32 lanes: maximum and minimum without the order of zeros, the legacy product, the median, the fraction; not exact off the console's hardware) | -0.29 (32.29 -> 32.00) |

Neither is outside what two runs of the same frame differ by (0.1-0.3 ms),
so nothing was changed. (Of the -0.29 ms of the float forms, 0.17 is one
program, `21d27f785da6d2b1`, whose share goes from 0.17 ms to nothing: it does
something else with them, which is a reason against, not for.) In short: the driver's compiler joins the loads as AMD's does,
and the extra compares and selects of the exact float forms cost under 1 %.
Counted over the frame's 1,467 shaders, the translated modules hold 12.1
million instructions, 1.65 million of them selects; without the clean-up
passes (`VICTORY_SHADER_OPT=0`) they hold 21.1 million (not timed).

### Sent at the title's pace

The same frame with half a millisecond of nothing after each of its 65
submissions and the card kept awake (`--pace 0.5 --awake`): the frame takes
53.3 ms from first list to last, and its lists are busy 27.6 ms of that,
against 28.0 ms sent back to back. The lists do not run slower when they
arrive in pieces.

### The network layers after `af14e5813`

Not in this capture. Read from the other thread's timing run with the merged
translator (`20261126-104336-net-gputiming`, every list timed alone, so each
figure is on the high side): `8b437ab61d8008fe` 0.37-0.45 ms a frame,
`17af85f170e66f30` 0.29-0.36, `477b52e73ddeb6f2` 0.23-0.24 (seen in two of
the last four reports), and `8e614708143ef917` no longer among the forty
costliest (it was 11.0 ms in one dispatch before, 0.97 ms in this capture
with its loops stopped at 512).

### Reading it

The card runs this frame's lists in about 28-29 ms when nothing else holds
it. In the title the card's running time per frame is 37-48 ms as installed
(timeline reports of the thread that keeps the processor side). The
difference is not shader code: the replay runs the same translated shaders.
What the replay leaves out: the lists of the other queue (the relay's copies,
4,970 lists not in the capture), the title's buffer of 174 MB read in place
across the bus while the CPU writes it, and the pace the lists arrive at.

To take the card's time down from here, what is left is: the passes of ours
(compares about 1.0 ms, clamps about 1.0 ms), `8e614708143ef917` (0.97 ms in
this frame, gone with `af14e5813`; its three network layers then cost about
1 ms together, above), and whatever makes all 1,200 pipelines cheaper at once,
of which two candidates were tried and gave nothing (above).

### Tools

- `victory replay <capture> --retranslate <folder> --host-wave 32
  --view-limit 999999` with `VICTORY_SHADER_CENSUS=1` and `VICTORY_GAME_DIR`.
- `python tools/bench/shaderrank.py --report <replay.txt> --listing
  <listing.txt> --census <w32>/census.tsv --census-wide <w64>/census.tsv
  --tsv rank.tsv`.
- Containers the title's files do not hold as such (17 of this frame's 1,467,
  2.09 ms of its compute time) are in the cache's `pipelines/known-shaders.bin`
  (stage, 32 bytes of hash, length, container): `--retranslate` looks there
  first (put there by hand for the measurements above).
