# Stage C beyond C0: host lists for the rest of the frame (branch `fast/hostlists1`)

Off `fast/hostlists0` `5f069db16`, `fast/combined8` `5c59adcaf` merged (clean). 2026-11-29. No title
run, no replay run. Words: **read** (code or the title's image, place named), **measured** (a run's
log or a test of mine, named), **derived**, **assumed**. Image offsets are `title+0x...` of build
1.0.2.1 as read by `re_notes/passkinds.md` (branch `fast/passkinds` `a118e1ddf`); none is new here.

## 1. Textures of a host-form list come up to date at submission (part 1)

### 1.1 What was wrong (read)

- `texture.rs` `upload_from` decided at the bind whether to record the copy of a texture's staging
  buffer into its host copy: skipped when `uploaded && !dirty`. `dirty` is set by the staging
  buffer's check (`Staging::refresh`, a `Step::Texture` of the list), which runs at submission. So
  the decision used what the check of an *earlier* submission had found (the code's own words: "a
  frame late where every list of the frame was recorded before that check").
- In the stream form the bind runs on a list thread after the title's `ExecuteCommandLists`, so an
  earlier submission's check has often already marked a fresh write; in the host form the bind is
  the title's call, before any check that could see a write made after it. Run 8's oracle saw
  that once (`re_notes/hostlists0.md` 7.1, class b: a 128 x 72 R32_FLOAT texture in the cascades'
  first list).
- On the console the card reads the texture's memory when the list runs: a title write after the
  recording and before the submission is legal and must be seen (assumed of the console from the
  header's memory model; the title's code was not read for such writes).

### 1.2 What is built (read in my code; tested where said)

- A host-form method sets a thread-local while it runs (`thin::host_call` -> `host_form_now`); the
  oracle's shadow stream has `in_shadow`. With either, `upload_from` does everything up to the
  decision as before (the host-written shortcut, the list's first use, the staging buffer made,
  card-only and landing touches, the on-demand judgement), then **registers** the texture on the
  host list (`HostList::defer_late`, a `texture::Late`) beside its `Step::Texture`, tells the
  oracle (1.4) and records nothing in the list.
- At submission (`host.rs`, the loop over the lists in order): after a list's steps, if it has
  registered textures, the checks still pending are finished first (`Batch::front_textures` for
  those being refreshed beside, `Batch::refresh_textures` for those gathered for the flush); then
  the list's prelude (`HostList::prelude`) asks each `Late::decide`: copy when never uploaded or
  detiled since (`late_upload_due`); records an aliasing barrier where the bind's upload did
  (pool textures, first upload), moves the texture from its real state to the copy destination,
  copies (the same footprint loop as the bind's), then to the state the list starts with (or back
  to its real state if the list's states do not name it); after the prelude is closed,
  `Late::recorded` marks the staging buffer uploaded and clean and does what the bind's deferred
  steps did after the check (`levels_changed_after` for a grown copy; on-demand tiles' `uploaded`
  and `levels_waiting`, else `note_held`).
- Preludes are recorded on the submitting thread in submission order, so the first list in that
  order that reads a changed texture uploads it and later ones find it held (derived).
- **Kept at the bind**: a host copy still to be made whole from the store (`texstore` prefill:
  counted "at the bind"); every stream list, unchanged. `VICTORY_HOST_TEXTURES_LATE=0` restores the
  bind's upload for host-form lists too.
- **Not asked again at submission**: whether the host copied into the texture. Asked at the bind as
  before; a copy recorded after the bind (by this list or another) marks the texture at once, and
  this list still runs before that copy and reads the title's bytes (derived; my first version
  asked at submission and would have dropped exactly the upload before a partial copy into it).
- Counts in the per-second stage C line: "textures of host lists decided at submission N (copied,
  held), at the bind N".

### 1.3 How it sits with `VICTORY_OWN_TEXTURES` (`fast/owntex` `e7bee5898`, read)

