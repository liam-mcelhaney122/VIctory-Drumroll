# Combined run 3 (`combined3`): heap notes, the indirect repeat, the list threads by stage

Integrator's notes, 2026-11-28 evening. Figures are marked **read** (in code), **measured** (in a
named file), **derived** (from what) or **assumed**.

## 1. What was merged into `fast/combined` (from `d0484f74c`)

| merge commit | tip | what |
|---|---|---|
| `88ed8a096` | `fast/heaplocks` `c29404355` (code tested by its author at `97fc546c6`) | `VICTORY_HEAP_NOTES=1` (off by default): slot writes and table reads of the host view heap post a lock-free note instead of taking the texture queue's lock; a line of the heap's lock waits |
| `ccff15dd1` | `fast/listexec` `48a3ebc09` (code tested at `99d3d7d00`; `48a3ebc09` adds notes only) | `VICTORY_INDIRECT_COSTS=1` (the stage timer and counters of `execute_indirect`), `VICTORY_INDIRECT_REPEAT=1` (an adjacent identical indirect draw recorded without a new bind) |
| `9ee73ad4b` | `fast/submitpath` `e936b35d6` | `VICTORY_CAPTURE_ASIDE=1`, the relay's fence-set lag line, the card-steps holder refusal in two causes |
| `39e1e27cd` | `fast/warmer` `b089d70c0` (code tested at `829a568ad`) | `victory warm` refactored, `VICTORY_WARM_TIMING=1`, the library's work counted |

No conflicts: the four branches touch disjoint files (**read**, `git diff --stat` of each against
the merge base `d0484f74c`).

## 2. How `VICTORY_AB` treats two switches (**read**)

`crates/victory-gpu/src/ab.rs:119`: the bits of phase `n` are `n % (1 << switches)`, and switch
number `k` is on where bit `k` is set (`ab.rs:65`, `ab.rs:61`). So
`VICTORY_AB=8,VICTORY_HEAP_NOTES,VICTORY_INDIRECT_REPEAT` cycles through all four combinations
(phase bits 0: both off, 1: heap notes, 2: repeat, 3: both), one 8 s phase each, a cycle of 32 s.
Only switches joined by `+` in one field change together (`ab.rs:8`, `ab.rs:61`, the test at
`ab.rs:156`). The belief that two comma-separated switches flip together is wrong for this code.

Both switches read the A/B bit at every use: `VICTORY_HEAP_NOTES` through `crate::ab::pick` in
`descriptor/host.rs` `heap_notes()`, `VICTORY_INDIRECT_REPEAT` through `crate::opted!`
(`switch.rs:51`), which keeps the bit number once and asks `ab::on` at each call.

## 3. The clocks of the phases and of the timeline (**read**, **measured**)

