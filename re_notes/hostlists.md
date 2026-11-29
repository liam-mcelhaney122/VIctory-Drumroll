# Stage C: host lists where the title records (branch `fast/hostlists`, off `fast/combined` `5da77eb12`)

Design and a measured prototype, 2026-11-28 night, for plan section P stage C. No title run, no
benchmark run. Words: **read** (code or the title's image, place named), **measured** (a run of
mine, the file named), **from run 4** (read in `bench\20261128-210448-combined4\run.log`, two
seconds of the clean stretch, 02:07:30-31 UTC), **derived** (from what), **assumed**.

## 1. What a recorded call costs today, and why

### 1.1 The two forms in the tree (read)

- `list.rs` `new_list` / `boxed`: a title list gets one of two method tables at creation, by the
  global `thin::on()` (`VICTORY_THIN=1`, on in every run since it was built):
  - **direct** (`LIST_FUNCTIONS`): each method converts at once onto the list's own host list
    (`List::host`, from the pool), the per-call form of decision 0007;
  - **thin** (`THIN_FUNCTIONS`, `list/thin.rs`): each method appends its arguments to a stream of
    words (`Front::put`, 1,024-word chunks handed over); four `victory-list-*` threads run the
    stream call by call through **the same direct methods** (`run_plain` calls `state::...`,
    `super::set_pipeline`, ...), onto a list of ours (`back_list`).
- So the stream did not make a call cheaper. It moved the same conversion off the title's five
  recording threads onto four threads of ours, which begin while the title still records. The
  reason given in `thin.rs` lines 4-11: 3.5 us a call inside the call, 160-190 ms a frame on the
  title's recording threads, recording 55 of 65 ms of the frame, the card idle behind it.
- The submission path with the stream (read, `queue/behind.rs` `submit`, `Job::Lists`,
  `unfold`): the title's `ExecuteCommandLists` returns at once; the job stands in the line until
  every recording is translated (`settle` waits); `unfold` takes the back lists through
  `jobs_of` / `list::detach` (host list swapped for a fresh one from the pool, uploads and draw
  state moved out); `Host::submit` prepares (refreshes, flights, write watch, card steps,
  `re_notes/submitsplit.md` section 2) and sends. With the stream on, a title list that has no
  recording is **dropped** by `behind::submit` (`recordings.is_empty()` returns): the two forms
  cannot be mixed in one submission today.

### 1.2 What a call does at conversion (read, `draw.rs`, `list.rs`)

A state call (`graphics_table`, `graphics_constant(s)`, `graphics_view`, `set_pipeline`,
`vertex_buffers`, ...) stores into `draw::State` under its mutex and records nothing. A draw or
indirect execution does it all at once (`State::prepare_parts` -> `bind` -> `bind_parts`):

| part | what | exists because of |
|---|---|---|
| heaps, root signature, pipeline | `SetDescriptorHeaps`, `Set*RootSignature` (our signature of the translated shader), `SetPipelineState` | a PC renderer does the same; kept |
| tables (`stage_tables`, `bind_run`, `table_entry`, `heap_textures`) | every slot of every table a shader reads: the title's 32-byte record found, a host descriptor made or found, constant buffers turned into root views (`rootcb`), textures made readable | (a) descriptors converted per draw |
| user data words, root views of ours (directory, faults, tables as root views) | our root signature's arguments that the translated shaders read | the translation's root layout; stays unless the layout changes |
| vertex and index buffers | `shadow::find_any`, `refresh` (title memory to its host copy), then the view | (b) title memory mirrored |
| targets' and depth's states | `list::ensure_state` per target: the list's own state map (`HostList::transition_keyed`) | (c) states; per list, already the PC form (1.4) |
| indirect: checks, clamp | host copies of argument and count buffers, a clamp pass of ours over the records | (b) for the copies; the clamp is our guard on the title's records (host limits) and is independent of A and B |

### 1.3 Sizes (from run 4, per frame)