- The own-texture path lives inside `Staging::refresh` (`owntex::takes` -> `refresh_announced`:
  detiled when an announcement over the texture's bytes is newer than the one it was detiled at).
  Its upload is "once per announcement, at the next use" (`re_notes/owntex.md` table).
- With this change, for host-form lists that next use's copy is decided after the refresh of its
  own submission, so an announcement made between the call and the submission is in the copy. The
  path itself is untouched; `fast/owntex` does not touch `texture.rs` or `host.rs` (read in its
  diff against `fast/combined8`), so the two merge without conflict (assumed until merged).
- What neither form fixes: a write the check cannot see (owntex's "unannounced" class, a missed
  watch or guard) stays stale in both forms.

### 1.4 The oracle and the figure "a texture upload on one side only" (read; tested)

- Both sides register at their bind (host side on the title's thread, shadow on a list thread),
  and the registration is told to the oracle as a call that carries only the mark
  (`oracle::told_own` -> `tap::note_own`, slot `u16::MAX`, no host call counted). The comparison by
  what own work is for (`OWN_TITLE`) then compares the sets of textures each side registered.
- So the figure goes to 0 where both sides name the same textures, which is what it can know now.
- **What it then hides:**
  - whether the copy was made at submission (the decision follows the check, which the oracle
    never sees: preludes are not recorded by either side);
  - whether the check saw the title's write (watch, guards, hash, announcements);
  - the bytes copied;
  - textures brought up some other way: alias copies, `read_cast`, zeros for a first copy into a
    texture, the texture pass of index-picked textures (`draw.rs`), store prefills (kept at the
    bind: those still compare as calls);
  - stream lists, which still decide at the bind (outside the oracle: it compares host-form lists
    only).
- A non-zero figure now means the two binds named different textures for the same title call,
  e.g. the host-written shortcut answering differently at the two moments (`host_written` is set at
  a copy's recording).

### 1.5 Tests (part 1)

- `host::late_upload_tests::a_texture_written_after_the_call_is_uploaded_in_the_prelude_at_submission`
  (host device): a list names a 4 x 4 R32_FLOAT texture whose upload buffer holds 1.0; the buffer is
  rewritten to 2.0 after the call and the check's verdict set; the prelude records the copy and the
  barriers; prelude, list and a read-back run on a queue of the test's; the card holds 2.0 and the
  device is kept. Decided at the call (texture held then), nothing would have been copied.
- `host::late_upload_tests::a_texture_found_held_at_submission_gets_no_copy`: no copy, no prelude,
  nothing left after a reset.
- `texture::late_tests::a_write_between_the_call_and_the_submission_is_uploaded_when_decided_after_the_check`.
- `list::oracle::tests::a_texture_decided_at_submission_is_compared_by_its_mark_alone`: equal marks
  compare equal and count no host call; one side only, or another texture, differs.
- Not tested: `upload_from`'s late branch with a real title texture (no test makes one), the
  submission loop's order (the device test calls `prelude` directly).

## 2. The oracle's missing mappings (part 2)

### 2.1 Root unordered-access views (read in `draw.rs` `root_uav`)

- Direct form (`bounded_root_srvs` off): the host address of the copy's 16-byte-aligned place is
  told to stand for the title address (as root views already were). Before, it was compared by the
  one-to-one matching: a first meeting of two host addresses passes whatever they stand for.
- Table form: the list's own dynamic slot is told to stand for (the kind, the title address); the
  root shader-resource views made as tables (`root_srv_table`) likewise with (the title address,
  whether biased). A slot reused for another view broke the one-to-one matching before.
- The faults buffer (`SLOT_FAULTS`) is process-wide, the same on both sides: left to the matching.

### 2.2 Our words among root constants, both layouts (read in `draw.rs`)

- The C0 form told every word of ours as a name. By `host_word`: the title addresses of root views
  (`USER_ROOT_ADDRESS`) and of buffer views (`USER_VIEW_ADDRESS`; `descriptor::host::view_address`
  returns the view's *title* address), the view bias, sampler slots and the dispatch zeros are
  values the title's state gives. As names they could not show a title view that changed between
  the host form's call and the stream's run. Now only `USER_MEMORY_BASE` (the list's own views of
  title memory) is a name (`own_word`); the rest compare by value.
- The fixed layouts (`fixed_words`, `send_constants`) told nothing before: a table's place made for
  the draw differed by value between the sides (each side's own dynamic slot), and our words were
  values. Now the same rules apply there, with the word's place in the tap's account of a call
  that sends only a span (`told_at`).
- **A table made for the draw now stands for the title records it was made from** (both layouts,
  only on armed lists: `oracle::armed`, `State::table_meaning`): the title's table handle and the
  `descriptor::view` records of the group's descriptors (up to 1,024), as one digest. Before, the
  made table's place was a name of the list's own, so a title rewrite of the table between the call
  and the stream's run (legal on the console until the list runs) was invisible: the descriptor
  analog of part 1. Costs: a read of the records per made table on armed lists only; each read is
  counted by `tablereads` as a read of the view's site (diagnostics only).

### 2.3 Tests (part 2): each mapping fails on a real difference

- `replay::tap::tests::root_unordered_views_slots_and_fixed_words_compare_by_their_meaning` (real
  D3D12 lists through the tap): the same meanings on each side's own buffer, slot and own word
  compare equal; another title address behind the root UAV, another view behind the slot, another
  title word each differ, named by the call; untold, the views pass by their first meeting and the
  own word differs.
- `list::oracle::tests::a_table_made_for_the_draw_compares_by_its_records`: two places from the
  same records are equal, rewritten records differ, untold the place's first meeting passes.
- `draw::oracle_word_tests::only_the_lists_own_words_are_names`, `a_word_is_told_where_the_call_carries_it`.
- Not tested: that `draw.rs` tells these at a real draw (a translated pipeline is out of a test's
  reach, as in C0).

## 3. The rest of the frame, kind by kind (part 3)

### 3.1 Built

- `VICTORY_HOST_LISTS=set=<name>` (also `!set=`), sets from `re_notes/passkinds.md` 3 in stage C's
  order: `depth` (`+0x657280`, `+0x1353d40`, `+0x111c540`, `+0x132b9a0`), `gbuffer` (the nine
  buckets with draws and the two empty bucket passes), `scene` (74, 79, 81, the set-up passes, 66 and
  82), `mixed` (ids 1 `+0x15b4aa0` and 11 `+0x1258ad0`), `compute` (`+0x47df60`, `+0x93cd10`,
  `+0xd3ac60`, `+0xc02530`). Any `pass=` still works; sets add their passes as `pass=` terms.
- Counted and in the stage C line: lists chosen to be host lists that stayed in the stream for want
  of a host list (`reset_title`, `new_list`; before, one warning for the whole run), and
  submissions left out whole (every list of them left out).
- `thin::on()`: when `VICTORY_THIN=1` is asked for and the host or the line is not up at the first
  list, an error says so (before: the whole run silently without stream and host lists).

### 3.2 What each kind needs that the first two passes did not (read, derived where said)

| kind | methods beyond C1's (passkinds 8-10) | host form today | what is missing, whose |
|---|---|---|---|
| G-buffer buckets (`set=gbuffer`) | the bucket markers' `Write32BitValueBottomOfPipeX` (deferred on the list, as in C1); no wait expected (prologue argument 0) | takes them (same methods, same submission path) | **tables read at the call**: the buckets bind 1.7-2.6 tables a draw; the records are read at the title's call (2.2), the stream reads them later. With stage A's places (`VICTORY_VIEW_PLACES`) a table bound by place is written where the title writes its views, so the host form reads what the card would; without it a rewrite between call and submission is drawn stale (now visible to the oracle). Stage A's. Cost: the conversion on the title's threads (accepted, stages A and B) |
| ids 1 and 11 (`set=mixed`) | copies (`CopyBufferRegion`, `CopyTextureRegionX`, `CopyResourceX`), queries (1), 64-bit signals through the interface, waits, compute `ExecuteIndirect` at volume, 19 and 6 tag changes a job | takes them: copies record onto the list or defer to submission (`buffer_copy`, `place_copy`, `defer`), a title-written copy source is now uploaded in the prelude (part 1), read-backs and query results are held by the host list until it has run | **the oracle cannot compare them**: lists with copies or queries are "not compared" by that call (`thin::shadow_takes`), because the shadow stream would repeat record-time side effects (`texture::host_written`, `consttable::copy`, `ownbuf::beside`, `place_copy`'s bookkeeping, `card_writes`). Widening needs each copy method split into its recording and its side effects so the shadow records without the second: mine, not done. `host_written(dst)` is set at the title's call in the host form, earlier than the stream: a stream list submitted earlier that samples `dst` then skips its upload (C0 concern 1, now wider) |
| local-light shadows (`pass=0x657280`) | the prologue's `Wait64BitValueX` opening lists, compute dispatches through the draw loop, about 8 jobs a frame, list closed right after the wait by a tag change | takes them; a wait before any work joins the gate (C0 tests) | nothing new in the form; tables as for the buckets (1.9 a draw) |
| compute passes (`set=compute`, `+0x47df60` first) | compute root bindings and dispatches only (passkinds: tables, no draws) | takes them (`kind=2` lists too: same methods, `back_list(kind)`) | tables as above; compute `ExecuteIndirect` arguments are refreshed at submission (`execute_indirect`: `args.refresh` defers), so they are read when the card runs (read) |
| copy queue lists (`kind=3`) | copies only | takes them | the oracle's "not compared" as for 1 and 11 |
| lists outside a job (render thread passes 62 and 64, kind 1 contexts) | not read | `all` takes them (pass unknown); `pass=`/`set=` cannot name them, by design ("none known") | which passes the render thread records: not read (passkinds 11) |

Common to all kinds (read):
- **Resets inside a job**: every worker pass takes and resets its lists inside the job
  (passkinds 8.3), so `pass=` names every fragment. A list another thread closes (`+0x2474f80`, not
  read when) is closed on that thread in both forms alike.
- **Barriers and states at submission**: per list in both forms (`HostList::states`, preludes);
  barrier groups pass only the count in both.
- **Indirect arguments**: refreshed at submission in both forms; the clamp is our own work at the
  bind (compared as own work).
- **Our stand-ins at binds**: the ambient stand-in runs at the title's call in the host form and
  reads our clock then (own work; not recorded in the shadow since C0).

### 3.3 Where `VICTORY_HOST_LISTS=all` stands (derived)

- Every list kind takes the host form with the code as it is; nothing is known to break on the
  card from the form itself (not run).
- The census reads "none left out" when the stage C line shows `lists replayed by list threads 0`
  and `chosen but kept in the stream 0`, and `left out without a recording 0`.
- The oracle can be clean only for lists without copies and queries; for 1, 11 and copy lists it
  says "not compared", which is not "equal".
- The real risk left is descriptors read at the call (3.2) where stage A's places do not serve.

## 4. Deleting the stream (part 4, design only; nothing deleted)

### 4.1 What the stream's machinery is there for (read)

- `queue/behind.rs`: a submission with the stream on becomes one `Job::Lists(queue, recordings)`;
  the lane `settle`s it (waits for every recording to be translated), `met` asks `done()`, and
  `unfold` turns it into `jobs_of(queue, backs)` over the lists of ours the recordings went to.
- A host list's submission already goes the same way only to fit it: `hand_to_back` swaps what it
  recorded onto a list of ours, `Recording::finished` wraps it as done, and the lane unfolds it at
  once.
- Without the stream (`VICTORY_THIN` unset) `behind::submit` takes `jobs_of(this, lists)` over the
  title's own lists, each of which holds its host list (`list::detach` swaps in a fresh one).
  **So a frame of host lists is the direct form (decision 0007) plus what C0 and this branch add
  to it**: `host_call` (the "follows an indirect execution" flag from the list's last call, the
  census, the oracle's title marks, `host_form_now`), the close that leaves refreshes to the
  submission (`close_host_form`), and textures decided in the prelude (part 1).

### 4.2 The steps (derived)

1. **Give every title list the host form's table** (`HOST_FUNCTIONS` / `NEWER_HOST_FUNCTIONS`) at
   creation and at reset, whatever `VICTORY_THIN` says; drop the per-reset choice
   (`reset_title`, `forms::choose`) and `Form::Stream`.
2. **Submit by `jobs_of` over the title's lists** (the branch `behind::submit` already has); drop
   `hand_to_back`, `Recording::finished`, `Job::Lists`, `Ask::Lists`, `folded`/`unfold`/`settle` of
   lists. Move the counts of `thin::submitted` there: each list detached is a host list submitted
   (`forms::submitted_host`, the port line's `HostListsSubmitted`), each list with nothing to
   detach is `forms::missing` (the error line), a submission of only such lists is
   `submission_left_out`. Today `jobs_of`'s path counts none of these (read: it is the path of
   runs without the stream, which never had the counters).
3. **Delete the stream from the default path**: `Front`, `Recording`, `translate` and its piece
   logic, the four `victory-list-*` threads (`start`), the back lists and their pool (`BACKS`,
   `back_list`, parking), `THIN_FUNCTIONS` and the stream half of the generated rows, the `RESET`
   op, `thin::on()`'s `OnceLock` and its dependence on the host and line being up at the first
   list. The port line's `ListsReplayed`/`CallsReplayed` stay as zeros by construction (or go).
4. **The oracle needs a second side.** It compares the host form with the stream; without the
   stream it compares nothing. Two ways, my recommendation the first: keep the translator as a
   diagnostics-only shadow (the `Both` form: the stream is written and run on a list thread started
   only when `VICTORY_HOST_LISTS_ORACLE` is set, its list never submitted); or compare against a
   capture replay (`replay::record`), which C0 found sees host calls but not the conversion.
5. **Only then remove the switch** `VICTORY_THIN`.

### 4.3 What must hold before step 1 (the evidence, not yet measured)

- A whole-film run with `VICTORY_HOST_LISTS=all`: the stage C line at "lists replayed by list
  threads 0", "chosen but kept in the stream 0", "left out without a recording 0", "submissions
  left out whole since the start 0"; the oracle with no kind but our own work's and "not compared"
  only for copies and queries; device kept; the picture whole against a stream run at matched film
  places.
- Stages A and B thin enough that the title's five recording threads carry the conversion (plan
  P.1: "needs A and B to be thin"); not this branch's to judge.

### 4.4 The silent drop (done, read in my code)

- `behind::submit` returned on `recordings.is_empty()` without a word (study concern 1). C0 made
  each list left out counted and named (`forms::missing`); now a submission left out whole is said
  too (`forms::submission_left_out`: an error line, the first 16 then every 1,000th, and a count in
  the stage C line). The `jobs_of` path (stream off) still counts nothing (4.2 step 2).
- `thin::on()` asked for and off at the first list now says why (an error line naming the host and
  the line).

## 5. Concerns about the old code (read unless said)

1. **Descriptors are read at the title's call in the host form** (`draw.rs` tables made at the
   bind from the title's records), later in the stream; the console reads them when the list runs.
   The two passes of run 8 already had this. The oracle could not see it until 2.2's table meaning.
   Stage A's places are what makes it right.
2. **Stream lists still upload textures "a frame late"** where only their own submission's check
   finds a write (`upload_from`'s comment): the stream form is not the console's either; part 1 fixes
   it for host-form lists only.
3. `texture::host_written` is set when a copy is recorded, uploads are decided later; a list
   submitted before the copy's list but recorded or translated after it skips its upload (C0 concern
   1). Wider in the host form, where copies record at the title's call.
4. `HOST_WRITTEN` is cleared only at the resource's release: a texture the host copied into once is
   never uploaded from title memory again, even if the title writes it later (the shortcut's own
   comment).
5. `forms::Selection::picks`: any `!pass=` (now also `!set=`) term makes every list whose pass is
   unknown stay in the stream, so `all,!set=compute` is not "all but compute".
6. The oracle reports only the first difference of each title call (`compare`): counts by kind are
   lower bounds.
7. Once any list is armed, `oracle::naming()` is true for the whole run: every list on every thread
   then pushes meanings into thread-locals (cleared at 64), a cost on the title's threads in oracle
   runs. My table meaning is gated by `armed` for that reason.
8. Preludes are never compared by the oracle (neither side records one): transitions from the real
   state, twin copies and now the late uploads are outside it.
9. `thin::on()` was decided at the first list made, silently off if the host or the line was not up
   (now said, 4.4).
10. `jobs_of` (the path without the stream) counts no list left out and no host list submitted
    (4.2 step 2): a run without `VICTORY_THIN` has no stage C figures.
11. The census times a host-form call as wall time inside it (waits and preemption included), as
    the stream's line does (C0, study concern 2).
12. `Batch::refresh_textures` is now called per host-form list with late textures before its
    prelude: with several such lists the textures' wide refresh is split into more, smaller runs on
    the submitting thread (cost only; not measured).
13. `Recording::finished` carries the kind only, no pass: what is submitted cannot be told by pass.

## 6. What the next runs' lines must show

- **The same set as run 8/9** (`VICTORY_HOST_LISTS=pass=0x111c540,pass=0x1353d40`, oracle 16,
  census) on this branch's tip:
  - stage C line: "textures of host lists decided at submission" above 0 with "copied" well below
    it (most held), "at the bind" near 0; "chosen but kept in the stream 0"; "left out without a
    recording 0"; "submissions left out whole since the start 0";
  - oracle: no "a texture upload on one side only" (run 8 had it once); no kind naming
    `SetComputeRootUnorderedAccessView`, a root view's table slot, or `SetComputeRoot32BitConstants`
    / `SetGraphicsRoot32BitConstants` arguments past 3, unless it is a real title change (then the
    first instance's detail names the call and the words: read it before calling it each side's
    own); "what was mapped" now lists "a root unordered-access view", "... view's slot", "a table
    made for the draw, by its title records";
  - a kind of "SetGraphics/ComputeRoot32BitConstants argument N has another value" where N is a
    made table's word means the title rewrote that table's records between its call and the
    stream's run: the descriptor timing of 3.2, real, stage A's to cure.
- **Then by sets, one per run, each for a whole film**: `set=depth`, then `set=depth,set=gbuffer`,
  then `...,set=mixed`, then `...,set=scene,set=compute`, then `all`. Each: the same lines; for
  `mixed` and `all` the oracle's "not compared" by copy and query calls is expected (3.2).
- `VICTORY_HOST_TEXTURES_LATE=0` gives the old upload at the bind, for a split if a picture differs.

## 7. Tests as run (2026-11-29, `fast/combined8` `5c59adcaf` merged cleanly)

- `victory-gpu --features diagnostics`, whole suite on the tree of parts 1 to 4: 965 passed, 2
  failed, 50 ignored. Failed: `writers::tests::the_first_write_to_each_page_is_noted_with_its_callers`
  (the known one; fails alone too, `writers.rs:609`, also on the part-1 commit with parts 2-4
  stashed) and `texture::ahead::tests::a_placed_texture_is_filled_ahead_of_the_lists` ("not taken";
  passes alone, and alone on the part-1 commit: a race with other tests over the process's
  resources, not code of this branch). An earlier full run had
  `list::tests::pooled_lists_are_reopened_handed_out_and_freed_when_idle` fail once (passes alone;
  C0's concern 8).
- Faults the runs found in my own tests, fixed: the oracle test named slot 7 where its helper names
  0-2 (an index panic); the tap test bound a made-up table handle with no heap set, which **crashed
  the test process** (access violation in the driver's recording): now real slots of a
  shader-visible heap.
- A fault the runs found in the old tests, fixed: `oracle::naming()` was switched on only by
  `Case::arm`, so the tap's tests (which arm lists through `tap::arm`) passed only when another test
  had armed a case first; run filtered, C0's
  `host_words_told_by_their_meaning_compare_by_it` failed. Now `tap::arm` switches naming on.
- `build --release -p victory --features diagnostics --bins`: finished (one pre-existing warning,
  an unused doc comment in `draw.rs`).
- No replay was run: the capture's replay is below the list methods (C0 section 5) and serves no
  question here.
