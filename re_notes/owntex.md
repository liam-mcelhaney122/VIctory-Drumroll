# Textures owned from creation, filled by announced writes only (`fast/owntex`, 2026-11-28 night)

Branch `fast/owntex` from `fast/combined` `fc9d37d71`, `fast/portline` `881415349` merged. Stage B's
texture part (plan.md section P, condition B): no write watch asked for a texture, no tile view
guarded for one, no fingerprint, no look again. Marks: **read** (image or code, with the place),
**measured** (a named file), **derived** (from what), **assumed**. Sources: the notes named in each
row (`writers-resources.md`, `writers-open.md`, `classes.md`, `tiles.md`, `ownres.md`,
`texwait.md`, `mirrorlist.md` on `fast/mirrorlist`), the Ghidra export's `+0x193de10`
(`text_0003.c`, read again here: it agrees with `classes.md` 3.2), and this branch's code.

## 1. The title's side

### 1.1 Where a texture is made, and what tells its kind (read)

Every title texture object goes through `+0x193de10(object, initialiser)` (callers `+0x325090`
loaded placement, return `+0x325146`; `+0x34beb0` the general factory, return `+0x34c001`, reached
from 93 sites through `+0x5204e60`; `+0x131a270` the transient placer, return `+0x131a28d`). The
usage word is at `object+0xe`, memory flags at `+0x10`, index at `+0x12`, memory at `+0x18`,
resource at `+0x20`. Its branches, in its own order:

| branch (read in the export) | what it makes | kind |
|---|---|---|
| initialiser's fifth word set | `[+0x20]` = the initialiser's resource (an existing resource given) | alias of a resource |
| usage `0x100` or bit 9, flags bits 3-4 = 1 or 2 | device slot `0x3f8`: the back buffers and similar committed textures | card-written |
| description flag `[+0x44] & 0x10` | device slot `0x428`, layout 6, **placed at the title memory `[+0x18]`** (the initialiser's memory if none) | a device texture over title memory |
| usage bit `0x8`, no index, flags bits 3-4 clear, initialiser given | **no device resource**: memory `[+0x18]` = the initialiser's memory (brought), or `+0x2474690` (the "Game Physical" pool and its sibling) filled by `+0x16f7100(memory, bytes, description)`; `[+0x20]` = 0 | sampled-only, in title memory |
| everything else | device resource (render targets, depth, unordered access, indexed textures) | card-written or lock-written |

So the kind is known at creation by the usage word, flags and initialiser. Sampled-only textures
never reach our device: the layer first sees them when the title writes a view record of them into a
heap slot (`texwait.md` 1-2: "placed" textures).

### 1.2 The classes, who writes their bytes, through which address, and when they are final

| class (`writers-resources.md` 2) | made | memory | who writes the bytes, through which address | final when (the title's word) | announced to the layer today by |
|---|---|---|---|---|---|
| R2 loaded textures (`#td`, drawables) | `+0x325090` > `+0x193de10` | a physical chunk of the tiled heap (processor `0x100000000`, card `0x500000000`, 16 GiB each, measured `tiles.md`) | our DirectStorage, into the chunk's pages (page list) or its address; no processor writer read (`writers-resources.md` 3.2, measured `classes-ab2` for buffers) | `+0x50f75c0(map)` in the place routine (31 calls) | DirectStorage's page notice at every address showing the page (`xmem.rs` `pages_written` > `title_memory_filled`, on by default), the file read's `kernel_writing` / `title_memory_written` for addresses; `ownres` `done` (hook, `VICTORY_OWN_RESOURCES`) |
| R3 streamed tiles | no object; pages by `+0xf2c470` (from `+0xe88f0`) | tiled-heap pages, mapped twice in one call: Scatter at the processor base, `CopyPageMappingsBatchX` at the card base (`tiles.md`) | our DirectStorage only (`writers-resources.md` 2, R3) | `+0x4f65910(id, 0)` at the batch's completion (`+0xe8960` / `+0x4f65820`) | page notice as R2; remaps by `title_memory_remapped` / `_unmapping` (`xmem.rs` 2641, 2786); `ownres` `pages` (hook) |
| mip-streaming manager's textures | `+0x122ce0` (from `+0x4fd22d0`) > `+0x5204d60` / `+0x34beb0`, memory brought from a slab (`+0x34bc70`) or buddy pages (`+0x43c4830`) | tiled heap | a read request through `+0x1941b0` (slot `0x228` of the streaming queue: our DirectStorage, destination an address) | the request's completion (whether through `+0x4f65910`: not read, `writers-open.md` 3.3) | the file read's notices as R2 |
| R11 factory textures with bytes | `+0x34c001` with `[init]` set | `+0x2474690` (the general allocator; the pool at `0x948a00000` is its third pool, `fast/ownheap`) | `+0x16f7100` at creation (a processor copy, inside `+0x193de10`) | at creation (the exit `+0x193e2ea`) | nothing after creation (none needed if nothing writes again) |
| "registry twins" (`+0x3a16e3b`, `+0x34c001` under `+0x1850a4f`) | hash-keyed registries `[image+0x9165a50..]`, format byte `0x3d`, usage `0x108` | memory the registry entry owns (`+0xf83c30(entry+0x28)`) | **not read** (the movie routine's neighbourhood: assumed video or script textures) | **not read** | nothing |
| R12 factory textures made empty | `+0x34c001` without initialiser | a device resource always (read: the no-resource path needs one) | the card (targets), or the processor through the lock's texture path (`+0x5121690`, tag `0x980`, `Map` of a subresource) | the unlock | the lock hook (`port_locks`) sees the record; not as a texture announcement |
| R13 dictionary textures given a resource later | `+0x56f7fc0` from `+0x25e4b00` | the texture's own memory, a device texture placed over it | as R2 (it exists) | n/a | as R2 |
| R14 video planes | the movie's open `+0x442ea70` | a device resource the lock maps once (`+0x442f760`) | `Bink2Scarlett.dll` every frame, **with no lock**, through the pointers registered once | `+0x532f140(movie)` (the planes' `clwb`) | `ownres` `video` counts it only (planes stay hashed) |
| R9 transient render-graph textures | `+0x131a270` > `+0x193de10` | 64 KiB pool pages mapped at the entry's address (`+0x2474660`) | the card only (measured 0 processor bytes, `creators.md` 5) | n/a | n/a (card-only) |

### 1.3 How the same pages come to be seen at a second address (read, derived)

- **Every tiled-heap page is mapped at two addresses by one call of `+0xf2c470`**: the processor
  base `[image+0x9e1dac0]` (Scatter) and the card base `[image+0x9e1dad0]`
  (`CopyPageMappingsBatchX`), the two 16 GiB reservations; the title's translation
  `card = cpu - [+0x9e1dac0] + [+0x9e1dad0]` (`writers-resources.md` 1). A texture's view names the
  card address; DirectStorage writes the physical page through a third view of our own. So a
  texture of R2, R3 or the mip manager **always** lies on pages shown elsewhere (derived). That is
  why 197 of 200 logged changes in topmip-2 were on such memory (`texwait.md` 8): the old guard and
  the watch are per address, and none of these writes is made at the card address.
- `0x9b6000000` (3,977 MB) and `0xac2420000` (1,795 MB) are placeholder regions whose views show
  pages of other regions (`mirrorlist.md` 0 and G1b: 13.9 blocks a frame made read-only there
  "because another view of the page is"). Which title objects they serve: **not read**.
- The registry twins and video planes are written by code that keeps a pointer registered once
  (Bink) or unread; whether that pointer is the texture's own address or a second view: **not
  read** (the old code's comment, `texture.rs` `hot_textures`, says a video's ring of three was
  written "through another view of its pages": that agent's reading of a run, not checked here).

**What is announced already, read in this branch's code:** DirectStorage's page writes reach the
GPU side at every title address showing the page (`xmem.rs` `shown_at`, from the runtime's own
table of views, which takes the card side's aliases too: `map_alias` > `apply`). With the default
`VICTORY_STREAM_NOTICE` they go to `watch::filled`, which calls
`descriptor::host::remapped`: the texture slots there become due. With `VICTORY_STREAM_NOTICE=0`
they go to `title_memory_written(.., true)`, which makes an uploaded slot due **only with
`VICTORY_PAGE_WRITES` bit 2**, off by default (`descriptor/host.rs` `texture_slots_page_written`).
So the texwait notes' statement "the runtime's notice of a DirectStorage write makes a slot due"
holds for the default setting through `filled`, not through `title_memory_written`.

### 1.4 Does the title's processor code read texture bytes back? (not settled)

No reader of texels is read in the image. The lock's read-mode callers (`writers-open.md` 2.1:
`+0x524dab0` and others) read back buffers of rotating sets, not textures, as far as read. R13
builds a device texture over a dictionary texture's memory (the card reads it, not the processor).
The read census (`VICTORY_READ_SITES`, `fast/combined`) can answer it for a region in one run; it
was pointed at the pool (`0x948a00000+0x4fd00000`) in run 5's set, not at the tiled heap. Until a
census says otherwise, title memory keeps every texture's bytes (it is the landing place of
DirectStorage, and R13 and the "texture streamed into the place of another" read the same memory).

## 2. The port's form

Every texture is a host resource of ours from creation, classed there (1.1), and its bytes come up
only at announced moments. Per class:

| class | announced by | form | unannounced |
|---|---|---|---|
| R9, R12 targets, depth, unordered access, back buffers | n/a | card resource, never uploaded from title memory (`texture::title_written` already says so for device textures with those flags) | the R12 lock path (processor writes through `Map`): the lock hook's unlock |
| R2 loaded | DirectStorage's page or address notice (bytes there), `+0x50f75c0` | upload once per announcement, at the next use | none read |
| R3 tiles, mip manager | page notice, remaps (`Scatter`, `CopyPageMappingsBatchX`, unmaps), `+0x4f65910(id, 0)` | as R2 | none read |
| R11 | creation | uploaded once at its first use | a later writer, if any (none read) |
| R13 | as R2 | as R2 | |
| R14 video | `+0x532f140` (hook exists in `ownres`, counts only) | the planes of `[movie+0x6c]` announced at the hook | today: everything (the hook does not announce yet) |
| registry twins | **nothing read** | stays on the old path until their filler is named | their filler |

**Second addresses.** The announcements are by address, and the runtime gives each one at every
address showing the page (`shown_at`), so a second address needs no patch of the title for writes
made by our side (DirectStorage, file reads, remaps). It does for a processor writer of the title
that writes through an address other than the texture's view: only a hook at that writer (or a
patch at its "final" word, as for video) announces it. The check mode below names any such writer.

**The proof (check mode).** One texture in N (by address) of those the switch takes keeps the old
path (watch, guards, hash); every upload the old path makes because the bytes changed is compared
with the announcements: was the texture's memory announced since its last upload? If not, the
change is **unannounced**, counted and logged with the texture's address, size, region, whether
another address shows its pages, and the last guard-fault instruction of its blocks (the writer, if
it wrote at this address). The same comparison runs, in check mode, for every texture the switch
does not take (they are on the old path anyway): so one run says which other classes could be
taken. The texture pass's looks after upload (`draw.rs` `RECHECK_FRAMES`) end at once for taken
slots except the sampled ones, whose looks continue and are compared the same way.

**Counters that must read zero for textures in the proof run:** texture askings of the write watch,
texture guards (blocks made read-only by a texture's refresh), bytes hashed for textures, looks made
after upload, and unannounced changes found by the sample. The port line gets the figures (3.3).

**Direct landing.** DirectStorage writes each request into title memory itself, inflating and
unpacking BCPack (`dstorage.rs` `into_destination`), then the texture is detiled from title memory
into a staging buffer. To land the bytes in the card resource without title memory needs (a) a map
from physical page to texture and subresource (the layer has page-to-address, `shown_at`, and
address-to-texture, `Spans::slots_in`; not page-to-subresource), (b) detiling of a page alone (a
64 KiB page of a tiled mip is a set of whole tiles for the usual 64 KiB swizzle: assumed, not
checked against `victory_formats::texture`), and (c) title memory not needed afterwards (1.4: not
settled). So it is a later stage; this one keeps title memory as the landing place.


## 3. The first stage, built (`crates/victory-gpu/src/owntex.rs`, commit `698ce993e` and after)

**`VICTORY_OWN_TEXTURES`** (read once; off by default; `1`/`on`, `check`).
**`VICTORY_OWN_TEXTURES_SAMPLE`** (`check` only; 16 unless given; 0 = no sample).
Needs `VICTORY_OWN_RESOURCES` set (`census` or `1`): the tiled heap's bounds come from the title's
own words read by `crate::ownres` once its patches are in; without them no texture is taken (one
warning says so).

- **The announcements.** A table of the newest epoch per 64 KiB block of `[0x100000000,
  0xc00000000)` (5.6 MB, made at the first announcement with the switch on). Stamped by
  `watch::filled` (DirectStorage's page notice at every address showing the page, and the
  runtime's writes through its own views), `watch::kernel_writing` at the start of a file read and
  again when it ends (`KernelWrite`'s drop), `watch::title_memory_written` (both kinds),
  `title_memory_remapped`, `title_memory_unmapping` (which the tile table's changes call too:
  `xmem.rs` `note_pages`), and `ownres`'s `done` (`+0x50f75c0`, the map's physical chunks) and
  `pages(id, 0)` (`+0x4f65910`), each at both views of the tiled heap. With the switch on, a write
  told by `title_memory_written` also makes the texture slots there due (`descriptor::host::remapped`),
  as `filled` and `kernel_writing` already did; off, nothing of this runs (each call returns on
  the switch).
- **Taken textures** (`owntex::takes`): memory wholly in one view of the tiled heap, and in `check`
  not one of the sample. `Staging::refresh_timed` (`texture.rs`), after `ownres`'s branch (memory
  wholly in final units keeps that way), sends them to `refresh_announced`: the newest epoch over
  the memory is read first; equal to the one last detiled at, the texture is held (nothing
  asked, guarded, hashed); else the memory is read through the copy (`with_title`, unmapped pages
  as zeros, no hold on the runtime's mappings) and detiled, and the epoch kept. Nothing mapped at
  all and detiled before: kept as it is (the old path's "all zeros changes nothing"). The texture
  pass takes no fingerprint and makes no look after the upload of a taken slot
  (`draw.rs`, both places of `texture_slot_recheck`).
- **The old path, counted.** Every other refresh counts `tex_old_path`; its askings `tex_watch_asks`
  or `tex_guard_asks`; every digest of texture memory `tex_hashed_kib` (refreshes, `unchanged`,
  the fallbacks, `ownres`'s generation read, fingerprints); fingerprints and looks `tex_looks`.
- **`check`.** On the old path the epoch over the memory is read before the bytes; when a hash (or,
  for write-watched memory, a digest taken in `check` only) finds the bytes changed since the last
  read, `owntex::changed` compares: an epoch newer than the one at the last read counts
  `tex_changes_announced`, none counts `tex_unannounced` and logs (first 100) the address, size, the
  path that found it, whether it lies in the tiled heap, how many of its blocks other addresses
  show, whether the relay landed into it in the last 64 frames (`watch::landed_lately`), and the last
  instruction the guards' handler opened one of its blocks for (`owntex::faulted`, from the
  handler, in `check` only; `title+0x...` when in the image). The pass's looks do the same for
  sampled slots (`printed` at the fingerprint, `look_changed` at a changed look). The comparison is
  an approximation of what the switch would have done: an announcement after the last read counts
  as covering the change even if the write came after it (the switch reads at the next refresh
  after the announcement).
- **Port line figures** (`portline.rs`, condition B; reader rows in `tools/bench/portline/parse.go`;
  the reader's verdicts are unchanged: whether `tex_unannounced` joins B1 is the line's owner's
  call): `tex_announced`, `tex_announced_detiled`, `tex_announced_kib`, `tex_held`,
  `tex_old_path`, `tex_watch_asks`, `tex_guard_asks`, `tex_hashed_kib`, `tex_looks`,
  `tex_changes_announced`, `tex_unannounced`.

**What this stage takes to zero, and what it does not.** For textures wholly in the tiled heap:
their askings and guards (part of the line's `watch_asks`, `guard_blocks`), their hashing and their
looks. It does not take to zero: the line's `watch_asks` and `guard_blocks` (buffers, the coherent
region, the tile pages' own guards G1 of `mirrorlist.md`, which are guards of copies and windows,
not of textures), nor any texture outside the tiled heap (R11, the registry twins, video planes,
R12's lock path: `tex_old_path` stays above zero by design here). `check` is what says, by
region, whether the pool's textures can be taken next.

**Unit tests** (`owntex::tests`, pure parts): the switch's words; an announcement moves only the
blocks it covers and never lowers a stamp; memory outside the range is neither kept nor taken; the
tiled heap is either view wholly; the judgement; the sample's share and stability.

**Tests as run** (tips: this branch `1e8ab62a4` = `fast/combined` `098dba0ca` + `fast/portline`
`881415349` + the stage): `cargo_slot.py check --locked -p victory-gpu --lib` exit 0, no warning in
the files changed; `test --locked -p victory-gpu --profile diag --features diagnostics --lib` 874
passed, 0 failed, 50 ignored (the six `owntex::tests` among them); `test --locked -p victory-gpu
--lib` (plain profile) 749 passed, 2 failed: `list::tests::pooled_lists_are_reopened_handed_out_and_freed_when_idle`
and `watch::tests::a_block_just_written_rests`, each passed alone once afterwards (both named as
flaky under load before this branch); `test --locked -p victory-hle --lib` 196 passed (+1);
`go test ./...` in `tools/bench/portline` ok. Not built: the application binary. No title run.

## 4. The run proposed (not made)

On `tools/bench/combined/combined5-env.txt` (`fast/combined`), with a binary built from
`fast/owntex` (`cargo_slot.py build --release -p victory --features diagnostics --bins`), staged
into a settled folder with its own warmed cache:

- add `VICTORY_OWN_TEXTURES=check`, `VICTORY_OWN_TEXTURES_SAMPLE=16`;
- keep `VICTORY_OWN_RESOURCES=1` (the tiled heap's words), `VICTORY_TEXWAIT=1`, the full captures
  (they already hold 98-104, 155-160, 163-168, 172-182 s);
- take out `VICTORY_AB=8,VICTORY_BIND_SAME` and `VICTORY_BIND_SAME_CHECK` (an alternation beside a
  texture check mixes two causes of a changed picture), and the read census if the queue's time is
  short (otherwise point `VICTORY_READ_SITES` at the tiled heap's card view once to answer 1.4).

Read, in this order: the device (no removal); `tex_unannounced` and its log lines (each one's path,
region, writer, landing flag): zero in the tiled heap is the condition for `=1`, and the count
outside it says which class is next; `tex_held` against `tex_announced_detiled` (whether the 64 KiB
grain re-detiles too much); `tex_watch_asks`, `tex_guard_asks`, `tex_hashed_kib`, `tex_looks` against
run 5's texture lines; the texwait line (due, waiting, late); the pictures at 155-190 s whole and
full-size just after the cuts at about 100, 157, 165, 177 s against run 5 (textures that stay coarse
or black would be announcements that never came). If clean: one run with `=1` (no sample) for the
figures that must read zero.

## 5. Concerns about the existing code

1. *Sure (read).* `descriptor/host.rs` `remapped` and `page_written` keep at most 32,768 ranges and
   drop them all when more come with no texture pass to take them (counted only, `STALE[2]`,
   `PAGE_WRITES[1]`): an announcement can be lost, and the slots there are never due again. An
   announced design needs that not to drop (a block bit set, not a range list).
2. *Sure (read).* `kernel_writing` makes the slots due at the **start** of a file read (due one frame
   on); the end (`title_memory_written(.., false)`) made nothing due before this branch (switch on:
   it does now). A read that takes longer than a frame can be uploaded half-written; only the looks
   caught that.
3. *Sure (read).* `texture.rs` reads a partly mapped texture at most every 30 frames because "nothing
   tells us when pages arrive"; the runtime does tell (`title_memory_remapped`, `_unmapping`, the tile
   table through `note_pages`).
4. *Likely (read).* The relay's `watch::landing` is told before the bytes go in, and nothing tells a
   texture over that memory after; a texture sampled over memory a shader wrote is caught only by
   the watch or a hash (the check's log now says when a landing was near).
5. *Sure (read), notes.* `+0x2157654` is zlib `inflate` used for shader bytecode and a data stream
   (`writers-resources.md` 3.4), not a tile decompressor as `tiles.md`, `mirrorlist.md` G1 and this
   task's brief say. Its faults on tile pages were heap pages, not texels (derived there).
6. *Sure (read), notes.* `texwait.md` 8 counts "the runtime's notice of a DirectStorage write" among
   what makes a slot due; that holds through `filled` with `VICTORY_STREAM_NOTICE` on (default), not
   through `title_memory_written`, which needs `VICTORY_PAGE_WRITES` bit 2 (off).
7. *Minor (read).* `texture.rs`'s header says only textures read through tables are brought up to
   date (the pass for index-picked ones exists); the `hot_textures` comment's "written through
   another view" for video is an unverified reading of a run; `ownres`'s generation branch hashes at
   every generation only for its own diagnostics check.

## 6. Not verified

That the switch shows a whole picture; that no title processor code writes texels in the tiled heap
(read only as far as `writers-resources.md` reaches); that the tile table's pages are always named by
`shown_at` (read in code, not tested with the table on); whether the title reads texture bytes back
(1.4); the cost of `with_title` against the old in-place read for large textures; whether the 64 KiB
grain over-announces in practice.
