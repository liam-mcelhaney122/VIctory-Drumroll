# Owned resources: loaded and streamed buffers and textures from the title's own moments (build 1.0.2.1)

Branch `fast/ownres` (worktree `.worktrees\ownres`, off `fast/next` `fbdee31e6`). Switch
`VICTORY_OWN_RESOURCES` (off by default; `census` keeps the table and counts and changes nothing;
`1` acts), proof `VICTORY_OWN_RESOURCES_CHECK=1` (diagnostics builds), kinds left out of the
answers `VICTORY_OWN_RESOURCES_NOT=chunks,buffers,textures,brought,pages`.

Words: **read** (seen in `game_scarlett_master.exe` 1.0.2.1, image offset), **measured** (a run,
named), **derived**, **assumed**. Sources: `writers-resources.md`, `writers-windows.md`,
`writers.md`, `writers-open.md`, `direct.md` 4, and the image (disassembly through `dis.py`, bytes
through my scratch `hx.py`).

RUNS: see section 9 (filled as they come).

## 1. What was checked in the image before anything leans on it (read)

- Identity: TimeDateStamp `0x6af783d4`, SizeOfImage `0xb06d000` (file header).
- Every hook site's bytes, read again from the file for this work (table in section 6); they are
  the bytes the studies gave, except one count: at `+0x56f7fc0` the five bytes taken are **four**
  instructions (`push r14` / `push rsi` / `push rdi` / `push rbx`), not three.
- `+0x50f75c0` lies past the end of the `.pdata` function `+0x50f7570` (it has no unwind entry: a
  leaf); its first two instructions are RIP-relative (`mov rax,[rip+0x4d264f9]` /
  `cmp rax,[rip+0x4d26502]`); it returns unless the tiled heap's processor and card bases are
  equal (ours differ: it returns at once), returns if `byte [map+1]` is 0, else `clwb`s the
  physical chunks `[vCount, vCount+pCount)`.
- A byte scan of the executable sections finds exactly **31** `e8 rel32` whose target is
  `+0x50f75c0`, the 31 of `writers-resources.md` 3.1, and no `e9` to it.
- `+0x4f65910`: ids below `0x200000` ignored (`cmp ecx, 0x200000` / `jb`); `dl != 0` `lock inc`,
  else `lock dec` of a byte per page.
- `+0x193de10`: seven pushes and `sub rsp, 0xe0`; its jumps come to `+0x193e2e8` (`mov al, 1`) and
  `+0x193e2ea` (`add rsp, 0xe0`), none into the five bytes after `+0x193e2ea`.
- `+0x14c640`: four pushes and `sub rsp, 0x28` (stack even inside); the only jump near the hook is
  `jae +0x14c7fc` at `+0x14c7f3`; nothing jumps to `+0x14c800` or `+0x14c804`.
