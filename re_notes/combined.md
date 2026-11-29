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
