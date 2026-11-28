# Host heap locks: the queue of textures picked by index (`fast/heaplocks`)

Branch `fast/heaplocks` from `fast/combined` at `bcc2f8d2e` (2026-11-28). Scope: the two locks of
`descriptor/host.rs` that the title's threads and our list threads wait at under the device's
`CopyDescriptorsSimple`: the slot's stripe lock (`Made`, one of 16,384) and the heap's queue of
textures (`HostHeap::textures`). Marked: *read* (in code at that commit), *measured* (in a named
file), *derived* (from what), *assumed*.

## 1. The reading, checked

### 1.1 Who takes which lock (read)

- **Stripe lock** (`Made::lock`, `index * 0x9E3779B1 >> 18`): taken by every maker of a host slot:
  `mirror` (from `descriptor::mirror < copy_simple` on the title's threads, from draws, the
  records', views', heap-sync and aside threads), `show_later`, `constant_in_place`,
  `unmake_stale` (one stale slot at a time), `mirror_buffers` (all of a table's stripes, in
  order). In `mirror` it is held from before the record's view is looked up until after
  `keep`; inside it: `note_buffer` (which takes `textures` through `queue_texture`, the heap's
  one `placed` mutex for placed texture views not read through tables, and `textures` again for
  stale slots), the host view's making (`make_twinned`: `CreateShaderResourceView` and the like
  into the host heap), `put`, `keep` (the slot's own mutex). It is what makes "a slot is written
  by one thread at a time" true, which `queue_texture` and `note_buffer`'s `spanned` rely on.
- **`textures`** (`Mutex<TextureQueue>`, one per heap; a `BTreeMap` of slot to `Waiting`):
  - writers: `queue_texture` for every write of a texture view (placed, or of a texture object),
    and for any write of a slot the `Queued` bitmap says may be queued; `note_buffer` for the
    slots a placed view made stale;
  - draws: `tabled_in` (`texture_slot_tabled`, once per slot and frame, if `Queued` says may);
  - the pass (`State::heap_textures`, from `heap_buffers` once a frame and from
    `early_textures`): `texture_slots_room`, `_remapped`, `_short`, `_page_written`,
    `_waiting`, `_due` (walks the whole map twice: `all_due`, `census`), then per handed-out
    slot `since`, `checked`, `recheck`, `later`, `held`, `mapped`, `done`: a lock take each.
- **What the queue protects** (read): which slots wait to be brought up to date for shaders that
  pick textures by a computed index, with when they are due, the write number the pass was
  handed (so a slot rewritten meanwhile stays as written), and looks/mapped/recheck state. The
  map is read only by the pass; writers only insert, replace or remove one slot's entry.

### 1.2 The figures (measured; script `tlsum`-style sums over the timeline JSON, events between
the first and last `a frame ends` of the window, 8 frames)

Run `bh-v1` (`tl-bh-v1`), title threads = threads named `victory-image-b99f..+0x2215ea1`:

| window | set | copies on title threads | title waits at stripe (`HostHeap::mirror < descriptor::mirror < copy_simple`) | title waits at `queue_texture` | `queue_texture`, all threads | list threads at `textures` (all sites) | heap pass: textures span |
|---|---|---|---|---|---|---|---|
| 200 s | front off | 17.76 | 6.70 | 4.08 | 8.40 | 3.15 | 3.16 |
| 208 s | front on | 7.53 | 1.41 | 2.46 | 6.64 | 3.48 | 3.02 |
| 216 s | front off | 7.59 | 1.80 | 2.05 | 5.26 | 3.58 | 10.76 |
| 224 s | front on | 13.76 | 2.49 | 7.94 | 9.70 | 2.23 | 6.46 |

(ms a frame.) `bh-l1` 216 s / 224 s: copies 5.48 / 14.94, title at stripe 0.23 / 4.21, title at
`queue_texture` 0.93 / 6.19 (the 216 s window is one where binding by holder's check runs; its
waits are low, its frame 62.8 ms).

What this says about the brief:
- The copies' cost (7.5-17.8 ms a frame) and the `queue_texture` waits over all threads (5.3-9.7)
  are the timeline's. Confirmed.
- "4.5-14.2 ms of it waiting at `queue_texture` and `mirror`" counts all waits under the copies,
  including `descriptor::view_at < HostHeap::mirror` (the views table's lock, 2.89 and 2.05 ms
  in the front-off windows, gone with the front). At the two host heap locks alone the title's
  threads wait **3.9 to 10.8 ms a frame** (sum of the two columns).
