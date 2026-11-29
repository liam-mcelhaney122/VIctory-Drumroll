# Stage B's remainder after run 6: what the write watch and the guards are still for (`fast/heapbufs`, 2026-11-29)

Started from `fast/combined` `9854ad002` (contains `30b89527b`). Marks: **read** (code at that
commit, file:line; the title's image by offset), **measured** (run 6's log, named lines),
**derived** (from what), **assumed**. Nothing was built and nothing was run for this note: the
brief says to report first if the reading shows another route than the one it assumes, and it
does (section 0).

Measured means are over run 6's account lines from world 05:41:03 to the harness's close
05:44:18 (log lines 18,591-57,406 of `20261129-003930-combined6\run.log`, 188 one-second lines),
by a scratch awk script that averages every row's fields (not kept in the repository). Account
MB are MiB (`ownbuf/account.rs:349`).

## 0. The result: pool 0 is a small part of the remainder

| what was asked of the kernel, a frame | askings | MiB walked | where it comes from |
|---|---|---|---|
| `0x948a00000` Game Physical (the own heap's region) | 123.9 | 287.8 | host copies still kept there: card copies read through heap views (171 refreshes), tables (174), indirect arguments (35); 98 landings of class unknown (417 KB), 8.5 read-back (170 KB), 4.8 card-only (76 KB); 63 sends (437 KB) |
| `0x900000000` pool 0, Game Virtual | 18.5 | 26.3 | card copies read through heap views 43 (236 KB copied), tables 5, root views 1, windows 4.4; 6.3 read-back landings (192 KB, the 56 small buffers); 23.6 sends (67 KB) |
| `memory.rs`'s directory and arenas (account row `other`) | 6.7 | 267.8 | `Memory::bring_up` (portline.md 6) |
| refused askings (not walked; port line only) | about 7.6 | about 222 | derived: almost all touch `memory.rs`'s memory (below) |
| **port line `watch_asks` / `watch_kib_walked`** | **152.1** | **804** | |

- **Read**: the port line adds `WatchAsks` and `WatchKibWalked` before the call
  (`watch.rs:742-743`); a refused asking returns at `watch.rs:780-784`; the account books
  `kernel_asked` only after a successful one (`watch.rs:798`). The host's own line ("asking
  about title memory", e.g. log line 23,409: 148 askings over 582 MB, 9 refused) agrees with the
  account. So **804 MiB is about 582 MiB walked plus about 222 MiB of refused ranges**.
- **Derived**: `ours_kib_walked` (494 MiB) less the account's `other` row (268 MiB) is about
  226 MiB, the refused walk. The two misses named before the world (combined.md 11) place the
  directory at `0xb353c0000` (16 MiB) and an arena at `0xb363c0000`: the directory ends exactly
  where the arena begins. Two allocations side by side are joined by the 8 MiB gap rule
  (`watch.rs` `AHEAD_GAP`) into one range across two reservations, which the kernel refuses;
  `ask_run` then retries in halves (`watch.rs:1557-1574`). `VICTORY_MEMORY_ANNOUNCED=1` takes
  both away (portline.md 6).
- **The "310 MiB not ours"** of the brief is the heap's 288 plus pool 0's 26.
- **Every kernel asking is booked to copy kind `none.other`**: they are made outside a
  refresh's own context, i.e. by the submission's `ask_once` (`host.rs:6691`), a flush's
  `ask_ahead` (`host.rs:10331`, `10627`), `settle_stale` (`host.rs:6513`, `6523`) or
  `memory.rs`. The log cannot tell these apart (section 3).

**So the brief's premise does not hold as stated.** The buffers of kinds 2 and 3 in pool 0 are
12 % of the askings and 3 % of the walk; the largest remainder of the watch is still in the
Game Physical heap, from buffers `VICTORY_OWN_HEAP` does not take, and the second is our own
memory, which `VICTORY_MEMORY_ANNOUNCED=1` removes. Building the pool-0 form first would leave
(B) about where it is.

## 1. What the heap's remainder is

- **Read** (`cardua.rs:292-326`, `ownheap.md` 6-7): with `VICTORY_OWN_HEAP=1` every buffer
  without unordered access made at `title+0x6dce2` with allocator kind below 2 goes to the pool;
  run 6 refused none for size, full pool or a creation not told (**measured**, `cardua` lines,
  e.g. log line 50,048). What stays: buffers **with** unordered access (`VICTORY_CARD_UA`, unset
  in the combined set), textures, and the other takers (`title+0x248e070`, `+0x75440`,
  `+0x5b67c80`).
- **Derived**: the heap's 98 landings of class unknown a frame are shader writes, so buffers with
  unordered access; the 345 refreshes of card copies in the heap are of buffers that are not in
  the pool, so (by the rule) with unordered access or from the other takers. Textures ask the
  watch through their own path (`tex_watch_asks` 1.27 a frame), not through the submission's
  asking. **Not known from the log**: the split of the heap's 124 askings between unordered
  buffers and the other takers (section 3 names the line that tells it).
- **What already exists for it**: `VICTORY_CARD_UA` (`ownres.md` 18.1, 20.2). Its write-combined
  rule takes an unordered buffer in write-combined memory that no buffer of its way was locked,
  no row names read back or dynamic, up to 1,024 KiB. The heap is write-combined
  (`ownheap.md` 1). It is unset because its check run found the title locking one pool buffer
  0.67-0.93 times a frame (`ownres.md` 18, "Patch 1 misbehaved"), and the revision waits for a
  census (`VICTORY_CARD_UA_CENSUS=1`) and a check run with 0 touches (`ownres.md` 20.4). That
  run has not been made. `ownres.md` 18 also derived that the landers of its run were not in
  write-combined memory; run 6's rows put 98 a frame in the write-combined heap. The two
  disagree, and I have not settled which is right.

## 2. Pool 0 as read in the image (build 1.0.2.1)

- **The object's byte `+0x10`** is written by `title+0x320090(object, count, stride, kind, usage,
  memory flags, a, b)`: bits 0-1 the allocator kind, bits 3-4 the memory flags, bits 7-12 a
  six-bit field (**read**). `title+0x6dc20` reads both back for `title+0x2474690(memory flags,
  kind, bytes, 16)`; with an initialiser it copies the bytes in with the imported `memcpy`
  (`title+0x6dd0b`), which our `port_descriptors::copied` sees (**read**).
- **Who asks for kind 2 or 3** (**read**, call arguments in the decompiled export, a lower bound:
  calls whose arguments the decompiler shows as variables are not counted):
  - the two general creators `title+0xad0ad0` (usage as given) and `title+0x6ebaa0` (usage with
    `0x80` added) pass kind 0 or 1 at every call with a constant (276 + 13 with 1, 27 + 10
    with 0);
  - `title+0xb69420` (an in-place creation) passes 3 at two calls: `title+0xb69130` (stride 4,
    usage 1: vertex, memory flags 1) and `title+0x5836440` (0x20000 bytes, stride 1, usage 1,
    memory flags 1);
  - `title+0x2477fe0`, called only from `title+0x75480` (the ray-tracing acceleration-structure
    builder: it imports `GetRaytracingAccelerationStructurePrebuildInfo`), copies a template
    buffer's fields and **forces kind 2** (`(flags & 0xffe4) + 2`).
  - Run 6 counted 7,571-7,593 buffers without unordered access of "the title's other allocator"
    since the start (18,121 KB, about 2.4 KB each) and up to 28.8 asked in one second's frames
    (**measured**, `cardua` lines). Which of the makers above they come from is **not known**.
- **How the title writes them**: the console header gives a title `Map`/`Unmap`
  (`d3d12_xs.h` 17989, 17997), `WriteToSubresource` (18016) and the inline `D3DFlushCpuCache`
  (4390: `clflush` loops, no call anyone can see). The region is graphics-coherent
  (`0x22004`, mirrorlist 0), so the title needs no flush at all and its processor writes are
  plain stores. Beyond the initialiser's `memcpy`, **where** each of the makers above writes its
  buffer later (lock and unlock through our device, plain stores, a filler) is **not read yet**:
  that was the next step and is only worth taking if pool 0 is the next target (section 0).

## 3. What the log cannot tell, and the line that would

- **Which path of ours asked** the kernel (submission's asking, a flush's asking ahead, a
  settle, `memory.rs`, a texture refresh, a seal, a single refresh's `writes`), by region, with
  refused askings apart: a thread-local tag set by each caller and read in `kernel_walk`, booked
  into a small table printed with the port line (totals since the start and since the world).
  Small; not built (section 0). The proof switch of the brief's item 4 needs the same tag.
- **For whom a heap range is asked**: the buffer object behind each `Step::Refresh` range in
  `ask_once` (unordered or not, the maker's way, the allocator kind), per frame. Small with the
  tag above: `ask_once` already walks the shadows (`host.rs:6655-6686`).

## 4. The guards (measured, run 6)

| region (account `[guard]`) | blocks asked read-only | faults |
|---|---|---|
| `tiled-cpu` (tile pages, processor side) | 34.3 | 7.7 |
| `tiled-card` | 23.6 | 0 |
| `x9b6000000-gfx-cached` | 21.0 | 0 |
| `res-low` (the moved reservation's descriptor view heap) | 5.6 | 5.6 |
| all, account | 84.6 | 13.4 |
| all, port line (kept protections only) | 37.9 (+12.0 tabled) | 10.5 |

- **Read**: the account books every attempt (`watch.rs:3592`, `3694`, before or regardless of
  whether `VirtualProtect` succeeded and was kept), the port line only kept protections
  (`watch.rs:3587`, `3689`), so the two differ by blocks the kernel refused or that were not
  ours to guard. Per region the account cannot give the kept count.
- **No guard is placed in pool 0 or in the Game Physical heap**: both are write-watched. The
  guards are the tile pages' (textures and buffers of the tiled heap: `fast/owntex` and the
  unowned tile buffers, mirrorlist G1) and the view heap's (stage A, G2).

## 5. What I would build, in order, once the route is agreed

1. The asking census of section 3 (counts by caller, region and buffer kind; refused apart).
2. The proof switch (brief item 4) on top of it: `VICTORY_PROOF=1` counts and names every
   asking and every guard placed after the world began by caller and class; `=trip` refuses
   them (the asking answered "every page written" as the unwatched tripwire does,
   `watch.rs:830-846`; the guard not placed). It extends `VICTORY_UNWATCHED_CPU`'s tripwire and
   `VICTORY_LAND_READ_ONLY=trip` rather than adding a third.
3. For the heap's remainder: the run `VICTORY_CARD_UA` is waiting for (census plus check), not
   a new form; the census line of 1 names any way that is neither.
4. Pool 0's buffers only after that: 18.5 askings, about 60 refreshes and 330 KB a frame.

## 6. Concerns about the existing code and notes

- Port line `watch_asks` and `watch_kib_walked` include refused askings (`watch.rs:742-743`
  before `:780`); `ours_kib_walked` too. Sure (read).
- Account `[guard]` counts attempts, the port line kept blocks (section 4). Sure (read).
- The account row `other` mixes `memory.rs`'s memory with the own heap's pool (above 1 TiB):
  `[fill] other` 782 a frame and `[root] other.object` 779 are pool buffers, the `[watch]`
  `other` row is `memory.rs`. Sure for the fills (read, `account.rs:84-93`), derived for the
  watch.
- `memory.rs`'s directory and first arena lie side by side as two allocations, so a joined asking
  over both is refused every time and retried in halves (derived from the logged addresses).
- `ownres.md` 18 ("the remaining landers lie in memory that is not write-combined") against run
  6's 98 unknown landings a frame in the write-combined heap: one of the two is wrong.
- The brief's 152 askings and 804 MiB are the port line's; the account and the host's line say
  148-149 askings and 582 MiB walked.
