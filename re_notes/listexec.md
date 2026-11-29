# The list threads' indirect executions (`fast/listexec`, off `fast/combined` `bcc2f8d2e`)

Started 2026-11-28. Question: what our four list threads (`victory-list-0..3`, `VICTORY_THIN=1`)
spend their time on in `list::execute_indirect` and the other long list calls, and the port's
form of the title's indirect draws. No title run made here. Figures are marked: **read** (in
code), **measured** (in a named file), **derived** (from what), **assumed**.

## 1. What the files say (measured, no run)

Files: `bench\bindholders-exe\tl-bh-v1\timeline.{200,208}.json`, `tl-bh-l1\timeline.216.json`
(the timeline's JSON: spans of 5 us or more, waits of 2 us or more, "a long list call" for every
list call of 50 us or more) and the reports beside them (`timeline.*.txt`). The windows below are
the JSON's own: from its first to its last `the host's Present` (11 or 12 frames), not the
report's 8 frames, so per-frame figures differ from the report's a little.

**The report's figures for `bh-v1` 208 s are what the brief quoted** (read in `timeline.208.txt`,
"list calls of 50 us or more, per frame"): `list::execute_indirect < Recording::run` 43.28 ms in
355.4, `Recording::run` alone 19.57 ms in 100.1, `list::reset` 1.99 ms in 9.2; together 465 and
65.0 ms. The site is the first frame of ours on the stack captured where the call's time is
taken (`copystat::recorded`, from `list::with_state`): "under `Recording::run`" are the plain
methods inlined into `thin::translate` (direct draws, indexed draws, dispatches, mesh dispatches:
`thin.rs` `plain!`), not some other work.

**Inside the long list calls almost nothing is wrapped.** In the 208 s window (11 frames, 58.3
ms a frame) the four list threads have 517 long calls a frame, 74.1 ms, median 68 us; of those
74.1 ms, 13.8 ms lie in spans or waits the timeline recorded (19 %). At 200 s (views front off)
34.6 of 100.4 ms (34 %, most of the rest is `view_at` waits, the lock the front removed). In
`bh-l1` 216 s 11.9 of 144.8 ms (8 %). So four fifths of the long calls' time is processor work
in our code that has no span of its own (or waits shorter than 2 us, or the thread off the
processor): **the files cannot say which stage of the call it is**. Section 3 adds the
measurement that can.

**By size** (208 s window, per frame): calls of 50-100 us 26.0 ms, 100-200 us 10.4, 200-500 us
7.1, 500 us-1 ms 6.0, 1 ms or more 24.5 (98 calls in 11 frames, the longest 15.5 ms). So a third
is a few calls a frame over 1 ms and a third is the many calls just over 50 us.

**The calls over 1 ms** (the 15 longest read one by one): the largest are the heap pass over
textures run inside a list call (15.4, 12.3, 6.2, 6.2, 4.9 ms of `the heap pass: textures` in
calls of 15.5, 12.4, 6.5, 6.5, 5.0 ms), and waits at the host heap's texture-slot locks
(`texture_slot_checked` 8.4 ms in an 11.0 ms call, `mirror` 9.4 in 9.8, `texture_slot_done` 2.9
in 7.2, `texture_slot_since` 4.6 and 8.1 ms inside two of the pass's calls). Five of the 15
(14.1, 8.1, 7.0, 5.9, 4.8 ms) have nothing recorded inside.

Read in `draw.rs` `heap_buffers` (line about 3085 at `bcc2f8d2e`): the pass runs once a frame
(a static frame number), on whichever list thread first binds a shader that picks buffers from
the view heap by index (`SLOT_STRIDES`) in that frame, inside that draw's bind, and its texture
half (`heap_textures`) walks the heap's whole queue of texture slots under the heap's `textures`
lock (the waits at `texture_slot_since` on the other list threads are behind it). The buffer
half can go aside (`VICTORY_HEAP_PASS_ASIDE`, on in these runs); the texture half cannot: it
records uploads into the list it runs in. That is the largest single item of the long calls and
it is the host heap's lock, which is the `fast/heaplocks` agent's; not changed here.

**Waits inside long calls by site** (208 s window, ms a frame): `texture_slot_since < heap_textures`
1.26, `queue_texture < note_buffer < mirror` 1.18, `mirror < table_entry` 0.94,
`texture_slot_tabled < table_entry` 0.91, `texture_slot_checked` 0.76, `mirror < heap_textures`
0.75, `view_at < make_listed_all` 0.46 (views front on), `ownres::answer < Shadow::refresh` 0.3
to 0.4 from three sites; everything else under 0.3. In `bh-l1` 216 s (binding by holder with the
check) the largest are the holders' own locks (`bindholders::kept_at` 2.3, `lock_slots` 1.4) and
`HostHeap::dynamic` (1.4 + 0.7).

## 2. What `execute_indirect` does per call (read, `bcc2f8d2e`)

`list.rs` `execute_indirect` (the title's method, run by a list thread under `VICTORY_THIN=1`):
reads the signature's stride and argument kinds from our signature object, the argument and count
buffers' bytes pointers, then `with_state` (the list's state mutex, uncontended: one thread runs
a list) into `draw.rs` `State::execute_indirect`:

1. **Checks.** Skipped pipelines (diagnostics), the structure builder's gate, the host pipeline
   (`State::host`, a pointer chase), the kind against the pipeline (draw, indexed, dispatch,
   mesh), `shadow::find_any` for the arguments and the count (the owned buffer under the
   redirect: one range test, `ownbuf::lookup`), the host command signature (`host_signature`: a
   process-wide mutex over a vector of made signatures; made once per kind and stride, then
   found by a scan of a few entries). **Already in the port's form**: one host signature per
   (kind, stride), made once and reused.
2. **The clamp.** `args.refresh` (for the owned buffer: `ownbuf::read_by`, a note, no copy), then
   one of: a place in the open batch (`batched`: a table entry in upload memory, `Table::place`);
   a new batch (`indirect::open_batch`: upload memory for the table, the scratch buffer, up to
   three source buffers kept, a compute pass of ours recorded with its barriers, and the list's
   compute root signature and pipeline replaced, so `host_pipeline` and the compute root are
   forgotten); a window hit; or a clamp pass of its own (`indirect::bound*`). The copy log of
   `bh-v1` says 129 to 190 clamp passes a frame ("indirect commands bounded", 21:10-21:11).
   **Exists because of how the console form was absorbed**: the title's argument passes may be
   dropped or mistranslated, and a garbage record would hang the card (`indirect.rs` module
   text). A port whose argument passes all run needs none of it; with any pass dropped it is the
   only guard against a device removal.
3. **The bind.** `prepare` / `prepare_for` / `bind`: heaps, root signature, pipeline (set again
   after every new clamp pass), then per stage the tables (`State::tables`: records read, keys
   hashed, dynamic slots, views made readable), user data, constant buffers as root views, root
   views, unordered views, title memory's directory; vertex and index buffers; the targets' and
   depth's states. **The same as a direct draw's**: nothing in it is particular to indirect
   execution. It is the console's descriptor model absorbed per draw.
4. **The host's `ExecuteIndirect`** (twice for a dispatch split past 65,535 groups in x). One
   driver call: in the port's form already.
5. **After.** `drew` (a batch ends after a draw that stores; light probes), the mesh scissor
   (set before and after a mesh execution), counters, the diagnostics' notes (`note_op`,
   `ran_indirect`: a vector push under the list's mutex with `VICTORY_D3D12_DRED=light`, which
   the runs set).

So per call the indirect-specific work is small (a table entry; a clamp pass at most once per
batch); **the per-call bind is the candidate for most of the 120 us**, and it is not specific to
indirect execution. Why indirect calls dominate the long calls then: most of the title's draws
are indirect (an earlier capture in `draw.rs`: 3,523 mesh draws, 948 dispatches, 338 draws a
frame indirect, against 2,500 to 4,000 draws of all kinds counted by the frame line here), and
mesh pipelines have the largest tables. That is derived from the code and older counts, not
measured per stage: section 3 measures it.

`list::reset` (9 long calls a frame, about 220 us each; read): the state mutex, the host list's
reset (`HostList::reset`: allocator reset, the "resetting a host list" span), and
`State::reset`, which drops the whole previous state (maps of tables, batch, window, kept
objects) in place.

## 3. Built

### 3.1 The stages timed (`VICTORY_INDIRECT_COSTS=1`, off by default; `indirectcall.rs`)

The processor's cycle counter at the five seams of `State::execute_indirect` (checks, clamp,
bind, the host's `ExecuteIndirect`, after), summed per thread and given to the totals every 256
calls; calls of 50 us or more (all stages) are summed apart, so the line says which stage the
long calls are made of. Counts: calls, long calls, calls right after another indirect execution
of the same list, repeats (3.2) and why not, batch passes opened, places in a batch, window
hits, clamp passes of their own, dropped. One line with the frame line:

`indirect executions per frame, list threads together (VICTORY_INDIRECT_COSTS=1; VICTORY_INDIRECT_REPEAT now on|off): all calls X ms (N calls, U us each): checks .. clamp .. bind .. the host's ExecuteIndirect .. after ..; of them of 50 us or more ...; counts: ...`