The A/B phases count from the first present `ab::presented` sees (`ab.rs:101` to `ab.rs:115`).
The timeline's moments count from the first read of its variable (`timeline/record.rs` `asked()`,
`started`), early in the process. **Measured** in `20261128-164921-bh-l1\run.log` (an A/B run
with the timeline asked at `200+208+216+224`), read with `ab3.py`: the four windows began 7.85,
6.53, 6.80 and 6.84 s into A/B phases 24, 25, 26 and 27. So for the second to fourth window the
timeline's clock runs about 1.1 to 1.5 s ahead of the phases' (a window asked at `8k` s begins
about 6.5 to 6.9 s into phase `k - 1`), and the first window begins about a second later than the
others (its first use makes the recording's buffers, `make_room`, and waits two frames).
Phase boundaries also move by up to a frame (a phase of 8.4 s and one of 7.7 s there). Note: the
second number of `VICTORY_TIMELINE=<s>+..,<n>,<file>` is frames, not seconds (`timeline.rs:4`):
each window is 8 frames (about half a second), not 8 s. `200+208+216+224` would have put each
window in the last 1.5 s of a phase, close to the switch.

The windows are therefore `196+204+212+220,8`: expected (**derived** from bh-l1's offsets) about
3.9 s into phase 24 and 2.5 to 2.9 s into phases 25, 26 and 27, bits 0, 1, 2, 3 (every
combination once, the order off, heap notes, repeat, both). In this folder's earlier runs the
world began 76 to 95 s after the first present (17.15 and 17.16 of `rootlayout.md`), so the
windows should fall between about 101 and 144 s of the film, in the close-up. Where they fell is
read from the run's log afterwards.

## 4. The run's set

`tools/bench/combined/combined3-env.txt`, written by `make_env3.py` from `combined2`'s
`result.json` (launch settings as they were then and that run's `--env`; the run uses
`--no-settings`, so today's `launch-settings.txt` is not read: it differs in
`VICTORY_ROOT_CONSTANTS`, 1 now against combined2's 2). The differences:

- left out: `VICTORY_FAULT_BOOK`, `_AT`, `_WORLD`; `VICTORY_CAPTURE_DENSE=all` (1,683 MB of
  combined2's 2,195 MB of capture, **measured** in `frames-combined2`);
- `VICTORY_CAPTURE_FULL` at 27 seconds (every second second from 120 to 152, and 156, 160, 165,
  168, 172, 177, 180, 182, 186, 190) instead of 152; the half-size frame every 8th frame stays;
- added: `VICTORY_INDIRECT_COSTS=1`, `VICTORY_CAPTURE_ASIDE=1`,
  `VICTORY_AB=8,VICTORY_HEAP_NOTES,VICTORY_INDIRECT_REPEAT`;
- `VICTORY_TIMELINE=196+204+212+220,8,...\tl-combined3\timeline.json`;
- kept: `VICTORY_DSTORAGE_LINE=1` (one line a second; **measured** in combined2's log: 264
  lines, 0.10 MB over the run), cache `cache-place`.

What this changes against combined2 besides the two switches: no dense read-back (card and
copy work combined2 had at every present), the capture's save on a thread aside. Frame figures
against combined2 are therefore not like for like on those two counts.

## 5. The chain

`tools/bench/combined/chain3.sh` (suites with `--profile diag --features diagnostics`, the
`xtask` checks, the build, then `run3.sh` under `cargo_slot.py --all`: the staging with checked
keep-copies, the plan with the run's set, a timed warm only if the plan has work, a quiet
machine at least 600 s after the build, the run). Logs in
`%LOCALAPPDATA%\DexNom Runtime\bench\rootlayout-exe\combined3-chain\`.

## 6. Addendum to 1: the newer submitpath tip, and the chain as run

`995febcd2` merges `fast/submitpath` `494658d4d` on top of `e936b35d6` (no conflicts): the
placed-copy taken counter line and the read census on `VICTORY_READ_SITES`. Part 1 of the chain
had built `e69a0c91a`; part 2 (`run3.sh`, swapped before it began) ran the suites and the build
again on `52d48490a` (code = `995febcd2`) and staged that. The run's set gained
`VICTORY_READ_SITES=0x948a00000+0x4fd00000`, `_CENSUS=1`, `_WORLD=1`, `_AT=236`, `_FRAMES=20`.

**Measured** (logs in `bench\rootlayout-exe\combined3-chain\`):

| step | result |
|---|---|
| `victory-gpu` diag+diagnostics, `e69a0c91a` | 837 passed, 1 failed (`list::tests::pooled_lists_are_reopened_handed_out_and_freed_when_idle`; alone: passed) |
| `victory-gpu` diag+diagnostics, `52d48490a` | 844 passed, 0 failed, 49 ignored (the `writers` test passed both times) |
| `victory-loader`, both | 105 + 2 + 1 passed |
| `victory-hle`, both | 174 + 1 + 1 passed, 7 ignored |
| `xtask` (`e69a0c91a`) | `documented_switches_are_read`, `repository_passes_policy` failed (known) |
| build diag+diagnostics `52d48490a` | exit 0; staged 00:39 UTC, `victory.exe` sha256 `9306b279...3c8a8` |
| keep-copies | `victory-b5a90a352.exe` (`11e58db0...2ca8a8`), `.pdb`, `victory-warm-`, `victory-play-b5a90a352.exe`, each checked |
| plan | 83,619 known, 3,273 made before, 0 bad; 0 to make; 0 to put in the library: no warm made |
| quiet | 607 s after the build, no compiler or title |
| run | `20261128-194920-combined3`, 00:49 to 00:54 UTC, outcome ok, 322.5 s |

## 7. The run's result (**measured**, `combined3.txt`, `combined3-clean-78-153.txt`, `combined3-timeline-rank.txt`, `combined3-tl-heapwaits.txt`, `combined3-census.txt` beside the staged binary)

- Driver background: busy at film 5-73 s (19-330 ms a frame), 156-187 s (25-221) and 213-238 s;
  0 to 7 ms a frame from 78 to 151 s and 192 to 208 s. Frame times are taken there only.
- Device kept; no world frame line with draws "being made"; the library's save line is absent
  (by `library.rs:968`, it is printed only when a pipeline was added or the early list changed;
  `host-pipelines.bin` unchanged since 16:22; "dropped while being made" 1 since the start,
  reached before the world): made 0 is **derived**, not read.
- The film is whole at 155 to 190 s against combined2 (sheet `sheets-combined3\bar-155-190.png`:
  the cards' art, the bar's room, the kitchen all there). No read-bound stretch (no second with
  five or more busy streaming workers under 50 MB/s). `cap24` was not found.
- Timeline windows: film 123.0, 130.1, 138.1, 146.1 s; phases 24 to 27 (bits 0 to 3), 2.2, 1.3,
  1.3, 1.3 s into them: inside, but earlier than 3's estimate. Driver quiet in all four.
- Capture written: frames 416 MB, timeline 69 MB, run folder 20 MB (log 19 MB).

The cost line (whole film, phases with bits 0, medians): 104.75 ms a frame over the list threads
in 2,608 calls (39 us each): checks 4.12, clamp 8.17, **bind 89.41**, host ExecuteIndirect 3.38,
after 1.04. Calls of 50 us or more: 51.39 ms in 235 calls (193 us each): checks 3.39, clamp 3.95,
**bind 42.08**, ExecuteIndirect 1.24, after 0.32. Counts: right after another **0.0**, repeated
0, refusals 0, batch passes opened 156, places in a batch 2,450, window hits 0, own clamp passes
0, dropped 0. Timeline spans (32 frames): "indirect: the bind" 76.4 ms a frame in 3,159 calls
(longest 24.05), "a long list call" 56.8, "indirect: the clamp" 3.3, the host's ExecuteIndirect
0.3 to 1.0.

`VICTORY_INDIRECT_REPEAT`: never applied (no indirect execution followed another with no call
between, in any line of the film), so its phases measure nothing of it. **Not established** why;
one candidate (**read**, not tested): the title's `allocate_upload` (`thin.rs:574`, slot 148)
puts an `UPLOAD` op into the stream, and any such op between two executions breaks adjacency.

`VICTORY_HEAP_NOTES` (log line, bits 0 against 1, medians): waits at slot writes 11.59 ms in 159
a frame to 0; at table reads 1.26 to 0; stripe locks in mirror 7.06 to 1.89; at the pass and the
rest 2.78 to 3.82. Notes new 2,551, applied 2,585 a frame (equal: no missed drain), merged 1,095,
removals that were nothing 26,871; writes under the lock 2,226 off, 0 on. Frame over paired
phases: whole film (10-230 s, driver partly busy) 13 pairs, median on/off 0.988, 8 lower; clean
78-153 s 5 pairs, 1.015, 2 lower. No frame-time effect is shown.

Census (world 236.0 s, phase 38, 20 frames in 0.96 s; device kept, frames on after it): 3.5 first
reads of a page a frame by the title, 8 distinct pages; whose bytes: the title's own 1.0,
landed read-back class 2.5; handler 28.83 us a read (0.10 ms a frame), re-guarding 8.46 ms a
frame (19 times); 0 reads lost. Rule: 3.5 pages a frame cost 0.00 to 0.01 ms at one load a page,
0.7 to 3.0 ms at 256; break-even for 6 ms of the chain 1,765 to 7,500 loads a frame. Top readers:
`title+0xb96b8f < title+0x17be292` 1.00 (the title's own), `VCRUNTIME140+0x1af3e`, `+0x1af42`,
`+0x1afae < victory.exe+0x44b3cb` 0.90, 0.90, 0.65 (read-back class). Writes first touched over
the window: `VCRUNTIME140+0x1afde` 9,582 pages, `+0x1d90b` 1,475. The heap's length is the
run's own (`xmem` line: 1277 MB, `0x948a00000+0x4fd00000`).

Placed copies (new line, world): copies declared written by the card although title memory took
their bytes 0.5 a frame (0.0 KB), other placed copies 24.0; fills that waited for flights 1.62 a
frame (342.7 summed over 233 lines), of them inside such a copy's destination **0.00** (max 0).
Waits for flights: 486 blame lines, all "its host copy is title memory in place"; the largest
fills 0xd0 at 0x9967bfe10 (988 ms-lines), 0xb0 at 0x97cb5f8e0 (169), 0x230 at 0x961bcfd00 (85),
0x220 at 0x961a8fb00 (81). Fences set by the relay (bits 0): 20.75 a frame behind flights with
something to land, 8.96 ms a frame from the landing's start to the set (0.41 each); 1.75 behind
nothing (0.01 each). Capture aside: 710 saved frames written aside, 4 on the submitting thread.

## 8. Combined run 4 (`combined4`, 2026-11-28 evening; run `20261128-210448-combined4`)

Figures are marked as in sections 1-7. Readings beside the staged binary in `bench\rootlayout-exe\`:
`combined4-ab4.txt`, `combined4-texwait.txt`, `combined4-timeline-rank.txt`,
`combined4-timeline-rank-under50.txt`, `sheets-combined4\`, chain logs `combined4-chain\`.

**Commits:** `bea309b5c` (`VICTORY_HEAP_NOTES` on by default through `toggled!`), `d56fe7c7e`
(the library counts line, every five seconds and at a run's end), `78d206d87` (notes.rs `post`:
the word-before-mark case), merges `4d4daf476` (`fast/texwait` `747e82cfc`), `e5d9805d3`
(`fast/mergedreads` `b61a658a4`), `8b5d2c353` (`fast/mergedreads` `8fff23ac5`, notes and the Go
tool only), `d9a3f7936` (writetail `-refonly`, the read probe), tools `cb8a53deb`, `3cbacc9b6`,
analysis scripts after the run.

**Why the library line could not be at the end alone (read, measured):** a bench run ends by a
posted `WM_CLOSE` that the title's own window procedure takes (`lifecycle.rs` `window_proc` only
catches `SC_CLOSE`); run 3's log has no "suspending the title" line and the exit code is 1, so
`end()` and its save never run in a bench run. The counts are therefore in the five-second
report; the last such line is the run's end figure.

**Suites (measured, `combined4-chain\`, code = `cb8a53deb` = `3cbacc9b6` in crates and apps):**
victory-gpu 849 + 1 passed, 49 ignored (the writers test passed); victory-loader 105 + 2 + 1;
victory-hle 195 + 1 + 1 (+1 filtered run), 8 ignored; xtask: the two known failures. Build:
diag + diagnostics, exit 0; the word's build compiled nothing. Staged `victory.exe` sha256
`e2ff691090b428071868ca63be5a105fdb05ead6629e88580ec77a4693194f45`; keep-copies
`victory-52d48490a.*` and `victory-cb8a53deb.*`, each checked. Plan: 83,619 known, 3,273 made
before, 0 bad, 0 to make, 0 to put in the library: no warm.

**The chain (measured):** rest 01:49:14-02:04:15 UTC; probe 1 (band 9 of 16 of the last 22 % of
every package, bytes [0.9038, 0.9175) of each file): 1 cold second, 4,060 reads/s, p95 4.1 ms,
worst 72.0 ms: passed; ended 02:04:48; first present 02:04:52.6 (4.6 s later); world 02:06:01.6.
Only one cold second: the drive filled the file cache with the band within a second.

**Kind of result:** device kept; no draw dropped "being made" (0, and 0 since the start); library
`made=0 loaded=3267`; driver background quiet (0-3 ms a frame) at film 20.8-155.4 s and
196.7-237.4 s, busy at 5.5-15.6 s and 160.8-191.6 s (18-148 ms); film whole at 155-190 s by
sheets against run 3; capture 429 MB frames + 72 MB timeline + 21 MB run folder. A read-bound
stretch at film 150.5-154.5 s (submit-to-done p95 up to 3,804 ms, workers on a processor 0-23 %,
disk 122 ms a read), inside phase 27 (both switches on), plus single seconds at 102, 106, 114,
124, 128, 133, 160 s.

The sections of the report to the owner hold the rest (merged reads, texture switches, frame,
census, recommendations, concerns).

## 9. Combined run 5 (`combined5`, 2026-11-28 late evening)

Figures are marked as in sections 1-8.

**Commits:** `a30a6343f` `VICTORY_FLIP_AT_LANDING` on by default (`=0`: at the next texture
pass), read once through `toggled!` unless `VICTORY_AB` names it (no string search per landing
any more; `recheck_lean()` keeps its per-call `ab::pick`, left alone as the brief asks); merges
`b97f55cb1` (`fast/drawbind` `b676976e9`) and `6bba458e9` (`fast/submitpath` `84780e92c`), both
without conflicts (**read**: drawbind touches `draw.rs`, `lib.rs`, a new `bindsplit.rs`;
submitpath `ownbuf.rs` tests, `readsites.rs`, `readsites/census.rs`; no file in common with each
other or with `a30a6343f`); tools `9e2a8fcff` (`make_env5.py`, `combined5-env.txt`,
`chain5a.sh`, `stage5.sh`, `run5.sh`), `87f9f89ea` (`ab5.py`).

**The set** (`combined5-env.txt`, 98 switches, from `combined4-env.txt`): `-`
`VICTORY_DSTORAGE_MERGE_CHECK`; `+` `VICTORY_BIND_SPLIT=1`, `VICTORY_BIND_SAME_CHECK=64`;
`VICTORY_AB=8,VICTORY_BIND_SAME` (bit = phase % 2); `VICTORY_TIMELINE=198+206,8,...tl-combined5`
(**derived** from run 4: process clock 3.4 s ahead of the phases', asked 198 began 1.3 s late and
206 3.8 s late, world 69.0 s after the first present: phase 24 bit 0 and phase 25 bit 1, about 3 to
6.4 s in, film about 127 and 137 s); `VICTORY_READ_SITES_AT=20,112,157,177,222`; capture into
`frames-combined5` (the same seconds as run 4). Not set: `VICTORY_DSTORAGE_MERGE`,
`VICTORY_RECHECK_LEAN`, `VICTORY_READ_SITES_REARM`, `VICTORY_MOVED_ONLY`.

**`VICTORY_MOVED_ONLY` left out (read):** the records that show it ran are `re_notes/readiness.md`
4 (runs `rd-census1`, `rd-ab1` to `rd-ab4`, 2026-11-27, 150-240 s, another build and set; picture
checked by `picdiff.py` and sheets, census 0 disagreements) and the `next-all` runs of 11-27
(`faults.md`, `refreshes.md`: set named, no picture check of it recorded). No record shows it over
a whole film on a set like run 3's or 4's, and none says why it was left out of them (`plan.md`
only "not in run 3's set"). So the condition of the brief is not met.

**Chain (measured, `bench\rootlayout-exe\combined5-chain\chain.txt`):** suites on `9e2a8fcff`
(crates = the run's): victory-gpu 855 passed, 1 failed, 50 ignored; the failure
`watch::tests::what_is_put_in_beside_the_guards_is_told_at_every_view` (not in the known list;
`watch.rs` unchanged by this run's commits) passed alone; victory-loader 105 + 2 + 1; victory-hle
195 + 1 + 1, 8 ignored; xtask the two known failures (the switch check now also names
`VICTORY_OWN_HEAP`, from `submitpath.md`). Build diag + diagnostics exit 0. The first try of
`run5.sh` (02:33) staged `5da77eb12` (keep-copies `victory-3cbacc9b6.*`, checked), plan 0 to make
and 0 to put in the library, rested 02:34-02:49, probe 1 (band 10) had 0 cold seconds; the host's
tool server restarted at about 02:54 and ended it, no title run. The second try stopped at its own
staged-binary check (it expected `e2ff6910...`, found the first try's `beeb71a0...`); the third
(`a75f40287`) kept `victory-5da77eb12.*` (checked), staged `a75f40287` = sha256
`beeb71a0952e9571ecb239855ab4e762e8a3820d4a3f97ad6bb03e3d243427d8`, plan 0 to make, 0 to put in;
rest 03:05:17-03:20:18; probes: band 11 11 cold seconds, 88 reads/s, p95 349.4 ms, worst 500.8,
disk 101.7 ms a read (fail); band 12 0 cold seconds (fail); band 13 1 cold second, p95 357.1,
worst 362.7 (fail); band 14 1 cold second, 4,461 reads/s, p95 3.6, worst 47.4 (pass, 03:37:26).
Run `20261128-223727-combined5` from 03:37:27, first present 03:37:31.7, world 69.3 s later, 327 s.
Written: frames 446 MB, timeline 36 MB, run folder 22 MB.

**Result (measured, `combined5-ab5.txt`, `combined5-ab5-113-155.txt`, `combined5-timeline-rank*.txt`,
`combined5-texwait.txt`, `sheets-combined5\` beside the staged binary; census phases 11, 22, 28,
30, 36 left out of medians and pairs):** device kept; 0 draws dropped "being made"; library
`made=0 loaded=3267 dropped_being_made=0`; driver quiet (0-4 ms a frame) at film 21.2-161.4 s and
177.1-243.5 s, busy 5.4-15.7 s (49-76) and 166.7-172.0 s (48-53); film whole at 155-190 s against
run 4 by sheet; read-bound: one second at 160.3 s (p95 1,049 ms). Frame phase medians at 113-155 s
45.4-48.0 ms.

Split (indirect executions, off phases, medians of 10 phases, ms a frame over all threads): 75.65
in 3,329 binds (23.7 us each): tables 52.29, root views 7.15, tables' constant views 5.47,
signature and pipeline 3.18, early textures 2.12, words 1.45, the heap pass 1.36, targets 1.06,
vertex 0.44, memory 0.39, root UAVs 0.21, heaps 0.13, index 0.13; against the cost line's bind
stage 76.31 (99.1 %). Direct draws 17.41 (tables 7.52, early textures 4.88); dispatches 23.89
(tables 14.44, heap pass 5.58). Counts (indirect, off): stages with tables 5,160, able to be taken
again 4,052, same inputs and nothing changed 101, list changed 11, other inputs 3,938; root view
sets 12,056 of which same address 5,717; root constant sets 4,660, same 75; signatures kept 2,202
of 3,359; pipelines kept 1,725 of 3,360; index sets 48.6, same 40.1.

Shortcut: taken 100 a frame (indirect) and 170 (direct draws) in on phases; check 0 differences,
0 warnings; checked walks with entry work: indirect 0, direct draws 2.5 (sum over the world's
lines of a-frame rates; checked 32.2 on the same measure). Frame on/off over 12 quiet pairs 1.000
(5 lower), at 113-155 s 3 pairs 1.002; indirect bind stage 0.934 (8 of 12 lower) and list threads
0.964 (9 of 12 lower), but on phases had fewer stages (4,980 against 5,160): content, not the
switch, by the size of what it takes (**derived**: 100 stages at about 10 us, 52.29 ms / 5,160, is
about 1 ms a frame at most).

## 10. The plain run (`combined-plain1`, 2026-11-29 night; run `20261128-232506-combined-plain1`)

Marks as in sections 1-9. Readings beside the staged binary: `combined-plain1-against-5.txt`
(`tools/bench/combined/plain1.py`), `combined-plain1-chain\` (chain, plan, probe, `drvsample.tsv`,
`captions.tsv`).

**Build (read, measured):** `fast/combined` at `fc9d37d71` (crates and apps as `9e2a8fcff`, run 5's
tested sources; the commits after it are tools and notes only), `cargo build --profile diag -p
victory --bins` without features through one slot (3 crates compiled, 1 min 31 s). `diag` is the
profile `Cargo.toml` names for install and benchmark binaries and inherits `release` unchanged.
**The installed `victory.exe` is itself a diagnostics build** (read in the binary: it holds the
`copystat` driver line, the capture switches and the A/B phase line, all diagnostics-only modules
in its source, fast/next `9aa4a860e`), so "as installed" and "without diagnostics" differ; this
run is without. Staged `victory.exe` sha256 `2c7ef547...e755`, 14.7 MB (diagnostics 22.3 MB);
checked plain by the absence of the driver line's text. The build overwrote this worktree's
`target/diag/victory.exe` (the diagnostics binary of `a75f40287` is kept in the staged folder).

**What a plain build does not write (read):** `capture`, `copystat`, `readsites`, `ab`, `book`,
`faultbook`, `chainsample` are diagnostics-only modules (`victory-gpu/src/lib.rs`), so: no frames,
no "first frame of 500 draws" marker, no driver background line, no process time line, no memory
or card memory lines of the runtime, no A/B phases; `VICTORY_D3D12_DRED` is ignored (`host.rs`
2188-2213). The frame line (`host.rs` 11559) is in every build but written every 5 s with the last
second's mean only. The caption (" | VIctory <fps> fps <ms> ms/frame <draws> draws/frame",
`host.rs` 11616-11649) is set once a second in every build.

**Outside instruments added:** `tools/bench/combined/drvsample` (Go): the process's and the
"D3D Background Thread*" threads' processor times once a second by GetProcessTimes and
GetThreadTimes on kept handles (the threads found by name as `victory-gpu/src/background.rs`
does, a thread snapshot every 5 s), and the caption 4 times a second by InternalGetWindowText (no
message to the window), each change written. Its cost on the title is not measured (assumed
small: one snapshot each 5 s, 4 thread time reads a second, 4 window enumerations a second).

**The set (`combined-plain1-env.txt`, 80 of run 5's 98 lines; `make_env_plain.py` names each
dropped line and why):** dropped as instruments `VICTORY_AB`, `VICTORY_TIMELINE`,
`VICTORY_READ_SITES*` (5), `VICTORY_BIND_SPLIT`, `VICTORY_BIND_SAME_CHECK`, `VICTORY_INDIRECT_COSTS`,
`VICTORY_TEXWAIT`, `VICTORY_STREAM_LAG`, `VICTORY_DSTORAGE_LINE`, `VICTORY_CARD_COPIES_CHECK`
(ignored by a plain build anyway), `VICTORY_CAPTURE`, `VICTORY_CAPTURE_WORLD`,
`VICTORY_CAPTURE_FULL`, `VICTORY_CAPTURE_ASIDE` (no capture in a plain build). `VICTORY_BIND_SAME`
is off throughout (run 5 alternated it on in odd phases). Kept: the rest, every one read outside
diagnostics-only code except `VICTORY_D3D12_DRED=light` (ignored). Capture written: none (0 MB).

**Chain (measured, `combined-plain1-chain\chain.txt`):** one `--all` entry 04:06:12-04:30:49 UTC;
build check 0 crates; keep-copies `victory-a75f40287.exe/.pdb`, `victory-warm-a75f40287.exe`,
`victory-play-a75f40287.exe` checked by sha256; plan: 83,619 pipelines known, 3,273 made before
(fingerprint `94e57b128fdccbc5`), 0 to make, 0 to put in the library; rest 04:09:31-04:24:32;
probe 1 band 15: 1 cold second, 5,187 reads/s, p95 2.6 ms, worst 40.6 ms (pass); run from 04:25:06,
340.8 s, world 75.4 s after the press; after it the diagnostics binaries were put back (sha256
`beeb71a0...27d8` checked) and `staged-commit.txt` is `a75f40287` again.

**Result (measured in the named files; per-frame figures derived as stated in `plain1.py`):**
library `made=0 loaded=3267 dropped_being_made=0`; 0 world frame lines with "being made"; driver
(outside) busy at film 1-8 s, 111 and 122 s (11-13 ms a frame) and 163-175 s (29-133 ms a frame),
quiet elsewhere; run 5's (copystat) busy 5.4-15.7 and 166.7-172.0 s. Frame medians at quiet frame
lines (world from run 5's marker and from the plain run's first caption of 500 draws, which the
plain frame-line world matches within 0.1 s):

| film s | plain, 5 s lines | run 5, 5 s lines | plain, every second | plain/run 5 (5 s lines) |
|---|---|---|---|---|
| 21-113 | 51.1 (17), 6 % at cap | 55.2 (18), 0 % | 49.3 (88), 6 % | 0.93 |
| 113-155 | 43.3 (9), 0 % | 47.5 (8), 0 % | 42.8 (40), 0 % | 0.91 |
| 178-211 | 33.3 (7), 86 % | 33.3 (6), 83 % | 33.3 (23), 87 % | 1.00 |
| 211-243 | 36.8 (6), 33 % | 43.4 (6), 0 % | none (caption frozen) | 0.85 |
| 30-80 | 47.8 (10), 10 % | 51.0 (10), 0 % | 46.5 (48), 8 % | 0.94 |
| 80-115 | 67.9 (7), 0 % | 60.3 (7), 0 % | 57.0 (33), 0 % | 1.13 |
| 115-160 | 43.3 (9), 0 % | 47.5 (8), 0 % | 43.3 (43), 0 % | 0.91 |

Process processor time a frame (plain: outside, over the frame line's second; run 5: its own
line): 352 / 320 / 224 / 271 ms against 380 / 368 / 252 / 304 at 21-113 / 113-155 / 178-211 /
211-243. Harness outside view, medians: private 21,208 MB (run 5 22,061), resident 11,641 (11,857),
nvidia-smi 8,080-8,547 MB in two samples (8,200-8,523). Film 155-190 by draws a second against run
5's frame lines: the same sequence at the same seconds (about 1,000 at 156-159, 3,900-4,300 at
160-163, 3,100-3,300 at 166-167, 1,400-1,800 at 171-186, 900-1,200 at 187-192); no picture.
Read-bound seconds: not shown (the per-second read line is an instrument dropped here).

The frame lines after film about 200 s come after the harness's WM_CLOSE (`bench.py` 817-822, 45 s
wait, then kill): the caption froze at 04:29:56, the frame lines went on to 04:30:37. Run 5 alike.

## 11. Combined run 6 (`combined6`, 2026-11-29 night)

Marks as in sections 1-10.

**Merges (read each diff first; no conflicts, `git merge` reported none):**

| merge commit | tip | what |
|---|---|---|
| `637f27e61` | `fast/portline` `881415349` (code `e318ec977`, notes section 6 cover it: not mid-work) | the port-conditions line (always on), reader `tools/bench/portline`, `VICTORY_UPLOAD_OWN=1\|check`, `VICTORY_UNWATCHED_CPU=1`, `VICTORY_MEMORY_ANNOUNCED=1\|check` |
| `12da17ead` | `fast/ownheap` `a7f84b225` (code `a749a1450`; `a7f84b225` adds notes only) | `VICTORY_OWN_HEAP=1`, `_MB`, `_MOST`, `_REST_MB` |
| `84b29fa6b` | `fast/mergedreads` `d281ac0f2` | a joined read's requests decode across the workers |

Files touched by more than one: `host.rs`, `lib.rs`, `shadow.rs`, `watch.rs` (portline and
ownheap), in different hunks; `watch::landing` now calls both `ownheap::landing` and the port
line's landed figure. Tools: `d5169ddda` (`make_env6.py`, `combined6-env.txt`, `chain6a.sh`),
`f280b7a69` (`stage6.sh`, `run6.sh`).

**The set** (`combined6-env.txt`, 101 switches, from `combined5-env.txt`): `-` `VICTORY_AB`,
`VICTORY_BIND_SAME_CHECK`, `VICTORY_BIND_SPLIT`, `VICTORY_INDIRECT_COSTS`; `+` `VICTORY_OWN_HEAP=1`,
`VICTORY_OWN_HEAP_MB=1024`, `VICTORY_UPLOAD_OWN=1`, `VICTORY_UNWATCHED_CPU=1`,
`VICTORY_MEMORY_ANNOUNCED=1`, `VICTORY_DSTORAGE_MERGE=1`, `VICTORY_DSTORAGE_MERGE_CHECK=100`;
`~` `VICTORY_READ_SITES=0x900000000+0x48a00000`, `VICTORY_READ_SITES_AT=60,112,177` (20 frames,
census, world), `VICTORY_TIMELINE=198,8,...tl-combined6` (one window, run 5's arithmetic: asked
198 began about film 127 s), capture into `frames-combined6` (run 5's seconds).
`VICTORY_MEMORY_ANNOUNCED=1` is the form `re_notes/portline.md` 6 implies for the next run ("with
the switch, ours_kib_walked - arena_kib_walked 0"); no run of it, in either form, exists.

**Addendum (named by the coordinator before the machine turn):** `8cd017232` merges `fast/owntex`
`21310c7f8` (code `3d061b8ac`; it already held `fast/combined` `098dba0ca` and `fast/portline`
`881415349`; what it adds on top, read: `owntex.rs`, the 64 KiB announcement table over
0x100000000-0xc00000000, eleven `tex_*` port-line figures, announcements at `watch::filled`,
`kernel_writing` and its end, `title_memory_written`, `_remapped`, `_unmapping`, `ownres` done and
pages-written words; `texture.rs` refresh by announcement for taken textures). No conflicts. Set
(`ede4f7f06`, 103 switches): `+` `VICTORY_OWN_TEXTURES=check`, `VICTORY_OWN_TEXTURES_SAMPLE=16`;
`VICTORY_OWN_RESOURCES=1` was in the set and is asserted by `make_env6.py`. The first suite chain
(on `d5169ddda`) was stopped before it ran a test (it waited for a slot), its log kept as
`combined6-chain/chain-stopped-d5169ddda.txt`.

**Second addendum (the list closed):** `5b89f0780` merges `fast/nativedesc` `e520ee2b5`
(`viewplace.rs`: one host descriptor per view kept in a direct-mapped store of 2^16 cells, served by
a copy while an epoch of five growing counts stands; `places_served`, `places_made` and the
`condition (A) per frame` line); one conflict, `tools/bench/portline/parse.go`, trivial (both
branches added names to the A and B1 verdict lists; both kept). `ac09b9605` merges `fast/portline`
`6a3cc72e4` (adds only `0f0f3ddc3`: `upload::reserve` removed; no caller left in the merged tree,
read by grep). Own commits: `fe61d1512` (`VICTORY_READ_SITES_FRAMES` one count per window, for
`10,20,20`), `dd9c81a7f` (DirectStorage requests written straight into the own heap's pool counted,
compressed apart, in a new `own heap` line). Set `281b04967` (105 switches): `+`
`VICTORY_VIEW_PLACES=1`, `VICTORY_VIEW_PLACES_CHECK=64`; `VICTORY_MEMORY_ANNOUNCED=check` (not `=1`:
its author's correction through the coordinator); census frames `10,20,20`. Both crates checked to
compile with tests through one slot before the suites. The second suite chain (on `ede4f7f06`) was
stopped too; **`TaskStop` of a background Bash leaves its bash tree running on this host**: both
stopped chains went on to later steps until their processes were ended by PID (logs
`chain-stopped-*.txt`).

**Chain before the word (measured, `bench\rootlayout-exe\combined6-chain\chain.txt`):** suites on
`281b04967` (diag profile, diagnostics feature, one slot each): victory-gpu 887 passed, 0 failed,
50 ignored (+ 1 and 0/1-ignored targets); victory-loader 105 + 2 + 1; victory-hle 196 passed, 9
ignored, + 1 + 1; no failure, none of the known flaky ones failed; xtask the two known failures
(`documented_switches_are_read`: VICTORY_BIND, VICTORY_HELPER_NORMAL, VICTORY_WARM named by notes
only; `repository_passes_policy`: `re_notes/drivercomp-scripts/*.py`). Build diag + diagnostics
exit 0 (04:57-04:59 UTC). Staging (05:00, `--all` entry): run 5's binaries kept as
`victory-a75f40287.exe/.pdb`, `victory-warm-a75f40287.exe`, `victory-play-a75f40287.exe`, each
checked by sha256 (exe `beeb71a0...27d8`); staged `victory.exe` sha256
`c75b8ed7d1a77e2a800b65f93ed236d4a58dce111f0086d3ce2cee52441cd419` (crates as `281b04967`),
diagnostics text present. Plan with `combined6-env.txt`: 83,619 known, 3,273 made before,
fingerprint `94e57b128fdccbc5` (the plain run's), 0 bad, 0 to make, 0 to put in the library: no
merged branch changed the translation key; no warm.

**The machine turn (measured, `combined6-chain/chain.txt`):** one `--all` entry from 05:01:29 UTC;
build check 0 crates; staging found its own staged binary (sha256 `c75b8ed7...cd419`), plan 0 to
make and 0 to put in; rest 05:01:33-05:16:42; probes bands 0-4: cold seconds 1, 2, 1, 1, 1 (band
1 p95 14.6 ms, worst 269.9; band 3 worst 159.6; bands 0 and 4 passed the tool's verdict on one
cold second): **none passed the three-cold-second rule; no band gave three cold seconds**; run
`20261129-003930-combined6` from 05:39:29, world 91.5 s after the process began (press to world
73.0 s), harness close at film 196.7 s (start + 139 s sampling + 150 s), 340.4 s in all. Written:
frames 470 MB, timeline 20 MB, log 28 MB.

**Result (measured; readings `combined6-portline.txt`, `combined6-frame.txt`, `combined6-lag.txt`,
`combined6-account-heap.txt`, `combined6-oldframes.txt`, `combined6-timeline-rank.txt`,
`sheets-combined6`; means over film 0 to the close unless said):**
- Device kept (no removal text, no panic, no ERROR line). Library `made=0 loaded=3268
  dropped_being_made=0`; 0 world frame lines with draws being made.
- **Picture fault, run 6 only:** the deer credit card shows in four full captures (frames 5585,
  5593 at film 164.9-165.7 s; 5625, 5633 at 167.2-167.5 s) with the whole picture tinted purple,
  blue noise over the background and a band of vertical stripes over the top third; frames 5577
  (163.8 s) and 5601-5617 (166.2-166.8 s) of the same card are whole. No other world capture of
  run 6 is like it (only these four are over 900 KB), none of run 5 (its frame 4790 shows the same
  card whole). Cuts at 100, 157, 177 s whole against run 5 (run 6's film runs 1-6 s later by world
  second: compared by picture). No line of a new switch stands out at 163-169 s (own heap 0 early,
  0 left to the processor; places check 0 differences; announced misses 0; texture check 27
  unannounced changes in that interval, its usual rate, unnamed).
- Driver busy (over 10 ms a frame) at film 0-16 s and 42-62 s; quiet elsewhere up to the close.
- Read-bound seconds (ab4 rule): 61.3 s (p95 1,074 ms; inside the first census window) and 162.5 s
  (p95 1,222 ms); run 5: 160.3 s (p95 1,049 ms).
- Port conditions per frame (5,063 frames over 238.3 s since the world, the reader's total over
  frames, which includes 41 s after the close): A fresh_asked 3,495, tables_made 2,376 (15,001
  slots), root_tables_made 1,533, own_tables_read 6,017, slots_mirrored 27,948, list_views_made
  4,174, places_served 7,544, places_made 4,123; B watch_asks 152.1 walking 804 MiB (7.6 refused),
  unwatched_asks 0, guard_blocks 37.9 (+12.0 tabled), guard_faults 10.5, refreshes 676 (3.6 MB),
  landed card-only 61.5 KB, written-once 0, read-back 345.6 KB, unknown 382.7 KB, seals_made 0.12,
  card_only_closed 0.01, arena_kib_walked 0, ours_kib_walked 494 MiB, announced_checks 6.17,
  announced_misses 0 since the world; C 212 lists submitted, 211 replayed, 23,628 calls replayed,
  host lists 0. Every condition not zero.
- **Own heap:** start line pool_mb=1024, card_memory_in_use_mb=187, budget_mb=11316 (works);
  refused 0 for size, full, not told; "the title's other allocator" 0.4 a frame at some seconds;
  pool_used_kb 62,875 of 1,048,576 at film 130 s; stray_frees 0; asked without unordered access
  since start: heap's allocator 8,194 (93,705 KB), other allocator 6,597 (18,113 KB, left to it).
  Own heap lines at film 130 s: fills on the card from the pool 584-591 a frame (448-459 KB), from
  a copy's source 208-216, 0 early, 0 left to the processor; title copies into the pool at their
  place 22-26 (87-93 KB), 0 by the processor; the layer's reads of the pool 0; texture uploads out
  of it 0; DirectStorage straight into the pool 0 compressed, 0 uncompressed (whole film).
  Account of x948a00000 (run 5 by the same mean): fills 0 (585.0); refreshes 380.1, 1.16 MB copied
  (739.8, 4.82 MB); sends 63.1, 0.57 MB (71.2, 2.20 MB); kernel askings booked to it 123.4 walking
  287 MB (171.7, 565 MB); landed 658 KB = unknown 415, read-back 168, card-only 75, written-once 0
  (1,007 KB). Card memory in use median 8,066 MB (run 5 7,706); private median 22,786 MB (21,894).
- **Our own memory:** 16 upload arenas allocated unwatched; no line says an arena was opened in
  place and none says one was refused: no host copy of an arena was asked for (arena_kib_walked 0,
  arena_refreshes 0, unwatched_asks 0), so "in place" is not tested. VICTORY_UNWATCHED_CPU:
  0x9b4c00000 (20 MB) and 0xabce30000 (13 MB) unwatched, never asked. VICTORY_MEMORY_ANNOUNCED=check:
  answers, kib, partial 0 (check form), writes 0, checks 6.17 a frame, misses 0 and extra 0 over the
  film, but **two misses 0.15 s before the world**: the first askings of a 64 MiB arena (0xb363c0000:
  1,018 pages, 16,288 4 KiB parts unannounced) and of the 16 MiB directory (0xb353c0000: 256 pages,
  4,094 parts). The other watch row 6.65 askings / 266 MB (run 5 7.55 / 302 MB).
- **Textures (VICTORY_OWN_TEXTURES=check):** announced 369.6, detiled by announcement 85.9 (3.4 MB),
  held 6.6, old path 2.9 (watch asks 1.27, guard asks 0.03), hashed 1,517 KiB, looks 8.4; changes
  announced 0, **unannounced 0.83 a frame (4,196 since the world)**: the log names only its first
  100 (its limit), all one texture at the start screen (0x54cc00000, 2,211,840 bytes, tiled heap's
  card view, 34 blocks shown elsewhere, path "a hash, tile table" 99 and "a look after an upload"
  1, no landing near, no guard fault naming a writer); none in the world is named. Looks after
  upload 128 a second (run 5 2,251); texture refreshes 7.6 ms a frame on all threads (run 5 6.1), of
  it watch and guards 0.0 (1.1).
- **View places:** asked 17,717 a frame, served 10,319, made and placed 5,433; missed empty 4,493,
  other epoch 1,497, another view 1,245; swept 3,014; the check compared 31,117 hits: 0 bytes, 0
  twins, 0 resources, 0 not made differed. Condition (A) line: 5,075 descriptors made, 8,437 copied
  from places, 2,732 tables made afresh, 10,820 tables hashed (104,514 records).
- **Census of 0x900000000:** windows of 10, 20, 20 frames at film 60, 112, 177 s: the title's first
  page reads 20,631 / 26,850 / 23,972 a frame (48,530 / 59,981 / 47,031 different pages), the
  title's own bytes but 0.4-2.0 a frame landed read-back; reads lost to a full table 84,943 /
  260,487 / 222,629; the census's own work 61.5 / 71.7 / 60.2 ms a frame and re-guarding 62.4 /
  57.3 / 50.9 ms a frame. "Layer's own" 529 / 420 / 497 a frame, of which VCRUNTIME140 <
  victory.exe+0x7400cb (port_descriptors::copied, by llvm-symbolizer on the staged pdb) is the
  title's own memcpy of 512 bytes to its stack, from title+0x4dad18b < +0x4dad0eb < +0x3533d <
  +0x4e37e8b < +0x43a72f2 < +0x6d8f02 < +0x537f832. Device kept, picture whole in all three windows.
- **Merged reads:** check 2,265 slices compared (62.3 MB), 0 differed, 0 failed. Film 0-196.7 s:
  221,494 requests in 121,330 file reads (54,269 joined reads with 154,433 requests, 67,061 single),
  7,367 MB read for 7,180 MB asked; run 5 222,633 requests in 222,633 reads. Whole-batch
  submit-to-done is not in the per-second line: not measured.
- **Frame (port line intervals, quiet driver, up to the close):** film 21-113 s median 49.8 ms (13
  intervals), 113-155 s 45.9 ms (7), 178-196.7 s 34.7 ms (2). Run 5 by its old lines 45.4-48.0 at
  113-155 s; plain run 43.3. Slow with a quiet driver: 93-115 s (62-102 ms; run 5's old lines 57-87
  ms there; the census window at 112 s lies in it) and 156-167 s (65-91 ms).
- **Timeline:** asked at process 198 s, it fell at about film 107 s (world 91.5 s into the process,
  not 69): 8 frames, 66.4 ms; behind the present: a title thread outside our spans
  (title+0x2215ea1) 14.52, a landing's job 10.58, a streaming request 4.62, landing spread 4.23, the
  card running 3.77, the bind 3.54, woken not running 2.79, a joined read 2.15. Not the quiet
  stretch: not comparable with run 5's window at film 127 s.

## 12. The split run 6a (`combined6a`, 2026-11-29; run `20261129-014106-combined6a`)

Marks as in sections 1-11. Readings beside the staged binary: `combined6a-chain\`,
`combined6a-cardnoise.txt` (`tools/bench/combined/cardnoise.py`), `combined6a-portline.txt`,
`combined6-portline-to-close.txt`, `combined6a-frame.txt`, `sheets-combined6a\`,
`frames-combined6a\dense.vfr` and `frames-combined6a\png\`.

**What differs from run 6 (read):** the same staged binary (sha256 `c75b8ed7...cd419`, checked
before the plan and again before the run) and cache folder `cache-place`; the set
`combined6a-env.txt` (`34590fb26`, 105 switches) is run 6's without `VICTORY_OWN_TEXTURES` and
`VICTORY_OWN_TEXTURES_SAMPLE`; outputs only beside that: `VICTORY_CAPTURE_DENSE=160-172` with
`VICTORY_CAPTURE_DENSE_DIV=1` (every presented frame of film 160-172 s at full size, read back in
the present's own list), its own capture and timeline folders.

**Chain (measured):** one `--all` entry from 06:03:22 UTC; plan 0 to make, 0 to put in (fingerprint
`94e57b128fdccbc5`); rest 06:03:25-06:18:27; probes bands 5-9: cold seconds 0, 0, 1, 2, 1, none
passed (no band gave three cold seconds); run from 06:41:05, world at 06:42:19.86, harness close at
film 195.1 s. Written: frames 1,458 MB (of it `dense.vfr` 1,045 MB: 168 frames 4986-5153, none left
out, film 160.00-171.85 s; the capture's own cost: those 12 s ran at 71 ms a frame, derived from
168 frames over 11.85 s), timeline 18 MB.

**Result (measured):**
- Device kept (no removal text, no panic, no ERROR line). Library `made=0 loaded=3267
  dropped_being_made=1`: the one dropped draw was at 06:41:17, at the start screen (1 draw a frame),
  62 s before the world; no world frame line has draws being made.
- **The deer card is whole.** By numbers (`cardnoise.py`: pixel-to-pixel noise and colour of the
  right-hand background at x 1150-1900, y 560-900): run 6's faulty full-size frames 5585, 5593, 5625
  measure noise 19.4-20.6 with blue 98-111; its plain card frames 5577 and 5601 measure 0.00 and RGB
  32/32/44. All 168 dense frames of 6a measure noise 3.36 at most. By eye (five full-size frames
  exported with `flashes.py --frames`): 5038 (film 164.5 s) the deer card with "Animation Technology
  Direction", whole; 5050 (165.6 s) the shark card; 5086 (167.4 s) the shark card with "Graphics and
  VFX Technology Direction", whole. Run 5's order is the same (deer, then shark with these credits).
- **What run 6 showed is a stale picture:** in run 6 the shark's art never appears in any saved
  frame of 163.8-167.9 s: the deer's art stays in its place, with the shark card's credits (frames
  5585-5633), in four of them tinted purple with blue noise and a striped band; then the next scene.
  So the fault is a texture of the card not brought up to date (and part-garbage in some frames),
  which `VICTORY_OWN_TEXTURES=check` allows for the 15 of 16 taken textures that follow
  announcements only. Read with the stage's own report that video planes are never announced, and
  the one named unannounced texture of run 6 (0x54cc00000, 2,211,840 bytes = 1,920 x 1,152 at one
  byte, a padded 1080-line luma plane: the coordinator's derivation): the credits' art is most
  likely video. **The cause is the texture stage** (one switch differs; derived from this run and
  run 6, not shown at the code).
- Elsewhere: sheets against run 5 (early 20-90, cut 100, 155-190, end 195-240) show the same film,
  1-2 s later by world second; no world capture of 6a is over 900 KB (the faulty frames of run 6
  were the only ones).
- **What the texture switch had taken off the old path** (port line, per frame, both up to the
  close; run 6 / 6a): guard_blocks 43.6 / 69.4, guard_faults 11.4 / 36.9, tex_old_path 3.1 / 39.3,
  tex_guard_asks 0.01 / 5.44, tex_watch_asks 1.23 / 1.23, tex_hashed_kib 1,406 / 9,815, tex_looks
  9.7 / 171.4; watch_asks 156.9 / 161.5 (refused 8.4 / 14.1), watch_kib_walked 852 / 857 MiB. The
  rest within a few per cent.
- Frame (port line intervals, quiet driver, up to the close; a picture run, not compared): 21-113 s
  48.8 ms, 113-155 s 43.9 ms, 178-195 s 34.2 ms (2 intervals); the dense window's interval 161-166 s
  88.5 ms.

## 13. Combined run 7 (`combined7`, 2026-11-29; run `20261129-030510-combined7`)

Marks as in sections 1-12. Chain log `bench\rootlayout-exe\combined7-chain\chain.txt`.

**Merges (no conflicts; the hunks git merged by itself read):** `d4502213a` `fast/tablesfill`
`324a8468c`, `7e6e018b4` `fast/hostlists0` `4132a09c1`, `9854ad002` `fast/landread` `a449b4505`,
`2e694fd39` `fast/ownheap` `fba035ab8` (taken before the build on the coordinator's word; the merge
differs from its tested tree `5004daeea` in `re_notes/ownheap.md` alone). Own commits: `a334b29e4`
(`VICTORY_TIMELINE_WORLD=1`: the timeline's seconds from the world's first frame; the view places'
sweep covers a 256th of a store above 2^16 cells), `c8014e705` (port line reader `-close`), tools
`bd92e180c`, `a8b2b6b1d`, `959b163a8`, `7babb6c70` (`make_env7.py`, `chain7a.sh`, `stage7.sh`,
`run7.sh`, `combined7-env.txt`, 112 switches: run 6's + `VICTORY_TABLES_AT_FILL=1` (check 64),
`VICTORY_VIEW_PLACES_CELLS=524288`, `VICTORY_LIST_CENSUS=1`, `VICTORY_LAND_READ_ONLY=check`,
`VICTORY_READ_SITES=0x948a00000+0x4fd00000`, `VICTORY_OWN_HEAP_CHECK=1`, timeline at film 135 s x 8
(`VICTORY_TIMELINE_WORLD=1`), `VICTORY_CAPTURE_DENSE=160-172` at full size; without
`VICTORY_OWN_TEXTURES` and its sample, on the coordinator's word after 6a).

**Suites (measured, diag profile):** on `bd92e180c`: victory-gpu with diagnostics 913 passed, 1
failed (`timeline::report::tests::real_waits_are_recorded_with_who_ended_them`, which failed alone
too: its assertion at `report.rs:1235` wants a stack site named after the test and the recorded
frames show only the test runner's, the test function inlined, derived from the frames);
without diagnostics 790 passed; victory-loader 108 + 2 + 1; victory-hle 196 + 1 + 1, 9 ignored;
xtask the two known failures; `go test` of the reader ok; build exit 0 (07:13-07:15 UTC, the
ownheap merge already in the tree). On `2e694fd39`'s tree: victory-gpu without diagnostics 794
passed, 1 failed (`viewplace::tests::a_fill_copies_a_place_of_the_epoch_now_and_nothing_else`,
passed alone); the other suites are the ownheap agent's on `5004daeea`. `tested-commit.txt` was set
to `7babb6c70` by hand on that ground (noted in `chain.txt`).

**Machine turn (measured):** one `--all` entry from 07:27:04 UTC; build check 0 crates; run 6's
binaries kept as `victory-674661b2a.exe/.pdb`, `victory-warm-674661b2a.exe`,
`victory-play-674661b2a.exe` (`staged-commit.txt` said `674661b2a`, a notes commit over `281b04967`'s
crates), each checked by sha256 (exe `c75b8ed7...cd419`); staged `7babb6c70` = sha256
`cf37b7cb316a95d59751a4310d62664aca055602ec2b750de07e773d4e76464b`, diagnostics text present; plan
0 to make, 0 to put in; rest 07:27:11-07:42:12; probes bands 10-14: cold seconds 8 (p95 15.0 ms,
worst 561.6: fail), 1, 3 (p95 17.2, worst 172.0: fail), 1, 1: none passed; run from 08:05:09,
world 08:06:21.0, 319.1 s in all. Written: frames 1,356 MB, timeline 20 MB, log 21.9 MB.

**Read in the brief's order, stopped at item 3 (measured, `run.log`):**
1. Pool patch: "at most 144 blocks of 128 KiB" at +0x5c5ff62; "the title's view heap is the host's
   slot for slot" with `count=950272 dynamic=49727 asked_blocks=216 block_bytes=131072 blocks=144
   views_below_pool=360448 count_is_views_plus_pool=true`. As asked.
2. Device kept (no removal, panic or ERROR line); "no free dynamic descriptor slots" 0 times;
   copystat's dynamic slots "0 refused" at 08:08:21.
3. **Library: `made=0 loaded=3268 dropped_being_made=1`, the drop inside the film**: "dropped
   while being made: 1" first in the pipeline line of 08:08:26.8 (0 at 08:08:21.8), film about
   120.8-125.8 s. In that interval a mesh pipeline new to the title's run was translated and made
   (`host mesh pipeline shaders=[mesh dd7a65a2d5c70fe4, pixel 737a5586bc79fabb]`, 08:08:23.13,
   first bind frame 3973). Neither hash is in run 6's or 6a's log. The plan after the run still
   reads 83,619 known and 0 to make (the book does not hold it; a bench run never saves the
   library: `last_save_bytes=0`), so a repeat as it is would make it again in the film. Under the
   rule the run is neither a time nor a picture result; items 4 on were not read.
- Beside it (read, not a fault of this run): every world frame line drops 80-2,262 draws "without
  a host pipeline", 132.7 a frame of them the ray-tracing structure builder (off) and three refused
  compute pipelines at 1.1 a frame each; runs 6 and 6a alike (9,915 and 10,595 over their world
  lines).

### 13.1 Run 7's warm (`combined7w`, run `20261129-033050-combined7w`; chain `combined7b-chain\chain.txt`)

**Why the drop (read):** the library counts of run 7 say `made=0 loaded=3268`: the mesh pipeline was
in the library and loaded at its first draw; it is not in `early-pipelines.txt` (3,272 lines), so it
was not started at load, and one draw was dropped while it loaded. The early list is written only by
`library::save`, which a bench run never reaches with anything new (the workers' `save(false)` after
the early batch, then `end()`, which the harness's WM_CLOSE never reaches). So `victory warm --used
--plan` cannot count it: it plans library entries for early-list keys only.

**Change:** `f3d5a261f` `VICTORY_SAVE_AT_CLOSE=1` (off by default): at a WM_CLOSE to the title's
window a thread of ours runs `library::save(true)` and the book's flush once, then the title gets the
message. Suites on `f3d5a261f` (`combined7w-chain`): victory-gpu with diagnostics 918 passed, 1 failed
(`pooled_lists...`, passed alone); without diagnostics `viewplace...a_fill_copies...` failed once and
passed alone; loader 108 + 2 + 1; hle 196 + 1 + 1; xtask the two known; go test ok; build exit 0.

**The warm (measured):** staged `36113bba8` = sha256 `cf5b3b2c...0cd3` after run 7's binaries were
kept as `victory-7babb6c70.*` (checked); plan 0 to make; no rest, no probe; run 08:30:50-08:36:10 UTC,
world 08:32:02. Device kept; `dropped while being made: 0`; library `made=0 loaded=3268
dropped_being_made=0 started_early=3275`; driver background 0-3 ms a frame from the world on (96 ms
once at 08:32:02, the world's first second). The save line came at 08:35:19 with `saved=true ms=0`:
nothing new had been asked for (no key outside the early list was drawn), so nothing was written;
`early-pipelines.txt` and the library are unchanged (size and mtime). **The mesh pipeline was not
drawn in the warm** (no line of `mesh dd7a65a2d5c70fe4, pixel 737a5586bc79fabb`), so it is not booked
and the chain stopped before the repeat, as written (exit 9). Run 7's binary is still kept; the
staged binary is the warm's.

What this says of the cause (derived): the warm ran the same tree and set as run 7 (A2 on, pool 144
blocks) and the title did not draw the pipeline; the first use in run 7 is the title's own variation
by this one comparison, not a fixed effect of A2.

### 13.2 Run 7's repeat (`combined7c`, run `20261129-041633-combined7c`): run 7's result

Marks as before. Readings beside the staged binary: `combined7c-portline.txt` (reader `-close`),
`combined7c-counts.txt` (`tools/bench/combined/agg7.py`), `combined7c-frame.txt` (frame6),
`combined7c-cardnoise.txt`, chain `combined7c-chain\chain.txt`; first run's: `combined7-portline.txt`,
`combined7-counts.txt`, `combined7-cardnoise.txt`.

**What ran (read):** the staged binary as the warm left it, sha256 `cf5b3b2c...0cd3`, built from
`f3d5a261f`; its crates differ from run 7's binary (`7babb6c70`, `cf37b7cb...`) by `f3d5a261f` alone
(`VICTORY_SAVE_AT_CLOSE`: `pipeline.rs` `save_at_close`, the WM_CLOSE test in `lifecycle.rs`;
`chain7a.sh` in the same commit is a tool). Set `combined7c-env.txt` = run 7's set +
`VICTORY_SAVE_AT_CLOSE=1`, capture and timeline into their own folders. Plan 0 to make; rest
08:38:52-08:53:54 UTC; probes bands 15, 0, 1, 2, 3: cold seconds 0, 1, 1, 2, 2, none passed; run
09:16:33, world 09:17:51.5 (frame 1697), the harness's close 09:21:14.4 (the save-at-close line,
measured: film 202.9 s), 331.4 s in all.

**Read in the brief's order (measured; per frame from the world to the close unless said):**
1. Pool patch and heap: as run 7 (216 asked, 144 granted, 950,272 = views plus pool, 49,727 dynamic).
2. Device kept; "no free dynamic descriptor slots" 0; dynamic tables refused 0.
3. Library `made=0 loaded=3269 dropped_being_made=0 started_early=3276`; the three frame lines with
   pipelines "being made" are before the world (09:16:50-09:17:21). Two mesh pipelines were made in
   the film without a drop (mesh `99daf52a34e3b6a4`/pixel `4479187af47f2660` at 09:18:29, mesh
   `adb3ace598f95ee2`/pixel `84fa3f0e36ec63f4` at 09:19:37); run 7's mesh `dd7a65a2d5c70fe4` was not
   drawn. Driver background 26-82 ms a frame at film 0-10 s, 0-4 ms after but 11 ms at about film 166
   (the dense window). The close's save wrote the early list (3,272 lines, rewritten) and
   `slow-pipelines.txt` (848 to 849 lines); the library file unchanged.
4. A2's check: 18,459 fills (26,955 slots) checked, bytes 0, resource 0, not made 0; 1,432 binds,
   records 0. View places' check 38,711 compared, all 0.
5. Port line (run 7's first run / 6a): `tables_at_fill` 499 (534 / -) against `tables_fell_back`
   10,702 (11,124): 4.5 % taken; `fell_not_filled` 5,031 (47.0 %), `fell_no_place` 3,922 (36.6 %),
   `fell_place_stale` 966 (9.0 %), `fell_moved` 783 (7.3 %), `fell_shader` 0, `fell_other` 0.
   `tables_made` 0 (0 / 2,623), `root_tables_made` 1,598 (1,702 / 1,738), `list_views_made` 0
   (0 / 4,559), `own_tables_read` 8,613 (8,990 / 6,674), `slots_mirrored` 48,201 (49,400 / 30,727).
   View places: missed another view in the cell 188 a frame (407 / run 6 1,245 at 2^16 cells).
   (B): watch_asks 158.0 (161.5 in 6a), refused 13.7 (14.1), guard_blocks 72.7 (69.4), guard_faults
   41.2 (36.9), refreshes 678 (691), tex_old_path 38.8 (39.3), landed_unread 1.25 MB, left 0,
   brought back 0. (C): 215.7 lists submitted, 214.7 replayed, 24,848 calls (25,994), host lists 0.
   Every condition not zero.
6. Own heap: lag 0/1/2/3+ frames 66,050 / 7,525 / 0 / 0; heap_window_locks 0.31, reuses 0; what the
   pool did not take 597.1 refreshes and 1,115.3 KB a frame = the account's write-combined rows
   (380.3 + 216.8 refreshes, 1,115.3 KB).
7. Time on the title's threads in the fill: median 28.5 ms a frame (binds served 3.3 ms). List
   census: 215.7 lists, 26,145 calls, 226.8 ms on our list threads; passes by ms +0x657280 44.8 (16.8 %
   of calls), +0x47df60 42.5 (18.9 %), +0x111c540 10.4 (4.7 %), the rest under 5.4 ms; "none known"
   never in a world line's top 12. Title fence waits 0.8 a frame, 5.5 us mean, 0.06 timeouts.
8. `VICTORY_LAND_READ_ONLY=check`: census hits on marked pages up to 0.33 reads and 0.27 writes a
   frame in the census windows, by title+0x501eb50 (7), 0x7ffbe50caf42 (11) and title+0x3afd37 (1):
   not 0, so `=1` is not shown safe.
9. Picture: the dense window 148 frames, card noise at most 3.32 (6a 3.36); by eye at full size the
   deer card with "Animation Technology Direction" at film 164.0-165.4 s, then the shark card with
   "Graphics and VFX Technology Direction" at 166.3-167.5 s: run 5's and 6a's order and content.
   Full captures: none of the world's over 3.2 MB, sizes as 6a's (no sheet comparison made beyond
   this).
10. Frame (frame6: the port line's intervals, quiet driver, up to the close): film 21-113 s median
   51.3 ms (17 intervals), 113-155 s 49.4 ms (7), 178 s to the close 34.7 ms (4); 6a 48.8 / 43.9 /
   34.2. Slow intervals with a quiet driver: 97.9-113.6 s (65-78 ms; the census window at 112 s),
   134.1-139.7 s (71.3 ms, the timeline window at 135 s), 160.6-165.9 s (105.8 ms, the dense window).
   Timeline, 8 frames from film 136.0 s (asked 135, `VICTORY_TIMELINE_WORLD=1`): 68.9 ms a frame;
   the chain per frame: indirect bind 10.6, a landing's job 7.5, the card running 6.9, the heap
   pass's textures 6.7, woken not running 4.0, recording inside our list calls 3.0.

## 14. Combined run 8 (`combined8`, 2026-11-29; run `20261129-054523-combined8`)

Marks as in sections 1-13. Branch `fast/combined8` (worktree `.worktrees/combined8`), chain log
`bench\rootlayout-exe\combined8-chain\chain.txt`. Clocks: "world" below is the port line's instant
("port conditions: the world began", 10:46:32.054 UTC, frame 1776); not `WORLD_AT` or `WORLD_MS`.

**Merges (no conflicts in any; the hunks git merged by itself read where code):**

| merge commit | tip | what |
|---|---|---|
| `85126524a` | `fast/portline` `a3b28682c` | announced memory settled in the check form, `=1` answers joined askings (`Ranges::covers`), totals since the start, the close request logged; its `WM_CLOSE` block and `VICTORY_SAVE_AT_CLOSE`'s joined into one in `lifecycle.rs` (port line first) |
| `7d20681a4` | `fast/owntex` `80f97c92f` | every view of a page stamped, locked tiled-heap memory on the old path, `VICTORY_OWN_TEXTURES=observe` |
| stage A merge | `fast/nativedesc` `cafebb880` | A2 + A3 + places valid per host copy in sets of four; the sweep rule of `a334b29e4` kept per set (`sweep_sets`: a 256th of the sets, at least 64; 128 at 2^17 places) |
| C0 merge | `fast/hostlists0` `171c63998` | the revised stage C0 |
| `873c37352` | `fast/combined` `beaeaa74d` | `03eabc077` (the save-at-close line says what it wrote), run 7's warm and repeat notes |
| `2c61a3436` | `fast/landread` `a95b914c6` (tested `2c8cf83b7`) | the check marks only the unread runs' pages; census hits judged by byte and decoded instruction; the memcpy wrapper reports its sources |
| `200f39c8b` | `fast/nativedesc` `3d56507d2` (tested `02639c4ff`) | places made at our device's record write, the fill's early stop, the misses' census |
| heapbufs merge | `fast/heapbufs` `44e1eb0e3` | ask census by caller and region, guards as attempts and kept, `VICTORY_PROOF` |

Own commits: `ef36350dd` (the process's modules, base, end and path, one line each at the world's
begin and at the close request: `portline::modules_line`); tools `cc142c4c0`, `7b4824135`,
`1ef64f734`, `a832743b8` (`make_env8.py`, `combined8-env.txt`, `chain8a.sh`, `stage8.sh`,
`run8.sh`, `turn8.sh`). `chain8a.sh` is `chain7a.sh` with a mark `KNOWN-FAILS-ALONE` for a known
failure that fails alone too; its known list drops the viewplace fill test (fixed in
`7659a4a8d`/`9dbdf1a6f`) and adds `watch::tests::what_the_kernel_writes_through_is_not_guarded_for_another_view`
and `list::tests::a_list_parked_past_the_bound_gives_its_host_list_to_the_pool`.

**The set** (`combined8-env.txt`, 123 switches, from `combined7-env.txt` by `make_env8.py rest create
census hostlists=pass=0x111c540,pass=0x1353d40`): `~` `VICTORY_MEMORY_ANNOUNCED=1` (was `check`); `+`
`VICTORY_OWN_TEXTURES=observe`; `-` `VICTORY_VIEW_PLACES_CELLS` (2^17 places in sets of four); `+`
`VICTORY_TABLES_REST=1`, `_CHECK=64`; `+` `VICTORY_VIEW_PLACES_AT_CREATE=1`,
`VICTORY_TABLES_AT_FILL_STOP=1`, `VICTORY_VIEW_PLACES_CENSUS=1`; `+` `VICTORY_ASK_CENSUS=1`,
`VICTORY_CARD_UA_CENSUS=1`, `VICTORY_PROOF=1` (counting); `+`
`VICTORY_HOST_LISTS=pass=0x111c540,pass=0x1353d40`, `VICTORY_HOST_LISTS_ORACLE=16`; `+`
`VICTORY_SAVE_AT_CLOSE=1`; timeline and capture folders `tl-combined8`, `frames-combined8`.
Nothing in `VICTORY_AB`.

**Suites (measured, diag profile, one slot each).** On `ef36350dd` (port line and textures merged):
victory-gpu with diagnostics 923 passed, 1 failed (`real_waits_are_recorded_with_who_ended_them`,
**fails alone too**, passed by the known list); plain 799 passed, 1 failed (the viewplace fill
test, passed alone); loader 108 + 2 + 1; hle 196 + 1 + 1; xtask the two known; `go test` ok; build
exit 0; `writers` did not fail. On the run's tip `a832743b8`: victory-gpu with diagnostics **952
passed, 0 failed**; plain **825 passed, 0 failed**; loader 108 + 2 + 1; hle 196 + 1 + 1 (9 ignored);
xtask the two known failures (`repository_passes_policy`, `documented_switches_are_read`); `go
test` ok; build exit 0. No known or flaky test failed on the tip. Two chains before it (on
`7b4824135` and `1ef64f734`) were ended by PID inside their suites, before any build of theirs, to
take `fast/landread`, `fast/nativedesc` `3d56507d2` and `fast/heapbufs` on the coordinator's word;
nothing of theirs was left running, staged or run (the lines are in the chain log).

**Machine turn (measured):** one `--all` entry; build check 0 crates; run 7c's binaries kept as
`victory-36113bba8.exe/.pdb`, `victory-warm-36113bba8.exe`, `victory-play-36113bba8.exe`, each
checked by sha256 (exe `cf5b3b2c...0cd3`); staged `a832743b8` = sha256
`22f8b601cfa6631a48426bd658d14fad01d7221fa3bade698c8ac684f9572a49`, diagnostics text present; plan
83,619 known, 3,273 made before (`94e57b128fdccbc5`), 0 to make, 0 to put in; rest 10:07:28-10:22:32;
probes bands 4-8: cold seconds 1, 1, 1, 1, 1 (band 4 worst 147.8 ms, band 7 worst 146.2 ms: tool
fail; bands 5, 6, 8 passed the tool's one-second verdict): none passed the three-cold-second rule;
run from 10:45:23, world 10:46:32.05, close request 10:49:48.52 (196.5 s after the world), bench
exit 0; frames 1,250 MB, timeline 20 MB, log 36.6 MB. The save at the close: "nothing new to
write: library and early list as on disk"; library files unchanged in size and time.

**Read in the brief's order, stopped at item 4 (measured, `run.log`):**
1. Pool patch: "at most 144 blocks of 128 KiB" at +0x5c5ff62; `count=950272 dynamic=49727
   asked_blocks=216 block_bytes=131072 blocks=144 views_below_pool=360448
   count_is_views_plus_pool=true`. As asked.
2. Device kept: no ERROR line, no removal text, no panic; "no free dynamic descriptor slots" 0
   times.
3. Library `made=0 loaded=3267 dropped_being_made=0 started_early=3274`. Frame lines with draws
   "being made" 3, all before the world (10:45:31, :36, 10:46:02: 342, 79, 1 being made at the
   start screen's 1 draw a frame, 0 dropped).
4. **The checks are not all 0:**
   - **A2's fill check:** 0 in every line but the world's first (10:46:33.2: fills 289 compared, 576
     slots, **bytes 53, resource 53** a frame, binds 204, records 5); 0 from the next second to the
     close.
   - **The view places' check: "another resource" in 150 of 228 lines** ("a place that outlived
     its copy"): 20.5 a frame of 600.5 compared in the world's first second, then 0.1 to 1.4 a
     frame of about 60-280 compared, on and off from 10:46:36 to the close (run 7c: 0 over the
     film). "Twins" and "not made the old way" 0 throughout. The first warning (10:46:27.09, before
     the world) shows a descriptor whose named address differs (`...e5 38 a8 07...` placed against
     `...e5 92 ad 07...` made); only that one is logged, so the views are not named by kind or
     region.
   - **The rest tables' check:** writes 0, binds 0, records 0 — nothing to compare: the outside
     tables' range is **one slot** (`first_slot=341783 end_slot=341784 slots=1`), and every
     outside, sampler and picked figure is 0 over the film. A3's reading expected 124 tables.
   - **The host-list oracle:** lists compared 8,332 (221,107 title calls; host calls 316,658 on host
     lists, 303,776 by the stream), equal 8,114, **with differences 218** (3,080 title calls),
     expected differences at pieces' starts 9; not compared: none. By kind (title calls): ExecuteIndirect
     argument 3 (offset) another value 1,437, argument 2 (argument buffer) names something else 590,
     SetComputeRootShaderResourceView argument 1 510, SetGraphicsRootShaderResourceView argument 1
     424, execute_indirect host calls in number 46, dispatch host calls in number 45, ResourceBarrier
     argument 6 6, dispatch_mesh host calls in number 4. 17 first-of-kind warnings, 8 for pass
     `+0x111c540` and 9 for `+0x1353d40`; besides the indirect ones they name a
     ClearDepthStencilView and an OMSetRenderTargets whose handle differs (pass `+0x1353d40`), a
     SetComputeRoot32BitConstants whose words 11 and 17 differ (float bits, pass `+0x1353d40`,
     `list_in_job=6`), a ResourceBarrier where the stream has a CopyTextureRegion, and draw and
     dispatch calls in another number.

Items 5 on (picture, port line, frame time) are **not read**, as the brief says. The frames, the
dense window and the timeline are on disk for a later reading.

**Named from the module lines (derived):** `VCRUNTIME140.dll` lies at `0x7ffbe50b0000` in this run,
as in run 7's register dumps (landread notes 8), so in this boot `0x7ffbe50caf11` is
`VCRUNTIME140.dll+0x1af11` (inside its `memcpy`, beside landread's `+0x1af42`); that run 6 had the
same base is assumed (same boot not shown). `0x7ff7119bed1c` is not named: our executable's base
moves with each staged binary (`0x7ff6b5290000` here), and run 6's base is in no log.

**Proposed split (no run without the word):** one run of the same binary and set with
`VICTORY_VIEW_PLACES_AT_CREATE` off (the coordinator's order for a failure with it in). If the
places check reads 0 there, the creation path serves places that outlive their copy; if not, the
per-copy validity of `cafebb880` does (run 7c had the global epoch and 0). The oracle's differences
are stage C0's to explain before any picture reading of the host lists: several are addresses each
side may own by design (argument copies, staged descriptor handles), but call counts, a copy
against a barrier and differing root constants are not explained by that.

### 14.1 The rest of run 8, read as a run whose checks failed (evidence for the stages, not results)

On the coordinator's word, read after the stop, without a title run. Readings in
`bench\rootlayout-exe\combined8-readings\` (`linestats.py`, `pairs.py`, `forms8.py`,
`fullcolour.py`, the port line's reader; `card-ua-makers.txt` is run 8's copy of the census table,
kept before run 8a adds to it). Film = seconds since the port line's world instant (10:46:32.054)
up to the close request (10:49:48.52, 196.5 s, 3,588 frames); the dense window's and the full
captures' seconds are `WORLD_MS` and `WORLD_AT`'s. Means of per-second lines are means of seconds
(medians given where the two differ much). Next to each figure, which failed check can touch it:
**P** the places check (a served place naming another resource, 0.1-1.4 a frame), **F** the fill
check (the world's first second only), **O** the host-list oracle (218 of 8,332 lists differ),
**L** the proof's 65,554 warning lines during the film (logging on the asking threads).

**(A) Stage A.**
- Places at creation: asked 7,128 a frame (median), placed 4,031, there already 2,955, not made (no
  host resource yet) 34; **14.0 ms a frame of the title's threads** (median; mean 32.2, the world's
  first second 2,631 ms). The line gives no split by class. P: these are the places the check
  questions.
- Fill line (median; 7c in brackets where the coordinator gave it): fills 6,699, slots named 48,458,
  written from a place 7,119, constant records 4,402, no place 0, place of another epoch 0 (with
  `VICTORY_TABLES_AT_FILL_STOP` a fill stops before writing, so these read 0 by design and the
  reasons move to the fall-backs); fill **21.8 ms** of the title's threads (28.5); binds 13,308,
  **bound as filled 2,029** (499). Fall-backs (median): not filled 6,087, moved 674, no place 1,380,
  place stale 2,022. Port line (means over the film): `tables_at_fill` 2,475.8 against
  `tables_fell_back` 9,007.3 = **21.6 %** taken (7c 4.5 %); by reason not filled 5,165 (57 %), place
  stale 1,885 (21 %), no place 1,238 (14 %), moved 719 (8 %), shader, other, index 0. P (a stale
  place served is counted as taken), F (first second).
- Places line (median): asked 32,943, served by a copy 18,735 (57 %), made and placed 11,144; missed:
  no place 10,956, the epoch moved 3,407, its copy went 0, another view 0; not placed: set full 71, a
  copy went while it was made 8; swept 7,580 stale, 0 unused; copies gone 23.7; the epoch's movers:
  promotions 0.0, other buffers over memory 1.4, texture levels 2.1 (host copies let go 29.8).
  Against run 6 (16,489 asked, 58.7 % served, 25.0 % empty, 7.8 % another epoch, 7.5 % another
  view, 34 moves): "another view" is gone and "set full" is 0.2 %; asked doubled (the makings at
  creation count in it). P.
- Census of the fills' misses (mean a frame; 2,777 missed, 1,591 of them a stale place): by kind
  placed buffer 1,284, texture view 608, unordered buffer 432, buffer view of a resource 339, placed
  texture 21; by region tiled-card 1,098, no address 797, x948a00000-gfx-wc 287, xac2420000-gfx-wc
  222, other 213, res-pool 55, the rest under 35; by age not seen written 2,452, 4 frames or more
  167, same frame 63; by history placed before 1,374, never placed 863, let go stale 426, put out
  for another view 15, let go unused 8. P.
- Outside tables: the range is one slot (341783-341784); `outside_at_write`, `sampler_tables_bound`,
  `picked_bound` and their fall-backs 0. Port line (A): `root_tables_made` 1,673.6 (7c 1,598),
  `own_tables_read` 7,126, `slots_mirrored` 66,049 (7c 48,201), `tables_made` 0, `list_views_made` 0,
  `places_served` 13,733, `places_made` 1,610. Condition (A) line (median): 2,035 descriptors made,
  15,465 copied from places, 0 tables afresh, 8,173 tables hashed (84,392 records).

**(B) Stage B.**
- `watch_asks` 157.1 a frame, refused 11.1; `watch_kib_walked` 334,131 KiB (answered askings only:
  not comparable with runs 6-7c without taking out their refused share); `unwatched_asks` 0;
  `ours_kib_walked` 0 less `arena_kib_walked` 0 = **0**; `announced_partial` 0 since the start and
  since the world; `announced_answers` 3.15 (258 MiB). B1 not zero.
- Ask census since the world (to 10:49:43, 3,446 frames; a frame): submission over
  x948a00000-gfx-wc 117.7 answered (290 MiB), over x900000000-gfx-coherent 20.4 (35 MiB), over
  tiled-card 1.76 refused; memory.rs over gfx-wc 3.77; heap-view refreshes over tiled-card 3.67
  refused; textures over tiled-card 5.54 refused and over gfx-wc 1.24; landings 1.57 + 1.80; seals
  0.15. Answered 146.6 + refused 11.0 agrees with the port line.
- Guards since the world (a frame, attempts / kept / faults): tiled-cpu 54.8 / 54.8 / 34.8,
  x9b6000000-gfx-cached 15.6 / 15.6 / 0, tiled-card 15.3 / 0.0003 / 0, view heap (res-low) 5.5 / 5.5
  / 5.5. Port line: `guard_attempts` 92.0, `guard_blocks` 77.0, `guard_faults` 42.1.
- Proof (counting): `proof_asks` 157.07 = `watch_asks`; `proof_guards` 89.7. First sightings by
  caller and region (of the 65,536 the table holds; 165,194 more overflowed): guards in
  x9b6000000 27,187, guards in tiled-cpu 26,942, heap-view refreshes in tiled-card 4,279, guards in
  tiled-card 4,043, submission in tiled-card 2,659, submission in coherent 136 and gfx-wc 80,
  seals 102, guards in res-low 51, the rest under 30. **No run-end table** (the harness ends the
  process). **The warnings came at about 330 lines a second through the film** (24,851 in its first
  28 s): a cost on the asking threads (L).
- Own heap: lag 0 / 1 / 2 / 3+ frames 62,172 / 6,581 / 0 / 0; locks in the window 0.30 a frame;
  reuses 0. Not taken by the pool (median a frame): card-written 561 refreshes (881 KB copied),
  small refused for another reason 65.9 (203 KB), the rest 0.
- Card-UA census (run 8's table: 281 ways, 668 buffers, 291 s): 11 ways locked, 1 read (92 reads),
  all of the read-back family (`title+0x6ebb35` from `+0x226c559`, `+0x236eeb5`, `+0x35dda04`); the
  other 270 ways 0 locks and 0 reads. `touches_locks` 0, `check_guarding=false` (the mapping cannot
  be guarded: plain reads of the pool unseen); reads are seen only inside the census windows.
- Land check: `loads_inside_unread` **0** (hits 8, all outside an unread buffer: pages shared with
  read-back buffers, by `title+0x501eb50` stores and `VCRUNTIME140.dll+0x1af42` loads returning to
  `victory.exe+0x882270`); "title copies whose source met bytes =1 would leave": no line in the whole
  log, which the code prints only above 0: 0. `landed_unread` 1.26 MB a frame.
- Textures (`observe`): `tex_unannounced` 1.95 a frame (7,002 since the world, 8,345 since the
  start) over 55 addresses: 45 in the tiled heap and locked (Bink's planes: writers
  `bink2scarlett.dll+0x1c365` 14, `+0x1c235` 7, `+0x1c96b` 1, the rest unnamed), **6 in the tiled
  heap and not locked** (0x6cf64c000 176,128 B, 0x52e94f800, 0x5ce002b00, 0x5877be000 by
  `title+0x4f14845`, 0x52dcb8200, 0x72a8edb00 by `title+0x55c773c`), 4 outside it (0x95d340000,
  0x95d380000, 0x95d3c0000 at about 946 changes each, by the write watch path). Of all compared
  changes 4,792 were in the tiled heap. `tex_announced_elsewhere` 689.6 a frame; sources since the
  start: filled 894,852, file_read_end 139,660, unmapping 242,621, pages 217,662, remapped 211,470,
  done 84,902, written 0; locked memory left out 89,244 KiB. For a later `=1` the tiled heap's
  unlocked six are what must be explained.

**(C) Stage C0** (O applies to everything here but the costs).
- `lists_submitted` 216.9, `host_lists_submitted` 35.8, `lists_replayed` 182.4, `calls_replayed`
  24,423. Census (median a frame): host lists on the title's threads 1,163 calls, **20.8 ms** in
  40.0 lists (close 40 calls 5.3 ms, dispatch 46 / 5.4 ms, execute_indirect 99 / 4.5 ms, reset 1.1
  ms); by pass on host lists `+0x111c540` 939 calls 16.8 ms (in 181 of 190 seconds),
  `+0x1353d40` 258 calls 6.5 ms (in the 85 seconds it ran). 7c on the stream: `+0x111c540` 10.4 ms
  on our list threads. Stream on our list threads 194.9 ms (7c 226.8), `+0x657280` 34.5 ms,
  `+0x47df60` 39.8 ms. Host lists at submission 39.8, left out 0.

**Picture** (P and O can touch it).
- Dense window (140 frames, `WORLD_MS` 160.0-171.9 s): card noise at most 2.37 (7c 3.32, 6a 3.36).
  The film runs about 5 s later than 7c's in this clock: run 8's sunset beach at 165.4-168.6 s is
  7c's 159.4-163.1 s, its cards at 169-171 s are 7c's 163-166 s; beach, then the two cards, as in 7c
  (by colour; the pelican card before the beach lies before 7c's window). Frames 4556 (pelican card), 4581 and 4594 (beach) looked at whole.
- **The sunset beach shot is graded otherwise than 7c's and 6a's over the whole shot**: the
  right-hand region reads about 150 / 90 / 46 against 7c's 140 / 91 / 66 (6a the same as 7c), and
  the full captures of that shot 148 / 104 / 69 against 7c's 143.5 / 106 / 86: more orange, less
  blue; by eye the sky and the sand are more orange-yellow. The black sun disc and the black
  streaks on the glint under it are in 7c's frame of the same moment too (an older fault, not this
  run's). Other shots of the full captures agree with 7c's by mean colour within a few levels at
  matching pictures. Shadows of the people on the sand are there in both; the shadow maps and depth
  themselves are not captured.
- Cause of the grade: not shown. The candidates are the two stages whose checks failed: a stale
  place naming another texture (an exposure or grading input), or the host lists of the two passes
  (`+0x1353d40`'s oracle cases include a compute root constant of other value). Run 8a separates
  the first.

**Frame time** (not compared as a result: L and the failed checks): film 21-113 s 56.5 ms (16
intervals; quiet 58.5 over 11), 113-155 s 49.3 ms (8; quiet 49.2), 178 s to the close 35.0 ms (3;
quiet 34.5). Driver background mean 2.8 ms a frame (median 0), busy at 0-16 s and 160-176 s
(dense window).

### 14.2 The split run 8a (`combined8a`; run `20261129-063326-combined8a`)

On the coordinator's word: run 8's staged binary (sha256 `22f8b601...2a49`, checked before the plan
and again before the run), `cache-place`, `combined8a-env.txt` = run 8's set less
`VICTORY_VIEW_PLACES_AT_CREATE` (122 switches; `make_env8a.py`, `run8a.sh`, commit `2f632a1e0`).
Chain log `combined8a-chain\chain.txt`, readings `combined8a-readings\`.

**Machine turn (measured):** plan 0 to make, 0 to put in; rest 10:55:47-11:10:49; probes bands 9-13:
cold seconds 1, 0, 0, 0, 0 (probes 2-5 print NaN reads: no cold second at all, which no earlier
chain shows; not looked into); run from 11:33:26, world 11:34:37.03, close request 11:37:55.23
(198.2 s, 3,687 frames); frames 1,612 MB; the save at the close: nothing new.

**Read in the coordinator's order (measured):**
1. Device kept: no ERROR, removal or panic line; "no free dynamic descriptor slots" 0; pool patch as
   run 8's (216 asked, 144, count_is_views_plus_pool=true).
2. Library `made=0 loaded=3269 dropped_being_made=0`; the one frame with pipelines being made (343)
   is at the start screen, 61 s before the world.
3. **The places check is 0 in every one of its 230 lines** (no warning line); **the fill check is 0
   in every line**, the world's first second included (8,171 fills compared over the lines). The
   host-list oracle: 152 of 5,839 lists with differences (1,815 title calls), not compared none,
   the same kinds as run 8's; 2.6 %, as run 8's 218 of 8,332.
   **So the places made at creation served the places that outlived their copies (and the first
   second's fill differences); the per-copy validity alone does not.**
4. Fill line (median; run 8 / 7c): fills 6,622 (6,699), slots named 47,511 (48,458), written from
   a place 695 (7,119), constant 2,531 (4,402); the fill 10.5 ms of the title's threads (21.8 / 28.5);
   binds 13,121, bound as filled 263 (2,029 / 499); fills stopped at their first slot without a place
   3,995 (2,629); binds 3.8 ms. Fall-backs (median): not filled 5,970, no place 4,886, place stale 742,
   moved 608. Port line: `tables_at_fill` 369.8 against `tables_fell_back` 10,735.9 = **3.3 %** (run 8
   21.6 %, 7c 4.5 %); by reason not filled 4,986 (46 %), no place 4,375 (41 %), moved 716 (7 %),
   place stale 658 (6 %). Without places at creation "no place" is the larger reason again, as the
   stage A agent derived (10.1); per-copy validity took "place stale" from 9 % (7c) to 6 %.
5. Picture: dense window 197 frames, card noise at most 2.34; order pelican card (163 s), sunset
   beach (164-167 s), deer card (168-169 s), shark card (170-171 s), as run 8's and 7c's (shifted by
   about 4 s against 7c in this clock). **The sunset beach is graded as in run 8** (region 146-149 /
   86-89 / 44-47 against 7c's 140 / 91 / 66): the grade difference is **not** from the places at
   creation. What remains of run 8's differences from 7c: the host lists of the two passes (the
   oracle's differences), the merged revisions of the port line, textures (`observe`), the land
   check, the census and the proof, and stage A's other parts. Not separated.
6. Frame time (port line intervals; the proof's 65,554 warning lines are in this run too, so not a
   clean time): film 21-113 s 56.4 ms (17 intervals; quiet 58.2 over 12), 113-155 s 51.6 ms (7; quiet
   51.2), 178 s to the close 35.4 ms (4; quiet 34.0). 7c: 51.3 / 49.4 / 34.7.

**What 8a is a result for** (figures the oracle's differences do not touch): the device and the
library; the places check and the fill check; every stage A figure (the fill, the binds, the
fall-backs by reason, the places line and its census, root tables, slots mirrored), since they are
counted where the title fills and binds, whichever form then records the list; every stage B figure
(askings and their census, guards, the proof's counts, the own heap's check and census, the card-UA
census, the land check, the texture observer), counted at the watch, the guards and the landings.
**Not** a result for: the picture of what the two host-listed passes (`+0x111c540`, `+0x1353d40`)
draw and anything that reads it (the grade of the sunset shot is open); the (C) figures' meaning as
an equal recording; the frame time (the proof's logging, besides the host lists' own cost on the
title's threads).

### 14.3 The second split run 8b (`combined8b`; run `20261129-072221-combined8b`)

On the coordinator's word: run 8's staged binary (sha256 `22f8b601...2a49`, checked before the plan
and before the run), `cache-place`, `combined8b-env.txt` = 8a's set less `VICTORY_HOST_LISTS`,
`VICTORY_HOST_LISTS_ORACLE` and `VICTORY_PROOF` (119 switches; `VICTORY_LIST_CENSUS=1` stays;
`make_env8b.py`, `run8b.sh`, commit `18fce2bbf`). Readings `combined8b-readings\`.

**The probes, and why 8a's read NaN (read in the probe files):** the tool calls a second cold only
while under 10 % of its reads come back in under 50 us. 8a's probe 2 (band 10) had 12.6 % in its
first second and rose to 52 % by its seventh, with the disk reading 170 MB/s throughout: a
**warm file cache**, not a broken probe (bands 10-13 had been read by run 7's probes at 07:27, and
the share climbs inside every probe as it reads its own band again, so no probe of this design
gives many cold seconds). 8b began at band 15 (14 and 15 read longest ago): cold seconds 0, 1, 5,
2, 1 (bands 15, 0, 1, 2, 3; band 1 gave five, p95 not under 10 ms by the tool's verdict); none
passed; run from 12:22:21, world 12:23:30.63, close request 12:26:48.48 (197.8 s, 3,650 frames).

**Read in the coordinator's order (measured):**
1. Device kept (no ERROR, removal or panic line; "no free dynamic descriptor slots" 0); library
   `made=0 loaded=3268 dropped_being_made=0`, the four frames with pipelines being made all before
   the world; **places check 0 in all 233 lines, fill check 0 in all 233 lines** (8,226 fills
   compared). No oracle or proof line.
2. **The sunset beach is graded as in runs 8 and 8a**: dense region 149 / 89 / 46 at 160 s (7c
   140 / 91 / 66 at the same second; 8b's film is back on 7c's seconds), full capture at 163 s
   150 / 106 / 71 (7c 143.5 / 106 / 86). **So the host lists of the two passes did not change the
   grade.** The proof's counting form cannot either (read in `proof.rs`: `refuse_asking` and
   `refuse_guard` count, note and return false unless `trip`; only timing changes). The cause is one
   of the remaining differences from 7c (proposed split below).
3. **One frame of noise over the whole picture**: dense frame 4579 (163.46 s) between frames of
   the deer card (4578 whole, 4580 its background), noise 46.8 over the card's right-hand region
   (the deer card's earlier faulty frames of run 6 measured 19-21); no dense frame of 7c, 6a, 8 or
   8a measured over 3.4. One frame in 143, seen once: what it is (the picture, or the capture's own
   read-back) is not known. Otherwise the dense window is 7c's in content and order at 7c's own
   seconds (beach 160-162 s, deer card 163-164 s, shark card 165-166 s), noise 2.3 at most; the full
   captures agree with 7c's by mean colour at matching pictures but for the beach.
4. **Frame time, clean of host lists, proof logging and places at creation** (port line intervals,
   up to the close): film 21-113 s **55.9 ms** (17 intervals; quiet 56.6 over 14), 113-155 s
   **52.2 ms** (7; quiet 52.4 over 6), 178 s to the close **34.7 ms** (4; quiet 33.4 over 3). Slow
   intervals with a quiet driver: 57.2-62.5 s (84.3 ms, the read census window at 60 s), 88-114 s
   (66-95 ms, the census window at 112 s inside it), 161-166 s (108 ms, the dense window). Censuses
   still on: the read census (in its windows: 0.10 ms a frame of its own work and 4.3 ms setting
   the guards again, over 10 + 20 + 20 frames), the ask census, the card-UA census, the places'
   census of fill misses, the own heap check at level 1, the list census, the texture observer. No line gives the ask, card-UA, places or list census's own cost.
   The fill: 10.7 ms of the title's threads (median), binds 3.1 ms, 4,215 fills stopped at their
   first slot; list threads 202 ms (median) for 27,943 calls.
5. Stage A and B figures repeat 8a's (port line, means over the film; 8 / 8a / 8b):
   `tables_at_fill` 2,476 / 370 / 288; `tables_fell_back` 9,007 / 10,736 / 11,024; not filled
   5,165 / 4,986 / 5,081; no place 1,238 / 4,375 / 4,189; place stale 1,885 / 658 / 812; moved 719 /
   716 / 942; `root_tables_made` 1,674 / 1,584 / 1,627; `slots_mirrored` 66,049 / 72,404 / 73,856;
   `places_served` 13,733 / 16,600 / 16,866; `watch_asks` 157.1 / 152.8 / 152.2 (refused 11.1 / 10.8
   / 10.9); `guard_blocks` 77.0 / 75.9 / 78.5; `guard_faults` 42.1 / 41.8 / 43.9; refreshes 700 / 689
   / 678; `landed_unread` 1.26 / 1.23 / 1.29 MB; `ours_kib_walked` and `arena_kib_walked` 0 in all;
   `announced_partial` 0 since the start in all; `tex_unannounced` 1.95 / 1.98 / 1.98;
   `tex_announced_elsewhere` 690 / 673 / 677; `heap_window_locks` 0.30 / 0.26 / 0.31;
   `lists_submitted` 216.9 / 215.7 / 216.2, `lists_replayed` 182.4 / 192.7 / 215.2,
   `host_lists_submitted` 35.8 / 23.5 / 0.

**Frame time by stretch** (port line intervals up to the close, all intervals; ms):

| run | 21-113 s | 113-155 s | 178 s-close | carried | clean |
|---|---|---|---|---|---|
| 6a | 48.8 | 43.9 | 34.2 | run 6's set less the texture check (own heap, view places, announced check, merged reads) | yes (picture run: dense capture at 160-172 s, outside the stretches) |
| 7c | 51.3 | 49.4 | 34.7 | 6a's + A2 at the fill (pool 144), places at 2^19, own heap check, list census, land check, `SAVE_AT_CLOSE` | yes |
| 8 | 56.5 | 49.3 | 35.0 | 7c's + `MEMORY_ANNOUNCED=1`, textures `observe`, A3, places per copy, places at creation, fill stop, places census, ask and card-UA census, proof, host lists (2 passes) + oracle, landread revision | **no**: stale places, oracle differences, 330 proof lines a second |
| 8a | 56.4 | 51.6 | 35.4 | 8's less places at creation | **no**: oracle differences, proof lines |
| 8b | 55.9 | 52.2 | 34.7 | 8a's less host lists, oracle and proof | yes (censuses on) |

8b against 7c: 4.6 ms and 2.8 ms slower over the first two stretches, the same after 178 s;
measured, not explained. Not the texture observer by its line: texture refreshes on all threads
median 5.8 ms a frame over the film in 8a and 8b (8: 5.0; 7c's whole log 6.2). Not stage A's fill:
10.7 ms of the title's threads against 7c's 28.5. The censuses' own costs are not logged; they
are the first candidates for the 4.6 ms (assumed, not shown).

**Proposed next split (no run without the word):** for the grade, 8b's set with
`VICTORY_MEMORY_ANNOUNCED=check` (7c's form) in place of `=1`, nothing else; if the beach is 7c's
grade again, an unannounced writer of memory.rs's directory or arenas leaves stale bytes on the card
under `=1`. If not, `VICTORY_OWN_TEXTURES` off next (observe takes nothing, but stamps and digests),
then the land check's revision. The noise frame 4579 is to be counted over the same window in that
run; one frame does not name a cause.

### 14.4 The third split run 8c (`combined8c`; run `20261129-081152-combined8c`), the grade, the noise frame

On the coordinator's word: run 8's staged binary, `cache-place`, `combined8c-env.txt` = 8b's set with
`VICTORY_MEMORY_ANNOUNCED=check` in place of `=1` (119 switches; commit `f04bb27b3`). Probes bands
5-9: cold seconds 1, 1, 1, 9, 4 (band 8 gave nine, by the tool's verdict a fail on p95 or a slow
read); none passed. Run from 13:11:52, world 13:13:00.60, close request 13:16:23.73 (203.1 s, 3,662
frames). Readings `combined8c-readings\`.

**Read in the coordinator's order (measured):**
1. Device kept (no ERROR, removal, panic or "no free dynamic descriptor slots"); library `made=0
   loaded=3266 dropped_being_made=0`, the two frames with pipelines being made before the world;
   places check 0 in all 239 lines, fill check 0 in all 239 (8,538 fills compared).
2. The check form: `announced_checks` 6.02 a frame, **`announced_misses` 0 since the start and 0
   since the world**, `announced_partial` 0, `announced_extra` 0, `announced_writes` 0 (memory.rs
   announced nothing in this film, and the kernel found nothing written in the compared askings).
   No miss is named because there is none.
3. **The sunset beach is 7c's grade again**: dense region 140.2 / 91.3 / 66.7 at 160 s (7c 140 /
   91 / 66), full capture at 163 s 141.8 / 104.3 / 84.9 (7c 143.5 / 106 / 86). By the switch alone
   (the only difference from 8b): `=1` gives run 8's grade, `check` 7c's. **But no writer is
   named**: the check found no unannounced write. What `=1` does that `check` does not, read in
   `watch.rs` and `upload.rs`: it answers askings of announced memory from the announcements without
   the kernel, a joined asking over regions side by side included (`Ranges::covers`, portline
   `8a4f6eb1d`); `check` sends those joined askings to the kernel, which refuses them, and asks
   again by halves. The port line shows that difference: refused askings 14.07 a frame in 8c
   against 10.93 in 8b, all else within a few per cent. Whether the halves' answers in `check` carry
   written pages that `=1`'s announcements lack is not counted by any figure (the check compares an
   asking wholly inside one region; a written page there would be a miss, and there are none); a
   derived lead for the port line's agent, not shown.
   **Against a simple cause**: combined2 and combined4 showed the orange grade (full captures at
   157-160 s: 148 / 105 / 69, 150 / 105 / 69) and neither set had `VICTORY_MEMORY_ANNOUNCED` (the
   switch first appears in run 6's set). Over the runs with full captures of the shot: `=1` 3 of 3
   orange (8, 8a, 8b), `check` 0 of 6 (6, 6a, 7, 7w, 7c, 8c), no switch 2 of 4 (2, 4 orange; 3, 5
   not). So the grade follows the switch in this series but has at least one other way in.
   **Which grade is right** (derived): 7c's. It is the grade of 8 of the 12 runs, and in 8b the
   shot's last frame before the cut (dense 4576, full capture at 164 s: 142 / 105 / 82.5) jumps from
   the orange to 7c's grade in one frame: a grading input held stale through the shot and brought up
   to date at the cut, not a drift. What would settle it: the owner's eye against the film (the
   pictures below); or a census of what `=1` answers from announcements where the kernel would have
   reported written pages (a shadow asking in `=1`, counting only).
4. **Noise frames** (frames with picture noise more than five times the stream's median, inside the
   letterbox; full captures by the same measure): dense windows 6a 0 of 168, 7c 0 of 148, 8 0 of 140,
   8a 0 of 197, **8b 1 of 143 (4579)**, 8c 0 of 141; full captures: none in any of the six runs
   (maxima 2.2-3.0 against medians 1.2-1.3). **Frame 4579 of 8b**: every dense frame of every run is
   the window's back buffer (header flag 1: the title's two planes put together by us at the
   present); 4579's picture noise 45.9 against the median 1.50, its letterbox bars exactly 0 (black),
   and it shares no pixel with 4578 or 4580 (4578 repeats 4577 whole; 4580 shares 74 % with 4581). A
   read-back gone wrong would garble the bars with the rest of the buffer; the bars are intact, so
   **the presented picture is the likelier source** (derived). The log at that moment (12:26:14.29)
   shows no device, copy or removal warning; it shows a scene change: the first binds of new mesh
   pipelines in frames 4579 and 4580 and dozens of buffers' host copies moved to card memory in the
   same second.
5. Frame time (port line intervals, up to the close): 21-113 s 58.3 ms (17; quiet 57.8 over 13),
   113-155 s 53.2 ms (7, all quiet), 178 s to the close 35.9 ms (5). The check form asks the kernel
   more (`watch_asks` 159.5 against 152.2; refused 14.1 against 10.9).

**Frame time by stretch (ms; 21-113 s / 113-155 s / 178 s-close):**

| run | stretches | carried | clean |
|---|---|---|---|
| 6a | 48.8 / 43.9 / 34.2 | run 6's set less the texture check | yes |
| 7c | 51.3 / 49.4 / 34.7 | + A2 at the fill, own heap check, list census, land check, save at close | yes |
| 8 | 56.5 / 49.3 / 35.0 | + `=1`, textures observe, A3, places per copy and at creation, censuses, proof, host lists + oracle | no |
| 8a | 56.4 / 51.6 / 35.4 | 8 less places at creation | no |
| 8b | 55.9 / 52.2 / 34.7 | 8a less host lists, oracle, proof | yes (censuses on) |
| 8c | 58.3 / 53.2 / 35.9 | 8b with `MEMORY_ANNOUNCED=check` | yes (censuses on; the check asks more) |

**The censuses, for a time form with all of them off** (read in the code):
- `VICTORY_ASK_CENSUS=1`: writes only the census line (`askcensus::on`); the counts are kept
  either way. Off: no change of behaviour.
- `VICTORY_CARD_UA_CENSUS=1`: fills the maker table and writes `makers.txt` every ten seconds;
  places nothing while `VICTORY_CARD_UA` is unset; its creation and lock hooks stay in with the own
  heap on (`cardua.rs:144`). Off: no change of behaviour. (A later `VICTORY_CARD_UA=1` run reads the
  table: keep the file.)
- `VICTORY_VIEW_PLACES_CENSUS=1`: a census at each fill-time miss; off costs one load of a
  once-read bool. Off: no change of behaviour.
- `VICTORY_LIST_CENSUS=1`: reads the title's pass at every list reset and keeps the census. Off,
  with host lists off: no change of behaviour (host lists need the pass reading; they read it
  themselves when a selection names passes).
- `VICTORY_READ_SITES` with `_CENSUS`, `_WORLD`, `_AT`, `_FRAMES`: guards the pool's pages inside
  its windows (10 + 20 + 20 frames; 4.3 ms a frame setting the guards again there, and the slow
  intervals at 60 and 112 s). Off: no change of what is drawn; the land check (`check`) and the
  card-UA census lose the reads they see. For a time form: off.
- Also checks, not censuses, in the set: `VICTORY_OWN_HEAP_CHECK=1`, `VICTORY_TABLES_AT_FILL_CHECK`,
  `VICTORY_TABLES_REST_CHECK`, `VICTORY_VIEW_PLACES_CHECK` (64 each), `VICTORY_LAND_READ_ONLY=check`,
  `VICTORY_DSTORAGE_MERGE_CHECK=100`, `VICTORY_CARD_COPIES_CHECK=1`, `VICTORY_OWN_TEXTURES=observe`
  (stamps and digests), `VICTORY_MEMORY_ANNOUNCED=check` (asks the kernel). A time form would take
  these off too or say which it keeps.

**Pictures for the owner** (in `bench\rootlayout-exe\combined8b-readings\`): `beach-7c-dense-4712-film162.24.png`
and `beach-8b-dense-4567-film162.25.png` (the same moment by pose, dense frames at full size; the two
full captures at "163 s" are different moments, so the dense pair is given), `noise-8b-dense-4578-before-film163.40.png`,
`noise-8b-dense-4579-film163.46.png`.

## 15. Combined run 9 (`combined9`) and its time form (`combined9t`): phase 1, the scripts

Branch `fast/combined9` from `fast/combined8` `5c59adcaf` (worktree `.worktrees/combined9`, made by
hand). Marks as before: **measured** (in a named run's log or a test here), **read** (in the code
or a script), **derived**, **assumed**. Nothing merged and nothing run in the title in phase 1.

### 15.1 The queue: a waiting `--all` goes first (`8477a20c3`)

**Read** in `tools/bench/cargo_slot.py` (the same copy, sha256 `bd1e88d3d6dc...`, in all 38
worktrees): the script does have an order, by tickets in `queue/` since `3731ad2c5`: a build waits
for benchmark runs that asked before it, and a benchmark run waited for the builds **and** runs that
asked before it. So a run that asked while a line of suites waited stood behind the whole line
(8c's half hour: that rule, not chance; the wording "no order" in 14.4 and the brief is wrong).
Change, interface unchanged (`<cargo args>` or `--all -- <command>`): from its start until it holds
every slot, `take_all` keeps `all-waiting-<pid>-<time>.marker` in the slots folder (its process id
and creation time, written aside and renamed); it waits only for benchmark runs before it; a build
(`take`) does not try for a slot while a marker of a live process exists (`OpenProcess`; a process
of that id with another creation time counts as gone); markers of gone processes and unreadable
ones are removed by the next build that looks. Once the run holds the gate, builds of older copies
of the script wait too (their gate check), so the change acts in every worktree from the moment
the run has the gate; before that only copies with the marker keep off.
**Measured:** `test_cargo_slot.py` 8 tests, 8 passed (the order test turned round: a run goes
before a build that asked first; a live marker keeps a build off free slots; markers of a gone id,
of a reused id and junk are removed). Process test with dummy commands (a Go stand-in `cargo.exe`
that sleeps and logs, in a slots folder of its own via TEMP/TMP; script in the scratchpad): A and B
hold both slots 12 s, build C asks at +1 s, `--all` X at +2 s, a dead process's marker lies there
from the start: new script start order B A **X C** (X 55 ms after A and B ended, C 1.9 s after X
ended), dead marker removed, none left; the old script (combined8's copy) B A **C X**.

### 15.2 The scripts and where they depart from run 8's

| run 9 | from | departures and why |
|---|---|---|
| `make_env9.py` | `make_env8*.py` | one script, two forms (`judged` = run 9, `time` = 9t) from **8b's set** (`combined8b-env.txt`), the brief's base, not from 7's by stages; each phase-2 stage added only when named (`places`, `rest`, `hostlists=`, `textures=`, `proof`, `cardua`, `announced=<judged>[/<time>]`, `land=`), plus `judged:K=V` / `both:K=V` for the start lines and censuses a stage's report asks for (the notfilled census among them, its name not known yet); prints every change against 8b and every switch the time form takes out, with why |
| `chain9.sh` | `chain8a.sh` | own log folder; xtask failures other than the two known are named `XTASK-UNEXPECTED` (8a only printed them); an unexpected failure that passes alone is named `UNEXPECTED-PASSED-ALONE` (8a went on with only an exit line); the queue's tests added |
| `stage9.sh` | `stage8.sh` | keeps run 8's binaries (`a832743b8`, sha256 `22f8b601...2a49`, **measured** now as staged) as `victory-*-a832743b8.*`, each copy's digest checked, and checks `staged-commit.txt` and the kept exe's digest against run 8's; a missing diagnostics text stops (8 warned); the plan of **both** sets |
| `run9.sh` | `run8.sh`, `run8c.sh` | sources changed since the tested commit **stop** the turn (run 8 re-ran only the diagnostics suites inside the `--all` and built even if they failed); **one** read probe after the rest, for the record (8's five took up to 22 min after the rest; none has passed since run 6, and a probe warms its own band: 14.3); two runs, each noted before it starts and never repeated; if run 9's library line counts a pipeline made or dropped being made, a warm, both plans and run 9 once more (`combined9r`), said in the log; 10 min rest and 9t's plan again (the save at close may have written) before 9t; readings of both runs after the last (port line reader, `densenoise.py`, `fullcolour.py` into `combined9-readings`) |
| `turn9.sh` | `turn8.sh` | names only |

**The two forms (read in the code, figures from notes 14.4).** Kept fixed in both: the fill (A2)
with `_STOP=1` and `_BLOCKS=144` (the code's `DEFAULT_BLOCKS` is 144, `tablesfill.rs:60`; 8b's set
does not name it, so this changes nothing), the places, the own heap, `VICTORY_SAVE_AT_CLOSE=1`,
the full captures, the dense capture 160-172 s, the timeline with `VICTORY_TIMELINE_WORLD=1`.
**The time form takes out:** the ask, card-UA, places-miss and list censuses, the port descriptors'
copiers count, the read census with its four companions, the own heap check, the fill, rest and
places checks (64 each), the merge check, the card-copies check, the host-list oracle, the proof,
textures `observe`. **It keeps, and why:** the stages themselves (places at creation, A3, host
lists if named, `VICTORY_CARD_UA=1`, textures `=1` if named, the land rule as `=1`); the per-second
lines `VICTORY_TEXWAIT`, `VICTORY_STREAM_LAG=1`, `VICTORY_DSTORAGE_LINE`, `VICTORY_OWN_BUFFER_POOL_LINES`
(one line a second each; their cost is assumed small, **not measured**; they are in every run since
6a, so 9t stays comparable to 6a and 7c); `VICTORY_D3D12_DRED=light` (likewise); the dense capture
(it lies between the stretches, 160-172 s against 155-178 s, and the picture question needs the
beach shot); the timeline (8 frames at 135 s, inside the second stretch: 8 of about 800 frames, so
the stretch median is not moved by it, **derived**). The announced form of 9t is given at phase 2
(the brief: whichever form does not ask the kernel twice).

**`VICTORY_LAND_READ_ONLY`:** 8b's set has `check`, not `=1` (the brief says "kept from 8b: =1").
`=1` leaves the landings out and checks nothing. For run 9 the script takes `trip` (read in
`landread.rs`: `=1` with the read census marking what is left out; a hit is counted and named and
the buffer's bytes are brought back at the frame's end: "a tripwire, for a check run, not a cure");
it needs the read census, which run 9 keeps. 9t takes `=1`. `land=1` on the command line gives run
9 the brief's form instead.

### 15.3 Concerns about the old code and scripts (whether or not they touch run 9)

- The brief's "kept from 8b's set" names three switches 8b's set does not have:
  `VICTORY_LAND_READ_ONLY=1` (8b: `check`), `VICTORY_TABLES_AT_FILL_BLOCKS=144` (default 144, so
  harmless) and `VICTORY_PORT_DESCRIPTORS_COPIERS=1` (it does not exist on `fast/combined8`: it comes
  with `fast/nativedesc` `86b2e0bb7`, read in `git diff fast/combined8...fast/nativedesc`).
- 14.4 and the brief say the queue "has no order"; it had a first-come order that put runs behind
  waiting builds (15.1).
- `run8.sh`: when sources had changed it ran the gpu, loader and hle suites with diagnostics only
  (no plain gpu suite) inside the `--all`, logged their first result line and **built and ran
  whatever they said**.
- `chain8a.sh`: the xtask step's exit is printed, never judged (a third failure would pass); an
  unexpected test failure that passes alone continues with only its exit line in the log.
- `stage8.sh`: a staged binary without the diagnostics text was a warning, not a stop.
- `run3.py plan` drops every switch beginning `VICTORY_READ_SITES`, `VICTORY_DSTORAGE_LINE`,
  `VICTORY_TIMELINE`, `VICTORY_CAPTURE` from the plan's set: harmless if those switches never
  change which pipelines are planned (assumed, not checked).
- The port line reader's "asked to close" parse (named in the brief) is already fixed: the reader
  matches only `port conditions: world=` and `d4b9bf5be` pins the close and world messages as not
  port lines (read).
- The probe design (14.3): a probe warms its own band, so cold seconds fall within a probe; five
  probes with five-minute rests cost up to 22 min of a machine turn for a verdict no run has passed
  since run 6.
- `run8*.sh`'s quiet wait treats any `victory*.exe` as busy (the installed one too) and gives up
  after 45 min without a run; restartable because the start marker is written later.
- The library line counts "since the start": a pipeline made at the start screen counts as made
  for run 9's repeat rule, which is stricter than the rule (inside the film); kept strict on purpose.
- `densenoise.py` calls a frame noise above 5 times the stream's median: a frame partly noisy can
  stay under it (only whole-frame noise is sure to be found).
- My own change: a marker whose process id now belongs to a process whose creation time cannot be
  read (another user's, protected) counts as alive until that process ends (rare: the id must be
  reused in between).

### 15.4 Phase 2, first part: four merges (no suites, no staging, no title run)

On the coordinator's two messages, in this order, each `--no-ff`, **no conflicts in any**:

| merge commit | tip | note |
|---|---|---|
| `24832fce7` | `fast/owntex` `e7bee5898` | the texture path's revision; run 9 `VICTORY_OWN_TEXTURES=observe` |
| `a0fe4effd` | `fast/hostlists0` `5f069db16` | the oracle's classes and fixes; host lists for the two passes in both runs |
| `dc79b3f12` | `fast/cardua2` `2fabf55a6` | the code of `6bc00c4fb`; `2fabf55a6` adds only `re_notes/cardua2.md` (its suites), so the tip was merged |
| `368ff7b81` | `fast/tablesrest` `449038fb2` | A3's range fix (it carries `fast/combined8` `2f632a1e0`, already in this branch) |

**Hunks git merged by itself (read):** `portline.rs` (owntex's `TexWriterTraps`, cardua2's three
`UaHeap*`, tablesrest's four `Rest*`), `tools/bench/portline/parse.go` (the same figures), `host.rs`
(hostlists0's `close_with` and cardua2's `uaheap::refreshed` call, in different functions). The
`Fig` enum and `NAMES` were compared name by name after the four merges: 126 and 126, in the same
order (a scratchpad script); `FIGS` is `HostListsSubmitted + 1`, so it follows. Nothing built yet.

**`VICTORY_CARD_UA_HEAP=check`'s needs, against 8b's set (read):** `VICTORY_PORT_DESCRIPTORS=1`,
`VICTORY_PORT_CLASSES=1`, `VICTORY_READ_SITES=0x948a00000+0x4fd00000` (the write-combined heap),
`VICTORY_OWN_HEAP=1`: all present, none missing. `make_env9.py`'s `cardua` stage now asserts them and
adds `VICTORY_CARD_UA=1`, `VICTORY_CARD_UA_MB=64` (both forms) and `VICTORY_CARD_UA_HEAP=check`
(judged only). `VICTORY_CARD_UA=1` reads the table at its first lookup whether the census is on or
not (`cardua.rs` `makers()`), so 9t keeps the 270 ways.

**The census table (measured, files read):** the cache's `cache-place\card-ua\makers.txt` is no
longer run 8's alone: header `seconds 1183 runs 4` (runs 8, 8a, 8b, 8c), written 13:17 UTC at 8c's
end, against run 8's copy in `combined8-readings\card-ua-makers.txt` (`seconds 291 runs 1`). Both
list the same 281 ways, the same 11 with locks (all of `+0x6ebb35` from `+0x226c559`, `+0x236eeb5`,
`+0x35dda04`) and the same one read way (92 reads in 8, 379 over the four); only counts grew. So the
270 never-locked, never-read ways hold over four runs; the file is left as it is (the code reads that
one; nothing is copied into the cache).

**`VICTORY_TABLES_REST_CHECK`:** `re_notes/tablesrest.md` section 10 names no value; line 219 defines
it as every n-th outside slot made the old way too. Run 9 keeps 8b's 64.

### 15.5 The fifth merge: `fast/landread` `7900451b4`, and the census table

Merge `fast/landread` `7900451b4` (one commit over the merged `a95b914c6`), `--no-ff`, **no
conflict**; git merged `port_classes.rs` by itself. **How it fits `fast/cardua2` (read):** landread
adds `Kind::copied`, `title_copied`/`book_copy` (bounded first by the lowest and highest address a
buffer with unordered access was made at), `copied_unseen` for its report, the rule's exclusion of
copied ways (`port_classes.rs` about 1383), and folds `copied` into the fourth field of
`ways_unordered()`. cardua2's `census_write` (`cardua.rs` 224-240) writes that field as the table's
"reads" column (`with_run` adds this run's rows to the table it began with), and `listed()` (473)
lists a way only with locks 0 and reads 0. No line of either was changed by the other; the meaning
of cardua2's "reads" column now includes copies, which is what both agents intended.

**When copies are booked (read, `landread.rs` 487-506):** `booking()` is `check`, `trip`, or the
card-UA census on. So run 9 (`trip`, census on) books them; 9t (`=1`, census off) does not.

**Which table `VICTORY_CARD_UA=1` decides by (read):** the one `makers()` reads at its first lookup
(`cardua.rs` 198-217), once. In run 9 that is the cache's table as the four earlier runs wrote it,
without the booking (15.4); the decision is not rebuilt during the run. So in run 9 the ways the
title copies out of are still among the 270 and their buffers go to the pool, and those copies read
the mapped card memory. **The "touches" figure does not count them** (read): `touches_locks` counts
the title's locks of pool buffers (`cardua.rs` 966), `touches_check` faults only with
`VICTORY_CARD_UA=check` (1027) and is "-" with `=1`; no counter sits at the `memcpy` wrapper for pool
buffers. What run 9 does show of them: landread's new line naming ways copied but never seen read
(`copied_unseen`, with their copy counts), and the census rows its table writes.
**The order of the runs:** run 9's census rewrites `makers.txt` every ten seconds with the copies
as reads, so 9t (and a repeat 9r) would read another table than run 9 and place differently.
`run9.sh` therefore (copies inside `cache-place\card-ua`, each checked by digest): keeps the table
as `makers-before-run9.txt` before run 9; before a repeat, keeps run 9's as `makers-after-run9.txt`
and puts the starting table back; before 9t, keeps the judged run's as `makers-after-judged.txt`
and puts the starting table back (`CARD_UA_TABLE=new` gives 9t the judged run's table instead);
after 9t, the judged run's table goes back into `makers.txt`, so later runs decide with the booking.

### 15.6 The sixth merge: `fast/heapbufs` `81bc1d7e5`

Merge `fast/heapbufs` `81bc1d7e5`, `--no-ff`, **no conflict** (git merged `parse.go` by itself).
It brings the silent counting form of `VICTORY_PROOF` (`proof.rs`: rows by caller or guard and
region, written at the close request and at a normal exit) and the port line's
`submissions_asking` (`watch.rs`). **Checked after the merge (read):** the `Fig` enum and `NAMES`
127 and 127 in the same order; the Go reader's `Figs` and `NAMES` name the same 127 figures.
`make_env9.py` needs no change: the `proof` stage puts `VICTORY_PROOF=1` in run 9, and
`VICTORY_ASK_CENSUS=1` comes from 8b's set; the time form takes both out.

### 15.7 The seventh merge: `fast/pool0` `64e838804`

Merge `f372252dd`. **Conflicts in three files, each two additions at the same place, both kept
(ours first)** with a scratchpad script that refuses anything but pure additions: `host.rs` (the
batch refresh: cardua2's `uaheap::refreshed` beside pool0's `pool0::refreshed`), `portline.rs` (the
`Fig` enum and `NAMES`: cardua2's three `UaHeap*` beside pool0's nine) and the reader's `parse.go`
(the same figures). After it (read): `Fig` and `NAMES` 136 and 136 in the same order; the reader's
figures and `NAMES` name the same 136; `parse_test.go` checks the line's count against `len(Figs)`,
so it follows. pool0 adds **nine** figures, one more than the brief listed: `struct_pages`.
`struct_misses` is in the reader's `RunRule` and in its B1 verdict (`parse.go` 12, 311).

**`asking_submissions` (pool0) and `submissions_asking` (heapbufs) are not one figure (read):**
pool0's counts at one call site, the submission's own asking before `watch::ask_once`
(`host.rs` 6700, `pool0::submission`), with the census on and any range; heapbufs' counts inside
`ask_once` for every caller whose census tag is "submission" with any range, and `unless_tagged`
gives that tag to an untagged caller, so the six other callers of `ask_once` (`host.rs` 6521,
6531, 13119, 13498; `watch.rs` 5133, 7059) count too when they come untagged, while the main site
does not count when it runs under another tag. They agree only where the main submission is the
only asker. Both kept for run 9; their difference in run 9 is the share of the other askers.

**Switches:** `make_env9.py`'s new `pool0` stage asserts `VICTORY_PORT_CLASSES=1` and adds
`VICTORY_POOL0_CENSUS=1` and `VICTORY_STRUCTURE_MEMORY=check` to run 9; the time form takes both
out. A trial set of the stages merged so far: run 9 128 switches, 9t 107.

### 15.8 The eighth merge: `fast/notfilled` `1b390f24f`

Merge `3ca134cb7`. **Conflicts:** `portline.rs` (enum and `NAMES`: tablesrest's four `Rest*` beside
notfilled's three `NotFilled*`) and `parse.go` (the same), pure additions, both kept; `parse_test.go`:
two new test functions met in the middle of their bodies and shared their closing lines, so keeping
both sides as they stood would not compile: both functions kept whole, one after the other, each as
its branch has it (a scratchpad script took them from each side's blob). After it: enum and `NAMES`
139 and 139 at the same positions (notfilled spells `notfilled_*` for `NotFilled*`, which my
checker's snake-case rule flags; the positions agree), the reader names the same 139, `go vet`
clean (not `go test`: that is the chain's). `make_env9.py`: stage `notfilled` puts
`VICTORY_NOT_FILLED_CENSUS=1` in run 9; the time form takes it out (trial: 129 / 107).

**The two readings of the outside objects (read in `notfilled.rs` 150-250 and `tablesrest.rs`
180-375):** both read the same 124 pointers (`image+0x7650d90 + 16 id + 8 buffer` is `+ 8 i`), skip
null ones, take the layout at `[object+8] & ~3`, its slot count as the u16 at layout `+8` and the
table at `[object+0x10]`, and wait for the byte at `image+0x765118c` to be 1. So their start lines
must print the **same count of tables and the same first slot**. They differ by design in the end
slot: notfilled prints the last table's end (`title slots lo to hi`), tablesrest prints the
allocator's end `[image+0x75e7c28]` and, beside it, `next_free_slot` from `[image+0x75e7c20]`;
expected notfilled's `hi` at or below tablesrest's `next_free_slot`, at or below its `end_slot`.
Their checks differ: code windows (notfilled: the getter `+0x4fd29c0`, the set-up store
`+0x1a0deec`, the setter `+0x4fa8620`; tablesrest: `+0x5cabe50`'s span code, the set-up loop
`+0x1a0ddfa`, `+0x1a0dee4` (which holds the same seven bytes of the store at `+0x1a0deec`),
`+0x156c1c0`) and rules (notfilled: tables on 32 bytes, inside the heap, no two overlapping;
tablesrest: tables on 0x80 bytes, the next free handle between the last table and the end, the range
below the pool). So one can be ON while the other refuses; each start line says why. **A concern:**
notfilled reads the objects, layouts and tables with plain `read_volatile` after a plausibility test
of the address, where tablesrest reads through `host::read_into`, which survives a fault; a
plausible but unmapped pointer would fault in notfilled's reading.

### 15.9 The ninth merge: `fast/ownheap` `1bf4844f5`

Merge `d3aefdbd1`. **One conflict**, `portline.rs`'s `line()`: pool0's call of its close-request
rows (`if when != "every five seconds"`) and ownheap's `named_line(when)` (which leaves out every
`when` beginning "every" itself) at the same place, and ownheap's new `world_frames()` after the
function; both kept, ours first; the shared closing brace closes `world_frames()` (read). No figures
added (139 and 139). **Merged by git, read:** `cardua.rs` (ownheap's `refuse` hook naming the
refusal by `REFUSAL_NAMES`, its `asking(object)` in `allocating` after `object` is bound, and
`only_processor_writes`), `port_classes.rs` (`MadeAt`, `made_at_processor`), each in a place of its
own. **The heap form's name:** cardua2's `Refusal::HeapCheck` is named "the heap form's check
(VICTORY_CARD_UA_HEAP=check)" in `REFUSAL_NAMES` (`cardua.rs` 285, chosen at 813), so ownheap's
refusals-by-maker table shows that name for those buffers. **A concern:** `made_at_processor`
reports a way's `reads` without landread's `copied`, while the census table's "reads" column now
holds both (15.5): the by-maker rows can show reads 0 for a way the title copies out of.
**Switches:** nothing new for run 9 (the naming is on with `VICTORY_OWN_HEAP=1` in diagnostics
builds, `named.rs` 49-52); 9t gets `VICTORY_OWN_HEAP_NAMED=0` (trial: 129 / 108).
**Carried into the reading:** the census of what the pool left counts every write-combined region,
`0x948a00000` (the heap) and `0xac2420000` (1,795 MB); run 8's "card-written 561, small 65.9" are
sums over both; for the heap alone the account's rows (393.5 refreshes a frame in run 8).

### 15.10 The tenth and eleventh merges: `fast/nativedesc` `3d129a6a1`, `fast/portline` `89e1289ab`

**nativedesc**, merge `6b1af820e`, **no conflict**.
`shadow.rs`: only cardua2 changed it before (one hunk near 4920), nativedesc's four hunks lie at
7208-7256: apart. `unregister` now marks the copy gone for the places and then calls
`landread::released`, both kept, in that order (read). `port_descriptors.rs`: the merged `memcpy`
wrapper reads in order landread's bring-back, cardua2's `uaheap::copy_out`, then nativedesc's
marking of the view heap's slots (every slot outside the pool) and the copiers' count (read).

**portline**, merge `9fce31711`. **Conflicts, not pure additions:** both pool0 and portline
lengthened the whole-run rule: `RUN_RULE` in `portline.rs`, its test's line tail, `RunRule` and the
B1 verdict's figures in `parse.go`. Resolved as the union in one order: `unwatched_asks`,
`announced_partial`, `announced_misses`, `tex_unannounced`, `struct_misses` (pool0), `announced_late`,
`announced_early` (portline); the test asserts the line now ends with the last three in that order.
No Go test depends on the order (`cut_test.go` checks one name's membership). After it: enum and
`NAMES` 143 and 143 at the same positions (portline adds `announced_joined_checks`, `announced_late`,
`announced_early`, `announced_writers_caught`), the reader names the same 143, `go vet` clean.

### 15.11 The sets as written and the turn's rules

`make_env9.py ... places rest hostlists=pass=0x111c540,pass=0x1353d40 textures=observe cardua proof
pool0 notfilled land=trip announced=check/1 both:VICTORY_CAPTURE_WORLD_ALSO=2690,2700,2785,2800`:
`combined9-env.txt` 132 switches, `combined9t-env.txt` 110, `combined9tn-env.txt` 109 (9t without
`VICTORY_VIEW_PLACES_AT_CREATE`). Cross-checked against the coordinator's list item by item: all as
decided. `VICTORY_PORT_CLASSES=1` stays in 9t: without the class table `port_classes::unread_runs`
answers nothing (`ANY` false), so `=1` of the land rule would leave nothing on the card (read).
**`VICTORY_CAPTURE_WORLD_ALSO` (read in `capture.rs` 19-50, 58-110):** frames counted from the
capture's world (the first frame of 500 draws or more), each saved and its operations written to
`frame-<n>-ops.txt` (every draw, dispatch, copy and upload with its pipeline, root views, table
entries by kind and address, the first words of constant buffers): what a diff of inputs needs. Its
cost is those frames only: the list check per operation runs in every run with
`VICTORY_CAPTURE_WORLD` already. The capture's world is the port line's world frame (8b 1760 against
1759, 8c 1735 against 1734, measured from the ops files and the logs), so 2690-2800 covers the shot
in both runs' clocks; in both runs.
**9t's form chosen after the judged run:** `checks9.py` reads the places check ("bytes differed,
twins differed, another resource, not made the old way"), the fill check ("bytes, resource, not
made, records"; "binds" is the number compared) and the cases line (printed only when a case
exists, `viewplace.rs` 1086-1117); any difference or a cases line, or no check line, gives 9tn.
Tried on old logs (measured): run 8 exit 1 (150 of 228 places lines with "another resource", the
fill's first-second line), 8c exit 0 (239 lines, 8,538 fills compared). Either label counts as the
time form started; the card-UA table is restored for either.
**Known list:** `watch::tests::a_refresh_leaves_open_what_the_kernel_is_writing` added (portline's
second timing-dependent test; `a_block_just_written_rests` was on it); each is run alone once.
**How the turn is started:** `turn9.sh`'s two steps as two background tasks, `chain9.sh`, then
`cargo_slot.py --all -- bash run9.sh` (what `turn9.sh` runs), because one task could pass the tool's
two-hour limit (run 8: chain 9-67 min, machine turn 43 min; run 9 adds a run and maybe a repeat).

### 15.12 The chain on `d1bb5fdca`: stopped before the build (measured, `combined9-chain\chain.txt`)

14:10:51-14:17:47 UTC. victory-gpu with diagnostics **987 passed, 1 failed** (50 ignored): the known
`timeline::report::tests::real_waits_are_recorded_with_who_ended_them`, which **failed alone too**
(`KNOWN-FAILS-ALONE`; run 8's chain had the same). victory-gpu plain: **did not compile** (exit 101,
no test named): `error[E0433]: cannot find capture in crate` at `crates\victory-gpu\src\viewplace.rs:920`
(`let world = crate::capture::world_began().is_some();` in `note_case`), the module being
`#[cfg(all(windows, feature = "diagnostics"))] mod capture;` (`lib.rs` 32-33). The line is
`fast/nativedesc`'s own (`dd367b8d6`, present at its tip `3d129a6a1`), not a merge hunk: every build
without diagnostics fails. **Fix `78f8ca89b`, mine on the coordinator's word (the one exception to
not touching a stage's code):** the line under `#[cfg(all(windows, feature = "diagnostics"))]`, and
`let world = false;` under its negation (a build without diagnostics has no world clock there: the
cases' "since the world" reads 0); run 9's binary is a diagnostics build, so its figure is unaffected.
`fast/nativedesc` itself still carries the fault. loader 108 + 2 + 1 passed; hle 1 + 196 + 1 passed (9 ignored); xtask the
two known failures only; the queue's tests 8 of 8; `go test` of the reader ok. The chain's rule (an
unexpected failure: no build) stopped it: no build, no staging, no `run9.sh`. Not fixed here (a
stage's code, not a merge hunk).

### 15.13 The second chain, the machine turn, runs 9, 9r and 9t (measured unless marked)

**Chain on `336b00c46`** (14:19-14:35 UTC): gpu with diagnostics 987 passed, 1 failed
(`real_waits_are_recorded_with_who_ended_them`, fails alone too: it panics at `report.rs:1235`, the
assertion that a recorded stack names the test's function; the 20 ms work and the waker assertions
before it passed, so no wait is at fault; the stacks name only the runner's closure, likely the
release-inherited `diag` profile inlining the test (derived)); gpu plain 859 passed, 0 failed;
loader 108 + 2 + 1; hle 1 + 196 + 1 (9 ignored); xtask the two known; queue tests 8/8; `go test` ok;
build exit 0.
**Turn** (one `--all`, 14:37-15:30 UTC): run 8's binaries kept as `victory-*-a832743b8.*`, each by
digest (exe `22f8b601...2a49`); staged `336b00c46` sha256 `1d88eb9976022148ebeb80388dfa9c444691fea2ea47c64ad0d0353ff6acc28c`,
diagnostics text present; plans of the three sets 0 to make, 0 to put in; rest; one probe (band 10,
1 cold second, the tool's verdict true). **Run 9** (`20261129-095346-combined9`): library `made=0
dropped_being_made=26`, every drop before the world (frame lines 14:53:56-14:54:37; the world
14:54:59.61), so by the brief's rule a result; by my stricter rule a warm (nothing to make) and
**run 9r** (`20261129-100919-combined9r`; world 15:10:30.60, close request 15:13:48.74, 198.1 s,
2,843 frames; `dropped_being_made=1`, before the world). **A fault of `run9.sh`:** the repeat used run
9's set and so run 9's capture and timeline folders; 9r's 651 files were moved to `frames-combined9r`
and its timeline to `tl-combined9r` by file time (9r's from 10:09 local); run 9's dense stream and
timeline were overwritten (lost); its 135 full captures stay in `frames-combined9`. `checks9.py` on
9r: places 0 in 225 lines, fill 0 in 225, no cases line, so **9t ran with places at creation**
(`combined9t`, `20261129-102447-combined9t`, world 15:25:54.50, 197.0 s, 2,839 frames,
`dropped_being_made=0`). The card-UA table: 9r and 9t began with `makers-before-run9.txt` (four runs);
the cache now holds 9r's (`seconds 1483 runs 5`).
**9r, read in the coordinator's order:**
- Device kept in 9r and 9t: no ERROR, panic, removal, "no free dynamic descriptor slots".
- Checks: places 0, fill 0, cases none; A3's check 0 differing records over 225 lines (17,069 writes,
  3,790 binds compared; one warning at 15:14:01, after the close request); card copies 0/0/0; merge
  check 2,199 compared, 0 differed, 0 failed; own heap lag 268/139/0/0, `heap_window_reuses` 0,
  `heap_window_locks` 0.31 a frame (by design); land `loads_inside_unread` 0, `hits` 0, `lost` 0;
  `announced_misses`, `_late`, `_early`, `_partial`, `_extra` 0 since the start,
  `announced_joined_checks` 3.27 a frame, the close table "misses ... none"; `ua_heap_differences` 0;
  `struct_checks` **0** and `struct_misses` 0 (memory.rs never asked inside the block
  `0x964b64700+0xfa00000` in this film: its asking rows lie at 0x95ae1-0x95d9f); oracle 58 of 2,930
  lists differ (2.0 %); **`touches_locks` 0.71 a frame, not 0**; `tex_unannounced` 1.85 a frame
  (5,251 since the world), tiled "not left out" 4.
- (A) a frame: `tables_at_fill` 1,333 against `tables_fell_back` 9,074 (12.8 %; 8: 21.6, 7c 4.5);
  fall-backs no place 900, place stale 1,280, moved 2,815, outside 4,079, not filled **0** (run 8
  5,813); `notfilled_*` 0; `outside_at_write` 1,074; `rest_outside_seen` 9,766, `rest_samplers_seen`
  0, `rest_picked_seen` 0, `rest_pool_asks` 0.13; `root_tables_made` 1,674; `slots_mirrored` 80,037;
  `places_served` 15,593. Start lines: A3 ON, 124 tables in slots 327,680 to 341,784 (14,104 slots,
  `next_free_slot` 341,783, pool 360,448); notfilled 124 tables of 62 of 62 ids, 327,680 to 341,783:
  the two readings agree. A3's line (means): outside binds 5,670, bound as written 1,043 (18 %), fell
  back moved 2,552 (45 %), place stale 1,261, no place 815; written by our device 4,845 slots, from a
  place 2,084, no place 1,604, stale 965; 7.1 ms of the title's threads. Places: asked 53,755, served
  20,581, made 29,861; missed no place 23,274, **epoch moved 9,572** (run 8 3,407); movers: promotions
  0.05, buffers over memory 55.1 (over a window 35.8, released with their copy 19.2), texture levels
  8.6. Creation: asked 7,317, placed 4,456, there 2,764, 33.0 ms mean / 17.0 ms median of the title's
  threads (run 8 median 14.0). Copiers: `title+0x378fb` 3 calls 288 bytes since the start; the
  fallback still found 40 untold view records in the film (last slot 330,472, writer
  `VCRUNTIME140.dll+0x1af11` by run 8's base): the guard's check-only condition is not met.
- (B) a frame: `watch_asks` 79.8, refused 11.6 (8c 14.1); since the world, answered: submission over
  the heap 36.6 (run 8 117.7), coherent 18.0, ours 6.5; memory.rs 3.5; texture 1.25 (heap); refused:
  texture 5.5, heap-view refresh 3.8, submission 2.2 (tiled-card); `submissions_asking` 12.01 and
  `asking_submissions` 12.01 (equal in this run); guards attempts/kept: tiled-cpu 56.2/56.2,
  0x9b6000000 17.7/17.7, tiled-card 13.8/0.01, view heap 5.75/5.75; own heap by region (last second):
  heap card-written 65.5, small never card-written 3.5; `0xac2420000` 227.7 and 6.5; by maker over the
  film heap card-written 77.1 a frame (run 8 393.5), refusals by row: the heap form's check 27, the
  title's other allocator 12, too few ended 9, size 2. Card UA: pool used 82 MB, made by "listed" 0.026
  a frame; **`touches_locks` 0.71**, the eight named all one buffer `0x1f0c96dea00+0x3598` of way
  `+0x226c559` flags 0x1c8d made empty, which the old table shows 12 made, 12 locked (not listed;
  which rule took it, not shown). The 5 ways copied but never seen read are all of `+0x236eeb5` and
  had locks in the old table: none was among the 270. Land (trip, means): left on the card 12.9 MB
  a frame (port line), brought back 0.077 times (a title write 0.068, the title's lock 0.007, released
  0.002, a title memcpy 0), 0 failed; tripwire hits 0. Pool 0: block known; refresh rows 49
  (read-back family's card-copy heap-view refreshes lead); `pool0_submissions` 6.61, `pool0_only`
  1.32. Proof: 0 lines in the film, 21 rows at the close request. `ask_submission` 61.1 (all regions).
- (C) a frame: lists 216.5, replayed 200.1, host lists 16.4; census medians: host lists on the
  title's threads 1,356 calls 19.3 ms in 12.4 lists; per call: close 24.8 us (run 8 132), execute_indirect
  60.6, dispatch 96.6, dispatch_mesh 63.5, reset 46.8, draw 36.2; pass `+0x111c540` 1,101 calls 15.7 ms,
  `+0x1353d40` 317 calls 6.4 ms (64 s); stream on list threads 225.5 ms for 27,128 calls. Oracle by
  kind (title calls): root SRV argument 1 another value 401 + 8 + 5 + 3 + 3, host calls in number
  48 + 6 + 5 + 2 + 1, a texture upload on one side only 46 + 6 + 5 + 2 + 1, ResourceBarrier argument 5
  3, CopyBufferRegion argument 3 1; mapped: a table's constant buffer 226,845, indirect arguments
  54,013, target views 5,051, cleared views 912, our root-constant words 896; own work unlike: the
  stand-in for the indirect light 8; by list: `+0x111c540` list 0 42 of 520, `+0x1353d40` list 0 13 of
  167.
- Picture: cards whole and in the order of 7c (marlin card, beach, cards) about 6 s later in this
  clock; noise frames 0 in 9r's 109 dense frames and 9t's 131; full captures at most 2.42 / 2.38.
  **The beach**: dense region 9r 147/88/46 (orange), 9t 140/91/67 (7c's 140/91/66); full captures run
  9 148/104/68, 9r 148/103/68, 9t 143/106/86 (7c 143.5/106/86). So the new check (=1's flow) gave the
  orange grade and `=1` gave 7c's: the grade does not follow the switch. Sun disc and glare black in
  both, as in 7c. The ops captures (2690-2800 frames after the world) fell at film 188-196 s in both
  runs (this build is slower than 8b/8c): no input of the beach was captured, no diff.
  Pictures: `combined9-readings\pictures\` 9r-4020 (beach), 9t-3989, 7c-4700, 9r-3966 (the marlin card).
- Frame time (port line intervals; ms): run 9 61.8 / 53.1 / 39.1; **9r 71.0 / 62.4 / 48.2**; 9t 69.5 /
  61.6 / 47.6. Load outside our process similar in all (1.2-2.2 processors, as 8b, 8c, 7c). **Runs 9
  and 9r are the same binary and set and differ by 9 ms a frame in every stretch**: not explained
  (run 9 came after a 15 min rest, 9r and 9t after 10 min and a warm that made nothing; the library's
  slow list grew 849 → 850 → 854). 9t against 9r: censuses and checks off gain about 1 ms.

### 15.14 The rest of run 9's reading (logs on disk; measured unless marked)

**1. The frame time.**
(a) Library (`cache-place\pipelines`, the chain log's states and the files now): `host-pipelines.bin`
300,948,748 bytes, written 2026-11-28 16:22 local, unchanged before 8c and after run 9, the warm,
9r and 9t. The early list 3,272 lines, 108,008 bytes in all states, but rewritten (same size)
during the start of run 9 (14:54:26 UTC, 33 s before its world) and of 9r (15:10:03, 27 s before);
not in 9t; `known-*`, `warm-*` unchanged since 11-28. The slow list 849 → 850 (run 9) → 854 (9r),
9t none. The warm wrote nothing (`warm-after9.txt`: 0 made in 1 s, 0 disk reads, 0 disk writes).
(b) The driver's background (the port line reader's per-interval figure, ms of the driver's threads
a frame, frame-weighted by stretch; busy = 1 ms or more): 8c 0.29 / 0.00 / 0.00 (busy 4 of 17, 0 of
7, 0 of 5); run 9 0.36 / 0.00 / 0.25 (3/17, 0/7, 1/4); 9r 0.36 / 0.00 / 0.23 (2/17, 0/7, 1/4); 9t
0.29 / 0.00 / 0.00 (3/17, 0/7, 0/4). Quiet in all four alike. Load outside the process (the
streaming line, processors): 9 1.45 / 1.27 / 1.84, 9r 1.54 / 1.19 / 2.25, 9t 1.58 / 1.54 / 2.21, 8c 1.38
/ 1.39 / 1.44.
(c) The timeline (8 frames at film 135 s, `threads, per frame` summed by group, `tlgroups.py`):
frame 8c 55.7 ms, 9t 56.6, 9r 75.5. Running a frame: the title's threads 166.7 / 218.6 / 220.7 (8c /
9t / 9r); list threads 163.4 / 130.0 / 141.4; submission 26.2 / 27.3 / 33.9; landing jobs 36.0 / 24.0 /
32.0; aside 25.5 / 22.6 / 21.7; streaming 35.9 / 41.9 / 37.6. Our spans on the title's threads: tables
at fill 5.4 / 17.7 / 33.2, a view written into a descriptor slot 3.2 / 14.2 / 21.8, list calls (host
form) 0 / 18.5 / 18.5, the title's Present 9.0 / 5.2 / 15.7. **What it cannot show:** these 8 frames
are not slower in 9t than in 8c, so they do not place the stretches' 9-13 ms; no timeline covers the
first or the calm stretch, and none covers run 9.
(d) On the title's threads, a frame over 9r's film (median, mean in brackets), against 8c: the fill
19.0 (19.7) ms (8c 11.3) and its binds 8.1 (10.9) (8c 3.3); places at creation 17.0 (33.0) (8c none);
host-form calls 19.3 (8c none); A3's writes 6.7 (7.1) (8c none); the land rule's bring-backs 0.135 ms
mean (0.077 times); the pool's mapped reads: the heap form's `streamed_ms` 0.002, `touches_locks` 0.71
locks (no milliseconds counted for them). Sum of the measured ones ≈ 70 ms against ≈ 15 in 8c, which
matches the timeline's +52 ms of the title's threads running; whether those threads bound the frame
the logs do not say (derived).
(e) **Verdict:** 9r's and 9t's times were taken with the driver quiet and the library unchanged, but
the same binary, set and library gave 61.8 / 53.1 / 39.1 ms in run 9 and 71.0 / 62.4 / 48.2 in 9r, so
the build's time is not yet a result: it must be taken again, at least twice, before one figure is
named.

**2. The missing parts (9r, a frame unless marked).**
(A) `tables_made` 0, `root_tables_made` 1,674.3, `list_views_made` 0, `slots_mirrored` 80,037.2,
`own_tables_read` 7,017.1, `outside_at_write` 1,074.4, `rest_outside_seen` 9,765.6, `rest_picked_seen`
0, `rest_pool_asks` 0.13. The not-filled census: every figure 0 over the film (it counts binds that
fall back as not filled, and there are none with A3's range), so it says nothing of how often one
outside table is bound or how old its first slot's write is.
(B) Ask census since the world (2,843 frames; answered / refused a frame): submission: heap 36.6 / 0,
coherent 18.0 / 0, ours 6.5 / 0, tiled-card 0 / 2.22; ahead: heap 0.44 / 0, `0xac2420000` 0 / 0.11;
memory.rs: heap 3.46 / 0; refresh_heap_view: tiled-card 0 / 3.78, coherent and heap 1 each in all;
landing: coherent 1.37, heap 0.53; seal: coherent 0.05, heap 0.01; texture: heap 1.25 / 0, tiled-card
0 / 5.50; other: tiled-card 0 / 1 in all; refresh_table, refresh_other, ahead over tiled-card:
refused only before the world. Guards since the world (attempts / kept / faults a frame), 9r against
run 8: tiled-cpu 56.2 / 56.2 / 33.0 (54.8 / 54.8 / 34.8), `0x9b6000000` 17.7 / 17.7 / 0 (15.6 / 15.6
/ 0), tiled-card 13.75 / 0.008 / 0 (15.3 / 0 / 0), view heap 5.75 / 5.75 / 5.74 (5.5 / 5.5 / 5.5);
`guard_blocks` 79.6 (77.0). Own heap: by region in 15.13; by maker, sums: heap card-written 77.07 a
frame (558 MB asked, 398 KB copied a frame), never card-written small 3.77, bigger 0.00;
`0xac2420000` card-written 199.29 (nothing copied), small 22.43. The heap's 33 rows are in
`combined9-readings\close-request-combined9r.txt` (in full); the largest card-written rows:
`+0x1d47e2e` flags 0x1505 1-16 MiB 9.75, `+0x226c559` 0x168d 64 KiB-1 MiB 8.05, `+0x1d47e2e` 0x1685
6.63, `+0x5701e63` 0x1385 above 16 MiB 5.93, `+0xcc4112` 0x1685 4.60, `+0xcc4148` above 16 MiB 3.87;
refusals summed: the heap form's check 27 rows, 55 buffers, 112,417 KB; the title's other
allocator 12 rows, 7,727 buffers, 18,120 KB; too few of its way ended 9 rows, 72 buffers, 1,107 KB;
size 2 rows, 2 buffers, 70,575 KB. The heap form's check line (since the world): refreshes 201,549
(70.9 a frame, not the about 540 its notes expect), landings 27,514, locks read-back 2,835 and
rotating 23,468, memcpy reads 2,835 (17,596 KB), reads the census saw 79, differences 0 and 0,
`streamed_ms` 0.002. Pool 0 at the close request: block `0x964b64700+0xfa00000 known=true`; 49 refresh
rows (in the file), led by the read-back family `+0x6ebb35 < +0x236eeb5` card-copy heap-view
refreshes (flags 0x1696 30,460, 18,244 and 13,755; 0x1396 12,573; 0x139e 7,243; 0x1f16 7,153; 0x1516
5,270); memory-asking rows: "bring" no buffer 7,879 askings and `+0x226c559` 0x168d 2,631, "possible"
5 and 1, all in `x948a00000-gfx-wc` below the structure block; `pool0_only` 1.32 of `pool0_submissions`
6.61. The proof's 21 rows (askings since the world): submission tiled-card 6,319, coherent 51,154,
heap 104,032, ours 18,582; ahead heap 1,238, `0xac2420000` 315; memory heap 9,832; refresh_heap_view
tiled-card 10,748, coherent 1, heap 1; landing coherent 3,902, heap 1,498; seal coherent 143, heap
34; texture tiled-card 15,636, heap 3,554; other tiled-card 1; guards: res-low 2,465 (16,337 blocks),
tiled-cpu 159,701, tiled-card 6,353 (32,696 blocks), `0x9b6000000` 50,271. Land rule's bring-backs by
cause (a frame, means): a title write 0.068, the title's lock 0.007, released 0.002, another copy 0,
a reader of ours 0, a tripwire 0, a title memcpy 0; 0 failed.
(C) This build has no single stage C line (the "chosen but kept in the stream" line is
`fast/hostlists1`'s): its lines are the selection (`passes: [17941824, 20266304]`, i.e. `+0x111c540`,
`+0x1353d40`), the pass reading (TLS +0x10e8, bytes of 1.0.2.1 checked), the oracle's every 16th, the
list census and the port line's (C). The second oracle line: mapped by meaning: a table's constant
buffer 226,845, indirect arguments 54,013, a target's view 5,051, a cleared view 912, our word among
root constants 896; own work unlike: the stand-in for the indirect light 8; cases by pass and list
place: `+0x111c540` list 0 42 of 520, 1 1 of 137, 2 0 of 79, 3+ 2 of 1,431; `+0x1353d40` list 0 13 of
167, 1 0 of 29, 2 0 of 20, 3+ 0 of 547. First root-view instance (15:10:27, before the world):
`execute_indirect`, `SetGraphicsRootShaderResourceView` argument 1, title call 1576, pass
`+0x1353d40`, list 0 in the job: host list slot 40 words [3, 0x1f0af619470] against the stream's
[3, 0].

**3. Dropped draws in the film** (frame lines, "without a host pipeline", median / most; "being
made" most): 9r 164.5 / 1,300, 0; 9t 152.0 / 1,359, 0; 8c 153.5 / 1,627, 0; run 9 145.0 / 1,519, 0.

**4. The beach** (dense frames whose region is the beach's grade): 9r frames 4006-4035, the capture's
world 1792, so **2214 to 2243** after it; 9t 3974-4004, world 1735, **2239 to 2269**. (8b about
2780-2810 and 8c 2685-2700 by the coordinator's figures: the frame count shifts with the frame rate.)
## 16. Combined run 10 (`combined10`): the host-lists series, phase 1

Branch `fast/combined10` (worktree `.worktrees/combined10`, made by hand) from `fast/combined9`
`d1bb5fdca`, the commit run 9's chain was testing when this branch was made (its tip then, nothing
later on it). Marks as before: **measured** (a named log or a test here), **read** (code or a
script), **derived**, **assumed**. Nothing staged and nothing run in the title in phase 1.

### 16.1 The merges

| merge commit | tip | note |
|---|---|---|
| `148beceff` | `fast/hostlists1` `c23db3598` | **no conflict**; git merged `draw.rs` and `host.rs` by itself |
| `11daa6f38` | `fast/combined9` `336b00c46` | the plain build's fix `78f8ca89b` (`viewplace.rs` `note_case` under the capture module's gate) and notes 15.12, on the coordinator's word |

**What git merged by itself (read):** the merge bases are `5f069db16` (`fast/hostlists0`) and
`5c59adcaf` (`fast/combined8`). Against `5f069db16`, our side changed `texture.rs` **not at all**,
`host.rs` by 5 lines (pool0's `pool0::submission(&ranges)` before `watch::ask_once` at the
submission's asking, cardua2's `uaheap::refreshed` and pool0's `pool0::refreshed` in
`Batch`'s refresh account) and `draw.rs` by 11 (notfilled's `not_filled` call where the fill's rule
answers "not filled", and its line in `table_line`). The merged files add exactly hostlists1's
lines: 164 / 332 / 148 changed lines against our tip, line for line those of `git diff 5f069db16
c23db3598` (a scratchpad comparison of the +/- lines: 0 differences in each file). The nearest
pair: our `pool0::submission` at `host.rs` about 6724 and hostlists1's per-list texture checks
(`has_late`, `front_textures`, `refresh_textures`) in the loop over the lists about 40 lines later,
apart and in that order. So the brief's "other merged branches touch `texture.rs` and `host.rs`" holds
for the branch's history before hostlists0, not for anything git had to merge here.
**Port line (read, a scratchpad checker):** the `Fig` enum, `NAMES` and the Go reader's `Figs` hold
**143, 143, 143** entries at the same positions after both merges (hostlists1 adds no figure; its
stage C counts are in its own per-second line, and `HostListsSubmitted` was already the last).

### 16.2 The suites (chain10.sh on `13fba0c9b`, measured, `combined10-chain\chain.txt`)

14:20:15-15:33:06 UTC, one slot a step (the go test and the build waited behind run 9's machine
turn, 14:36-15:30). victory-gpu with diagnostics **996 passed, 1 failed**, 50 ignored: the failure is
`watch::tests::kernel_reads_into_guarded_blocks_after_opening` (panic at `watch.rs:4918`), **not on
the brief's list**; alone **1 passed** (exit 0), so `UNEXPECTED-PASSED-ALONE` and the chain went on.
It was on chain9's list (a timing-dependent test by that list). The `writers::` test did **not** fail
this time. victory-gpu plain **867 passed, 0 failed**, 50 ignored (it compiles: `78f8ca89b`). loader
108 + 2 + 1 passed. hle 1 + 196 + 1 passed, 9 ignored. xtask 7 passed, 2 failed: the two known
(`policy::tests::repository_passes_policy`, `switches::documented_switches_are_read`). The queue's
tests 8 of 8. `go test` of the port line's reader ok. Build `--profile diag -p victory --features
diagnostics --bins` exit 0 (warnings: victory-gpu 3, victory-hle 1; the old unused doc comment in
`draw.rs` among them). Tested commit `13fba0c9b` written; `73cd505a2` and later change only `tools/`
and `re_notes/`.

**What run 9's turn left for the series (measured, files read 15:35 UTC):** run 9 repeated
(`combined9r`), so `run10.sh` takes `combined9r` as the reference. `frames-combined9` has no
`dense.vfr`; `frames-combined9r` has one (109 frames, written 15:13 UTC, picture noise median 1.56,
0 noise frames) although run 9's reading of it at 15:30 failed with "file not found" (not explained;
it reads now). `picture10.py` with `combined9r` as reference: `combined9t` whole (46 of 46 captures
under 14 levels, farthest 9.1); `combined9` not whole only for want of a dense capture (46 of 46, farthest
11.4). Beach at 163 s: 9r 47.7 / 52.7 / 64.7, 9 and 9t 79.7 / 62.5 / 65.9 (other moments by the
drift).

### 16.3 The scripts, and where they depart from run 9's

| run 10 | from | what and why |
|---|---|---|
| `make_env10.py` | `make_env9.py` | six sets from **run 9's judged set** (`combined9-env.txt`, 132 switches): only `VICTORY_HOST_LISTS` changes, and each step's `VICTORY_CAPTURE` and `VICTORY_TIMELINE` folders (`frames-<label>`, `tl-<label>`); asserts that run 9's set has the oracle at 16, the census, `VICTORY_THIN=1`, the save at the close, `cache-place`, the dense capture and the timeline's world clock, and no `VICTORY_HOST_TEXTURES_LATE` (the default, late, stays) |
| `combined10a` ... `10f-env.txt` | | `pass=0x111c540,pass=0x1353d40`; `set=depth`; `set=depth,set=gbuffer`; `...,set=mixed`; `...,set=scene,set=compute`; `all` (the parser: `list/forms.rs` `Selection::parse`, terms between commas, `set=` adds its passes) |
| `chain10.sh` | `chain9.sh` | own log folder; **the brief's known list** (writers, `pooled_lists...`, `real_waits...`, `a_block_just_written_rests`, `a_refresh_leaves_open...`, `a_placed_texture_is_filled_ahead_of_the_lists`); chain9's five other names are unexpected here (named, run alone, the chain stops only if one fails alone too) |
| `stage10.sh` | `stage9.sh` | expects run 9's binary staged: its digest the last in `combined9-chain\staged-digests.txt`, `staged-commit.txt` the commit in `run-started-combined9.txt`; keeps the four files as `victory-<commit>.*` with digests checked before the overwrite (read through stdin); plans of the six sets |
| `judge10.py` | new (run 9 had `checks9.py` for its own checks) | the step's verdict from its log, below |
| `picture10.py` | new | the step's picture against the reference's captures, below |
| `run10.sh` | `run9.sh` | one whole-queue entry for the whole series; no read probe; the reference is run 9's judged run (`combined9r` if it ran, else `combined9`); 10 min rest, then the steps with 5 min between; after each step its readings (port line reader, `frame6`, `densenoise.py`, `fullcolour.py`), `judge10.py`, `picture10.py`; a step that made a pipeline is warmed with its own set and run once more as `<label>r` (never a third); the series ends at the first step judged "end" or "not whole"; a step that could not start (no quiet machine, binary changed) stops the script without a verdict, restartable |
| `turn10.sh`, `wait10.sh` | `turn9.sh` | the series is longer than an agent's background task may run (six runs with rests: about 100 to 130 min, more with repeats; run 8's run took 4.5 min from start to close, run 8's machine turn 43 min with one run): `turn10.sh` is started detached (PowerShell `Start-Process`) so no task of the agent's can stop it half-way; `wait10.sh` (at most 100 min a call) is what the agent waits on |

**The card-UA table (read in `run10.sh`):** the series starts from `cache-place\card-ua\makers.txt`
as run 9's turn leaves it (by `run9.sh`, the judged run's table, put back after 9t), kept as
`makers-before-run10.txt` before the first step. Before every step it is put back if the file
differs from it by digest (each step's census rewrites the file every ten seconds); after every step
the file is kept as `makers-after-<label>.txt`; at the end the starting table goes back, so the
cache's table after the series is run 9's turn's. Copies stay inside the cache folder, each checked
by digest.

**`judge10.py` (read in the code of this tip; each rule tried on a synthetic log, 14 cases, and on
run 8's and 8c's logs):** ends the series on a device loss (an ERROR or WARN line naming a removed,
lost, hung or reset device, `device-removed data`, or a panic; the start line "crash tracing on
(device-removed data)" is not one: a first version took it for a loss in run 8's and 8c's logs);
on no stage C line, or a median of 0 host lists at submission over the film (a selection the parser
refused would read as clean); on any stage C line with "left out without a recording" or "chosen but
kept in the stream" above 0, a last "submissions left out whole since the start" above 0, or any
error line "a submitted list is left out" / "a submission is left out whole" (these catch a second
that rounds to 0.00); on no oracle line; on any kind in the oracle's "differences by kind" but one:
`Set(Graphics|Compute)Root32BitConstants argument N has another value` whose first instance names two
values above `0xffffffff`, which only a made table's word can carry (it holds the 64-bit digest of
the table's records, `draw.rs` `table_meaning`, `oracle.rs` `WordAs`; every other root-constant
word is a 32-bit value; **derived**): counted, its first instance printed, the picture decides.
After `fast/hostlists1` each side's own work is counted apart ("our own work unlike"), so every other
kind is a difference of the title's calls (hostlists1 notes 6). Then "repeat" if the last library
line counts a pipeline made or dropped being made since the start (run 9's rule, strict: the start
screen counts too). On run 8's log it ends on all eight of run 8's oracle kinds (section 14; as it
should: run 8's oracle was C0's, before the mappings); on 8c's (no host lists) on "no stage C line, no oracle line".

**`picture10.py` (read; calibrated on six pairs of runs judged whole by eye, measured):** each
picture inside the letterbox as 16 by 32 cells of mean colour; a step's full captures aligned in
order (a monotone alignment of least total distance) to the reference's full captures and dense
frames within 8 s of their second (films drift several seconds between runs in this clock: 8b and
8c's "160 s" are different shots); whole only if the count of full captures is the reference's
within 2, at least 85 % of the captures lie under 14 levels from their match, none at 60 or more,
none black where its match is not, and the dense capture has no more noise frames than the
reference's. Calibration (reference -> step: share under 14 levels, farthest, dense noise frames):
8b -> 8c 96 %, 18.3, 1/0; 7c -> 8b 98 %, 15.8, 0/1; 8 -> 8a 98 %, 19.3, 0/0; 8a -> 8b 86 %, 57.0
(8b's 104 s capture falls in 8a's capture gap 104-120 s), 0/1; 6a -> 7c 93 %, 34.1, 0/0; 7c -> 8
87 %, 23.1, 0/0. A first version that matched by nearest second without order, and asked that
matches never go backwards, failed every one of these whole pairs (up to 8 backward matches at
cuts). With the limits as set, the two pairs with 8b as the step fail on 8b's noise frame 4579,
which 14.4 judged a fault: conservative as asked. **What it cannot see:** anything a thumbnail of
mean colours does not show (a shadow missing, a grade a few levels off: 8's beach grade passed
7c -> 8). The captures are kept for reading by eye in the report; this only decides whether the
series goes on.

**Dry run of `run10.sh` (measured, scratchpad):** a fake `LOCALAPPDATA` and a scratch git repo with
this `run10.sh` and `stage10.sh` and stubs for cargo, tasklist, go, `run3.py`, `judge10.py` and
`picture10.py`, rests shortened: every step goes (six runs, table put back before each, the start
table back at the end); 10c ends (no step after it, `series-end.txt` written); 10b makes pipelines
(a warm with 10b's set, `combined10br` run and judged, the series goes on). A first try stopped at the
staging because the stub binary lacked the diagnostics text: the guard works.

### 16.4 Concerns about the old code and scripts (whether or not they touch run 10)

- **Draws dropped in the film without a host pipeline (measured, run 8's log):** 47 frame lines after
  the world read "dropped N without a host pipeline (0 being made)", N median 146, at most 854 draws
  a frame. 14's reading counted only "being made" ("3, all before the world"). Run 9's repeat rule
  and mine count pipelines made or being made, not these drops. `judge10.py` reports them, does not
  judge them. What they are (a pipeline the library never had, or one refused) is not read.
- chain9's known list had five names the brief does not (`kernel_reads_into_guarded_blocks_after_opening`,
  `what_is_put_in_beside_the_guards_is_told_at_every_view`, `a_write_opens_the_view_it_goes_through`,
  `what_the_kernel_writes_through_is_not_guarded_for_another_view`,
  `a_list_parked_past_the_bound_gives_its_host_list_to_the_pool`); the first failed in chain10 and
  passed alone (16.2). And `real_waits_are_recorded_with_who_ended_them`, on the brief's list as one
  that passes alone, **failed alone too** in run 9's chain (15.12) and in run 8's.
- chain9 (and chain10, which I did not edit while it ran: bash reads a script as it runs) prints
  `XTASK-UNEXPECTED` for a third xtask failure but does not stop on it (`fatal` is not set).
- `list/forms.rs` `Selection::picks`: where a selection names passes, a list of unknown pass stays in
  the stream, and that is **not** counted as "chosen but kept in the stream" (which counts only lists
  chosen and without a host list). So 10b to 10e leave the render thread's lists (passes 62 and 64,
  kind 1 contexts: hostlists1 3.2) in the stream by design; only 10f can reach "lists replayed 0".
- The stage C line's per-frame figures have two decimals: one list left out in a second of more than
  200 frames prints 0.00 (the error lines, the first 16 then every 1,000th, are what catch it).
- The oracle keeps the first difference of a title call and the first instance of a kind
  (hostlists1 concern 6): counts by kind are lower bounds, and the made-table test of `judge10.py`
  sees only the first instance of its kind; a later instance of the same kind and argument from a
  title constant would be counted under it.
- The oracle says "not compared" for lists with copies or queries (`thin::shadow_takes`): from 10d on
  (`set=mixed`, and `all`) part of the host lists is not compared at all; "not compared" is not
  "equal" (hostlists1 3.2).
- `run9.sh` and `run10.sh`: the library's "since the start" counts make a pipeline made at the start
  screen count as made in the film (strict on purpose, 15.3).
- `run3.py plan` leaves out every switch beginning `VICTORY_CAPTURE`, `VICTORY_TIMELINE`,
  `VICTORY_READ_SITES`, `VICTORY_DSTORAGE_LINE`, `VICTORY_AB`, `VICTORY_FAULT_BOOK` (15.3): assumed
  not to change the plan; `VICTORY_HOST_LISTS` is kept in the plan's set, so each step's plan is its
  own.
- `densenoise.py` (and `picture10.py`'s count with it) finds only whole-frame noise (15.3).
- The brief's "release build with diagnostics" is the chain's `--profile diag` build: `[profile.diag]`
  inherits `release` (`Cargo.toml` 81-82); that is what is staged (`target\diag`).
- That `Start-Process` from an agent's tool call leaves the series outside every job the tool may
  stop is **assumed**; it is checked at phase 2 by the series running on after the call returned.

### 16.5 Phase 2: the merges after phase 1, the second chain, the turn (measured unless marked)

**Merges after phase 1:** `fast/tablemoves` `67dc9df5d` as `b2dea4975`, no conflict (base
`336b00c46`; every merged file adds exactly tablemoves' lines from the base, a scratchpad comparison;
hostlists1's hunks in `draw.rs`, `host.rs`, `resource.rs` lie apart). Port line enum, `NAMES`, Go
reader 148 / 148 / 148 in the same order. With `VICTORY_TABLE_MOVES` and `VICTORY_OUTSIDE_REUSE`
unset (read): the fill's rule gets `moved && !per_copy` = `moved`, the per-copy block is skipped,
A3 keeps its old branch; every new call is gated (`wanted`, `rule_on`, `reuse_on`) or works on copy
tokens whose table is made only when on. Left running when off: one more pass over the read slots
per outside bind (`reach`), a token computed in `AtFill::Copied`, a lock per list reset clearing an
empty vector. `fast/combined9` `44173a4a4` and `ef5acf1e1` (run 9's readers and notes 15.13, 15.14;
tools and notes only; the notes' one conflict, both sides appended, resolved keeping both).
**Second chain on `025854861`** (15:40-15:53 UTC): gpu with diagnostics 1,005 passed, 0 failed;
plain 875, 0; loader 108 + 2 + 1; hle 1 + 196 + 1; xtask 7 passed, the two known failed; queue 8/8;
`go test` ok; build exit 0. `chain10.sh` now has chain9's known list and stops on a third xtask
failure or an xtask that fails without naming a test.

**The turn** (one `--all`, `turn10.sh` started detached through `Start-Process`, 16:14-17:49 UTC;
a first start picked WSL's `bash.exe` and exited at once, writing nothing). Run 9's binaries kept
as `victory-*-336b00c46.*` by digest (exe `1d88eb99...c28c`); staged `24d7812b3` (tested
`025854861`) sha256 `4ac3885ced8a9bd9329b75809b5847fcb8559f60b4818de7345f713306a6ae3f`. Every set
planned 0 to make, 0 to put in. Every run had folders of its own. Card-UA table: every run began
with run 9's turn's (`seconds 1483 runs 5`, digest `16c0c6e4...`), put back at the end.
Library: `host-pipelines.bin` 300,948,748 bytes, written 11-28 16:22, unchanged through every run
and both warms; the early list rewritten at the same size during the starts of 10a and 11a; the
slow list 854 -> 860 (10a) -> 863 (11a), then unchanged.

| run | label read | why |
|---|---|---|
| 10a | combined10a | the series ended here: oracle kinds |
| 11a | combined11ar | 11a: 2 dropped being made, all at the start screen (none in the film): repeated by the strict rule |
| 12a | combined12a | |
| 10t | combined10t | |
| 10t2 | combined10t2r | 10t2: 1 dropped being made, before the world (none in the film): repeated by the strict rule |
| 10u, 10u2 | not run | 11a's `outside_in_flight` not 0 |

**10a, the series' end (judge10, read from its log):** device kept; stage C line clean (left out 0,
kept in the stream 0, submissions left out whole 0, no error line); host lists 21.3 of 215.1 lists a
frame (port line; 9r 16.4 of 216.5); textures of host lists decided at submission 22.7 a frame
(copied 2.0, held 15.8), at the bind 0.0. Oracle: 4,770 lists compared, 95 differ (773 title calls;
9r 58 of 2,930). By kind: `execute_indirect: SetGraphicsRootShaderResourceView argument 1 has another
value` 631 (first: host list `0x1659dc49470` against the stream's `0x0`, pass `+0x1353d40`, list 0);
"a texture upload on one side only" 66 (dispatch) + 19 + 7 + 7 (first, dispatch, pass
`+0x111c540`: the host side registered many textures the stream did not; the others the stream's
only); `execute_indirect host calls in number` 18 (SetGraphicsRoot32BitConstants against
CopyBufferRegion); `dispatch host calls in number` 11 (ResourceBarrier against
SetComputeRoot32BitConstants); `SetComputeRootShaderResourceView argument 1` 9 + 5 (a host address
against another, and against 0). Mapped: root SRV slots 40,988, tables' constant buffers 269,514,
indirect arguments 56,554, target views 6,338, cleared views 934, the list's views of title memory
214; own work unlike: the indirect light's stand-in 17. Each first instance compares a host address
on one side with 0 or another host address, i.e. a view the mapping did not turn into its title
meaning on at least one side (derived): stage C's to explain. hostlists1's notes 6 expected neither
the root-view kind nor the texture kind. Picture whole (98 % under 14 levels against 9r).
Census (medians over the film): host lists on the title's threads 1,256 calls, 17.3 ms in 13.4 lists;
per call host / stream: execute_indirect 54.6 / 42.4 us, dispatch 90.4 / 22.3, dispatch_mesh 58.5 /
38.5, reset 39.7 / 28.9, draw 29.9 / 45.1, close 19.2 / 59.8, copy_texture_region 348.5 / 252.2;
passes `+0x111c540` 985 calls 13.8 ms, `+0x1353d40` 397 calls 6.0 ms; the stream on list threads
26,772 calls 209.2 ms in 194.8 lists. Lists of no known pass: not among the census's 12 costliest
passes in any second (the census counts no lists by pass).

**11a (`combined11ar`):** start lines as asked (`mode=Decide check_every=64`; the reuse check on).
Places check 0 in 229 lines (104,767 compared), fill check 0 (16,292 fills, 15,718 binds compared),
no cases line; `moves_missed` 0; **`outside_in_flight` 0.29 a frame**: 16 warnings named, all "an
outside table's slot was rewritten by our device between the list's bind and its submission",
tables at slots 327,680 and 327,880 (186 slots each, the first two outside tables), submissions
4,538-4,753 with `finished=0`, in the film's first 6 s; the per-second line shows it in 36 seconds
spread over the whole film (one a frame-second mostly). Device kept, picture whole against 10a.
Port line a frame, 9r / 10a / 11ar: `tables_at_fill` 1,333 / 1,286 / **4,352**; `tables_fell_back`
9,074 / 8,722 / 4,931; `fell_moved` 2,815 / 2,772 / **20**; `fell_place_stale` 1,280 / 1,238 / **10**;
`fell_no_place` 900 / 815 / **1,945**; `outside_at_write` 1,074 / 1,083 / **2,205**; `fell_outside`
4,079 / 3,897 / 2,956; `moves_copy_kept` - / 0 / 2,350; `moves_copy_only` - / 0 / 296.5 (so
`fell_moved` fell well below `moves_copy_only`: those tables are counted elsewhere, not read);
`places_made` 3,195 / 3,067 / 28. A3's outside binds (film means, 9r / 10a / 11ar): binds 5,670 /
5,527 / 5,540; bound as written 1,043 / 1,070 / **2,271**; fell back moved 2,552 / 2,555 / 1,903,
place stale 1,261 / 1,144 / 8, no place 815 / 758 / 1,358 (my method gives 9r's published figures).
Places' misses (film means): no place 23,274 / 21,454 / 9,299; **the epoch moved 9,572 / 9,253 / 0**;
its copy went 1 / 0 / 118.

**12a (`VICTORY_CARD_UA_HEAP=1`, `VICTORY_OWN_HEAP_MOST=65536`):** device kept, picture whole against
10a (98 %). The heap form decided 61 buffers (183,271 KB) since the start; refused only "the title's
other allocator 72 (1,108 KB)", size 0 (10a's check form: size 2, 70,575 KB). The heap
`0x948a00000` is gone from the by-region line and from the by-maker sums at the close (10a 62.1
card-written and 3.4 small a frame on the line; by maker 75.07 card-written; 9r 77.07);
`0xac2420000` stays (215.7 and 10.6). Ask census at the close: no submission row over the heap at
all (9r 104,032 answered since the world = 36.6 a frame; 10a 35.2). `submissions_asking` 8.08 (9r
12.01, 10a 11.80); `watch_asks` 47.1 (10a 76.9). Own heap check lag 260 / 85 / 0 / 0;
`heap_window_reuses` 0; card UA `touches_locks` 0.00 (10a 1.21), "reads the census saw 0";
`landed_unread` 13.9 a frame (10a 87,301), `left_on_card` 6.3 MB (10a 11.3 MB). The heap form's
own counts: refreshes and landings since the start 0; locks read-back 2,352, rotating 20,092, memcpy
reads 2,352 (14.7 MB), differences 0. **Its frame is far slower**: 92.4 / 87.5 / 58.8 ms (10a 60.9 /
58.1 / 36.0), not explained.

**Frame time by stretch** (the port line reader's intervals up to the close, frame-weighted means,
which give run 9's published figures; the driver's background frame-weighted, `drvstretch.py`'s
figure; the load outside the process, `otherbusy.py`, processors, medians). Every run carries
captures; the judged runs carry every census and check, so no row is a clean time.

| run | form | 21-113 s | 113-155 s | 178 s-close | driver ms a frame (busy intervals) | outside |
|---|---|---|---|---|---|---|
| 9 | judged | 61.8 | 53.1 | 39.1 | 0.36 (3) / 0.00 / 0.25 (1) | 1.45 / 1.27 / 1.84 |
| 9r | judged | 71.0 | 62.4 | 48.1 | 0.36 (2) / 0.00 / 0.23 (1) | 1.54 / 1.19 / 2.25 |
| 9t | time | 69.5 | 61.6 | 47.6 | 0.29 (3) / 0.00 / 0.00 | 1.58 / 1.54 / 2.21 |
| 10a | judged | 60.9 | 58.1 | 36.0 | 0.22 (2) / 0.00 / 0.00 | 1.54 / 1.36 / 1.61 |
| 11a | judged, made pipelines | 59.8 | 64.2 | 35.9 | 0.00 / 0.00 / 0.00 | 1.50 / 1.50 / 1.17 |
| 11ar | judged | 57.2 | 56.3 | 36.1 | 0.00 / 0.00 / 0.00 | 1.61 / 1.29 / 1.50 |
| 12a | judged | 92.4 | 87.5 | 58.8 | 0.00 / 0.00 / 0.00 | 1.48 / 1.29 / 1.78 |
| 10t | time | 70.7 | 61.0 | 47.3 | 0.00 / 0.00 / 0.00 | 1.76 / 1.44 / 1.65 |
| 10t2 | time, made a pipeline | 70.6 | 58.9 | 46.2 | 0.00 / 0.00 / 0.00 | 1.98 / 1.56 / 1.46 |
| 10t2r | time | 70.0 | 59.3 | 44.2 | 0.00 / 0.00 / 0.00 | 1.79 / 1.72 / 1.85 |

Driver quiet in every run. The time forms agree with each other and with 9t within 1-3 ms (10t,
10t2r, 9t); the judged runs 9, 10a, 11a, 11ar are about 10 ms faster in the first stretch than 9r
and every time form, with the same quiet driver and outside load. Not explained.

**The time forms' timeline windows** (8 frames each; `tlgroups.py` and the summary's chain by
cause), 10t / 10t2r: frames 59.0 / 65.0 ms at 70 s, 45.9 / 44.1 at 135 s, 42.9 / 35.7 at 185 s. The
title's threads ran 218 / 253, 195 / 190, 134 / 145 ms a frame (23-28 threads); list threads 136 /
158, 126 / 122, 100 / 98; the submission thread 30.6 / 35.3, 30.9 / 23.2, 28.2 / 25.0. Our spans on
the title's threads (summed, a frame), 10t at 70 / 135 / 185 s: list calls 14.2 / 12.1 / 4.3; view
writes into a descriptor slot 11.9 / 7.2 / 5.3; "one range" (descriptors copied by the device)
9.0 / 1.8 / 7.9; tables at fill 5.4 / 16.5 / 2.9; the title's Present 4.5 / 0.9 / 11.1 (10t2r
alike within a few ms). **On the chain back through the frames** (per frame, by cause): the title's
own work outside our spans about 13 / 8 / 0.5 ms in 10t and 24 / 13 / 0.3 in 10t2r; the card
running 6.8 / 10.5 / 14.3 and 12.7 / 6.5 / 14.9; our landing (read-backs telling the title, a
landing's job, spread over threads) 15.4 / 3.4 / 11.2 and 14.7 / 6.8 / 2.4; the bind 3.6 / 3.4 / 2.6
and 1.3 / 5.6 / 2.9; our spans on the title's threads 1-3 ms. So in these windows the title's own
work is on the path in the first two stretches, the card in the last, and our spans on the title's
threads are not what bounds the frame (derived from 8 frames a window).

**Dropped draws "without a host pipeline"** (`dropped.py`, up to the close, median / most a
frame): 10a 145.5 / 1,539; 11a 159.0 / 962; 11ar 149.5 / 1,331; 12a 174.0 / 866; 10t 145.0 / 1,318;
10t2 154.0 / 521; 10t2r 140.0 / 772 (9r 164.5 / 1,300, 9t 152.0 / 1,359, 8c 153.5 / 1,627).

**The beach:** in this build's clock the shot falls at film 165-169 s in every run (at 160-163 s
the dense window shows the marlin card), so it is found by colour (the dense region's red above
100). Region colour over the shot: 10a 145 / 86 / 46; 11ar 144 / 86 / 45; 12a 144 / 86 / 46; **10t
135 / 87 / 65** (7c's grade, as 9t 136 / 88 / 65); **10t2 144 / 85 / 45, 10t2r 143 / 85 / 45**
(orange, as 9r 143 / 85 / 45). So one set and binary gives both grades (10t against 10t2r).
**The ops captures** (every fifth frame 2,150-2,330 after the capture's world): the shot is at
+2,200-2,225 in 10t and +2,250-2,270 in 10t2r; nearest pose by picture: 10t frame 3,739 (+2,200)
against 10t2r 5,816 (+2,250), 10.0 levels apart; both are the shot's first frame, so +2,205 against
+2,255 was read too. **The diff names no grade input, because the ops files do not hold one
frame's work each:** 8,131 against 12,959 records; full-screen records (one 1280x720 or 3840x2160
target, or a dispatch writing such a view) 387 in 61 pipelines against 815 in 178 (+2,205/+2,255:
213 in 25 against 515 in 161); passes writing the 3840x2160 output 118 in 3,739, 1 in 3,744, 6 in
5,816, 0 in 5,821. So a captured frame's file mixes lists recorded in that window, and the last
full-screen passes cannot be paired. What paired: geometry passes whose constants differ by the
pose (camera words), and in 5,816 a mesh pass (`9c21ed0b8e1a3435`, pixel `1c3ed4599d089240`) bound to
1x1 placeholder textures where 3,739 binds 480x272 and 1280x720 ones; placeholders are common in
both runs (1,316 and 2,769 bindings), so not a sign of the grade. Scripts in the scratchpad
(`opsdiff.py`, `outpass.py`, `opsframes.py`).

**Concerns found in the turn:**
- The ops capture (`capture.rs` `listed`) records the lists recorded in a frame's window, not one
  frame's submissions: an input diff between runs needs a capture tied to one frame's submissions.
- `fell_moved` with the per-copy rule (20 a frame) is far below `moves_copy_only` (296.5): where the
  tables the rule calls moved are counted is not read.
- 12a's frame is 30 ms slower in every stretch with the heap form deciding: a cost of the heap
  form's buffers in the pool (card memory read by the title through the mapping) is the first
  candidate (assumed, not measured).
- My strict repeat rule (since the start) repeated 11a and 10t2 for drops at the start screen only
  (11a: 2, 10t2: 1, all before the world; by the brief's film rule both were results).

### 16.6 The two levels of the frame time (logs on disk only; measured unless marked)

No title run, no build (`tasklist`: nothing running). Runs: fast 9, 10a, 11ar (and 11a); slow 9r, 9t,
10t, 10t2r (and 10t2); 12a apart. Readers in the scratchpad: `chaingroups.py`, `frameparts.py`,
`settles.py`, `promos.py`, `startdiff.py`.

**1. Where the 10 ms sit.**
- *The per-second frame line's "on the GPU"* (host.rs `SUBMISSION_US[1]`: time our threads wait for
  the card, read in the code) separates the levels in every run and every stretch (medians, ms a
  frame, 21-113 / 113-155 / 178-close): fast 9 2.6 / 4.0 / 0.6, 10a 1.9 / 3.5 / 0.5, 11ar 2.0 / 3.1 /
  0.3; slow 9r 9.6 / 11.3 / 4.0, 9t 10.3 / 14.6 / 5.5, 10t 10.4 / 9.4 / 5.1, 10t2r 11.1 / 11.6 / 5.8;
  12a 41.2 / 45.5 / 13.5. "Preparing" does not (fast 18-22, slow 17.8-28.9), nor copies, draws or the
  heap passes.
- *By reason* (host.rs "of the waiting for the card in settles, per frame, by what settled"): all of
  it is **"lists in the air"** (`WHY_MOST`: the submitting thread waits because the card is the
  bound of lists behind) in every run; every other reason 0 (12a: 0.5 "a synchronous submission or
  present" in the last stretch). Fast 1.9-3.1 / 2.5-4.0 / 0.3-0.65; slow 8.6-10.7 / 10.6-12.5 /
  4.4-6.3; 12a 43.2 / 47.6 / 13.0. Against the frame (fast and slow means of the runs): +8 of +10 ms
  in the first stretch, +9 of +4 in the second, +4.5 of +11 in the calm one: the same part in all
  three, the card's side; the second and third stretches do not add up to the frame's difference
  (the wait is one thread's, the frame is the chain's).
- *The card's own time* (the timeline's card line, the only one; one window at 135 s in each
  judged run and 9t, three in the time forms): card running a frame 10a 25.2, 11ar 24.6 against 9r
  36.2, 9t 35.3, 10t 32.2, 10t2r 32.6 ms (12a 67.7). No per-second line gives the card's time (no
  `VICTORY_GPU_TIMING`); the queue's fence times and the present's wait are not in any line here.
- *The path in the 135 s window, grouped* (ms a frame, 10a / 11ar / 9r / 9t / 10t / 10t2r): frame
  66.4 / 64.8 / 75.5 / 56.6 / 45.9 / 44.1; the title's own work 7.3 / 2.5 / 6.1 / 5.4 / 8.8 / 13.1;
  card 3.9 / 4.0 / 0.0 / 13.1 / 10.5 / 6.5; landing 13.2 / 11.3 / 4.2 / 3.3 / 3.4 / 6.8; bind 1.8 /
  4.5 / 0.8 / 6.7 / 3.5 / 6.1; heap pass and views 15.6 / 9.2 / 10.9 / 8.2 / 0.3 / 2.3; submission
  3.6 / 5.8 / 4.7 / 3.3 / 6.8 / 2.5; our spans on the title's threads 5.3 / 3.8 / 1.8 / 0 / 1.1 / 0.5;
  unattributed waits 0.4 / 1.1 / 33.6 / 2.6 / 0.4 / 0.2. **The window cannot compare the levels:**
  the fast runs' windows are slower than the slow runs' (the stretch says the opposite by 3 ms) and
  carry 13 ms of landing and 9-16 ms of the heap's views the time forms' windows do not; the judged
  set's read census is at 60, 112 and 177 s, not 135 s, so that is not it (not explained); the
  first and calm stretches have windows only in time forms, which are all slow. 8 frames a window.

**2. What differs before the film** (10a against 10t, run 9 against 9r; start lines with times,
addresses and numbers taken out, then the named items one by one):
- The same in all seven: the adapter (RTX 3080 Ti, 12,084 MB), the display mode reported (1920x1080),
  the card's memory budget before and after the swap chain (11,316 MB, 1,517-1,534 MB in use), the
  budget's change at the world's start (11,316 to 11,003-11,028 MB, every run), the card-UA pool at
  the close (82,262-82,285 KB, 63,349-63,372 written), the own heap's pool, the internal resolution in
  the captured frames (1280x720), the library file (unchanged), the plans (0 to make).
- `touches_locks` at the close: fast 0.67 / 1.21 / 0.67, slow 0.70 / 0.67 / 1.22 / 1.05: no split.
- Buffers moved to the card's memory ("a buffer's host copy is in the card's memory"): 7,700-8,215
  buffers, 3,696-4,043 MB per run, alike by stretch at both levels (12a 3,566 MB); which buffers
  cannot be compared (addresses differ every run: 228-289 in common between any two).
- The card-UA table: every run of run 10's turn began with the same table by digest, 9 and 9r with
  run 9's starting table, so the table's choices are the same input at both levels (read in
  `cardua.rs`: the table is read once at the first lookup); what the runtime rules took is the
  same by the pool's size.
- Not in any line: the swap chain's present mode, flip model, tearing, the window's foreground; the
  per-second memory in use (only the start and the budget change are logged).
- **What fits all seven runs: the run's place in its turn.** Starts (UTC): 9 14:53, 9r 15:09, 9t
  15:24; 10a 16:27, 11a 16:38, 11ar 16:49, 12a 17:00, 10t 17:16, 10t2 17:32, 10t2r 17:43. In each
  turn the first runs are fast and every run from some point on is slow: after run 9 (its warm made
  nothing) in run 9's turn, after 12a in mine. Two turns only; a state of the machine that changes
  during a turn (the card's clocks or temperature) would give this and is not logged (derived).

**3. What the time set changes** (read in the code): `VICTORY_CARD_UA_HEAP=check` places nothing and
runs the old path (`uaheap.rs` 44-55), so with it unset the family's buffers go where they go with
`check`; with the card-UA census off the table read from `makers.txt` at the first lookup decides
in both (`cardua.rs` 198-217); `VICTORY_LAND_READ_ONLY=trip` is `=1` with a tripwire (no hit in any
run), so the landings are the same; `MEMORY_ANNOUNCED=check`, `OWN_TEXTURES=observe` and the read
census add work in the judged runs only. **Ruled out for the levels:** 9 and 9r share binary and set
and sit at different levels, so no difference of the sets fits all runs; and every addition of the
judged set is extra work, yet the judged runs are the fast ones.

**4. 12a's 30 ms:** the same "lists in the air" wait, +41 / +45 / +12.5 ms a frame against 10a: the
card is behind. The pool is a `D3D12_HEAP_TYPE_GPU_UPLOAD` heap (`cardua.rs` 653: the card's memory,
mapped by the processor). Shader writes declared on pool buffers (card UA line, at the close): 12a
411 a frame, 370 MB; 10a 345, 19.7 MB. Its one window (192 ms frames against the stretch's 87.5: an
outlier) has on the path a landing's job 42.8 ms, our list threads outside our spans 44.6, a joined
streaming read 18.1, a copy's refresh 11.1, the card 14.7. The title's code touching the pool (the
heap form's line, since the start): locks read-back 2,352, rotating 20,092; `memcpy` reads 2,352
(14.7 MB); `streamed_ms` 0.006; reads the census saw 0. No line counts the title's plain loads from
mapped pool memory (`check_guarding=false`: the mapping is not guarded). Cause not shown; the
landing work over the newly declared writes is the first candidate (assumed).

**5. Not readable after the fact:** no line of ours holds the card's temperature, clocks, power or
power state, or the processor's frequency; the System log has no power, thermal, WHEA or display
driver event between 14:45 and 17:55 UTC. To log them, once a second into the run's folder (tools
on this PC: `nvidia-smi` 621.40, `typeperf`; field and counter names checked with their own query):

    nvidia-smi --query-gpu=timestamp,pstate,temperature.gpu,clocks.gr,clocks.sm,clocks.mem,power.draw,enforced.power.limit,utilization.gpu,clocks_event_reasons.active --format=csv,noheader -l 1 -f "<run folder>\gpu-1s.csv"
    typeperf "\Processor Information(_Total)\% Processor Performance" "\Processor Information(_Total)\Actual Frequency" "\Processor Information(_Total)\% Performance Limit" "\Processor Information(_Total)\% Processor Utility" -si 1 -f CSV -o "<run folder>\cpu-1s.csv" -y

Cost (assumed, to be read in the first run that carries them): one driver query a second and four
counters a second, each a process of its own; started before the title and stopped after its close.

| candidate | verdict |
|---|---|
| the card's own time a frame (lists in the air; card running in the windows) | fits all runs: it is where the difference sits |
| the switch set | ruled out (9 and 9r) |
| the driver's background, other processes' load | ruled out (quiet and alike) |
| the library, the plans, pipelines made | ruled out (unchanged; made only at the start screen) |
| card-UA pool, own heap pool, `touches_locks` | ruled out (same at both levels) |
| buffers moved to the card's memory, by count and bytes | ruled out; which buffers: cannot be told |
| internal resolution, display mode, budget at start | ruled out |
| present mode, flip, tearing, foreground, memory in use during the film | cannot be told from the logs |
| the run's place in its turn | fits all runs (two turns) |
| the card's clocks, temperature, power state; the processor's frequency | cannot be told from the logs |