- The creation return addresses used for classes (read through the calls' rel32): `+0x4ec5491`
  and `+0x6ebb30` call the thunk `+0x4ec54f0` (`jmp +0x6dc20`); `+0xad0b57` likewise (return
  `+0xad0b5c`); `+0x59f98` calls `+0xad0ad0` (return `+0x59f9d`); `+0x226c5e4` / `+0x226c554` call
  `+0xad0ad0` / `+0x6ebaa0`; `+0x131a2a6` / `+0x131a2b0` call the thunk (returns `+0x131a2ab`,
  `+0x131a2b5`); `+0x131a288`, `+0x325141`, `+0x34bffc` call `+0x193de10` (returns `+0x131a28d`,
  `+0x325146`, `+0x34c001`).
- A texture's bytes: `[obj+8] * ([obj+0xc] & 0xfff)`, the "stored size" the placement compares
  with the description's (`+0x3250de..+0x3250f4`), and the initialiser it passes is `{0, 0,
  [obj+0x18], that size}` (`+0x325118..+0x32513d`).
- R5-H of `writers-open.md` (`+0x59f9d`, `48 8d 56 08 48 89 f9`): bytes confirmed. **Not
  patched**: the buffer creation's exit hook (`MADE`, already in) walks the stack and sees
  `+0xad0b5c` < `+0x59f9d` at that very moment, with the object; a second patch would tell the
  same thing.

## 2. The design

### 2.1 Units and generations

Everything the title tells becomes a **unit** (`crate::ownres::Life`): a byte range at the address
the card reads it at (tiled-heap processor addresses are turned to the card's by the title's own
words at `image+0x9e1dac0`), a kind, a state and a **generation**.

| kind | made at | final at | ends at |
|---|---|---|---|
| chunk (R1, R2: the physical chunks; buffers and textures placed over them) | `+0x14c7fc` (each chunk of the map's second count) | the call of `+0x50f75c0` with its map | `+0x4f8ed40` |
| buffer with bytes (R4) | buffer creation exit, initialiser with data, no unordered access | at creation | buffer destructor `+0x4fafd60` |
| texture with bytes (R11) | texture creation exit, from the factory (`+0x34c001`) with `[init]` set, memory in title memory, no resource | at creation | texture release `+0x4fb0460` |
| R5 (instance lists) | buffer creation exit with `+0xad0b5c` < `+0x59f9d` | at creation (`writers-open.md` 1) | buffer destructor |
| streamed pages (R3) | `+0x4f65910(id, 1)` | `+0x4f65910(id, 0)` when the page's count is back at 0 | (pages stay; a new batch takes them back) |

States: filling, final, locked (the title's lock of an owned buffer or texture, until its
unlock), ending. A batch writing pages of a unit holds it back too. The generation moves at every
moment the bytes may have changed: final, unlock, a batch's completion over it, **our own write
into it** (`watch::filled`, `kernel_writing`, `title_memory_written`: DirectStorage and file
reads; counted as "our writes into final units" when it was final), and its pages mapped anew or
unmapped (`title_memory_remapped`, `title_memory_unmapping`).

### 2.2 What the switch does with them

- **Copies of title memory** (`Shadow::refresh`, the request a list makes): a range that lies
  wholly in final units (one after the other, up to 16) or wholly in written pages (up to 1,024)
  is **taken once a generation** (the list refreshes the units' whole range inside the copy), and
  from then on **answered held**: the list keeps the copy and gets no step; nothing is gathered,
  asked of the watch, guarded or compared. Anything else goes the old way (and the old
  `VICTORY_PORT_CLASSES` answer after it). Four copies' takings are kept per unit.
- **Title textures** (`texture::Staging::refresh`): a texture whose memory lies wholly in final
  units or written pages is **detiled once a generation** and neither watched nor hashed in
  between.
- **Releases**: the title releases at once (`writers-resources.md` 6, `writers-open.md` 4: no
  fence on any of these paths; freed chunks are unmapped at the next streaming batch submit). An
  ending unit is never answered again, and is **buried only after every submission running at the
  end has finished** (`host::retire_after_submissions`, the same count and lag as
  `host::retire`). A chunk used again before that is a new unit (new epoch); the old burial leaves
  it alone. The host objects themselves (copies, host textures) already live by
  `host::retire`/`HostList::keep`; the page mappings of the host side (`tiletable`, `maps`) are
  untouched by this work.

### 2.3 Choices

- **The "done" point by its 31 callers, not by a stub at the routine.** The routine begins with
  two RIP-relative instructions (a stub would have to remake them at another address) and has no
  unwind entry; the 31 calls are all `e8 rel32` and nothing else reaches it (byte scan). Each call
  is pointed at one thunk (the loader's usual stub: fifteen registers kept) that tells the layer
  and jumps to the routine; each call is checked by itself (an `e8` whose target is the routine),
  and the thunk sees the return address, i.e. which place routine finished.
- **The moment of filling: the title's "done", taken at the copy's next use, not our DirectStorage
  write.** DirectStorage writes come before the placement and before "done"; the host copies
  belong to the thread that prepares submissions, and the loading threads that call "done" must
  not wait for it; and filling from `dstorage.rs` would put a host-resource lookup into the
  storage agent's file. So "done" (and a batch's completion) makes the bytes final and moves the
  generation; the first list that reads the range takes exactly those bytes once; DirectStorage's
  writes are only told events (they move the generation, and count when they land on a final
  unit). The bytes moved are the same; the cost is one refresh step at the first use.
- **All or nothing at patch time.** The image's identity and every site's bytes (8 entries, the
  routine, 31 calls) are checked before the first byte is written; a patch that cannot be made
  takes back the ones made before it; one log line says why.
- **R5 owned at creation**, as a kind of its own (so the census and the proof report it apart, and
  `VICTORY_OWN_RESOURCES_NOT=brought` leaves it out), on the reading of `writers-open.md` 1.

### 2.4 What stays on the old path, counted

- R6 (rotating), R7 (other locked buffers), the section-7 writers of `writers-resources.md`: the
  lock hooks see them; not owned (their bytes change every frame; the lock-to-unlock span would
  be the port's map/unmap span, which needs the per-buffer host resource this branch does not
  make).
- R12 (factory textures made empty: targets, or written through the lock's texture path), the two
  "twin maker" sites `+0x3a16e3b`, `+0x34c001` without bytes: counted by class; not owned.
- R13 (textures given a resource later): counted.
- R14 (video): its "final" moment `+0x532f140` is hooked and counted (frames that pass the
  routine's own test); the planes stay hashed.
- The mip-streaming manager's textures (`+0x4fd22d0` > `+0x122ce0`): counted, with how many lie
  wholly in told memory (`writers-open.md` 3.3: whether their requests reach `+0x4f65910` is not
  read).
- Anything not in a final unit or written page.

## 3. The census (`VICTORY_OWN_RESOURCES=census`, diagnostics)

Once a second (`own resources:` lines): buffers and textures alive by class, with made and ended
since the line; units and final units (count, MB); a frame: chunks given addresses (processor and
card parts, KB), given back; write-backs ("done") and KB made final; pages being written and
written, KB made final; video frames final; locks and unlocks of owned units; our writes into
final units; answers held and taken. With `VICTORY_COPY_CHANGES`: **the bytes the refreshes found
differing, by what they lie in** (told done, made with bytes, R5, told page, streaming, filling,
locked/ending, none in the tiled heap, none elsewhere), and of the told-done ones in and outside
buffer objects.

Fault book (`VICTORY_FAULT_BOOK`): new records `Remapped = 11`, `Differed = 12` (as
`writers-windows.md` 4.3 asks; the asker is not known where bytes are compared and is written as
0xff; bits 16.. hold what they lie in), and `Chunk = 13`, `Done = 14`, `Final = 15`. The join
is `tools/bench/ownres_census.py` (tests `test_ownres_census.py`).

## 4. The proof (`VICTORY_OWN_RESOURCES_CHECK=1`)

- One owned answer in sixteen is compared byte for byte with title memory (at most 256 KiB a
  frame); a difference is counted and the units there move to a new generation (the copy takes
  again: the picture stays right).
- One owned texture check in sixteen hashes the memory and compares it with the hash taken at its
  detiling.
- The 4 KiB pages wholly inside each final unit are made read-only (processor side, at most 16,384
  pages a frame, once per generation; pages the watch guards are left to it). A title write
  faults once, is counted by kind with its instruction's image offset, the unit moves to a new
  generation and the page is made writable. Our own writes and remappings disarm first.
- Line `own resources proof a frame`: pages written after done by kind, the top instructions,
  sampled compares and their differing bytes, textures looked at and differing.

The switch is right for a kind when both counts stay at zero over a whole run.

## 5. Code

- `crates/victory-loader/src/own_resources.rs` (new): the table (provenance per row), `check`,
  `apply` (identity, every site, all or nothing, rollback), the 31-call thunk.
- `crates/victory-gpu/src/ownres.rs` (new): `Life` (pure), the hooks, answers, census, proof.
- `tools/bench/ownres_census.py`, `tools/bench/test_ownres_census.py` (new).
- **Shared files touched** (small, separate edits): `victory-loader/src/buffer_hook.rs` (`stub`
  `pub(crate)`, `patch` split from `apply` without its log line), `victory-loader/src/lib.rs`,
  `victory-gpu/src/shadow.rs` (one call in `refresh`, the method `owned`, one line at the
  census of differing bytes), `texture.rs` (one field of `Last`, one branch at the top of
  `refresh_timed`), `watch.rs` (one line each in `filled`, `kernel_writing`,
  `title_memory_written`, `title_memory_remapped`, `title_memory_unmapping`, the fault handler),
  `port_classes.rs` (`callers` `pub(crate)`, one call each in `made` and `gone`), `port_locks.rs`
  (one call each in the lock and unlock hooks), `host.rs` (`retire_after_submissions`),
  `faultbook.rs` (five record kinds), `queue.rs` (one call at the frame's end), `lib.rs` (both
  crates), `apps/victory/src/run.rs` (the patch block; the buffer-class and lock patches also when
  this switch is on). `dstorage.rs`: **not touched**.

## 6. Hooks placed

| hook | site | bytes checked | taken | registers used |
|---|---|---|---|---|
| texture made (begin) | `+0x193de10` | `41 57 41 56 41 54 56 57 55 53 48 81` | 6 | `rcx` texture, `rdx` initialiser; stack walk (4) |
| texture made (end) | `+0x193e2ea` | `48 81 c4 e0 00 00 00 5b 5d 5f 5e 41` | 7 | `al` |
| texture given a resource | `+0x56f7fc0` | `41 56 56 57 53 48 83 ec 78 48 83 79` | 5 | `rcx` |
| texture released | `+0x4fb0460` | `56 48 83 ec 40 f6 41 44 40 48 89 ce` | 5 | `rcx` |
| chunks have addresses | `+0x14c7fc` | `48 8b 46 18 48 89 46 08 40 b6 01` | 8 | `rsi` map |
| chunks given back | `+0x4f8ed40` | `41 57 41 56 41 55 41 54 56 57 55 53` | 6 | `rdx` map |
| pages being written / written | `+0x4f65910` | `56 57 53 48 83 ec 20 81 f9 00 00 20 00` | 7 | `ecx` id, `dl` |
| video frame final | `+0x532f140` | `56 57 53 48 83 ec 20 80 b9 98 01 00` | 7 | `rcx` movie |
| done (31 calls redirected) | `+0x23c424` ... `+0x5aeb5ad` | `e8` + rel32 to `+0x50f75c0`; the routine's 17 bytes | call | `rcx` map, return address |
| buffer made / ended | `+0x6dc20`, `+0x6de4c`, `+0x4fafd60` | `buffer_hook.rs` (existing) | | |
| lock / unlock | `+0x512172c`, `+0x4e8abe0` | `port_locks.rs` (existing) | | `[rec+0x30]` object |

## 7. Tests (run, `diag` profile, diagnostics features, commit after `b05ca1914`)

- `victory-gpu`: 686 passed, 1 failed (`watch::tests::a_block_just_written_rests`, on the list of
  known flaky ones), 44 ignored; that test alone: passed. Of them `ownres::tests`: 16 (the switch;
  classes by site; the heap's address turning; a chunk from done to its burial; a release before
  done; a chunk used again before the burial; done with no addresses told; ranges across chunks
  and a copy holding part of one; our writes and mappings after done; a taking overtaken by a
  change; streamed pages with two batches over one page; a batch over a final chunk; made with
  bytes, locked (for good) and released; five copies of one unit; hooks in both orders for one
  map; kinds refused).
- `victory-loader`: 78 passed (of them `own_resources`: rows take whole instructions; calls read
  and made; a wrong image or one wrong byte patches nothing; the calls of the write-back tell first
  and return what they returned; **the table holds for the build's own file**, and another stamp
  or a call site moved by a byte is refused).
- `victory-hle`: 171 passed, 5 ignored (not changed except one re-export).
- `tools/bench/test_ownres_census.py`: 3 passed (`python -m unittest`).

## 8. What is proven, what is not, and what would prove it

- **Owned and proven over a run** (runs 4-6: title memory of owned pieces unchanged within their
  generation, tripwire 0): buffers and textures made with bytes (R4, R11) once the lock takes
  locked ones out (9,895 looks, 0 changed). Loaded chunks after "done" (R1, R2): tripwire 0 in
  three runs, 3 changes in 86,992 looks (run 5), 0 in run 6: **not zero**; the writer of those 3
  is not named (the change line that names unit and place routine was added after run 5 and saw
  none in run 6).
- **Not owned by default**: R5 (13 changes in 7,712 looks; writers `+0xa12568`, `+0x4f14845`,
  `+0x55c773c`); written pages (R3) are owned but showed 1 + 2 changes (runs 5, 6), all in pieces
  that also hold other memory (one R5 piece among them): with `VICTORY_OWN_RESOURCES_NOT=brought,pages`
  they go the old way.
- Buffers made with bytes that the title locks (`+0x247805d` < `+0x75616`, up to 158 tiny buffers,
  140-185 locks a frame; `+0xb694cf` < `+0xb691fa`, 2 buffers of 189 KB, 1 lock a frame): left on
  the old path at their first lock (proposal: keep it so; they are 190 KB in all).
- The census caveat: the copy-changes census reads with the kernel (`ReadProcessMemory`), which
  cannot read tile-table pages without a view; read as zeros, they are the 40-59 % "none told" of
  run 1. With them left out, no differing byte remained (run 4). The census therefore cannot say
  how much of the window memory changes; the proof's own reads can.
- Not covered by the opening cutscene: interface, glyph atlases, video beyond the cutscene's
  (R14 counted 1-2 frames final a second), fast streaming, R12 and the "twin maker" textures.
  Runs that would: the pause menu and map with the proof on; a fast drive with the proof on.
- Not done: filling host resources from our DirectStorage writes (needs `fast/storage`'s hook);
  per-buffer host resources (this branch answers the layer's copies and texture uploads by the
  title's moments; the copies stay the host resources).

## 9. Runs (all `--console series-s`, installed settings, `--sample 150`, binary staged at `bench\ownres-exe`)

Times of these runs are **not measurements** (a staged binary: driver background 142 ms a frame in
`ownres-check`; "being made" lines in every log). Counts are.

### `20261127-163004-ownres-census` (commit `1c0cd98fb`; `VICTORY_OWN_RESOURCES=census`, fault book and copy-changes windows at 110/160/205 s, 40 frames each, `VICTORY_FRONT_UNION=1`, `VICTORY_CUT_TO_OBJECT=1`)

- Patched: all of it (31 calls). Nothing acted on.
- Alive (measured, a steady line): buffers R1 loaded 20,000-44,000, R4 with bytes 4,200-5,300, R5
  300-21,000 (it follows the map streaming), R6 780, R9 128, unordered 415, other 90; textures R2
  11,000-15,000, R11 81, R12 700-1,300, R9 520; mip-streaming manager's textures 360-566, of them
  72-76 % wholly in told memory.
- A frame while loading: chunks given addresses up to 98 processor (27 MB) and 82 card (11 MB),
  write-backs ("done") up to 134 (12 MB made final), pages written up to 400 (16 MB). Steady: 3-20
  done calls, 0.1-2 MB final; 5-60 pages written.
- **Locks of owned units 175-250 a frame**: buffers classed "made with bytes" (R4) that the title
  locks every frame. **Our writes into final units** 18-28 a frame, 80-95 KB.
- **Bytes found differing a frame (copy-changes windows), by what they lie in** (once-a-second
  lines; window means):

  | lies in | share (steady lines) |
  |---|---|
  | told done (loaded chunks after "done") | 20-26 % |
  | made with bytes (R4, R11) | 0-1 % |
  | R5 at creation | 1-2 % |
  | told page (written by a batch) | 6-23 % |
  | streaming (a batch writing it now) | 0-15 % |
  | filling (address, no done yet) | 0-10 % |
  | locked / ending | 0-17 % (up to 60 % in the loading burst) |
  | **none, tiled heap** | **40-59 %** |
  | none, elsewhere | 3-7 % |

- **Fault-book join** (`ownres_census.py`, 120 frames, block level): 6,858 KB a frame differing;
  cause title 54.8 %, ours 0.0 %, remap 0.0 %, told 0.9 %, unrecorded 44.3 %; told by the join's
  rule (a done/final since the taking, or in a final unit or written page) **30.5 %**. The "title"
  blocks are the known bookkeeping writers on shared 64 KiB blocks (image base
  `0x7ffac8350000`): `+0x4e9d2ae` (1,009 KB), `+0x4dd1d87` (502 KB), `+0x4da6341` (264 KB), ... :
  block attribution, not bytes.
- Caveat (derived): the copy-changes compare reads title memory at the copy's own addresses and
  counts what it cannot read as zeros; the card side of the tiled heap is reserved
  `PAGE_NOACCESS` (`0x801 & 0x1ff`); whether its mapped pages can be read from the processor is
  not settled by reading; the next run's read counters say.

### `20261127-165450-ownres-check` (commit `1c0cd98fb`; `VICTORY_OWN_RESOURCES=1`, `VICTORY_OWN_RESOURCES_CHECK=1`, frames saved)

- Tripwire (read-only 4 KiB pages of final units, up to 220,000 armed): **0 title writes after
  done in loaded chunks, 0 in textures with bytes**; buffers with bytes 0.5-19 pages a frame by
  `+0x4dd447d`, `+0x4dd4482`, `+0x4dd4448` (the lock-window writer of `writers-resources.md` 7);
  R5 0.9 a frame in one line (`+0xa12568`, `+0x4f14845`).
- Owned textures looked at again: 20-24 a frame, **0 changed**.
- Copy compare: 75-85 % of samples differed (see run 3).
- Picture: ten frames across the world part looked at: whole.

### `20261127-170828-ownres-check2` (commit `ff21ed68c`: a lock ends ownership; compare by kind)

- Locks of owned 0 (as designed now); answers held 500-3,600 a frame, taken 330-500 (115-171 MB
  a frame taken: first takings while streaming).
- Copy compare by kind: made with bytes 23-72 compared, **0 differed**; told done 269-570 compared,
  **all differed**; R5 all differed; told pages about a third.
- Read as a flaw of the compare, not of the copies (derived): the tripwire saw no write into the
  chunks; the compare ran where lists are recorded, while copies are filled at submission (ahead by
  up to frames with `VICTORY_THIN`), against the copy's processor-side bytes (copies may live in
  card memory), reading unreadable title pages as zeros. Replaced (commit after `b05ca1914`) by a
  compare of title memory with itself within a generation.
- Picture: ten frames (logo card, three credit cards, arrest scene, car interiors, kitchen, living
  room): whole, nothing missing or stale.

### Run plan of the turn (written before the runs)

- **Run 4 `ownres-census2`** (commit above): what it is for: the census of differing bytes with
  unreadable pages left out (not zeros), the locked buffers made with bytes by creation place,
  and the tripwire (`VICTORY_OWN_RESOURCES_CHECK=1` arms pages in census mode too). Switch
  `census`: **nothing on screen should differ from the installed build** (the copy-changes windows
  at 110/160/205 s slow those 40 frames).
- **Run 5 `ownres-check3`**: the switch **on**, the proof asking title memory (digest within a
  generation), frames saved every 8th world frame. On screen: the switch's effect.
- **Run 6 `ownres-ab`**: `VICTORY_AB=8,VICTORY_OWN_RESOURCES` (on in odd phases), frames saved:
  picture and frame time on against off by phase.

### `20261127-192433-ownres-census2` (commit `87ee8711a`, run 4: census, unreadable pages left out, tripwire)

- **No differing byte in a readable page reached the census**: every byte the copy-changes windows
  found differing (3.4 MB a frame by copychanges' own zero-fill rule in the same windows) lay on a
  page the processor could not read (measured: no `bytes found differing` line; the line was not
  printed when only unreadable bytes were seen, fixed in the next commit). Derived: the tiled
  heap's "differing" bytes of run 1, the 40-59 % "none told" included, are the census reading the
  card side's unreadable pages as zeros, not title writes. Upper bound caveat: a 64 KiB piece with
  any unreadable 4 KiB is left out whole.
- Tripwire (census mode, up to 241,699 pages armed): 0 title writes after done in chunks, buffers
  with bytes and textures with bytes; R5 0.03-0.8 pages a frame (`+0xa12568`, `+0x4f14845`,
  `+0x55c773c`).
- Buffers made with bytes that the title locks: `+0x247805d` < `+0x75616` up to 158 buffers (1.2 KB
  in all), 140-185 locks a frame; `+0xb694cf` < `+0xb691fa` 2 buffers (189 KB), about 1 lock a frame.
- Run 5 next (`ownres-check3`): commit after `87ee8711a` (the census line fix only), switch on,
  proof by title digest, frames saved.

### `20261127-193207-ownres-check3` (run 5: switch on, proof by title digest, frames saved)

- Proof, whole run (title memory of owned pieces looked at again within their generation):
  told done 86,992 compared, **3 changed** (pieces of 24-36 KB); made with bytes 9,895, **0**; R5
  7,712, **13** (64-1,280 bytes); told page 185, 1. Reads: at the copy's own address nearly always
  (layer's own read), the processor twin 0-1 a line, unreadable 0-4 a line.
- Tripwire: 0 in chunks, buffers and textures with bytes; R5 up to 0.21 pages a frame
  (`+0x55c773c`, `+0x4f14845`). Owned textures looked at again: 0 changed.
- Answers held about 3,500 a frame, taken about 16 (78 KB).
- Derived from runs 4 and 5: run 4's "unreadable" pages are read by the layer's own read
  (`host::read_into`, which the tile table's fault handler maps on demand) but not by the
  kernel's `ReadProcessMemory` that the copy-changes census uses: tile-table pages without a view.
- Decision: **R5 out of the answers by default** (commit `f168561a8`).

- **Run 6 `ownres-ab`** (commit `f168561a8`): `VICTORY_AB=8,VICTORY_OWN_RESOURCES` (on in odd phases),
  proof on (a change is logged with its unit and the place routine that said done, and the unit
  is retaken), frames saved every 8th world frame. On screen: every 8 s the switch flips; the
  picture should not change with it.

### `20261127-194336-ownres-ab` (run 6: `VICTORY_AB=8,VICTORY_OWN_RESOURCES`, proof on, frames saved)

- Picture by phase (`picdiff.py`, 504 frames inside phases): off 252 frames, green p99 0.004 %,
  magenta p99 3.03 %, flat cells 0; on 252 frames, green p99 0.000 %, magenta p99 0.25 %, flat
  cells 0. Both sheets of twelve looked at: whole, the same shots, nothing missing or stale.
- Proof: 3 changes within a generation in the whole run, all reached through written pages (two
  64 KiB pieces in no unit, one R5 piece lying in written pages); none in a loaded chunk.
- **Run 7 `ownres-ab-time`** (same commit): `VICTORY_AB=8,VICTORY_OWN_RESOURCES`, no proof, no
  frames saved: frame time on against off by phase. On screen: the switch flips every 8 s.

### `20261127-195034-ownres-ab-time` (run 7: `VICTORY_AB=8,VICTORY_OWN_RESOURCES`, no proof, no frames saved)

- A time result: 0 `without a host pipeline: being made` lines; driver background median 12.8 ms
  a frame (max 112, early). 15 phases off, 16 on (`tools/bench/abphases.py`).
- Frame time: median 45.60 ms off, 46.75 ms on; against the neighbouring off phases x0.992 (7 of
  14 lower); in pairs x0.974 (10 of 16 lower). **No change in frame time** that this run can tell.
- On the submitting thread: copies' fills x0.893 / x0.859 (10 of 14, 11 of 16 lower), steps
  x0.912 / x0.930, card fills x0.909 / x0.866: about 10-14 % less copy work, not the frame's
  limit (the card binds the frame since 2026-11-27).

## 10. Stage 2 (after the merge into `fast/next` at `2be335e40`)

### 10.A What still runs for an owned unit (read in the code; counts from run 7)

| mechanism | for an owned unit today | what keeps it from going |
|---|---|---|
| **write watch** (`GetWriteWatch`, private memory `0x9........`: R4, R11) | the kernel keeps marking pages written (free); nobody **asks** for an owned unit's range once it is held (`watch::writes` is called by refreshes only) | the same 64 KiB / 4 MiB copy is still asked about for its other ranges (hull refreshes, root views to the copy's end) |
| **guards** (view memory, the tiled heap: R1, R2) | the taking (`Own::Take`) is an ordinary refresh, which calls `watch::writes(.., true)` and **guards the unit's 64 KiB blocks again** (and their twins, `protect_alias`); held answers never guard again, so a block stays guarded until the first write | the guard is per 64 KiB block: chunks and pieces share blocks with the title's bookkeeping (A chunks, reference counts, vtables), so one write after each taking faults |
| **write faults** | at most one per block per taking (the first write opens the block; nothing guards it again while held) | as above; blocks also asked by other copies are guarded again by them |
| **64 KiB pieces refreshed or compared for another reason** | yes: a window whose refresh is not wholly in owned units goes the old way, owned bytes inside it included; with `VICTORY_OWN_RESOURCES_COPIES=1` (B) every bind inside an owned unit finds the unit's own copy, so only binds that reach past a unit still take windows | binds that reach past one unit (root views to the copy's end, hulls of the card's steps) |
| **in-place heap** (`VICTORY_PORT_CONSTANTS`) | not concerned: it opens the 174 MB graphics buffer below 4 GiB; owned units lie in the tiled heap and the general heaps | n/a |
| **the census and seal** (`crate::seal`, `VICTORY_SEAL_COLD`) | a sealed copy holding owned units is left sealed; held answers ask nothing of it | n/a |

**Measured** (run 7 `ownres-ab-time`, phases joined with the once-a-second lines; my scratch
`faults_by_phase.py`; 10 phases each, the first second of each left out):

| a frame (median of phases) | ownership off | on | on/off |
|---|---|---|---|
| guard faults | 174.0 | 155.5 | 0.89 |
| blocks made read-only | 258.5 | 233.4 | 0.90 |
| ms waiting for the guards' lock (all threads) | 5.20 | 4.37 | 0.84 |
| ms changing protections | 3.26 | 2.77 | 0.85 |

The fault handler's time of its own (the 33-42 ms of title threads held) is not in these lines: the
installed settings run with `VICTORY_PORT_CONSTANTS=1`, where the lock waits are 5 ms a frame. What a
phase would have to record: the fault book's `Fault` records give nanoseconds waited and held per
fault (`faultbook.rs`); one book of 40 frames in an on phase and one in an off phase (run D, phases
below).

### 10.B One host resource per title resource

- **Existed already**: title **textures** have one host texture each, made from the title's
  creation and found by the texture (`resource.rs` host copies); ownership decides when it is
  detiled (once a generation). Title **buffers** the device knows have one copy each in
  `shadow`'s map of title buffers (`register`/`unregister`, `lookup` finds the innermost). Memory
  outside them was taken as 4 MiB windows.
- **New** (commit after `f168561a8`, `VICTORY_OWN_RESOURCES_COPIES=1`): a unit of a kind answered
  for (chunks R1/R2, buffers and textures made with bytes R4/R11) is registered in that map at the
  moment it becomes final ("done", or creation), under a key of its own (`0x7e00...` | its epoch,
  above every user-space address). Its copy is then of its own extent (rounded to 64 KiB by the
  copy's maker), made at its first bind, found by the unit (the innermost entry; a device buffer
  inside it stays nearer), taken once a generation and held after. It is let go at the title's
  release (chunk free, destructor, texture release) or when a unit is made over it; lists that hold
  the copy keep it alive (as any released buffer: `HostList::keep`), and the unit itself is buried
  after our fence.
- Units that leave ownership (first lock; a change seen by the check) keep their copy, refreshed the
  old way. `brought` (R5) and `pages` (R3) are off by default (`VICTORY_OWN_RESOURCES_NOT`
  defaults to `brought,pages` now).
- Not done: a host resource made at the title's **creation** of a loaded chunk (it is made at
  "done", where its bytes are final), and the copy's 64 KiB rounding (small pieces of 4 KiB cost a
  64 KiB copy each: watch the memory line in run D).

### 10.C The writers of the changes (read in the decompiled C; nothing copied)

- R5 (`writers-open.md` 1 said "no later writer"; the runs found three):
  - `+0xa12568` in `+0xa124e0(def, index, sign)` (callers `+0x27524a0`, `+0x544cc20`): if the def
    and its parent have flags set, takes the instance index from `[[def+0x110]+0x80]` (a short per
    entry) and atomically adds +-1700.0 to the float at `+0xc` of item `[[parent+0x110]+0x90] + 0x20
    + index*0x40`: **one 64-byte prop instance edited in place** (derived: moved far out of sight or
    back; assumed: hiding a map instance an entity replaces).
  - `+0x55c773c` in `+0x55c76f0(entity, def)` (caller `+0x264080`, once per entity in a list):
    stores a half float from the entity's word `+0x88` at `+0x3c` of item `[[def+0x110]+0x90] +
    index*0x40`: **one instance's field per entity** (a tint or fade: assumed).
  - `+0x4f14845` in `+0x4f14830(out, in)`: a 3x4 matrix store with 7 callers; which one writes R5
    memory is not read (the tripwire names the instruction, not its caller).
  - **A moment the title names**: none read (no second done, no pass after placement). A port
    would hook the two leaf functions' exits (one 64-byte item each, address from their arguments)
    as "this item changed"; `+0x4f14830` needs its R5 caller first. Until then R5 stays off.
- Loaded chunks (3 pieces of 24-36 KB in run 5, none in run 6): the writer is not named. The build
  now logs each change with its unit, its 4 KiB pages and the place routine whose "done" made it
  final (`own resources proof: title memory of an owned piece changed`).
- Written pages: the three changes were in pieces that also hold other memory, one an R5 piece:
  derived, the processor's instance data shares pages with streamed ones; they stay off.

### 10.D The run for the next turn (written before it)

One run, the opening cutscene, `--console series-s`, frames saved every 8th world frame, the
installed settings plus `VICTORY_OWN_RESOURCES_COPIES=1` (B on in every phase) and
`VICTORY_AB=8,VICTORY_OWN_RESOURCES,VICTORY_OWN_RESOURCES_CHECK` (four phase kinds, again and
again), `VICTORY_FAULT_BOOK` at two times (one book falls in each of phase kinds 0 and 1 by the 8 s
rhythm: 40 frames are about 1.3 s):

| phase bits | ownership | proof | answers |
|---|---|---|---|
| 0 | off | off | the reference: frame time, guard faults, lock waits, handler time (fault book) |
| 1 | on (B's copies answered by the title's moments) | off | frame time and faults against 0 (the clean pair: no proof cost); picture against 0 |
| 2 | off | on (pages armed, no compares) | the tripwire's cost alone (not a result) |
| 3 | on | on | picture and check counts with B on: changes within a generation by kind, tripwire by kind and site |

Read with `abphases.py` (frame time: 1 against 0 in pairs), `faults_by_phase.py` (faults and lock
waits), `picdiff.py --run --frames --sheets` (picture by phase), `ownres_census.py` on the books.
A run with `without a host pipeline: being made` lines, or driver background above about 100 ms a
frame, is counts only.

### 10.E Where it stands (parked before the restart, 2026-11-28)

- Branch `fast/ownres`, worktree `.worktrees\ownres`, tree clean. Tip: the commit "ownres: units of
  kinds answered for can be title buffers of their own (VICTORY_OWN_RESOURCES_COPIES=1 ...)" on top of
  the merge `2be335e40` (fast-forward to `fast/next`).
- **A answered** (10.A, read + run 7 counts). Handler time on/off still wants the fault books of run D.
- **B built**: `crates/victory-gpu/src/ownres.rs` (`own_copies`, `UNIT_KEY`/`unit_key`, `Life.copies`,
  `Life.todo`, `flush()`, `Unit.registered`; registered in `finish`, let go in `end`/`remove`),
  counters `N_COPIES`/`N_COPIES_GONE` in the line. It uses `crate::shadow::register`/`unregister`
  (unchanged). Default `VICTORY_OWN_RESOURCES_NOT` is now `brought,pages`. The proof switch can
  change with `VICTORY_AB` (`checking()`, `disarm_all()`).
- **Tests**: quick profile `ownres` 17/17 (new: `units_get_copies_of_their_own_and_let_them_go`).
  `diag` profile with diagnostics on this tip: **victory-gpu 688 passed, 0 failed, 44 ignored**;
  **victory-loader and victory-hle not run on this tip** (stopped for the restart while queued
  behind another agent's title run). Next: `python tools/bench/cargo_slot.py test --profile diag -p
  victory-loader --features diagnostics`, then the same for `victory-hle`.
- **C prepared** (10.C): R5 writers read; chunk writer not named (the change log line is built).
- **D prepared** (10.D): the run is written down; the binary is not yet built for it. Next: build
  `cargo_slot.py build --profile diag -p victory --features diagnostics --bins`, copy
  `target\diag\victory.exe` and `.pdb` to `%LOCALAPPDATA%\DexNom Runtime\bench\ownres-exe\`, then
  when the turn is given: `python tools/bench/cargo_slot.py --all -- python tools/bench/bench.py run
  --label ownres-d --console series-s --exe "%LOCALAPPDATA%\DexNom Runtime\bench\ownres-exe\victory.exe"
  --sample 150 --env VICTORY_OWN_RESOURCES_COPIES=1 --env VICTORY_AB=8,VICTORY_OWN_RESOURCES,VICTORY_OWN_RESOURCES_CHECK
  --env "VICTORY_CAPTURE=%LOCALAPPDATA%\DexNom Runtime\bench\ownres-data\cap-d" --env VICTORY_CAPTURE_WORLD=1
  --env "VICTORY_FAULT_BOOK=%LOCALAPPDATA%\DexNom Runtime\bench\ownres-data\d" --env VICTORY_FAULT_BOOK_AT=120,128`
  (two books 8 s apart: one in a phase with ownership, one without; check the phase lines).
- Scripts and pictures moved out of the scratchpad to `re_notes\ownres-scripts\` (`hx.py` image bytes
  and call sites, `fn_of.py` a decompiled function by offset, `sheet.py` frame sheets,
  `envdiff.py`, `faults_by_phase.py` faults and lock waits by A/B phase, the `fix_ownres*.py` and
  `wire*.py` edit scripts already applied, `note_stage2.md`, the two check sheets). Run folders,
  captures and fault books stay in `%LOCALAPPDATA%\DexNom Runtime\bench\` (`ownres-data\`, run folders
  `20261127-*-ownres-*`).

### 10.F After the restart (2026-11-28, no runs)

- **B, size classes** (`ownres-scripts\chunk_sizes.py` over the census books of run 1, 992 distinct
  card-part chunks, block-granular): 69 % fit in one 64 KiB block, 10 % two, 6 % three, 15 % four
  or more; R4 about 4,200 alive (tiny). Units alive 12,000 (end of run 7) to 34,900 (run 1's
  loading burst). A copy is rounded up to 64 KiB (`shadow::lookup`), so copies for every unit
  would cost about 0.5 GiB of rounding at 12,000 units and up to about 1.5 GiB at the peak
  (derived; small copies live in host memory, where commit is short on this PC). A shared host
  buffer for small units found by offset is not small work (a copy maps one contiguous title range
  to its buffer, `offset = address - start`). **Built instead**: `VICTORY_OWN_RESOURCES_COPIES_MIN`
  (bytes, default 256 KiB): smaller units stay in the windows as before. At or above it the
  rounding is under 25 % a unit: about 4,500 units at the peak, at most about 280 MiB, typically
  half (derived).
- **C, R5's third writer**: `+0x4f14845` is reached from `+0x4fbbec0(def, index, matrix)`, which
  stores a 3x4 matrix into item `[[def+0x110]+0x90] + index*0x40` (callers `+0x1521b0`,
  `+0x27524a0`, `+0x2752740`, `+0x4fbb820`, `+0x52ca5b0`); `+0x5000690` and `+0x66d780` reach the
  same items through `[[obj+0x38]+0x110]+0x90`. And `+0x2751bd0` **grows** the list: new array 16
  items larger, `memcpy`, the new address stored at `[[def+0x110]+0x90]` (read): the R5 buffer made
  over the old array then names memory the list left (whether it is made anew: not read).
  **R5 is a dynamic instance list** (transform, hide by +-1700.0, tint, grow); the moments a port
  can take are those functions' exits, one 64-byte item each, address from their arguments. Off
  until then.
- **C, chunk writer**: not read further without a run (nothing names it yet; the build logs it).

### 10.G Tellings built for the user's direction (commit `afecf6c14`, tests running)

- **R5 told at the write** (`VICTORY_OWN_RESOURCES_TOLD=1`; loader rows `own_resources::TOLD`,
  byte-checked against the build's file in a test, all or nothing):
  - `+0xa12529` in `+0xa124e0` (hide/show): `rax` parent, `rcx` index; the hook reads the item
    `[[rax+0x110]+0x90] + rcx*0x40` itself (taken before the `vmovss` of the constant: the hook
    may change `xmm0`);
  - `+0x55c772e` in `+0x55c76f0` (a field from the entity): `rdx` items, `rax` index;
  - `+0x4f14830`, the 3x4 matrix store (48 bytes at `rcx`): the way in of `+0x4fbbec0` (an
    instance's transform), `+0x5000690`, `+0x66d780`, and four callers that are no instance list
    (a shared look first; a unit is touched only when the matrix lands in one).
  These tell **before** the write: a told unit moves to a new generation and is left out of the
  answers for two frames (`Unit::hot_until`), so no copy takes it at the new generation before the
  bytes land; then it is taken anew. Written pages under a told write move too. With the switch, R5
  is answered for again (`VICTORY_OWN_RESOURCES_NOT` defaults to `pages` then).
  Not covered: the grow `+0x2751bd0` (the R5 buffer keeps naming the old array; the title's own
  state, not ours).
- **Locked buffers made with bytes as per-frame data told at the unlock**
  (`VICTORY_OWN_RESOURCES_UNLOCKED=1`): a lock takes the unit out of the answers, the unlock makes
  it final again at a new generation (default stays: the first lock takes it out for good). The
  units: up to 158 tiny ray-tracing buffers of `+0x75480` (made at `+0x75616`; its writer
  `+0x75885` writes between lock and unlock) and two 189 KB buffers of `+0xb69130`. If a writer
  writes after the unlock through a kept pointer, the proof shows it as changes of kind "made with
  bytes".
- **Streamed pages**: B's per-unit copies do **not** take the "also holds other memory" case away
  for pages: pages are answered by the page path (`cover_pages`), not by units with copies. Of the
  3 page changes, one was an R5 piece (now told); the other two are not named. Pages stay off.

### 10.D (replaces the plan above): two runs when the turn comes

Both: opening cutscene, `--console series-s`, frames every 8th world frame, installed settings plus
`VICTORY_OWN_RESOURCES_TOLD=1`, `VICTORY_OWN_RESOURCES_UNLOCKED=1`,
`VICTORY_AB=8,VICTORY_OWN_RESOURCES,VICTORY_OWN_RESOURCES_CHECK`, fault books at 120 and 128 s.

| run | fixed | phase 0 (off, no proof) | phase 1 (on, no proof) | phase 2 (off, proof) | phase 3 (on, proof) |
|---|---|---|---|---|---|
| D1 `ownres-d1` | `VICTORY_OWN_RESOURCES_COPIES=1` | reference time, faults, lock waits | time, faults against 0; picture | tripwire cost alone | changes by kind (R5 told, unlocked, chunks), tripwire sites; picture with B and the tellings |
| D2 `ownres-d2` | copies off | as D1 | as D1, without B | | |

Decided by: frame time of phase 1 against 0 in pairs (`abphases.py`), and D1's phase 1 against D2's
phase 1 only as counts (different runs); picture by phase (`picdiff.py --sheets`, looked at); a kind
stays owned only with 0 changes and 0 tripwire pages in phase 3.

What still runs for each kind only because the console has one memory, and what removes it:

| kind | still runs | removed by |
|---|---|---|
| R1/R2 loaded chunks | one guard and at most one fault per 64 KiB block per taking; windows asked for their other ranges | B (own copies: no window), then a host resource made at placement and filled from storage (`fast/storage`'s hook) |
| R4/R11 made with bytes | the watch keeps marking pages (free); locked ones: the lock-window machinery | the unlock telling (`UNLOCKED`), then a host upload buffer written at unlock |
| R5 instance lists | (off) watch, guards, refreshes | the three tellings (`TOLD`), proven by 0 changes |
| R3 streamed pages | (off) guards on tiled-heap pages, the tile table's hashing | the two unnamed writers named; then pages as host tiles filled from storage |
| textures (R2, R11) | the staging buffer and detiling once a generation | detiling at storage time into the host texture (`fast/storage`) |

## 11. What run 23 still does for title memory outside the reservation (2026-11-28, offline)

Source: `bench\20261128-090914-ownbuf-23-redirect-records` (`run.log`, `summary.txt`, read only),
averaged over the world part (from the first frame line with 2,000 draws) by
`ownres-scripts\r23_split.py`; the code read in `fast/ownres` `58877cfd3` (same paths in
`fast/next`). Run 23 had no copy census on (no `VICTORY_COPY_CHANGES`, no buffer map), so bytes by
asker are not in its log. Words: **measured** (the log), **read** (the code or the image),
**derived**.

### 11.1 The figures broken down

**"Copies to the card" (32.3 MB, 18.1 ms a frame; summary 33.9 / 17.8)** is, read in `host.rs`
(`run_deferred`, `Batch::update`), the sum of four kinds of submission steps, all on the preparing
thread:

| kind | what it is | a frame (measured) |
|---|---|---|
| **root-constant copies** (`Step::Fill` from `rootcb`) | a constant buffer a draw's table names, copied into the list's own memory on 256 bytes because form 1 of `VICTORY_ROOT_CONSTANTS` binds a root constant buffer, whose address must be 256-aligned | **5,469 copies, 15.9 MB** (of 17,594 binds; 12,125 reused a copy the list had) |
| **title copy commands** (`Step::Copy`) | the title's own GPU copies between title addresses, done by us on the processor in title memory (`copy_mapped`), then told to the watch (`watch::wrote`) and so refreshed again | **4,237 copies, 14.5 MB** |
| refreshes (`Shadow::update`) | host copies brought up to date from title memory | 2,615 refresh steps, 1,596 known to copy nothing; derived ~2-3 MB (32.3 - 15.9 - 14.5) |
| card copies sent up | ranges of copies kept in card memory | 2.9 MB in 170 ranges |

ms by kind are **not** in the log (one sum "copies and fills 9.0 ms", "refreshes 9.4 ms" in the
lists' steps, "copies in the card's memory 4.0 ms"). **So no single kind carries most of the
17.8 ms by what the log shows; by bytes, root constants and title copies are 15.9 + 14.5 of 32.3 MB.**

**Write watch (7.4 ms, 2,929 MB checked, 2,910 MB of it unchanged)** (measured): 328 askings a
frame, kernel askings 232 over 840 MB, 1,704 pages of 4 KiB found written. It serves the refresh
steps (2,615 a frame) and the texture refreshes (1 MB watched, 14.3 MB hashed, 4.3 MB changed).
**99.4 % of what it checks has not changed.**

**Guards (3.9 ms waiting for their lock, 2.7 ms changing protections, 232 blocks made read-only,
133 guard faults)** (measured): the windows over view memory (the tiled heap), guarded after each
taking.

**Relay (landing 7.1 ms, 1.44 MB of new bytes in 133 of 151 pieces)** (measured): what shaders
wrote, landed back into title memory for copies the processor might read. **Copying back (5.6
ms, 0.5 MB)**: pieces of card copies compared on the card (1,414) and fetched (151, 3.1 MB).

**Host copies of title memory 5.2 GB**: windows 3,716 MB over 3,120 MB of title memory
(measured, `copystat: memory`), the rest title-buffer copies. Buffer copies placed in card
memory over the run (measured, 4,349 lines): 4,183 in the general heaps `0x9........` (220 MB),
127 in the transient pool `0xa........` (304 MB), 39 on the tiled heap's card side (69 MB).

**Counters missing** (for the owned-buffer agent's run 24; all diagnostics):

1. Bytes and ms of the steps by kind: `Step::Copy`, `Step::Fill` split into root-constant copies
   and other fills, `Step::Placed`, `Shadow::update`, card sends.
2. `Step::Copy` by (source region, destination region), where the regions are: the reservation,
   below 4 GiB, the tiled heap's processor side, its card side, the general heaps `0x9...`, and
   the transient pool `0xa...`. Also whether the destination is in the shader-visible heap, and
   whether the processor ever reads the destination later (reads of title memory by the layer for
   it: land, copy-back).
3. Root-constant copies by where the source lies: the same regions, and inside a title buffer
   object or not (`port_classes::object_end`).
4. Refresh bytes and write-watch MB checked by region and by copy kind (window, title buffer,
   card copy), and by `bufmap::Read` kind of the ask.
5. Landing bytes by the destination's class (`port_classes`: read back, card-only, unknown;
   `ownres` kind).

### 11.2 What `VICTORY_OWN_RESOURCES` already takes over, and what D1/D2 were to measure

| figure | owned resources today | what D1/D2 measure |
|---|---|---|
| refreshes + write watch + guards of **windows over loaded chunks** (R1/R2, tiled heap card side) | held answers: no refresh, no asking; one taking a generation (which guards once); B (`COPIES=1`) gives a unit ≥ 256 KiB a copy of its own so binds stop taking windows | watched MB, refresh steps, guard faults on/off (phases 0/1) with and without B |
| **general-heap buffers** (`0x9...`, 4,183 card copies) | R4 at creation (and with `UNLOCKED=1` at each unlock); R5 with `TOLD=1`; R6/R7 (rotating, locked), R8 (card-only), C14 read-back: not taken over | the same counters; check counts per kind in phase 3 |
| textures (R2, R11) | detiled once a generation, not watched or hashed | (texture refresh ms is in the log) |
| **root-constant copies** (15.9 MB) | **not covered**: their sources are mostly the ring of the title's frame allocator, in the reservation (`rootcb.md`), the owned buffer's part; constants in loaded chunks would be owned but are copied all the same for the 256-byte rule | not measured by D1/D2 |
| **title copy commands** (14.5 MB) | **not covered** | not measured |
| relay, copy-back, card copies' compares | **not covered** | not measured |

### 11.3 For each kind: the title's moment of writing, and the form that ends the watch

The aim: 0 MB watched and 0 MB copied in the film's steady state.

**K1 root-constant copies (15.9 MB).**
- **Moment (read, `rootcb.md`, `writers.md` 2.1):** the title writes a constant buffer into its
  frame allocator's ring (`+0x4d9f200` copy at `+0x4d9f272`; `+0x4d9f510`), then names its
  address in a table record. Those are blocks of the reservation, now card-mapped memory
  (`fast/ownbuffer` `VICTORY_OWN_BUFFER_REDIRECT`).
- **Form:** none of ours to add. Bind them in place: `VICTORY_ROOT_CONSTANTS=2` (a root view of a
  buffer, any 4-byte address) with `rootcb::placed` answering "the card has these bytes" for every
  address in the redirected reservation, which it now always is. That is a telling we have
  already: the reservation is the card's memory.
- **Sources outside the reservation (loaded chunks: constant buffers of models):** owned units
  give a stable copy per generation, so a form-2 root view can name the unit's copy at
  `unit copy + offset` with no per-frame copy.
- **Sure:** the mechanism, read. The share of sources in the reservation vs outside is unknown
  (counter 3).

**K2 title copy commands (14.5 MB).**
- **Moment (read):** the title's own command list call (our `CopyBufferRegion` / copy methods,
  recorded as `Step::Copy`); its destination is then a card-written range.
- **Form:** do the copy **on the card** between the host resources of source and destination
  (`card_steps` already does it for 42 commands a frame and 38.6 fills: measured). The processor
  copy exists only so title memory holds the result for a processor that might read it.
  - Destinations in the reservation: the owned buffer's (card memory: a card copy writes it
    directly).
  - Destinations in owned units: the unit's copy.
  - Destinations the processor reads (read-back buffers, C14): a card copy plus a read-back at
    the title's own fence or lock.
- **Sure:** the moment, read. Where they go and whether any is read back is unknown (counter 2).

**K3 refreshes, write watch and guards (9.4 + 7.4 + 6.6 ms, 2,929 MB checked) for memory outside
the reservation, by what lies there:**
- **Loaded chunks and textures (R1, R2, tiled heap):**
  - *Moment (read, owned resources):* the 31 "done" calls; DirectStorage completion.
  - *Form:* the unit's own copy filled once per generation (built: B). What remains is the one
    guard per taking, which goes if the taking is a copy from the bytes DirectStorage wrote (the
    storage agent's sink at `into_destination`, `fast/storage`) instead of a watched refresh.
  - *Sure:* by D1 phase 3 (0 changes in run 6 with ownership; 3 in 87,000 in run 5).
- **Streamed pages (R3):** two writers unnamed (off). *Form after naming:* the same as chunks.
- **General-heap buffers (`0x9...`: R4, R6, R7, R8, read-back), allocated by `+0x2474690` from the
  `+0x6dc20` creation (read, `writers-windows.md` 1.1):**
  - *Moment:* creation (`+0x6dc20`, usage known before the allocation call at `+0x6dce2`, read);
    lock/unlock (`+0x5121690` / `+0x4e8abe0`, read).
  - *Form (preferred):* the same as the reservation. The allocation of write-only classes (no
    unordered access read back) is redirected into card-mapped memory, by patching the call at
    `+0x6dce2` to an allocator of ours. The title then writes the card's memory itself, with no
    watch, telling or copy.
  - *Kept in system memory:* read-back buffers (usage `0x80` with processor reads), with a card
    copy at the title's lock.
  - *Caution (measured on this PC, memory note):* processor reads of card-mapped memory cost
    0.8-3.4 us a load. So any class the title reads back must stay out; the census of locks by
    kind (`port_locks`) names them.
  - *Sure:* the moment is read; which classes the processor reads back is measured only for the
    56 read-back buffers.
- **Windows over memory of no unit (title objects in the tiled heap's processor part, other
  heaps):** what the card reads there is unknown. Run 4 showed the census's differing bytes there
  were unreadable-page artefacts. *Place to look:* counter 4 by region and asker, then the view
  that names such memory.

**K4 relay, copying back, card copies' compares (7.1 + 5.6 ms).**
- **Moment:** the title reads shader results only through its read-back buffers (C14, 56 small
  buffers, `readers.md`; read) at their lock (Map) after its fence.
- **Form:** land nothing continuously. At the title's lock of a read-back buffer, copy that buffer
  from the card (a read-back heap) and wait for its fence. Everything else the card writes stays
  on the card (card-only is that already, `VICTORY_CARD_ONLY=auto`).
- **Sure:** read for the 56. Unknown whether the 1.44 MB landed a frame is only those (counter 5).

### 11.4 Order (ms a frame it removes, how sure), and the first build with its one run

| # | item | removes (measured figures it bounds) | sure |
|---|---|---|---|
| 1 | K3 for loaded chunks and textures: owned units with B, told R5, unlock | part of refreshes 9.4 + watch 7.4 + guards 6.6 ms; texture refreshes 7.8 ms (all threads) | medium-high: built, check counts 0/87,000 and 3/87,000; size of the share unknown until D1 |
| 2 | K1 root constants in place (`ROOT_CONSTANTS=2` + `placed` = the reservation, + unit copies) | the 15.9 MB and its share of "copies and fills" 9.0 ms; and the copies of tables made for them | medium: mechanism read; share of sources in the reservation unknown |
| 3 | K2 title copies on the card | 14.5 MB and its share of the 9.0 ms; and the refreshes they cause (a copied destination is watched and refreshed again) | medium-low: destinations unknown |
| 4 | K4 land only at read-back locks | landing 7.1 + copying back 5.6 ms, and the relay thread | medium: the 56 are read; the rest of what lands is unknown |
| 5 | K3 for general-heap buffers redirected to card memory at `+0x6dce2` | the rest of the watch and refreshes over `0x9...` (4,183 card copies, 220 MB) | low-medium: reads back must be excluded first |

**First build:**
- the counters 1-5 above (diagnostics only);
- on the owned-resources side, the binary staged now (`58877cfd3`) unchanged;
- form 2 of root constants with `placed` answering for the redirected reservation and for owned
  units. This is new code in `rootcb.rs`, the owned buffer's file: it needs that agent's
  agreement, or that agent to build it.

**Its one run:** D1 as written (10.D) with these counters on, and `VICTORY_ROOT_CONSTANTS` in the
`VICTORY_AB` set. The phases then answer:
- ownership on/off, by refresh MB, watch MB and guards by region;
- root constants copied vs in place, by MB and frame time;
- what the title copies and where, for K2.

The picture is judged from captured frames by phase.

### 11.5 Item 5, written down (not built: waits for run 24's table of watch and refresh by region)

The buffer creation `+0x6dc20(object rcx, initialiser rdx)` (read, disassembly):
- usage word `ebp = [obj+0xe]`; bytes `eax = ([obj+0xc] & 0xfff) * [obj+8]`, rounded up to 16
  (`r14d`) when `usage & 4` (a constant buffer) or `usage & 3`;
- **memory brought**: if the initialiser's `[rdx+0x10]` is set, it is the memory (`rdi`), no
  allocation (`+0x6dcc2..+0x6dcc9`);
- **the allocation** at **`+0x6dce2`: `call +0x2474690`** with `cl = ([obj+0x10] >> 3) & 3` (memory
  flags bits 3-4), `dl = [obj+0x10] & 3` (bits 0-1: which allocator, `writers-windows.md` 1.1),
  `r8d = eax` (bytes), `r9d = 0x10` (alignment); then `[obj+0x10] |= 4` (owns its memory) and the
  initialiser's bytes copied in (`+0x6dd0b`, `memcpy`);
- the resource decision **after** the allocation (`+0x55ac2b0`: a resource object or none).

So at `+0x6dce2` the usage word (`ebp`), the memory flags and the size are known. Write-only
against read-back, as far as read:
- **unordered access `usage & 0x80`**: shaders may write it. It is read back only when the title
  locks it (the read-back lock `+0x524dab0` > `+0x5121690`; the 56 read-back buffers of
  `readers.md`). Card-written and never locked: card-only already.
- **no `0x80`, made with bytes (R4)**: written once by the processor, then read by the card only,
  unless locked (`writes.md`: 0.1-3 a frame).
- **no `0x80`, made empty**: filled later by the processor, under the lock (R6/R7, rotating sets)
  or through a published pointer (`writers-resources.md` 7).

Which of these the processor reads (not only writes) is not decided by the usage word alone: the
lock census by caller (`port_locks`) and the read faults of `readsites` tell. The form: patch
`+0x6dce2` to an allocator of ours that gives card-mapped memory (as the reservation) for usage
without `0x80` that the census never saw read, and the title's allocator otherwise; free through
the destructor's `+0x1086b0` path (`+0x4fafe10`, read). A processor read of such memory costs
0.8-3.4 us a load on this PC (memory note), so a class read back by the processor must stay out.

### 11.6 Items 2 and 3, built (commits `090fdefa0`, and the next one)

- **`VICTORY_CARD_COPIES=1`** (with `VICTORY_CARD_STEPS=2`, `VICTORY_RELAY=2`, both installed):
  `Host::card_steps` goes on with no flights in the air when a submission has a title copy, and
  every `Step::Copy` is taken through the existing plan. On the card it runs between the host
  copies of source and destination; the destination is declared a shader write; the relay
  compares and lands changed bytes before the title is told the flight is done. The processor's
  copy and the watch's refresh of the destination go.
  - A submission the plan refuses goes the old way, counted by why (diagnostics `refused`).
  - **Not taken yet:** copies whose source or destination lies in the redirected reservation.
    `holder` refuses memory in place, and the owned buffer is shaped as in place. The next
    widening would accept `ownbuf::is_owned` copies as holders: the card writes the owned buffer
    directly, nothing to land. Not built: it needs the owned buffer's rules for shader writes into
    it.
  - Proof: `VICTORY_CARD_COPIES_CHECK=1`. A digest of the source's title bytes at the submission,
    against the destination's title bytes after the landing (`Taken::landed`), counted
    alike/differing/unreadable by the destination's region.
  - Lines: `title copies on the card that no flight blocked` and `... checked`.
- **`VICTORY_LAND_AT_LOCK=1`** (with `VICTORY_CARD_ONLY=auto`): a host copy in card memory that
  shaders write and the processor does not becomes card-only after one frame (not 30): not landed,
  compared or fetched.
  - Kept off: copies holding a buffer the title ever locked, or classed read back or dynamic
    (`port_classes::locked_over`).
  - What the title does between the copy and its lock (read): the read-back lock `+0x524dab0`
    compares the frame counter (`[+0xabce29c]` or `[+0xabce2a8]`, by a thread flag) with the
    buffer's generation and reads the records stamped two frames before (`readers.md`:
    `[+0xa9437ac] - 2`). It waits on frames, not on a fence. So the landing must have been started
    when the card wrote: the relay's landing of these buffers stays as it is, ahead of the lock.
  - The tripwire (`PAGE_NOACCESS`, a fetch on any touch) stays the net. Its demotions by class are
    the proof.
  - Windows and memory shared by several copies stay excluded (`card_only_fits`), as before; what
    of the 1.44 MB landed a frame lies there is counter 5.

### 11.7 The run asked for (when the turn is given)

The redirect's run-24 set fixed, frames saved, own warmed cache (`VICTORY_CACHE_DIR` under
`bench\ownres-exe\`), binary staged in `bench\ownres-exe` (settled folder),
`VICTORY_AB=8,VICTORY_CARD_COPIES,VICTORY_LAND_AT_LOCK`, with `VICTORY_CARD_COPIES_CHECK=1` in
the whole run (its cost is a read of the copies' bytes, small at 14.5 MB a frame) and the
tripwire's demotions counted:

| phase bits | card copies | land at lock | answers |
|---|---|---|---|
| 0 | off | off | the reference |
| 1 | on | off | copies MB and ms, refresh and watch MB, frame time against 0; check counts by region |
| 2 | off | on | landing ms and MB, copy-back ms, tripwire demotions and their stalls against 0 |
| 3 | on | on | both: the picture (frames by phase) |

`VICTORY_CARD_COPIES` alternates through `VICTORY_AB` (commit `0f6a15c9a`). `VICTORY_LAND_AT_LOCK`
does not, and should not: card-only is a one-way state (a demotion is not undone at a phase
change), so alternating it would compare a mix. **The run asked for:**
`VICTORY_AB=8,VICTORY_CARD_COPIES` with `VICTORY_CARD_COPIES_CHECK=1` and `VICTORY_LAND_AT_LOCK=1`
fixed, on the redirect's run-24 set. Phases 0/1 give the card copies' time, MB and check counts.
The whole run against run 24 (same set, no landing at lock) gives the landing and copy-back ms and
the tripwire's demotions, as counts and by phase-0 time.

### 11.8 The run (written before it): `ownres-copies`

- Commit `a66ebd4b8` (`fast/ownres`, contains `fast/ownbuffer` `026607813`), binary staged in
  `bench\ownres-exe` (settled folder, 7 runs before), cache `bench\ownres-exe\cache-own`: the
  installed cache without its library and without its warm state lists (`warm-done.txt`,
  `warm-library.txt` kept aside as `*.copied.txt`); library made from empty here (3,255 made in
  721 s, 7 with no host pipeline, 3,255 in the library), then `--again` directly before the run.
  Not of the copied lineage.
- Settings: run 23's own environment (its `summary.txt`: the installed settings plus
  `VICTORY_OWN_BUFFER=1`, `_REDIRECT=1`, `_REDIRECT_RECORDS=1` fixed on, `_COPIES_CARD=1`,
  `_DIRECT=1`, `_FILLS_CARD=1`, `_FORCE=1`, `_HEAP_READS=1`, `_MAPPED=1`, `_MARKS=1`,
  `_POOL_LINES=1`, `_WIDE=1`, `VICTORY_CAPTURE_DENSE=all`,
  `VICTORY_CAPTURE_FULL=15,20,40,45,70,75,98,121,126,131,136,151,196,206`, `VICTORY_CAPTURE_WORLD=1`,
  the timeline at 200+208+216+224 s) with my own cache, capture and timeline folders, and:
  `VICTORY_AB=8,VICTORY_CARD_COPIES` (on in odd phases), `VICTORY_CARD_COPIES_CHECK=1` (whole run),
  `VICTORY_LAND_AT_LOCK=1` (whole run: card-only is one way, a phase without it cannot reopen what
  was closed, so it is reported from counters only), `--console series-s`.
- On screen: every 8 s the title's copy commands go to the card or stay on the processor; nothing
  should look different. Card-only copies may stall a thread once when something touches them.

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

### 13. Run `20261128-122152-ownres-copies` (commit `a66ebd4b8`; 11.8): not clean, counts only

**Gates.** Driver background threads 174.9 ms a frame (median 168, 112-331): **above 100, so no
time from this run is a result.** Drops: 0 `being made` in the 30 world lines; `slow_loads=502`
(142.9 s); library loaded 3,242 of 3,255. No device loss; exit 0. Why the driver was busy is not
known: the binary path is the settled folder of 7 earlier runs, but the cache folder and its
library are new (made today from empty), and the driver's cache is per program path (derived:
new library contents, the driver compiles them anew). Per the rule: reported, not re-run.

**Counts by set** (`ownres-scripts\by_set.py`; set 1 = `VICTORY_CARD_COPIES`; the per-second
lines over 19 phases of each set; the frame lines fall in only 12 and 6 phases and differ by scene,
so their gaps are not the switch's: preparing 46.1 against 17.1 ms and write watch 3,350 against
842 MB cannot come from 1.7 copies a frame):

- Title copies moved to the card that no flight blocked: set 1: **1.67 a frame**, all into the
  general heaps (`0x9...`); none below 4 GiB, in the tiled heap or above.
- Refused: `steps done on the card ... refused and waited` 0.00 (set 0) against **3.00 a frame**
  (set 1). These are the widened submissions the plan refused; they went the old way and waited for
  nothing (no flights). **By reason: not counted**, because the refusal's reason is noted only when
  a wait follows (`host::refused` > `blamed`). The redirected reservation cannot be named apart
  either. Counter missing: refusals of widened submissions by reason, with the reservation's
  (`holder`: "no host copy holds all of it" for memory in place) apart.
- **Check: 4,040 copies done on the card checked over the run: 4,040 alike, 0 differing, 0
  unreadable.**
- Card-step fills: 206.4 / 187.7 a frame; card-step buffer copies 0 / 1.67.
- Relay landing 8.10 / 7.87 ms; fetches 2.00 / 1.90 ms; landed new bytes 1.33 / 1.16 MB a frame.
- Card copies: MB sent up 3.00 / 1.35; pieces compared 1,078 / 451; fetched 151.5 / 39.5 (2.75 /
  0.80 MB): frame-line based, scene-aligned as above.

**`VICTORY_LAND_AT_LOCK` (whole run, counters only):**
- card-only by observation at the end: 23 copies (46.4 MB) against 3 (3.7 MB) in run 23;
- declared shader writes left on the card 199.9 MB against 180.3;
- tripwire hits: none (no stall);
- landing not reduced: 8.1 ms and 1.33 MB new bytes a frame (run 23: 7.1 ms, 1.44 MB).
- What keeps the landed copies ordinary: 1,525 refusals "other_views: KiB pages of other addresses
  showing its pages" (run 23: 191), and 52 "a window in use holds some of its memory". **The
  landed bytes are in copies whose pages the title shows at a second address**, which card-only
  cannot close. That, not the 30-frame wait, is what keeps them landing.

**What must change for copies touching the redirected reservation (the seam, for the owned buffer
agent):**
1. `card_steps::holder` accepts a copy that `ownbuf::is_owned(shadow.id)` names, as source and as
   destination. Today it refuses "no host copy holds all of it" for memory in place, which the
   owned buffer is shaped as (`Shadow::owned` > `Shadow::placed`).
2. The card copy writes the owned buffer directly; the destination is the title's memory itself
   (card-mapped), so there is nothing to land. Needed from that agent: that a declared shader write
   into the owned buffer is not landed or compared (as the reservation's own shader writes are
   today), and that the title's processor reads of the destination wait for the copy's flight as
   for a shader's write: its fence or its own lock, which the redirect already relies on.
3. Its source on the owned buffer: the title's processor writes there are on the card already
   (card-mapped), so the card reads current bytes.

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

### 15. The run `ownres-units` (written before it)

- Binary `f49acb203` staged in `bench\ownres-exe` (the earlier one kept beside it as
  `victory-a66ebd4b8.exe`), cache `bench\ownres-exe\cache-own` (its second run; warm `--again`
  first, the run only if it shows 0 to make: `ownres-scripts\run_units.sh`).
- Run 24's settings (the redirect set, from its `summary.txt`) with my folders, and
  `VICTORY_OWN_RESOURCES=1`, `_COPIES=1`, `_SMALL=1` fixed, `VICTORY_AB=8,VICTORY_PORT_WRITES_FLAGS`,
  fault books at 120, 128, 136, 144 s (40 frames each: phases of both kinds), frames saved, timeline.
- The "off" side for the units' copies is run 24's account with owned resources on (window
  refreshes 108 a frame, 12.1 MB, 13.3 ms; guard faults 132, 113.5 on the tiled heap's processor
  side).
- On screen: every 8 s the title's flag stores test before they write; nothing should differ.

### 16. From frames and logs already taken (while `ownres-units` waits)

**16.1 Tone steps in `ownres-copies`** (library warmed from empty in `bench\ownres-exe\cache-own`
under run 23's redirect set): `fast/picture`'s `tools/bench/levels.py` (hollow levels), over the
32 saved frames of world seconds 120-138 (`ownres-scripts\closeup_levels.py`: the every-8th-frame
captures placed by their save time from the first frame of 500 draws, and the four full captures
at 121, 126, 131, 136 s):
- 31 frames 0 hollow levels;
- 1 frame with 30: frame 3732 at 125.1 s; its neighbours 3724 and 3740 have 0;
- **1 of 32 with 10 or more: the stray-frame rate of clean caches** (`picture.md` 15: 1 in
  41-43). **Not banded.** A second data point against "warmed from empty under the redirect bands";
  the difference from the root layout's run is not known here (its library, settings and frames
  are not read).

**16.2 The 1,525 card-only refusals of `ownres-copies`: not second addresses.** Read in the lines
themselves (`why=`): the earlier reading took the line's title, not its reason.

| reason | refusals | copies |
|---|---|---|
| no whole 64 KiB block of title memory | 1,508 | 1,302 under 4 KiB and 187 under 64 KiB in the general heaps `0x9...`; 2 on the tiled heap |
| pages not all committed read-write | 13 | tiled heap |
| another title buffer's copy holds some of its memory | 3 | |
| not the copy of one whole title buffer | 1 | tiled heap |

Only 23 name another view at all.

- **Named cause of the landing's remaining 1.3 MB a frame:** small buffers in the general heaps that
  shaders write. Card-only makes title memory inaccessible in whole 64 KiB blocks, and a buffer of
  a few hundred bytes shares its block, and mostly its 4 KiB page, with other allocations of the
  general allocator, so it cannot be closed. Its copy stays ordinary, and what shaders write is
  landed every time.
- Run 24's `[land]` account agrees by class: heaps-9 unknown 964 KB, read back 342 KB, card-only
  68 KB, written once 1.2 KB a frame.
- **Who makes them:** buffers with unordered access (`usage & 0x80`, `+0x6ebaa0` ORs it in, read)
  from the general allocator through `+0x6dc20` > `+0x6dce2` > `+0x2474690` (read, 11.5). Their
  places of creation are not in this log (the classes census names them).
- **What the title does with them on the processor:** for the read-back class, it reads them at its
  lock two frames later (`readers.md`, read). For the unknown class, no reader is known; one must
  be looked for, not assumed absent: `readsites` on those buffers, run with the census.
- **The form that ends it** is item 5 of 11.5, narrowed: unordered-access buffers that are not read
  back are allocated in memory of ours on the card (card-mapped, as the reservation), by the patch
  at `+0x6dce2`. A card write is then the title's memory, and there is nothing to land.
  - The read-back ones stay in the title's memory and are copied from the card at the title's lock
    (the landing ahead of the lock, as now).
  - Which buffers are read back is decided at creation by usage alone only for `0x80` with a later
    lock; the lock census by creation place names them.

## 17. The run `ownres-units` (`20261128-130423-ownres-units`, binary `f49acb203`, 2026-11-28)

Settings: run 24's redirect, `VICTORY_OWN_RESOURCES=1`, `_COPIES=1`, `_SMALL=1` fixed,
`VICTORY_AB=8,VICTORY_PORT_WRITES_FLAGS` (set 0 flags off, set 1 flags on), own cache
`cache-own` (warmed from empty, plain warm pass 0 to make, then `--again`), frames saved, timeline.

**Gates: not clean.** Driver background 130.5 ms a frame (median 131, 20-194): counts only, not
re-run. 0 "being made" in 32 world lines; no device loss; slow_loads 100 (65.6 s).

### 17.1 Window refreshes over the tiled heap's card side (`account_by_set.py`, same averaging as run 24)

| | run 24 (owned on) | ownres-units | flags off | flags on |
|---|---|---|---|---|
| refreshes a frame | 79.7 | 14.7 | | |
| MB copied a frame | 8.87 | 1.70 | | |
| ms a frame | 10.0 | 3.64 | 5.40 | 2.07 |

Units' own copies cut the refreshes about 5x (measured). The ms are counts of our copy time, not
frame time (the run is not clean).

### 17.2 Guard faults

- `[guard]` account, tiled processor side: run 24 103.3 a frame; this run 73.8 (flags off 82.2,
  flags on 66.8); res-low 4.5; other regions 0.
- Fault books (`tiled_fault_sites.py`, image base 0x7ffb42260000; books at 120/128/136/144 s):
  - flags on (books 0, 2): 70.8 a frame, 3.95 ms a frame of the faulting threads in the handler,
    55.7 us a fault. `+0x4dd1d87` (reference-count `lock dec`) 12.0 a frame at 114 us a fault;
    `bink2scarlett.dll` (base 0x7ffbd3ed0000) writes at `+0x1c235..` about 28 a frame (video in
    those film moments).
  - flags off (books 1, 3): 68.2 a frame, 4.47 ms, 65.6 us a fault; the flag stores' own faults
    appear at the stub addresses 0x7ffb420f0011 (21.6 a frame) and 0x7ffb420f0091 (3.2).
  - The book times are of single 8 s phases each; the per-set difference is within phase-to-phase
    spread (two books a set).

### 17.3 Flag stores (`VICTORY_PORT_WRITES_FLAGS`, flags-on phases)

`+0x4e9d2ae` and `+0x4e9d821`: each about 40-126 looked a frame, more than 99% left out (every bit
already set). `+0x4e9d84f`: about 1-6 looked. `+0x4e9d87d`, `+0x4e9d8aa`: 0.

### 17.4 Answers and refusals (line `own resources answers a frame`)

- From units' own copies: held about 2,450-3,640, taken about 9-48 a frame. From other copies: 0.
- Refused: no unit about 4,190-4,820; kind not answered about 184-301; unit not final about 1;
  leaves its unit 0; meets a processor part 0.

### 17.5 Frame ms (not a time: driver background over the gate)

Set 0 (flags off) 51.7 ms, set 1 (flags on) 56.4 ms.

### 17.6 The picture

- Sheet of the full captures: title cards, credits and film scenes whole; no black, torn or wrong
  frames; night scenes dark as the film is.
- Close-up 120-138 s, hollow levels (`closeup_levels.py` with fast/picture's `levels.py`): 39 frames,
  0 with 10 or more (banded). `ownres-copies` in the same stretch: 1 of 32 (16).

### 17.7 What is left

- Guard faults about 67-82 a frame on the tiled processor side: the title's bookkeeping writes in
  piece pages shared with card parts (reference counts `+0x4dd1d87`, `+0x17dc6a`), and video.
  The separating patch of 14.3 (stubs at `+0x52384d0`, `+0x5238566` and a kind-0 walk) is the
  form that ends them; not built.
- The flag patch removes the flag stores' faults (about 25 a frame) but not the others.
- Landing 1.3 MB a frame: small UA general-heap buffers (16), the allocation patch at `+0x6dce2`.
- Refusals "no unit" about 4,500 a frame: reads of memory outside every unit.

## 18. After `ownres-units`: the combined run's settings, and the two title-side ends (2026-11-28, built, not run)

### 18.0 The settings the combined run carries (unit copies and the flags patch, fixed, not alternated)

On top of the installed settings and the redirect as run 24 carried them:

```
VICTORY_OWN_RESOURCES=1
VICTORY_OWN_RESOURCES_COPIES=1
VICTORY_OWN_RESOURCES_SMALL=1
VICTORY_PORT_WRITES_FLAGS=1
```

No `VICTORY_AB`. `VICTORY_OWN_RESOURCES` puts in the buffer creation's hooks (`port_classes`) and
the lock's (`port_locks`) by itself. The two switches below stay off in it (unset).

### 18.1 Unordered-access buffers in card memory of ours (`VICTORY_CARD_UA`, built)

**What it ends**: `ownres-units`' landing account, class "unknown" in the general heaps, about 83
landings and 660 KB a frame; the 1,508 card-only refusals of 16 ("no whole 64 KiB block").

**The places** (read, `victory_loader::card_ua`, both byte-checked against the build's file in a
test):
- title+0x6dce2 `call title+0x2474690` inside the buffer creation title+0x6dc20: `cl`/`dl` memory
  flags, `r8d` bytes, `r9d` 0x10; `rsi` the object, `ebp` the usage word, `rbx` the initialiser.
  A null result fails the creation; any other is the memory, given to the device as it is (outside
  the title's translated window, title+0x6dd20..).
- title+0x1086b0 frees it (`rdx`): callers title+0x6de1a, +0x4fafe3b (the object's memory release
  title+0x4fafe10), +0x193e30b, jumps +0x4fb0567, +0x4ec54f0.

**The patch**: the call is pointed at a thunk (the 15-register stub) whose hook writes the memory
into the kept `rax`; 0 sends the thunk on to title+0x2474690 with the title's own arguments. The
free's first 6 bytes go to a thunk that calls the layer only for `rdx` in the pool's range (two
words the layer sets; none before the pool exists), else runs them and goes on at +0x1086b6.
Both or neither; tests run both thunks on stand-ins.

**Which buffers, from what the title says** (`cardua::decide`, pure, tested):
- usage bit 0x80;
- no row names its place read back or dynamic;
- the way of making (`port_classes::Made`, the key the classes table already has: factory,
  place, usage, flags, initialiser, object class) has had **no buffer the title locked**: the
  title reads shader-written memory through its lock (`readers.md` 4), and a way it locked is one
  it reads;
- and at least `VICTORY_CARD_UA_AFTER` (3) buffers of the way have **ended**, each without a lock
  in its whole life; or, instead of these last two, every buffer of the way so far lay in memory the
  title asked for write-combined (18.5). The read-back buffers are made once and kept (three generations read every
  frame): they never qualify. The landed ones are made and ended over and over (280,987 made,
  247,480 ended in `ownres-units`).
- at most `VICTORY_CARD_UA_MOST` KiB (1024), while the pool (`VICTORY_CARD_UA_MB`, 64) has room;
  256-byte alignment.
- What the rule leaves landing: the first three buffers of each way, and any way the title locks.
  It uses the title's lock calls over whole lives, never a watch of memory.

**The memory: mapped card memory, not a range that faults.** Chosen because the processor does
touch the bytes: the creation copies an initialiser in (title+0x6dd0b), and the layer's own
processor paths write title memory by address. One heap `D3D12_HEAP_TYPE_GPU_UPLOAD` with a
placed buffer over it (as `B`), mapped once; the title's pointer is the mapping. A touch is
then never wrong, only slow (0.8-3.4 us a load on this PC); it is counted.
- Every ask inside the pool is answered by one copy in place (`Shadow::owned`): no refresh, no
  watch, no guard, no landing. Card-only, the classes' answers and the owned resources leave
  copies in place alone (read: `card_only_fits_as`, `port_classes` and `ownres` test `place`).
- A free gives the room back after the submissions sent before it have run
  (`host::retire_after_submissions`).

**The seam with the owned buffer's file** (`shadow.rs`, four lines, all after the owned buffer's own
line):
- `peek` and `lookup` ask `cardua::lookup` right after `ownbuf::lookup`;
- `Shadow::refresh` returns for the pool's copy (`cardua::is_pool`);
- `Shadow::gpu_writes` counts the writes declared on it.
Elsewhere: `watch.rs` (the check's fault, diagnostics), `port_locks.rs` (a lock of pool memory
counted), `queue.rs` (the line), `run.rs` (the patch).

**Counts a frame** (line `card UA buffers a frame`):
- made in the pool and KB; given back and KB; pool in use;
- shader writes declared on them and KB (each was a landing before);
- refusals by reason;
- **touches by the processor** (must be 0): the title's locks of pool memory, always; with
  `VICTORY_CARD_UA=check` (diagnostics) also every first access to a 64 KiB block of the pool in a
  frame, by instruction (the pool is made inaccessible after each frame).
- If Windows will not change the protection of the mapping, the check says so and counts locks
  only. **Not known**: whether `VirtualProtect` works on a GPU-upload mapping; the first check run
  answers it.

### 18.2 Processor-part pieces on pages of their own (`VICTORY_PIECE_SPLIT`, built)

**Read first** (what could break, and what was read about it):
- **The callers.** title+0x52384c0 has one caller, the chunk allocator (title+0x14c73b), under
  its lock (title+0x71bfad8); `r8b = (index >= first count)`: 0 for the processor's parts.
  title+0x5238590 is called only from title+0x52384e2, and title+0x3ab6e0 (the new page's
  insertion) only from title+0x5238559.
- **The lists.** Sixteen heads at `[title+0x71bfb08]`+0x74 (record pointer at +0), by free 4 KiB
  units; the link is in record bits 41-61. They are changed by the allocation
  (title+0x5238590), the free (title+0x4f8f0a0: unlinks the page and puts it back by its new
  free units, or, empty, hands it to the page release title+0xe8890 > title+0x221b7d0, which
  clears bits 62 and 63 and joins buddies), and the new page path.
- **A page handed to the card later** (bit 63 set after the fact through title+0x555b2c0): avoided
  by design. The mapping is left as the title makes it (operation 0, both sides), so no page
  changes sides.
  - The read change at title+0x5238566 (operation 1 for a processor part's new page) was **not
    built**. Operation 1 sets bit 63 too whenever `[title+0x71bfaa8]` is 0 (+0x221bad0, 14.3), and
    that global's value is not known. The guard faults come from sharing a 64 KiB block, not from
    the card's mapping.
- **Free and reuse.** The free needs nothing: a page keeps its place in our page set while it
  holds pieces. Released and made again for pieces, it is noted anew at title+0x5238566 by the
  piece's kind. A stale note can only keep a page from one kind; it never puts a card part on a
  page without bit 63, which is still asked.
- **The page budget.** The bytes in use (title+0x98d26d8) against the limit (title+0x9c3e060) are
  checked by the chunk allocator before it starts (title+0x14c6d2: over, it fails at once and
  sets title+0x98d26d0) and by the new page path (title+0x5238518: equal, the piece fails;
  title+0x14c81f takes back what that chunk allocation placed).
  - Separation costs at most the partly filled pages of each kind and free-unit list (16 a kind
    at once). Fragmentation over time is not known.
  - Both numbers are in the line. At the limit, allocations fail as when the heap is full today.

**The patch** (`victory_loader::piece_split`, three places, all or none, byte-checked):
- title+0x52384d0 (10 bytes taken): notes the kind for this thread;
- title+0x52385b6 (`test dl, dl` / `jne`, 8 bytes): to a thunk whose hook picks and unlinks the
  page. With one it goes to title+0x52385fe (where the two paths meet: `rbx = rdi =` page,
  `eax = -1`, as both paths have them); with none, to the way out (title+0x52386be, `eax = -1`:
  a new page);
- title+0x5238566 (5 bytes): notes the new page by the kind.

**The pick** (`piecesplit::pick`, pure, tested): lists from the piece's units up, as the title's
do.
- A processor part takes only a page of our set.
- A card part takes only a page outside it with bit 63 (the title's own test).
- The unlink is the title's own (head, or the record before it relinked).
- At most 65,536 steps (a broken link gives up: a new page).
- Tests: kinds kept apart, the list whole after a middle unlink, lists below the units never
  read, the card's bit still asked, a looping list.

**Counts a frame** (line `piece split a frame`): pieces placed by kind, new pages by kind, none
found by kind, processor pages since the start, the heap's MB in use and its limit. The guard
faults by instruction come from the fault books as in 17.2 (`tiled_fault_sites.py`).

**Not known until it runs**: whether the processor parts' pages leave the guarded blocks. They
should, if the guards are only on blocks that card-part reads ask for (14.3). A window that
reaches over a processor page would still guard it.

### 18.3 The "no unit" refusals (from `ownres-units`' own lines)

- **What is counted.** "No unit" is counted at each refresh ask a list records, for every copy that
  is not in place, in any region: `Shadow::refresh` > `owned_resource` > `ownres::answer`. So the
  count is a number of asks, not of refreshes or bytes.
- **Where the asks are.** In the same second of the run (18:09:51):
  - 3,325 no-unit refusals and 387 "kind not answered", against 970 refresh steps a frame;
  - of those steps, 28 lie on the tiled heap's card side: windows 7.5, title-buffer copies 20.6;
  - the rest are in the general heaps: heaps-9 card copies of views, about 480 refresh steps a
    frame, plus windows and title buffers, about 150;
  - and the pool, card copies of views, about 305.

  So the bulk of the no-unit asks are views of memory that is no loaded or streamed resource (the
  general heaps' card copies and the frame pool). The run had no split by region of the refusals
  themselves; the line now has one (tiled processor side, tiled card side, elsewhere).
- **The 14.7 windows.** The tiled heap's window refreshes still left (14.7 a frame on average,
  7.5 in that second) are among these refusals by construction. An ask inside a final unit is
  answered by the unit's own copy first, so an ask that reaches a window is a "no unit" or a
  "kind not answered" (streamed pages, R5 and video units are not answered). Which of the two
  for those windows, the new split says.
- **Who made that memory**: not in this run's files (no census of the tiled ranges outside units).
  The fastest check is the combined run's new split. If the tiled card side's share is large, the
  census lines name the views.

### 18.4 The check run these two need (described; not queued)

Neither switch alternates within a run (both decide where memory is when it is made), so one run
with both on, against `ownres-units` by counts:
- settings 18.0 plus `VICTORY_CARD_UA=check` and `VICTORY_PIECE_SPLIT=1`, the redirect as run 24,
  own warmed cache (second run, warm `--again`, 0 to make), frames saved, fault books at 120, 128,
  136, 144 s;
- what it must show:
  - pool buffers made with 0 touches (locks and check faults, by instruction; the creation's own
    initialiser copy is expected in the check and is named apart);
  - the `[land]` account's heaps-9 "unknown" down from 660 KB a frame;
  - piece split: placed by kind, new pages, the heap's use against its limit, no allocation
    failure (title+0x98d26d0);
  - guard faults on the tiled processor side by instruction against 17.2 (`+0x4dd1d87` 12 a
    frame);
  - the picture.
- Counts only unless the driver background is under the gate.

### 18.5 What the console kit's headers settled (2026-11-28; kit read by the research agent, cited by header and line only)

- **The allocation at title+0x6dce2 passes no memory type.** Read:
  - title+0x2474690 uses `cl` (the object's flag bits 3-4) only to round to 128 bytes;
  - `dl` picks one of two heaps from a table at title+0xaad45b0 (title+0x4fc99c0: slot 2 for
    `dl` <= 1 through title+0x221ad20, slot 0 otherwise);
  - both then allocate through title+0x4fac3c0.

  So nothing at the call decodes against `XMemFlags` (`xmem.h:59-89`) or the `XALLOC_ATTRIBUTES`
  types (`xmem.h:427-439`). The title's declaration is where the heaps' memory came from:
  `XMemVirtualAlloc` (`xmem.h:100-106`) with its protection, which `ownres-units`' log names
  (`title memory asked for as protection ...`). Decoded with the kit's values
  (`xmemvirtualalloc.md:127-137`):

  | region | protection | read as |
  |---|---|---|
  | `0x900000000`+1162 MB | `0x22004` | read-write, graphics read-write, graphics coherent: cached, card-coherent |
  | `0x948a00000`+1277 MB | `0x2404` | read-write, write-combine, graphics read-write: **write-combined** |
  | `0x998800000`+194 MB (x2) | `0x22004` | cached, card-coherent |
  | `0x9b6000000`+3977 MB | `0x2004` | read-write, graphics read-write: cached, not coherent |
  | `0x998700000`+64 KB | `0x42404` | write-combined, no cache |

- **Write-combined does not mean never read.** `readers.md`'s read-back buffer `0x98be71430`
  (`0x1910` bytes, read by a memcpy at title+0x82c84f) lies in the write-combined region. What the
  title's own declaration says there is that it accepts slow processor reads, as card memory the
  processor maps gives (0.8-3.4 us a load on this PC).
- **So `cardua::decide` takes it as a second rule** (built, tested). The layer already keeps the
  write-combined regions: `shadow::title_memory_write_combined`, from xmem's `asked & 0x400`.
  - The classes table now notes, per way of making, whether all its buffers so far lay there
    (`Kind::memory`).
  - Such a way is ours from its second buffer on, locked or not. It is still never ours with a
    read-back or dynamic row, nor over the size.
  - Other memory keeps the lock rule (no lock ever, three ended).
  - The line counts the buffers made by this rule apart (`made_write_combined`).
- **The usage word.** Resource flag 0x4 is `D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS`
  (`d3d12_xs.h:14989`), and usage 0x88 fits shader resource plus unordered access
  (`xg_xs.h:304-316`): consistent with bit 0x80 as the title's unordered-access bind flag, which the
  rule asks first. `0x1c80` was not used for anything here.
- **Page mapping, for 18.2.** The piece allocator's new page goes through title+0xf7c20 >
  title+0x221bad0, which appends a mapping command to the title's own batch:
  - each command is one dword, operation in bits 29-31, page in bits 8-28, count-1 below
    (title+0x221bb77..);
  - and it sets the record bits through title+0x555b2c0.

  So a processor-only page (operation 1) is something the title's own mapping batch expresses.
  The kit's `CopyPageMappingsX` changes only the card's page tables (`d3d12_xs.h:21648`), and
  `XMemMapPhysicalPages` maps both sides; which of them the batch's consumer calls was not read.
  The separating patch still leaves the operation alone (18.2): operation 1 marks bit 63 too when
  `[title+0x71bfaa8]` is 0, and the faults come from sharing a 64 KiB block, not from the card's
  mapping. If a later run shows processor pages still guarded through the card's side, operation
  1 at title+0x5238569 is the title's own way to say it, once that global is read.

## 19. The run `ownres-check-ua-split` (`20261128-144742-ownres-check-ua-split`, binary `aab6c50e7`, 2026-11-28)

Settings 18.0 plus `VICTORY_CARD_UA=check` and `VICTORY_PIECE_SPLIT=1`, run 24's redirect, own cache
(plain warm pass 0 to make, then `--again`), frames saved, fault books at 120, 128, 136, 144 s, no
alternation. Scripts: `region_map.py` (new), `tiled_fault_sites.py`, `account_by_set.py`,
`closeup_levels.py`.

**Gates.**
- Driver background 98.2 ms a frame (median 100, at the gate): counts only.
- 0 "being made" in the world lines; the two non-zero lines are before the world, while loading.
- Device kept: no removal.

**Patch 1 misbehaved: processor touches above 0.** Stopped here as told, not re-run.
- The title locks one pool buffer 0.67-0.93 times a frame through the film:
  - buffer `0x184af2f0100+0x3598`, way `title+0x6ebb35 < title+0x226c559`, usage `0x88`, memory
    flags `0x1c8d`, made empty, object class `title+0x61e0360`;
  - 8 warnings, all this buffer.
- It was made by the write-combined rule. That rule takes a way in write-combined memory whether
  or not the title locks it, so a lock was always possible there. A lock of pool memory is a read
  through the bus, as the console's write-combined read is.
- The check could not protect the mapping: `VirtualProtect` on the GPU-upload mapping fails with
  error 87. Only locks were counted, so raw reads without a lock are not known.
- Pool buffers made: about 4.15 MB, all at load, all by the write-combined rule, 0 by the lock
  rule. In the film the creation is asked almost only for buffers without unordered access; every
  ask there was refused for that reason.
- Shader writes declared on pool buffers: 35-55 a frame, 4.6-9.5 MB a frame.
- Landings into the general heaps' "unknown" class: 720 KB a frame, against 851 in `ownres-units`
  (same averaging, world lines). The buffers that land are made at load and kept, so the lock rule
  (three ended first) never takes them. **Derived**: the remaining landers lie in memory that is not
  write-combined (else the second rule would have taken them).

**Patch 2: no failure seen.**
- Pieces placed by kind: processor 0.7-56 a frame, card 0.5-38, by phase of loading.
- New pages by kind: up to 12.7 and 12.1 a frame while streaming, 3,910 processor pages since the
  start.
- Picks that found nothing: as many as new pages.
- The tiled heap in use: at most 3,328 MB against the title's limit of 3,977 MB.
- Allocation failures: the new page path never met the limit. The chunk allocator's own failure
  flag (title+0x98d26d0) is not counted by any line.
- Guard faults on the tiled processor side (fault books, 160 frames each run):

  | | ownres-units | this run |
  |---|---|---|
  | all, a frame | 69.5 | 39.6 |
  | the title's code | 41.2 | 5.35 |
  | of them title+0x4dd1d87 | 13.6 (114 us each) | 0.96 (53 us) |
  | flag stubs (flags patch on half the time there) | 12.5 | 0.03 |
  | video (`bink2scarlett.dll` +0x1c235.., not ours) | 15.8 | 34.2 |
  | handler ms a frame | 4.21 | 2.46 |

  The video's writes depend on which film moments the books fall on.

**Window refreshes over the tiled heap's card side**: 8.6 a frame, 0.98 MB copied, 1.06 ms (14.7,
1.70, 3.64 in `ownres-units`).

**"No unit" refusals by the new split**: 5,087 a frame, all elsewhere; 0 on the tiled heap's
processor side and 0 on its card side. **Derived**: the tiled windows that still refresh are all
"kind not answered" (482 a frame: streamed pages, R5, video units).

**The picture**: the film sheet is whole (title card, film, credits; nothing black, torn or wrong);
the close-up (120-138 s) has 0 of 35 frames with 10 or more hollow levels.

**Frame ms** (not a time): 77.1 mean, 66.3 median, against 74.4 and 62.7 for `ownres-units`
(whole-run headline lines).

### 19.1 The title's memory by its own declaration, and what the layer still does there

From the run's log: xmem's lines say the title's calls at the 1st, 2nd, 4th... call of each (P, K,
F), so calls in between are not listed (small ones). The flags and protection are the title's
`XMemFlags` and `PageProtection`, named with the kit (`xmem.h:59-89`, `xmemvirtualalloc.md:55-137`).
The kind is the host's (page size taken off; placeholder and `MEM_WRITE_WATCH` added by xmem). Guard
faults are split exactly by region from the fault books.

| base | size | XMemFlags | protection | guard faults a frame |
|---|---|---|---|---|
| `0x100000000` | 16 GB, reserved | CPU, MAPPABLE | READWRITE | 39.6 (video 34.2, title 5.35) |
| `0x500000000` | 16 GB, reserved | GRAPHICS | NOACCESS, GRAPHICS_NOACCESS | 0 |
| `0x900000000` | 1,162 MB | GRAPHICS, STD_BW_PREF | READWRITE, GRAPHICS_READWRITE, GRAPHICS_COHERENT | 0 |
| `0x948a00000` | 1,277 MB | GRAPHICS, GPU_OPTBW_REQ | READWRITE, WRITECOMBINE, GRAPHICS_READWRITE | 0 |
| `0x998700000` | 64 KB | GRAPHICS, GPU_OPTBW_REQ | READWRITE, WRITECOMBINE, GRAPHICS_READWRITE, GRAPHICS_NOCACHE | 0 |
| `0x998800000` | 194 MB | GRAPHICS, STD_BW_PREF | READWRITE, GRAPHICS_READWRITE, GRAPHICS_COHERENT | 0 |
| `0x9b4c00000` | 20 MB | CPU, STD_BW_PREF | READWRITE | 0 |
| `0x9b6000000` | 3,977 MB, reserved | GRAPHICS, MAPPABLE | READWRITE, GRAPHICS_READWRITE | 0 |
| `0xaaea00000` | 4.7 MB | GRAPHICS, GPU_OPTBW_REQ | READWRITE, GRAPHICS_READWRITE | 0 |
| `0xabce50000` | 13 MB | CPU, STD_BW_PREF | READWRITE | 0 |
| `0xac2420000` | 1,796 MB, reserved | GRAPHICS, MAPPABLE | READWRITE, WRITECOMBINE, GRAPHICS_READWRITE | 0 |
| small CPU, MAPPABLE reservations (`0x998710000`, `0xaaf2d0000`, `0xab0520000`...) | 0.1-7 MB each | CPU, MAPPABLE | READWRITE | 0 |
| `0x183433f0000` (the graphics reservation, moved by the redirect) | 185 MB | GRAPHICS_32BIT_ADDRESS | NOACCESS (committed later) | 5.3 |

What the layer does per frame, by the owned buffer's account regions (`ownbuf/account.rs`). heaps-9
is all of `0x9_0000_0000`-`0x9_ffff_ffff`: the coherent, write-combined and CPU regions above and
the first 1.2 GB of `0x9b6000000`. pool-a is `0xa_...`: the rest of `0x9b6000000`, `0xaaea00000`,
`0xac2420000` and the small ones.

| account region | write watch: askings, MB asked, kernel askings, MB walked | refreshes: count, MB asked, KB copied, ms | guards: blocks, MB, faults | landings: count, KB |
|---|---|---|---|---|
| heaps-9 | 669, 93, 174, 498 | 718, 572, 5,220, 2.95 | 6.5, 0.41, 0 | 127, 1,130 (unknown 720, read-back 342, card-only 63, written-once 5) |
| pool-a | 0 | 315, 946, 0, 0.07 | 15.7, 0.98, 0 | 0 |
| tiled-card | 71, 31, 0, 0 | 52, 22.6, 4,260, 3.99 | 7.1, 1.52, 0 | 0 |
| tiled-cpu | 0 | 0 | 64.5, 4.03, 35.7 | 0 |
| res-low | 0.1, 1.4, 0, 0 | 0 | 0.8, 0.35, 5.7 | 0 |
| other | 0.4, 27, 5.3, 213 | 3.8, 38.9, 2.3, 0.02 | 0 | 0 |

**Not split**: refreshes, write watch and landings inside heaps-9 by declared region (the
account's regions are coarser). It needs the account to take the declared regions as its rows.

## 20. After the check run: failures counted, the card UA rule revised with a maker census, the account by declared region (2026-11-28, built, not run)

### 20.1 The tiled heap's failure flag, counted (`VICTORY_PIECE_SPLIT`; in before the merge)

- **The flag.** title+0x98d26d0 (one byte) has three stores of 1 (read, `riprefs.py`), each
  `mov byte [rip+disp32], 1`, 7 bytes, one instruction nothing jumps into:
  - title+0x14c6db, the chunk allocator's own check against the page limit;
  - title+0x221c101 in title+0x221c0c0;
  - title+0x4f9a5dc in title+0x4f9a3d0.

  Two stores clear it: title+0x220ffbd and title+0x2279a60. Sampling the byte once a frame would
  miss a failure set and cleared inside the frame, so the stores themselves are counted.
- **The patch** (`piece_split::apply_failures`, with `VICTORY_PIECE_SPLIT`):
  - each store goes to a stub that does the same store to the same absolute address, counts it in
    one of three `u64` of ours, and comes back;
  - the flags and `rax` are kept (`pushfq` / `popfq`);
  - each store is checked by its bytes alone, and a test checks that its target is the flag.
- **The line.** `piece split a frame` gives `allocation_failures` since the last line, by store,
  and `allocation_failures_since_start`.

### 20.2 `VICTORY_CARD_UA` revised: the lock check for every rule, and a maker table from a census

**The rule** (`cardua::decide`, tested):
- usage 0x80;
- no read-back or dynamic row;
- **no buffer of the way locked in this run** (now for every rule; the check run's locked buffer
  came by the write-combined rule);
- size;
- then one of three rules (counted apart, `made_by_rule`):
  - **listed** in the maker table;
  - **write-combined** memory;
  - **ended**: three buffers of the way ended in this run.

**The maker table** (`cardua::Makers`, pure, tested):
- **Where it lives and how it is keyed.**
  - File `makers.txt` in the cache folder's `card-ua` (`cfg.cache_subdir`, as the shaders' and
    images' folders).
  - First line: `# card-ua makers 1 build <TimeDateStamp> <SizeOfImage> seconds <film watched>
    runs <censuses>`. The identity is read from the mapped image's header; a file of another
    build, or one that does not read, is ignored (said once).
  - One row per way of making with unordered access: the `port_classes::Made` key (path, place,
    usage, memory flags, initialiser, the object's class table, as the warnings print it), then
    buffers made, buffers locked, reads by the processor.
- **A maker is listed** if it was made, **never locked and never seen read** in every census
  together, and the censuses together watched at least `VICTORY_CARD_UA_CENSUS_SECONDS` (200) of
  film. Censuses add up; a lock or read in any one of them unlists the maker for good.
- **The census** (`VICTORY_CARD_UA_CENSUS=1`, diagnostics builds; nothing is placed unless
  `VICTORY_CARD_UA` is also set):
  - It puts in the buffer creation's and lock's hooks.
  - Every ten seconds it writes the table anew: what it held at the start plus this run's counts
    (`port_classes::ways_unordered`), through a temporary file and a rename.
  - The seconds are wall seconds from the first frame, so loading is included in them.
- **Reads by the processor.** `readsites` now gives each read of a title instruction to
  `port_classes::processor_read` (counted per way). So a census run also sets
  `VICTORY_READ_SITES=written` with windows over the film (`VICTORY_READ_SITES_AT`, e.g.
  `20,60,100,140,180,220`, 40 frames each).
- **What a census costs.**
  - Locks: nothing new (the lock hook is in for the classes already).
  - Reads: the read diagnostic's guard pages over every shader-written buffer's copy during its
    windows. Frames are slow in them, by its own notes, and each first touch of a page in a frame
    is a fault.
  - A census run is a diagnostic run, never a time. One whole film satisfies the default seconds.
  - Between windows a read is not seen: the census lists what it did not see read. Six windows of
    40 frames sample about a fifth of the film's frames. **Assumed**: the title's readers read
    every frame (the ones `readers.md` found do).
- **What remains open.** Whether the kept landers' makers are lock-free and read-free: the census
  says it.

### 20.3 The account by the title's declared regions (`ownbuf/account.rs`, the owned buffer's file, in my copy)

- **The rows** (`crate::declared`, new, tested):
  - The reservation's four parts, below 4 GiB, the tiled heap's two sides and other: as before.
  - **Every region the title declares with `XMemVirtualAlloc`**: xmem tells
    `title_memory_declared(at, size, flags, protection)` after each successful call.
    - A region of 16 MB or more gets its own row, named by base and kind
      (`x900000000-gfx-coherent`, `x948a00000-gfx-wc`, `x9b6000000-gfx-cached`); there are 22
      such rows.
    - Smaller ones share a row per kind (`small-cpu`, `small-gfx-wc`...).
    - A later declaration over the same addresses replaces the earlier one.
  - heaps-9 and pool-a are gone; their memory falls into the declared rows.
- **Kinds from the kit's names** (`declared::kind_of`):
  - `XMEM_CPU`: `cpu`, or `cpu-wc` with `PAGE_WRITECOMBINE`;
  - `XMEM_GRAPHICS` with write-combine: `gfx-wc`;
  - with `PAGE_GRAPHICS_COHERENT`: `gfx-coherent`;
  - with `PAGE_GRAPHICS_NOACCESS`: `gfx-reserved`;
  - else `gfx-cached`.
- **Every account line** (watch, refresh, guard, land, send, copy, root, fill) is now split this
  way. `region_map.py` reads the new names as they come.

### 20.4 What the combined branch merges

`fast/ownres` at the commit below: the unit copies and the flags patch (as before), the piece split
with its failure count, the revised card UA (off unless set), the census (off), and the account by
declared region (on wherever the account is). Settings for the combined run: 18.0 plus
`VICTORY_PIECE_SPLIT=1`. `VICTORY_CARD_UA` stays unset until a census has filled the table and a
check run shows 0 touches.

## 21. The film's missing content at the bar (155-187 s), against the owned resources (2026-11-28, offline)

Input: a research agent's tables of 168 runs (owned resources with the unit copies and the redirect's
records on: 4 of 5 known runs faulty, the whole one `ownres-check-ua-split`). Compared here:
`ownres-units` (faulty) and `ownres-check-ua-split` (whole), second by second from the first frame of
500 draws (`film_seconds.py`).

### 21.1 What the two runs' own lines show

- **The title's streaming goes quiet in the faulty run at the cut to the bar.**
  - The whole run streams on through 153-166 s: chunks given addresses 198-280 a second at
    154-155 and 131-220 at 161-163; streamed pages written up to 508 a second; write-backs up to
    221; units back to 22,500.
  - The faulty run frees the old scene at 152-155 (units 23,857 to 14,956), streams one burst at
    157-158 (353 and 135 chunks), then **nothing at 159-163**: 0 chunks, 0 pages, 0 write-backs.
    Units stay at 14,000-18,000 to the end of the scene.
  - Draws follow: 801-1,664 a frame at 156-172 against 1,881-3,385 in the whole run.
- **Two frames of 1.74 s and 1.97 s** (the gaps between the frame-end lines) at 160.0 and 162.7 s in
  the faulty run, inside the silence. The whole run's longest is 1.38 s.
- **Not separating**:
  - registrations of units' own copies: the whole run registers more at the cut, because it streams
    more;
  - the reservation's guard faults (1-11 a frame in both);
  - warnings;
  - the pipeline library's slow loads: in `ownres-units` the last rise was 25 s before the world;
    `ownres-copies` is whole with 502.
- **Different before and at the cut**: guard faults on the tiled heap's processor side.
  - Faulty: 15-37 a frame at 148-151, 64-152 a frame at 152-158.
  - Whole, with the piece split: 2-7 a frame before the cut, and 95-103 only during its streaming
    at 154-155.

### 21.2 The mechanisms, most likely first, each with the count that settles it in one run

1. **A title thread held by our work on it at the cut.** At the cut the title releases a scene and
   loads the next one through the very routines we hook: the chunk allocator and free, the
   write-backs, the texture release. On those threads our code:
   - takes the owned resources' table write lock (`life_mut`), which the list threads read about
     10,000 times a frame (`answer`);
   - runs `flush`, which takes the title buffer map's write lock and empties every list thread's
     lookup cache (`BUFFERS_CHANGED`);
   - and takes guard faults on processor parts beside card parts, 60-114 us each, through the
     guards' lock.

   A stall of a streaming thread of a second or two at the cut would give exactly the silence and
   the two long frames.
   - **Settles it**: the new line `own resources on the title's threads, a second` (diagnostics).
     It gives each hook's calls, total ms and longest call, `flush`, the table lock's total and
     longest wait, and the longest frame. A longest call or wait of hundreds of ms at 155-165 s in
     a faulty run proves it.
   - Fault books at 152, 156, 160, 164 s (settings only) give the fault-to-resume time on the
     title's threads by instruction there.
