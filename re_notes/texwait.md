# Textures "waiting for upload": what they are, what bounds the uploads (`fast/texwait`)

Branch `fast/texwait` from `fast/combined` `d0484f74c`, with `fast/heaplocks` `97fc546c6` merged in
(asked: anything touching `descriptor/host.rs` builds on it). 2026-11-28. Marks: *read* (in code
on this branch), *measured* (named file), *derived* (from what), *assumed*.

## 1. What the count is (read)

The frame line's "textures picked by index: ... N waiting" (bench `tex_waiting`, summary
"textures waiting for upload") is `HEAP_TEXTURES_WAITING`, stored from
`TextureQueue::census()[0]` at every texture pass (`draw.rs` `heap_textures`): **the number of
entries in the heap's queue of texture slots**, whatever they wait for. It is the same queue
`fast/heaplocks` made lock-free to write into (its notes 1.1). It is not a count of textures
missing on the card. An entry is one of:

| kind | how it gets there | is its texture shown whole? |
|---|---|---|
| never looked at, due later | a write of a slot a draw read through a table within 240 frames: due 8 frames on (`TABLED_GRACE`), normally taken out by that draw (`tabled_in`) | the draw that reads it uploads it at once |
| never looked at, due now | a write of a texture view; memory mapped/unmapped/written under a placed view (`changed`) | not yet: shows what the slot showed before (see 2) |
| memory away | the pass found its memory unmapped (`later`); looked at again after 1, 2, 4 ... up to `most` frames, or due at once when the runtime tells of a mapping there | no: the title has no bytes there |
| uploaded in part | uploaded with the part that is mapped (`partly`) | in part |
| uploaded whole, for a look again | `recheck`: a 48 KiB fingerprint looked at 4, 12, 40, 120, 400 frames on | **yes** |

The existing census line ("N slots, D due, A waiting for their memory, P uploaded in part")
counts the last kind among "waiting for their memory": `recheck` sets `looks = 1` and the census
counts any `looks > 0` without a partial upload as away (`descriptor/host.rs` `census`).

## 2. A texture's states, and what a draw samples meanwhile (read)

1. The title creates a placed texture: a description only. No host copy until something reads it
   (the memory line's "title textures have no host copy": 75,000-81,000, 27-29 GB of title memory
   by the end of topmip-2, measured; nothing asked for them).
2. The title writes a view of it into a heap slot (`queue_texture`): a queue entry.
3. A draw that reads the slot **through a table** makes the host slot and records the upload in
   its own list before itself (`readable`, `texture::upload_from`); the entry leaves the queue.
   Most writes end here (heaplocks: 4.78 of 8.89 million in `bh-v1`).
4. A slot only **picked by index** waits for the pass (`heap_textures`, about two a frame,
   measured in the diagnostics line "the pass per frame"). Memory unmapped: no host texture,
   looked at again; still away 3 s after the first such look (`VICTORY_TEXTURE_AWAY_MS`), the host
   slot is made **null (reads zero)**. Mapped in part: uploaded with what is there (the small
   levels arrive first), looked at again next frame. Mapped: the host copy is made (only the levels
   the view shows with `VICTORY_HELD_LEVELS` on), the upload recorded into the pass's list; the
   bytes are detiled at that list's submission (`run_deferred`, "textures, ms" 0.2-2.0 a frame in
   topmip-2's summary).
5. Until that submission has finished on the card, the slot shows (with `VICTORY_SHOW_AFTER=1`,
   installed): **a 1x1 grey texture** (0x80 in every channel; `neutral`) for a texture new to the
   slot of a 2-D or 2-D array view (null for other kinds), or what it showed before if that was a
   view of the same texture (`Kin`, `keep_shown`): **an older, coarser level**. Then the next pass
   (or the uploads-ahead thread) makes the slot from the new view (`texture_slots_flip`).
6. The title streams a sharper level in: it writes a new view starting at a lower level; the slot
   is queued again (5 repeats: the coarser level is shown until the new upload has run).
7. Whole and uploaded: looked at again by fingerprint up to five times, then out of the queue.

