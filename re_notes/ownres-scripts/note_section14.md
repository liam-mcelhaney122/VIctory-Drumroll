
## 14. Items 1-3 of 12.3, built and read (commits `95e6f49e0`, `36249809e`; merged `fast/ownbuffer` `1832d4df1`)

### 14.1 Item 1: flags written only when they change

- `VICTORY_PORT_WRITES_FLAGS` already patches **both** writers of the fault table and three twins:
  `+0x4e9d2ae` (`or byte [r9+0x9e], 1`), `+0x4e9d821`, `+0x4e9d84f`, `+0x4e9d87d`
  (`or byte [r9+0x31], 0x80`) and `+0x4e9d8aa` (`or byte [r8+0x31], 0x80`). Each is byte-checked
  before it is applied (`victory_loader::port_writes::SITES`, read; unchanged).
- **New: counted.** Each look counts itself and, separately, the stores it leaves out because
  every bit is set already. Two `u64` a site in `port_writes::FLAG_COUNTS`, passed to the stubs;
  the counting code runs between `pushfq` and `popfq`, so flags and registers come out as the
  store leaves them.
  - Test: every value of the byte, switch off and on, with the counts checked (256 looked; left
    out = values with the bits already set).
  - Line: `the title's flag stores a frame (VICTORY_PORT_WRITES_FLAGS)` in the owned-resources
    line (needs `VICTORY_OWN_RESOURCES` hooks in).
- **Run 24 did not have it on** (it is neither in the installed settings nor in run 24's own
  settings).
- **It alternates safely in a run**: the stub reads a cell of `victory-gpu`'s at every store; `0`
  is the store as it was, `1` the test before the store, nothing else differs. `crate::ab` knows
  the name, and the frame end calls `port_writes::switched`.

### 14.2 Item 2: every card-part unit a copy of its own, on 4 KiB

`VICTORY_OWN_RESOURCES_SMALL=1`, with `VICTORY_OWN_RESOURCES_COPIES=1`; both off by default.
- Every final card-part unit is registered as a title buffer of its own whatever its size (the
  256 KiB threshold is dropped).
- Its copy is made at `(len + 256)` rounded up to 4 KiB, not at `len` rounded up to 64 KiB.
- **The one change in `shadow.rs`** (the owned buffer agent's file), in `lookup` (line 7290 of
  `36249809e`):
  - before: `let size = len.next_multiple_of(1 << 16);`
  - after: `let size = crate::ownres::copy_size(key.1, len);`
  - `copy_size` gives the old size for every key that is not a unit's, and for every unit while
    the switch is off.
- **Processor parts kept as units of their own kind** (`Kind::Processor`, from `+0x14c7fc`'s first
  count), never final, never answered, ended with their resource. They are kept to say where a
  range meets one.
- **Counted** (line `own resources answers a frame`):
  - answers given from units' own copies (held, taken) and from other copies;
  - refusals by reason: no unit; leaves its unit; unit not final (filling, being written, locked,
    ending, or held out after a told write); meets a processor part; kind not answered; other.
- The window refreshes that remain, with their MB, are the owned buffer's `[refresh]` account
  line (by region and copy kind), already in the merged trunk.
- Tests (pure functions):
  - `copy_sizes`: 64 KiB for others, 4 KiB plus 256 bytes of room for units;
  - `refusals_by_reason`: each reason once, processor parts never answered;
  - the 17 earlier.

### 14.3 Item 3, read: bit 63, the card-part path, and a separating patch

- **What bits 62 and 63 of a page record are** (read: `+0x221bad0`, the mapping-command appender,
  calls `+0x555b2c0(page, count, b62, b63)` for operations 0-2 with `b62 = (op != 2)` and
  `b63 = (op != 1 || [image+0x71bfaa8] == 0)`):
  - **bit 62 = mapped on the processor side, bit 63 = mapped on the card side**;
  - operation 0 sets both, operation 1 (processor only) bit 62, operation 2 (card only) bit 63;
  - the chunk free `+0x4f8ed40` reads them back (`+0x4f8ef60` bit 62, `+0x4f8ef40` bit 63) to
    choose unmap kind 3, 4 or 5.
- **The card-part path of `+0x5238590`** (`kind != 0`, at `+0x52386cd`) walks its size class's
  list for a page with **bit 63 set**: a page mapped on the card side.
- **Every page `+0x52384c0` takes for pieces is mapped with operation 0**: `xor edx, edx` at
  `+0x5238569`, then `call +0xf7c20` at `+0x5238579`, whatever the kind. So every piece page has
  bit 63, the card-part path can use any of them, and the processor-part path (`kind == 0`,
  `+0x52385be..`) takes the first page of its size class's list, card part or not.
