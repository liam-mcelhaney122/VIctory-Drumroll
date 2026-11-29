# Stage A: two validity rules of the tables taken as they stand (`fast/tablemoves`)

Branch `fast/tablemoves` off `fast/combined9` `105a0078d` (worktree `.worktrees/tablemoves`), with
`fast/nativedesc` `3d129a6a1` merged first (`f85caa35d`, clean) and `fast/combined9` `336b00c46`
merged before the tests (`f88c3027d`; conflicts in `lib.rs`, `portline.rs`, `draw.rs`,
`parse.go` and `parse_test.go`, all side by side with `fast/notfilled`'s lines, both kept). Code
`e5b47d9c4`, `e075cd7ef` and the places' epoch (section 1.4) after it. Every statement is marked **read** (our code at this branch, or the
title's image or its exported decompilation, with where), **measured** (a named run's log),
**derived** (from what) or **assumed**. Image offsets are of `game_scarlett_master.exe` 1.0.2.1.
Nothing here was run in the title.

## 0. Result in short

- **Rule 1.** Today a table taken as it stands is "moved" when one global sum,
  `tablesfill::moves()` = `cardonly::promotions()` + `shadow::answers_moved()`, differs from its
  value at the fill (ring tables: `Notes::first`) or at the slot's device write (outside tables:
  `Notes::outside`) (**read**, `tablesfill.rs` `moves`, `Notes::filled`, `put_outside`). Built:
  `VICTORY_TABLE_MOVES=1|check`, a copy token per host slot and a comparison per slot read at the
  bind (section 1). Promotions are not movers of a descriptor (**read**, section 1.2); the sum
  also misses two kinds of mover that a per-copy rule must see (section 1.3).
