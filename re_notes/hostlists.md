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

## 3. Design

(see the report; filled in below once the prototype's figures are in)

## 4. The prototype (`VICTORY_REPLAY_RECORD_COST`, commit `22b2886dc`)

pending
