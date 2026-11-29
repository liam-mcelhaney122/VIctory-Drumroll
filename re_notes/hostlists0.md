# Stage C, step C0: host lists beside the stream (branch `fast/hostlists0`)

Off `fast/hostlists` `32098a4c9` (the study, `re_notes/hostlists.md`), with `fast/combined` and
`fast/portline` merged. 2026-11-28 night. No title run, no benchmark run. Words: **read** (code or
the title's image, place named), **measured** (a run of mine, file named), **derived**,
**assumed**.

## 1. What is built

### 1.1 Both forms in one frame

- A title list's form is chosen at each of its resets (`list.rs` `reset_title`, called from both
  reset entries when `forms::active()`): **stream** (as today), **host** (its own host list,
  recorded on the title's thread through the host form's methods), or **both** (the oracle).
  The list's method table is swapped (`Object::set_table`). Why that is sound: the title's inline
  methods read the object's table member at every call that is not a packet (Scarlett
  `d3d12_xs.h` line 148 the member, 19403-19406 `CommandListFunction()`, 19433 its use in
  `DrawInstanced`); after any call through the table a compiler must read it again (assumed of the
  title's build, not read in its code).
- The host form's methods (`thin.rs` module `host`) are the direct methods (decision 0007, the
  `LIST_FUNCTIONS` slots), each through `host_call`: it keeps the list's last call so that
  `follows_indirect` is told as the stream tells it (`allocate_upload` breaks the chain, as its
  `UPLOAD` op does in the stream), tells the oracle, and counts for the census. They are generated
  from the same rows as the stream's (`plain_rows!`, `more_rows!`, `mine_rows!`); a test checks
  slot by slot that each host-form call is made with the direct table's method of that slot.
- Submission (`thin::submitted`, called by `queue/behind.rs` `submit` as before): in the title's
  order, a stream list gives its recording; a host list gives a **finished recording**: what it
  recorded (host list, parts cut at waits, uploads, draw state) is swapped onto a list of ours
  (`list::hand_to_back`, `thin::back_list`) on the submitting thread, inside
  `ExecuteCommandLists`, and the title's list gets that list's closed host list for its next
  reset. The line then treats both alike (`Job::Lists`, `settle`, `unfold`, `jobs_of`, `detach`).
  Fences, the order of submissions and the transitions recorded at submission are untouched.
- Upload memory a host list hands out stays with its host list (in `List::uploads`, moved with it
  at submission into the `Detached` that lives until the submission has run), as the stream's
  `UPLOAD` op does for the stream.
- **The silent drop is gone**: a submitted list with nothing to run is still left out (as
  before), but counted (`forms::stage_c().missing`) and named (`error` log, the first 16, then
  every 1,000th). With `VICTORY_HOST_LISTS` unset a list recorded directly while the stream is on
  (one made before `thin::on()` was first true, study concern 3) is left out as before, now named.
  With it set such a list is submitted as a host list.

### 1.2 The switches (all off by default)

| switch | does |
|---|---|
| `VICTORY_HOST_LISTS=<terms>` | needs `VICTORY_THIN=1`. Terms between commas: `all`, `kind=<n>` (0 direct, 2 compute, 3 copy), `pass=<offset>` (lists reset inside the title's pass whose function is at `title+<offset>`, hex), `!kind=`/`!pass=` to leave out. Where passes are named and the pass is not known, the list stays in the stream. |
| `VICTORY_HOST_LISTS_ORACLE=<n>` | every n-th list chosen to be a host list is recorded both ways (diagnostics builds) |
| `VICTORY_LIST_CENSUS=1` | the census line, also without `VICTORY_HOST_LISTS` (then of the stream alone) |

Unset, the paths are as before: the reset entries test `forms::active()` (a `OnceLock` read that
is false), the stream's lists begin with `Who::now(kind)` (reads no pass without the census or a
selection by pass), `translate` reads `census_on()` once per piece and its oracle hook is a `None`
test per call; the per-second line prints nothing new. The `RESET` op of the stream now calls
`reset_own` (the former body of `reset`). Not checked by a run: "bit for bit" is by reading.

### 1.3 The pass (read in the image of build 1.0.2.1, byte-checked at run time)

