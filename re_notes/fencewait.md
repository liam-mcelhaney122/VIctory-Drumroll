# The title's fence wait: a `Sleep(0)` spin made a wait on the fence (branch `fast/fencewait`)

Written 2026-11-28 by the queues agent (Opus). Worktree `.worktrees\fencewait`, branch
`fast/fencewait` off `fast/ownbuffer` `d6c042d90`. Words: **read** (decompiled C in
`C:\Users\Liam\tools\ghidra-projects\decomp`, the image disassembled with capstone by
`target\dis.py`, our code), **measured**, **derived**, **assumed**. Offsets are image offsets of
build 1.0.2.1. No title run was made for this note.

## 1. What the poll waits for (read)

- **Entry.** `+0x4fb0a50(token, spin)`: tokens with index 5..10 go to the timeline object
  `image+0x75e7088` (`+0x4fb0910`); otherwise the wrapper `image+0x68929d0[token >> 56]` and its
  fence `[wrapper+0x10]` go to `+0x4fb0a90(fence, token, spin)`, which masks the token to 56 bits
  (`bzhi rdx, rdx, 0x38`), sets context 0 and predicate `+0x10a330`, and calls
  `+0x4fb0ad0(fence, target, &{context, predicate}, spin)`.
- **What is polled.** `+0x4fb0ad0` calls the fence's method `0x60` (`+0x4fb0aec`, ours:
  `fence.rs` `gpu_address`, the address of our fence's `value`) and polls the 64-bit word there:
  met when `(word - target)` has bit 55 clear (`+0x4fb0b2d`, `+0x4fb0bed`, `+0x4fb0c16`; the
  predicate `+0x10a330` is the same test: `sub rcx,rdx / bt rcx,0x37`). A word of -1 calls
  `+0x2474870` (device lost). So it waits until **our fence's completed value reaches the
  queue's token**. Named by the console kit's header (`d3d12_xs.h` line 18203, the fence's
  function table, slot = byte offset / 8): the one call is slot 12, `GetGpuAddressX`; the loop never
  calls slot 8 `GetCompletedValue` (`0x40`) or slot 9 `SetEventOnCompletion` (`0x48`), which the
  title had and chose not to use: it reads the word in memory, so our layer must keep the word
  current, which `fence::set` does.
- **The two forms.** `spin` = 0: one `monitorx`/`mwaitx`, then a loop of `Sleep(1)`
  (`+0x4fb0d89`, through `+0x92eca0`). `spin` != 0: the loop at `+0x4fb0bd0`: `monitorx` on the
  word (`+0x4fb0bd7`), check, `mwaitx` with its timer (`ecx` = 2, `+0x4fb0c00`), check, then
  **`call +0x4fb0e90` at `+0x4fb0c22`, which is `xor ecx,ecx / jmp [image+0x6793b98]`, the import
  `Sleep` of `api-ms-win-core-synch-l1-2-0.dll`: `Sleep(0)`**, returning to **`+0x4fb0c27`**, then
  `+0x10a0c0` (a watchdog that does nothing unless `image+0xa943998` is 1) and back to the top.
- **The `mwaitx` timer.** `ebx = max(2, 100.0 / [image+0x9e4f5c4])` (`+0x4fb0b6c`..`+0x4fb0bc5`;
  the float at `image+0x6159c58` is 100.0, read from the file), and the title sets
  `[image+0x9e4f5c4] = 1e6 / QueryPerformanceFrequency` (`text_004d`, the two stores of
  `DAT_149e4f5c0`/`DAT_149e4f5c4`). So `ebx` is 100 us in performance-counter ticks; `mwaitx`
  counts processor timestamp cycles. **Derived** (assuming this PC's 10 MHz performance counter,
  the Windows 10+ default): 1,000 cycles, about 0.3 us at 3.7 GHz. On the console the two clocks
  may agree; here the loop is in effect a `Sleep(0)` spin.
