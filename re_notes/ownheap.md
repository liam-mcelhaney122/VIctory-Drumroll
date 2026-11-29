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