So what the owner sees as "flat" can be the grey 1x1 (state 5, new) or zeros (memory away for
3 s); "the full texture a few frames later" is state 5/6: the sharper level waits for its upload's
submission to finish and then for the next pass. `texlate` (always on) times it: "upload to a
sharper level shown: half < 100 ms, 90 % < 166 ms; upload to a new texture shown: half < 100 ms,
90 % < 250 ms" (topmip-2 run.log, last lines; 1.5-4 frames at the film's 60-66 ms frames,
derived). "First viewed in part to shown whole: mean 9.4 s, half < 250 ms, 90 % < 32 s": the
title's own streaming of the larger levels, with ours of its files (`fast/streamlag`'s subject).

## 3. What bounds the uploads (read; figures measured where named)

Per pass (`draw.rs` `heap_textures`): up to 4,096 due slots (`texture_slots_due`); bytes up to
`staging_budget_per_frame` (192 MiB a frame on this card's 11,316 MB budget; x3 while 1,024 or
more are due); up to 250 ms (x3); a slot needing a new host copy is refused while `room()` is
false; the commit guard only with `VICTORY_RESIDENCY=1` (not set in these runs). Order: slots
looked at before first (newest write first), then the rest alternating newest and oldest.

None of these bound the uploads in the three runs read:
- `room()` refused no pass: "passes that made none for lack of room: 0" for the whole film in
  `20261128-163021-ownbuf-27-twin-fixed-census`, `...-182223-topmip-1-skip1`,
  `...-182643-topmip-2-skip0`; the warning "the card has no room for more" never logged
  (measured). (Refusals within a pass, after the 32 MiB re-ask, had no counter: now counted.)
- Bytes: 2-4 MB a frame of 192 MB (topmip notes; 9-933 MB per 5 s window in topmip-2, measured
  with the scratchpad `queue_series.py`).
- Due slots at the pass's start: 0 to 1,598 in topmip-2 (2,700 once, at 105 s), mostly tens to
  a few hundred; run 27 the same shape (24 to 1,216; 3,076 at 1 s). The pass's own parts in the
  world: a few ms a frame, about 65 ms in the largest line read, of which uploads recorded 0.1-5 ms
  (diagnostics line "the pass per frame").

So the 40-50 uploads a frame are what arrives: the title's view writes of index-picked slots and
its mappings of texture memory. The thousands in the queue are, at the 5-second lines of
topmip-2 from 50 s on: 33-2,700 due; 1,600-6,800 "away" (memory away **plus** uploaded slots
awaiting a fingerprint look; not separable in these logs); 600-5,000 never-looked-at not due (table
slots in their 8-frame grace: 30,000-124,000 table writes per 5 s, nearly all taken out by their
draw). From the logs alone the "away" share cannot be split; the new line does it.

