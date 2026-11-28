
## 12. The tiled heap each frame: the refreshed windows, the faults, and what ends both (offline, 2026-11-28)

Sources:
- run 24's log (`20261128-112633-ownbuf-24-redirect-account`, the owned buffer's `[refresh]`,
  `[guard]`, `[watch]` and `[land]` account lines; read only);
- the fault books of my census run (`20261127-163004-ownres-census`, 3 x 40 frames, image base
  `0x7ffac8350000`; `ownres-scripts\tiled_fault_sites.py`);
- the decompiled C and the disassembly.

**Correction to 11.1.** The "5,469 copies, 15.9 MB" of root constants was one line (the 200th
`constants as root views` line of run 23), not an average. Run 24's step account splits the
counter I read as title copies: the title's own copy commands on the processor are 8.5 a frame,
37 KB, 2.8 ms. The 4,237 / 14.5 MB were fills of root constants.

### 12.1 What is refreshed (measured, run 24, one frame of the account)

Windows over the tiled heap's **card side** (`tiled-card.window`), by the read that asked last:

| asked by | refreshes | MB asked | KB copied | ms (all threads) |
|---|---|---|---|---|
| table views | 30.9 | 84.3 | 2,488 | 3.0 |
| root views | 63.4 | 174.0 | 5,835 | 7.2 |
| heap views | 59.5 | 136.6 | 12,982 | 10.9 |

The owned buffer's averages over the run: 99 | 108 steps, 10.0 | 12.1 MB, 11.3 | 13.3 ms (owned
resources off | on).

**They are windows** (copy kind `window`, not a title buffer's copy, not a unit's), because:
- the buffer views and root views that name tiled-heap memory point into loaded resources'
  memory with **no device resource** (`classes.md` 1: buffers placed in loaded chunks have no
  resource object);
- with `VICTORY_OWN_RESOURCES_COPIES` off (run 24), the only copy of that memory is a 4 MiB window.

### 12.2 Why every frame: the title's writes on the processor side of the same pages

Run 24: guard faults on the tiled heap's processor side 113.5 of 119-132 a frame (one frame:
332 blocks made read-only, 173 faults).

**Which code writes** (measured, my census run, 120 frames: 107.2 faults a frame there):

| instruction | a frame | blocks | what (read in `writers.md` 2.3) |
|---|---|---|---|
| `+0x4e9d2ae` | 29.5 | 100 | a flag bit, nearly always set already (in `+0x4e9d290`) |
| `+0x4dd1d87` | 13.7 | 83 | a reference count (`lock` add) |
| `+0x4da6341` | 7.1 | 701 | `pgBase::pgBase` at placement: a loaded object's vtable |
| `+0x4e9d821` | 6.6 | 41 | the flag's twin (`+0x4e9d800`) |
| `+0x17dc6a` | 6.6 | 141 | a reference count |
| `+0x4e4e3d4` | 3.4 | 12 | a reference count |
| `+0x4faf6cf`, `+0x8b7c41`, `+0x108493`, `+0x787f52` | 9.0 | 1,000 | vtables of constructors and destructors |
| `+0x993e52`, `+0x51f3820`, `+0x51f37f1`, `+0x63a631`, `+0x32938f` | 8.3 | | reference counts |
| `+0x5537db7` | 2.3 | 158 | a mask stored at `+0x60` |

All of it is **object bookkeeping**: flags, reference counts, vtables. None of it is data the card
reads (assumed for the counts and flags; read for the vtables). The pieces are 4 KiB units; the
guards are 64 KiB blocks.

**How it reaches the card's windows (read, then derived):**
- `+0x14c640` gives a loaded resource's small chunks (under `0xf002` bytes) pieces of 4 KiB units
  from `+0x52384c0`.
- `+0x52384c0` maps every new page it takes for pieces **on both sides** (`+0xf7c20(this, 0,
  page, 0x10000)`, operation 0), whatever the piece's kind. It does not pass the kind to the
  page's record (`+0x3ab6e0(page, units)`).
- In `+0x5238590(units, kind)`:
  - a piece of the processor part (`kind == 0`) takes the first page of its size class's free list;
  - a piece of the card part (`kind != 0`) looks along the list for a page whose record has bit 63
    set.
  - What sets bit 63 is not read (`+0x3ab6e0`, `+0x4f8f2a0`).
- **Derived:** a resource's small processor-part pieces (objects with vtables, reference counts,
  flags) and card-part pieces (vertex, index, constant data) can lie in the same 64 KiB page,
  which is mapped on both sides.