- Worker job `title+0x43c4370`: `4c 89 b1 e8 10 00 00` at +0x43c4398 (`mov [rcx+0x10e8], r14`,
  r14 = the job's pass record, rcx = the title's thread-local block) and
  `48 8d 80 a8 12 00 00` at +0x43c43be then `mov [rax], rdi` (the context at +0x12a8); at its end
  the context is set to 0, the pass is not (export, `text_0043.c`).
- The pass runs as `title+0x43c3890`: `8b 51 18 48 8b 41 08 48 8b 49 10 48 ff e0`, a jump to the
  record's +0x8 with +0x10 and +0x18 as its arguments. So the pass is named by the function at
  record+0x8, as `title+<offset>`.
- The TLS template (directory at RVA 0x6771dd0: raw data 0x14af3d000-0x14af3e480, zero fill 0) is
  0x1480 bytes and zero at 0x10e8 and 0x12a8 (read in the file).
- `victory-loader` rewrites the image's `_tls_index` to 0 (`tls.rs` `redirect`); it now keeps the
  system's index (`title_tls_index`), which the launcher hands to the layer
  (`victory_hle::title_tls`). `callers::title_tls_block` reads `gs:[0x58][index]`.
- Gates (`forms::pass_readable`, once): the three byte runs above equal the image's, the TLS
  block's size from the image's directory is at least 0x12b0. Per reset (`forms::pass_now`): the
  context is not 0 (inside a job), the record is not 0, the record's +0x8 lies in committed
  readable memory (`VirtualQuery`, the answer kept per record) and names a function inside the
  image. Anything else: no pass (stream, where passes decide).
- Not verified: that the lists of a pass are reset inside its job on the job's thread (the study
  reads that a list is taken at its first use in the pass, `+0x188430`, and closed at
  `+0x4da9e70`; the reset itself was not found by me). The census by pass shows it: lists reset
  outside a job are counted under "none known".

### 1.4 The census (`VICTORY_LIST_CENSUS=1`)

