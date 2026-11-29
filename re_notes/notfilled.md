# Stage A: what A2's fall-back "not filled" is (`fast/notfilled`)

Branch `fast/notfilled` off `fast/combined8` `c1214d289`, worktree `.worktrees/notfilled`. Every
statement is marked **read** (in our code, or in the title's image / decompiled export, with
where), **measured** (in a named run's log), **derived** (from what) or **assumed**. Image offsets
are of `game_scarlett_master.exe` 1.0.2.1. Nothing here was run in the title.

## 1. What "not filled" is in our code

- **Read** (`draw.rs` `State::bind_filled`, `tablesfill::rule`): `Why::NotFilled` is returned for
  one case only: a table of the title's main view heap (`heap.start == notes.start`, not the
  sampler heap), on a slot, wholly inside the host's and the notes' slots, whose **first slot's
  per-table note** (`Notes::first`) carries fill number 0. That note is written only by
  `tablesfill::filled` (`notes.filled(first, serial)`) for the first slot of a table one of the
  three hooked fills wrote, and never cleared. So "not filled" = a table whose first slot was never
  the first slot of a hooked fill since the start of the run. A ring table rebound after its fill
  keeps its note; a ring slot reused by a fill starting elsewhere keeps the old first note and
  shows as `Changed`, not as not filled.
- **Read** (`draw.rs` `State::tables`, A2's loop): `bind_rest` runs first; only when it returns
  `Rest::Not` does `bind_filled` run. `bind_rest`'s outside part takes a table only inside
  `tablesrest::span()`. In the four runs the span was one slot (**measured**: "tables rest: the
  tables given from outside lie in the title's slots 341783 to 341784", run 8a's log 11:33:31;
  `outside` binds 0 in every `tables rest per frame` line read), the fault A3's agent found
  (`[image+0x75e7c20]` is the allocator's next free handle; fix `ebd1cb273` on `fast/tablesrest`,
  **not in `fast/combined8`**: read with `git merge-base`). So every bind of an outside table in
  those runs reached `bind_filled` and fell back as not filled.

## 2. What the title binds (read in the image and the export)

- **The binders** (export, `+0x32130` graphics through list method `0x120`; `+0x248c2a0` and
  `+0x248c6b0` compute through `0x118`): for each of four class roots k, with the class's dirty
  bits `0x1011 << k` clear and a table bound last (`ctx+0x32180+8k` graphics, `ctx+0x479e0+8k`
  and `ctx+0x31d00+8k` compute), the last table is bound again (only when the root signature
  changed, bit `0x10000`/`0x20000`); otherwise the table is `[ctx+0x32160+8k]` (graphics and
  `+0x248c2a0`) or `[ctx+0x31ce0+8k]` (`+0x248c6b0`) if set, else a ring table taken from the
  frame allocator (`+0x2484aa0` / `+0x248ca60`) and filled by the hooked filler (`+0x4d9efc0` /
  `+0x4eec8d0`). The bound address is stored as the class's last table. Binds go into the list's
  own packet stream (`[list+0x18]`, index from `list+0x144`/`+0x344`) or through the method when
  the stream is full: so there is no return address of the title at our bind for most binds
  (the census names the binder by graphics/compute instead).
- **Only five functions compute a bound table's address** (read, image bytes: a scan of the
  executable sections for every RIP-relative displacement reaching `image+0x75e73b0`, the heap's
  processor-to-card offset added to every bound table, found exactly five, at `+0x321db`,
  `+0x248c41b`, `+0x248c7db`, `+0x4fa8628`, `+0x4fa938c`): the three binders above (ring tables)
  and the two setters `+0x4fa8620` (`[ctx+0x32160+8k] = [object+0x10] + offset`, dirty bits set)
  and `+0x4fa9380` (the same at `ctx+0x31ce0`). The scan cannot see an address computed from the
  heap object's start by another route, or tables bound by the system's or the DLLs' code (Bink,
  FidelityFX); the census's "other" places would show those.
