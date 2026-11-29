# The title's write-combined general heap: its buffers onto card memory of ours (`fast/ownheap`, 2026-11-28)

Started from `fast/submitpath` `84780e92c`. Marks: **read** (code or the title's image, by
address), **measured** (named file), **derived** (from what), **assumed**. Addresses are
image offsets of build 1.0.2.1 (`title+0x...`); nothing of the image is copied here.

## 1. What the heap is (read in the title's image)

- **It is the engine's "Game Physical" pool**, the third of nine pools the routine
  `title+0x1e1cf60` makes once at start. The pool names are the table at `title+0x6188cb0`:
  Game Virtual, Resource Virtual, Game Physical, Resource Physical, Unused, Pool, (unnamed),
  Game External, OS External. The sizes come from a table of two rows of ten words at
  `title+0x6186258`, one row per console model, copied to `title+0x71bf9b0` by the routine
  ahead of `title+0x1e1cf60`. Row 0, the one the series-s runs use (**measured**: the log's
  `0x4fd00000`): Game Virtual `0x48a00000`, Game Physical `0x4fd00000`. Row 1 (the other
  model, **derived**): Game Virtual `0x49400000`, Game Physical **`0x89700000` (2,199 MB)**.
  The heap's size is not a constant of the title: it follows the console model.
- **The call**: `XMemVirtualAlloc(0, size, 0x20003000, 0x283, 0x2404)`. `0x20003000` is
  `MEM_2MB_PAGES | MEM_COMMIT | MEM_RESERVE` (`xmem.h:42`); the brief's "kind 0x203000" is the
  host's kind as `xmem.rs` logs it (page-size bit taken off, `MEM_WRITE_WATCH` added). `0x283`
  is `XMEM_GRAPHICS | XMEM_GPU_OPTIMAL_BANDWIDTH_REQUIRED` (`xmem.h:60`, `:69`). `0x2404` is
  read-write, write-combined, graphics read-write. **No address-width flag is set**
  (`xmem.h:81-87` would be bits 12-14): the 1 TiB limit is the console's rule for all
  graphics memory (`graphics-memory-overview.md:21`), supplied on our side by
  `xmem::address_range` (`flags >> 12 & 7 == 0` gives 40 bits). The title did not ask for it.
- **The allocator keeps nothing in the heap.** The object is `title+0x71c2808` (function table
  `title+0x61883a0`), made by `title+0x5b1a7d0(object, size, base, 0x20000, title+0x71c28b0)`:
  base at `+0x20`, the bookkeeping's memory at `+0x28`, size at `+0x30`. The bookkeeping
  (`title+0x554f680`) is a table of `0x20000` nodes of 20 bytes in the image's own data at
  `title+0x71c28b0`, with a hash of 1,024 heads in front. A free (`title+0x53ea050`) takes a
  32-bit offset from the base, finds its node through the hash, and joins neighbours by node
  numbers. Offsets and sizes are 32 bits, the base is kept in 64. **Derived**: the allocator
  never reads or writes the heap's memory and works over a base at any address.
- **Who takes memory from it** (every use of the pool getter `title+0x4fc99c0(0, 2)`, nine
  places, and of the scoped switch `title+0x4fc9930(.., 2)`, one place):
  - `title+0x221ad20(bytes, alignment)`, the pool's allocation, called by
    `title+0x2474690(memory flags, kind, bytes, alignment)` when `kind < 2` (`kind` is bits 0-1
    of the object's byte `+0x10`; 2 and 3 go to `title+0x24746d0`), by `title+0x248e070` and
    by `title+0x75440`.
  - `title+0x2474690` has two callers: **the buffer creation `title+0x6dc20`** (the call at
    `title+0x6dce2`, 16-byte alignment) and **the texture creation `title+0x193de10`**. The
    texture creation takes the pool's memory for every texture it is handed no memory for and
    that is not made by the device alone: render targets and depth buffers (usage bits 0x20,
    0x40) as well as textures filled from bytes at their making (the fill is `title+0x16f7100`).
    One kind of depth buffer asks the system itself (`XMemVirtualAlloc(0, size, 0x20003000,
    0x283, 0x2004)`, not write-combined). So **the pool holds textures beside the buffers**,
    mixed by one allocator; section 3 says what that costs.
  - `title+0x5b67c80` takes one block directly; `title+0x2472ef0`, `title+0x2482c60` and
    `title+0x56a6db0` give memory back; `title+0x291a00`, `title+0xbfaea0` and `title+0x54933c0`
    only ask whether a pointer is the pool's (function at `+0xc0`).
- **What the buffer creation puts there** (`title+0x6dc20`): bytes = elements times stride,
  rounded to 16 for vertex, index and constant buffers; the usage word at object `+0xe` is the
  bind flags (1 vertex, 2 index, 4 constant, 8 shader resource, 0x80 unordered access). The
  address goes to the device's method at `+0x428` as it is, is kept at object `+0x18`
  (processor) and `+0x38` (card); for a constant buffer a 16-byte view record is written:
  `address + (1 << 52)` and `size / 16 | 0x2403c00000000`. An initialiser's bytes are copied
  in with `memcpy` (`title+0x6dd0b`).
- **How the card uses it** (**measured**, `combined3` `run.log`, account lines of the world,
  a frame): constant buffers bound as root views 580-870 (400-620 KB, each a fill of upload
  memory on our side today); buffers read through tables and directly indexed views (about
  1,000 refreshes, 4-6 MB copied); indirect arguments 65-95 refreshes; vertex and index data a
  handful; written by shaders or by copies on the card and landed: 125-140 landings, 0.8-1.8
  MB (class unknown), read-back class 8-10 landings, 150-195 KB; title copy commands into it
  out of the transient pool 7-16.
- **Whether the title's processor reads it** (**measured**, `combined3-census.txt`, one window
  of 20 frames at world second 236): 3.5 first reads of a page a frame.
  - 1.0 is `title+0xb96b8f` (a 4-byte float load, `vmovss xmm0, [rax+4]`) called from
    `title+0x17be292`, on bytes the title wrote.
  - **2.5 are the title's own `memcpy`, not our layer.** `victory.exe+0x44b3cb` resolves (the
    run's binary `victory-52d48490a.exe` with its PDB) to `victory_gpu::port_descriptors::copied`,
    the wrapper the title's `memcpy` and `memmove` imports are bound to. The three instructions
    (`VCRUNTIME140+0x1af3e`, `+0x1af42`, `+0x1afae`) are loads from the source. So the title
    copies 0x80 bytes or more out of pages holding landed read-back bytes, 2.5 pages a frame.
    The earlier correction (submitpath.md 9: "the layer's own code") is wrong; the title's P is
    3.5, still under the rule's 7. Which title routine calls the copy is one frame further up
    the stack, which the census does not walk.
- **Answer to "upload heap, or split by use"**: it is a general heap of the title's own buffer
  and texture objects, of every bind kind, some written by the card and read back in small
  pieces. A PC port would split it by use. The title's declaration (write-combined) says its
  processor writes and seldom reads; the census agrees for one window.

## 2. Addresses above 1 TiB

- The mapping of a buffer in card memory the processor maps has no address argument and has
  lain between `0x158_...` and `0x279_...` in every run and test so far (**measured**,
  ownbuffer.md 27 and submitpath.md 9): always above 1 TiB. I found no way to put it lower
  short of changing how the whole process lays out its memory. **Not possible as things are.**
- The title's own packing found on the paths the heap's pointers take: the constant view
  record keeps the address below bit 52; `title+0x291a00` keeps a pointer in 48 bits beside a
  16-bit field. Both hold any address a program can have. **Not searched**: every other holder
  of a pointer into the heap (the 345,786 functions were not swept for 40-bit masks). The
  check is the one the reservation's redirect used: the place a pointer cut to 40 bits would
  name is reserved without access, so a use faults at its instruction.
- **Our own layer cuts it.** `descriptor.rs` names a view of placed memory in its record by 40
  address bits (`PLACED_ADDRESS_BITS`), with the top 64 GiB of that field standing for the
  moved reservation (`PLACED_MOVED`). A placed view anywhere else above 960 GiB is a table
  entry: the slow form that made 10.6 to 12.2 million entries a film before the reservation
  got its span (the comment at `descriptor.rs:1199`). The heap needs a span of its own.

## 3. What decides the route: the textures in the heap (found after the first plan)

The first version of these notes chose the whole range as one buffer in card memory, answered at
the pool's `XMemVirtualAlloc`. I wrote most of it and then read the layer's own reads of the heap
by caller, which the earlier notes had not done. That reading rejects the whole-range route.