- **Rule 2.** The title's order keeps the card from running a list after its outside tables were
  rewritten, and our three submission paths keep that order or a stricter one (section 2; the
  title's part **read**, ours **read**, the whole **derived**). Built, because a part is not read
  (the second flip's path and what `+0xcd72b0` gives the wait): the check
  `VICTORY_OUTSIDE_REUSE=check`, which counts a rewrite under a list not yet run (section 2.4).

## 1. Rule 1: moved since the fill, per copy

### 1.1 What a slot taken as it stands depends on (read)

A slot written at a fill or at our device's outside write gets its descriptor from a view's place
(`HostHeap::fill_slot` -> `viewplace::fill_into`: a copy of the place's descriptor under the
set's lock, if `Entry::valid`), or is left as it is when "shown already" (`quick_holds`: its
quick key is the record's and `quick_at` equals `moves()`). The place's descriptor names one host
resource (`Entry::copy`, with `Entry::generation` the copy's generation in `viewplace::GENS` when
the place was made, read under the `GONE` guard of `viewplace::made`). So the slot is right as
long as a making of its view now would name that same copy and describe it the same way.
Readiness (uploads, refreshes, card-only state) is not part of the descriptor: the bind does it per
draw from `shown_view` (`draw.rs` `bind_filled`, `draw/rest.rs` `ready_shown`).

### 1.2 Every mover (read, with file and line at `e075cd7ef`)

Events that change what a making of a view names, or how it describes it:

| mover | where | names its copy? |
|---|---|---|
| texture copy replaced by one with more levels (old copy and its twin) | `resource.rs:1450`, `:1452` (`want_level`) | yes, `copy_gone` |
| texture copy let go when idle | `resource.rs:2549` (`let_go_idle`) | yes |
| title texture released (host copy and twin) | `resource.rs:3272`, `:3275` (`Drop`) | yes |
| texture copy made whole from the store | `texture.rs:1025` (`prefill_levels`) | yes |
| windows of title memory let go when idle | `shadow.rs:4092` (`let_go_idle`; only those held by no list and no slot, so never one a table slot holds: `HostHeap::keep` holds it) | yes |
| in-place copies taken out over a range | `shadow.rs:7424` (`in_place_let_go`) | yes |
| title buffer registered over memory windows held | `shadow.rs:7277` (`register`, `fast/nativedesc` `dd367b8d6`) | yes (and moves `answers_moved` when no other object shares) |
| title buffer released while it had a copy | `shadow.rs:7298` (`unregister`, `dd367b8d6`) | yes (and moves `answers_moved`) |
| title buffer registered over memory another object's copy answered | `shadow.rs:7256` moves `answers_moved` | **no** before this branch; now `shadow.rs:7260` names that copy when `VICTORY_TABLE_MOVES` is set |
| placed (tiled) texture shown from another first level | `resource.rs` `uploaded` and `card_wrote` -> `descriptor/host.rs:372` `levels_changed` -> `viewplace::levels_moved` (one global count, `LEVELS`) | **no**; now `resource.rs:3057`, `:3073` name the texture when the switch is set |
| a texture grown, its slots shown again after the upload ran | `texture.rs:949` -> `levels_changed_after` | covered: the old copy was named at `resource.rs:1450` when it was replaced |
| copy to or from card-only memory (`refilter`: `cardonly.rs:1071` close, `:1182` failed close, `:1213` demotion done; `PROMOTIONS` at `:500`) | | **not a mover of a descriptor**: the copy (`Arc<Shadow>`) is the same before and after, its resource does not change (`cardonly.rs` `close`/`done`), and no view making reads card-only state (no `cardonly::` in `descriptor.rs`, `descriptor/`, the making paths of `viewplace.rs`). Its count matters for readiness (`listcost`), which the bind does per draw |
| a title buffer released with no copy over memory another object holds | `unregister` computes `other` only when the released entry had a copy (`shadow.rs` `unregister`) | **derived, no mover**: while such an object is innermost and copyless, `lookup` gives the innermost containing object a copy at the first view (`shadow.rs` `lookup`), so no live view was made through it |

Not covered by any mover (read; **assumed** harmless): `ownbuf::lookup` and `cardua::lookup`
answer before the buffer map once their span is made (`shadow.rs` `lookup`, first lines); a view
made before that on another copy would keep naming it. Both are made once, at start (assumed: when
they are made relative to the title's first views was not read).

So, with the two movers named, **every event that changes a descriptor's copy, or its
description, moves that copy's generation** (derived from the table), and the global sum is not
needed for tables: promotions do not change descriptors; `answers_moved`'s events all name their
copy now (`register` with another object: named here; `register` over windows and `unregister`
with a copy: named by `dd367b8d6`).

### 1.3 What the global sum misses (read)

`moves()` does not include `copy_gone` or `LEVELS`. A filled or outside slot whose copy is let
go, replaced, or shown from another level after its fill is still bound as written, until the sum
moves or the title writes the slot again. The fill's "shown already" shortcut has the same gap: it
leaves a slot as made while its quick key and `quick_at` hold, whatever became of its copy (it was
52 % and 4 % of the slots written in run 8b's first two lines, **measured**: 1,472 of 2,810, 17 of
383).
`VICTORY_TABLES_AT_FILL_CHECK` cannot see it: its slot check runs on the copy path only, and its
bind check compares records, not resources.

A second gap, also **read**: `Notes::filled` stores `moves()` after every slot of the fill is
written, and `put_outside` after `fill_slot`. A move between a slot's place lookup and that store
is not seen.

### 1.4 The rule (derived) and how it is kept

A slot read by a table is valid when its descriptor was copied from a place and the generation of
the copy that place named has not moved since the place was made. A table is moved when any slot
it reads (the shader's entries other than constant buffers, and the slots picked by an index) is
not valid. That is the same validity as the places' per-copy part (`Entry::valid`) **without**
their global epoch, which is right for slots only because the two movers above now name their
copy; it is not the places' rule unchanged.

- **The token** (`viewplace::token_of`): `1<<62 | bucket<<32 | generation`, the bucket being the
  copy's counter in `GENS` (65,536, by a hash of the resource's address); `NO_COPY` for a place
  of no resource; 0 not known. `fill_into` returns the place's own (copy, generation), so the
  token is exact (no window between the place's check and the token).
- **Kept** per title slot in `HostHeap::tokens` (made at the first token, `count` cells of 8 bytes:
  7.6 MB for 950,272 slots; none with the switch off). Set by `fill_slot` after every other write
  of the copy path. Set to 0 by every other writing of the slot: `keep`, `keep_of`, `copy_to` (the
  view, not the twin), `copy_from`, `null_range` (read: every path that writes a host slot of a
  title slot goes through one of those; the batch path `make_listed_all` through `keep`).
- **At the bind** (`tablemoves::moved`, called by `bind_filled` and `bind_outside` after the notes'
  rule passed): per slot read, `HostHeap::copy_valid` (a load of the token, a load of the bucket,
  a comparison). No token, or a moved generation: moved.
- **The fill's shortcut** (`HostHeap::shown_still`): with `=1`, "shown already" requires the token
  known and valid; else the place is copied again (one descriptor copy).
- **The places** (`viewplace::epoch`): with `=1` their global epoch is `OURS` alone (tests and
  whole-store changes): promotions, other buffers over memory and levels shown no longer stale
  every place, since each of them changes no descriptor or names its copy (1.2). So a fill
  finds a place after such an event as before it, and "place stale" at the fill (644 a frame in
  run 8a, measured) and the view places' "the epoch moved" misses (567 and 16,914 a frame in run
  8b's first two lines, measured) are to fall to what copies let go cause. Its check form is
  `VICTORY_VIEW_PLACES_CHECK` (bytes and resource against the old making), which also sees a
  description changed without a resource changed (levels), which `moves_missed` cannot.

Costs (**derived**, not measured): at the bind, two loads per slot read; at the fill, one store per
slot copied; on every other host-slot write of any heap, one `OnceLock` load (two when the tokens
exist). With the switch off nothing is stored and the binds call the old rules with the same
arguments and in the same order as before (read: `draw.rs` `bind_filled`, `draw/rest.rs`
`bind_outside`, the `wanted()` branches).

### 1.5 The switches and the check

- `VICTORY_TABLE_MOVES=1` (`on`): the per-copy rule decides at both binds and in the shortcut.
- `VICTORY_TABLE_MOVES=check`: the global sum decides, as before; the per-copy rule is worked out
  beside it and the two are counted: neither moved, only the sum (the rule would keep the table:
  `moves_copy_kept`), only the rule (a copy went that the sum does not see: `moves_copy_only`),
  both. Note that in this mode the fill's shortcut still follows the sum, and that the reasons
  shift against a run with the switch off (the binds are the same): "moved" is judged after the
  slots' notes, so a table both moved and, say, without a place counts as `fell_no_place` here and
  as `fell_moved` with the switch off.
- `VICTORY_TABLE_MOVES_CHECK=<n>` (with `=1`): every n-th table the rule takes on a thread has
  each slot's view (`shown_view`) made the old way into the fill check's scratch place
  (`make_twinned`, as `fill_checked` does), and the resource that making names compared with the
  resource the slot holds (`kept`). A difference is a mover the rule does not see: counted
  (`moves_missed`), the first 16 logged with the view. **Must be 0.** Tests that make it fail:
  `descriptor::host::tests::the_per_copy_check_fails_on_a_slot_holding_another_copy` (the hold
  changed by hand, no copy let go), and `a_slots_copy_token_is_lost_by_any_other_writing_and_stales_with_its_copy`,
  `viewplace::tests::a_slots_copy_token_goes_stale_with_its_copy_only`.

What the check cannot see (read): a slot whose descriptor names the same resource but describes it
otherwise (another first level, another range) without a mover; slots of tables not checked.

### 1.6 Figures it is to be read against (measured)

- Run 8a, mean of the 230 one-second A2 lines: binds 11,363 a frame, bound as filled 390, not
  filled 5,100, moved since the fill 761 (6.7 % of binds), no place 4,468, place stale 644. The
  view places' line over the same seconds: promotions 0.0, other buffers over memory 2.56 a frame,
  texture levels 5.5. So about 2.6 moves of the sum a frame send back about 760 ring tables a frame.
- The brief's 4,647: run 8a's second A2 line (11:34:39.36, binds 21,022 that second, the world's
  first seconds); the lines after fall to 2,958, 2,566, 1,645, 1,469, 956, 806, 641. It is the same
  counter as `fell_moved` (`tablesfill::fell_back(Why::Moved)` feeds both, read), over a one-second
  window instead of the port line's five seconds.
- `fell_moved` counts A2's ring tables only; an outside table sent back as moved counts in
  `fell_outside` (read, `tablesrest::fell_back`).
- With `dd367b8d6` merged, `answers_moved` also moves at windows covered and buffers released with
  a copy (read), so the global sum will move more often from run 9 on than in runs 7c to 8c.

## 2. Rule 2: outside tables rewritten under a list

### 2.1 The title's order (read in the export)

- **Two objects per id, one flip** (`+0x4fd29c0`: `[image+0x7650d90 + 16 id + 8 [image+0x7651188]]`).
  `+0x4d5880` fills the object of the current flip once a frame (the id's byte at
  `image+0x7651190+id`) and sets it on the context (`notfilled.md` 2, re-read here).
- **The frame's clear and flip** `+0x25e0ac0`: zeroes the per-id bytes from `image+0x7651190` (two 30-byte
  stores, at `+0x7651190` and `+0x76511b0`, and two bytes at `+0x76511ae`: 62 bytes, one per id), and toggles `[image+0x7651188]`. Called once by
  `+0x2246990`, a frame task (`+0x2246990` is registered with `+0x4ff03c0`, stage `0x3e`).
- **The second flip** `+0x123950`: when the set-up byte `[image+0x765118c]` is 1, toggles the flip,
  fills id 16's object of the new flip at once (`+0x4e31500`, `+0x4fd29e0`, `+0x4e310f0` when
  `[[image+0x7651178]]` bit 16 is set) and sets id 16's byte (`image+0x76511a0`). Called by
  `+0x2257860` and `+0x4fd1b20` (from `+0x4fd1ad0`), both handed to `+0x4dd57c0` beside
  `+0x1b507a0` with `LAB_144fd1ab0`: another render path than the frame task (**assumed**: the
  loading or busy screen's; its strings were not read). `+0x4fd1b20` calls `+0x11fa50` and
  `+0x120530`, both of which call `+0x126880` (read).
- **The frame end** `+0x2474740(value)`: a ring of two values at `image+0x75ddb60`; it stores
  this frame's value and waits (`+0x4fb0a50` -> `+0x4fb0a90` -> `+0x4fb0ad0`, a `monitorx`/`mwaitx`
  poll until the 64-bit word an object's method `0x60` gives reaches the value) for every older
  value but this frame's. So at the end of frame N the title waits for frame N-1's value. Called by
  `+0x24846d0` with the value `+0xcd72b0` gives (one or two entries; **assumed**: the fence value of
  the frame's last submission, not followed) and by `+0x126880`, which calls it with -1
  `[image+0xa9437b4]` times: a wait for every frame in flight.

Derived: in the frame task's cadence an object is written in frames N, N+2, ...; between the
write of frame N and that of frame N+2 the title passed the end of frame N+1, which waited for
frame N's value. So the title writes an outside table again only after frame N's value was reached.
On entry to the other render path the title waits for every frame in flight (`+0x126880`); within
that path, whether each of its frames waits for the card was not read.

### 2.2 Our side (read)

The title's wait polls a fence's value word (`fence.rs` `Fence::value`, "titles also read it
straight from memory"). That value is set:

- synchronously (`queue.rs` header: submitted lists run on the host card and are waited for;
  `queue::signal` -> `fence::signal` after);
- with `VICTORY_LATE_WAIT` (`host::late_signal`): behind every flight in the air, set when they are
  settled;
- with `VICTORY_ASYNC_SUBMIT` (`queue/behind.rs`): one line for all queues in the title's order;
  signals go into the line behind everything before them, and fence values are told by the flights
  when the card has run them ("later than the title's call by more than before, never earlier").
- A queue that holds work behind a fence wait holds the signal behind it (`queue.rs` `hold`).

So a fence value reaches the title only after the card ran every submission the title made
before the Signal, on any queue (derived from the four paths). That is the title's own order or a
stricter one (on the console a signal on one queue says nothing of the other queues).

### 2.3 Whether the host can break it (derived)

The host slot is written at the title's call, as the console's descriptor is (the heap is laid
out slot for slot). The card reads it when the list runs; our translation reads the slot's notes
and `shown_view` when it converts the draw, before the submission. Both happen before the fence
value that covers the list is set. So a rewrite in frame N+2 cannot reach a list of frame N on the
host unless:

1. the value the title waits for at frame N+1's end does not cover every list that bound frame
   N's object (it would be the title's own race on the console too, unless the console's order
   differs: **assumed** not, since `+0xcd72b0` was not read);
2. the title's fence is ever set before the card ran the work: no path today does (2.2); a change
   that signals the title early (S4, `fast/fencewait`'s kind of work) would break it;
3. the second flip's render path writes id 16's objects more often than the card finishes frames
   (not read);
4. host lists recorded at the title's call (stage C) still run before the signal that covers them:
   the order holds as long as the signal stays behind the execution (derived).

### 2.4 The check built (`VICTORY_OUTSIDE_REUSE=check`)

- Per title slot of the notes' heap: our device's write count (`AtomicU32`) and the newest
  submission carrying a list that read it (`AtomicU64`); 12 bytes a slot, made at first use.
- At `bind_outside`'s success, the list keeps (first slot, slots up to the farthest read, the sum
  of their write counts) at its first bind of that table in the recording (`HostList::outside_read`;
  cleared at `release`).
- At `Host::submit`, right after the submission's number is taken: for each table the lists keep,
  a sum differing from the bind's is a rewrite **between the bind and the submission**; then each
  slot's newest reader is raised to this number (`fetch_max`).
- At `tablesrest::device_wrote`, before the host slot is written: a newest reader above
  `host::submissions().1` (the newest submission of which all before have finished) is a rewrite
  **while its submission has not finished**.
- Both count `outside_in_flight` (the first 16 logged with slot, submission and finished). **Must
  be 0.** Test that makes it fail: `tablemoves::tests::a_rewrite_under_a_list_not_run_is_counted`
  (the pure parts: a newer reader than the finished one, a write between the two sums).

What it cannot see (read): a rewrite before our translation's bind of the draw (the bind's sum
already includes it, and the bind then readies and binds the newer descriptors; by 2.3 our
translation of frame N is done before frame N's value is set, so before the rewrite of frame
N+2, derived, not checked); a list submitted a second time (its tables are taken at the first
submission); lists whose translation binds an outside table through another path
(`bind_filled`, `bind_run`, the old path: those copy into dynamic slots, so they do not read the
title's slots in place, and are no hazard); a rewrite by anything but our device's two write sites.
Its cost (derived): two atomic stores per outside write on the title's threads, and one `fetch_max`
per slot of each table per list at the submission: a check form, not for a time run.

## 3. Built (switches off by default)

- `crates/victory-gpu/src/tablemoves.rs` (new): the modes, `moved`, `taken` (the check),
  `outside_bound`, `submitted`, `outside_written`, counts, the per-frame line "table moves per
  frame (VICTORY_TABLE_MOVES ...)" after A3's, tests.
- `viewplace.rs`: `token_of`, `token_valid`, `NO_COPY`; `AtFill::Copied` carries the token.
- `descriptor/host.rs`: `tokens`, `token_is`, `token_gone`, `copy_valid`, `shown_still`,
  `made_now_names_held`; the five writers clear the token.
- `draw.rs` `bind_filled`, `draw/rest.rs` `bind_outside`: the moved test by the mode.
- `shadow.rs` `register`, `resource.rs` `uploaded`/`card_wrote`: the two movers named (switch set).
- `host.rs`: `HostList::outside`, `outside_read`, the stamp at `submit`.
- `tablesrest.rs` `device_wrote`: the reuse check before the host slot is written.
- Port line and Go reader (`portline.rs`, `tools/bench/portline/parse.go`), after
  `notfilled_unclassed`: `moves_copy_kept`, `moves_copy_only`, `moves_missed`,
  `outside_in_flight`, `outside_reuse_checked`. None of them judges a condition (they are a rule's
  counts and two checks); Go test `TestTheTableMovesFiguresAreReadAndJudgeNoCondition`.

## 4. What the next run must show if this is right

Proposed for the judged run: `VICTORY_TABLE_MOVES=1`, `VICTORY_TABLE_MOVES_CHECK=64`,
`VICTORY_OUTSIDE_REUSE=check`, with `VICTORY_TABLES_AT_FILL` and `VICTORY_TABLES_REST` as in run 9.
For a time form: `VICTORY_TABLE_MOVES=1` alone.

- Start lines: "table moves (VICTORY_TABLE_MOVES): ... mode=Decide check_every=64"; "outside reuse
  (VICTORY_OUTSIDE_REUSE=check): ...".
- The line "table moves per frame (VICTORY_TABLE_MOVES Decide)": tables judged about A2's binds
  that pass the notes plus A3's outside tables that do; "only the global sum moved" of about run
  9's `fell_moved` plus the moved share of `fell_outside`; "only the per-copy rule moved" small
  (copies let go, 116 to 342 a frame in 8b over all places, far fewer for slots tables read);
  "slots read with no token" small (slots written by the old path since the fill).
- Port line: `fell_moved` near `moves_copy_only` (it was 674 to 761 a frame); `tables_at_fill` and
  `outside_at_write` up by about what `fell_moved` and the moved part of `fell_outside` drop;
  `moves_copy_kept` the gain; **`moves_missed` = 0** and **`outside_in_flight` = 0** over the film;
  `outside_reuse_checked` about A3's device writes into outside slots a frame.
- A `moves_missed` above 0 names a mover not in 1.2 (its log line gives the view). An
  `outside_in_flight` above 0 says which window ("between the bind and its submission" or "while
  the submission ... has not finished") and the submission numbers.

## 5. The concerns of `notfilled.md` 7 that the brief named

- **2 (`Notes::first` never cleared): real** (read: only `Notes::filled` writes `first`; `forget`
  clears slot notes only). Effect as `notfilled.md` says (a table can look filled and then fall
  back as `Changed`); harmless for the bind's result, it skews the reasons.
- **5 (`rule`'s constant-buffer skip cannot act from `bind_filled`): real** (read: `bind_filled`
  returns `Constants` for `group.has_cbv` before calling `rule`, so every entry passed has
  `constant = false`; `the_fall_back_rule` tests the skip, which only `bind_outside` could use, and
  `bind_outside` returns `Constants` for `has_cbv` too). Harmless; the test proves nothing the
  binds do.
- **10 (the bind check compares records, not resources): real** (read: `check_bind_now` compares
  the title's record with `shown_key`). `VICTORY_TABLE_MOVES_CHECK` is the resource check for
  tables taken by the per-copy rule; with the switch off nothing checks the resource at the bind.

## 6. Concerns about the code read (whether or not they touch this task)

1. **The global sum misses copies let go and levels shown** (1.3): with A2 and A3 as they stand a
   table can bind a descriptor of a copy that was let go or replaced, or of a texture's old first
   level, until the sum moves or the title rewrites the slot. Medium; the fill's "shown already"
   shortcut keeps such a slot across fills too. Fixed under `=1` only.
2. **The sum is stored after the slots are written** (`Notes::filled`, `put_outside`): a move in
   between is not seen. Low (rare); absent under `=1`.
3. **`answers_moved`'s `register` with another object** stales nothing by name (before this
   branch): the places only knew it through the epoch; the host slots' quick keys likewise.
4. **`ownbuf` and `cardua` lookups have no mover** when their span is made (1.2). Low, assumed at
   start.
5. **`GENS` is shared by hash** (65,536 counters): a copy going stales the slots of other copies in
   its bucket. Cost only, not correctness.
6. **`bind_outside` makes slots ready one by one and can fail half-way** (`ready_shown(...)?`): the
   table then goes the old way after part of its readiness was done. Harmless (readiness twice).
7. **`fell_moved` is A2's only**; outside tables moved count in `fell_outside`. A reading of the
   port line that adds them would count A3's moves twice or not at all.
8. **`HostHeap::keep` returns early when the same resource is kept again**; I put the token's reset
   before that return, so a re-keep of the same resource drops the token too (cost: the next fill
   copies the place again). Deliberate.
9. **The second flip's path** (`+0x123950`) was not followed past its callers; the order argument
   there rests on the flush at the path's entry only.
10. **`retire` and `retire_resource` keep objects 64 submissions longer** "because lists recorded
    and not yet sent may name them" (`host.rs` `bury_lag`): the code's authors did not trust a
    submission number at record time either; the reuse check therefore compares at the submission
    as well as at the finish.
11. **`VICTORY_TABLE_MOVES=check` leaves the fill's shortcut on the sum**, so in that mode the
    tokens are refreshed only on the copy path; the "no token" count is then higher than under
    `=1`. The comparison is of the binds' rules, not of the shortcut.
12. **The diagnostics feature was required to compile `fast/combined9` `105a0078d`** (the
    coordinator's finding; fixed by the integrator at `78f8ca89b`, merged here).

## 7. Tests as run

Through the machine queue (measured, 2026-11-29), on `116e64690`:

- victory-gpu `--features diagnostics`: 995 passed, 1 failed, 50 ignored; the failure is the known
  `writers::tests::the_first_write_to_each_page_is_noted_with_its_callers`. The eight new tests
  (`tablemoves` 4, `viewplace` 2, `descriptor::host` 2) pass.
- victory-gpu plain: 867 passed, 0 failed, 50 ignored.
- An earlier round on `e075cd7ef` (before the places' epoch) had, beside the known `writers`
  failure, `shadow::card_touched_tests::the_touched_list_gives_what_the_walk_gives` failing in the
  diagnostics suite (`shadow.rs:803`, an equality) and `watch::tests::a_write_is_reported_at_every_checked_view`
  failing in the plain one; each passed in the other build's suite, both pass alone in both
  builds (`--test-threads=1`), and neither failed in the round above: timing or test interference
  (assumed), not this branch's code (they do not reach it: read).
- `go test` of `tools/bench/portline`: ok (with `TestTheTableMovesFiguresAreReadAndJudgeNoCondition`).
- `cargo build --release -p victory --features diagnostics --bins`: exit 0.
- victory-loader, victory-hle, xtask: not run (not touched).

Not tested: anything in the title.