- **Callers and the frame's path.** Every caller asks for the spin form: `+0x2474740`, `+0x9796d0`
  and `+0x5eb2a00` call `+0x4fb0a50(token, 1)`. The frame's path: the render thread `+0x23cefe0`
  -> `+0xc9e5e0` -> `+0x24846d0` -> **`+0x2474740`, the frame advance**: it keeps the last two
  frames' direct-queue tokens in a ring (`image+0x75ddb60`, indices `image+0x75ddb74`/`+0x75ddb78`)
  and waits for the older one (the frame before last), then raises the frame number
  `image+0xa9437ac`. Run 25's sampler names the same chain (`ownbuffer.md` section 35:
  `+0x4fb0a90` < `+0x2474740` < `+0x24846d0`, thread function `+0x23cefe0`). The others:
  `+0x9796d0` (flush the direct queue and wait for it, from `+0x23cf210` when `image+0x7528484`
  is set) and `+0x5eb2a00` (flush and wait for every queue, from `+0x23cefe0`, `+0x23cf210`,
  `+0x248b570`).

## 2. How our layer serves it today (read)

- The word is our fence's `value` (`fence.rs` `Fence`); it changes only in `fence::set`, which
  the relay's landing calls when a flight's signal is due (`queue.rs`, `host.rs`). The title reads
  it straight from memory; it calls none of our fence methods in the loop (only `0x60` once at
  the start).
- `Sleep` is ours (`victory-hle` `modules/threads.rs` `Sleep`): `Sleep(0)` goes to the host's
  `Sleep(0)` unless `VICTORY_TITLE_YIELD=quick` (off in the run-24 set: it is not among the
  settings of `go.py` 24 or of the installed `launch-settings.txt`). Other lengths go to the host.
  The process asks for 1 ms timers (`runtime.rs` `use_console_timers`: `timeBeginPeriod(1)` and
  the power-throttling opt-out), so a `Sleep(1)` is not a 15.6 ms tick, and the poll does not use
  `Sleep(1)` anyway.
- **So the import is not misserved**: the host's `Sleep(0)` does what it is asked, hands the rest
  of the slice to another ready thread. With 9-11 of 12 processors busy (run 25) there nearly
  always is one, and the thread comes back late: the "Sleep" part of the chain (6.7-20.5 ms a
  frame in run 25). The cure is not at the import but at the poll.

## 3. The patch (built, off by default)

- **Loader** (`victory-loader` `fence_wait.rs`): the 97 bytes of the spin loop (`+0x4fb0bd0` to
  `+0x4fb0c31`), the `Sleep(0)` stub (`+0x4fb0e90`, 9 bytes) and the predicate (`+0x10a330`, 8
  bytes) are compared first; then the five bytes of `call +0x4fb0e90` at `+0x4fb0c22` become a
  call of a stub of ours near the image: `mov rcx,rdi / mov rdx,rsi / mov r8,r14 / mov r9,r12 /
  mov rax,hook / jmp rax`. The hook returns to `+0x4fb0c27` as `Sleep` did; it keeps what Win64
  asks to keep, which is everything the loop reads afterwards (`rdi`, `rsi`, `r12`-`r15`, `rbx`,
  `rbp`); the volatile registers were the `Sleep`'s to change before.
- **Layer** (`victory-gpu` `fencewait.rs`, re-exported by `victory-hle`): the hook
  `poll(word, target, context, predicate)`:
  - context not 0 or another predicate (no caller read does this): the title's `Sleep(0)` through
    its own import slot, as before, counted as "other predicates";
  - switched off: the title's `Sleep(0)` through its import slot (so exactly the call the title
    made, our `Sleep` included), then a look at the word for the count;
  - switched on: waits on a condition variable until the word meets the target (the title's
    56-bit test, `fencewait::met`) or is -1, or 100 ms pass (counted as a timeout; the title's
    loop then looks and calls again). `fence::set` stores the value, then wakes the waiters
    (`fencewait::moved`, under the same lock the waiter checks under, so no wake is lost).
  - In both modes the title's loop decides when to leave, as before: the hook only returns sooner
    after the word has moved. The loop's meaning does not change.