- The wait stacks are three frames deep: a title thread's wait at `queue_texture < note_buffer <
  mirror` cannot be told from the stack to come from `copy_simple` rather than a view write; the
  stripe waits do carry `copy_simple`.
- Who ended whom (1.9-9.3 ms a frame title-by-title at the stripe) was not re-derived here (the
  flow events were not followed); not checked.

### 1.3 What the queue is for, and what the title's writes say (measured, `bh-v1` run log, whole film)

8,887,302 slot writes of texture views counted by `note_buffer` (3,318,532 placed, 5,568,770 of
texture objects; the title's writes and our own makings of host slots from them alike);
3,970,592 of them writes of slots read through tables lately (queued with a grace of 8 frames);
4,784,832 entries taken out because a draw read the slot through a table; 255,602 uploads by the
pass (11,647 MB); 15,209 queued at the end, 11,093 of them waiting for their memory. So the pass
does real work (one upload per 35 writes), but almost every write enters the queue only to be
taken out by its draw a frame later. Each such write was a lock take on the title's thread.

## 2. The design

### 2.1 What was proposed (and judged)

Per-slot state in atomics, each thread's newly written slots in a list of its own taken over by
the pass once a frame, and `mirror` letting go of the stripe before the queue step.

- Correct in outline. The per-thread lists need registration and a hand-over per thread; a
  bitmap of marked slots (the heap's `Slots` form, already used for buffers) does the same with a
  word per 64 slots, and coalesces several writes of one slot into one entry for free.
- **Letting go of the stripe before the queue step is not needed and is the one risky part**:
  with the queue step lock-free the stripe is no longer held across a wait for `textures`, and
  keeping the step under the stripe keeps "one writer per slot at a time", which the merge of a
  slot's notes relies on (two writers' notes in either order could leave the queue with a removal
  for a slot that holds a texture: a missed upload). Not done.
- Not doing the work at all: the queue cannot go while textures picked by index are uploaded
  from title memory (255,602 uploads a film). What can go is the lock on the writer's side, and
  with it the per-write map insert: the title's writes only say "slot i now holds a texture view
  (from frame f, due at once or after the grace)" or "no longer", and only the last of these per
  slot between two passes matters. That is what the notes carry. A port that does not upload by
  descriptor writes at all (residency driven by the streamer's page events, which
  `texture_slots_remapped` already half uses) would remove the queue; that is a redesign of
  texture residency, not of this lock, and is not attempted.

### 2.2 What was built: notes (`VICTORY_HEAP_NOTES=1`; off by default)

`descriptor/host/notes.rs`. Per slot one `AtomicU64` note: flags (clear first, insert, seen, by
table, grace) and the write's frame (28 bits) and milliseconds (28 bits); a bitmap marks slots
with a note, and a flag says whether any is marked.

- A writer (title thread in `mirror`, still under the slot's stripe lock) merges its note into
  the slot's word with one compare-exchange and sets the mark: no lock, no map. A write of no
  texture view to a slot neither queued nor noted posts nothing (word read first, the queue's
  bit second).
- A draw's read through a table posts a removal by table (no lock); a placed view's stale slots
  get removals (no lock, no stripe of theirs: the word's total order stands in for the lock's).
- Whoever takes the queue for the pass and its bulk steps (`_due`, `_room`, `_remapped`,
  `_short`, `_page_written`, `_waiting`, `texture_news`, `_all_due`) applies every marked note
  first (`queue_all`). The per-slot calls of the pass (`done`, `later`, ...) do not: a waiting
  note is always later than the entry they act on, and is applied after them.
- The two forms work on one queue, so `VICTORY_AB` can alternate the switch live: a write under
  the lock first applies the slot's waiting note (`queue_one`).
- Orderings and the staleness bound are written at the top of `notes.rs`: a note whose post
  finished before a drain began is applied by that drain; one posted during a drain by it or the
  next; a removal is never skipped for a queued slot; the worst case is a removal noted for a
  slot just taken out (nothing). Against the form of before, a drained note gives one write
  number for several writes between passes, and `since` is the first insert's time.

### 2.3 Counters (both forms)

Frame line `host heap locks per frame (VICTORY_HEAP_NOTES now n)`: waits for `textures` at slot
writes, at table reads, at the pass and the rest; waits for the stripe lock in `mirror` (ms and
count, only takes that found the lock held: `try_lock` first); notes new, merged, removals that
were nothing, applied; writes under the queue's lock. The waits keep their timeline stacks (the
timed take is a macro in the caller).

### 1.4 The same in `combined2` (measured; `rootlayout-exe\tl-combined2`, 4 windows, 32 frames, 58.5 ms a frame; driver busy, so sizes, not clean times)

| window | copies on title threads | title at stripe | title at `queue_texture` | list threads at both locks | heap pass: textures |
|---|---|---|---|---|---|
| 200 s | 25.05 | 6.43 | 11.47 | 7.06 | 11.19 |
| 208 s | 6.56 | 1.02 | 2.38 | 2.82 | 3.01 |
| 216 s | 6.50 | 2.50 | 1.75 | 10.42 | 2.81 |
| 224 s | 7.58 | 2.26 | 2.77 | 2.39 | 1.71 |

Mean: copies 11.42 ms a frame (as the rank file says), the title's threads at the two locks 7.6,
the list threads at them 5.7 (of which the textures lock 4.0, stripes 1.7).
Per title thread (mean over the windows): 1.79, 1.75, 1.58, 1.48, 0.84, 0.19 ms a frame; the five
workers run 8 to 13 ms a frame each (`combined2-timeline-rank.txt`), and the render thread waits
for them 22 ms a frame. The list threads run 36 to 43 ms a frame each, 94.8 ms of list calls
summed. On the present's chain (rank file): "descriptors copied by the device" 0.84 ms a frame,
"the heap pass: textures" 0.53.

**What that means for this work (derived).** The two locks are real and are most of what the
device's copies wait for, but they are a small share of the workers' running: about one to two
ms of a worker's frame, and about 6 % of the list threads' list-call time. Removing them can
shorten each worker's jobs by up to that, which matters only where a worker's job is what the
render thread is waiting for at that moment; the chain passes through these spans for under
1.5 ms a frame. Expect the waits to drop and the frame to move little; the run decides.

## 3. Tests (run 2026-11-28 on `fast/heaplocks` after the merge of `fast/combined` `d0484f74c`)

- `cargo_slot.py test --locked -p victory-gpu --profile quick --features diagnostics --lib --
  descriptor::host`: 57 passed, 0 failed, 1 ignored (exit 0). The build before the last change ran
  56: 55 passed, 1 failed (`slots_read_through_tables_leave_the_texture_queue` in the alternated
  form: write numbers followed the drain's order, not the writes', which changes which slot the
  pass serves first after a switch). Fixed by draining in write order and by applying waiting notes
  first under the lock; that is the 57-pass build.
- New tests: in `notes.rs`, `a_merged_note_is_what_its_operations_leave` (every sequence of up to
  three of the six operations, from a queued slot and from one not: the merged note leaves the
  queue as the operations one by one), `a_drain_applies_its_notes_in_the_order_of_their_writes`,
  `a_removal_of_a_slot_not_queued_is_nothing`, `notes_wait_for_the_drain_and_merge`,
  `writers_and_one_drain_lose_nothing` (six writers, 300 slots each, 400 rounds, a drain thread
  all the while; each writer checks every 50 rounds that a drain begun after its posts leaves its
  slots as its last operation says; at the end every slot is as its last operation left it and
  every queued slot has its bit), `table_reads_from_other_threads_order_with_the_writes`. In
  `host.rs` (need the card): `slots_read_through_tables_leave_the_texture_queue` now runs the old
  form, the notes, and the two alternated at every step; `notes_and_the_lock_leave_one_queue`
  (switches between the forms with notes waiting).
- The full suite (`--profile diag`) and the check without diagnostics: section 3.1.
- No round-trip or difference check covers this queue: the views' round trip and the bind check
  compare descriptor records and slots, which the notes do not change (the host slots are made as
  before; only when the pass learns which to look at changes).

### 3.1 The full suite (run on the merged tip `97fc546c6` + the notes' commit)

- `cargo_slot.py test --locked -p victory-gpu --profile diag --features diagnostics --lib`: 830
  passed, 0 failed, 49 ignored (exit 0).
- `cargo_slot.py check --locked -p victory-gpu` (no diagnostics): exit 0; 17 warnings, none in
  `descriptor.rs`, `descriptor/host.rs` or `descriptor/host/notes.rs`.
- Not built: the application binary (`--bins`); not staged.

## 4. The run asked for (not made)

One title run of the diag build of this branch's tip, staged in a folder of its own when granted,
with `bh-v1`'s settings (run 24's redirect settings, `VICTORY_OWN_RESOURCES=1`,
`VICTORY_VIEWS_SHAPES=1`, binding by holder not set, no check, world captures; the views' front
and the padding clearing at their defaults, on), and:

- `VICTORY_AB=8,VICTORY_HEAP_NOTES` (notes on in odd phases);
- `VICTORY_TIMELINE=200+208+216+224,8` (in `bh-v1` these windows fell off, on, off, on).

Read: the frame line `host heap locks per frame` by phase (waits at slot writes, table reads, the
pass, stripes; notes new/merged/applied; writes under the lock); in the timeline windows the
title's threads' waits at `HostHeap::queue_texture` and `HostHeap::mirror < descriptor::mirror <
copy_simple`, the copies' span, the render thread's waits at `title+0x43c3d5d` (its workers' jobs)
and the list threads' waits at the heap's locks; the frame over paired phases as in 10.27 of
`bindholders.md` (each on phase's median against the mean of the two off phases around it).

What each outcome means:
- Waits at slot writes and table reads near 0 in on phases, title stripe waits down: the form does
  what it was built for; the copies' span should fall by about those waits (1 to 11 ms a frame in
  the measured windows).
- Stripe waits still high with notes on: the stripe holder's other work (the heap's one `placed`
  mutex, the view making) is next; not built.
- Frame ratios near 1.0 with the waits gone: the locks were off the present's chain, as the chain
  (under 1.5 ms a frame through these spans) suggested; the switch can still go on for the
  title's threads' sake.
- Frame lower in most pairs: keep it on by default after a picture check.
- Textures late or missing in on phases (captures; the `textures shown` line): the drain misses
  something; turn it off and report.

## 5. For whoever stages the combined run (`VICTORY_HEAP_NOTES` among the `VICTORY_AB` switches)

**(1) The frame line.** It begins `host heap locks per frame (VICTORY_HEAP_NOTES now <0|1>)` and is
printed with the heaps' records' lines (`descriptor::sync_line`), per frame over the line's frames,
and only when some count is not 0. Its fields, in order:
`waited for the queue of textures at slot writes <ms> in <n>` (title threads and ours writing slots),
`at table reads <ms> in <n>` (draws), `at the pass and the rest <ms> in <n>`,
`for slots' stripe locks in mirror <ms> in <n>`, then `notes <new> new, <merged> merged,
<nothing> removals that were nothing, <applied> applied; <locked> writes under the queue's lock`.
A wait counts only when the lock was found held (`try_lock` first). Take each line to the phase
it lies wholly inside (the `now` flag says which side) and compare medians by side.
Expected if the form works: on phases have `at slot writes` and `at table reads` near 0 and
`writes under the queue's lock` 0; off phases have `notes ... new` 0 and `applied` small (only
the first pass after a switch carries notes over).

