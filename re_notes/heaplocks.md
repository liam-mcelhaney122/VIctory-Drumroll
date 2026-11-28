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

8,887,302 slot writes of texture views (3,318,532 placed, 5,568,770 of texture objects);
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

## 3. Tests

(Filled in below with what was run.)