- **Measured** (`bench/rootlayout-exe/combined3-census.txt`, the last lines; one window of 20
  frames; callers resolved with the run's binary `victory-52d48490a.exe` and its PDB): of the
  pages of the heap that a copy of the layer's own touched first in a frame, 52,364 are named by
  caller. By what they are:
  - **texture uploads, 21,244 (41 %)**: `host::read_plain < host::copy_mapped_as <
    texture::with_read` in `texture::Staging::refresh_timed` 20,640, at the line of its
    write-watched branch (`texture.rs:1524` of that binary: the watch said the texture's pages
    were written, so it is read whole); `texture::readable < texture::mapped_bytes` 604;
  - refreshes of host copies, 26,512 (51 %): `host::copy_mapped_as < shadow::Shadow::copy <
    shadow::Shadow::take` 19,628; `Shadow::take_landed` 6,052 (two places); another caller of
    `Shadow::copy` 832;
  - landings, 4,096 (8 %): `safecopy::merge < land::piece < Shadow::land_card` 2,844,
    `Shadow::merge_under_writes` 1,252;
  - the rest (512): `memory::Memory::bring` 300, `Host::submit` (fills and copies) 212.
  The window's frames say "the layer's copies touched 1,353 to 3,266 pages first" each, so the
  texture uploads are of the order of a thousand 4 KiB pages, 4 MB, a frame in that window.
  **Not known**: which textures, how large, and whether the title wrote them or only their
  neighbours on the same pages (the write watch is by page).
- **Read** (`texture.rs`, `Staging::refresh_timed`): a texture is read whole from title memory
  on the processor and turned into the host's layout (`detile`) when the write watch says its
  pages were written; where memory cannot be watched the texture is guarded instead, and where
  neither works it is **hashed whole at every check**.
- **Derived**: a mapping of card memory can be neither watched nor guarded (the system refuses
  a change of its protection, error 87, ownbuffer.md), and the processor reads it at 13 to 42
  MB/s (measured, submitpath.md 9). With the whole heap there, every sampled texture of the
  heap is read whole through the bus at every check: 4 MB alone is 95 to 300 ms. The route
  would be correct and unusable. Moving the uploads onto the card needs the title's texture
  layouts undone by a shader of ours, a job of its own with nothing built for it.

So the heap cannot leave the mirroring as a range. **Its buffers can leave it one by one**, and
the code that does it exists.

## 4. What exists: the buffer creation's allocation is already ours to answer

`cardua.rs` with `victory_loader::card_ua` (`VICTORY_CARD_UA`, off in the combined set): the
title's allocation of a buffer object's memory (`title+0x6dce2`, the call to `title+0x2474690`
inside the creation `title+0x6dc20`) is pointed at a thunk that asks the layer first; the title's
free of such memory (`title+0x1086b0`) is filtered by range and gives the room back after the
submissions sent before it have run (`host::retire_after_submissions`). The memory is a pool in
card memory the processor maps (one heap, one buffer over it, one copy in place for every ask,
256-byte alignment a buffer). Its rule takes only buffers with unordered access that the title
never reads back, up to 1 MiB each, in a pool of 64 MB (**read**; the reading of the two places
is the earlier agent's, `victory-loader/src/card_ua.rs`, not repeated by me).

What that module does not have, because a shader-written buffer seldom needs it: the layer's own
processor-side steps for memory that exists on the card alone (section 5).

## 5. The processor-side consumers lose their order

With the mirror, a step of ours that reads title memory on the processor (a constant fill, a
title copy done at submission) is made right by the flights: writes of the card are declared,
landed into title memory, and the step waits for them. That wait is the blamed wait of
submitpath.md 3. A buffer in the pool has no title memory apart from the card's; nothing is
declared and nothing lands, so:

- a processor read of it at submission is **slow** (0.8-3.4 us a load) and **can be early**: the
  card may not have run the earlier submissions that write those bytes (a title copy on the card);
- a processor write into it at submission (what `Placed::prepare` does for a title copy) **is
  seen by lists still in the air**, which on the console read the old bytes.

Every such step moves into the queue's order:

| consumer | today (buffer in the heap) | buffer in the pool, with the switch |
|---|---|---|
| constant fill out of it | processor copy at submission, waits for flights | a copy on the card in a list of ours ahead of the submission's lists; if a title copy of the same submission writes its source, taken from that copy's source instead |
| title copy into it | on the card at its place, and title memory written at submission | on the card at its place only; nothing written at submission |
| title copy out of it | source read on the processor, or on the card if shaders wrote it | always on the card at its place; the destination lands like any shader's write |
| refresh, write watch, guard, landing, send | per range | none: the copy is the pool |
| a view's own bytes (`shadow::exact`), the heap pass | refreshed from title memory | copied from the pool on the card |
| a view of placed memory | named whole in its record | named whole by a span of its own (the pool lies past 1 TiB; else a table entry each) |
| the title's own reads | ordinary memory | through the bus: of the 3.5 pages a frame of section 1, the 1.0 outside landed ranges |

## 6. The routes, weighed again

**A. The `ownbuf` places made generic over regions.** Rewrites the reservation's working code
for a region that needs a twelfth of it. Rejected, as before.

**B. The whole range as one buffer of ours, answered at the pool's allocation.** Rejected
(section 3): the pool's textures. What I had built of it (the answer in `xmem`, the tripwire for
40-bit pointers, the early host device) is taken out again and is in no commit.

**C. The buffer creation's allocation, widened to every buffer only the processor writes
(chosen).** `VICTORY_OWN_HEAP=1` makes `cardua`'s pool larger (`VICTORY_OWN_HEAP_MB`, 512) and
gives it every buffer **without unordered access**, up to `VICTORY_OWN_HEAP_MOST` KiB (16,384)
each (`cardua::decide_written`). Shaders cannot write such a buffer, so the card reads what the
title's processor wrote with nothing in between, and a read by the title's processor gets its
own bytes back: slow, never wrong. That is why neither the title's lock (its way of writing a
buffer) nor a row that names the place dynamic keeps a buffer out, where the first rule had to
refuse both. Buffers with unordered access keep the first rule and its own switch.
**Only memory the title asks of this heap is taken**: the creation's allocator argument (`dl` at
`title+0x6dce2`, bits 0-1 of the object's byte `+0x10`) must be below 2, the values for which
`title+0x2474690` goes to the pool's allocation `title+0x221ad20` (section 1). Values 2 and 3
go to `title+0x24746d0`, which takes from pool 0, the title's general heap (section 10): memory
the title reads cached, so those buffers stay the title's and are counted, with their bytes,
since the start (the line's `asked_without_unordered_access_since_start`).
- Removes, for every buffer taken: host copy, refresh, send, write watch, guard, landing, and
  the wait for flights before a fill of it (nothing of it is ever in the air). The blamed waits
  were fills of constant buffer objects that a title copy on the card writes (card_steps.rs,
  `holder`): constant buffers have no unordered access and are taken.
- Leaves in the heap, mirrored as today: the textures; buffers with unordered access (unless
  `VICTORY_CARD_UA=1` takes them); buffers refused for size or a full pool; whatever
  `title+0x248e070`, `title+0x75440` and `title+0x5b67c80` allocate (not read by me). The write
  watch still walks the heap for those; how much less is the run's to say.
- Can go wrong:
  - the title frees a buffer's memory by another way than `title+0x1086b0`. **Read now, by
    direct calls**: `title+0x1086b0(kind, memory)` first asks a small-block allocator whether
    the memory is its own (`title+0x2472e80`, a range at `title+0x75df1b8`), then gives it to
    the pool's free `title+0x2472ef0` for `kind < 2` and to pool 0's free `title+0xbfae70`
    otherwise. The pool's free has two other direct callers and neither is handed a buffer
    object's memory: `title+0x248bf00`, a teardown that gives back the one block its object
    keeps at `+0x50` (taken by `title+0x248e070` with `title+0x221ad20(bytes at +0x5b4, 0x100)`),
    and `title+0xbfafb0`, the free of a pair of routines reached only through pointers whose
    allocation is `title+0x75440(bytes, which)`. The allocation routine `title+0x2474690` has
    only the two creations as callers, so no other routine gives a buffer new memory by a
    direct call (a lock that discards included). **Not excluded**: a call through a pointer,
    which the export's caller lists do not show. The line's `stray_frees` and a free of pool
    memory that never comes (the pool filling up over a film) are how a run would show one;
  - the title writes a buffer the card has yet to read. On the console the card reads the
    title's memory itself, so the title already waits for its fences; that holds here while
    the layer tells the title of a submission only after the host ran it. The owned buffer of
    the reservation lives by the same rule in every combined run;
  - the title's processor reads more of its buffers than the one census window says;
  - a view of 12-byte elements that starts at a buffer's first byte is on an element of the
    title's buffer but, two times in three, not of the pool (256 is no multiple of 12): it gets
    a copy of its own bytes, made on the card at each list (`from_heap`). Counted.
- Card memory: the pool's size, 512 MB by default, against a peak of 7,911 MB in use of an
  11,316 MB budget in combined3 (**measured**, its `summary.txt`). The pool is refused when the
  budget cannot hold it beside `VICTORY_OWN_HEAP_REST_MB` (8,400: that peak plus 440 MB for the
  top texture level, the earlier agent's figure, not verified). How many MB of buffers the film
  holds at once is **not known**: a full pool refuses further buffers (counted), which stay in
  the heap. Host copies of the taken buffers that lie in card memory today go away.
- Work: built (section 7). What a run may ask for next is listed in section 8.

**D. Only the classes that put waits on the path.** Route C takes them without knowing their
makers.

## 7. What is built (`fast/ownheap`)

One stage, behind `VICTORY_OWN_HEAP=1`, off by default. Without the switch no path changes:
every seam asks `ownheap::wanted()` or a span that is empty.

- `cardua.rs`: `decide_written` (pure, tested; the allocator argument is part of it); the pool's size and biggest buffer with the
  switch; the pool remembers which of its buffers only the processor writes, so that the title's
  lock of one is counted apart and not as a touch (pure, tested); `place` and `span` for the
  consumers; the patches are asked for by either switch.
- `ownheap.rs`: the pool's size against the card's budget (`fits`, pure, tested) and what it
  leans on (the card's steps and the copies at their place must be on, else nothing is taken);
  the fills (`fill`, `plan`: pure, tested, with chains of copies); the copies (`copied_into`,
  `copied_out`, `step_copy`); other copies over the pool (`from_heap`, `coming`,
  `card_refresh`); the list of copies ahead of a submission (`take_batch`, `sent`, `record`:
  tested on the card); the counters and the three lines a frame-rate line.
- Seams: `host.rs` (`root_constants_held` never fills early out of the pool; `run_deferred`'s
  fill, placed copy and copy steps; `take_coming`; the batch behind the owned buffer's in
  `submit`; `copy_mapped_as` and `read_into` count reads of the pool); `host/place.rs`
  (`place_copy` takes a destination in the pool and makes a host copy for a destination that
  has none when the source is the pool; `shaders_own`; `Placed::take_source`,
  `Placed::source_on_card`); `shadow.rs` (`Shadow::refresh` for a view's own bytes,
  `gpu_writes`' count); `descriptor.rs` (the pool's span in a placed view's record, tested);
  `texture.rs`, `watch.rs` (counts); `ownbuf.rs` (`card_place`, for a fill behind a copy out of
  the reservation).

**Tests and builds as run** (2026-11-28, through `tools/bench/cargo_slot.py`; nothing else
was run, and no title run was made):
- `check --locked -p victory-gpu --tests` on `886236a50`: no errors.
- On `a749a1450`, which has `fast/combined` `a75f40287` merged in:
  - `test --locked -p victory-gpu`: 740 passed, 0 failed, 50 ignored. None of the tests the
    brief names as flaky failed in this run, so none was run again alone.
  - `test --locked -p victory-loader`: 102, 2 and 1 passed, 0 failed.
  - `test --locked -p victory-hle`: 195 passed, 0 failed, 8 ignored; its integration test
    passed.
  - `check --locked --profile diag -p victory-gpu --features diagnostics --tests`: no errors.
    The tests were **not run** with the diagnostics feature, only type-checked.
  - `build --locked --profile diag -p victory --features diagnostics --bins`: built.
- This stage's own tests in that run: `cardua::tests::a_buffer_only_the_processor_writes_is_
  the_pools_whatever_the_title_locked`, `cardua::tests::the_pool_knows_its_buffers_only_the_
  processor_writes`, `ownheap::tests::` `the_budget_holds_the_pool_beside_the_rest_or_it_is_
  refused`, `a_read_sees_the_last_copy_that_writes_it`, `a_fill_behind_a_copy_takes_what_the_
  copy_puts`, `nothing_is_the_pools_without_the_switch`, `the_card_copies_out_of_mapped_card_
  memory_what_the_processor_wrote_there`, and the pool's span in
  `descriptor::tests::views_at_new_addresses_add_no_entries`: all passed.
- The card test run again alone with its output shown (`RUST_TEST_NOCAPTURE=1`; the queue hands the environment on, `cargo_slot.py:208`): passed, and printed none of its three "not run" notes. So it ran on this PC's card: three copies out of a buffer in card memory the processor maps into two buffers both sides write, in one list of `record`'s, executed, the bytes compared.
- **What no test covers**: the hook at the title's allocation with the switch (it needs the
  title), the seams in `host.rs`, `host/place.rs` and `shadow.rs` (they need a submission), the
  order of the batch against the lists of a real submission. A run is their first test.

## 8. After the first run

1. Whatever the counters name: fills left to the processor, copies done by the processor, reads
   through the bus, shader writes on other copies over the pool, frees that are no buffer's
   start.
2. The pool's size from "pool full" and the bytes in use.
3. Constant buffers of the pool bound where they lie (`constplace`, raw views): no fill at all.
4. Views of 12-byte elements, if their copies are many: three more buffers over the pool's heap,
   64 KiB apart, give every such start an element (65,536 is 4 past a multiple of 12).
5. The title's own readers, if a census of the pool shows more than the one known.

## 9. The goal of 2026-11-28 night (plan.md P, condition B) against this route

Condition (B): "the write watch is never asked, no title page is guarded for the layer, and
nothing is copied back from the card that the title's code does not read". The heap's rows of
run 4 are in `re_notes/mirrorlist.md` (`fast/mirrorlist` `df9619f99`, **measured** there, a
frame): 167.6 kernel askings and 487 MB walked for the submission's asking; 568 root-constant
fills (434 KB); 4,723 KB of buffers read through tables and the heap's views; 2,165 KB sent;
54 refreshes of indirect arguments; landed 727 KB of class unknown, 168 KB read-back, 68 KB
card-only, 4.2 KB written-once.

**What this stage takes out of those rows, if the buffers behind them are made by
`title+0x6dc20` with allocator argument below 2, fit, and are told to the layer** (each of the
three is counted by the line; none is known before a run): the fills (done by the card ahead of
the lists: a root view's room is a buffer the card can write, `host.rs` `constants_room`), the
refreshes of buffers read through tables and views, the sends, the indirect arguments, and
with them the submission's asking for those ranges.

**What it does not take out, so the heap's rows do not read zero from this stage alone:**
1. **The textures in the heap** (section 3). They are the inventory's item W4, its own stage
   (textures classed at creation, uploaded on the title's notice, not on the watch). Until then
   the watch is asked for them (`texture.rs`, the write-watched branch).
2. **Buffers with unordered access.** Their landings are the 727 + 168 + 68 + 4 KB above. Two
   things act on them, neither mine: `fast/landread` (land only where the title's code reads)
   and `VICTORY_CARD_UA`'s own rules (the buffer into the same pool, by class). A buffer with
   unordered access that the processor also writes is still refreshed by the watch.
3. **Buffers refused**: bigger than `VICTORY_OWN_HEAP_MOST`, a full pool, a creation not told.
4. **Memory taken from the pool by other routines than the buffer and texture creations**:
   one block of `title+0x248e070`'s object (bytes at its `+0x5b4`, aligned to 256), whatever
   the pointer-reached `title+0x75440` hands out (aligned to 256; its users not read), one
   block of `title+0x5b67c80` (not read). What the card does with them is not known.

When 1 to 4 are answered nothing in the heap is asked of the watch, and the heap can be
allocated without `MEM_WRITE_WATCH` (the switch `fast/portline` builds). The whole range in card
memory (route B) would read zero by construction and is still wrong: 3.3 MB of textures are
hashed a frame today (mirrorlist section 3), which through the bus is 80 to 250 ms a frame at
the rates measured on this PC (**derived**: 13 to 42 MB/s).

## 10. What the coherent graphics region (`0x900000000`) needs after this

The pool is not shaped after a region: it answers the buffer creation's allocation call,
whichever of the title's allocators the call would have reached, and `ownheap`'s steps act on
"is this address in the pool". So nothing has to be written again for a second region **for
buffers that `title+0x6dc20` makes**. What is needed:
1. **What the region is: the title's general heap, not a graphics heap.** `title+0x24746d0`
   (allocator argument 2 and 3 of the buffer and texture creations) takes from
   `title+0x4fc99c0(0, 0)`, pool 0 of the nine, "Game Virtual" by the name table (**read**).
   Pool 0's size in the row the runs use is `0x48a00000` (section 1), and the log's region is
   `0x900000000+0x48a00000`, allocated in the line before the heap's (**measured**:
   `20261128-194920-combined3\run.log` lines 108-109). **Derived**: the coherent region is
   that pool, the heap every ordinary allocation of the title's comes from; it was asked for
   as graphics memory so that buffers and textures can lie in it. That is why the title reads
   it cached, and why its rows are small (22.6 askings, 28.6 MB walked, 0.38 MB refreshed a
   frame). **It cannot be moved whole into card memory by any route**: the title's own data
   live there. Only what the card reads of it matters: the buffers and textures of argument 2
   and 3, which come through the same two creations. The count since the start in this
   stage's line says how many such buffers there are and their bytes.
2. **A read census of the region before any rule takes its buffers**: the title asks for that
   memory cached, so it may read it, and a read of card memory costs 0.8 to 3.4 us a load. The
   census cannot be made after the move (card memory cannot be guarded).
3. **The 56 small read-back buffers kept apart**: they stay processor memory (a read-back
   resource the title maps, or today's title memory with a landing only into them). The rule
   for it is the row or the class of the way, which `decide` already reads for buffers with
   unordered access; a read-back buffer without unordered access (a copy's destination) would
   pass `decide_written` if its allocator argument were let in, which is why it is not.
4. Then `HEAP_KINDS`' check becomes a rule by class for arguments 2 and 3, and the pool's size
   follows the bytes counted in 1.

## 11. The first run (proposed, not made)

One run of the whole film with the newest combined set (`combined5-env.txt`) plus
`VICTORY_OWN_HEAP=1` and `VICTORY_OWN_HEAP_MB=1024`, on a build of this branch merged with the
combined line, with its own warmed cache folder; compared with run 5 (or 4) by film places,
not by an alternated switch: the pool exists from the start or not at all. The larger pool is
for the first run only: how many MB of buffers the film holds at once is not known, a full
pool would leave buffers in the heap and blur the rows, and the budget holds it (8,400 MB kept
for the rest plus 1,024 against 11,316, the figures of section 6). `pool_used_kb` then gives
the size to keep.

Read, in this order:
1. The start: "own heap (VICTORY_OWN_HEAP): buffers of the title's that only its processor
   writes are made in a pool in card memory ..." (or "not working" with its reason: then the run
   is a plain combined run and says nothing of this), and no warning that the title's
   allocation and free were not patched.
2. Device kept to the end; the film whole at world seconds 155-190 (captures, by eye).
3. The pool's line a second: made by rule "written by the processor only"; refused "pool
   full" (to be 0, else the size is too small: `pool_used_kb` against `pool_kb`), "size",
   "creation not told", "the title's other allocator"; `stray_frees` (to be 0: anything else
   is a free the patch does not see whole); `locks_of_written`.
4. The three `own heap` lines: fills on the card, from a copy of the same submission, early,
   **left to the processor** (to be near 0: each is a read through the bus); copies; **the
   layer's own reads of the pool through the bus by reader** (to be 0).
5. The account rows of `x948a00000-gfx-wc`: `[fill]` on the processor, `[refresh]`, `[send]`,
   `[watch]` askings and MB walked, `[land]`, and the blamed waits before fills. Expected to
   fall by what section 9 names; what stays is section 9's list 1 to 4 and is to be told
   apart by the texture refresh line and the landing rows by class.
6. Timeline windows: what stands behind the present now.
7. The frame in the quiet-driver stretches against the same film places of run 5. No gain is
   promised: the title's own reads of its buffers now go through the bus, and that cost has no
   counter (card memory cannot be guarded); it shows only as the title's own time.
8. Card memory in use against the budget.

What an outcome means: device lost or a broken picture with the switch and whole without: the
order of the layer's steps (section 5) or a free by another way; the capture's first bad frame
and `stray_frees` tell which. Rows unchanged: the buffers are not made by `title+0x6dc20` or are
refused; the line's refusals say which. Rows down and the frame not: the stage is still gone
from the heap's buffers, and the path's next link is the timeline's to name.

## 12. Run 6 and the live read (revision of 2026-11-29)

Run 6 (`20261129-003930-combined6`, `VICTORY_OWN_HEAP=1`, pool 1,024 MB) kept the device and ran
the film, and its picture broke on one credit card in two bursts (frames 5585 and 5593, film
164.9 to 165.7 s; 5625 and 5633, 167.2 to 167.5 s; `re_notes/combined.md` 11 on `fast/combined`).
This stage is one of two candidates. The candidate here is the assumption of section 6 that was
never measured: that the title does not write a pool buffer again between submitting a list that
reads it and the card running that list.

### 12.1 What run 6's log says of the window (measured, `run.log`; the world began 05:41:02.320 UTC)

Read from this stage's four lines a second and the pool's line, film second by film second (a
line covers the second before it):

- **Nothing of this stage's own warnings**: over the whole film 0 early fills, 0 fills left to
  the processor, 0 copies by the processor, 0 reads of the pool by the layer, 0 stray frees.
- **The lock rate.** The title locks pool buffers 52 to 57 times a frame through the film (214
  of 240 lines lie in that band). The three lines at film 160.5 to 163.5 s, the seconds before
  the card breaks, say **68.0**, the highest of the film but for one line of 69.
- **Buffers made and given back.** Most seconds make and give back fewer than 2 buffers a frame.
  The line that covers film 164.6 to 165.6 s, **the first burst**, is the only one of the world
  with both high: **11.8 made (18.1 KB) and 14.1 given back (16.9 KB) a frame**. A line three
  seconds earlier makes 16.1 a frame (32.1 KB) and gives back 0.1. The second burst's second
  shows nothing of the kind (0.0 to 1.6 made, 0.2 to 1.9 given back).
- **Other modules' warnings in film 158 to 170 s** name no cause: the title's copies on the card
  compared alike every second (281 of them in the second before the first burst, 11 to 93
  elsewhere); a texture changed after its upload at 158.4 s; a texture copied back that could
  not be tiled at 159.9 s; one line of a null unordered texture view at 165.3 s, its 8,192nd.
- **The log cannot tell** which pool buffers a list of those frames read, which the title locked,
  or whether any byte changed under a list: no line of this stage is per buffer. That is what
  the check of 12.3 is for.

### 12.2 How wide the window is (read in the code)

- **Before the pool (run 5's form)** a heap buffer reached the card as a snapshot. A list's use
  of a range is a deferred step (`Shadow::refresh`, a `Step::Refresh`; a constant buffer bound as
  a root view is a `Step::Fill`, `host.rs` `root_constants_held`). The steps run when the
  submission is prepared (`Host::submit`, `run_deferred`): the processor reads the title's
  bytes then, and they go up in the queue's order. With the set's `VICTORY_THIN=1` the
  preparing is done by a thread of ours behind the title's submit call
  (`queue/behind.rs`), at most 64 submissions and one present behind it
  (`VICTORY_SUBMIT_DEPTH`, `VICTORY_SUBMIT_FRAMES`). So the bytes had to hold still from the
  title's submit call to our preparing, less than a frame.
- **With the pool** the card reads the title's own bytes: a fill when it runs the batch ahead of
  the submission's lists (`ownheap::take_batch`), a view, vertex or index range when it runs the
  draw. The bytes have to hold still until then: run 5's window plus the time from our
  preparing to the card's running. Nothing in our code bounds that second part in frames of
  the title's: a present call returns when the present before it was **sent**
  (`queue/behind.rs` `frames_most`), not when the card ran it, and the title's frame events
  are a clock of ours (`frame.rs`: "ticking once per interval ... tie the clock to presentation
  if a title paces by them", a shortcut the file names). **Not read**: what bound the host's
  own present puts on the queue.
- **What the title relies on.** The console's card reads the same memory live, so a correct
  title orders its writes against the card. By class of buffer:
  1. written once at its making (an initialiser's bytes): never in the window;
  2. written again only behind a fence the title waits for: safe here too. Our fences are told
     when the card has run the lists (`relay_land`: a flight's signals follow it; the early
     telling of `VICTORY_LAND_READ_ONLY` is of flights the card has run), later than the
     console's, never earlier;
  3. **the rotating sets**: the title's lock for buffers written every frame "picks one of the
     two or three buffers of a set by the frame" (title+0x5121550, 92 direct calls reach it;
     read by an earlier agent, `victory-loader/src/port_locks.rs`), and `ownbuffer.md` 2 reads
     the same of the transient arenas: "the title rotates slices without a fence, relying on
     the frame pacing". A set of two is safe while the card is less than two frames behind
     the title's frame count. **On the console the frame events are the card's own flips; here
     they are a clock.** This is where our case can differ from the console's, and it is the
     class the pool took: no unordered access, made empty, written under the lock (R6 and R7
     of `ownres.md`);
  4. appended to where no submitted list reads: safe anywhere;
  5. written through a pointer the title keeps, outside any lock (`writers-resources.md` 7):
     not read by me;
  6. constant buffers the title fills by its own copy commands: ordered in the command
     stream, safe.
- **Freed and taken again**: a pool buffer's room goes back to the pool only when every
  submission the title made before its free has run, and 64 more (`host.rs`
  `retire_after_submissions`, `bury`). Safe by the code unless the title holds a recorded list
  for more than that. The check counts it.
- **Write-combined stores**: the pool's mapping is write-combined, as the title's heap is; a
  store not yet flushed is not in the card's memory. The console has the same property. Not
  measured here.

So the window is real by the code and the class at risk is named. Whether run 6's two bursts
are that class is not shown by anything read: a wrong picture needs the card two frames behind
on a buffer whose bytes differ frame to frame.

### 12.3 The check (`VICTORY_OWN_HEAP_CHECK`, `ownheap/check.rs`)

With `VICTORY_OWN_HEAP=1`. Level 1 reads no card memory and costs a mutex and a map lookup at
each event; levels 2 and up read card memory through the bus and are no timing runs.

- **The card's lag**: for every submission, the frames the title began and the milliseconds
  between its preparation and the card having run it (a histogram 0, 1, 2, 3 or more frames).
  A set of two needs fewer than two.
- **Announced writes in the window**: every pool buffer carries the newest submission that read
  it (fills and title copies out of it, stamped as they are prepared; every range of the pool's
  copy a list asks for through `Shadow::refresh` or the heap pass, stamped at the list's
  submission). A lock of the title's (the lock hook, with the record's kind: 2 is the rotating
  lock), a free, and a room taken again are "in the window" if that submission has not run.
  Counted per frame by kind, the first 32 said with the buffer, its row and how far behind, and
  the four most locked buffers of each second named. Room taken again in the window is to be 0.
- **The bytes** (level n of 2 and up, one in n): a fill's bytes as the processor reads them when
  the submission is prepared (what run 5's form sent up), against what the card put into the
  fill's room; the first 1,024 bytes of a range read in place, then and when the card has run
  the submission, before any fence behind it is told. Not compared where a title copy on the
  card writes the range in between. A difference is a write of the title's processor that no
  fence ordered: said with the address, the bytes, the buffer and its row.
- **What it cannot see**: a write outside any lock to bytes no compared range holds; a read of
  the pool the layer resolves through none of those places. Short of comparing every byte a
  list reads no check sees those, and that shadow costs two reads of all of it through the bus:
  by the heap's rows of run 5 against run 6 at least 0.45 MB of fills and 3.7 MB of refreshed
  bytes a frame moved to the pool, so 200 to 640 ms a frame at 13 to 42 MB/s (**derived**).
- The port line carries `heap_window_locks`, `heap_window_reuses`, `heap_compared`,
  `heap_differing` (all 0 without the check).

### 12.4 What run 6 says of the refusals (correction to the readings of it)

- **"Refused nothing" is not what the lines say.** 36 of the 317 pool lines have "creation not
  told or no pool" above 0: up to 7.2 a frame before the world and 0.1 to 0.8 a frame in 26
  seconds of the film (**measured**). In the build that ran, that reason also counted **every
  buffer with unordered access**, because `VICTORY_CARD_UA` was unset (**read**, `cardua.rs`
  `allocating`): the two cannot be told apart in run 6. And a mean per frame prints 0.0 for one
  buffer in a second: a single buffer refused for its size at load cannot be seen.
- **The 380 refreshes a frame that keep the heap asked** (`heapbufs.md`) are all of copies with a
  side in the card's memory (**measured**: the account's rows of kind `card-copy`; the kinds
  `title-buffer` and `window` of run 5, 225 refreshes a frame, are gone). With the set's
  `VICTORY_CARD_BUFFERS_MIN_KB=64` that is every copy of 64 KiB or more, a buffer's or a
  window's (**read**, `shadow.rs` `account_kind`: the card side is asked first). So the kind
  does not say whether a refreshed range is a buffer with unordered access, a buffer over 16
  MiB, or memory of another taker. **Not known from run 6.**
- Fixed for the next run: buffers with unordered access have a reason of their own, and the
  pool's line totals what it made and what it refused since the start, by reason, with bytes.

### 12.5 The other takers of the heap's memory (read in the image)

- `title+0x5b67c80` takes memory for **a texture**: it sizes a texture description of the
  screen's dimensions (`title+0x51fbd80`), takes that many bytes from the pool and hands them to
  the texture factory as the texture's memory (`title+0xcc24a0`). It is the texture stage's.
- `title+0x248e070` takes one block of the bytes at its object's `+0x5b4`, aligned to 256,
  clears it with the object's other arrays, keeps it at `+0x50`; `title+0x248bf00` gives it
  back at teardown. What it holds is **not read**.
- `title+0x75440(bytes, which)` is an allocation routine reached through a pointer; its free is
  `title+0xbfafb0`. `heapbufs.md` reads its user as the ray-tracing structure builder
  (`title+0x75480`). Structures are written by the builder's programs on the card and read by
  address (`memory.rs`), not written by the processor: not this pool's class.

### 12.6 What the pool did not take, counted (the line added for the next run)

**Two statements of this section are corrected in 13.1**: a title buffer's copy has a card side
whatever its size in this set, and the run has two write-combined regions, not one.

Run 6's account, run 5 beside it (**measured**, `combined6-account-heap.txt`, means of 188 and
190 world lines, per frame):

| the heap's rows | run 5 | run 6 |
|---|---|---|
| refreshes of copies with a card side | 513.3 | 380.1 (heap views 170.2, tables 173.5, indirect arguments 35.2, other 1.2, index 0.06) |
| refreshes of title-buffer copies (no card side) | 174.6 | 0 (no row) |
| refreshes of windows (no card side) | 51.9 | 0 (no row) |
| the watch asked for the heap: askings, MiB walked | 171.3, 564.6 | 123.3, 286.6 |
| landings: class unknown, read-back, card-only | 114.5, 8.4, 5.1 | 97.5, 8.4, 4.8 |
| fills left to the processor | 585.0 | 0 (no row) |

- **Derived**: both rows without a card side read nothing in run 6. A title buffer's copy has a
  card side when the copy is 64 KiB or more (**read**, `shadow.rs` `big`: `cards()` and the size
  at least `card_limits().0`; the set has `VICTORY_CARD_BUFFERS_MIN_KB=64` and no
  `VICTORY_CARD_ALL`), with unordered access or without. So in the world of run 6 **no title
  buffer below 64 KiB in the heap is refreshed by the processor any more**, of either kind. What
  is left is a title buffer of 64 KiB or more that is not in the pool, or a window that was given
  room on the card (`window_card_for`, `by_address`).
- **Derived**: the refreshes fell by 49 % (739.8 to 380.1) and the walked MiB by 49 %, the
  askings by 28 %. One asking serves all the copies a submission refreshes (`ask_once`), so the
  askings fall only when a submission has **no** refresh left in the heap. Taking most of the
  remaining refreshes away will not take most of the askings away.
- **Not known from run 6**: how the 380 divide between buffers with unordered access, buffers
  over the pool's biggest (16 MiB), and memory that is no buffer object's. The copy's kind in
  the account cannot say (12.4).
- **The line that tells it** (`ownheap::left`, called where the account books its refresh rows,
  `Host::update`): for every refresh the processor does of a copy in write-combined title
  memory, by the copy's own facts: card-written or not (`Shadow::written`: shaders, or a title
  copy at its place), a title buffer's copy or a window, bigger than the pool's biggest or not.
  Five classes, each with refreshes, KB asked and KB copied per frame. Its sum is to agree with
  the account's refresh rows of the heap; if it does not, another region of the run is
  write-combined too (**assumed** not: the readings name one).
- With it the pool's line totals since the start what it made and what it refused by reason, with
  bytes (12.4). A buffer in the class "never card-written, small enough" with no matching refusal
  is one whose creation never reached `title+0x6dce2`.

### 12.7 What the heap would still be asked for with `VICTORY_CARD_UA` on (derived, by class)

No figure can be derived for the askings: the split of 12.6 is not known, and askings do not
follow refreshes in proportion. By class, from what is read and measured:

- **Buffers with unordered access that `VICTORY_CARD_UA`'s rule takes** (write-combined memory, no
  buffer of their way locked, no row naming them read back or dynamic, up to 1,024 KiB, enough of
  their way ended; `ownres.md` 18 and 20, **read** by an earlier agent): their refreshes and their
  landings go. The landings of class unknown and card-only are of this kind at most: 97.5 and 4.8
  a frame (**measured**).
- **Buffers that rule refuses stay asked**: the ones a row names read back (8.4 landings a frame,
  168 KB, **measured**; their refreshes are not separable), ways the title locks (its check run
  found one pool buffer locked 0.67 to 0.93 times a frame, `ownres.md` 18, **read**), and buffers
  over 1,024 KiB. Each submission that refreshes one of them still asks.
- **Memory that is no buffer object's** (windows; the other takers of 12.5): asked as before. Run
  6 has none below 64 KiB; above it not known.
- **Textures** ask through their own path (`tex_watch_asks`), not in this row.

So the heap's row reaches 0 only if the read-back and locked classes get an answer of their own
(the title reads them, or writes them under a lock: the PC form is a lock on staging memory and
an ordered copy, 12.2), and the census of 12.6 shows no window left.

### 12.8 The other takers, read further (replaces 12.5 where the two differ)

The export names the pool by its getter with constants, `title+0x4fc99c0(0, 2)`, in seven
functions (calls whose arguments the decompiler shows as variables are not counted): the
allocation `+0x221ad20`, the free `+0x2472ef0`, the direct free `+0x2482c60`, a destructor's free
`+0x56a6db0`, the texture taker `+0x5b67c80`, a statistics reader `+0x88b8a0` (sizes only) and the
queue's free `+0xbfaea0` (asks whether a pointer is the pool's).

- **`title+0x5b67c80`: texture memory.** Sizes a texture description of the screen
  (`+0x51fbd80`), takes the bytes from the pool, hands them to the texture factory (`+0xcc24a0`).
  Its memory goes back by the direct free `+0x2482c60`, not through `+0x1086b0`: the callers
  (`+0x327bf90`, `+0xcc1a70`, `+0x2607990`) are teardowns that walk global tables from
  `title+0x849ce60` on, and the routines that fill those tables (`+0xf7d7c0`, `+0x327d180`) size
  textures with the same `+0x51fbd80`. **Not followed**: the allocation of each table entry.
- **`title+0x248e070`: one block read from a file. Correction: `title+0x51d2260(file,
  destination, bytes)` is a read, not a clear.** `+0x248f400` opens the file and checks an
  0x80-byte header (a version, two names, a 64-bit value). Six sections follow: records of 0x70
  and of 0x18 bytes, two tables of 8-byte (offset, length) entries and a blob go into ordinary
  memory; the sixth, of the bytes at object `+0x5b4`, goes into one block of the heap aligned to
  256 and kept at `+0x50`. `+0x248f680` then resolves, for every 0x70-byte record, seven pairs of
  pieces: one in that block and one in the ordinary blob (`+0x248feb0`). The block is freed at
  teardown (`+0x248bf00`, the pool's free directly). What the pieces are is **not read to the
  end**. **Assumed**: prebuilt ray-tracing structures (the alignment is the structures'; the
  teardown `+0x248b570` that frees the block also ends the console's BVH builder). Written once
  by the processor from the file.
- **`title+0x75440(bytes, which)`: ray-tracing structure memory.** With `which = 1` it takes
  `bytes` of the pool aligned to 256. With `which = 0` it takes from a **sub-allocator kept at
  `title+0x8420808`**, whose memory is itself one block of the pool: `title+0x5b1a6e0(bytes)`
  takes that block (through the wrapper `+0x56abf90`, which is `+0x75440(bytes, 1)` and traps on
  none), keeps it at `title+0x75a47e8` and builds the allocator over it (`+0x5b1a7d0`, the routine
  the nine pools are made with). It is called by the ray-tracing set-up `title+0xbfb0b0` when the
  size at `title+0x84207e0` changes. The wrapper's other callers: `+0x5c0c3b0` calls the structure
  builder `+0x75480` (it imports `GetRaytracingAccelerationStructurePrebuildInfo`) and takes the
  bytes its result names; `+0x22c990` takes one block per entry of a table. Three direct calls
  with `which = 0` are **not read**. The free is `+0xbfafb0` (the sub-allocator if the memory is
  its own, else the pool's free); `+0xbfaea0(slot)` frees a queue of 0x30-byte entries that way.
  None of it goes through `+0x1086b0`.

**So none of the three is a buffer of the pool's kind, and no hook was built.**

- A structure is bytes in the console's own form that the console's card reads by address. The
  host's card cannot read them, whoever wrote them: the layer has to build its own
  (`memory.rs`, an earlier agent's reading, not mine). In card memory the layer's own reads of
  them would go through the bus, with nothing gained.
- What each needs instead: the texture taker is the texture stage's. The structure memory (the
  sub-allocator's block at `+0x5b1a6e0`, the blocks of `+0x5c0c3b0` and `+0x22c990`, the file's
  block of `+0x248e070`) needs to be **announced** to the layer as structure memory where it is
  taken, so that no window is made over it and the watch is never asked about it. Whether
  windows are made over it today is what the census's two window classes say in the next run
  (12.6): proposed, not built.
- **Derived, not shown**: the heap holds three things by size: the buffers (63 MB in use in the
  pool in run 6, **measured**), the textures, and the ray-tracing block, whose size
  (`title+0x84207e0`) was not read at run time.

### 12.9 The revision as built and tested (2026-11-29)

- **Run 6a** (run 6's set without the texture switch, `VICTORY_OWN_HEAP=1` still on) showed the
  credit cards whole (`re_notes/combined.md` 12 on `fast/combined`): run 6's picture fault was
  not this stage's. 12.1 stays as a reading of the log; it names no cause. The window of 12.2
  is still real by the code and still unmeasured: the check is what counts it.
- **Tested tip `5004daeea`**: the merge of `fast/combined` at `959b163a8`. (The merge's message
  names `31fddbdc2`, that commit's parent: the tip moved between reading it and merging.)
- **As run through the queue** (outputs in the session's scratch folder, not kept):
  - `test --locked -p victory-gpu`: 794 passed, 1 failed, 50 ignored. The failure is
    `viewplace::tests::a_fill_copies_a_place_of_the_epoch_now_and_nothing_else`
    (`viewplace.rs:781`), a test of the tables' fill, in no file this stage changed. Its
    `placed_bytes` answers nothing once another test moves the epoch; the test allows for that
    at the fill before it and not at this line. **Alone once: passed** (1 passed, 844 filtered
    out, on the same tree).
  - `test --locked -p victory-loader`: 105, 2 and 1 passed, 0 failed.
  - `test --locked -p victory-hle`: 196 passed, 9 ignored, 0 failed (1 and 1 in the other
    targets).
  - `test --locked -p xtask`: 7 passed, 2 failed, the same two that failed in run 6's chain
    (`combined6-chain/test-xtask.txt`): the policy test (152 files of types not on the
    allowlist, all under `tools/`; 143 then, the nine more are the integration branch's tools)
    and the switches test (`VICTORY_BIND`, `VICTORY_HELPER_NORMAL`, `VICTORY_WARM`, named in
    other stages' notes). Neither names a file or a switch of this stage.
  - `check --locked --profile diag -p victory-gpu --features diagnostics --tests`: finished.
  - `go test ./...` in `tools/bench/portline` (a whole-queue entry, as `chain7a.sh` does it): ok.
  - `build --locked --profile diag -p victory --features diagnostics --bins`: finished.
- **New tests**: four of the check (`ownheap/check.rs`), one of the census (`ownheap.rs`); all
  five ran and passed in the suite above.
- **Not run: the title.** Nothing of the check has run in a title process. Its pure parts are
  tested; its seams are read, not exercised: the lock record's kinds at the lock hook, the
  submission numbers at the three places a submission is known to have run, the lists' keys,
  and that a fill's room is not used again before the compare.
- **For the next combined run**: `VICTORY_OWN_HEAP_CHECK=1` beside `VICTORY_OWN_HEAP=1` (no read
  of card memory). A level of 8 to 16 for the byte compares is a second run's, and no timing
  run.

### 12.10 Correction to 12.2: the title's own frame fence

12.2 says nothing in our code bounds, in frames of the title's, the time from our preparing a
submission to the card running it. That is right of our code and leaves out the title's:

- **Read** (`queue/behind.rs` 913-918, an earlier agent's comment, and the image): the title
  waits for a fence in a loop of its own in every frame. `title+0x4fb0ad0(fence object, value,
  test, block)` polls the fence's value in memory until it has passed `value`. Our signals are
  told when the card has run what stood before them (`VICTORY_SIGNAL_EARLY` is not in the
  combined set), so this wait holds the title's frame back behind the card, as on the console.
- **Not read**: which value the frame's loop waits for, that is how many frames the card may be
  behind when the wait lets the title go on (the callers above `title+0x4fb0a90`). If it is the
  frame before, a set of two is safe here as there.
- So the window is bounded by the title's wait, by an amount not read. The check's first figure
  (submissions the card ran with the title 0, 1, 2, 3 or more frames further on than at their
  preparation) is that amount, measured: a set of two needs the last two columns at 0.

## 13. What the pool did not take, named (revision after runs 7c to 8c, 2026-11-29)

Asked by the coordinator after runs `20261129-054523-combined8`, `-063326-combined8a`,
`-072221-combined8b`, `-081152-combined8c` (all with `VICTORY_OWN_HEAP=1` and
`VICTORY_OWN_HEAP_CHECK=1`): name the class "never card-written, small enough" (65.9 refreshes
a frame in run 8), take it, say what is left in the heap that is no buffer object's; and two
additions from `fast/cardua2`'s report (`re_notes/cardua2.md` there, tip `2fabf55a6`): a
disagreement between the census of 12.6 and the account, and whether the pool and its check
hold with that branch's buffers in it. Marks as before. **Nothing here ran in the title.**

Figures of this section marked "measured, my reading" come from two readers of a run's log kept
in the session's scratch folder, not in the repository: the account's `[refresh]` rows and the
census line, both as means over the one-second lines from the first `port conditions: world=1`
to the close request (run 7c: 194 lines, 09:17:52 to 09:21:14; run 8: 189 lines, 10:46:32 to
10:49:48).

### 13.1 The census counts two regions, the account's heap rows one (the disagreement of run 7c)

`fast/cardua2` measured in run 7c: the census of 12.6 reads 591 refreshes and 1.2 GiB asked a
frame, the account's rows of the heap 373 and 532 MB, the bytes copied agree; not explained
there.

**Measured, my reading, a frame:**

| | run 7c | run 8 |
|---|---|---|
| account, `x948a00000-gfx-wc` (the heap): refreshes / MB asked / KB copied / ms | 381.90 / 560.17 / 1,022.29 / 1.16 | 393.54 / 567.86 / 1,199.29 / 1.11 |
| account, `xac2420000-gfx-wc`: the same | 217.83 / 700.63 / 0.00 / 0.04 | 222.57 / 701.33 / 0.00 / 0.04 |
| account, both together | 599.73 / 1,260.80 / 1,022.29 | 616.11 / 1,269.19 / 1,199.29 |
| census, sum of its classes: refreshes / KB asked / KB copied | 599.74 / 1,291,080 / 1,022.3 | 616.13 / 1,299,649 / 1,199.3 |
| census, card-written: mean (median) | 541.10 (550.2) | 553.91 (561.5) |
| census, never card-written, small enough: mean (median) | 58.62 (63.2) | 62.18 (65.9) |
| census, never card-written, bigger than 16 MiB | 0.02 | 0.04 |
| census, windows, either kind | 0.00 | 0.00 |

- **Neither counts wrongly; they count different memory.** The census counts every refresh of a
  copy in write-combined title memory (**read**, `ownheap.rs` `left`: `shadow::is_write_combined`
  of the range, no region asked). The account books by region. The run has **two**
  write-combined regions: the heap `0x948a00000+0x4fd00000` and `0xac2420000+0x703b0000` (1,795
  MB, protection 0x2404, declared about a minute before the world; **measured**, run 8's log).
  The census's sum is the account's two rows together, to the second decimal, in refreshes, in
  bytes asked (1,260.80 MB is 1,291,059 KB) and in bytes copied.
- **12.6 assumed one region** ("another region of the run is write-combined too (assumed not)")
  and said the census's sum is to agree with the account's refresh rows of the heap. The
  assumption fails; the sentence is right only of the two regions together.
- **Which figure to trust against what.** For the heap, the account's rows: 380.1 a frame in
  run 6 (12.6, an account figure), 381.9 in run 7c, 393.5 in run 8. The census's "card-written
  561, small 65.9" of run 8 are medians over **both** regions: 222.6 of the 616.1 refreshes a
  frame are the second region's. How each class divides between the regions **is not in any line
  of runs 7c to 8c**. One bound (**derived**): the second region's refreshes ask 718,162 KB a
  frame and the small class asks 40,370 KB in all, so at least 94 % of the second region's asked
  bytes are in the card-written class.
- **The second region's refreshes are not what keeps the heap asked** (**measured**): they copy
  no byte, take 0.04 ms a frame against the heap's 1.11, and the account has no `[watch]` row
  for that region at all.
- **What the second region is** (**derived, not shown**): 127 copies with a card side were made
  in it in run 8, 304.2 MiB together (50 MiB, 25 MiB, 4 MiB among them); the card-UA census
  table of run 8 has 10 ways with 128 buffers whose creation was handed its memory
  (`title+0x131a2ab` from `title+0x24740d5`, initialiser with memory, flags without the "owns its
  memory" bit); `title+0x2473e20` (**read**) sums its descriptors' sizes, takes one block, maps
  64 KiB pages into it and creates each resource over memory it hands in, through
  `title+0x131a270`. The counts fit; the address of that block was not read. If so these are
  the tile stage's pages, and none of their creations reaches `title+0x6dce2`.
- **12.6's other statement is wrong too**: "a title buffer's copy has a card side when the copy
  is 64 KiB or more". With the set's `VICTORY_CARD_BUFFERS_MIN_KB=64` every title buffer's copy
  has one (**read**, `shadow.rs` where a buffer's copy is made: the size asked of `card_for` is
  the copy's own rounding, and the comment says 64 is every title buffer; **measured**, run 8:
  421 copies with a card side made in the heap, 322 of them below 64 KiB). So "no title buffer
  below 64 KiB in the heap is refreshed any more" does not follow, and the account's kind
  `card-copy` says nothing of a copy's size.

### 13.2 The pool's refusals since the start, and why they cannot name the 65.9 (item 1)

**Measured** (run 8, the pool's line at 10:49:49, a second after the close request; the line at
the process's end, 10:50:32, in brackets):

| | buffers | KB |
|---|---|---|
| made in the pool | 8,930 [9,049] | 104,855 [112,945] |
| asked of the heap's allocator without unordered access | 8,930 | 104,855 |
| refused: unordered access with `VICTORY_CARD_UA` off | 495 [497] | 203,007 [203,007] |
| refused: the title's other allocator (pool 0) | 7,961 [8,432] | 18,124 [18,127] |
| refused: size, pool full, creation not told, a row, a locked way, too few ended | 0 | 0 |

Run 8c's last line: made 8,978 (112,334 KB), other allocator 9,083 (18,132 KB), unordered access
off 497 (203,007 KB). The pool was 1,024 MiB (`pool_kb=1048576`), 63 MiB of it in use at the
close.

- **The pool's own rule refused nothing.** Every buffer without unordered access that asked the
  heap's allocator was made in the pool (8,930 of 8,930). So no buffer of the class "never
  card-written, small enough" is a buffer the own heap's rule turned away.
- **What the class can then be** (**derived**): (a) a buffer **with** unordered access, refused
  for `VICTORY_CARD_UA` being off, on whose copy no shader's write was declared: the census's
  class is the copy's fact (`Shadow::written`), not the usage word, so such a buffer is "never
  card-written" as long as only the title's processor writes it; (b) a buffer whose creation
  never asked at `title+0x6dce2` because it was handed its memory; in the second region if 13.1's
  derivation holds, in the heap if the title hands heap memory to a creation anywhere.
- **For (a)** (**derived**): the heap's copies with a card side made in run 8 hold 197.2 MiB
  (421 copies); the refusals for unordered access hold 203,007 KB, which is 198.2 MiB. Within
  1 MiB the heap's buffer copies **are** the unordered-access buffers. By size, the 421: 322
  below 64 KiB, 46 of 64 to 256 KiB, 19 of 256 KiB to 1 MiB, 22 of 1 to 4 MiB, 10 of 4 to 16 MiB,
  2 above (24,495 and 46,080 KiB). The census's small class copies 258.7 KB a frame in run 8, so
  some of it is rewritten by the title's processor every frame: the ways the title locks
  (card-UA census table of run 8: for the heap's allocator 3 ways with 31 buffers locked and
  never read, 1 way with 3 buffers locked and read).
- **Run 8's lines cannot name the makers.** No line carries a buffer or a way at a refresh; a
  refusal carried no maker and no address; the census does not say the region. So the 65.9
  cannot be divided by maker, by size or by reason from the logs on disk, and not even between
  the two regions. **Built for that: 13.3.**

### 13.3 Built: the census by region and the table by maker (`ownheap/named.rs`)

Diagnostics builds, with `VICTORY_OWN_HEAP=1`; `VICTORY_OWN_HEAP_NAMED=0` leaves it out. The
census line of 12.6 is unchanged (the coordinator's reader of it keeps working).

- **By region, every second**, beside the census line: `own heap, what the pool did NOT take BY
  REGION: ...`, the census's five classes (refreshes, KB asked, KB copied, a frame) for each
  region apart, named as the account names it (`x948a00000-gfx-wc`). Up to four regions; more
  share the last cell, then named "other regions".
- **By maker, since the world began**: every such refresh is booked to region, class, the size
  class of the buffer object over the refresh's first byte, and that object's way of making
  (`port_classes`: where its creation returns to and that code's caller, usage word, memory
  flags, initialiser, the object's table). A row keeps refreshes, bytes asked, bytes copied,
  the first six objects seen (start as the card reads it, length) and of the way so far the
  buffers made, the buffers the title locked and the processor reads seen.
- **How the object came by its memory**, from the way's own words (**read**,
  `port_classes.rs` `way_so_far`: the creation sets bit 2 of the memory flags right after its
  allocation at `title+0x6dce2`): bit 2 set, it asked there and the pool was asked; bit 2 clear
  with memory in the initialiser, it was handed memory and the pool was never asked; bit 2 clear
  without, not its own memory and none seen handed in. This is the coordinator's "no matching
  refusal": a row whose memory was handed in.
- **The pool's refusals since the start by maker, reason and size class** (buffers, KB): the
  allocation tells whose creation asks (`cardua::allocating`), the refusal tells the reason
  (`cardua::refuse`); booked to the maker as the creation's end will key it.
- **Written** with the port line at the close request and at the run's end: a sum a line by
  region and class (`own heap, by maker, sum:`), then a row a line (`own heap, by maker, row:
  region= class= size= maker= memory= refreshes= a_frame= kb_asked_a_frame= kb_copied_a_frame=
  buffers=[..] way_made= way_locked= way_reads_seen= refused_since_start=`), the class "never
  card-written, small enough" first, at most 256; then the refusals (`own heap, by maker,
  refused: reason= size= maker= buffers= kb=`), the most bytes first, at most 256. Both tables
  hold at most 1,024 rows; what comes for a new key after that is summed and said.
- **Its limits**: a refresh is booked whole to the object over its first byte; a copy over
  several objects counts for the first. Size classes: below 4 KiB, 4 to 64 KiB, 64 KiB to 1 MiB,
  1 to 16 MiB, above 16 MiB. Cost per refresh after the world: one read lock of the buffer table
  and one mutex (about 620 a frame in run 8); a timing run sets `VICTORY_OWN_HEAP_NAMED=0`.

### 13.4 Reason by reason: what takes it, or why the pool cannot hold it (item 2)

No rule of the pool's is changed in this revision: the own heap's rule refused nothing (13.2),
and the lift of the unordered-access buffers is built on `fast/cardua2`
(`VICTORY_CARD_UA_HEAP`), on this pool. Building it a second time here would be two rules for one
decision.

| reason (run 8, since the start) | what takes it | what stays |
|---|---|---|
| unordered access with `VICTORY_CARD_UA` off: 495 buffers, 203,007 KB | `VICTORY_CARD_UA=1`: the ways its maker table lists (270 of run 8's census), each buffer up to 1,024 KiB (`VICTORY_CARD_UA_MOST`); `VICTORY_CARD_UA_HEAP=1` (`fast/cardua2`): every other one the title asks its write-combined heap for, a locked way, a read-back or dynamic row, up to `VICTORY_OWN_HEAP_MOST` | with `VICTORY_CARD_UA=1` alone: every buffer above 1,024 KiB (34 of the 421 copies are of 1 MiB or more; by their classes' lower bounds they hold at least 131 of the 197.2 MiB), and the later buffers of the ways the title locks |
| size above the pool's biggest, 16 MiB (**derived**: the two copies of 24,495 and 46,080 KiB; they sit in the refusals for unordered access today) | a setting, no code: `VICTORY_OWN_HEAP_MOST=65536`. The pool is one buffer with unordered access and nothing in it depends on a buffer's size but that limit (**read**); 1,024 MiB with 63 in use. They are refreshed 0.04 times a frame (the class above 16 MiB), so they keep no submission asking | nothing, if the setting is given |
| the title's other allocator: 7,961 buffers, 18,124 KB | not this pool: that memory is pool 0's, which the title reads cached (10); another agent's | all of it |
| memory handed to the creation (never asks) | the pool cannot: the object is put over memory the title already holds, here pages it mapped into one block (`title+0x2473e20`). What would: that block ours at **its** allocation (the tile stage), not the buffer's | all of it; in the second region if 13.1 holds |
| pool full, creation not told | 0 in runs 8 and 8c | counted by maker from now on |

**The aim** ("with `VICTORY_CARD_UA=1` on, no refresh by the processor of a copy in the heap is
left that belongs to a buffer object") **is not reached by `VICTORY_CARD_UA=1` alone**
(**derived**): its rule refuses a buffer above 1,024 KiB whatever its way, and the later
buffers of a locked way. It needs `VICTORY_CARD_UA_HEAP=1` (or `VICTORY_CARD_UA_MOST` raised for
the first part) and `VICTORY_OWN_HEAP_MOST=65536` for the two big ones. Whether a heap buffer
with handed-in memory exists at all, the table by maker says in its first run.

### 13.5 What is left in the heap that is no buffer object's (item 3)

From the same lines, a frame:

- **Windows over write-combined memory: 0.00 refreshes**, card-written or not, in runs 7c and 8
  (**measured**, the census, both regions); the account's heap rows have no `window` and no
  `title-buffer` kind, only `card-copy`. No window of 64 KiB or more over the heap is refreshed.
- **The heap's askings of the write watch: 124.84 kernel askings, 292.93 MB walked** (**measured**,
  my reading of run 8's `[watch]` row `x948a00000-gfx-wc.none.other`; the account books every
  asking over the heap there, a submission's one asking serves all its refreshes). The census
  agent's table divides them by caller (`heapbufs.md` 12.1 on `fast/heapbufs`, their measurement
  over 3,573 frames): submissions 117.7, the by-address reader of the structure memory
  (`memory.rs`) 3.77, textures 1.24, landings 1.78; together 124.5.
- **The structure memory** (12.8): my lines show nothing of it. It is no copy `Host::update`
  refreshes (no window is), so the census cannot count it; its askings are `memory.rs`'s 3.77.
- **The texture taker's memory** (`title+0x5b67c80`, 12.8): the same, 1.24 askings a frame by
  the texture path; the own heap's lines count texture reads of the **pool** only (0).
- **Pool 0**: the census covers write-combined memory only. What my lines show of it: 7,961
  buffers (18,124 KB) without unordered access asked of the title's other allocator and left to
  it (the pool's line); the account's `x900000000-gfx-coherent` refresh rows are 54.81 a frame,
  4.24 MB asked, 328.45 KB copied in run 8 (**measured**, my reading).
- **So of the heap's 124.8 askings a frame, 5.0 are no buffer object's** (structure memory and
  textures); the other 119.5 are submissions' and landings', which go with the buffers.

### 13.6 The pool, the check and the lag histogram with `fast/cardua2`'s buffers in it

That branch (`uaheap.rs`, **read** at `2fabf55a6`) puts every unordered-access buffer the title
asks its write-combined heap for, up to `VICTORY_OWN_HEAP_MOST`, into this pool
(`Rule::Heap`), also of ways the title locks and reads. Read against the pool and the check:

- **The pool holds them** (**read**): one buffer with unordered access over all of it, in the
  common state, as the owned buffer `B` is; a buffer's size matters nowhere but in the limit; a
  free goes back after the submissions sent before it have run, whatever the rule. Room
  (**measured**, run 8): 1,024 MiB, 63 in use; the unordered buffers add at most 198 MiB.
  Not measured: `Pool::take` walks the free ranges first-fit under one lock, which was never
  timed with more than the written buffers in it.
- **The lag histogram is the figure their order rests on** (**derived** from that branch's
  reading of the title's frame end and read-back ring): the title reads a ring slot two frames
  or more after it gave it to the card, and its rotating sets are of two or three. Both hold
  while no submission runs with the title two or more frames further on: the histogram's third
  and fourth columns at 0. Runs 8 to 8c: 0 (the coordinator's reading; the line I read in run 8,
  10:49:49: 414 / 61 / 0 / 0).
- **What the check did wrong for them, fixed here**: at levels 2 and up it compared the first
  bytes of a range a list reads in place at the submission and after its run, and called a
  difference a write of the title's that no fence ordered. A buffer shaders write changes in
  between by the card's own doing: every such compare could differ with nothing wrong. Now a
  pool buffer that is not of the "only the processor writes" rule is marked at its making
  (`cardua::only_processor_writes`), never compared, and counted as left out. (Runs so far used
  level 1, which compares nothing.)
- **Locks**: the check treats every lock as a write to come. For these buffers the title also
  locks to **read** (the read-back lock, record kind 1 by that branch's reading). Their locks
  are now counted apart on a line of their own, by kind (read-back, rotating, other) and by
  where they stand (in the window, behind it, of a buffer no list used yet); they stay in
  `heap_window_locks` too.
- **What the check would show if they do not hold**: (1) a submission run with the title two or
  more frames further on: the histogram's third or fourth column above 0; then a ring slot can
  be read before the card wrote it and a rotating buffer rewritten before the card read it;
  (2) `heap_window_reuses` above 0: a room handed out again while a submission that uses the old
  buffer has not run; (3) on the new line, read-back locks **in the window** with the histogram
  not clean; (4) the pool's line: `pool full` or `creation not told` refusals, `stray_frees`.
- **What it cannot show**: bytes. One memory holds what the title reads and what the card
  wrote; no line compares them (that branch's `=check` form does, on the old path, before the
  buffers are placed). And a lock in the window is not by itself a fault: see 13.8.

### 13.7 What the next run's lines must show

With `VICTORY_OWN_HEAP=1`, `VICTORY_OWN_HEAP_CHECK=1`, `VICTORY_CARD_UA=1` and
`VICTORY_CARD_UA_HEAP=check` (the coordinator's set), a build with this branch in it:

- **The line by region**: the heap's cells apart from the second region's. This alone says how
  much of "card-written 561, small 65.9" was ever the heap's.
- **If `VICTORY_CARD_UA=1` took its class**: in `x948a00000-gfx-wc`, "card-written" falls to
  what its rule refuses (above 1,024 KiB, later buffers of locked ways); the pool's
  `refused_since_start` has no "unordered access with VICTORY_CARD_UA off" and shows "size",
  "the title locked one made this way", and the heap form's check in its place for what that
  form would take.
- **The table at the close request names the rest**: every row of `x948a00000-gfx-wc` with its
  maker, size class, how it came by its memory and its maker's refusals. The class "never
  card-written, small enough" is gone when the heap has **no row of that class**; with
  `VICTORY_CARD_UA_HEAP` only in its check form I expect rows left, each with a refusal beside
  it ("the title locked one made this way", "size", or the heap form's check). A row with
  `memory="memory handed to the creation..."` in the heap is a buffer no allocation hook can
  take.
- **The class is gone for good** in the run after, with `VICTORY_CARD_UA_HEAP=1` and
  `VICTORY_OWN_HEAP_MOST=65536`: the heap's cells on the line by region all 0.0 through the
  film; the table's sums for the heap absent or 0; the account's `x948a00000-gfx-wc` refresh rows
  0; `refused_since_start` showing only the title's other allocator.
- **The check**: histogram third and fourth columns 0; `heap_window_reuses` 0; the new line
  `own heap check, pool buffers shaders may write` present once `VICTORY_CARD_UA=1` places any,
  its read-back locks in the window 0 or explained by 13.8; the pool's `touches_locks` is no
  longer "must be 0" for buffers `VICTORY_CARD_UA`'s write-combined rule placed at load and the
  title then locks (that branch's notes say the same).

### 13.8 `heap_window_locks` is not 0 in runs 8 and 8c, and what it means

**Measured** (the port line at the close request): `heap_window_locks` 1,070 since the world in
run 8 (3,588 frames: 0.30 a frame) and 1,131 in run 8c (3,662 frames); `heap_window_reuses`,
`heap_compared`, `heap_differing` 0 in both. The check's line of run 8 at 10:49:49: locks in the
window 0.23 rotating and 0.00 plain a frame, behind it 46.8 and 0.0, of buffers never read 5.0
and 0.0. The check's first 32 warning lines of run 8 (10:46:33 to 10:46:45): every one a
rotating lock of a **whole** buffer (`len=2621440`, the buffer's own 0x280000 bytes) of one set
of three (`0x1e9b8602600`, `0x1e9b8882600`, `0x1e9b8b02600`, made at `title+0xad0b5c` from
`title+0x226c5e9`, usage 0x8, class dynamic), the newest reader 1 or 2 submissions ahead of the
card in 28 of the 32, 3 in two, 4 and 6 in one each.

- **Derived, not shown**: these are locks of the frame's buffer of the set again after the
  frame already drew from it. The submissions number 2,892 over those 12.7 s and the film runs
  at 18.3 frames a second (3,588 frames in 196.5 s), so a frame has about 12 submissions: a
  reader 1 to 6 submissions ahead of the card is of the frame the lock is in. The title then
  writes bytes the earlier draws do not read, as it must on the console, whose card reads the
  same live memory at a time the title does not know either.
- **The lock record does not say which bytes**: it names the whole buffer. So the check cannot
  tell this from a write over bytes a submission in the air reads, by stamps of any kind, and
  `heap_window_locks` cannot be held to 0. The same will hold for a read-back ring kept in one
  buffer.
- **What decides it is the byte compare**, which no run has made: `VICTORY_OWN_HEAP_CHECK` at 2
  or more (12.9 proposed 8 to 16; no timing run). These buffers are the processor's only, so
  they are compared: `heap_compared` above 0 with `heap_differing` 0 over the film says the
  locks in the window write other bytes than the draws in the air read.
- The coordinator's "the check 0" for runs 8 to 8c is right of the reuses; the compares were
  off (level 1), and this figure is not 0.

### 13.9 The revision as built and tested

- **Branch**: `fast/ownheap`, `fast/combined8` merged at `5c59adcaf` (`abe98c5e4`), the code in
  `009c59e84`. Files: `ownheap/named.rs` (new), `ownheap.rs`, `ownheap/check.rs`, `cardua.rs`
  (two calls and one accessor; no rule changed), `port_classes.rs` (`made_at_processor`),
  `portline.rs` (`world_frames`, the two calls).
- **Run through the queue on `009c59e84`** (outputs in the session's scratch folder, not kept):
  - `test --locked -p victory-gpu`: 831 passed, 1 failed, 50 ignored. The failure is
    `list::tests::pooled_lists_are_reopened_handed_out_and_freed_when_idle` (`list.rs:3252`: the
    list handed out is not the one the test put into the pool), a test of the host-list pool,
    which shares one pool with the tests beside it; in no file this stage changed. **Alone once:
    passed** (1 passed, 881 filtered out, the same tree).
  - `build --locked --profile diag -p victory --features diagnostics --bins`: finished.
  - Not run, by the coordinator's word for this morning's queue: the loader's, the kernel
    layer's and `xtask`'s tests, the diagnostics check of the tests, the reader's `go test`.
    This revision touches no file of theirs.
- **New tests, all run and passed**: five of the tables (`ownheap/named.rs`: size classes, how
  a buffer came by its memory, the booking by key and the full table, the refusals, the maker's
  text) and two of the check (a buffer shaders may write keeps its mark until its room is taken
  again; the lock kinds' cells).
- **With `fast/cardua2`** (`2fabf55a6`): the two branches merge without a textual conflict
  (`git merge-tree`, nothing written). **The merged tree was not compiled or tested by me.** One
  thing changes in the merge: with `VICTORY_CARD_UA_HEAP=check` that branch replaces `cardua`'s
  own reason by "the heap form's check" for every buffer its form would take, so the table's
  refusals show that name for them; the maker, the size class and the way's locks beside it
  still say which reason it was.
- **Not run: the title.** No line of 13.3 has been written by a title process; the seams (the
  allocation's thread-local, the port line's close request, the region of a refresh) are read,
  not exercised. `VICTORY_OWN_HEAP_NAMED` is a new switch name; `xtask`'s switch test was not
  run on it.

### 13.10 Concerns about the code read on the way

1. **Mine: the census's wording and 12.6** said "the heap" where the code counts every
   write-combined region (13.1). Sure. The line's text is unchanged for its reader; the line by
   region is the cure.
2. **Mine: the census's class names the copy's fact, not the buffer's kind**
   (`ownheap.rs` `left_class`: `Shadow::written`). A buffer with unordered access that only the
   title's processor writes is "never card-written". Sure; the table by maker carries the usage
   word.
3. **Mine: the check's stamp is a buffer's and every lock counts as a write** (`check.rs`
   `locked`): `heap_window_locks` cannot be 0 for a set locked again in its own frame (13.8).
   Sure of the figure; the reading of it is derived.
4. **Mine: the byte compare took a card's write for the title's** for a pool buffer shaders
   write (levels 2 and up). Fixed here; no run had used those levels.
5. **`cardua.rs:593`**: the pool's start line names `VICTORY_CARD_UA` and its two limits also
   when the own heap's switch made the pool. Sure; misleading in a log, harmless.
6. **`cardua.rs` `locked`**: "no more buffers of its way go to the pool" is said for any locked
   pool buffer outside the written set; with the write-combined rule a way's load-time buffers
   are all made before its first lock (`fast/cardua2`'s notes say the same). Sure.
7. **`cardua.rs` `decide`**: `way.write_combined` is false for a way's first buffer although the
   creation's allocator argument already says the write-combined heap, so the first buffer of
   every unlisted way is refused as "too few of its way ended yet". Sure by reading; the size
   of it is what the table by maker will show.
8. **`cardua.rs` `Pool::take`**: first-fit over all free ranges under one lock, at every
   creation that is taken. Not timed with thousands of buffers and many frees. Low.
9. **The pool is one buffer in the common state** (`cardua.rs:625-638`, as `inplace.rs:265-271`
   for the owned buffer): a list that writes one pool buffer through unordered access and reads
   another uses one host resource both ways. That is how the owned buffer already runs; I have
   not read what the debug layer says of it. Not verified.
10. **`shadow.rs` `account_kind`**: every copy with a card side is booked `card-copy`; with this
    set that is every title buffer's copy, so the account's kind says nothing of size or of what
    the copy is (13.1). Sure.
11. **`list.rs:3252`**: the list-pool test fails when another test takes the list it put in
    (once in this suite, passes alone). Another stage's; medium (seen once).
12. **`frame.rs`**: the frame the lag histogram counts is the layer's clock tick handed to the
    title as its token, not the title's own frame counter the rotating lock reads
    (`title+0xabce29c` by `fast/cardua2`'s reading). The histogram's "frames further on" is in
    our ticks. Medium: whether the two advance together was not read by either of us.