**(2) The timeline sums (the method of the tables in 1.2 and 1.4).** Per window JSON
(`timeline.<s>.json`): keep only events whose `ts` lies between the first and the last instant
named `a frame ends` (that is the window's frames; the file holds more before and after), and
divide by the number of those instants minus one. Title threads: `thread_name` metadata
containing `victory-image-<hash>+0x2215ea1` (the title's thread start; the render thread is one of
them, told apart by its stacks, `bindholders.md` 10.29). For waits (`cat` `wait`), take the first
part of `args.at` before ` < `:
- `descriptor::host::HostHeap::mirror` with `copy_simple` anywhere in `args.at`, title threads:
  the stripe lock under the device's copies;
- `descriptor::host::HostHeap::queue_texture`, title threads, and all threads;
- `descriptor::host::HostHeap::` followed by `queue_texture`, `texture_slot*`, `texture_slots*`,
  `tabled_in`, `texture_news`, on threads named `victory-list-*`: the list threads at the queue;
- (`descriptor::view_at` is the views table's lock, not one of these two: keep it apart.)
Spans (`cat` `Span`): `descriptors copied by the device, one range` on title threads, and
`the heap pass: textures` on all threads. The render thread's waits for its workers: waits at
`title+0x43c3d5d < title+0x23cf4f2` (the window's `.txt` lists them under the render thread's waits).
Compare on against off windows in pairs, not one window alone (the windows of one set differ by
2 to 4 times in 1.2 and 1.4). Assumed, not checked in a run: the lock-taking macro (`lock_at!`)
expands in the caller, so the wait's first frame should still be the caller's name in both forms;
if the stacks name `lock_at` or `try_lock` instead, sum by the second frame.

**(3) Signs that the drain misses something, in counters.**
- Over a whole on phase, `applied` should equal `new` within one frame's worth (each new note is
  applied once; merged notes add nothing). `new` clearly above `applied` phase after phase means
  notes are left in their words: missed drains.
- The frame line's `textures picked by index: <n> uploaded so far (<mb> MB), <w> waiting, <a> passed
  over unmapped`: the uploads per frame (difference of `uploaded so far` between lines) and
  `waiting` (the queue's size) should be alike in on and off phases with the same
  `texture slots written so far` growth. Uploads per frame falling in on phases, or `waiting`
  draining towards 0 while slots are written as before, means writes do not reach the queue.
- The queue's census at the end (`textures picked by index, the queue: <n> slots, <due> of them due
  (the oldest written <f> frames ago)`): an oldest due slot of many frames in a film that had none
  off means notes applied late, beyond the bound of one pass.
- The `textures shown` line (`crate::texlate`): later showing in on phases.
Any of these: set `VICTORY_HEAP_NOTES=0` and report to the descriptor heap's owner; the form of
before is whole with it off.