- **The setters' callers** (read): `+0x4d5880` (graphics, `+0x4fa8620`) and `+0x102830`
  (`+0x4fa9380`), and the vtable methods `+0x4fa7ad0` / `+0x4fa8840`. `+0x4d5880(ctx, id)`: if
  the id's byte `image+0x7651190+id` is clear, the object of the id for the current flip
  (`+0x4fd29c0`: `[image+0x7650d90 + 16 id + 8 [image+0x7651188]]`, bytes checked) is filled by
  `+0x4fd29e0` (with `+0x4e31500`, `+0x4e310f0` around it) and the byte set; then, always, the
  same object's table is set for class `[object+8] & 3`. The bytes are cleared and the flip
  toggled once a frame by `+0x25e0ac0`; `+0x123950` toggles the flip too (read; not followed
  further: the census's "buffer the flip names now" is to be read with that in mind).
- **Nothing clears a context's outside slot but the next setter call** (read: the only writers
  with that displacement in the export are `+0x4fa8620` / `+0x4fa9380`; the slot is read by the
  binders only). So once an object's table is set, every later draw of that class on that
  context binds it again (as a fresh table when the class is dirty, as the last table when the
  root signature changed) until another setter call: one fill a frame per id, many binds.
- **Where those tables lie** (A3's reading, `tablesrest.md` 1.1, checked here in part): one range
  of the main view heap below the pool, taken at set-up; each of the 124 objects takes its table
  there once and keeps it for the program's life. Every slot store of `+0x4fd29e0` is our
  device's `CopyDescriptorsSimple` or a view made in the slot (`bindholders.md` 10.3, 10.15).

## 3. The not-filled binds, by class (derived; the census measures them)

| class | share | how obtained |
|---|---|---|
| tables given from outside (an object's `[object+0x10]`, set by `+0x4fa8620`/`+0x4fa9380`, bound again by every later draw of the class) | nearly all: about 5,000-6,000 a frame | **derived**: the image names no other source of a bound table's address (section 2), A2 notes every ring table's first slot, and A3's span was one slot in these runs (section 1). **Measured elsewhere**, consistent: `bindholders.md` "Coverage" (its run 8, not a combined run): about 5,700 binds a frame found no run, none past a fill's start, about 170 distinct tables a frame |
| tables of the pool not first of a fill, other heaps' code, DLLs | not known; expected near 0 | nothing in the image found; the census's `notfilled_other` and its places |

So the brief's figure of "about 170 a frame" for the outside part is **distinct tables**, not
binds: the same table is bound for every draw of its class after one fill a frame. The ~5,000
binds "nobody has named" are, by the code, those binds. The early stop
(`VICTORY_TABLES_AT_FILL_STOP`) does not change the count: a stopped fill still calls
`notes.filled(first, serial)` (read, `tablesfill::filled`), and outside tables have no fill.

## 4. What removes it

- **The outside class: stage A3's outside part with its range read right** (`fast/tablesrest`
  `ebd1cb273`): the host slot is written where our device writes the title's slot, noted per slot
  with `tablesfill::OUTSIDE`, and `bind_rest` binds the table at the title's offset when every
  slot it reads has that note and nothing moved. That is "the fill's note" extended to these
  tables, already built; nothing of it is duplicated here. With it merged these binds leave
  `fell_not_filled` for `outside_at_write` or `fell_outside` (A3's figures).
- **The rule for what invalidates such a table** (derived from the title's code above): the
  table's contents change only when the title writes its slots again, which is
  `+0x4fd29e0`/`+0x4e310f0` through our device (the next frame the id's byte is clear and the flip
  names that object again: every other frame in which the id is set), plus what moves a view's
  resource under it (`tablesfill::moves`). A3's per-slot note at every device write plus `moves()`
  is that rule; what it does not cover is the time between our translation of a draw and the
  card's read of the host slot (concern 1).
- **The rest** (if the census shows any): named by its place; nothing built for it.

## 5. Built (switches off by default; with them off the build behaves as `fast/combined8`)

- `crates/victory-gpu/src/notfilled.rs`.
  - `objects()`: the 124 objects' tables read once from the title's memory after the set-up byte
    `[image+0x765118c]` is 1 (`+0x1a0deec`), with three code windows compared first
    (`+0x4fd29c0`'s 27 bytes, the set-up store, `+0x4fa8620`'s first 31 bytes; a test checks
    every displacement reaches the global named); refused for good on a differing window or an
    implausible set (a table off a slot, outside the notes' heap, of 0 or more than 1,024 slots,
    two overlapping). One start line "not filled: the outside objects' tables read (...)".
  - `not_filled(table, first, compute, shown)`, called by `bind_filled` only where `rule` says
    `NotFilled` (no other path, nothing when A2 is off): classes the table by `place_of` (pure)
    and adds one of three new port-line figures, **in every build while A2 is in use**:
    `notfilled_outside`, `notfilled_other`, `notfilled_unclassed` (objects not read yet). Cost:
    one binary search over 124 entries and a note read per not-filled bind.
  - The census, `VICTORY_NOT_FILLED_CENSUS=1`, **diagnostics builds only**: per not-filled bind
    graphics or compute; the place (object table start of the buffer the flip names now / of the
    other, inside an object's table, below the pool elsewhere, pool at a slot a fill wrote, pool
    at none, objects not known); whether the host slot shows the record the title's table holds
    now; the first slot's last write by our device (this frame, the one before, earlier, never;
    `device_wrote` from `descriptor.rs`'s two device-write sites next to A3's); whether the table
    was bound already this frame, the frame before, earlier only, never. Per-slot cells bounded
    by the heap (two `u32` a slot, at most 2^21 slots); counts per thread, flushed every 256 binds
    and at the line. One line per frame line, "not filled census per frame
    (VICTORY_NOT_FILLED_CENSUS): ...", after A2's; it re-reads the objects and counts a change
    ("objects changed since read", expected 0).
- `portline.rs` and `tools/bench/portline/parse.go`: the three figures after `fell_samplers`; they
  are parts of `fell_not_filled` and do not change a verdict (A stays "not zero" by
  `tables_fell_back`). Go test `TestNotFilledTablesAreSplitByWhereTheyLieAndStayNotZero`.

## 6. What the next run must show if this is right

- Start: "not filled: the outside objects' tables read (124 tables of 62 of 62 ids, ...)" (a
  number of tables below 124 is possible if some ids have one buffer only: read, the objects are
  skipped where null; anything refused names why).
- Without A3's fix: `notfilled_outside` about equal to `fell_not_filled` (95 % or more),
  `notfilled_other` and `notfilled_unclassed` small (the latter only before the set-up). The
  census: places nearly all "at the start"; "inside" 0; the first slot written by our device this
  frame or the frame before; tables bound a frame in the low hundreds against thousands of binds,
  most of them also bound the frame before; "objects changed since read" 0.
- With A3's fix merged: `notfilled_outside` near 0, A3's `outside_at_write` + `fell_outside` up by
  about what `fell_not_filled` drops.
- Anything else in `notfilled_other` is a class not found in the image: its census places say
  where to look.

## 7. Concerns about the code read (whether or not they touch this task)

1. **Outside tables have no reuse guard on either side** (A3's concern 6, sharpened here): an
   object's table is rewritten through our device two frames after it was written, and with the
   host heap slot for slot the host slot is rewritten at that moment too. A list translated or
   run by the card after that reads the newer descriptors. The ring has the fence (the title takes
   a block only after the card passed it); outside tables have only the title's own frame pacing,
   not read. Medium; nothing measures it (A3's bind check compares records at the bind, not at
   the card's read).
2. **`Notes::first` is never cleared** (`tablesfill.rs`): a first-slot note lives until a fill
   starts at the same slot again. Harmless for "not filled" (it can only make a table look filled,
   then `Changed` catches the mismatch), but it means "not filled" counts only tables whose first
   slot was never a fill's first since the start; after a long run a reuse of a ring slot as a
   table's start by a non-hooked writer would show as `Changed`, not as not filled. Low.
3. **The stop path notes reasons with `why` at every named slot but `notes.filled` at the first**
   (`tablesfill::filled`, early stop): consistent with the rule, but the line counts
   `FillsNoted` for stopped fills too, so "noted" is not "written". Naming.
4. **The early-stop probe reads every record twice** when it does not stop (`fill_probe` then
   `fill_slot`): extra cost on the title's threads for every fill that does write. Low (read, not
   measured).
5. **`rule`'s constant-buffer skip cannot act from `bind_filled`** (read: `TableGroup::has_cbv` is
   set for any entry of kind `Cbv`, `draw.rs` 79, and `bind_filled` returns `Constants` for such a
   group before calling `rule`): the `(note, true)` entries are never passed; the slot notes'
   `Slot::Constant` can only reach `rule` through `bind_outside`. Harmless; the test
   `the_fall_back_rule` tests a path the bind does not take. Naming.
6. **`bind_filled` counts `Binds` after the empty-root return but before the shader and heap
   checks**, so A2's `binds` equals bound plus fallen back; tables `bind_rest` took or sent back
   are in neither (A3's line). Naming.
7. **`tablesfill::moves` is two global counters' sum in 32 bits** (`promotions + answers_moved`):
   any promotion anywhere invalidates every filled table and every outside slot; at a few
   thousand promotions a second this is A2's and A3's "moved" share, not a property of the table.
   Medium (read; the run figures for `fell_moved` in run 8a's first lines, 4,647 a frame in one
   line, fit it).
8. **The kind label of `SITES`** (`+0x248c413` kind 0 = the graphics filler's layout, but its
   binder `+0x248c2a0` binds compute roots): A3's note 5a says so; the census here classes
   graphics/compute by the bind (`compute` of `State::tables`), not by that label.
9. **`fill_once!` logs the first difference only** per call site for the whole run; a check that
   finds a second kind of difference later says nothing about it. Naming (the counts still count).
10. **The bind's check (`check_bind_now`) compares the table's records against `shown_key` at the
    bind**, which proves the host slot shows the record, not that the host descriptor is of the
    view's current resource (moves are trusted to `moves()`). Low.

## 8. Tests as run (measured, 2026-11-29, through the machine queue, commit `1167e280e` = `8d956cf97` with `fast/combined8` `5c59adcaf` merged cleanly)

- victory-gpu `--features diagnostics`: 954 passed, 2 failed, 50 ignored. The failures are
  `list::tests::pooled_lists_are_reopened_handed_out_and_freed_when_idle` (passes alone) and
  `writers::tests::the_first_write_to_each_page_is_noted_with_its_callers` (fails alone, "the
  instruction is in `write_at`"; known, `hostlists0.md` 322 says it fails alone on the base; this
  branch does not touch `writers.rs`). The four `notfilled::tests` pass.
- victory-gpu plain: 828 passed, 1 failed (`pooled_lists_...`, passes alone), 50 ignored.
- victory-loader 105 + 2 + 1 passed; victory-hle 196 + 1 + 1 passed, 9 ignored.
- xtask: 7 passed, 2 failed, the known two (`repository_passes_policy`,
  `documented_switches_are_read`); neither output names this branch's files or switch.
- `go test` of `tools/bench/portline`: ok (with the new test).
- `cargo build --release -p victory --features diagnostics --bins`: exit 0.

Not tested: anything in the title; the census and the classing reach only as far as the pure
functions' tests (`place_of`, `object_tables`, `age`, the code windows against the globals).