- **Switches**: the patch is in when `VICTORY_FENCE_WAIT` is set to anything (0: patched, only
  measuring the title's own sleep) or `VICTORY_AB` names it; the wait is on with
  `VICTORY_FENCE_WAIT=1` or in its `VICTORY_AB` phases. Without the variable nothing is patched
  and nothing changes.
- **Per-frame line**: `fence wait per frame (VICTORY_FENCE_WAIT on|off): waited for the fence: N
  calls, N waits, N seen met, N us mean, N us worst; slept as the title (off): ...; timeouts N,
  other predicates N`. "us" is from the fence's last `set` (`Fence::set_at`, stamped just before
  the store) to the thread seeing the word met in the hook. A wait the title's own `mwaitx` check
  ends (the word moved before the hook was called) is not seen by the hook in either mode.

## 4. Built and tested (measured, this worktree)

- `cargo_slot.py test --locked -p <crate> --profile diag --features diagnostics --lib`:
  `victory-gpu` 741 passed, 0 failed, 46 ignored; `victory-loader` 93 passed, 0 failed;
  `victory-hle` 1 and 174 passed (two test binaries), 0 failed, 7 ignored. `victory` builds in
  `diag` with and without `diagnostics` (the run needs the build with them: `VICTORY_AB` is a
  diagnostics feature; the last build in `target/diag` is the one without, so build again before
  staging).
- New tests: `fencewait::tests::the_word_meets_the_target_as_the_title_compares` (the 56-bit test);
  `fencewait::tests::a_wait_ends_when_the_word_moves` (a waiter stays through a move that does not
  reach its target, is woken 88 us after the one that does, and a wait nothing moves times out at
  its limit); `fence_wait::tests::the_poll_calls_the_layer_with_the_loops_registers` (on a fake
  image with the read bytes in place: one byte off leaves it untouched; patched, the call at
  `+0x4fb0c22` reaches the hook with `rdi`, `rsi`, `r14`, `r12` as its arguments, keeps the
  registers Win64 keeps and returns behind the call).
- Not tested: anything in the title.

## 5. The run wanted

Run 24's set (`tools/bench/ownbuf/go.py` entry `24` on `fast/ownbuffer`: `CANDIDATE`,
`VICTORY_OWN_BUFFER_REDIRECT=1`, `VICTORY_OWN_BUFFER_REDIRECT_RECORDS=1`, its timeline
`200+208+216+224,8`) with `VICTORY_OWN_RESOURCES=1` for the whole film in place of its alternation,
`VICTORY_AB=8,VICTORY_FENCE_WAIT`, no `VICTORY_CHAIN_SAMPLE`; the binary of `fast/fencewait`
staged in a folder of its own with its own warmed cache.

## 6. Run 1, as it ran (measured unless marked)

`20261128-154642-fencewait-1`, binary `48676d7c5` (diag, diagnostics) staged in
`bench\fencewait-exe\`, cache `cache-fw`: the copy of `ownbuffer-exe\cache-own` without
`host-pipelines.bin`, and without `warm-done.txt` / `warm-library.txt` (the warm's plan counts
against those two lists, so copied they say 0 to make with an empty library: read, `warm.rs`).
Library warmed from empty: 3,263 made in 764 s (7 have no host pipeline), 3,263 put in the
library in 1,293 s, 0 not saved, 294 MB; `--again` 3,263 in 22 s; plan before the run: 0 to make,
0 to put. Run with `tools/bench/fencewait/prep_and_run.py` (`go.py`: run 24's set read from the
owned buffer's `go.py` entry 24, `VICTORY_OWN_RESOURCES=1`, `VICTORY_AB=8,VICTORY_FENCE_WAIT`,
timeline `200+208+216+224,8`, no sampler). Readers: `tools/bench/fencewait/read_run.py`,
`read_more.py`.

**Gates.** Outcome ok; `being made: 0` in every frame line; no "device removed", no "panicked";
the patch in (`fence wait: the title's Sleep(0) poll (+0x4fb0c22) calls the layer`). Driver
background threads: **96.9 ms mean, 103 ms median a frame** (summary): at the line of about 100,
so this is a **provisional** result. `slow_loads=482` (run 24: 210, run 25: 394).