The pass runs on the thread that records a list, inside a draw (`heap_buffers`, and
`early_textures` at the frame's first draw with a heap): its spans reached 21.7 and 30.1 ms
(heaplocks' measurement, not re-measured here), on the present's path when that list is waited
for. Its upload count is not bounded by that; its cost on the frame is (see concerns).

## 4. Over the film (measured, 5-second lines only)

Queue lines and upload counts come every ~5.1 s, so catch-up after a cut is visible only to that
grain. In topmip-2: after the cut near 100 s the window 100-105 s uploads 6,380 (585 MB) with 2,700
due at 105 s and 823 at 110 s; 22 s (933 MB), 64 s (696 MB), 168 s (603 MB) and 225 s (535 MB)
are the other large windows; the next window's due count is back to tens or hundreds every time.
The table `queue_series.py` prints is in the session scratchpad. Quarter-size dense frames cannot
show texture detail; the full-size set (14 seconds) was not taken at cuts.

## 5. What was built

- `VICTORY_TEXWAIT=1` (`crates/victory-gpu/src/texwait.rs`; read once; off by default; off it
  counts nothing): a line a second from the texture pass: the queue by kind and due/not due
  (the "uploaded whole, for a look" kind apart from "memory away"), held slots, the age of the
  oldest slot not shown whole (due, not due), slots shown late (new to the slot / sharper level /
  of them with the upload run), uploads whole/in part/MB, of slots that waited for memory whether
  the runtime's mapping word or a timed look made them due, passes and why they stopped (bytes,
  time, guard), slots refused for room within a pass, slots made after their upload at a pass /
  at the landing / by the uploads ahead with their mean ms from the asking, the A/B phase. Cost
  (derived): a walk of the queue's map (up to ~22,000 entries) under its lock once a second; one
  lock per upload of a slot that waited for memory.
- `VICTORY_FLIP_AT_LANDING=1` (off by default; may be named in `VICTORY_AB`): when the landing
  (relay) thread has stored a finished submission, it wakes a thread of its own
  (`victory-flips`, one thread, 2 MiB stack reserved) that makes the slots whose upload has run
  (`flip_at_landing`, the same code the uploads-ahead thread calls). Before: at the next texture
  pass, up to a frame later. What changes: only *when* a slot whose upload has finished starts
  showing it; not which, nor how many. Not on the landing thread itself: making a slot may make a
  host copy and takes the slot's stripe lock, which title threads hold in `mirror`.
- Not built: a budget or an order change of the pass. In these runs neither binds (section 3).
  "Draws that sampled a texture not at its full detail" for index-picked slots: which slots a
  draw reads by a computed index is not known on the processor; it needs the translated shaders
  to mark the slots they read (one bit per heap slot in a buffer, read back a frame late). That is
  a `victory-shader` change, worth it only if the new line shows due slots waiting while drawn.

## 6. Concerns about the existing code

1. *Sure (read).* The frame line's "waiting" is the queue's size, not textures missing; it mixes
   uploaded-and-shown slots (rechecks) and table slots in grace. The census line labels rechecks
   "waiting for their memory" (`descriptor/host.rs` `TextureQueue::census`). Conclusions drawn from
   it (the skip-mips doc comment's "textures waiting 7,100 to 1,100", the topmip notes' concern 7)
   rest on a count that does not mean "waiting".
2. *Sure (measured).* The rechecks find almost nothing: "looks after upload 71,363 as they were, 3
   changed" in the first diagnostics line of topmip-2, 0-1 changed in later lines, for 15-582
   looks and 0.3-7.7 ms a frame of fingerprinting on a list thread. The recheck chain keeps each
   uploaded slot in the queue for 576 frames (`RECHECK_FRAMES` 4+12+40+120+400) of the
   frame counter (2-3 per presented frame, per the `TABLED_GRACE` comment).
3. *Likely (read, heaplocks' figures).* The pass runs inside a draw on a list thread with up to
   250 ms (x3 = 750 ms) of time allowed. Nothing it does needs that thread except recording the
   upload copies into a list.
4. *Unmeasured.* `most` (the longest wait between looks at a slot whose memory is away) is
   `(4000 / took).clamp(16, 256)` frames with `took` the time since any pass; whether the runtime's
   mapping word covers all arrivals (so the looks are only a fallback) is not known: the new line's
   "told by the mapping / found by a look" says it.
5. *Unmeasured.* A slot whose memory is away for 3 s is made null (zeros: black, alpha 0). Whether
   the title draws such slots is not known.
6. *Sure (read).* `texlate`'s "last look that found the memory away to the upload" is the time from
   the last away-look to the upload, not how late an arrival was noticed (the looks back off).
7. *Unverified.* topmip-2's summary: "VRAM: spilled into shared system memory 7,244 MB" median; not
   traced (upload heaps and staging most likely, assumed); if a sampled resource lived there it
   would be slow.
8. *Sure (read).* Room refusals after the in-pass re-ask (every 32 MiB) were not counted anywhere
   (`HEAP_TEXTURES_FULL` counts passes that start without room).

## 7. Tests as run (on this branch, with the heaplocks merge)

- `cargo_slot.py test --locked -p victory-gpu --profile diag --features diagnostics --lib`: 833
  passed, 0 failed, 49 ignored (exit 0); the three new `texwait::tests` among them.
- `cargo_slot.py check --locked -p victory-gpu` (no diagnostics): exit 0, no warning in the files
  changed here.
- Without `--profile diag` (plain test profile): 831 passed, 2 failed: `watch::a_block_just_written_rests`
  (passes alone: timing under load) and `writers::the_first_write_to_each_page_is_noted_with_its_callers`
  (fails alone too; asserts the faulting instruction lies within 4 KiB of `write_at`, which the code
  layout of that profile decides; neither file is touched here). Same profile as heaplocks' run: clean.
- Not built: the application binary; not staged; no title run.

# Round 2 (2026-11-28 evening)

## 8. The looks again after a whole upload (`RECHECK_FRAMES`), and the lean form

**What they protect against (read).** A texture picked by index is uploaded from a staging buffer
made for that one upload, which is not watched (`texture.rs` `once`, `VICTORY_TEXTURE_ONCE`: asking
the write watch would guard the texture's blocks). After the upload the slot is made due again
only by: a write of its view (`queue_texture`); the runtime's word of memory mapped, unmapped or
written under it (`texture_slots_remapped`: mappings and DirectStorage writes, `REMAPPED`); writes
behind the guards (`PAGE_WRITTEN`, with `VICTORY_PAGE_WRITES` bit 2); a level left without tiles
(`texture_slots_waiting`). Nothing tells of a **processor write by the title** into the texture's
memory, nor of a write **through another address of the same pages** (the title maps physical
pages at several addresses; the write watch and the guards work per address). The looks (a 48 KiB
fingerprint at 4, 12, 40, 120, 400 frames, and every frame once a slot was found changed,
`VICTORY_RECHECK_SOON`) are the only thing that catches those.

**What they find (measured; run.log logs the first 200 changes of a run).** topmip-2: 200 logged
(79 slots), 197 on memory with blocks shown at other addresses, 3 on memory of its own (found at
looks 1, 3, 3, counted from 0). Run 27: 181 logged (85 slots), 176 shown elsewhere, 5 own (looks 0
four times, 1 once). Changes on memory shown elsewhere are found at every look, 0 to 4. The
diagnostics line "the pass per frame": 15-582 looks a frame, 0-4 found changed, 0.3-7.7 ms of
fingerprinting a frame.

**Built: `VICTORY_RECHECK_LEAN=1`** (off; A/B-able, `texwait::recheck_lean`, asked at each look):
a slot whose memory the title shows at no other address (`inplace::other_views(.., 1)` empty,
asked when its second look found it as it was) ends its looks there (4 and 12 frames); a slot
shown elsewhere keeps all five, and the every-frame look after a change.
**What it can miss:** a change of a texture on memory of its own made more than 12 frames (of the
pass's frame counter) after its upload by anything other than a view write, a mapping, a
DirectStorage write or a guarded write; and pages that come to be shown elsewhere only after the
second look are judged by what was known then. In the changes logged: 2 of 381 (topmip-2, both at
the fourth look; none in run 27).
**Check mode, always with it:** one slot in 16 (`VICTORY_RECHECK_LEAN_SAMPLE`; 0: none) keeps all
five looks; a change such a look finds past the second look on memory of its own is counted
("in sampled slots with it on") and logged (first 100, warning "...VICTORY_RECHECK_LEAN would miss
it"). With it off the same is counted over every slot ("with it off"). The line, a second with
`VICTORY_TEXWAIT=1`: looks made, found changed, slots whose looks were ended, both miss counts.
Saving (derived, not measured): three of the five looks of each slot on memory of its own; their
share is what the line will say.

**Tests as run (round 2).** `cargo_slot.py test --locked -p victory-gpu --profile diag --features
diagnostics --lib`: first run 834 passed, 1 failed (`timeline::report::tests::real_waits_are_recorded_with_who_ended_them`,
untouched file; passed alone three times of three); run again whole: 835 passed, 0 failed, 49
ignored. New: `texwait::tests::the_lean_form_ends_only_own_memory_after_its_looks`,
`the_queue_words_add_up`, and the census case in
`descriptor::host::tests::the_texture_queue_serves_the_newest_writes_first`. `check --locked -p
victory-gpu` (no diagnostics): no error. The frame line's new wording checked against both
parsers' regexes on a sample line.

## 9. Moving the pass off the list thread: design, not built

**Where it runs now (read).** `heap_buffers` (in a draw, on the thread recording that list) and
`early_textures` (the frame's first draw with a heap; bake draws). Each upload is recorded into
that list (`readable` then `texture::upload_from`: barriers and `CopyTextureRegion`; the detiling
is deferred to the list's submission, `defer_texture`, so it runs on the submitting thread). With
`VICTORY_SHOW_AFTER=1` a slot shows a *new* texture or a *sharper level* only once the submission
holding its upload has finished (flips): for those, the list's order does not matter.

**What needs the list (read).** (1) Re-uploads into a host copy slots already show (a look found
it changed; memory remapped or written under an existing copy; page writes): draws in flight and
later read that very texture, and in the list the copy lands after the list's earlier draws and
before its later ones. (2) Bake draws (`bake_exact`): the bake samples the bytes at once.
(3) Resource states: barriers track a texture's state per list (`list::ensure_state`); a copy
queue needs the common state, which is why the uploads-ahead queue (`texture/ahead.rs`,
`VICTORY_UPLOAD_AHEAD`, off) takes only textures no list has used.

**The move.** A thread of its own, woken at each present and by the landing, runs the pass
without a list. First uploads and sharper levels (new host copies) go to the uploads-ahead copy
queue (read and detiled on its threads, shown by flips). Bakes keep running in their list. Table
slots are untouched (their draw uploads them, as now). Re-uploads into shown copies need one of:
(a) a hand-over queue drained by the next `heap_buffers` on a list thread (recording only);
(b) the copy queue, with the draw queue waiting for its fence at the next submission: a
cross-queue wait put in on the **submitting thread**, `fast/submitpath`'s subject, so stopped here;
(c) a fresh host copy and a flip (twice the card memory of each such texture while it flips).

**Why not built: not contained.** It needs the uploads-ahead path to take textures that lists
have used (the state hand-over between the draw queue and the copy queue), the pass running
beside the list threads' `mirror` on the same slots (the heaplocks notes make the writes
lock-free, not the pass's own lock takes), and one of (a)-(c). Contained steps that exist today:
`VICTORY_UPLOAD_AHEAD=1` (first uploads only, their detiling off the submitting thread too;
committed off after "blips found while the camera moves", 350c68648, not re-measured here) and
`VICTORY_TEXTURE_STAGE_MS` (the pass's time cap, 250 ms, read once). The `VICTORY_TEXWAIT` line
counts passes stopped at their time, so a lower cap's cost in delayed uploads can be read.

## 10. The frame line's wording (built)

The frame line keeps "... N waiting, M passed over unmapped" (parsed by `tools/bench/bench.py` and
`tools/bench/rootlayout/tex_lines.py`; both regexes still match) and adds after it: "(the waiting
are the queue's slots, not textures missing: D due, A memory away, P uploaded in part, R uploaded
and shown awaiting a look, G written and not due yet (tables' slots in their grace))". The queue
line says "R uploaded whole and shown, waiting only for a look", and its "waiting for their
memory" no longer counts those (`TextureQueue::census`, a sixth count). `bench.py`'s summary label
is now "texture queue slots (not textures missing)" (same key `tex_waiting`).

## 11. "VRAM: spilled into shared system memory" (read; one moment measured)

`bench.py` gives that label to `shared_used_mb`, which is DXGI's `QueryVideoMemoryInfo` NON_LOCAL
`CurrentUsage` for our process (`host.rs` `video_memory`): every resource of ours in the PC's memory
that the card can reach, not textures the system moved out of the card's memory. With
`VICTORY_WINDOWS_VRAM=late` (installed) the **windows of title memory** (host copies of title
buffers the shaders read and write) are made in the shared memory first (`window_buffer`: custom
heap, L0, write-back) and in the card's memory only when that is refused. One memory line of
topmip-2 in the world (measured): shared in use 6,840 MB; windows of title memory alive 826,
3,644 MB; staging blocks 832 MB; list scratch 82 MB; send memory 40 MB (4,598 MB named); about
2,240 MB not named by these lines (upload buffers, flights' fetch buffers, the own buffer:
assumed). So about 3.6 GB of title buffers that shaders use are read by the card over the bus while
its own memory stands ~3.8 GB under budget. Whether that costs card time is not measured here.
The existing switch is `VICTORY_WINDOWS_VRAM` unset (=2: the card first, up to 85 % of its budget),
read once (two runs); the processor reads a window back where shaders wrote it, and card memory is
slow to read back (0.8-3.4 us a load on this PC, earlier measurement).