2. **The title's own throttle: the tiled heap's page budget.** The chunk allocator fails before it
   starts if the bytes in use plus what it needs pass the limit (title+0x14c6d2 sets
   title+0x98d26d0). A streaming system that meets that backs off until memory frees.
   - **Settles it**: the same line now gives the heap's MB in use and its limit each second, and
     the failure flag's three stores since the start. They are counted in every run with
     `VICTORY_OWN_RESOURCES` (before, only with the piece split).
   - A count rising at 157-164 s in a faulty run proves it.
3. **The reads themselves are late** (DirectStorage requests queued or slow), the title waiting on
   them.
   - **Settles it**: `VICTORY_DSTORAGE_LINE=1` (new). The requests' line comes once a second at
     info level: requests, MB/s, busy workers, staging waits, the longest request, requests
     waiting.
   - A longest request of a second or more, or a waiting queue, at 157-164 s proves it.

### 21.3 The piece split

Its one whole run took the title's own bookkeeping off the guarded blocks. Before the cut the title's
processor-side faults were 2-7 a frame against 15-37, and none of the 64-152 a frame of 152-158.
If mechanism 1 goes through guard faults on the streaming threads, the piece split is a cure. But one
whole run in a set that is whole about one time in five is no evidence by itself: a second and third
run with it on, with the line above, decide it.

### 21.4 The redirect's records

Read in my paths: nothing of the owned resources reads the records or the side store.
- What they share is the layer's own locks and maps: the title buffer map (`flush` writes it; the
  records path resolves views through the same lookups) and the guards' lock.
- With the records on, the title's descriptor stores (on its threads) also write the side store.
  That is more work on the same threads at the same moment, not a shared state.

Plausible as load on the same locks; not shown by any count. Mechanism 1's line, in a run with the
records on and one without, says whether the waits grow with them.

### 21.5 Added (commit below), all diagnostics or behind switches

- `ownres`: hooks and taps timed; the table lock's wait; `flush`; the longest frame; the heap's use
  and limit; the failure stores. One line a second.
- The failure-flag stubs are applied with `VICTORY_OWN_RESOURCES` too.
- `dstorage`: `VICTORY_DSTORAGE_LINE=1`.
- Settings for the next combined run to carry:
  - `VICTORY_DSTORAGE_LINE=1`;
  - `VICTORY_FAULT_BOOK_AT=152,156,160,164`, or added to its own moments.
