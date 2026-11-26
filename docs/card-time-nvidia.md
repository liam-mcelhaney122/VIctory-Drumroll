# Where the card's time goes on a 32-lane host (RTX 3080 Ti)

Measured 2026-11-26 on one PC (Ryzen 5 5600X, RTX 3080 Ti 12 GB, 32-lane waves,
Windows 11), in the title's opening cutscene, by replaying one captured frame
(`docs/replay.md`). Every number below was measured there; where something was
read in the code or is assumed, it says so.

## The frame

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

## What the replay says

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

## What the lowering for 32-lane waves adds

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

## What of ours costs on the card (replay, turn by turn with the unchanged frame, 8 loops)

| left out | change of the frame, ms |
|---|---|
| unordered-access barriers (`--no-barriers`; not a change one could make: they are the title's syncs) | -1.94 |
| hash and compare passes (`--skip-hash-passes`) | -1.01 |
| submissions sent as one (`--one-submit`) | -0.93 |
| barrier calls joined (`--merge-barriers`) | -0.16 |
| argument clamps (`--skip-clamps`) | not measured: the replay refuses it for a capture made with `VICTORY_INDIRECT_BATCH=2`; by the timestamps 0.97 ms |
| all buffers in the card's memory (`--buffers vram`, one run of 8 loops against the others) | about -1 (32.1 against 32.0-33.0) |

## Tried on every shader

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

## Sent at the title's pace

The same frame with half a millisecond of nothing after each of its 65
submissions and the card kept awake (`--pace 0.5 --awake`): the frame takes
53.3 ms from first list to last, and its lists are busy 27.6 ms of that,
against 28.0 ms sent back to back. The lists do not run slower when they
arrive in pieces.

## The network layers after `af14e5813`

Not in this capture. Read from the other thread's timing run with the merged
translator (`20261126-104336-net-gputiming`, every list timed alone, so each
figure is on the high side): `8b437ab61d8008fe` 0.37-0.45 ms a frame,
`17af85f170e66f30` 0.29-0.36, `477b52e73ddeb6f2` 0.23-0.24 (seen in two of
the last four reports), and `8e614708143ef917` no longer among the forty
costliest (it was 11.0 ms in one dispatch before, 0.97 ms in this capture
with its loops stopped at 512).

## Reading it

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

## Tools

- `victory replay <capture> --retranslate <folder> --host-wave 32
  --view-limit 999999` with `VICTORY_SHADER_CENSUS=1` and `VICTORY_GAME_DIR`.
- `python tools/bench/shaderrank.py --report <replay.txt> --listing
  <listing.txt> --census <w32>/census.tsv --census-wide <w64>/census.tsv
  --tsv rank.tsv`.
- Containers the title's files do not hold as such (17 of this frame's 1,467,
  2.09 ms of its compute time) are in the cache's `pipelines/known-shaders.bin`
  (stage, 32 bytes of hash, length, container): `--retranslate` looks there
  first (put there by hand for the measurements above).