Per frame, once a second (from the frame-rate line, beside the stream's own line): for each form
(host lists on the title's threads; the stream on our list threads) calls, milliseconds and lists
closed; by kind; the ten costliest title methods with calls, milliseconds and nanoseconds a call;
the twelve costliest passes with both forms' calls and milliseconds; and stage C's counts: lists
replayed by list threads, host lists at submission, lists left out. Time: the processor's
time-stamp counter around each call (two reads, about 7-20 ns each, assumed, not measured here),
converted with its rate measured between lines against the system clock; counted in a
thread-local tally and moved to the shared one at each list's close and each piece of stream.
What a call's time holds: everything our method does inside it, lock waits and preemption
included (the same caveat as the stream's own line, study concern 2). Host-form reset time is in
`reset`. The stream of a list recorded both ways is counted in the stream's figures too.

Stage C's counts for the port-conditions line: `forms::stage_c()` (`replayed`, `host_lists`,
`missing`, since the start) and `portline::Fig::HostListsSubmitted` (fed at each host list
submitted). `portline`'s own `ListsReplayed` / `CallsReplayed` stay where its author put them
(`Recording::run`): they also count the oracle's streams, which are replayed and never submitted.

### 1.5 The oracle (`VICTORY_HOST_LISTS_ORACLE=<n>`)

See the head of `list/oracle.rs` for what it compares and what it cannot see; in short: method
slot, arguments as words, order, title call by title call; words that name objects, card addresses
and descriptor handles compared by a one-to-one matching; lists whose calls do work outside the
list (queries, waits, writes, syncs, copies) are not compared (named by the call); the stream's
fresh start every 1,024 words for indirect executions is counted apart as expected. The host side
is the submitted one; the stream side is run and thrown away. (The other way round would be
wrong: the host side runs first and would take work, a texture's first upload for one, from the
submitted stream.)

## 2. Tests and checks as run

On tip `14a7eef22` (this branch with `fast/combined` `674661b2a` and `fast/portline` merged),
2026-11-29, through `cargo_slot.py`:

- `cargo check -p victory-gpu --tests`, plain and `--features diagnostics`: no new warnings.
  `cargo check -p victory --bins`: passes (the TLS plumbing in `run.rs`).
- `victory-gpu --features diagnostics`: 898 passed, 1 failed, 50 ignored. The failure is
  `writers::tests::the_first_write_to_each_page_is_noted_with_its_callers` (on the brief's list of
  known failing tests; this branch does not touch `writers.rs`); run alone it fails too
  (`writers.rs:609`). New tests, all passing: `list::forms::tests` (3: the selection's grammar
  and choice, the tally, the line), `list::oracle::tests` (6: equal logs, identities matched one
  to one, values, methods and numbers of calls, the title's calls, expected differences, a case
  compared only when both sides are done and not when aborted), `list::thin::tests` (3 new: the
  host and both-ways tables slot by slot against the direct table, every op named, a submission
  with a stream list, a host list and a list with nothing, against the host's device).
- `victory-loader`: 102 + 2 + 1 passed. `victory-hle`: 196 passed, 9 ignored, + 1 + 1.
- The replay loop: not used (section 5).

## 3. The proposed C1 run (not made; needs a grant)

**What C1 needs that C0 does not have: the offsets of the depth and shadow passes' functions.**
C0 names passes by `title+<offset>` of the function at the pass record's +0x8; which of them are
the depth pre-pass and the shadow cascades is not read (I did not look for it: it needs either the
census by pass of a run, or a reading of where the pass records are built). So C1 has two parts:

1. **C1a, the census alone** (can be a short stretch of any measuring run, or the first part of
   C1 itself): `combined5-env.txt` on `fast/combined`'s build replaced by this branch's tip, plus
   `VICTORY_LIST_CENSUS=1`. `VICTORY_HOST_LISTS` unset, so every list is in the stream as in
   combined5. Read: the census line's passes (calls and stream milliseconds by pass, "none known"
   for lists reset outside a job), by kind, the per-method costs on the list threads; the line
   "the title's pass is read at list resets" (the byte check passed) or its warning. From it the
   passes with many draws and few table binds are picked by their pipelines (the capture sheets
   or `VICTORY_INDIRECT_COSTS` lines name the pipelines; a pass's pipelines are not in the census:
   a gap; picking may need a reading of the pass functions the census names).
2. **C1, the run**: the same set plus
   `VICTORY_HOST_LISTS=pass=<depth>,pass=<shadow>[,...]`, `VICTORY_HOST_LISTS_ORACLE=16` (every
   16th host list recorded both ways: at about 30-60 host lists a frame, derived from the
   study's 212-232 lists a frame and an assumed share, 2-4 cases a frame), `VICTORY_LIST_CENSUS=1`.
   Nothing that binds many tables: compute passes stay in the stream (no `kind=2`, no `all`).

What to read, and what each outcome means:

| read | where | outcome and meaning |
|---|---|---|
| oracle | "host lists oracle since the start" every 5 s; "a new kind of difference" warnings | equal and no kinds: the host form makes the stream's calls for those passes. Any kind: that title call converts differently on the title's thread; the warning names the title method and the host method, with words; must be explained before C2. "not compared" by call: which passes do queries, copies or waits (then those need the stream or the oracle widened) |
| lists at submission | the census line's end; `port conditions` C `host_lists_submitted` | host lists a frame > 0 and about the passes' list count; `left out without a recording` must be 0 (any is a lost list: the error log names it) |
| census | the census line | per-method ns a call on the title's threads against the stream's on list threads for the same passes: the cost C2-C3 would move (the study's open question) |
| device | `run.log` removal lines, DRED | kept: the mixed submission is sound for the card; removed: compare the oracle and the first error |
| film whole 155-190 s | capture sheets as in combined5 | whole: the host lists carry their work; missing pieces at the moved passes: the oracle should have shown it (then the oracle is blind to it: a finding) |
| picture | capture sheets against combined5's at matched film places | shadows and depth as in combined5 |
| recording threads' and list threads' time | timeline by owner (`VICTORY_TIMELINE`) | title threads up by the host form's share, list threads down by the passes' stream time; the frame time read only by matched film places (memory notes: compare runs where the films agree) |

## 4. Concerns about the existing code

1. **Uploads at a texture's first bind go into whichever list converts first, not the one that
   runs first** (read: `list.rs` `copy_resource` calls `crate::texture::upload(list, ...)` when the
   source is title-written; the draw bind does the same through `draw.rs`). With four stream
   threads translating out of submission order this exists today; host lists (converted at the
   call, earlier than any stream list of the same frame) widen the skew. A list that runs earlier
   than the one holding the upload reads the texture unfilled. Medium sure: reasoned, not seen.
2. **A list submitted twice without a reset runs empty the second time**, in both forms (read:
   `detach` and `jobs_of` take the host list away at the first submission; the second finds a
   fresh one). Whether the title does it: not known. Sure of the code, unsure it matters.
3. **The stream decides "follows an indirect execution" afresh every 1,024 words**
   (`thin.rs` `translate`, `before = u64::MAX` per piece): repeats are lost at pieces' starts. The
   host form decides by the list's last call, so the two differ there (counted apart by the
   oracle). Sure, small.
4. **Study concern 3 holds by reading**: a list made before `thin::on()` was first true has the
   direct table, records onto its own host list, and was dropped at submission without a word.
   Now named (error log) and counted; with `VICTORY_HOST_LISTS` set it is submitted as a host
   list. Whether it happens in the film: not known; the counter tells.
5. **Lists of ours are parked with recorded, unreleased host lists** (read: `thin.rs`
   `Recording::drop` closes a back list left in the middle and parks it; one translated and never
   submitted is parked as it is). What they hold (resources, allocator memory) waits for their
   next use. Sure; size not measured.
6. **A reset of a list the title never closed ends the process** (`HostList::reset` ->
   `reopen` -> `fail` on the D3D12 error). Both forms. Read; whether the title ever does it: not
   known (it would have shown in runs before the stream).
7. **`portline`'s `ListsReplayed` counts at the end of a run, not at submission**
   (`Recording::run`): streams let go of in the middle and the oracle's streams count. For the
   proof run (oracle off) it is the same as lists replayed and submitted, except abandoned ones.
   Sure.
8. The study's eight concerns where they touch C0: the silent drop is removed (1); the census's
   time a call has the stream line's caveat (wall time inside the call, waits included) (2); the
   form is now chosen per reset when the switch is set, still once per run otherwise (3); every
   submitted list still gets a fresh closed host list (`detach`), the host form adds a swap with
   a list of ours but no further open or close (4); root views and pipeline binds unchanged
   (5, 6); the capture's gaps (7) are why the replay cannot stand in for the title here.

## 5. Not verified

- Nothing here ran inside the title: not the table swap at a reset, not the pass read, not a
  mixed submission on the card, not the oracle's tap on a driver's list. The tests run against the
  host device: the mixed submission's order and hand-over, and the pure parts.
- That the title's compiler reads the table member again after each call (assumed, section 1.1).
- That lists are reset inside their pass's job, on its thread (section 1.3).
- The census's own cost (two counter reads and a thread-local add a call): not measured.
- The replay loop (`victory replay`, `VICTORY_REPLAY_RECORD_COST`) was not used: it replays
  captured host calls, below the title's list methods, so it cannot exercise either form's
  conversion or the mixed submission.

## 6. Revision for C1 (2026-11-29, after `re_notes/passkinds.md` on `fast/passkinds` `a118e1ddf`)

### 6.1 The candidates' methods in the host form against the stream (read; tested where named)

The host form calls, slot by slot, the very function the stream's run calls (test
`the_host_forms_methods_are_the_direct_ones_slot_by_slot`). What can differ is when, and on which
thread, a call converts.

| method (newer slot) | host form against stream |
|---|---|
| compute root bindings: table 0x118, constants 0x128/0x138, views 0x148/0x158/0x168 | the same `state::compute_*`. Constants and addresses are taken at the call in both; table records are read at the dispatch, on the title's thread at the call or later on a list thread (the study's "read later" risk) |
| root signatures 0x108 / 0x110 | ignored in both (`ignored_state`, outside both tables' recorded slots) |
| `Dispatch` 0x70, `DispatchX` 0x280, `DispatchMesh` 0x408 | the same functions |
| compute `ExecuteIndirect` 0x1e8 (`title+0x248ca90`, `+0x248cbe0`) | the same `execute_indirect`. "Follows another indirect execution" comes from the list's last call in the host form, and is decided afresh every 1,024 words in the stream (concern 3 of section 4) |
| clears 0x198 / 0x1a0 | the same; the stream copies the view's record at the call, the host form reads it at the call |
| barrier groups 0x490 | the same `barrier_groups`; both pass on only the count (one unordered-access barrier) |
| `Write32BitValueBottomOfPipeX` 0x238, `Write64...` 0x240 | `defer_write` on the list's own host list, in both. Test `waits_and_writes_go_with_their_lists_across_the_forms` |
| `Wait32/64BitValueX` 0x248 / 0x250 | `wait_for` → `cut` on the list object, in both: a wait before any work joins the current part's gate, a later one cuts. Tests `a_list_that_holds_only_a_wait_stands_at_it_in_both_forms` and the one above |
| `DriverHintX` 0x328, `SetPixelShaderDepthForceZOrderX` 0x258, `OMSetSampleMaskX` 0x470, `RSSetShadingRate` 0x3f0 | nothing recorded, in both (the same table entries) |
| `RSSetShadingRateImage` 0x3f8 | the missing-method entry in both (logged once with its caller, nothing done) |
| state after `ResetX` 0x458 | nothing is carried over in either form. `ResetX` → `reset_title` → `reset_own` starts the draw state from empty and resets the host list; the stream's `RESET` op does the same on its list of ours. Re-binding is the title's (its context's dirty bits). Test `a_list_begun_in_the_middle_of_a_pass_inherits_nothing_in_either_form` |

The tests' write and wait go into the submission in the title's order, held by their lists. That
the line then holds the waiting part until the writing list has run is the line's own logic
(`queue/behind.rs` `Job::Value`, its tests), not tested here against both forms on the card.

### 6.2 Slots (read in the header, checked by a test)

- Counted with a script over `d3d12_xs.h` (tables nested from `D3D12GraphicsCommandList_Function_Table`
  at line 18606 through `..8_Function_Table`; no preprocessor lines inside them). Every slot the
  newer table fills names the header's method of that slot. The title's call sites:
  - 0x48 `Close` (18610)
  - 0x238 `Write32BitValueBottomOfPipeX` (18970)
  - 0x240 `Write64BitValueBottomOfPipeX` (18977)
  - 0x248 `Wait32BitValueX` (18984)
  - 0x250 `Wait64BitValueX` (18992)
  - 0x458 `ResetX` (27718)
  - 0x490 `Barrier` (27956)
  - 0x4a0 `AllocateFromCommandAllocatorX` (27999)
- **The one-slot question is settled by the header's own count**: `Barrier` is slot 146 = 0x490, as
  the title calls it. 0x488 is `SetComputeShaderLaunchParametersX` (27750). The reading's count put
  `Barrier` one slot early.
- The two slots the older layout lacks are `InsertGpuMarker` 0x1d8 and `InsertTimingMarker` 0x1e0
  (18900, 18906): `newer_slot`'s shift holds.
- No method is bound to a neighbour's slot in either form: the three tables share `list_table`'s
  slots and replace only the recorded ones at the same slots.
- Fixed: the comments of `METHODS`, `MORE_METHODS` and `NEWER_METHODS` gave the older layout's
  offsets only. They now give the older offset, the newer offset, and the header's name and line.
  Also `newer_slot`'s and `NEWER_METHODS`' text. Test
  `the_newer_table_has_the_headers_methods_at_the_titles_call_sites`.

### 6.3 The oracle with split lists

- **Every list is a case of its own**: each `ResetX` of a chosen list is one choice, and the
  every-n-th counter counts those. At n = 16 the cases are a uniform sample of the chosen passes'
  lists, fragments included. A job of pass 21 with a prologue list and the rest gives two lists,
  either of which may be sampled.
- **Waits no longer end a case** (they would have ended every case of pass 21, whose lists open
  with the prologue's wait). With the queue's cuts on, which the line needs, waits,
  bottom-of-pipe writes and syncs are recorded by the stream shadow too; they stay in its own list,
  which is never submitted.
  - A cut moves the case to the new host list (`list::rearm`, a mark in the log).
  - At each side's end its parts are compared: the waits each stands at and the writes each holds
    (`list::tail_of`, `oracle::compare_tails`).
  - Still not compared: lists with queries or copies (`copy_memory` touches shared bookkeeping),
    counted under "not compared" by that call. Per the reading, the three candidates have none.
- A list holding only a wait is a case with no host call and one part with one wait: it is counted
  as compared and equal if the stream's part is the same.
- **Its report** of a new kind of difference names the pass (`title+<offset>`), the list's place
  in its job (`list_in_job`: 0 for the job's first list) and the first differing call. The place
  is read as the context at TLS +0x12a8 with its job generation at `ctx+0x12194`, which the job
  increments (`ff 87 94 21 01 00` at `title+0x43c4466`, byte-checked with the others; the call
  right after it, at +0x43c4476, lands on the open at +0x4e8a350). It is counted per thread over
  the lists reset in the same (context, generation).
- The compute test:
  - on real D3D12 lists through the tap: a root signature, a root constant, `Dispatch`, and
    `ExecuteIndirect` with each side's own argument buffer compare equal; a constant of another
    value differs, named;
  - at the title level, the title's compute calls both ways without a pipeline (a translated
    pipeline is out of a test's reach): the same host calls.

### 6.4 What C1's run must show, and the starting set

- **Must show** (in addition to section 3):
  - the line "the title's pass is read at list resets" (all four byte runs matched);
  - the census by pass with the three functions under their offsets, and "none known" small;
  - host lists at submission about the three passes' lists a frame, with "left out" 0;
  - the oracle with cases compared for each pass (the warnings carry `pass` and `list_in_job`) and
    "not compared" only for reasons the reading allows (none for these three; any "query" or "copy"
    reason contradicts it);
  - parts in number and parts' waits equal (the prologue wait);
  - the device kept;
  - the shadow maps and the depth in the picture.
- **Against starting with all three:**
  - pass 21 is 22.1 % of the draws and binds 1.9 tables and 8.8 slots a draw (the reading,
    counted), about as many as a G-buffer pass. The brief's own condition was not to move passes
    that bind many tables before stage A: with pass 21 the table conversion of a fifth of the
    frame's draws runs on the title's recording threads, the failure the stream was built to end
    (`thin.rs` header: 160-190 ms a frame there before it);
  - pass 21 also brings the prologue wait, compute dispatches through the draw loop, and the most
    jobs (about 8 a frame);
  - starting with `pass=0x111c540,pass=0x1353d40` moves 7 % of the draws (the cascades in 14 % of
    the film's frames), tests the same kinds of method except the prologue wait (cascade 0 has it
    too, when the cascades run), and leaves the frame's recording cost nearly as it is.
  - My recommendation: start with the two, and add pass 21 when the census shows the title
    threads' cost a host call for the two passes.

### 6.5 Tests as run (tip `2c1d2de5c`, with `fast/combined` `959b163a8` merged, 2026-11-29)

- `victory-gpu --features diagnostics`: 920 passed, 1 failed, 50 ignored. The failure is
  `writers::tests::the_first_write_to_each_page_is_noted_with_its_callers` (known; it fails alone
  too, `writers.rs:609`).
- In an earlier run of the same tree before the last fixes, `list::tests::pooled_lists_are_reopened...`
  (known) and `list::tests::a_list_parked_past_the_bound_gives_its_host_list_to_the_pool` failed with
  only `list::` and `replay::tap` selected. The second passes alone, and all 28 `list::` tests pass
  on one thread. Read in the test: between `settle_pool` and its look at the pool another test's
  thread can take the list it pooled. The new tests take host lists from the same pool, so they
  make that race likelier (concern 8).
- New, passing: the five `list::thin` tests of 6.1 and 6.3,
  `list::oracle::tests::parts_are_compared_by_their_waits_and_writes`,
  `replay::tap::tests::compute_host_calls_are_written_down_and_compared`, and
  `list::tests::the_newer_table_has_the_headers_methods_at_the_titles_call_sites`.
- `victory-loader` 105 + 2 + 1; `victory-hle` 196 (9 ignored) + 1 + 1; `cargo check -p victory
  --bins` and the plain `cargo check -p victory-gpu --tests` pass.
- A fault the tests found and that is fixed here: the host side of a case did not mark its reset
  as a title call while the stream side did, so every real case would have read "the title's calls
  differ".

Concern 8 (added): the list pool's tests read a pool that other tests in the same process take lists
from; they can fail under parallel tests without a fault in the pool (sure of the race in the test
code; the code under test is not implicated).