- A bookkeeping write on the processor side faults on the guarded block. The block's card-side
  twin then counts as written, so the next refresh of the window over it copies the block again:
  the bytes the card reads did not change, but the block did.

### 12.3 The form that ends both, with the title's addresses

Three steps, cheapest first. Each says what it removes by run 24's figures.

1. **Flags written only when they change** (exists: `VICTORY_PORT_WRITES_FLAGS`,
   `port_writes.rs`, the five flag stores `+0x4e9d2ae`, `+0x4e9d821` and twins, read).
   - The flag is nearly always set already, so the store becomes a test.
   - Removes about 36 of 107 faults a frame (`+0x4e9d2ae` 29.5 + `+0x4e9d821` 6.6), with their
     handler time on title threads, and the window refreshes those faults alone caused.
   - `writes.md` 11 found "no gain" in frame time when faults were not on the path; run 24's
     timeline now puts the present's wait on title threads. **Sure:** read; the share of
     refreshes caused by these two only is not counted.
2. **Card-part bytes in copies of their own, not windows** (`VICTORY_OWN_RESOURCES_COPIES`,
   built; today only units of 256 KiB and more).
   - A loaded resource's card part is told final at "done" (the 31 calls of `+0x50f75c0`). With a
     copy of its own it is taken once a generation; its window is no longer asked for it.
   - A copy's blocks are guarded at its taking only, so a bookkeeping write sharing its page
     faults once a generation, not every frame.
   - What keeps it from covering the windows today:
     - **the size threshold:** most card-part chunks are under 64 KiB (69 % in one block, 11.F),
       and a copy is rounded up to 64 KiB (`shadow::lookup`, `len.next_multiple_of(1 << 16)`);
     - **reads that reach past a unit** (root views "to the copy's end").
   - **Change proposed:** round a unit's copy to 4 KiB, not 64 KiB, and drop the threshold. A key
     of `ownres::UNIT_KEY` is known in `lookup`: one condition at the size, in `shadow.rs`, the
     owned buffer's file, so for that agent or with its agreement. Root views of units then bind
     the unit's copy at its offset (the copy holds the whole unit); a view past the unit's end
     takes the old way.
   - Removes: the tiled-card window refreshes (10-12 MB, 11-13 ms summed a frame), and the
     faults' repeats (from every frame to once a generation).
   - **Sure:** the moment is read and the mechanism is built. That run 24's refreshes did not fall
     is expected: copies of their own were off in it. The share of asks that stay inside one unit
     is not counted.
   - Counter wanted: `ownres` answers by reason of refusal (crosses a unit's end; several units
     not one after the other; a unit not final; a kind refused; no unit), per read kind.
3. **The bookkeeping kept off card-visible pages** (a title patch; the real end for the faults).
   - The processor part goes to pages mapped on the processor side only, and never shares a page
     with the card part. Then a bookkeeping write never touches a block any copy of the card's
     holds, and nothing guards those pages at all.
   - Where: `+0x52384c0`, which takes new pages for pieces and maps them with operation 0 (both
     sides), and `+0x5238590`, the kind-0 path, which takes any page.
   - The patch:
     - pass the kind on, and for kind 0 ask for operation 1 (the processor side only, as
       `+0x14c640` already does for the processor part's large chunks);
     - in `+0x5238590`, let kind 0 take only pages whose record has bit 63 clear.
   - That needs bit 63's setter read first (`+0x3ab6e0`, `+0x4f8f2a0`).
   - **Sure:** where to patch is read; whether bit 63 already means "card part" is not.
   - Removes: the 107-113 faults a frame on the tiled heap's processor side, and with step 2 the
     windows' refreshes.

**Not this:** card-mapped memory for the tiled heap, as the reservation is. The processor reads its
objects in the processor part all the time (vtable calls, counts), and a processor read of
card-mapped memory costs 0.8-3.4 us a load on this PC. Only the card part could live there, and
only once steps 2 and 3 keep the two parts apart.

### 12.4 For the next run

- Phases: `VICTORY_OWN_RESOURCES` with `VICTORY_OWN_RESOURCES_COPIES=1` and the 4 KiB rounding
  (step 2) against off, and `VICTORY_PORT_WRITES_FLAGS` (step 1), in one run.
- Counters:
  - the `[refresh]` and `[guard]` account by region (exist);
  - ownres answers by reason of refusal (new, small);
  - the faults' instructions in the account (the owned buffer agent adds them).