**Frame time, by set, each phase against the mean of its two neighbours of the other set**
(nearly the same film; the world's 28 phases from phase 12 on, 8 s each): on phases median ratio
**1.003 by phase means (7 lower, 7 higher), 1.021 by phase medians (5 lower, 8 higher)**; off
phases 1.036 by means (5 lower, 9 higher), 0.986 by medians (7 lower, 7 higher). **No change
measurable** in either direction at this noise (phase means 41-95 ms).

**The fence-wait line, medians of the world's lines:**

| | calls a frame | waits a frame | waits seen met | us from the fence's set to the thread seeing it: mean / worst of the line | worst in the run | timeouts |
|---|---|---|---|---|---|---|
| off (the title's `Sleep(0)`) | 11,574 | 1.0 | 0.7 | 63.5 / 243.5 | 1,900 | - |
| on (wait on the fence) | 1.0 | 1.0 | 0.9 | 5.0 / 8.0 | 2,519 | 0 |

So the title's poll calls `Sleep(0)` about 11,600 times a frame (the timeline sees only the 61-75
of them that last 50 us or more), and sees its fence about 60 us late on the mean, a quarter of a
millisecond at the worst of most lines: the poll costs a processor, not frame time. With the
switch the render thread waits once a frame and wakes 5 us after the fence is set; 0 timeouts.

**The chain's `Sleep` part per set** (timelines classified by what the render thread 8128 does
in them: a report is written seconds after its frames, so the phase line's time does not place
it): at 200 s (on: 8128 waits in `fencewait::poll` on the condition variable, 4.1 waits and
16.1 ms a frame, ended by `victory-relay`) "a wait nobody seen here ended (Sleep)" is not among
the chain's parts; at 208 s (off: 74.4 `Sleep` calls of 50 us or more a frame through
`fencewait::poll`, 12.1 ms) it is 3.91 ms a frame. 216 and 224 hold both modes (phase changes
inside them). Other title threads still sleep (`+0x3da3da9`, `+0x25a595c`, `+0x43ae2ad`,
`+0x1e951bb`, `+0x3a1a214`): not this poll.

**What else, on against off (world lines, medians):** our clock's card busy 47 % / 50 %; the
submitting thread worked 47.8 / 45.4 ms, the title waited at presents 23.6 / 23.2 ms; its steps:
asking the write watch 4.4 / 4.4, bytes under flights' writes 1.2 / 1.2, the lists' steps 22.0 /
21.4 ms. The card in the two clean timelines (different film): 200 s (on) 25.2 ms running, 34.3
idle; 208 s (off) 30.4 running, 45.8 idle. Nothing moves beyond noise.

**The next limit, from the on timeline's chain (200 s, 59.6 ms frames):** no single part: a title
worker outside our spans 5.6 ms, our submission's lists' steps 4.1, the title's
`XMemMapPhysicalPages` 3.7, woken-not-running 3.5, the card 3.1, the line's present 2.9, a
streaming request 2.9, work spread over threads 2.5, a copy's refresh 2.4, long list calls 2.3.
The render thread now waits for the relay's landing of the frame before last (its wait is ended
by `victory-relay`): what it waits for is the landing after the card, which the owned memory work
removes (`re_notes/queues.md` section 6). **Derived**: the poll's late wake-up was not what held
the frame in this set; its cost is a processor spinning, about 11,600 system calls a frame, which
the switch frees.

## 7. Merging into `fast/combined`

Files of this branch: `crates/victory-gpu/src/fence.rs` (a field `set_at` in `Fence`, a list of
live fences `LIVE` with `set_at_of_word`, the list kept in `create` and `release`, and in `set` the
stamp before the store and `crate::fencewait::moved()` after the waiters); `fencewait.rs` (new);
`lib.rs` (`pub mod fencewait`); `queue.rs` (one line in `behind_line`); `victory-hle/src/lib.rs`
(the re-export); `victory-loader/src/fence_wait.rs` (new, its own sites, in no shared patch table)
and `lib.rs` (the module); `apps/victory/src/run.rs` (one block before the draw census);
`tools/bench/fencewait/` (new). `git merge-tree --write-tree fast/combined fast/fencewait`
(combined at `dec7e362a`) gives a tree without conflicts.