- Title calls translated: 27,880 in 244.2 ms and 35,759 in 252.0 ms (all list threads, wall time
  of `translate` per chunk, so it holds lock waits and preemption); 212.7 / 231.7 lists, 294 /
  329 pieces. Derived: 7.0-8.8 us of list-thread wall time a title call on average. The timeline's
  processor time of the list threads is 144.5 ms a frame (plan P.0, run 4).
- Indirect executions (`indirectcall`): 3,209 / 4,045 calls, 126.6 / 144.0 ms, 39.5 / 35.6 us
  each: checks 6.8 / 11.7, clamp 9.6 / 10.9, **bind 105.7 / 115.4**, the host's
  `ExecuteIndirect` 3.5 / 4.5 (1.1 us each), after 1.1 / 1.4. Calls of 50 us or more: 257 / 263,
  73-74 ms of it.
- Derived: indirect executions are 11 % of the title's calls and 52-57 % of the list threads'
  wall time; the bind is 83 % of an indirect execution. The other 89 % of calls (state calls,
  barriers, targets, copies, direct draws) take the other 108-118 ms, about 3.3-4.6 us each: not
  broken down by any line in the log (no per-method timer exists for them).
- Root arguments: 16,880 / 22,105 set by the title; host calls in binds 8,026 / 10,498 constants,
  5,486 / 7,425 views and one-view tables, 1,708 / 1,895 root signatures; root views of ours
  18,284 / 24,117; vertex buffers 2,923 / 3,934; index buffers 104 / 108 (`rootlayout`,
  `samestate`). Tables asked for by draws 3,932 / 5,215, made 2,732 / 3,661 with 16,755 / 22,212
  slots (`draw`).
- On the path behind the present (plan P.0, timeline of run 4): bind 6.52 ms, recording 2.36, a
  long list call 2.01, of 41.70; the list threads' share 7.83 ms of the listed 19.66.

### 1.4 What must happen in list order, what only needs the frame (read)

- **Resource states**: already per list. `HostList::states` keeps, per host texture, the state the
  list assumes at its start and the one it leaves; the transitions from a texture's real state are
  recorded at submission, in submission order, into the list's `prelude` (`host.rs` 1666-1678,
  `lazy_prelude`). This is the form PC renderers use for lists recorded in parallel, and it does
  not care which thread recorded the list. Nothing to design here for stage C.
- **Order inside a list**: everything a call records (barriers before the draws that need them,
  copies at their place, `place_copy` / `defer_copy`). Kept by recording on the one thread that
  records the list.
- **Only by the frame / the submission**: refreshes of host copies (`defer`red to the submitting
  thread), flights, the write watch, landing, fences. These are stage B's.
- **Read later than the call** (`thin.rs` header): descriptor heaps, constants, upload memory and
  indirect arguments must stay as they are until the list has run; the stream relies on it, the
  direct form reads them earlier (at the call), which the console's rules allow too.

## 2. The title's side (read in the Ghidra project's decompiled text; nothing copied)

