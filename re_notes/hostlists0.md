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

(filled in below as they run)

## 3. The proposed C1 run

(below)

## 4. Concerns about the existing code

(below)

## 5. Not verified

(below)