Cost (derived from `tablecosts.rs`'s measurement of a counter read, some 15 ns): ten reads a
call, some 150 ns; at a few thousand calls a frame well under 1 ms a frame over four threads.

Timeline spans in the same function, always (kept when 5 us or more, like every span): `indirect:
the clamp`, `indirect: the bind`, `indirect: the host's ExecuteIndirect`. In a timeline window
they show inside "a long list call" which stage a long call was in.

### 3.2 The repeat (`VICTORY_INDIRECT_REPEAT=1`, off by default; with `VICTORY_AB`, read at every call)

An indirect execution that the thin recorder runs right after another indirect execution of the
same list, no other call of the title's between them (`thin::follows_indirect`, set per call in
`thin::translate`; an upload allocation, a skipped call or a chunk's start break it), of the
same title pipeline, host pipeline object, host list and kind as that one (which must have run),
is recorded without a bind of its own: the host list has what the one before left, and nothing
between them could change it. The clamp still runs per call (each record is placed and bounded).
Refused: dispatches; pipelines where something of the bind is per execution
(`draw.rs` `repeats_plainly`: a stage that stores or has root unordered views, title memory by
address, the structure builder, a light probe or the ambient stand-in); a call that recorded a
clamp pass (it replaced the pipeline: the host list's pipeline or graphics root signature is not
this one's).

Why it is sound (read): on the console the card reads descriptor heaps, constants and arguments
when the list runs, and the title must keep them as they are until then (the thin recorder's
terms, `thin.rs` module text); our bind reads them at translation time, for both executions
alike, microseconds apart. Resource states, targets, root arguments, heaps change only by list
calls, and there are none between. What the bind keeps per draw for later (the write-back of
stored ranges, the memory directory's faults) is why pipelines that store are refused.

What it is not: tables shared between draws that differ in a root constant (the common case if
the title sets a draw's constants between executions). Whether the title's executions come back
to back is not known from the code: the line's "right after another" count is the answer.

## 4. Tests (as run, 2026-11-28)

On the merge tip `99d3d7d00` (`fast/combined` `d0484f74c` merged in), through `cargo_slot.py`:
`test --profile quick -p victory-gpu --features diagnostics`: 827 passed, 0 failed, 49 ignored
(four new: `indirectcall::tests::*`). `test --profile quick --workspace` (no diagnostics): every
crate's tests pass except two of `xtask`: `switches::documented_switches_are_read` (`VICTORY_BIND`
named in `re_notes/rootlayout.md`, read by no source) and `policy::tests::repository_passes_policy`
(110 violations, among them `re_notes/drivercomp-scripts/*.py`); neither file is touched by this
branch (`git diff --name-only d0484f74c HEAD`: draw.rs, indirectcall.rs, lib.rs, list/thin.rs,
this note). `check -p victory --features diagnostics --bins` and, before the merge, `check
--workspace --all-targets`: pass, no warning in the files touched. No title run.

## 5. Other waits the long calls hold (read; not changed here)

**`HostHeap::dynamic`** (`descriptor/host.rs` about line 2013): one mutex per view heap around
`DynamicSlots` (`descriptor/host/dynamic.rs`: free ranges in a `BTreeMap`, a cursor, first fit
from the cursor and then from the start). Taken on the list threads for every table made afresh
(`draw.rs` `tables` at about 4663 and 5390, a table made in one go at about 578) and given back
when the list has run, so the ranges fragment and a take may walk many of them under the lock.
Timeline `bh-l1` 216 s: 1.41 + 0.72 ms a frame of waits at it inside long calls (from `tables`
and `root_srv_table`); `bh-v1` 208 s: 0.35 + 0.18. The repeat takes none (no bind). The port's
form, not built (it is the heap's file): each host list takes a block of dynamic slots once
(say 4,096) and hands them out by a bump inside the list with no lock, and gives the block back
whole when it has run; the shared lock then is taken once per block, not per table.

**The texture pass inside a draw** (section 1): in the long calls, ms a frame of `the heap pass:
textures` against all long calls: `bh-v1` 208 s 4.62 of 74.05 (6 %), 200 s 7.32 of 100.44 (7 %),
`bh-l1` 216 s 2.00 of 144.78 (1 %); with the other list threads' waits behind its lock
(`texture_slot_since` and the like, 1 to 3 ms a frame) and the call it lies in, it is most of the
few calls over 5 ms. Left to the texture uploads agent.

## 6. How to read what this branch adds (for whoever reads the run)

**The cost line** (with every frame line, only with `VICTORY_INDIRECT_COSTS=1`; target
`victory_gpu::indirectcall`). Every figure is per frame: the sums since the line before divided
by the frames since then. Each list thread hands its sums over every 256 calls, so a line can
lack up to 255 calls a thread and the next one has them: read lines over a phase, not one line.
Word by word:

- `VICTORY_INDIRECT_REPEAT now on|off`: the repeat switch at the moment the line was written (under
  `VICTORY_AB` the line just after a switch still holds calls of the other set: drop the first
  line of each phase).
- `all calls X ms (N calls, U us each)`: N indirect executions that got past the checks (a host
  pipeline of the right kind, argument and count buffers found, a host signature); X the sum of
  their five stages, U = X / N. Calls refused before that are not counted at all (the frame line's
  "dropped ... and N indirect" counts those). Not inside X: `list.rs`'s prologue (the signature's
  layout, the buffers' pointers, the list's state mutex), so X is a little under the timeline's
  list-call time for the same calls.
- `checks`: from the start of `State::execute_indirect` to the clamp: pipeline lookup, kind,
  `shadow::find_any` for arguments and count, `host_signature`.
- `clamp`: the arguments' refresh and their clamp: a place in the open batch, a new batch's pass,
  a window hit, or a clamp pass of its own.
- `bind`: `prepare` / `prepare_for` / `bind` (0 for a repeated call, apart from the decision).
- `the host's ExecuteIndirect`: the driver call (two for a dispatch split past 65,535 groups).
- `after`: two pieces summed: the diagnostics' notes and the mesh scissor before the driver call,
  and `drew`, the counters and the mesh scissor after it.
- `of them of 50 us or more X ms (N calls, U us each): ...`: the same five stages for the calls
  whose five stages add up to 50 us or more: the part of the timeline's "a long list call" made
  of indirect executions. This is the stage split of the long calls.
- `counts:` (per frame):
  - `right after another`: calls the thin recorder ran directly after another indirect execution
    of the same list, no call between (counted whether the repeat is on or not). This bounds what
    the repeat can ever take; compare it with `calls` (N above).
  - `repeated without a bind`: of those, recorded with no bind (repeat on only).
  - `not repeated: the pipeline is per bind`: same key as the call before, but the pipeline has a
    stage that stores to buffers or has root unordered views, reads title memory by address, is
    the structure builder, or has a light probe or the ambient stand-in. Widening here means
    making those per-bind pieces (write-back notes, the memory directory's faults) safe to keep
    for a repeated draw; dispatches are not offered at all and land here.
  - `not repeated: a clamp pass`: this call recorded a clamp pass (a new batch, a window, a split
    dispatch, a count buffer), which replaced the host list's pipeline. Widening here means
    setting the title's pipeline back after our pass and reusing the rest of the bind, or
    clamping without a pass of ours.
  - `not repeated: another pipeline or list before`: the call before was of another title
    pipeline, host pipeline object, host list or kind, or did not run. Widening here is a
    different design: reusing tables between draws that differ, not a repeat.
  - (Repeat off: only `right after another` and the clamp counts move; the three refusals and
    `repeated` stay 0.)
  - `batch passes opened`, `places in a batch`, `window hits`, `clamp passes of their own`: how
    each call's arguments were clamped. A pass opened or of its own is a compute dispatch of
    ours with its barriers, and makes the next bind set the pipeline again.
  - `dropped`: counted calls that did not run after all (the clamp or the bind failed).

**The timeline spans** (always built in; kept when 5 us or more, like every span): `indirect: the
clamp`, `indirect: the bind`, `indirect: the host's ExecuteIndirect`, on the list threads, nested
inside "a long list call". Sum them over the calls they lie in (same thread, inside the call's
time) to split the long calls by stage within a timeline window, and to see which stage the
present's chain passes through. Spans under 5 us are not kept, and checks and after have no span,
so for complete sums by stage use the cost line; the spans are for placing a stage in time.