- Worker job `title+0x43c4370` (called only from the worker entry `+0x43c4140`): sets TLS
  `+0x10e8` = the pass, TLS `+0x12a8` = its context; opens (`+0x4e8a350`: resets the frame
  allocator at `ctx+0x12780`, stores the job's parameters at `ctx+0x12198`); runs the pass
  (`+0x43c3890`); closes (`+0x4da9e70` -> `+0x4da9ec0`, `+0x4da9fc0` -> `+0x4daa110` on
  `ctx+0x12780`; the result, `[ctx+0x121f0]` as set at the open, goes to `job[2]`); then hands the
  pass record over (`+0x4ea5b20`: under a lock, `+0x4ea5b80` pushes it on a singly linked list at
  `[order+0x460+0x30]`, count `+0x20`). **So a list is recorded on one thread from open to close,
  inside one pass, and submitted later by another thread** (the one that takes the finished
  passes; not read which).
- The list itself comes from a pool at its first use in the pass: `+0x188430` (called from all
  draw wrappers, flushes and `+0x4da9fc0`) takes an entry from a lock-free list of 48-byte records
  (`image+0x75df220` / `+0x75df228`) when `[ctx+0x12788]` is null and stores it there; the close
  clears it. Whether a pass can take a second list in its middle: not read (212-232 lists a frame
  against at least 38 pass functions says some passes make several, or that other threads make
  lists too: the capture has 331 lists on the drawing queue in 67 submissions).
- The inline packets (`drawcmds.md` 1.4: topology `0xc000b600`, indexed draw `0x4004e700` /
  `0x4004c200`) are written only while `[list+0x18] < [list+0x28]`. Our lists keep the put pointer
  and every limit at zero (`list.rs` `List::put`), so every packet arrives as a call. Stage C keeps
  that: a call is cheaper to us than packets to decode.

## 3. The prototype (`VICTORY_REPLAY_RECORD_COST`, commit `22b2886dc`)

**What it measures.** `victory replay` with `VICTORY_REPLAY_RECORD_COST=10,5` loads the capture
`bench\cardtime-capture\capture-1` (recorded 2026-11-27 from another build) without its contents,
then records every list of the frame again onto fresh lists and closes them, without sending
anything. The capture holds the host calls our layer made, with every object resolved, so this is
the price of the host calls alone: what a call on the title's thread costs when it has nothing to
convert. The objects are looked up by id in hash maps, so the figure is an upper bound for a form
that keeps host objects in our own structures. Medians of 10 rounds; one warm round first.

**Measured** (`re_notes/hostlists-data/record-cost-capture1.txt`, 2026-11-28 about 22:05, no
title running, the queue held whole):

| | figure |
|---|---|
| the frame | 67 submissions, 331 lists, 89,573 host calls |
| one thread, everything | 19.53 ms a frame, 218 ns a call |
| lists opened and closed empty | 3.14 ms, 9.5 us a list |
| one thread, calls alone | 183 ns a call |
| five threads, each list on one thread | 6.68 ms first start to last end; busiest thread 6.32 ms; all threads 24.31 ms, 271 ns a call |

By kind, with a clock read around each call and the clock's pair (61 ns) taken off, one round:
`SetPipelineState` 4,090 calls at 787 ns (3.22 ms), barrier calls 2,238 at 1,435 ns (3.21 ms),
root constants 18,330 at 57 ns (1.05 ms), `ExecuteIndirect` 7,447 at 196 ns (1.46 ms),
`Dispatch` 2,411 at 430 ns (1.04 ms), root views 41,157 and tables 7,773 below the clock's
resolution, copies 217 + 84 + 17 at 1.9-5.9 us, targets 143 at 1.0 us. The per-kind figures
subtract a clock whose own cost varies; their sum is not meant to add up to the 19.5 ms.

**What it says (derived).**
- The host calls of a whole frame cost about 20-24 ms of processor time, 4-5 ms on each of five
  threads. Against today's list threads (144.5 ms of processor time a frame, run 4's timeline;
  244-252 ms of wall time by `thin`'s own line) the driver's share is a sixth or less. The 3.5 us a
  call of the old per-call form was our conversion, not the driver. **This part of the plan's
  claim holds, measured.**
- 41,157 of the 89,573 host calls (46 %) are root views, most of them ours (run 4: 18,284-24,117
  root views of ours a frame): the directory, the faults buffer, tables' constant buffers as root
  views. The translation's own root layout makes about two to three host calls for each title call.
  They are cheap (below 60 ns each), but they are work a native renderer would not do.
- Five threads cost 24 % more a call than one (271 against 218 ns): the driver's recording scales
  but not fully. Not explained here (the allocator, the driver's locks, or the machine's other
  load); not measured further.
- Not in the figure: anything our methods do that is not a host call. After A and B the parts that
  stay are the root-argument mapping onto our root signature, the per-list state map
  (`transition_keyed`, a mutex and a hash map per target), the indirect clamp (9.6-10.9 ms a frame
  in run 4 on the list threads) and the indirect checks (6.8-11.7 ms in run 4, mostly host-copy
  lookups that B removes). The clamp would move onto the title's threads with stage C unless it is
  removed or made a card-side step on its own.
- Comparing with run 4 needs care: the capture is from another build and counts host calls (89.6k),
  run 4 counts title calls (28-36k). Per title call the floor is about 0.6-0.8 us (derived:
  89.6k host calls x 0.22-0.27 us / 28-36k title calls), against 7-9 us of wall time today.

## 4. Design

### 4.1 The shape

- **Ownership per recording thread.** A title list keeps its host list (`List::host`, from the
  pool, as the direct form already does). Each of the title's lists is recorded on one thread from
  open to close (section 2), so no lock is needed around the host list. The pool of host lists and
  allocators stays shared (`fresh_list`); the allocators are reset when the flights that used them
  are done, as now.
- **Packets.** None: the limits stay at zero, every packet is a call.
- **Resource states.** As now: per list, with first and last states, and the transitions from the
  real state recorded at submission in the prelude (1.4). The state map's mutex is uncontended in
  this form; it can be a plain cell later.
- **Submission.** A direct-recorded list is detached on the title's thread inside
  `ExecuteCommandLists` (host list swapped for a fresh one, uploads and draw state moved out, as
  `list::detach` does) and goes into the line as a recording that is already done. The line then
  treats both forms alike (`Job::Lists`, `unfold`, `jobs_of`). The submitting thread's preparation
  stays what stage B leaves of it.
- **Fences.** Unchanged: the queue's fence is numbered under the submission lock on the submitting
  thread, the title's fences are set by the relay when the card has run the lists. Stage C does not
  touch the order of submissions, only who records a list.
- **Both paths in one frame.** The method table is chosen per recording, at `Reset`, not once per
  run: `boxed` already builds either table; `Reset` swaps the object's table pointer between
  `LIST_FUNCTIONS` and `THIN_FUNCTIONS` (the title reads it through the object at every call, as a
  vtable). The choice is by a predicate on what the recording is: first by pass (the worker sets the
  pass at TLS `+0x10e8` before the open, section 2; reading the title's TLS slot from our side is
  **not yet written or checked**), else by list kind.

### 4.2 Steps

| step | what | needs from A / B | size (assumed) | removes |
|---|---|---|---|---|
| C0 | Mixed submission (direct lists as done recordings in the line); the table chosen at `Reset`; a census of title calls by method, list and pass, with the list threads' time per method; the **oracle**: a check mode that records a chosen list both ways (direct on the title's thread, and by the stream) and compares the two host call sequences in the replay recorder's encoding (`replay/record.rs`), command by command | nothing | 4-6 days | nothing yet; it makes every later step checkable |
| C1 | Passes that bind few tables (depth and shadow passes; about 30 % of a steady frame's draws by an older count, to be counted again in C0) recorded direct on the title's threads; one title run with the census, the oracle on a few lists, and the picture | none needed for correctness; A's first stage makes them cheaper | 2-3 days + one title run | those passes from the list threads; measures the per-call cost on the title's threads in the game, which this prototype cannot |
| C2 | Every graphics pass direct | A: a table bound as an offset known at fill time (`+0x4d9efd0` side map); render-target and depth views made where the title creates them | 3-5 days after A | the bind's 86 ms from the list threads (A removes most of it, C removes the second pass over the rest) |
| C3 | Compute passes and copies direct; the stream kept only as a fallback switch | B: buffers the card reads have their host address without `find_any` / `refresh`; nothing to refresh per list | 3-5 days after B | the list threads' remaining work |
| C4 | The stream, the four list threads, back lists and the lists closed ahead removed | C3 measured in a title run | 2 days | the code itself; the hand-over and the waits in `settle` |

Total about 15-20 working days beside A and B, of which C0 (4-6 days) can start now.

### 4.3 Checks

- The oracle of C0: same host calls for the same list by both forms (barriers and their order,
  root arguments, views by their target, draws). Any difference names the call.
- The port's conditions: list threads' work a frame counted to zero for the passes moved; no list
  dropped by the line (a counter where `behind::submit` returns today).
- The picture: the usual capture sheets against a run with the stream.

### 4.4 Risks, and how each would show

| risk | how it shows |
|---|---|
| Conversion left after A and B is still microseconds a call (root mapping, state map, clamp) | the census's per-method time on the title's threads in C1; recording on the path behind the present grows (timeline's "recording: inside our list calls") |
| The recording threads are on the path: 4-6 ms more each is felt where 2-3 ms of list threads are taken off | frame time against a run with the stream, by film place; C1 measures it before C2 |
| The clamp moves onto the title's threads (about 10 ms a frame today) | `indirectcall`'s clamp column on title threads |
| A pass records a list on more than one thread, or a list is reset elsewhere | the oracle's mismatch; a list with calls from two thread ids (count in C0) |
| The title reads the list's table pointer once and caches it | a crash or a list that records nothing after the swap; check in C0 with a list switched every reset |
| Descriptors or memory read at the call that the title writes after it (legal on the console up to the run) | the oracle shows the same calls but the picture differs; the stream form reads later, the direct form earlier |
| Pool pressure: a host list held from `Reset` to submission per title list | the pool's counts and the "no host list" warning |

## 5. Concerns about the existing code

1. `queue/behind.rs` 842-846: with the stream on, a submission whose lists have no recording
   returns without a word. A direct list, a list made before `thin::on()` was first asked, or a
   recording lost for another reason is dropped silently. Sure (read). Matters for any mixed form
   and for debugging lost work.
2. `list/thin.rs` `Recording::run`: the "ms" of the line "list calls translated by threads of ours"
   is wall time of `translate` per chunk, including lock waits and being preempted on a full
   machine (run 4: 244-252 ms against 144.5 ms of processor time in the timeline). Read as
   processor time it overstates the list threads by about 70 %. Sure of what it measures; the size
   from two different instruments.
3. `thin::on()` (`list/thin.rs` 44-53) is decided once, at the first list made, and needs the host
   and the line already up; if the first list comes before, the whole run has no stream, silently.
   Assumed from the code; not checked against the order of creation.
4. Lists' lifecycle twice over: the title's list gets a fresh host list at every submission
   (`detach`) and the stream records onto a back list besides; the submitting thread closed some
   270 fresh host lists a frame (`submitsplit.md`). Opening and closing one costs 9.5 us
   (measured here): 3 ms a frame for 331 lists, before any work.
5. The translation's root layout: 46 % of the host calls in the captured frame are root views,
   most of them ours. Not wrong, but it doubles the calls stage C puts on the title's threads; worth
   a look in stage A (fewer, wider root arguments).
6. `SetPipelineState` at 787 ns and barrier calls at 1.4 us (measured) are the costly host calls:
   4,090 pipeline binds against 7,447 + 2,411 + 1,209 executions and dispatches says pipelines are
   bound again where the pipeline did not change (`bind_parts` compares by host object; not
   measured how often it is the same). `VICTORY_JOIN_BARRIERS` exists and is off.
7. The capture's notes say the recorder does not record our `Barrier` method (70 calls) and leaves
   out 6,054 lists of other queues: a replay is not the whole frame's host work. Sure (read in
   `notes.txt`).
8. `drawcmds.md` 1.2 names `+0x4ea5b20` "ordering of submissions (assumed)": it is a push of the
   finished pass onto a locked singly linked list (read); the submission is elsewhere.

## 6. Not verified

- Per-method title calls and their list-thread time on the current build (no line gives them; C0's
  census).
- Whether a pass can take a second list in its middle, which thread submits, and in what order.
- Reading the pass id from the title's TLS on our side.
- The capture is from 2026-11-27 and another build; its call mix may differ from today's.
- Nothing here was run inside the title; no frame figure is claimed.