- **So processor-part pieces and card-part pieces share 64 KiB pages by the title's own design,
  and those pages are mapped on the card side by the title** (read). The title never names a
  processor part's bytes to the card: its views name card-part memory (`classes.md`; assumed for
  every view).
- **The reference-count writers:**
  - `+0x4dd1d87` is in `+0x4dd1d70(obj)`: `lock dec` of the count at `+0x10` of `[obj+0x10]` and of
    `[[obj+0x10]+0x18]`, then the object's vtable slot 0 at 0;
  - `+0x17dc6a` is in `+0x17dc60(obj, mode)`: `lock dec` of the count at `[obj+0x3c]`, then a
    vtable call at 0.
  - Generic intrusive reference counts of objects with vtables: objects of the processor part,
    lying in piece pages that also hold card parts.
- **A separating patch, as far as read** (not built):
  1. Keep the kind to the page's mapping. At `+0x52384d0` the kind is in `r8b` and is copied to
     `edx` (`44 89 c2`, `mov edx, r8d`) for `+0x5238590`, and is then lost (no callee-saved
     register is free: `r14`, `rsi`, `rdi`, `rbx` hold size, `this`, units, page).
     - A stub at `+0x52384d0`, taking `mov edx, r8d` / `add r14d, 0xfff` (`44 89 c2 41 81 c6 ff
       0f 00 00`, 10 bytes, no address of its own), notes the kind for this thread.
     - A stub at `+0x5238566`, taking `mov rcx, rsi` / `xor edx, edx` (`48 89 f1 31 d2`, 5 bytes),
       sets `edx = 1` (the processor side only) for a processor-part piece's new page, and leaves
       0 for a card part's.
  2. Keep processor-part pieces off pages mapped on the card side. The kind-0 path
     (`test dl, dl` / `jne +0x52386cd` at `+0x52385b6`, `84 d2 0f 85 ..`) takes the list's head
     whatever its bits.
     - It would need its own walk for a page with bit 63 **clear**: the kind-1 walk with its sign
       test inverted. That is new code in a stub, not a byte patch.
     - Without it the separation is partial: card parts never land in processor-only pages, but
       processor parts may still land in pages a card part uses.
  - **Sure:** the sites and their bytes are read; that operation 1 on pieces' pages is accepted by
    `+0xf2c470` and `+0x4f8ed40` (kind 4 to unmap) is derived from the operation table.
- **Where the cheaper end is.** The pages are card-visible by the title's mapping, not ours. But
  their cost is ours: copies and guards work in 64 KiB blocks, so a 4 KiB processor-part piece
  beside a card-part piece makes the whole block "written".
  - Item 2 (built) gives card-part pieces copies of their own: a window no longer takes those
    blocks every frame, and a unit's block is guarded only at its taking.
  - With item 2 working, the faults fall from every frame to once a generation. Item 3's patch is
    then the last step, only if the run shows faults left that cost the title's threads.

### 14.4 Item 5: the run to ask for after `ownres-copies` (described, not queued)

Redirect on as run 24 (its settings), `VICTORY_OWN_RESOURCES=1`, `VICTORY_OWN_RESOURCES_COPIES=1`,
own warmed cache, frames saved:
- `VICTORY_AB=8,VICTORY_PORT_WRITES_FLAGS,VICTORY_OWN_RESOURCES_SMALL`, if the units' switch
  alternates safely.
- **`VICTORY_OWN_RESOURCES_SMALL` is read once** (the copies' registration and their size are
  fixed when a unit is final). Made switchable, the unit copies registered in an "on" phase would
  stay registered in "off" phases, so the off phases would not be the old state. So it should be
  fixed per run: **two runs**,
  - A: `VICTORY_AB=8,VICTORY_PORT_WRITES_FLAGS` with `_SMALL=1`;
  - B: the same with `_SMALL` off.
  The pair compares units' own copies by counts. Frame time is a result only within one run, so
  the flags patch gets a time in both runs and `_SMALL` gets counts only.
- Per set: guard faults by faulting instruction and region (the owned buffer agent's fault account,
  or the fault book with `tiled_fault_sites.py`), window refreshes and their MB (`[refresh]`),
  the flag stores' looks and leavings, answers and refusals by reason, frame ms.
- Gates as always: driver background under about 100 ms a frame. The cache made today needed its
  first runs to settle: `ownres-copies` ran at 175 ms. A warm-up run of the new library may be
  needed first, or the pair is read as counts only.
