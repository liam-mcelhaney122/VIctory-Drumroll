# Root layout: one host root signature per title root signature (P5)

Written 2026-11-27 by an implementation agent (Opus) on `fast/rootlayout` off `fast/next`
`fbdee31e6`, before code. No title run, no warm step, no replay (paused on the user's word).
Words: **read** (file and function), **measured** (which test), **derived** (from what),
**assumed**. Paths are under `crates\` unless they say otherwise.

## 1. How a title root argument reaches a translated shader today

### 1.1 Where the title's layout lives

- The title's root signature blob is **the host's own serialization** (`victory-gpu\src\root.rs`
  `serialize`, `serialize_versioned` hand the title's description to the host's
  `d3d12.dll`, console flags from bit 24 dropped). `create` keeps the blob and does nothing else
  (`RootSignature::blob`). So the blob can be read back with the host's deserializer
  (`D3D12CreateVersionedRootSignatureDeserializer`) as a PC description: parameter kinds,
  constant counts, ranges, visibility, static samplers (**read** `root.rs`; **derived**: the blob is
  the host's output). **Assumed**: the title never passes a blob it did not serialize through
  these exports (a blob built offline in the console's format would not deserialize; the new code
  counts that as a fallback, reason "blob").
- A pipeline names its root signature in its description (`GraphicsHead::root`,
  `ComputeHead::root`, stream subobject 0 at +8), but `pipeline.rs` drops it (**read**
  `create_graphics`, `create_compute`, `create_stream`: only the shaders and the graphics state
  are kept). The title's `Set{Graphics,Compute}RootSignature` (list `0x108`/`0x110`) are
  `ignored_state`, and `VICTORY_THIN` does not write them down (**read** `list.rs` `METHODS`,
  `list\thin.rs` `MINE`).
- The console program carries its own layout: per root parameter the first user-data SGPR and
  the count (`victory-shader\src\native.rs` `RootParam { root, sgprs, user_data, slot }`), and the
  translator keeps the **console's** user-data index as the host's dword index
  (`emit\lower.rs` `user`: `index = rp.user_data + dword - user_first()`; `user_first` is 16 for
  the structure builder's spilled programs, else 0).

### 1.2 Each kind of title parameter, today

| title parameter | the title's call | held in `draw::State` | written at the draw by `bind` | read by the shader |
|---|---|---|---|---|
| 32-bit constants (slot s, n dwords) | `Set*Root32BitConstant(s)` -> `State::set_constants` | `Root::Constants(Vec<u32>)` | the dword goes into **the stage's user-data block** at the console's index (`bind`, `user_value`) | `b0 space 0` (`USER_DATA_SPACE`) dword `rp.user_data + d` |
| descriptor table (slot s) | `Set*RootDescriptorTable` -> `State::set_table` | `Root::Table(heap address)` | its byte offset in the heap (`user_value`), or the offset of a copy made afresh (`State::tables`, `made`), into the user-data block | same block, one dword; then `ResourceDescriptorHeap[offset/32 + entry]` |
| root CBV (slot s) | `Set*RootConstantBufferView` -> `State::set_view` | `Root::View(address)` | `root_view_at` (find the host copy, refresh) then `Set*RootConstantBufferView(param, gpu)` | `b<s> space 1` (`ROOT_CBV_SPACE`); with `VICTORY_PORT_CBV` a raw `t<s>` |
| root SRV / UAV (slot s) | `Set*RootShaderResourceView` / `...UnorderedAccessView` | `Root::View(address)` | a one-view table in a dynamic slot (`root_srv_table`, `root_uav`) per draw, or a root descriptor with `VICTORY_ROOT_SRV_DIRECT=1` | `t<s>` / `u<s>` in space 1, plus the host word `USER_VIEW_BIAS` |
| static samplers | (none: part of the signature) | - | - | the console compiled them into code as **immediate sampler words**; the translator lists the ones **each program uses, in the order it meets them** (`lower.rs` `register_sampler`) and reads `s<n> space 0`, `n` that position (`shader.rs` `sampler_handle`); the host root signature declares that program's list (`pipeline\host.rs` `HostPipeline::new`) |
| table constant buffers (`VICTORY_ROOT_CONSTANTS=1/2`, **on in the installed settings**) | (part of a table) | - | a root CBV/SRV per register, or a table of views (`table_cbvs`, `table_cbv_rest`, `rootcb::root_split`) | `b<n>`/`t<n>` space 2, `n` the position in **that program's** list |

Our own words and views (**read** `emit\shader.rs`, `draw.rs` `host_word`, `memory_ready`,
`heap_buffers`): host words (`RootType::Other`: `USER_MEMORY_BASE`, `USER_VIEW_ADDRESS`(+1),
`USER_VIEW_BIAS`, `USER_ROOT_ADDRESS`(+1), `USER_DISPATCH_THREADS_X`, `USER_GROUP_BASE`) are placed
**after the console layout's own dwords** in the same user-data block (`lower.rs` `host_word`);
`t255` (`SLOT_STRIDES`), `t254` (`SLOT_MEMORY`) and `u253` (`SLOT_FAULTS`) are root descriptors in
space 1.

### 1.3 What in today's host root signature depends on the pipeline, not on the title's signature

All of it (**read** `pipeline\host.rs` `HostPipeline::new`):

1. **The user-data block per stage**: one root-constants parameter per stage, sized
   `user_data_dwords()` = the highest console index the program reads, rounded up to 4
   (`emit\mod.rs`). Two programs of one title root signature read different dwords, so their
   blocks differ in size, and the parameter's index depends on the stages present.
2. **Which root views exist**: only those the program reads (`root_cbvs`, `root_srvs`,
   `root_uavs`), in that order, so parameter numbers shift between pipelines.
3. **The host words**: placed after the console's dwords, per program.
4. **Static samplers**: per program, positional.
5. **`VICTORY_ROOT_CONSTANTS`**: a root view per table constant buffer the program reads,
   numbered by the program, split by the 64-dword room left (`rootcb::root_split`).
6. **`VICTORY_PORT_CBV`**: changes CBV to raw SRV reads (a global switch, not per pipeline: it
   only changes the kind of a parameter).
7. Ours (`t255`, `t254`, `u253`): present only where the program reads them.

So a title root argument has no host parameter until the next draw's pipeline is known, and
every pipeline change that changes the host root signature drops the host's root arguments
(**derived**); `bind` therefore writes the whole block, every root view and every table each
draw (**read** `bind`: `SetGraphicsRoot32BitConstants(param, dwords, ..)` unconditionally for
compute, filtered for graphics only by `VICTORY_SAME_STATE`).

## 2. The fixed layout

One host root signature per (title root signature blob, the global switches below), made from
the deserialized title description alone. Each title parameter `i` gets its own host
parameter(s); the translator addresses title data **by slot**, never by the console's SGPR
position.

| title parameter `i` | host parameter | dwords | shader reads |
|---|---|---|---|
| 32-bit constants, n values | root constants `b<i> space 3` (`TITLE_ROOT_SPACE`), n values, the title's visibility | n | dword `d` of `b<i> space 3` |
| descriptor table (any ranges) | root constants `b<i> space 3`, 1 value: the table's byte offset in its heap (as today's user-data value) | 1 | dword 0 of `b<i> space 3` |
| root CBV | root CBV `b<i> space 1` (raw root SRV `t<i>` with `VICTORY_PORT_CBV=1`) | 2 | as today |
| root SRV | one-view table `t<i> space 1` (root SRV with `VICTORY_ROOT_SRV_DIRECT=1`) | 1 (2) | as today |
| root UAV | one-view table `u<i> space 1` (root UAV with `VICTORY_ROOT_SRV_DIRECT=1`) | 1 (2) | as today |
| static samplers | none in the host signature: each distinct immediate sampler the programs use becomes a **heap sampler** in a reserved block at the top of every host sampler heap, and the program reads its index from a host word (`USER_SAMPLER`) | 0 | `SamplerDescriptorHeap[word]` |
| ours: host words | root constants `b0 space 4` (first stage: vertex, mesh or compute) and `b1 space 4` (pixel), visibility all; size fixed per signature (below) | 2 x w | `HOST_WORD_SPACE` |
| ours: `t255` strides, `t254` memory directory, `u253` faults | root SRV, SRV, UAV in space 1 | 2 each | as today |

- **Our words live in parameters of their own** (space 4), so no title call can touch them,
  and they are written only when the pipeline's need changes their value (**derived**).
- **Stage visibility**: the title's own visibility is kept on its parameters; D3D12 checks at
  pipeline creation that a stage reads only what it sees, so a mismatch is a refused pipeline,
  made again with today's layout and counted (reason "host refused the pipeline"; the test
  `programs_of_the_title_roots_form_make_pipelines_with_the_fixed_signature` shows the refusal). Host words: visibility all, one register per stage (b0, b1),
  so the vertex/mesh and pixel programs never share words. **Derived** from the D3D12 rules.
- **The 64-dword limit**: title cost = sum of the table above. Ours in order of priority:
  host words of at least 4 dwords per stage, `t255` (2), `t254` + `u253` (4); host words then take
  what is left up to 16 per stage. All of it a pure function of the title description
  (`rootlayout::Layout::new`). If the title's own parameters alone exceed 64 - 8 (graphics) or
  64 - 4 (compute), the signature has no fixed layout and all its pipelines take today's path,
  counted (reason "no room").
- **What a pipeline may want that the layout cannot give** (each a fallback to today's path,
  translated in today's form, counted by reason in the log): a program reading a slot the title
  signature lacks or of another kind ("slot"), a constant past the parameter's count
  ("constant"), more host words than its block ("host words"), our `t255`/`t254`/`u253` left out
  for room ("ours"), more distinct immediate samplers than the reserved block or a title sampler
  heap that leaves no room ("samplers"), a blob that does not deserialize ("blob"), no root
  signature in the pipeline's description ("none"), a program translated with table constant
  buffers (impossible: see below).
- **`VICTORY_ROOT_CONSTANTS` is off under `VICTORY_TITLE_ROOTS=1`** (the translator answers
  form 0): its registers are numbered per program and its root views need room per program, so
  they cannot be fixed by the signature (**derived** from 1.3 item 5). A layout with a root view
  for every constant buffer range of every table would be fixed, but the title's ranges are not
  counted yet (below) and most would not fit 64 dwords (**assumed**). Consequence for the A/B: the
  installed settings have `VICTORY_ROOT_CONSTANTS=1`, so a title-roots run makes tables holding a
  constant buffer afresh again (the pre-`ROOT_CONSTANTS` cost). The A/B must compare against a run
  with `VICTORY_ROOT_CONSTANTS=0` too, or the root-layout gain is hidden under that loss.

### 2.1 What a title call becomes

- `Set*Root32BitConstant(s)(i, ...)`, `Set*RootDescriptorTable(i, ...)`, `Set*Root*View(i, ...)`:
  stored in `State` as today and marked changed. At the next draw `bind` sends, for each title
  parameter the pipeline's layout has, only what differs from what this host list was last sent
  **under this host root signature** (`State::sent`); the host root signature is set only when it
  changes, and that clears `sent`. This is the brief's first step: the same calls, far fewer
  of them; the call is not yet made at the title's call, because (a) a table's value can be the
  offset of a copy `State::tables` makes at the draw (P3) and (b) root views are found and
  refreshed per list at the draw (P1). Both are other preconditions.
- Root SRVs/UAVs as one-view tables keep their per-draw dynamic descriptor (`root_srv_table`,
  `root_uav`: P1's refresh and write registration live there); only the host call is filtered.
- `Set*RootSignature` is written down (both with and without the stream) so `State` knows the
  title's signature; it is used to count, and to drop held arguments of another signature
  (D3D12's rule: a new signature invalidates them; the title sets them again).

### 2.2 Keys

- Translations: the shader store key gets `VICTORY_TITLE_ROOTS=1` (only when on, as
  `VICTORY_PORT_CBV` does in `shader_cache::build`), so the installed stores stay as they are and
  both live side by side. A shader may need both forms in one run (a fallback pipeline): the
  translation mode is a thread-local of the translator (`with_title_roots`) and the store has a
  key for each form.
- Pipelines: the library names a pipeline by its host root signature's blob
  (`library::name(.., &root_blob, ..)`), which differs between the two layouts, so its entries
  are distinct without a new key (**read** `pipeline\host.rs` calls of `library::name`).
- Warm: the book (`known-pipelines.bin`) does not hold root signatures (**read** `known.rs`), so
  `victory-warm` cannot make title-roots pipelines from it. Under the switch the book also writes
  `known-roots.bin` (blob by hash) and a pipeline key -> blob hash line; warm reads it when the
  switch is on. A book run with the switch is therefore needed before the warm step (section 4).

## 3. What could be counted without a run

- **Title root signatures: not counted.** No past log names them: `root::create` logs at debug
  (size only), and the runs under `%LOCALAPPDATA%\DexNom Runtime\bench` log at info (**read**:
  `20261127-130735-tg-lod05\run.log` has 3,478 "shader translated" lines and no root signature
  line). The book does not keep them. The shader store holds per program which slots, kinds and
  constant dwords it reads (`UserData`), a lower bound on each signature, but not which signature
  a program belongs to; reading the whole store was not done (it is large and the machine is
  shared). So **whether every title signature fits 64 dwords in this layout is not known**; the
  new code logs each signature once at creation under the switch (parameters, dword cost, host
  words given, or the reason it has no layout) and counts per frame.
- **The title's sampler heap size: not known** (logged at debug). The reserved block (128 slots
  at the top of the 2,048) is taken only where the title's heap leaves room; else pipelines with
  immediate samplers fall back, counted.
- **Assumed**: the console's 64-dword root limit is the same as the PC's (the title's
  signatures are serialized by the host's d3d12.dll, which refuses more than 64 dwords; a title
  signature that failed there would have failed on our device today too).

## 4. What was built (`fast/rootlayout`)

- `victory-shader`: `title_roots()` / `with_title_roots(on, f)` (a thread-local form of the
  translation), `USER_SAMPLER` (0x108), `TITLE_ROOT_SPACE` (3), `HOST_WORD_SPACE` (4),
  `host_word_register`. In that form `lower.rs` `user` reads `b<slot> space 3` dword `d`
  (constant buffers of exactly the bytes read: 4 for a table), `host_word` numbers our words from
  0 in `b0`/`b1 space 4`, and every immediate sampler (`sampler_at`, also inside the control-flow
  choices) is `SamplerDescriptorHeap[host word]`; no static sampler is declared.
  `table_constants_form()` answers 0 while `VICTORY_TITLE_ROOTS=1` is set. The fingerprint and
  the store key gain bytes only when the form or the switch is on.
- `victory-gpu` `rootlayout.rs`: `title_root` (the blob through the host's
  `D3D12CreateVersionedRootSignatureDeserializer`), `Layout::new` (the table of section 2),
  `Layout::fits` (the reasons), `fixed` (cache by the blob's BLAKE3: one `ID3D12RootSignature`
  per title signature), the heap-sampler block (`SAMPLER_FIRST` = 1,919 .. 2,046; title sampler
  heaps cut to 1,919 slots under the switch, or the block given up and counted if one is larger;
  our own 2,048-slot heap for lists that set none), `Sent` (what a host list has per fixed
  parameter), the counters and their per-frame line.
- `pipeline.rs` keeps the blob of the root signature a description names (graphics, compute,
  stream subobject 0), only under the switch; `Shader::translated_in(titled)` holds both forms;
  `make::Pending::with_root` keys a pipeline by its blob too; `HostPipeline::new(.., title_root)`
  takes the fixed layout when every stage's title-roots translation fits, else today's path with
  the reason counted (`fixed_for`).
- `draw.rs` `bind`: under a fixed layout the root signature is set only when it changes (that
  resets `State::sent`), and every host root call (title parameters, host words, root views,
  one-view tables, our `t255`/`t254`/`u253`) is sent only if it differs from what the host list
  was sent under that signature (`send_constants`, `send_view`); `VICTORY_SAME_STATE`'s filter is
  not used for such pipelines (it would have nothing left: the sent-filter is the same
  predicate for root arguments, per host list). Dispatches that write a host word themselves
  (`USER_DISPATCH_THREADS_X`) forget it in `sent`.
- `known.rs`: under the switch the book writes `known-roots.bin` (pipeline key -> the title
  signature's blob) and `victory warm` passes that blob to `HostPipeline::new`.
- **Not done**: the call is still made at the next bind, not at the title's call (2.1);
  `Set*RootSignature` stays ignored (the pipeline names its signature; held arguments behave as
  today); the switch cannot alternate inside a run (below).

## 5. The runs that remain (for the parent session, when benchmark runs are allowed again)

The switch **cannot alternate in one run** (`VICTORY_AB`): it is read once (`OnceLock`) and decides
the form of every translation, the cut of every host sampler heap made, the shader store key and
the pipelines' keys. So the A/B is two runs, both of the opening cutscene, with the same settings
otherwise.

1. **Book run** (records the root signatures the warm step needs; picture not judged):
   `VICTORY_TITLE_ROOTS=1 VICTORY_PIPELINE_BOOK=1` plus the installed settings, the opening
   cutscene once. It writes `known-roots.bin` and keys of its own into the cache folder's
   `pipelines\` (the installed shader store gets a set under a key of its own; the pipeline
   library gets entries named by the fixed signatures' blobs, beside the installed ones). If the
   installed cache must stay byte-for-byte as it is, set `VICTORY_CACHE_DIR` to a copy-free folder
   of its own for both runs and the warm step (the texture and unpacked stores are then rebuilt:
   slower first run).
2. **Warm**: `victory-warm.exe --jobs 4 --used` with `VICTORY_TITLE_ROOTS=1` in the environment (the
   new key: every pipeline the book run used; about 7 minutes for the installed key, more here
   since both forms of a fallback pipeline's shaders may be translated).
3. **Measured run A**: installed settings with `VICTORY_ROOT_CONSTANTS=0` (the switch forces
   that form; without this run the root-layout change is mixed with the loss of
   `ROOT_CONSTANTS`). **Run B**: the same with `VICTORY_TITLE_ROOTS=1`. Both with
   `VICTORY_CAPTURE` frames at the same cutscene times for the picture check
   (`emulator-picture-check`: judge saved frames, not the harness's `world.png`).
4. **Read in the logs** (per frame, `root arguments per frame (VICTORY_TITLE_ROOTS ..)`):
   title root arguments set; host calls in binds (constants, views and one-view tables, root
   signatures); left out as unchanged; binds with fixed layouts against per-pipeline ones; and
   once per run the pipelines kept per-pipeline by reason (`slot`, `constant`, `host words`,
   `ours`, `samplers`, `no room`, `blob`, `no root signature named`, `no title-roots
   translation`, `host refused the signature`, `host refused the pipeline`). Also: one `title root signature: fixed host
   layout` (or `no fixed host layout`) line per title signature, which answers section 3's open
   count (how many signatures, their dwords, whether any lacks room), and any `title sampler heap
   reaches our block` warning. Compare A and B: `host state given to lists` (samestate) and
   `listcost` lines, the list threads' ms, and frame times; host constants calls should fall
   from the order of 8,000 a frame towards the number of title constant sets.
5. **Picture**: B's saved frames against A's at the same times; a wrong word shows as wrong
   geometry or colours, a wrong heap sampler as wrong filtering or wrapping.

## 6. First runs (2026-11-27, interim; binary `00f5fe668` staged at `bench\rootlayout-exe`, caches of its own)

- `rl-bookB` (switch on, fresh cache): 40 title root signatures met, **every one with a fixed
  layout**, no pipeline kept per-pipeline. **Device hung** (0x887A0006) at 198 s.
- `rl-bookA` (switch off, fresh cache): normal end, no removal.
- `rl-runA` / `rl-runB` (warmed; `VICTORY_ROOT_CONSTANTS=0`; frames saved): B met **64 title
  signatures, all fixed** (title dwords 0-10, no root CBV or UAV parameters, up to 24 static
  samplers each), 0 pipelines kept per-pipeline, and **hung again** at 183 s. Neither run is clean:
  both still made pipelines in the world (0.3-8 draws a frame "being made"), and A's driver
  background threads took 156 ms a frame.
- `rl-runB-resend` (`VICTORY_TITLE_ROOTS_RESEND=1`: every argument sent at every bind): hung at 74 s,
  so **the sent-filter is not the cause**; the layout is.
- Root arguments per frame in the world (median of the per-second lines), A -> B: title sets
  17,700 -> 18,195; host constants calls 8,402 -> 14,355; views and one-view tables 5,536 -> 2,591;
  root signatures 1,363 -> 581; left out as unchanged 0 -> 15,079. Total host root calls
  15,301 -> 17,527: one call per title parameter costs more calls than one block per stage, even
  with the filter.
- Picture (`picruns.py`, sheet looked at): **B is wrong**: characters' faces and skin black, and a
  credits card with letters missing; A's same shots are normal.
- **Cause found** (by reading, after the runs): a title table is one host parameter shared by the
  vertex/mesh and pixel stages, but `State::tables` makes a copy per stage as long as that stage
  reads, so the pixel stage's offset (sent last) is what the vertex/mesh stage reads: past the end
  of a shorter copy, into other tables' slots. Fixed in `e7070b637`: a pixel program reads its
  tables from `b<i> space 5`, a host parameter of its own (store key "title-roots form 2").
  Unit and device tests pass; **not yet run on the title**.

## 7. Second turn of runs (2026-11-27 evening): what each run is for

Binary `a2056ba82` (diag, `--features diagnostics`), staged at `bench\rootlayout-exe\victory.exe`
(built 20:06), cache `bench\rootlayout-exe\cache-b` (the A book merged into it: the pipelines of
both layouts are in its book and early list). It carries, over the first turn's binary:
`e7070b637` (a pixel program's table offsets in a parameter of their own: the fix for the hang
and the black faces) and `a2056ba82` (`VICTORY_AB` can alternate `VICTORY_TITLE_ROOTS` in one run;
host word calls counted apart).

1. **Warm step** (`victory.exe warm --jobs 4 --used`, environment as the runs, with
   `VICTORY_AB=8,VICTORY_TITLE_ROOTS`): builds both layouts' pipelines into the library and fills
   the staged binary's driver cache, so the run after it has no "being made" drop and no driver
   recompiling.
2. **`rl-ab1`**: the opening cutscene, `VICTORY_AB=8,VICTORY_TITLE_ROOTS` (8 s phases, the switch on
   in the odd phases), `VICTORY_ROOT_CONSTANTS=0` (as both layouts need), frames saved every 8th
   world frame. For: (1) no hang and the right picture with the fixed layout, frames of the on
   phases against the off phases; (2) host root calls a frame, on against off, with host words
   apart; (3) frame time, list threads and submitting thread by phase.

## 8. Where it stands (parked for a restart of the PC, 2026-11-27 ~20:40)

- **Branch** `fast/rootlayout`, head after this note's commit. Code is complete and tested by
  unit/device tests (`victory-shader` 309, `victory-gpu` 681 at `5552f53b5`; the later changes
  re-ran their own tests: rootlayout, known, pipeline, title_roots). Not yet proven on the title:
  the table fix `e7070b637` and the in-run A/B `a2056ba82`.
- **Run budget of this turn: 5; used 0 title runs.** One warm step ran to its end before the
  restart (`warmAB.txt`: 2,243 pipelines of both layouts made, 6 without a host pipeline, all
  put in the library); the restart may empty the driver's cache, so it is run again first. Runs of the first turn (6, all used): `rl-bookB` (hung), `rl-bookA`, `rl-runA`,
  `rl-runB` (hung, black faces), `rl-runB-resend` (hung): section 6.
- **Artefacts** (all under `%LOCALAPPDATA%\DexNom Runtime\bench\`): run folders
  `20261127-145534-rl-bookB`, `20261127-151418-rl-bookA`, `20261127-164311-rl-runA`,
  `20261127-170001-rl-runB`, `20261127-170515-rl-runB-resend`; staged binary, caches, frames and
  scripts in `rootlayout-exe\`: `victory.exe` (built 20:06 from `a2056ba82`), `cache-a\`,
  `cache-b\` (the A book merged in: 83,561 pipelines and 2,206 early keys added), `frames-a\`,
  `frames-b\` (first turn's A and B frames; B's show the black faces), `frames-b2\` (empty in the
  world), `sheet-runs.png` (A row over B row), `warm.py` (the warm step with exactly the
  environment `bench.py` gives a run: `python warm.py <cache dir> KEY=VALUE...`), the console
  outputs `bookA/B.txt`, `runA/B/B2.txt`, `warmA/B/AB.txt`.
- **Next, in order** (the restart empties the driver's caches, so the warm step first):
  1. Warm step for both layouts (it goes on where it stopped):
     `python tools/bench/cargo_slot.py --all -- python "<bench>\rootlayout-exe\warm.py" "<bench>\rootlayout-exe\cache-b" "VICTORY_AB=8,VICTORY_TITLE_ROOTS" VICTORY_ROOT_CONSTANTS=0`
     (from the worktree; `<bench>` = `%LOCALAPPDATA%\DexNom Runtime\bench`).
  2. `rl-ab1`: `python tools/bench/cargo_slot.py --all -- python tools/bench/bench.py run --label rl-ab1 --console series-s --exe "<bench>\rootlayout-exe\victory.exe" --env "VICTORY_CACHE_DIR=<bench>\rootlayout-exe\cache-b" --env VICTORY_ROOT_CONSTANTS=0 --env "VICTORY_AB=8,VICTORY_TITLE_ROOTS" --env "VICTORY_CAPTURE=<bench>\rootlayout-exe\frames-ab1" --env VICTORY_CAPTURE_WORLD=1 --note "rootlayout in-run A/B (a2056ba82)"`.
     Read: a hang (time, last lines, the DRED list); `grep "being made"` (must be none in the
     world); `driver background threads` in `summary.txt` (< ~100 for times);
     `python tools/bench/picdiff.py --run <run> --frames <frames-ab1> --sheets <folder>` and look
     at the sheets (faces, credit text); the `root arguments per frame` lines split by the
     `VICTORY_AB` phase lines (on: odd phases); `tools/bench/abphases.py` for frame, list-thread
     and submitting-thread times by phase.
  3. If it hangs or faces are black again: the parent's lead, that material constants point into
     the title's write-combined material heap (`+0x2d00000` of the graphics buffer) and must be
     read where the old path read them; compare a black-face draw's root views and table
     offsets between the layouts (`VICTORY_D3D12_DRED=1` for one run names the commands).
- **Open questions to answer from `rl-ab1`** (from the parent): (2) host root calls on against off,
  and the rise. Known reason for the rise (`rl-runA`/`rl-runB`): one host call per title
  parameter and per stage's host words, where today's layout writes one block per stage; the
  new counter splits host words out. The fix if it is the words: one block per stage holding
  the title's parameters packed (offsets from the title signature, so a translation per
  signature) and the host words after them: one call per stage when anything changed.
  (4) P4: the fixed layout does not settle it; root CBVs stay root CBVs (256-byte rule) or raw
  root SRVs with `VICTORY_PORT_CBV`, and table constant buffers go through the heap because
  `VICTORY_ROOT_CONSTANTS` is off under the switch; a fixed root view per CBV range of the title's
  tables (ranges are in the blob) is the way to have both.

## 9. After the restart

- Warm step `warmAB2.txt`: 4,116 pipelines of both layouts made and put in the library.
- **`rl-ab1`** (`20261127-212531-rl-ab1`, run 1 of 5): `VICTORY_AB=8,VICTORY_TITLE_ROOTS`.
  **Picture right**: in the switch-on phases faces are lit and the credits text is whole, as in
  the off phases (sheets `rootlayout-exe\sheets-ab1\sheet-bits0.png` / `-bits1.png`): the table
  fix `e7070b637` cured the black faces. **Still hung**: removed (0x887A0005) at 02:27:56 UTC,
  6 s into phase 17 (switch on), about 92 s after world entry; breadcrumbs empty. Not a time result:
  15 "being made" lines in the world, driver background 97-106 ms a frame.
  GPU upload heap line: `windows of title memory in the card's memory (GPU upload heap): 2 first,
  1 when the shared memory is full wanted=1 supported=true`.
- Ruled out by reading since: the root SRV views (biased only for root UAVs; no title signature
  has a UAV parameter), the sent-filter (`rl-runB-resend`).
- **`rl-dred1`** (run 2 of 5), next: `VICTORY_TITLE_ROOTS=1` alone (no A/B: reaches the hang
  sooner), `VICTORY_D3D12_DRED=1` (markers: the report names the command and pipeline the card
  stopped in). For: which draw hangs, so its shaders' two translations can be compared.
- **`rl-dred1`** (`20261127-213105-rl-dred1`, run 2 of 5): switch on, full DRED. **Ran to its end
  (243 s) without a hang**, frames at 115 ms (twice `rl-ab1`'s): the first switch-on run of five
  that did not hang. The fault depends on timing (or was missed by chance in one run).
- **Root calls, on against off, from `rl-ab1`** (medians of the per-second lines in the world,
  labelled by the phase when printed): title sets 16,940 / 17,232; host constants calls 13,940
  (836 of them host words) / 8,187; views and one-view tables 2,370 / 4,839; root signatures 564 /
  1,299; left out as unchanged 12,512 / 0; **total 17,363 / 14,906**. With the switch the host gets
  about one call per root argument the title sets (17,363 against 16,940): a direct forward.
  Today's layout packs the constants into one block per stage per bind but sends views, tables and
  root signatures at every bind. The rise is all constants; whether the smaller calls cost more
  time is not measured yet (no clean run).

## 10. Hand-over (2026-11-27 ~22:00, Opus; one hour on the hang without its cause)

**Works** (by runs): every title root signature (64) gets a fixed layout, no pipeline falls
back; the picture with the switch on is right since `e7070b637` (faces, credits text: `rl-ab1`
sheets); `VICTORY_AB` alternates the switch in one run; counters as above.

**Does not work**: the card hangs (TDR, 0x887A0005/0006) with the switch on: `rl-bookB` (198 s),
`rl-runB` (183 s), `rl-runB-resend` (74 s), `rl-ab1` (150 s, in an on phase) — before and after the
table fix; not in `rl-dred1` (full DRED, frames twice as long). Never with the switch off
(`rl-bookA`, `rl-runA`, the off phases of `rl-ab1`).

**Ruled out**: the sent-filter (`rl-runB-resend` hangs with every argument sent every bind); the
shared table offset (fixed; picture right, hang stays); root SRV views shared between stages (biased
only for root UAVs, the title has none); a heap-sampler index past the heap (clamped to 2,047 in
`shader.rs` `heap_handle_at`); the sampler block taken by a title heap (no warning in any run); the
three compute pipelines the host refuses (refused in every run of every binary).

**Left to look at**, in my order of likelihood:
1. Heap samplers (immediate samplers moved from static samplers into slots 1,919-2,046 of every
   host sampler heap, written from pipeline workers by `rootlayout::sampler_slot` with
   `CreateSampler` into heaps the card may be reading, and the descriptors built from
   `StaticSampler` in `rootlayout::write_sampler`). Test: register every sampler before the
   world (e.g. at library load) or build the block once into a heap of ours; or a build with the
   fixed layout but static samplers per pipeline (root signature then per (title signature,
   sampler set)) to see whether the hang goes.
2. Something the fixed layout leaves different per draw that a slower frame hides: compare one
   hung list's draws between the layouts with `VICTORY_D3D12_DRED=1` and a capture of the frame
   (`replay` tooling), or GPU-based validation (`VICTORY_D3D12_DEBUG=1 VICTORY_D3D12_GBV=1`) on a
   switch-on run, slow but it names out-of-range descriptors.
3. The library does not load some fixed-layout pipelines (`the library did not load it: The
   parameter is incorrect`, 9 in `rl-ab1`, 6 of them mesh): they are made in the run, which is
   why runs still log "being made" after the warm step. Not the hang's cause as far as seen, but
   it keeps every switch-on run from being a time result.

**Not answered**: (3) times by phase (no clean run: `rl-ab1` has "being made" lines, driver
background 97-106 ms and the hang). (4) P4 by reading: the fixed layout does not settle it;
root CBVs stay root CBVs (256-byte rule) or raw root SRVs with `VICTORY_PORT_CBV`; table constant
buffers go through the heap (`VICTORY_ROOT_CONSTANTS` is off under the switch because its
registers are per program). The title's tables' CBV ranges are in the blob; a fixed root view per
CBV range would put them in the layout, room permitting (title signatures use at most 10 of 64
dwords).

**Artefacts**: section 8's list, plus run folders `20261127-212531-rl-ab1` (with `clean.log`),
`20261127-213105-rl-dred1`; `rootlayout-exe\frames-ab1\`, `sheets-ab1\`, `warmAB2.txt`, `ab1.txt`,
`dred1.txt`. Binary `a2056ba82` staged; `cache-b` warmed for both layouts (fingerprint after the
restart). Runs of this turn used: 2 of 5 (plus the warm step).

## 11. Second agent (Fable, 2026-11-27 night): the reading before any run

No title run yet (the turn is another agent's). Words as in the head of this note.

### 11.1 The five switch-on runs are two different faults

| run | binary | removal reason | removed-device data | driver errors in the System log (`nvlddmkm` id 153) |
|---|---|---|---|---|
| `rl-bookB` | before the table fix | 0x887A0006 (hung) | (not printed) | 842 between 14:56 and 14:58 |
| `rl-runB` | before the table fix | 0x887A0006 (hung) | list 16 stopped at command 32 of 43, the lists after it not started | 54 between 17:00 and 17:02 |
| `rl-runB-resend` | before the table fix | 0x887A0006 (hung) | list 4 stopped at 95 of 200 | 30 between 17:05 and 17:06 |
| `rl-ab1` | `a2056ba82`, with the fix | **0x887A0005** (removed) | **no breadcrumb node at all, no fault address** | **none** |
| `rl-dred1` | `a2056ba82`, with the fix | none (ran to its end) | - | none |

- **Read** in the run logs (`host GPU device removed` lines) and **measured** in the System event log
  (`Get-WinEvent`, provider `nvlddmkm`, 2026-11-27 14:00 to 2026-11-28 01:00: 926 events, every one
  inside one of the three runs before the fix; none in `rl-bookA`, `rl-runA`, `rl-ab1`, `rl-dred1`).
  No event of any provider in System or Application between 21:24 and 21:31 (`rl-ab1`), no error
  report, no live kernel dump.
- So the three hangs before `e7070b637` are GPU faults the driver logged, starting before the world
  (in `rl-bookB` 30 s after the start), which is what a vertex or mesh stage reading past its copy of
  a table does. **The table fix ended them**: two runs after it have no driver error at all
  (**derived**: 926 events in three runs before, 0 in two after).
- **The fault left is one removal in two runs**, of another kind: reason 0x887A0005, the
  removed-device data empty (`rl-runB`'s had a node for every list, so the data works on this card with
  these settings), the driver silent, the submitting thread 1.5 ms into preparing a submission with nothing
  of ours running on the card. A removal with no stopped list, no fault address and no driver event
  did not come from a command the card ran; it came from the runtime or the driver's user-mode side
  refusing something (**derived**; which call, the logs do not say: `GetDeviceRemovedReason` gives
  the same code as the failing calls, and without the debug layer nothing names the cause).
- Of 126 run folders of 2026-11-27/28 under `bench\`, the four above are the only ones with a removal
  (**measured**: `grep` of every `run.log`), so it belongs to the switch or to what only `rl-ab1` did
  (the in-run alternation: two host pipelines per title pipeline, both layouts' pipelines alive).

### 11.2 Per suspect: what the code does

1. **A table offset past its heap, a stage reading another stage's copy.** `HostPipeline::build`
   makes at most two stages (vertex or mesh, pixel) or one compute stage (`pipeline\host.rs`
   `stages`): no third stage shares `b<i> space 3` or the host words `b0 space 4`. The rectangle
   geometry stage is ours and reads no root parameter. **Cannot happen** (read); and the driver
   logged no fault after the fix.
2. **A root argument left unset.** `bind` sets the host root signature only when its pointer
   differs and then empties `State::sent` (`Sent::reset`), so everything a stage reads is sent
   again: title constants and table offsets per slot the stage reads (`fixed_words`), the host
   words as one block, root views through `send_view` (never skipped for value 0). Parameters no
   stage of the pipeline reads stay unset or stale; the card never reads them. Every writer of root
   arguments outside `bind` was read (`grep` of every `Set*Root*` in the crate): on title lists only
   `dispatch` (`USER_DISPATCH_THREADS_X`, forgets the word in `sent`), the split indirect dispatch
   (`USER_GROUP_BASE` set to 65,535 and back to 0, the value `bind` sent), and our compute passes
   (`ambient`, `lightprobe`, the indirect clamp), which zero `host_roots[1]` and so empty `sent`
   at the next bind. `State::replay` (a new host list) zeroes both. **Cannot happen** (read).
3. **A constants call past its parameter.** `send_constants` sends `first + n <= values.len()`, and
   the three callers pass exactly the parameter's count (`Constants(n)` cut to the layout's `n`, 1
   for a table, the layout's host word count). `compute_word` takes parameter and index from the
   stage of the pipeline it was bound with. **Cannot happen** (read).
4. **The sampler heap.** (a) Every host sampler heap is 2,048 slots and gets our block at its making
   (`descriptor\host.rs`), the index is clamped to 2,047 in the shader; (b) `SAMPLERS.heaps` keeps
   every heap alive for ever, so none is released under a list; (c) a list without a title sampler
   heap gets ours when a fixed pipeline with immediate samplers binds. **One hole found by
   reading**: the test was `self.heaps[1] == 0`, the *second place* empty, not "no sampler heap
   with a host heap"; a list whose title sampler heap had no host heap, or stood alone in the first
   place with a fallback, would draw with the fixed layout and no sampler heap or the fallback's
   one slot. Not seen in a run (nothing logs it). **Closed** in this commit: the test is now whether
   the host list has a whole sampler heap (the title's host heap or ours), and a draw that can get
   none is dropped and said once.
5. **Heap samplers written from pipeline workers into heaps the card reads** (the first agent's
   first suspect). `sampler_slot` writes a *new* slot, which no pipeline reads until the one being
   made is ready, under one lock with heap creation. In `rl-ab1` the last pipeline made before the
   removal ended 13.8 s before it (the trail), and registration happens at the start of a
   pipeline's making: **no sampler was written in the 13 s before the removal** (derived from the
   trail; registrations themselves were not logged). Unlikely as the trigger; taken away anyway
   (11.3).
6. **A heap, pipeline or root signature released while in use.** Fixed root signatures live in
   `FIXED` for ever; a host pipeline holds a clone and the list holds pipeline and root
   (`bind_pipeline`); sampler heaps as in 4. Under the alternation a title pipeline has two host
   pipelines, each held by the lists that bound it. **Nothing new is released under the switch**
   (read), so no release switch was built.
7. **The alternation itself** (`rl-ab1` only). A list translated across a phase change binds both
   layouts; `bind` handles that by the root signature's pointer. Draw entry points look the
   pipeline up twice (`prepare`, then `drew`; `completes_rects`), so one draw per thread at a phase
   change may run its after-work with the other layout's object: a wrong decision for one draw,
   no invalid call (the dispatch paths use one look-up). **Can happen, cannot remove the device**
   (read).
8. **Memory.** `rl-ab1` peaked at 45.3 of 51.1 GB commit, 7.5 GB of the card's 11.3 GB budget and
   7.2 GB spilled into shared memory; `rl-runA` (switch off, no removal) reached 49.5 of 50.5 GB.
   Both layouts' pipelines alive is more driver memory in `rl-ab1` than in any other run. **Not
   excluded**; 0x887A0005 without a fault is also what a failed allocation inside the driver's
   user-mode side gives. The removal report now says the device state the runtime names, which is
   "unknown" for such a removal and "hung", "fault" or "page fault" for one the card caused.

### 11.3 What the next binary carries (all under `VICTORY_TITLE_ROOTS`, nothing changes without it)

- **Removal report**: the device state of the removed-device data (`GetDeviceState`: hung, fault,
  page fault, unknown), "no page fault address" said, and a line of the fixed layouts: sampler
  mode, heap samplers known and how many were written into live heaps in the run and how long ago,
  host sampler heaps, title signatures, whether the layouts were in use at that moment.
- **`VICTORY_TITLE_ROOTS_SAMPLERS`** takes the sampler suspects away one at a time in one binary:
  - unset (**early**, the default now): the samplers earlier runs met are kept in
    `pipelines\known-samplers.bin` and written into every host sampler heap at its making; a
    warmed run writes none into a live heap, and each one it still registers is logged.
  - `late`: as `rl-ab1` had it (registered on first use from the worker).
  - `static`: the fixed layout's parameters with the pipeline's own static samplers, no heap
    samplers (a third form of the translations, a store key and library names of its own; needs
    a warm step of its own, no book run: 13.3). For the case that early registration does not end the fault.
- **The sampler heap test of 11.2 item 4.**
- **`VICTORY_TITLE_ROOTS_RESEND=1`** stays (every argument at every bind).

### 11.4 The pipelines compiled in warmed runs ("The parameter is incorrect")

- `LoadPipeline` answers `E_INVALIDARG` for a name the library does not hold as well as for a
  description that differs (`library.rs` `pipeline`): the nine lines of `rl-ab1` are **pipelines the
  library never had**, not refused loads. Every warmed run of both layouts has them: `made=` in the
  last `host pipeline library saved` line is 42 in `rl-runA` (switch off), 29 in `rl-runB`, 24 in
  `rl-dred1`, 6 in `rl-ab1` at its last save (**read**).
- Why the warm step misses them: it makes the keys of `early-pipelines.txt` (`victory warm --used`),
  the keys earlier runs *drew with*. A title pipeline has **one key per layout** (`Pending::with_root`
  hashes the title signature's blob in), so a pipeline drawn only in runs or phases of one layout
  was made in that layout alone; and `cache-b` is a cache of this branch with two or three runs
  behind it (4,153 keys, about 2,070 title pipelines), where the installed cache has the keys of
  many runs (3,254, all per-pipeline keys). **Derived** from the code and the two files; that each
  of the nine was absent from the early list is not proven for the nine themselves (the trail names
  shaders, not keys): the next binary logs, for every pipeline a run compiles, its key, its layout
  and whether the early list had it.
- **Built**: `victory warm --used` under the switch takes, for every title pipeline an earlier run
  drew with in either layout, the forms the run will bind by (both under `VICTORY_AB`, the fixed one
  under the switch alone), found in the book as entries equal but for the key (`known::forms`), and
  adds their keys to the early list so the run starts them at creation. With the installed cache's
  early keys merged into `cache-b`'s list first (a text merge into this branch's cache; the installed
  file is only read), the warm step covers what every earlier run of any branch drew.

### 11.5 P4 by reading: a root view per constant buffer range

- **Measured** from `cache-b\pipelines\known-roots.bin` (83,561 pipelines, **92 distinct title
  root signatures**, all version 1.1; a parser of the RTS0 part, in the scratchpad, not in the
  repository): every descriptor table range is one descriptor (8,143 SRV, 464 CBV, 316 UAV ranges
  in all); a signature has **0 to 17 constant buffer ranges** (none in 31 signatures, 1 in 13, 9 in
  13, 14 to 17 in 11), 0 to 24 static samplers, 0 to 9 parameters and 0 to 30 dwords of its own.
  No signature has a root CBV parameter; 30 have a root SRV and 16 a root UAV parameter (the 64
  signatures the runs met had no root UAV: the book holds every pipeline the title creates).
- A root view is 2 dwords. With the layout as built (title parameters, a pixel copy of each
  table's offset, host words at their least of 4 per stage, strides 2, memory and faults 4) the
  room left is 20 to 50 dwords: **every signature's constant buffer ranges fit as root views**,
  and the tightest keeps 6 dwords after them (3 more host words a stage).
- What it takes: (1) `rootlayout::title_root` keeps each table's ranges (kind, register,
  position in the table); `Layout::new` adds a root CBV, or a raw root SRV under
  `VICTORY_PORT_CBV`/form 2, per constant buffer range, registers `b<k>`/`t<k>` in a space of
  their own numbered by (parameter, position in the table), so the number is the signature's, not
  the program's; (2) the translator, in the title-roots form, reads a table's constant buffer at
  (slot, descriptor position) from that register instead of the heap (today's `table_cbvs` path
  numbers them per program: `rootcb.rs`), which is a new translation form and store key;
  (3) `bind` sends the view's address where the title's table has the buffer (`table_constant`,
  as `VICTORY_ROOT_CONSTANTS` does), filtered by `sent`; (4) the host words lose room: in the
  tightest signature 7 a stage instead of 16, and a program there with more than 7 distinct
  immediate samplers plus other words would fall back, unless the sampler slots are packed four
  to a word (a slot is 7 bits above `SAMPLER_FIRST`).
- The 256-byte rule stays for root CBVs (a console buffer on any 16 bytes); only the raw SRV form
  reads on any 4 bytes, so P4 proper needs the raw form here too.
- **Not built**: it is a third change of the translation form on top of two not yet proven on the
  title, and the cause of the removal is not in hand. Size by reading: about 250 lines in
  `rootlayout.rs`/`host.rs`/`draw.rs` and 100 in the translator, plus a book run and warm step.

## 12. The runs of the second agent's turn: what each is for (written before any of them)

Binary: `d80bb0210` (diag, `--features diagnostics`), staged at `bench\rootlayout-exe\victory.exe`
(the first agent's `a2056ba82` binary kept beside it as `victory-a2056ba82.exe`). Cache `cache-b`.
Every run with `--console series-s`, through `cargo_slot.py --all --`, `VICTORY_ROOT_CONSTANTS=0`
(both layouts need it), frames saved with `VICTORY_CAPTURE` and `VICTORY_CAPTURE_WORLD=1`.

**Not available on this PC: the debug layer.** `d3d12SDKLayers.dll` is not in `System32` (the Windows
optional feature "Graphics Tools" is not installed; **measured**: no such file there or under the
Windows Kits), so `VICTORY_D3D12_DEBUG=1` and `VICTORY_D3D12_GBV=1` give "no D3D12 debug layer" and
nothing else. Installing it is a change of the system and the user's to decide. The runs below
tell the suspects apart without it.

Before the runs (no title run):
1. The installed cache's early keys merged into `cache-b\pipelines\early-pipelines.txt` (the
   installed file only read), then the warm step with `VICTORY_AB=8,VICTORY_TITLE_ROOTS`: it makes
   both layouts' forms of every pipeline any earlier run drew with (11.4) and adds their keys to
   the early list. The translations and the library's names are unchanged by this binary (heap
   samplers stay the default form), so only the new pipelines are compiled. **Measured** with the
   merge done and `warm --used --plan` (no pipeline made): `cache-b`'s list 4,154 keys, the
   installed one 3,255, 2,210 shared, 5,199 together; 1,263 keys of other forms added; the warm
   fingerprint is the first agent's (`b207e8ab3e9e2a8b`, 4,116 made before); **2,299 to make**,
   about 20 minutes at the last warm step's rate. The list before the merge is kept as
   `rootlayout-exe\early-pipelines.before-merge.txt`.

The runs, in order; each later one only if the earlier ones leave its question open:
1. **`rl2-on1`**: `VICTORY_TITLE_ROOTS=1` alone, samplers early (the default). For: whether the
   removal comes without the alternation and with no sampler written into a live heap. A removal
   here now says the device state, the memory left and the sampler writes; none here is the
   second switch-on run of two without one (`rl-dred1`), with frames of normal length this time.
2. **`rl2-ab2`**: `VICTORY_AB=8,VICTORY_TITLE_ROOTS`, as `rl-ab1` but with this binary, `--stacks`
   for the time in `State::bind`. For: (a) whether the removal belongs to the alternation (both
   layouts' pipelines alive: the memory line at the removal tells); (b) if it runs clean, it is
   the measured run: frame time, list threads, submitting thread and host root calls by phase
   (`abphases.py`), pictures by `picdiff.py`.
3. If a removal comes with the device state "unknown", memory to spare and no late sampler:
   **`rl2-static`** (`VICTORY_TITLE_ROOTS=1 VICTORY_TITLE_ROOTS_SAMPLERS=static`, after its own warm
   step): the fixed layout without one heap sampler. A removal there clears the
   heap samplers; none in two runs points at them.
4. If a removal comes with little memory left: the same run with the per-pipeline layout's
   pipelines not made (`VICTORY_TITLE_ROOTS=1` alone is that already) against the alternation, to
   show the removal follows the memory and not the layout.

### 12.1 A third reading of `rl-ab1`: the PC changed at 20:42 (added before the turn)

- The restart of 20:42 turned Resizable BAR on. Before it every run logged `windows of title memory
  in the card's memory (GPU upload heap) ... supported=false` (`rl-runA`); since it the line says
  `supported=true` (**read** in the three title runs made on this PC since the restart: `rl-ab1`,
  `rl-dred1` and another branch's `20261127-222512-bh-check`). So `Host::window_buffer` now asks
  for windows in mapped card memory first, a path that never ran on this PC before; in all three
  runs it placed none (no `put in the card's memory` line, which the first success would print:
  each attempt was refused or failed, silently, and the shared memory took the window).
- The card's and the PC's shared memory were far from their budgets at the removal: 7.5 of 11.3 GB
  and 7.3 of 15.6 GB (**read**, the last `video memory as the system counts it` lines of `rl-ab1`).
- So "never with the switch off" rests on runs before the restart. Since it there are **three
  runs and one removal**: `rl-ab1` (alternation, removed), `rl-dred1` (switch on, whole), `bh-check`
  (no switch, whole). Whether 0x887A0005 belongs to the switch, to the alternation or to the PC
  since the restart is open, and every further title run of any branch tonight counts toward it:
  `grep "host GPU device removed"` over the new run folders before each of this turn's runs.
- `VICTORY_WINDOWS_VRAM=0` keeps the windows out of the card's memory altogether (the behaviour
  before the restart): the run to make if a removal comes back with the device state "unknown"
  and memory to spare, before the static-sampler run (it needs no book run or warm step).

## 13. P4 under the fixed layout: tables' constant buffers as raw root views (built, not run on the title)

Asked by the parent while the turn is elsewhere, because the owned buffer's end state needs it
(`ownbuffer.md`, stage 4: "a constant buffer becomes an address in `B`"). No title run. Not part of
the binary the fault runs use (`rl2-on1`, `rl2-ab2` run `d80bb0210`, staged before this; and in any
binary the two switches below are off unless set). Its own binary is `rootlayout-exe\p4\victory.exe`
and its own cache `rootlayout-exe\cache-p4` (the book of `cache-b` by hard links).

### 13.1 What it is

- **`VICTORY_TITLE_ROOTS_CBV=1`** (with `VICTORY_TITLE_ROOTS`; off by default; read once). A
  constant buffer a program reads out of a descriptor table at a fixed place, at offsets the code
  names, is read **as raw bytes through a root view of its own**: `t<n>` in space 6 for a vertex,
  mesh or compute program and in space 7 for a pixel program (`title_cbv_space`), `n` the position
  in the program's own list, 8 at most (`TITLE_CBV_MOST`; a ninth is read through the heap as
  before). The host signature made from the title's blob has a block of 8 raw root SRVs for each
  of the two stages, visible to every stage (`Layout::cbv_views`), fewer where the 64 dwords are
  short (they give way before the least host words; a program that reads more than the block
  keeps the per-pipeline layout, counted as "table constant buffers").
- **Why not a register per constant buffer range of the title's signature** (11.5's proposal, and
  what was built first): **the title's root signatures do not say where its programs read
  constant buffers.** Measured on the title's own pipelines (13.6, the first warm step): of the
  fixed-layout pipelines 202 of 242 in one worker and 140 of 160 in another had a program reading
  a constant buffer at a table descriptor for which the signature has no constant buffer range. One case
  in full (`VICTORY_TITLE_ROOTS_CBV_WHY` writes them): vertex program `e7aa1aa62089c50b` reads 12
  bytes of a constant buffer at **descriptor 178 of table 0**; its pipeline's signature has two
  tables and a single constant buffer range, at descriptor 6 of table 1. Pixel program
  `995ba081f7e2b0cd` reads constant buffers at descriptors 11 and 12 of table 1, where the
  signature has them at 2, 3 and 4. So a program's table layout is its own (compiled in: the
  load's offset from the table's address), the console does not check it against the pipeline's
  signature, and **nothing may be derived from the ranges of a title signature about what lies in
  a table** (this also bears on P3: a table's contents are what programs read and the title
  writes, not what the signature lists). The parameters' kinds and counts did hold in every run
  (11.2), so the fixed layout itself stands.
- **The translation form**: the title-roots form 2 with the translator's own form 2 of
  `VICTORY_ROOT_CONSTANTS` (`table_constants_raw`: raw dwords "from the 4 bytes they lie in"), which
  already existed for the per-pipeline layout; new are only the space by stage, the limit of 8,
  and that a read at an offset the program computes does not take a register here (a root view
  has no end: such a read stays in the heap, whose view has one, and its table keeps the
  constant's view). `table_constants_form()` answers 2 inside a title-roots translation with the
  sub-switch and 0 in every other translation under the switch, as before.
- **`bind`** sends the view through `State::table_constant`, as `VICTORY_ROOT_CONSTANTS` does,
  filtered by what the host list has under that signature (`sent`), and takes the table for its
  views alone (`TablePlan::rooted`: the table is not made again when only its constants changed).
  The address is found at the bind, from the table the title set: a table's constant buffer is not
  a root argument of the title's, so there is no call of the title's to forward it at.
- **`VICTORY_TITLE_ROOTS_CBV_PLACE=1`** (off by default; `opted!`, so `VICTORY_AB` can turn it on
  and off in one run with the same translations): the view is bound **at the title's bytes where
  a host buffer has them in place** (`shadow::find(..).in_place()`: renderer port 1's memory
  today), on any 4 bytes, with no copy; where the program reads past the title's view the copy
  stays (it is as long as the program reads). Off: always the list's copy, as form 2 binds it.
  **This is the hook for the owned buffer**: `State::table_constant` is the one place that decides
  the address; binding through `B`'s read path goes there, beside the in-place case.

### 13.2 What `VICTORY_PORT_CBV` (port 5) already does of this, by reading

- It reads constant buffers as raw bytes too, and with port 1 at the title's bytes in place on 16
  bytes; a root CBV becomes the raw root SRV `t<slot>` (the fixed layout follows:
  `Options::raw_cbvs`). But **a table's constant buffer stays in the heap**: on this card (no raw
  twins: `raw_views()` is 0) the table's slot itself is made a raw view of the bytes
  (`constants_in_slot`). So the constant buffer's address is a descriptor in a table: a table that
  holds a constant buffer is made afresh for every draw (6,230 of the 6,504 tables a frame in
  `rl-ab1`, which ran form 0), a descriptor written each time.
- The translator does not do both: with port 5 on, `table_constant_root` gives no register. The
  sub-switch is for runs with `VICTORY_PORT_CBV` unset (the installed settings and the `rl` runs
  have it unset; no title signature has a root CBV parameter, so port 5 has nothing else to give
  here).

### 13.3 Keys, the library and the warm step

- **Translations**: the shader store's key of a title-roots translation gets " table constants
  raw by stage" (and the set's key the same, so `victory warm` lists what it made under another
  fingerprint, `62f6224182328c84` here): a third set beside the per-pipeline one and the
  title-roots one; nothing of the other two is overwritten.
- **Pipeline keys do not change** (shaders, graphics state, the title signature's blob): the book
  (`known-pipelines.bin`, `known-roots.bin`) and the early list serve as they are. **No book run
  is needed, only a warm step.** (The same holds for `VICTORY_TITLE_ROOTS_SAMPLERS=static`: 11.3
  and 12 said it needs a book run of its own; it does not.)
- **Library**: the host root signature's blob is part of a pipeline's name and now has the root
  views, so these pipelines are entries of their own in the same library file.
- **The warm step**: measured on 800 pipelines of the early list (13.6): made in 232 s and stored
  in 86 s with 4 processes, 0.4 s a pipeline. The fixed layout's forms of the whole early list
  are about 3,200 (half of 5,199 + 1,263): **about 22 minutes**; with the per-pipeline forms too
  (a cache that has them under no fingerprint of this set, or `VICTORY_AB` naming the layout
  switch) about 45.

### 13.4 Tests (all through the queue, `diag`, `--features diagnostics`)

- `rootlayout::tests::a_tables_constant_buffers_are_raw_root_views`: the two blocks' parameters,
  registers, spaces and visibility, `fits` (a read inside the block, one past it, one at a
  computed offset, any without the sub-switch), smaller blocks and none against the 64 dwords.
- **On the card**, `rootlayout::device_tests::a_raw_root_view_on_16_bytes_reads_what_a_constant_buffer_on_256_reads`:
  a title signature serialized by the host (a table, a constants parameter) gives a host
  signature with the raw root views; a compute program compiled by the PC's `dxc` reads four
  vectors through `t0 space 6` at an address **on 16 bytes and not on 256** (offset 848 of a
  buffer) and stores a weighted sum per thread; the same program through a constant buffer view
  of the same bytes copied to an address on 256 (offset 2,048) stores the same bits, and both are
  what the processor computes; with the bytes in the PC's memory shared with the card and in the
  card's own. Passed; the device stayed.
- `victory-gpu` 56 passed, 0 failed, 1 ignored (the timing below) with the filters `rootlayout`,
  `known`, `pipeline::`, `rooted` (673 others not run); `victory-shader` 10 passed with the filters
  `title_roots`, `sampler` on this head, and the whole suite 309 passed, 0 failed, 4 ignored one
  commit before the registers changed.

### 13.5 The cost side

- **A raw read against a constant buffer read, on this card** (`device_tests::the_time_of_raw_reads_against_constant_buffer_reads`,
  ignored, run by name; lists of 64 dispatches of 65,535 groups of 64 threads = 268 million
  threads, the time `execute` took, shortest of 9; a list of one dispatch takes 0.28-0.33 ms):

  | reads of 16 bytes a thread | raw root view on 16 bytes | constant buffer view on 256 bytes |
  |---|---|---|
  | 4 (as a translated program reads a buffer once) | 0.89 ms | 0.63 ms |
  | 32 (the same four vectors eight times) | 3.3-3.6 ms | 0.72-0.73 ms |

  The same figures with the constants in the card's own memory and in the PC's memory shared with
  the card (where the title's memory in place lies): where the 64 bytes are makes no difference.
  **Derived**: above the list's floor a raw read of 16 bytes costs about 0.4 picoseconds of card
  time a thread and a constant buffer read about 0.05, and the card does not fold repeated raw
  reads of one place as it does a constant buffer's (32 reads cost 5 times what 4 cost; for the
  constant buffer nearly the same). So raw reads are **not free**: a frame whose shaders make 400
  million such reads (an **assumed** count: 40 million pixel and vertex invocations of 10 reads
  each; not measured) would spend about 0.15 ms more on the card of 28 ms. Two earlier attempts
  of this test are not results: with outputs in shared memory the stores took seconds, and with
  537 MB of stores a list all eight cases took 0.92 ms.
- **Host root calls a frame**, derived from two runs' lines (not one run): with the per-pipeline
  layout and `VICTORY_ROOT_CONSTANTS=1` draws bind 13,300 constant buffers of tables a frame, 9,400
  of them a buffer the list had bound already (`bh-check`, the `constants as root views` lines);
  the fixed layout's form 0 binds none and instead makes 6,500 tables a frame of 59,000 slots
  against 3,000 of 18,000 (`rl-ab1` against `bh-check`), each new table a new offset to send. With
  the sub-switch the offsets of tables whose views did not change stop changing, and up to 13,300
  root view calls a frame come, less what `sent` leaves out (a view at the address the list has
  under that signature). The per-frame line now counts them apart (`of them tables' constant
  buffers as raw root views`, and those bound in place); the number is the run's to give.

### 13.6 The warm steps on the title's own pipelines (card jobs, no title run)

`python warm_p4.py <limit> ...` (scratchpad; the environment `bench.py` gives a run, the P4 binary,
`cache-p4`), through `cargo_slot.py --all`. The host checks each pipeline's shaders against the
signature's registers, so a pipeline made is a translation whose bindings the signature holds;
`warm-roots.txt` in the cache counts per worker.

1. **First design (a view per range of the title's signature), 800 pipelines**: all made, but of
   the fixed-layout ones in the two library workers 202 of 242 and 140 of 160 were kept
   per-pipeline for "table constant buffers" (13.1: the signature's ranges are not where programs
   read). A sample of 120 more with `VICTORY_TITLE_ROOTS_CBV_WHY` gave the cases quoted in 13.1.
2. **This design (a block of views a stage), 800 pipelines** (fingerprint `62f6224182328c84`):
   800 made in 232 s, none without a host pipeline, 800 stored in 86 s. Of them **402 with fixed
   layouts** (242 + 160; the others are the per-pipeline forms of the same list), **none kept
   per-pipeline for any reason**; **1,524 constant buffers of tables as raw root views in 552
   stages**, 98 tables still read through the heap (a read at a computed offset, or a ninth
   buffer). Not yet done: the rest of the early list (about 2,800 fixed forms).

### 13.7 The run it needs (a later turn; after `rl2-on1` and `rl2-ab2` have settled the removal)

- Before it: the warm step for the whole early list in the cache the run uses (13.3).
- `VICTORY_TITLE_ROOTS=1 VICTORY_TITLE_ROOTS_CBV=1 VICTORY_AB=8,VICTORY_TITLE_ROOTS_CBV_PLACE`,
  `VICTORY_ROOT_CONSTANTS=0`, `VICTORY_PORT_CBV` unset, frames saved, `--stacks`: the phases with the
  place switch on bind the title's bytes in place, those with it off the copies, from the same
  translations. Read: the `root arguments per frame` line (views sent, of them in place), the
  copies made (the port 1 line's "fills read out of them", 1,322 a frame in `rl-ab1`, should fall
  to the reads past a buffer's size), the tables made a frame (should fall from 6,500 toward
  3,000), frame time, the list threads and the submitting thread by phase, and the frames of
  both phases for the picture. Against the fixed layout without the sub-switch it is another run
  (the translations differ: no in-run switch).
- **With the owned buffer**: the two are proven apart first. Then a binary of both branches, the
  owned buffer's switches as its agent names them, and `State::table_constant` giving the address
  in `B` (through `B`'s read path, its state in that list) where it now asks for a buffer in
  place; the measure is the fills out of the pool a frame (1,262 in the owned buffer's run 10)
  going to none but the reads past a buffer's size (470 a frame there).

## 14. The turn (2026-11-28, from 03:40): the runs as they were made

The order the parent set: `rl2-on1`, `rl2-ab2` (the two that decide the removal), then P4's warm
step and P4's run; if the removal shows in the first two, one further run on it at most before P4.

### 14.1 Before the first run

- **Other branches' runs since the restart of 20:42** (**read**: `summary.txt` and `run.log` of
  every run folder made since, `exited early` and `887A000`): 22 runs without this switch
  (`bh-check` to `bh-check4`, `bh-ab1` to `bh-ab4`, `ownbuf-12` to `ownbuf-21`, `bh-s2`, `bh-s2t`),
  **no device removal in any**. One ended early (`ownbuf-12-cost-stray`, an access violation while
  loading, code 0xC0000005: that branch's own). So since the restart: 22 runs without the switch,
  none removed; 2 with it, one removed (`rl-ab1`).
- **Caches** (**read**, file dates): `cache-b`'s library was saved at 21:34 on 2026-11-27 and its
  warm step (`warmAB2.txt`, "0 made before") began at 20:43, both after the restart, so the driver
  takes it. `cache-p4`'s library is of 00:38 today. `cache-a` (warmed 16:02 to 16:46, before the
  restart) is not used in this turn.
- **Every run and warm step below names its own `VICTORY_CACHE_DIR`** (`cache-b` for the fault
  runs, `cache-p4` for P4): this worktree's `bench.py` would otherwise use the installed cache.
- **Warm step first** (12, "Before the runs"): `cache-b`, `VICTORY_AB=8,VICTORY_TITLE_ROOTS`,
  `VICTORY_ROOT_CONSTANTS=0`, the fault runs' binary (`d80bb0210`). It makes both layouts' forms
  of every pipeline an earlier run drew with, so that `rl2-on1` and `rl2-ab2` are runs that count.

### 14.2 The warm step in `cache-b` (03:37 to 03:56, `rootlayout-exe\warm2.txt`)

**Measured**: 1,263 keys of the other layout's forms added to the early list (6,462 keys now);
4,116 made before under `b207e8ab3e9e2a8b`, **2,299 made** in 566 s (4 have no host pipeline, no
worker ended), **2,299 put in the library** in 472 s (none not saved). The library is 669 MB;
`known-samplers.bin` holds 19 samplers.

### 14.3 `rl2-on1` (`20261128-035939-rl2-on1`, binary `d80bb0210`, `VICTORY_TITLE_ROOTS=1` alone)

**Measured** (the run's log and `summary.txt`, read whole for the lines named):
- **Whole, no device removal**: `(ok)`, 235 s, the sample of 60 s to its end. No `device removed`
  line, no `887A000`.
- **A run that counts**: no "being made" count above 0 after the title's first frames (the last
  one is `2 being made` at 8 draws a frame, 50 s before the world); driver background threads
  0.0 ms a frame in all 12 frame lines.
- **Pipelines**: 3,249 pipelines and 65 title signatures with fixed layouts, none kept
  per-pipeline; binds 5,619 a frame with fixed layouts, 0 with per-pipeline ones (the last line).
  **Two host pipelines compiled in the run**, both `layout="fixed" in_early_list=false` (keys
  `9c507d6f...`, `9f5c80e1...`; 21 and 15 ms): pipelines no earlier run had drawn with. So the
  pipelines a warmed run still compiles are the ones the early list does not hold (11.4's
  derivation, now seen per pipeline), and none of the 6,462 listed was missing from the library.
  The 14 `host pipeline refused ... The parameter is incorrect` lines are seven compute pipelines
  twice each (`02384a60fda6f2d0`, `2da4beb386509b77`, `369cbe906ea72764`, `5dc3b25986622949`,
  `6b82bc7d22016cb5`, `6f225b641c5b0708`, `926c46bab3b86bd6`): the 64-lane wave programs this card
  refuses in every run of every branch (the parent's finding), not this switch's.
- **Samplers**: 19 known from earlier runs and in every heap from its making; **4 more registered
  in the run and written into the one live heap** (slots 1938 to 1941, 23 known now). No removal
  followed: a late sampler write into a live heap is not by itself the trigger.
- **Memory**: 7.1 to 8.7 GB left to commit on the PC over the sample (private 23.2 to 24.7 GB);
  the card 7.5 of 11.3 GB, shared 8.0 of 15.6 GB. Windows in the card's memory: `supported=true`,
  none placed (no `put in the card's memory` line).
- **Picture**: 507 frames saved, 413 of them in the world; loud-colour figures green max 0.034 %,
  magenta max 3.18 % (the film's own pink credits), flat saturated cells none. The sheet of twelve
  (`rootlayout-exe\sheets-on1\sheet-on1.png`) **looked at**: faces lit and textured, credit text
  whole, no black face, no block of a wrong colour.
- **Times** (one run, no comparison in it; for the record): 54.7 ms a frame mean over the 12
  frame lines, preparing thread 44.6 ms, list calls by our threads 181 ms a frame.

So of three switch-on runs since the restart with nothing else changed, two ran whole
(`rl-dred1`, `rl2-on1`) and none of the whole-run ones alternated; the one removal (`rl-ab1`)
alternated. `rl2-ab2` is the run that tells whether that is the alternation's.

### 14.4 `rl2-ab2` (`20261128-040523-rl2-ab2`, binary `d80bb0210`, `VICTORY_AB=8,VICTORY_TITLE_ROOTS`, `--stacks 40 --sample 120`)

**The device was removed again** (**measured**, the run's log):
- `host GPU device removed ... device state by the removed-device data: unknown (0); no page fault
  address; breadcrumbs (done/count, list) []; device removed: ... (0x887A0005)` at 09:06:53.720 UTC,
  12 s after the world began (during the settling time, so no sample and no stacks).
- **39 ms after the switch went on**: phase 10 (switch off, 2,117 draws a frame) ended at
  09:06:53.679; the first error (`the host device went while textures picked by index were made
  ready`, a list thread's first call to notice) is at 09:06:53.718. In `rl-ab1` the removal came
  5.9 s into a phase with the switch on (phase 16, off, ended 02:27:50.658; removal 02:27:56.580).
  Both alternating runs lost the device in a phase with the switch on, after a phase with it off;
  the phases with it off never.
- **Not the memory** (suspect 4 of 11.2, the one still standing): 4 s before the removal the PC had
  5,935 MB free and 8,820 MB left to commit, the process 23,214 MB private (`rl2-on1` ran whole at
  23,153 to 24,714 MB); the card 6,509 of 11,316 MB, shared 6,287 of 15,570 MB.
- **Not the library**: nothing was compiled in the run (`made=0`, the save wrote 0 bytes: the
  mapped file was not replaced), 6,456 pipelines loaded, none "being made" in the world.
- **Not a fault the driver logs**: no event of any provider in the System or Application log
  between 04:05 and 04:08 local time (**read** with `Get-WinEvent`), so no `nvlddmkm` 153.
- **Samplers**: 23 known and in every heap from its making; none registered in the run.
- The line `when the host device went: ...` (memory, library, sampler state at the removal) is
  missing: the list thread that found the removal was still putting it together when the
  submitting thread ended the process 3 ms later.

**What the three runs of this binary and the two before say together** (since the restart, the
table fix in all): switch on alone, 2 runs, 0 removed (`rl-dred1`; `rl2-on1`, 157 s in the
world); alternating, 2 runs, 2 removed (`rl-ab1`, `rl2-ab2`), in the fifth and the second phase
of the world with the switch on; switch absent, 22 runs of other branches, 0 removed.
**The removal belongs to the alternation, not to the fixed layout as a run uses it.** The
alternation is a diagnostics tool of this branch (`rootlayout::alternates` is false in a build
without `diagnostics`), so nothing a player's run does shows it; but the measurement the parent
wants (on against off in one run) needs it.

**What an alternating run does that a switch-on run does not, by reading** (`pipeline.rs`
`pending`, `ab.rs`, `draw.rs` `State::bind`):
- The switch is a global bit that changes on the title's presenting thread
  (`ab::presented`), while four threads of ours are in the middle of translating lists. Every
  look-up of a title pipeline's host form (`pipeline::host_pipeline`) asks the bit anew: there
  are 12 look-ups in `State`'s methods, up to three in one draw (the bind's, `completes_rects`
  or `rectangles`, and `drew`'s, which may record a light-probe pass with what it is given).
- So after a change, **one host list holds binds of both layouts** (per-pipeline root
  signatures with static samplers and tables; fixed ones with directly indexed heaps, our
  sampler heap where the title set none, offsets as constants), and a draw's look-ups can
  disagree. By reading, `bind` handles each change of form inside a list (the root signature,
  the pipeline and the heaps are compared by host object, `self.sent` is reset when the root
  signature changes), and I did not find the call that goes wrong. A title list that stays open
  over a change (the 5.9 s of `rl-ab1`) is in the same position as the lists of the frame the
  change falls in (the 39 ms of `rl2-ab2`).
- Not ruled out by this: something that both layouts' pipelines being alive does to the driver
  (6,456 pipelines loaded against 3,247 in `rl2-on1`), independent of lists.

### 14.5 The one further run on the removal: the layout decided once a title list (built before it)

The parent's order: P4's warm step and run come first; this is the one run on the removal after.

**The change it carries** (commit below; `State::host`, `pipeline::host_pipeline_in`,
`rootlayout::latched`): a title list takes the layout the switch has at its first pipeline
look-up and keeps it until the title resets the list, so no host list holds binds of both
layouts and every look-up of a draw agrees. It changes nothing in a run that does not alternate
(the switch never changes there). `VICTORY_TITLE_ROOTS_LATCH=0` takes it away again. With it,
`host::log_removal_context` is held until its line is written (the missing line of 14.4).

**The run**: `rl3-ab` = `rl2-ab2` with this binary (`VICTORY_AB=8,VICTORY_TITLE_ROOTS`,
`--sample 120`, `cache-b`, frames saved).
- **If it runs whole**: at the rate of the two runs before (2 removals in 7 world phases with the
  switch on), the 10 such phases of this run without one have a chance of about 1 in 30 by luck
  (**derived**: (5/7)^10): the removal is
  what a list holding both layouts does, the change is its fix, and the run is the measured
  run (frame time, list threads, submitting thread, root calls by phase; pictures by `picdiff.py`).
- **If the device is removed again**: lists holding both layouts are not the cause; what is left
  is both layouts' pipelines alive at once, and the removal line now says the memory and the
  library's state. The measurement then has to come from two runs of one binary (`rl2-on1`
  against a run with the switch absent) over the same stretches of the film.

### 14.6 P4's warm step in `cache-p4` (04:10 to 04:23, `rootlayout-exe\warm-p4-all.txt`)

- **The list warmed**: a run under `VICTORY_TITLE_ROOTS=1` that does not alternate the layout
  binds the fixed layout's forms alone, so `cache-p4`'s early list was cut to them: of the 6,465
  keys of `cache-b`'s and `cache-p4`'s lists together, 3,209 fixed-layout forms, 1 per-pipeline
  form with no fixed form in the book, 48 keys the book does not hold; the 3,207 per-pipeline
  forms that have a fixed form are left out (script `p4_early.py` in my scratchpad; the list with
  all forms is kept beside it as `early-pipelines.all-forms.txt`). This halves the warm step.
- **Measured**: 800 made before under `62f6224182328c84`; **2,808 made** in 729 s (7 have no host
  pipeline: the 64-lane compute programs; no worker ended), **2,808 in the library** in 19 s.
  In the library pass (`warm-roots.txt`, the six workers' lines): 2,800 pipelines with fixed
  layouts, **none kept per-pipeline for any reason**; **9,692 constant buffers of tables as raw
  root views in 3,707 stages**; 615 tables still read through the heap (a read at a computed
  offset, or a ninth buffer).

### 14.7 `p4-ab1`: the run of 13.7 (as it starts)

Binary `rootlayout-exe\p4\victory.exe` (`8b103a09f`), `cache-p4`, `VICTORY_TITLE_ROOTS=1`,
`VICTORY_TITLE_ROOTS_CBV=1`, `VICTORY_AB=8,VICTORY_TITLE_ROOTS_CBV_PLACE`, `VICTORY_ROOT_CONSTANTS=0`,
`VICTORY_PORT_CBV` unset, `--sample 120 --stacks 40`, frames in `frames-p4`. The layout does not
alternate (the switch that does only chooses where a raw view's address comes from: the title's
bytes in place, or a copy), so by 14.4 no removal is expected. For: the picture with tables'
constant buffers as raw root views (first time `bind` runs with them); views sent a frame and of
them in place; tables made a frame against `rl2-on1` (the fixed layout without P4); the fills that
remain; frame time, list threads and submitting thread by phase.

### 14.8 `p4-ab1`: what it says (`20261128-043411-p4-ab1`, binary `8b103a09f`, 266 s, read at 04:45)

**A run that counts** (**measured**): `(ok)`, no device removal; no "being made" above 0 after the
title's first frames; driver background threads 0.0 ms a frame in all 23 frame lines; 3,247
pipelines and 70 title signatures with fixed layouts, none kept per-pipeline; one pipeline
compiled in the run, not in the early list. 27 phases in the world, 21 of them after the 46th
second (10 with copies, 11 in place).

**Picture** (**looked at**): the two sheets of twelve frames (`rootlayout-exe\sheets-p4\sheet-bits0.png`
copies, `sheet-bits1.png` in place) and one frame of the in-place set at full size (`frame-5033`):
faces lit and textured, credit text whole, materials as in `rl2-on1`, no black face and no block
of a wrong colour. Loud-colour figures over 402 frames in phases: no flat saturated cell in either
set. **Not done**: a dense count of one-frame strays against a run without P4.

**In place against copies, in the run** (medians over the phases after the 46th second; a phase
against the mean of its two neighbours of the other set; `phases_rl.py` in my scratchpad):

| a frame | copies | in place | in place against its neighbours |
|---|---|---|---|
| raw root views of tables' constant buffers sent | 5,351 | 5,721 | |
| of them bound at the title's bytes | 0 | 4,589 | |
| fills read out of the title's graphics memory (port 1 line) | 3,408 | 123 | 0.030, lower in 9 of 9 |
| the submitting thread's "copies and fills", ms | 3.39 | 2.24 | per 1,000 list calls 0.64, 9 of 9 |
| the submitting thread, sum of its line's parts, ms | 40.3 | 41.3 | per 1,000 list calls 0.937, 7 of 9 |
| list calls by our threads, us a call | 7.68 | 8.17 | 1.017, 4 of 9 |
| frame, mean ms | 57.5 | 65.5 | -2.6 ms raw (0.962, 6 of 9), but per 1,000 list calls 1.010, 4 of 9 |

The phases in place had 9 % fewer draws than their neighbours (the film, not the switch), which
is all of the raw frame-time difference: **in place takes the fills away (3,408 to 123 a frame) and
6 % off the submitting thread, and shows no frame-time gain in this run.**

**Against the fixed layout without P4** (`rl2-on1`), over the same stretches of the film (world
time from the capture's "first frame of 500 draws or more" line; `stretch.py`):

| a frame, world seconds 46 to 106 | `rl2-on1` | P4 copies | P4 in place |
|---|---|---|---|
| tables made | 7,562 | 3,062 | 3,241 |
| per 1,000 list calls | 250 | 102 | 100 |
| tables made holding a constant buffer | 7,257 | 111 | 106 |
| fills out of the title's frame blocks at recording (`VICTORY_ALLOC_FILLS`) | 8,652 | 232 | 227 |
| fills read out of the title's graphics memory (port 1) | 1,786 | 3,756 | 134 |
| host root-view calls | 2,663 | 8,586 | 8,827 |
| host root-constant calls | 15,479 | 12,605 | 13,494 |
| list calls by our threads, us a call | 5.93 | 7.68 | 8.68 |

So **the fills that remain in place are about 360 a frame** (134 + 227) against about 10,400
without P4 (1,786 + 8,652) and about 3,990 with P4's copies; **tables made fall from 250 to about
100 per 1,000 list calls**, as 13.5 expected. The host root-view calls rise by about 6,000 a
frame (the raw views), the root-constant calls fall by 2,000 to 2,900.

**What P4 costs as built: list-thread time.** 5.93 us a list call without P4, 7.68 with copies,
8.68 in place (the P4 run had stack sampling in this stretch and `rl2-on1` none; over world
seconds 14 to 46, where neither had it, 6.60 against 7.83, and 48.1 ms a frame against 52.1; one
run each). With about 30,000 list calls a frame that is 50 to 80 ms of the four list threads'
time a frame. Where it goes (**read** in the 40 stack samples: 97 running stacks in `State::bind`,
13 of them in `shadow::find`, `Shadow::refresh` and `stamps`; and in the code): `bind` works out
every constant buffer's address before the filter drops the host call, and in place that is, for
each buffer of each stage of each draw, a look-up of the host buffer by address (a tree under a
lock) and a `Shadow::refresh`, which reads an environment variable on every call
(`pool_cpu::asked`, existing code of another module, not cached) and queues a refresh step that
copies nothing. **Derived**: about 19,000 such look-ups a frame (5,400 binds a frame; 3.5
constant buffers a pipeline by the warm step's counts, 9,692 in 2,800), of which 5,700 end in a
host call.

**The cut, built after the run (14.11)**: the title's constants lie in one region in place, so
the host list remembers the buffer its last such view lay in and works the address out; one
look-up and one refresh a host list instead of one a view.

### 14.9 `rl3-ab`: the further run on the removal (`20261128-044307-rl3-ab`, binary `c55cbc842`)

**The device was removed again, with the layout taken once a title list** (**measured**):
- The harness says `(ok)` because its 120 s sample ended (09:47:56 UTC); the title ran on and lost
  the device at 09:48:19.07: `device state ... unknown (0); no page fault address; breadcrumbs []`,
  0x887A0005. **372 ms after a change of the switch**, this time from on to off (phase 37, on,
  ended 09:48:18.695). It was the 24th change of the switch in the world (the world began in
  phase 14); `rl2-ab2` went at its 2nd, `rl-ab1` 5.9 s after its 8th.
- The context line is there now: `the submitting thread was preparing a submission (nothing of
  ours was running on the card), of 33 lists, for 2.3 ms; pipeline library: serialise of the whole
  library ... running for 5447.5 ms on thread 2060, load of ... [compute 781e845d3e7ddced] running
  for 227.9 ms on thread 21024; ... this run has not replaced the file; ... samplers Early, 23 heap
  samplers (23 known from earlier runs; none written into a live heap in this run) ...; the PC has
  2754 MB of memory free and 5688 MB left to commit; the card's memory: 7983 of 11316 MB of its own
  used, 7502 of 15570 MB of the PC's shared with it`.
- The first call to fail was the creation of a title pipeline made 0.24 s before: compute program
  `781e845d3e7ddced`, translated in the per-pipeline form at 09:48:18.832 and in the fixed form at
  09:48:19.066, the fixed form's pipeline refused with the removal at 09:48:19.067 while the other
  form's load was still running. The trail before it shows the same compute program loaded by two
  threads at overlapping times again and again (the two forms of one title pipeline, each 400 to
  700 ms): `c4023b5da8f2ce0d`, `9eeba5c4a5cc1bff`, `f73607ad12ab905d`, `40769e6c239f937d`,
  `326652d23fe73e99` in the last 2.7 s.
- No event of the driver or of Windows graphics in the System or Application log between 04:42 and
  04:50 local time. (**Read** too: the 300 `nvlddmkm` 153 events since the restart are all between
  03:05 and 03:09, inside another branch's `ownbuf-21-pool-reads-no-net`; none at any of this
  branch's three removals.)

**The run is no time result** (**measured**): hundreds of pipelines "being made" through the whole
world (645 falling to 369), driver background threads 298 ms a frame (150 median), 1,764 slow
loads taking 873 s in all, the world reached after 124 s instead of 63 to 78. Its binary lay in a
folder of its own (`rootlayout-exe\latch\victory.exe`) while `cache-b` had been warmed by
`rootlayout-exe\victory.exe`: the library had every pipeline (`made=1`), but the driver compiled
them again. **Assumed**, not shown: the driver's own cache goes by the program's path. **My
mistake in staging**: a binary for a run that counts goes where the warm step's binary lay, or
gets a warm step of its own.

**What it settles**: host lists holding binds of both layouts are **not** the cause (no list
held both in this run, and the device went all the same). The change stays in (it is what an
in-run switch should do, and changes nothing without `VICTORY_AB`), but it is no fix.

**Where the removal stands** (three alternating runs, three removals; three runs with the fixed
layout alone and not alternating, `rl-dred1`, `rl2-on1`, `p4-ab1`, none):
- It is a removal no command of ours on the card causes: device state unknown, no page fault, no
  breadcrumb node, no driver event, the submitting thread preparing or a list thread recording
  when it is noticed.
- Two of three came within 0.4 s of a change of the switch (39 ms after off to on, 372 ms after on
  to off), the third 5.9 s after one. By chance alone two of three within 0.4 s of an 8 s phase's
  start is about 1 in 140 (**derived**: 3 x 0.05^2 x 0.95).
- Ruled out by measurement: memory (8.8 and 5.7 GB left to commit, the card 6.5 and 8.0 of
  11.3 GB), the library's file replaced under its mapping (not replaced in `rl2-ab2` and
  `rl3-ab`), heap samplers written into a live heap (none in `rl2-ab2` and `rl3-ab`; four in
  `rl2-on1`, which ran whole), host lists of both layouts (`rl3-ab`).
- **Not ruled out, and what the trail points at**: with the alternation every title pipeline has
  two host pipelines, made at the same time by two of the four pipeline workers from the same
  title programs. In `rl3-ab` the removal came in the quarter second in which a new title
  pipeline's two forms were being made. A change of the switch is also the moment at which the
  other form of every pipeline first bound since the last change is asked for. That is as far as
  three runs and the reading go; it is a lead, not a cause.

**What would decide it** (no run of this turn):
1. The debug layer (the user's decision, still open): one alternating run with
   `VICTORY_D3D12_DEBUG=1` names the call if the runtime removes the device for a call of ours.
2. Without it: an alternating run with `VICTORY_PIPELINE_WORKERS=1` (no two pipelines made at once;
   the binary and `cache-b` as they are). Whole twice: the two forms made at once are the
   trigger, and the fix is to make a pipeline's second form after its first. Removed: not that.
3. `VICTORY_AB=600,VICTORY_TITLE_ROOTS` (both forms made, the switch never changes, today's
   layout bound throughout): a removal there needs no change of the switch at all.

### 14.10 `rl2-off1` (`20261128-045224-rl2-off1`, binary `d80bb0210`, the switch absent): no time result, and what it shows instead

Made for the off side of the measurement (the alternation cannot give it while it loses the
device): the same binary at the same path, `cache-b`, `VICTORY_ROOT_CONSTANTS=0`, no switch, 60 s.

**Measured**: `(ok)`, whole, no removal. But **driver background threads 567 ms a frame** (354
median, 121 least), 318 to 309 pipelines "being made" through the whole world, 337 slow loads
taking 179 s, 224 ms a frame. The library was loaded whole (668,950,136 bytes, mapped) and
nothing was compiled by us (`made=0`): the driver compiled again what the library handed it.

**So `rl3-ab`'s slow loads were not its binary's folder** (14.9 assumed that; this run's binary
lay where the warm step's did). The runs from `cache-b`, in order (**measured**, each run's last
library line and `summary.txt`):

| run | local time | slow loads | their seconds | driver threads, ms a frame |
|---|---|---|---|---|
| warm step | 03:37 to 03:56 | | | |
| `rl2-on1` | 04:00 | 30 | 3.9 | 0.0 |
| `rl2-ab2` (removed 04:06:53) | 04:05 | 270 | 93.8 | not sampled |
| `rl3-ab` (removed 04:48:19) | 04:43 | 1,764 | 873.5 | 298 |
| `rl2-off1` | 04:52 | 337 | 179.1 | 567 |

`p4-ab1` (04:34, from `cache-p4`, warmed 04:10 to 04:23): 5 slow loads, 4.5 s, driver threads 0.0.

**Read** in the driver's own cache folder (`%LOCALAPPDATA%\NVIDIA\DXCache`, 8.9 GB in 273 files,
looked at, nothing touched): one file is exactly 4,096 MB and was last written at 04:34
(`0002a9ddd953f4b6.nvph`); beside it a 1,024 MB file written at 04:44 (`...f4b7`), two of 512 MB
written at 04:23 (`...f4b8`, `...f4b9`).

**What is not known**: why the driver no longer had `cache-b`'s pipelines at 04:43. Two readings
fit the times, and no run of this turn tells them apart: (a) the removal of 04:06 took the
driver's entries of that program with it (`cache-p4` was warmed after it and loaded fast); (b)
the driver's cache file reached 4 GB at about 04:34 and lost older entries (`cache-p4`'s were the
newest). Either way **a cache warmed before 04:06 may load slowly now, whoever's it is**: the
"driver background threads" line of the next run of each branch says so, and a warm step puts it
right. `cache-b` needs one before its next run that counts.

**One thing the run does show about the removal**: 230 s with the driver compiling pipelines the
whole time on four workers, one form a title pipeline, and the device stayed. In `rl3-ab` the same
load with two forms a pipeline lost it. So slow loads alone do not remove the device.

### 14.11 After the runs: P4's in-place bind without a look-up a view (built and tested, not run)

`State::table_constant` (`draw.rs`), `rootlayout::placed_at`: the host list remembers the buffer in
place its last raw view lay in (the title memory it is of and the card's address of its start);
a view in the same memory is an address worked out, with no look-up and no further refresh. The
first view of a host list in a buffer does what every view did before (the look-up, and the
refresh that keeps the buffer for the list). A new host list of the same title list starts
empty (`State::replay`). Unit test `a_view_in_the_buffer_a_list_keeps_is_an_address_worked_out`
(ranges, the buffer's last byte, an address off 4 bytes, no buffer, overflow).

**The run it needs** (the one further run): `p4-ab1` again with this binary at the P4 binary's
path, `cache-p4` (its pipelines and translations are unchanged by this, so no warm step unless the
driver threads line says otherwise), `--sample 120`, no stack sampling this time; and for the
comparison against the fixed layout without P4 a run from a `cache-b` warmed again
(`VICTORY_TITLE_ROOTS=1` alone, the same sample). Read: list calls us a call in place against
copies and against the run without P4 (now 8.68, 7.68, 5.93), frame time by the same stretches.

### 14.12 `p4-ab2` (`20261128-053841-p4-ab2`, binary `553d89101`): in place with one look-up a host list, no stack sampling

The run 14.11 asked for: `VICTORY_TITLE_ROOTS=1 VICTORY_TITLE_ROOTS_CBV=1
VICTORY_AB=8,VICTORY_TITLE_ROOTS_CBV_PLACE`, `VICTORY_ROOT_CONSTANTS=0`, `VICTORY_PORT_CBV` unset,
`cache-p4`, `--sample 120`, no `--stacks`. (Its first place in the machine queue was lost: the
queue process waited behind another branch's warm step from 05:03 and ended at 05:36:33 without
starting the title, after the task that held it was stopped at its time limit; started again at
05:36, it ran from 05:38:41.)

**The self-check** (**measured**): `(ok)`, whole, no removal. Driver background threads **0.0 ms
a frame** (mean, median and greatest of 24 samples). Frame lines in the world (500 draws or
more) with pipelines being made: **0 of 41** (the two lines that have any, 324 and 87, are of
the first ten seconds, at 1 draw a frame). `made=0 loaded=3215`, 1 slow load of 104 ms. So it
counts as a time result, and no warm step was made again.

**Picture** (**looked at**): the two sheets (12 frames a set, `rootlayout-exe\sheets-p4b`) show
right frames in both sets; green share at most 0.015 % and 0.001 %, no flat saturated cells. Not
a dense count of one-frame faults.

**Against the fixed layout without P4, over the same seconds of the film** (**measured**;
`tools/bench/rootlayout/film_pairs.py`: every phase of `p4-ab2` against `rl2-on1` over the same
world seconds, 8 phases a set between world seconds 17 and 144; a frame):

| | without P4 | P4, copies | without P4 | P4, in place |
|---|---|---|---|---|
| (the seconds of) | the copies phases | | the in-place phases | |
| draws | 3,052 | 3,074 | 3,175 | 3,138 |
| list calls | 28,090 | 28,595 | 29,076 | 29,368 |
| tables made per 1,000 list calls | 246.7 | 102.8 | 252.0 | 108.5 |
| tables holding a constant buffer | 6,747 | 121 | 7,042 | 129 |
| fills that remain, port 1's | 1,723 | 3,657 | 1,960 | 146 |
| fills that remain, the allocator's | 8,022 | 272 | 8,010 | 294 |
| host root-view calls | 2,484 | 8,275 | 2,554 | 8,499 |
| root-constant calls | 14,554 | 12,075 | 15,360 | 12,435 |
| list threads, us a list call | 6.33 | 6.71 | 6.13 | 6.22 |
| submitting thread, ms | 35.11 | 36.63 | 35.87 | 35.57 |
| of it copies and fills, ms | 3.40 | 3.05 | 3.56 | 2.03 |
| frame, ms | 54.89 | 57.47 | 55.67 | 54.85 |
| frame per 1,000 list calls, ms | 2.01 | 2.09 | 1.92 | 1.87 |

By phase: list threads +0.38 us a call with copies (median +0.33, 0 of 8 phases lower) and
+0.08 in place (median +0.13, 2 of 8 lower); the frame +2.58 ms with copies (1 of 8 lower) and
-0.83 ms in place (median -0.72, 4 of 8 lower); the submitting thread +1.52 ms with copies (1 of
8 lower) and -0.31 ms in place (5 of 8 lower). From world second 46 on (6 phases a set) the same:
list threads +0.33 and +0.05, the frame +2.79 and -2.06 ms. The draws a frame of the two runs
agree within 15 % in every phase (median ratio 1.008 and 0.961), which is how far the same
seconds show the same shots.

**In place against copies inside the run** (**measured**; `phases_rl.py --from 46`, each in-place
phase against the mean of the two copies phases around it, 10 pairs):

| a frame | copies around | in place | difference | median | lower in |
|---|---|---|---|---|---|
| list calls | 26,877 | 25,747 | -1,130 | -935 | 6 of 10 |
| raw root views sent | 5,408 | 4,917 | -491 | -478 | 8 of 10 |
| of them in place | 2 | 3,896 | | | |
| port 1's fills | 3,458 | 121 | -3,337 | -3,680 | 10 of 10 |
| their KB | 1,021 | 49 | -972 | -1,021 | 10 of 10 |
| list threads, us a list call | 7.23 | 6.73 | -0.50 | -0.19 | 7 of 10 |
| submitting thread, ms | 35.81 | 35.71 | -0.10 | -0.57 | 6 of 10 |
| per 1,000 list calls | 1.42 | 1.45 | +0.03 | -0.05 | 7 of 10 |
| of it copies and fills, ms | 2.93 | 2.16 | -0.77 | -0.80 | 9 of 10 |
| frame, ms | 54.41 | 51.71 | -2.70 | -1.20 | 6 of 10 |
| per 1,000 list calls | 2.20 | 2.08 | -0.12 | -0.01 | 6 of 10 |

**What it says**:
- The cut does what it was made for: in place, the list threads are at the level without P4
  (6.22 against 6.13 us a call over the same film seconds), and below the copies in the run (7
  of 10 pairs). In `p4-ab1` in place stood 1.16 us above copies by the same method (+2.58 and
  +1.42 against `rl2-on1`); now it stands 0.30 below (+0.08 and +0.38). The copies' own fall from
  +1.42 to +0.38 is the stack sampling `p4-ab1` ran with (the cut does not touch that path), about
  1.0 us a call; the rest of in place's fall, about 1.5 us, is the cut (**derived**, taking the
  sampling to have cost both sets alike).
- P4 with copies is a loss against the fixed layout without P4: +2.6 ms a frame, +0.38 us a
  list call, +1.5 ms on the submitting thread, in 7 or 8 of 8 phases. It trades 8,000 fills of the
  allocator's for 1,900 more of port 1's and 5,800 more host root-view calls.
- P4 in place is level with it in time (-0.8 ms a frame, 4 of 8 phases lower: not told from 0 by
  8 phases) while the fills fall from about 9,900 a frame to 440 and the tables made to 0.43 of
  what they were. What P4 was to take off the processor is taken off; the frame does not show
  it in these phases. Why not is not measured here (the card was 68 and 69 % busy in the two
  sets).
- Two runs made 98 minutes apart with binaries of different commits stand behind the first
  table (`rl2-on1` is `d80bb0210`); run-to-run scatter of this comparison is not measured.

**Of the 4,917 raw views sent a frame with the switch on, 3,896 are in place**; the other 1,021
are copies (bytes no host buffer has in place; not broken down in this run). The joint of 14.13
gives a place to those of them that lie in the title's graphics buffer; how many do is not known
until a run.

### 14.13 `fast/next` merged in, and the joint with the owned buffer (`VICTORY_TITLE_ROOTS_CBV_OWN`)

**The merge** (`34e50b4f6`): `fast/next` at `35811cb22` (the owned buffer, owned resources, binding
by holder stage 1, the 64-lane programs refused before the driver) into `fast/rootlayout`. One
conflict, `draw.rs`, the fields of `State`: both groups kept. Nothing of `fast/next` asks for a
host pipeline by the old look-up in a `State` method, so `State::host` (the layout a title list
keeps) still covers every bind (**read**: the three look-ups left are `mesh_kept`, `State::host`
itself and `host.rs`'s removal context).

**What the merge changes for P4 in place without anything new** (**read**, `shadow.rs`,
`ownbuf.rs`): the owned buffer shows itself to the layer as a buffer in place (`Shadow::owned` is
`Shadow::placed`), so `shadow::find` answers every ask inside the title's graphics buffer with
`B`, and `Shadow::refresh` of it does nothing but note the read (`ownbuf::read_by`).
`VICTORY_TITLE_ROOTS_CBV_PLACE` would therefore have bound into `B` as soon as both were on, and
with the cut of 14.11 (one look-up a host list, later views worked out) it would have told the
owned buffer of the first view of a host list only: every later view would have read bytes
nobody put up. So the two are taken apart: `VICTORY_TITLE_ROOTS_CBV_PLACE` does not reach into `B`
(`State::table_constant` asks `rootlayout::in_owned` first), and binding into `B` is a switch of
its own.

**The joint** (`VICTORY_TITLE_ROOTS_CBV_OWN=1`, off by default, with `VICTORY_AB` on and off in a
run; needs `VICTORY_TITLE_ROOTS=1 VICTORY_TITLE_ROOTS_CBV=1 VICTORY_OWN_BUFFER=1`):
- `rootlayout::in_owned(address, size)`: `B`'s span and card address are asked for once
  (`ownbuf::lookup`, when the first view falls into it) and kept (`B` is made once and stands for
  good: **read**, `OWNED` is a `OnceLock` in a heap of ours). From then on a view's place is
  `B`'s address plus the title address's offset (`rootlayout::within`), with no look-up, no
  reference counted and no refresh.
- `State::table_constant` returns that address for a raw view whose bytes lie wholly in `B` on
  4 bytes and which the program does not read past. No copy in the list's memory, no fill at the
  submission (neither the processor's nor the card's from `B`), nothing kept by the list.
- The read is told where the host call is made (`State::bind`): `ownbuf::read_by(list, address,
  size)` once for each view the host list is given. A view the host list has already (the
  fixed layout's filter, `Sent`) was told when it was sent; a new host list of the same title
  list has nothing and is told again (`State::replay`). The owned buffer compares what a
  submitted list read with its mirror and sends up what differs ahead of the list
  (`take_batch`, `reads_of`, `tell_all`).
- Counted on the root arguments line: "N in the owned buffer" (views sent that way a frame).

**What it needs from the owned buffer's side**:
1. Nothing new to work: `ownbuf::on`, `ownbuf::lookup` and `ownbuf::read_by` as they are. One
   function was added there for the card test only (`made_for_test`, a wrapper of `make_as`).
2. Its reads told (`VICTORY_OWN_BUFFER_READS`, on by default) or the check. With the reads off
   `read_by` returns at once and a view reads what `B` has, a frame behind for a block another
   context still holds (the owned buffer's own finding, 1.2 to 3.5 KB a frame).
3. For the cost, which only its runs can show: (a) `read_by` takes the lock of `READS` and looks
   the list up in a map for every view sent, 5,900 a frame from the list threads at P4's rate
   (**measured**, `p4-ab1`: 5,858 and 5,973 raw root views sent a frame). A store of the list's
   own would take the lock away. (b) At the submission those reads are joined and compared with
   the mirror, where today the pool's constants are filled by the processor from the title's
   memory and need no telling at all (or are told as the sources of the card's fills with
   `VICTORY_OWN_BUFFER_FILLS_CARD`). What goes away for it: every fill of a table's constant
   buffer bound as a raw view, the 3,100 to 3,700 a frame it measured at 3.0 to 3.8 ms on the
   submitting thread; its counts `POOL_ROOT` and `FILLS` say how many are left (the views the
   program computes an offset for, and those read past the title's size, stay copies).
4. With tellings written straight into a mapped `B` (`VICTORY_OWN_BUFFER_DIRECT`) the bytes are
   in `B` at once, not behind the lists already sent: a view bound in `B` then leans on the
   title's rule that a block is not taken again before its fence, as the views the layer binds
   through descriptors already do. With tellings as copies (the default) a list sent earlier
   reads what was there at its submission, by the queue's order.

**Built and tested** (**measured**, 2026-11-28 05:36 to 05:46, through the machine queue): the
merged tree with the joint builds in the `diag` profile with `--features diagnostics` (2 warnings
of `victory-gpu`, both in files of `fast/next`: `texsites.rs` a field never read, `viewstore.rs`
two methods never used). The merge commit alone was not built apart from the joint. Of
`victory-gpu`'s tests those of `rootlayout` ran: 15 passed, 1 ignored (the timing), among them
- `a_view_in_a_buffer_that_stands_for_title_memory_is_its_offset_there` (the arithmetic, and
  that nothing lies in the owned buffer without it), and
- the card test `a_raw_root_view_in_the_owned_buffer_reads_what_was_sent_up_ahead_of_its_list`:
  in a buffer made by the owned buffer's own `make_as` (a heap of ours, shaders allowed to write
  it), in the card's own memory and in card memory the processor maps, a raw root view bound at
  the address worked out for a title address in the pool and in the fifth placeholder (on 16
  bytes, not on 256) reads what a copy put up in a submission ahead of the list's own; other
  bytes every round; and it reads them too in a list whose program stores into the same buffer
  (its fourth placeholder). "8 tellings read back right through raw root views, in 2 of the 2
  kinds of memory" on the RTX 3080 Ti.
The whole of `victory-gpu`'s tests after it (05:57, the same tree): 746 passed, 0 failed, 46
ignored; `tests\replay.rs` 1 passed; `tests\replay_big.rs` ignored (it takes gigabytes).

**What the card test does not show**: the owned buffer's own telling (its mirror, its batch,
`read_by` to `take_batch`); the test puts the bytes up itself. That path is the owned buffer's
and has no test without the title.

**Not known until a run**: the picture and the time. No run of the joint has been made (the turn
went on after `p4-ab2`). It changes no pipeline and no translation, so a library warmed for
`VICTORY_TITLE_ROOTS=1 VICTORY_TITLE_ROOTS_CBV=1` holds for it as far as the owned buffer's
switches change none either; the run is `VICTORY_OWN_BUFFER=1` with
`VICTORY_AB=8,VICTORY_TITLE_ROOTS_CBV_OWN` and the binary of this commit.

## 15. Under the redirect: a table's constant buffer bound where the title wrote it (2026-11-28, from 09:20; built and tested, not run on the title)

(A correction to 14.13, made in place with this section: the two test files there are
`tests\replay.rs` and `tests\replay_big.rs`; a shell had turned their backslash and `r` into a
carriage return.)

### 15.1 What changed and what was asked

**Told** (parent session, 2026-11-28 morning): the owned-buffer agent moved the title's whole
graphics reservation onto the mapping of a buffer of ours in card memory
(`VICTORY_OWN_BUFFER_REDIRECT=1`, `fast/ownbuffer`, `re_notes/ownbuffer.md` 27 to 31). The title
writes that memory itself; nothing is mirrored, compared or told. Run 23
(`20261128-090914-ownbuf-23-redirect-records`) ran the whole film on it. The largest item still
copied a frame under it is the constant data of tables bound as root views: the owned-resources
agent read 5,469 copies and 15.9 MB a frame from run 23's log (`re_notes/ownres.md` 11 in the
`ownres` worktree). The task: bind a constant buffer that lies in the redirected reservation
where the title wrote it, nothing copied, behind one switch that is only valid with the
redirect; count the rest by region; a cache of its own; then ask for one run.

### 15.2 The merge

`fast/ownbuffer` at `026607813` (its merge of `fast/ownbuffer-next`, which holds `fast/next`
`35811cb22`) is merged into `fast/rootlayout`. Git made the merge without a textual conflict.
- `rootcb.rs`: not touched by the merge (the file is the same on both sides).
- `draw.rs`: five single lines, each a descriptor record read through
  `crate::ownbuf::record_words` in place of a read of title memory; none near the bind of
  tables' constant buffers.
- `shadow.rs`: two added lines (`crate::ownbuf::whole_read`).
- The mirror (`read_by`, the joint of 14.13): `crate::ownbuf::read_by` returns at once under the
  redirect, so `VICTORY_TITLE_ROOTS_CBV_OWN` tells nothing there and binds as before.

### 15.3 What run 23 says of the copies (my reading of its log; **measured**)

Mean of the 236 lines of the world (500 draws a frame or more), both sets of its alternation
together (`VICTORY_AB=8,VICTORY_OWN_BUFFER_REDIRECT_RECORDS`; form 1, per-pipeline layouts):

| a frame | |
|---|---|
| root views of tables' constant buffers bound by draws | 14,711 |
| of them a copy the list had already | 10,398 |
| copies made | 4,313 |
| their bytes | 14,650 KB |
| of the binds, read past the title's view | 349 |
| of the binds, through a table of views | 1,084 |
| root constants' copies asked out of the pool | 1,203 (288 KB), 115 of them starting on 256 bytes, 0 off 16 |
| fills of every kind done on the card from the buffer | 3,057 (886 KB) |
| fills left to the processor | 0 |

(These are the runtime's own lines. The owned-resources agent's 5,469 and 15.9 MB are another
reading of the same log; I did not reconcile the two.)

**Derived**:
- Every fill whose source lies in the buffer was done on the card, and all of them together,
  root constants and the other kinds of fill, are 886 KB a frame. So of the 14,650 KB of root
  constants' copies at most 886 KB (6 %) have their source in the reservation, and at least
  13,763 KB (94 %) lie outside it.
- By number: between 1,203 (those out of the pool, counted) and 3,057 (every card fill from the
  buffer, of any kind) of the 4,313 copies a frame have their source in the reservation, that is
  28 % to 71 %. How many of the fills from the buffer past its pool are root constants is **not
  known** from this log.
- The copies outside the reservation are at least 1,257 a frame and 10.9 KB each at the most
  favourable count; those in it are about 240 to 290 bytes each.
- So binding in place under the redirect takes away a third to two thirds of the copies and
  about a twentieth of the bytes. Where the other 13.8 MB a frame lie, and how much of them a
  program reads, is what the new line counts (15.6).

**An observation, not verified further**: a copy is as long as the title's view says the buffer
is (`size`), not as long as the program reads (`TableCbv::bytes`, "the bytes the program reads of
it at most"), although the copy's key in the list already holds that count
(`HostList::root_constants`: `(src, size, need)`; `root_constants_held` copies `size` bytes). If
the 10.9 KB copies are long views of which a program reads a few hundred bytes, the length of the
copy is the larger item, in either form. The new line gives both figures.

### 15.4 Which view can name the title's bytes in place

**Read** (2026-11-28, by a search of learn.microsoft.com; the pages were not read in full here,
the wording is as the search returned it; the debug layer is not installed on this PC, so no
wording of its own was seen):
- "Indirect Drawing" (https://learn.microsoft.com/en-us/windows/win32/direct3d12/indirect-drawing),
  of the addresses of root views: "The debug layer will validate the following restrictions on
  the address: CBV – address must be a multiple of 256 bytes. Raw SRV/UAV – address must be a
  multiple of 4 bytes. Structured SRV/UAV – address must be a multiple of the structure byte
  stride (declared in the shader)."
- "Using descriptors directly in the root signature"
  (https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-descriptors-directly-in-the-root-signature):
  only constant buffer views and views of raw or structured buffers can be root descriptors; a
  root descriptor has no size, so nothing bounds a read through it.
- This PC's `d3d12.h`: `#define D3D12_CONSTANT_BUFFER_DATA_PLACEMENT_ALIGNMENT ( 256 )`.

**Measured** (run 23, above): of the root constants' copies out of the pool 115 of 1,203 a frame
start on 256 bytes and none is off 16.

**Decided**: only a view of raw bytes can name a title constant buffer where it lies. Both
candidates are that same lowering: `VICTORY_ROOT_CONSTANTS=2` (per-pipeline layouts, registers
`t<n>` of the form's own space) and the fixed layouts' `VICTORY_TITLE_ROOTS_CBV=1`
(`victory_shader::emit::table_constants_form` is 2 for both), and one bind serves both
(`State::table_constant` with `raw`). So the switch is one and does not choose between them; what
is chosen is the family the measuring run stands on:
- **Form 2 on the per-pipeline layouts**, because against the redirect's reference run it is one
  change (form 1 to form 2 with the bind in place). The fixed layouts would add a second change
  whose own on against off is not measured (only `rl-ab1`'s four pairs: +7.8 ms, 1 of 4 lower;
  two plain runs are still owed), and alternating that switch lost the device 3 times of 3
  (14.4, 14.9).
- What it costs on the card (**measured** here, 13.5; and in `re_notes/rootcb.md` by the replay of
  one frame): a raw read is not folded as a constant buffer's is: 32 reads of one place 3.3 to
  3.6 ms against 0.72 ms, 4 reads 0.89 against 0.63 ms, each over 268 million threads; by the
  replay form 1 took 1.0 to 1.3 ms off the lists' 33 to 34 ms on the card and form 2 "changes
  nothing measurable". So against a form-1 reference the card is expected to pay about 1 ms a
  frame for raw reads, and the processor to save the copies that go.
- What is new to the title: form 2's own registers and widened root signatures have run in the
  replay only (1,223 of 1,233 pipelines made, picture equal, `re_notes/rootcb.md`); the lowering
  itself ran in the title through P4 (`p4-ab1`, `p4-ab2`).
- A third way, **not read**: a title patch that puts the frame allocator's constants on 256 bytes
  would let form 1 bind in place and keep constant buffer reads. Whether the allocator's callers
  can be made to do so was not looked at.

### 15.5 The switch: `VICTORY_CONSTANTS_IN_PLACE=1` (module `constplace.rs`; off by default)

It acts only when the title's buffer is on the mapping (`crate::ownbuf::redirected()`); asked for
without `VICTORY_OWN_BUFFER_REDIRECT=1`, or with a translation that does not read tables'
constant buffers as raw bytes, it binds nothing in place, says so once, and its counts run.

- **The decision** (`constplace::decide`, pure): the title's view of `size` bytes at `address`,
  of which the program reads `reads`, is bound at the card address of its first byte (the
  buffer's card address plus the offset) if the translation reads raw bytes, all of the view lies
  in the buffer, the program stays inside the view, and the address is on 4 bytes. Otherwise it
  is a copy as before, with the reason: the translation's form, elsewhere, read past the title's
  view, off 4 bytes, no constant buffer there.
- **The bind** (`State::table_constant`, ahead of everything else there): the address is
  returned before any copy is asked of the list; no step is queued, nothing is kept (the buffer
  stands for good), nothing is told (the title writes the buffer itself).
- **The table of views** (`State::table_constants_rest`, constant buffers read at offsets the
  program computes): the slot is made a raw view of the title's bytes in the buffer itself
  (`HostHeap::raw_at`, whose own rule of an offset on 16 bytes is kept), in place of a view of a
  copy.
- **No new exposure in time**: run 23's fills out of the buffer were already done on the card
  from the buffer when the submission ran, after the title's processor had gone on; in place
  reads the same memory when the draw runs.
- **What is left is counted** (`constplace::copied`, the line `constants in place per frame`):
  views bound in the buffer by its part (pool, fourth and fifth placeholder) with the bytes they
  name; and what stays a copy by where its bytes lie (the buffer's parts, the tiled heap's two
  sides where `crate::ownres::side_of` knows them, else title memory by its top four address
  bits, or above 4 GiB), root views and the table of views apart, each as binds, copies made,
  KB copied and KB of them the programs read at most; and the reasons. The counts are per
  thread and handed over every 1,024 binds.
- **With the switch absent nothing changes**: `constplace::asked()` is read once and the bind
  then makes the same call as before (`HostList::root_constants`).

**Seams**: none in `rootcb.rs` (its `placed` and `tell` keep places by frame under a lock and
keep a buffer; the reservation stands for good and its address is arithmetic, so neither is
used; `rootcb::count(Count::Placed)` counts the binds as before). In `ownbuf.rs` one accessor,
`pub(crate) fn extent() -> Option<Extent>` (the parts of the buffer once made). In `host.rs`
`HostList::root_constants_fresh` beside `root_constants` (the same copy, and whether it was made
for this ask), for the counts. For the owned units' copies elsewhere (the owned-resources agent's
half of the proposal) `rootcb::tell`'s lifetime by frame is what does not fit a copy that stands
for good; nothing was built for that here.

### 15.6 Built and tested (**measured**, 2026-11-28 09:46 to 10:15, through the machine queue)

Commits: `e6c01a81e` (the merge alone; not built apart from what follows) and `3f2f116a6` (the
switch). The tree of `3f2f116a6` builds in the `diag` profile with `--features diagnostics`
(2 warnings of `victory-gpu`, both in files that came with `fast/next`: `texsites.rs` a field
never read, `viewstore.rs` two methods never used).

- `rootlayout` and `constplace` tests: 20 passed, 0 failed, 1 ignored (the timing).
  - `constplace::tests::a_constant_buffer_in_the_buffer_is_bound_at_the_card_address_of_its_first_byte`:
    in each part of the buffer, on 16 bytes and not on 256, the decision is the buffer's card
    address plus the offset; across an end, outside it, without a buffer: a copy ("elsewhere");
    with a constant buffer view (form 1): a copy ("the translation's form"); read past the
    view, off 4 bytes, no constant buffer: a copy with that reason.
  - `what_is_left_is_told_by_where_its_bytes_lie`, `the_line_lists_the_copies_by_region_and_kind`,
    `without_the_switch_nothing_goes_in_place`.
  - The card test `a_raw_root_view_reads_what_the_processor_stored_through_the_buffers_mapping`
    (RTX 3080 Ti): in a buffer made by the owned buffer's own `make_as` in card memory the
    processor maps, the processor stores 64 bytes of constants through the mapping, nothing
    else is done with them, and a raw root view bound at the decided address reads them; other
    bytes every round; views in the pool and in both placeholders, the sums stored in a buffer
    of their own and in the buffer itself: "6 stores through the mapping read right through raw
    root views bound in the buffer, nothing copied".
- The whole of `victory-gpu`'s tests on the same tree: 757 passed, 0 failed, 47 ignored;
  `tests\replay.rs` 1 passed; `tests\replay_big.rs` ignored (it takes gigabytes).

**What no test here shows**: `State::table_constant` itself with a title's list (the bind is
reached only with the title: the unit test covers the decision it returns on, the card test the
read); that "0 bytes copied, 0 fills" holds in a run is read from the run's own lines (`constants
in place per frame`: views bound in the buffer; `constants as root views per frame`: copies made;
the owned buffer's fills line), not from a test. The picture and the time are **not known**.

### 15.7 The binary and its cache (**measured**, 2026-11-28 10:16 to 11:16)

- Staged at the settled path: `bench\rootlayout-exe\victory.exe` is `3f2f116a6` (also beside it
  as `victory-3f2f116a6.exe`); what stood there is kept as `victory-d80bb0210.exe` (with its
  `.pdb` and the two small launchers under the same suffix).
- The cache: `bench\rootlayout-exe\cache-place`.
  - **Its book is the redirect runs' own.** `tools/bench/rootlayout/book_keys.py` (keys only are
    read): the book of `ownbuffer-exe\cache-own` holds 83,619 pipelines, 58 of them in no book
    of this branch's caches; 47 of those 58 are drawn with (they are in that cache's early list
    and in this branch's too, so this branch's warm steps could never make them ahead; why its
    book never took them was not looked into). So `known-pipelines.bin` and `known-shaders.bin`
    of `cache-place` are **hard links** to that cache's files (no copy of the title's code; the
    warm step only reads them; their size and time did not change). A hard link is the same
    file: a run with `cache-place` that meets a pipeline the title newly creates adds it to the
    owned-buffer agent's book as well. With the same settings no new pipeline is expected; **it
    is not excluded**, and the owned-buffer agent should know.
  - The early list is a copy of that cache's `early-pipelines.txt` (3,263 keys; text; all of
    them in that book). Every per-pipeline-form key this branch's runs drew with is in it, and
    8 keys more that only the redirect's runs drew with.
  - The translation: `VICTORY_ROOT_CONSTANTS=2` on the installed settings gives translation
    `d665f6ac…7b3` (fingerprint `94e57b128fdccbc5`), **the same with and without the redirect's
    set and the switch** (planned both ways), another than form 1's (`3d4699ac…2e0`).
  - The warm step (`tools/bench/rootlayout/warm_place.py all`, 4 processes; log
    `rootlayout-exe\warm-place-a.txt`): 3,263 made in 1,270 s (7 have no host pipeline: the
    refused compute pipelines; 0 ended their process; median 279 ms, p90 5.5 s, the longest
    52 s), 3,263 in the library in 1,543 s (0 not saved); `host-pipelines.bin` 300 MB.
  - The plan after it: "3263 made before, 0 bad; 0 to make", "0 to put in the pipeline library".
    A run's own `made=0 loaded=…` line is the check at its start; no run has been made.
- P4's forms (fixed layouts) are **not** in this cache: it has no `known-roots.bin` (the title
  root signature each pipeline names), which a run under `VICTORY_TITLE_ROOTS=1` writes.

### 15.8 The run asked for (not made; written before it)

**Purpose**: with the redirect, whether binding tables' constant buffers where the title wrote
them holds the picture and what it does to the frame, the preparing thread and the list threads;
and the table of what is left as copies, by where the bytes lie and by how much of them the
programs read.

**The change**: the redirect's set as the owned-buffer agent fixes it for its run 24, plus
`VICTORY_ROOT_CONSTANTS=2` and `VICTORY_CONSTANTS_IN_PLACE=1`, for the whole film, no
`VICTORY_AB`; binary `bench\rootlayout-exe\victory.exe` (`3f2f116a6`), `VICTORY_CACHE_DIR` =
`bench\rootlayout-exe\cache-place`; `--console series-s`; `VICTORY_CAPTURE` with
`VICTORY_CAPTURE_WORLD=1` and `VICTORY_CAPTURE_DENSE=all` for the picture. Compared with run 24
over the same film seconds (`tools/bench/rootlayout/film_pairs.py`, `stretch.py`).

**What it can say**: the picture; `made=0`; views bound in the buffer and copies left, by region;
the time against run 24.
**What it cannot say alone**: which part of a time difference is the bind in place and which is
form 2's raw reads on the card (the replay puts those at about 1 ms a frame against form 1), nor
what the difference of the two binaries is worth (this one is `fast/ownbuffer` `026607813` with
this branch; run 24's carries that agent's later work). The switch reads through the alternation
(`VICTORY_AB=8,VICTORY_CONSTANTS_IN_PLACE` changes only the address a view is bound at, no root
signature and no pipeline, unlike `VICTORY_TITLE_ROOTS`), so a second run could take the two
apart in one film; it is not asked for.
**What to expect, from 15.3**: at most 3,057 fills a frame and 886 KB go; at least 13.8 MB a
frame of copies stay, and the line says where they lie.
**Not counted against the switch**: the seven refused compute pipelines, the dropped ray-tracing
builder draws, the tone banding in the car close-up (121 to 151 s).

### 15.9 The run as granted: `place1` (written before it; replaces 15.8's request)

**Told** (parent session, 2026-11-28 about 11:20): the run is granted, one run, whole film, with
changes. Its result is its counts and its picture and the in-run comparison below; a whole-run
time against a run from another folder is not a time result on this machine. Not run 24's set:
run 23's settings as that run used them.

**What was built for it** (after 15.5; tests in 15.10):

1. **`VICTORY_CONSTANTS_READ_LENGTH=1`** (off by default; `constplace::copy_length`, pure): a
   copy of a table's constant buffer takes no more of the title's bytes than the program reads
   at most at offsets its code names (`TableCbv::bytes`), and never more than the title's view.
   A buffer also read at an offset the program computes (`TableCbv::dynamic`) keeps the view's
   length and is counted apart (kind `computed`); a bound of nothing is taken as no bound.
   **Read**: the copy's room is `max(taken, read)` bytes rounded up to 256 and zeroed past what
   is taken (`HostList::root_constants_held`), so a shorter take changes only how many bytes
   are filled; `host.rs` is not touched for it.
   **Safe to change while the title runs** (read): a copy of either length holds every byte its
   program reads; the list's key of a root view's copy is `(source, bytes taken, bytes read)`,
   so a copy of another length is another copy; a table of views made before the change keeps
   its copies (`rest_tables`), which hold what is read too. Nothing kept across the change is
   wrong.
2. **The line by region**, `constants in place per frame`: per region and kind of bind
   (`root`, `table`: a slot of the table of views read at named offsets, `computed`) binds,
   copies made, KB copied, KB of them the programs read at most. Regions (names as the owned
   buffer's account has them): `res-pool`, `res-p4`, `res-p5` (the buffer on the mapping),
   `res-low` (the reservation's first two parts, ordinary memory), `tiled-cpu`, `tiled-card`
   (loaded chunks lie on the tiled heap's card side: **told**, `re_notes/ownbuffer.md` 32),
   `image` (the title's image), `stack` (a thread's stack between its limit and its base as the
   thread's `NT_TIB` says, looked at every 8th line), `heaps-9` (`0x9........`, the general
   heaps: **told**), `pool-a` (`0xa........`, the transient pool: **told**), `below-4g`,
   `elsewhere`.
3. **The largest places**, every 32nd line (`constants left as copies, the largest places`):
   for the four regions with the most bytes copied since the last such line, the eight places
   (title address and view length) whose copies took the most bytes, with the kind, the most a
   program read, the copies and KB, and what holds the address: the title buffer object with
   how the title made it (`port_classes::way_at`: the image offsets the creation returns to,
   usage, flags, class), else the offset in the title's image, else the allocation as the
   system says it. **Not in it**: the return address of the title's bind call. The layer
   keeps no caller with the title's list calls (**read**: `callers::outside` is asked at buffer
   and texture creation only), and the copy is made when the draw is translated; the object
   and its making are given instead.
4. **The cache's book is its own now**: the two hard links of 15.7 are replaced by copies inside
   the cache folder (same bytes; `cache-own`'s files are single again). No `host-pipelines.bin`
   was copied or linked at any time: this cache's library was made from empty by its warm step.

**Purpose**: (a) whether the picture holds with tables' constant buffers read as raw bytes
through form 2's own registers and bound in the title's buffer; (b) what is bound in place and
what stays a copy, by region and kind, with what the programs read of it; (c) in the same run,
what a copy as long as the program reads does to the frame, the preparing thread and the copies
to the card, by 8 s phases.

**The change**: run 23's settings (`tools/bench/ownbuf/go.py` "23" of `fast/ownbuffer`: `BASE`,
`CANDIDATE`, `VICTORY_OWN_BUFFER_REDIRECT=1`; `bench.py run --console series-s --sample 150`),
with one forced difference: run 23 alternated `VICTORY_OWN_BUFFER_REDIRECT_RECORDS` and this
run's alternation is taken, so the side store's set is fixed (`=1`, the set run 23 found level
with the reference and section 32 there fixes). Plus `VICTORY_ROOT_CONSTANTS=2`,
`VICTORY_CONSTANTS_IN_PLACE=1`, `VICTORY_AB=8,VICTORY_CONSTANTS_READ_LENGTH`,
`VICTORY_CACHE_DIR` = `bench\rootlayout-exe\cache-place`; capture dense with the world
(`frames-place1`), timeline at 200, 208, 216, 224 s (`tl-place1`), sampler off, no stacks.
Binary: `bench\rootlayout-exe\victory.exe` at this section's commit.

**Gates, read first**: `made=0` and no line of the world with pipelines being made; driver
background threads CPU a frame; device kept, exit code 0, the film whole; the switches as the
lines say them.
**Then**: the picture from the captured frames (the close-up at 121 to 151 s for bands: this
library was warmed from empty); `tools/bench/rootlayout/constplace_lines.py` (the counts by set,
region and kind, the largest places); `phases_rl.py` (by pairs of phases: frame, preparing,
copies to the card ms and MB, the submitting thread, list threads).
**Not counted against the switches**: the seven refused compute pipelines, the dropped
ray-tracing builder draws, the tone banding in the car close-up (it is looked at and said, not
counted).

### 15.10 Built and tested for the run (**measured**, 2026-11-28 11:32 to 11:39, through the machine queue)

Commit `8fc0be92a`. The tree builds in the `diag` profile with `--features diagnostics` (the same
2 warnings as in 15.6). `rootlayout` and `constplace` tests: 24 passed, 0 failed, 1 ignored (the
timing). New among them:
- `a_copy_is_as_long_as_the_program_reads_and_never_longer_than_the_view` (the length decision:
  a long view read a little, a view read whole or past its end, a computed offset, a bound of
  nothing, no buffer, and the switch absent);
- `what_is_left_is_told_by_where_its_bytes_lie` (the twelve regions and their order);
- `an_address_is_in_a_stack_between_its_limit_and_its_base` and
  `this_threads_stack_is_among_the_stacks` (the stacks as the system has them hold a local of
  the test's own thread, and that thread's base);
- `the_largest_places_of_the_largest_regions_are_written_out` (places add up, the largest
  regions and places come first, the half that took the fewest bytes goes when too many are
  held);
- `without_the_switches_nothing_changes`.
The whole of `victory-gpu`'s tests on the same tree: 761 passed, 0 failed, 47 ignored; the
replay test 1 passed; the large replay test ignored.

**What no test shows**: the bind and the copies with a title's list (as in 15.6); that the stacks
of the title's threads are found as this test's own is (they are threads of the process like any
other: assumed); that `port_classes::way_at` knows the objects the samples fall in (it does while
the title's buffer creation tells the layer, `VICTORY_PORT_CLASSES=1` in the set: the run's
lines say).

### 15.11 The run `place1`: what it says (**measured**, 2026-11-28 12:14 to 12:33; read afterwards)

**Two title runs were made where one was granted. My mistake.** The run was queued as one
background script of three steps (plan, again, run). I stopped that task to add a check on the
plan step and queued the corrected script. The stop did not end the first script's shell: when
its plan process was ended by hand, the old shell went on to its run step, took a ticket and ran
the title (run A, `20261128-121446-place1`), before the corrected script ran the plan and the
title (run B, `20261128-122724-place1`). Both went through the machine queue, both with the
same binary (`8fc0be92a`), settings and cache, both wrote into `frames-place1` (run B's dense
stream replaced run A's; run A's full-size frames remain beside run B's). **Rule from it**: a
queued script of several steps is not stopped half-way; if it must be, its shell is ended too.

Run A is **neither a time nor a picture result**: 12 of its 46 frame lines of the world have
pipelines being made (`made=0 loaded=3251`, 633 slow loads of 264 s: the library's first load
by this binary), driver background threads 119.9 ms a frame. Its counts agree with run B's
(`heaps-9` computed, switch off: 1,041.5 binds and 13,843.9 KB a frame). Everything below is
run B unless it says otherwise.

**Gates, run B** (351 s, world 247.2 s, 42 phases of 8 s):

| gate | read |
|---|---|
| pipelines | `made=0 loaded=3235`, no host pipeline compiled in the run, 0 of 47 frame lines of the world with pipelines being made; the plan before it: 0 to make, 0 to put in the library |
| device | kept; no ERROR line; outcome ok, exit code 1 (as runs p4-ab2, 23 and 24: the harness's end) |
| switches | in place on throughout, read length off and on by phase, as the lines say them |
| driver background threads | **114.1 ms a frame (median 123, most 193): above the gate of about 100, so this run gives no time result** |

The driver's threads were busy although the binary was staged at the settled path: the binary
and the library were new (translation `d665f6ac`), and this was the second title run on that
library after its warm step.

**What is bound in place and what stays a copy** (run B, read length off, 101 lines, a frame):

- **9,918 views bound in the buffer where the title wrote them** (7,735 in the pool, 1,990 in
  the fourth placeholder, 193 in the fifth; 4,221 KB named, none copied, no fill).
- Left as copies: 4,141 binds, **1,326 copies made, 14,112 KB copied, 13,982 KB of them read by
  the programs at most**. Why not in place: 3,781 lie elsewhere, 296 have no constant buffer
  there, 360 are read past the title's view.
- Against run 23 (4,313 copies and 14,650 KB a frame by the runtime's older line; this run's
  same line: 1,383 copies, 14,125 KB): the bind in place takes about 2,930 copies a frame (68 %)
  and about 525 KB (3.6 %).

| region | kind | binds | copies made | KB copied | KB read at most |
|---|---|---|---|---|---|
| `heaps-9` | computed | 1,038 | 1,038 | **13,795** | 13,795 |
| `heaps-9` | root | 2,640 | 199 | 310 | 183 |
| `elsewhere` | root | 103 | 39 | 4.2 | 1.9 |
| `res-pool` | root | 360 | 49 | 1.8 | 1.8 |

Nothing was counted in `res-p4`, `res-p5`, `res-low`, `tiled-cpu`, `tiled-card`, `image`,
`stack`, `pool-a` or `below-4g`. The tiled heap's two sides are known to the run only with the
owned resources on, which this set has off, so a copy out of a loaded chunk would have been
counted under `elsewhere` here; `elsewhere` is 4 KB a frame, and the largest eight of its 28
places are the small objects named below. **99.96 % of the copied constant bytes lie in
the general heaps at `0x9........`**, and 97.8 % of all of them are read at offsets the
programs compute (kind `computed`: the table of views, a fresh copy for every ask).

**The largest places** (one window of 32 lines, both sets; every one is offset 0 of a title
buffer object of class "written once" as `port_classes` has it, made through `title+0xb69420`
(its call returns to `title+0xb694cf`), usage 0x104, memory flags 0x1605, bytes copied in at
creation, table `title+0x61e0360`):

| place | kind | copies | KB copied | the creation is called from |
|---|---|---|---|---|
| `0x99571aa00+0x7e30` | computed | 233,225 | **7,338,034** | `title+0x15e40a6` |
| `0x979befa60+0x340` | computed | 211,583 | 171,536 | `title+0xccc594` |
| `0x99449ed80+0xd60` | root | 37,905 | 112,012 | `title+0x15e4056` |
| `0x948a0fbb0+0x220` | root | 117,095 | 60,322 | `title+0xcd3955` |
| `0x961119b10+0x800` | computed | 17,776 | 35,552 | `title+0xcca1c9` |
| `0x948a0f8b0+0x300` | computed | 11,268 | 8,451 | `title+0x570ad81` |
| `0x961bcfd00+0x230` | root | 17,822 | 7,850 | `title+0x5708fec` |
| `0x961a8fb00+0x220` | root | 5,938 | 2,814 | `title+0xcc4c31` |

**One object takes 94.8 % of the region's bytes in that window** (7,338,034 of 7,743,352 KB):
about 430 copies and 13.4 MB a frame. `elsewhere` (`0x5........`, about 4 KB a frame): objects of
0x70 bytes made `title+0x4ec5496 < title+0x213e627`, usage 0x4, flags 0x1600, memory brought,
table `title+0x61e0350`. `res-pool`: no buffer object; these are the binds read past the
title's view (1.8 KB a frame).

**The allocation, read in the decompiled C** (`text_0015.c`, function `title+0x15e3f90`, 1,918
bytes, one caller `title+0x57780e0`; nothing of it copied here). When its argument is 2 it makes
two buffer objects through `title+0xb69420` (274 bytes, 41 callers: the creation the samples
name), each from a description with usage 0x104 and a block of the stack as the bytes copied in:

- `title+0xb69420(title+0x8492dd0, 0xd6, 0x10, 1)`, description size 0xd60, returning to
  `title+0x15e4056`: the object of the third row;
- `title+0xb69420(title+0x849ac40, 0x7e3, 0x10, 1)`, description size 0x7e30, returning to
  `title+0x15e40a6`: **the object of the first row, a global of the image at `title+0x849ac40`
  holding 0x7e3 (2,019) entries of 16 bytes**.

**Derived**: count times entry size is the view length the run measured, for both. **Not read**:
what the entries are, who writes them and how often, and whether the title's processor code
reads them back. Users of the global seen by name only: a call through a table with arguments
`(object, out, 7, 0)` in `text_0032.c`, a bind through a list method at `+0x98` with a slot kept
at `+0x5540` of a context in `text_0050.c`, and `title+0x4dbce00(x, 0, object)` in
`text_0054.c`. "Written once" is the layer's class by the writes it sees at the creation; the
title writes its general heaps without telling the layer, so the class does not say the bytes
stay as they are.

**The read length in the same run** (alternated by 8 s phases; not a time result by the driver
gate):

| | read length off | read length on |
|---|---|---|
| frame line, mean of its lines (18 and 22 lines): ms a frame | 56.5 | 56.6 |
| preparing thread ms | 37.5 | 38.5 |
| copies to the card ms / MB | 17.4 / 30.3 | 19.3 / 30.3 |
| by phases from 16 on (14 each), medians: ms a frame mean / median | 58.25 / 55.25 | 58.25 / 52.85 |
| preparing ms / copies to the card ms / MB | 37.33 / 17.55 / 30.50 | 38.80 / 19.33 / 31.18 |
| constants copied, KB a frame (`heaps-9` root) | 310.4 | 182.5 |

By pairs of neighbouring phases (13 pairs): ms a frame 0.999 of the neighbours (7 of 13 lower),
preparing 0.968 (7 of 13), copies to the card ms 1.096 (5 of 13 lower), constants copied
0.992 (9 of 13 lower). **The read length takes 128 KB of 14.1 MB a frame (0.9 %) and nothing
that the frame, the preparing thread or the copies to the card show.** It cannot touch the
large item: that object is read at computed offsets, so its copy keeps the view's length, and
what the programs read of it at most is all of it.

**Picture** (run B; sheets in `bench\rootlayout-exe\sheets-place1`, looked at):

1. **The film stood still for 16.8 s after the beach shot, and run 23 does not show that.**
   From frame 5152 (165.2 s) to frame 5559 (182.0 s), 408 frames, the picture is one dark
   standing picture of the beach at dusk with the woman alone (mean light 14 of 255 against 100
   before; mean change from frame to frame 0.29, grain only), then the film goes on with the
   next card and is 16 s behind run 23 to the end (at 196 s: this run the credits card, run 23
   the sofa; at 206 s: the kitchen against the sofa). The first frames of it: frame 5152 a
   coarse dark shore, 5153 the woman lit orange before a black sky, 5154 the sky there. It
   begins in a phase with the read length off and runs through one with it on. Run A's full
   frames at 196 and 206 s show the sofa as run 23's do, so **the same binary and settings do not
   always do it**. The lines of that time say nothing about it (no warning but one unmirrored
   view, no pipeline made, 860 and 911 draws a frame). **Cause unknown**; the bind in place is
   not shown to be clear of it by one run without it.
2. Apart from that the film is whole on the sheet of 12 frames (10 to 230 s): scenes and cards
   as run 23 has them, the beach with its known dark patch in the sky.
3. **The close-up at 126 s shows the same tone steps as run 23's**, in a library warmed from
   empty: the cheek at true size looks alike in both, and measured alike (red levels used 70 of
   93 against 66 of 91; mean run of equal red along a row 1.15 px in both; neighbours differing
   by 2 or more 54.2 % against 53.9 %). No frame known to be free of bands was at hand to
   measure against, so this says "as run 23", not "banded" by a measure of its own.
4. One-frame candidates: 128 in 1,828 frames with the read length off (70.0 per 1,000), 171 in
   1,911 with it on (89.5 per 1,000); run 23: 70.8, run 17: 75. The two sets cover different
   film, so the rates are not a comparison of the switch (rule: a switch-off run over the same
   film windows). Of 371 hits 53 are kept by the rule and were looked at: scene cuts, card
   changes, grain in the dim rooms, the standing stretch's first frames. **One card change shows
   two frames of horizontal strips of both cards with colour fringes** (frames 5783 and 5785,
   195.6 s, read length on); run 23's same change (frames 4406 to 4411) is a flicker between
   the two cards with one colour-split ghost frame, so the change flickers by the film's own
   making, but the strips were seen in this run only. Not counted as a fault, not cleared.

**The two counts of run 23 against each other**: both are means of the line `constants as root
views per frame`; 4,313 copies and 14.65 MB is the mean of the 236 lines that follow a frame
line of 500 draws or more; the owned-resources agent's note says it averaged from the first
frame line with 2,000 draws, which on the same log gives 4,284 copies and 14.6 MB (231 lines),
and the lines after frame lines of 2,000 draws or more give 4,890 and 15.3 MB; its script
`r23_split.py` prints no such line, so 5,469 and 15.9 MB could not be made again here and the
difference is **unexplained**.

**What follows for the bytes outside the reservation**:

- **Redirecting is the larger item, and it is one allocation, not the general heap.** One
  object of 0x7e30 bytes made at one place (`title+0x15e3f90`, the creation returning to
  `title+0x15e40a6`, the global at `title+0x849ac40`) is about 13.4 of the 14.1 MB a frame; its
  sister of 0xd60 bytes from the same function is the third largest. With these two on the
  mapping the bind in place takes them as it takes the pool's (the view begins at the object's
  start, so the 4-byte rule holds), and no copy and no fill is left for them.
- **Shortening the copies is 0.9 %** and cannot reach that object.
- **Before the patch, two things to read** (decompiled C, the three users above): whether the
  title's processor code reads the table back, because loads from card-mapped memory cost 0.8 to
  3.4 us each on this PC and a table read in volume must not go there; and how the title writes
  it (whole each frame, or entries).
- **Smaller, and independent of the patch**: the table of views makes a copy for every ask
  (`HostList::root_constants_held`), where a root view's copy is kept for the list
  (`root_filled`). One copy of a source for a list would take the 430 copies a frame of this
  object down to the number of lists that use it. Not built: whether the title writes the
  table between two draws of one list is the same unread question.

**For the owned-buffer agent** (its files, changed only in this worktree's copy; to be taken
over or named differently there): `ownbuf::extent() -> Option<Extent>` (the buffer's start, the
two placeholder starts, the end), used by `constplace::buffer`; `ownbuf::redirect_low() ->
Option<(usize, usize)>` with `ownbuf::redirect::low_start()` (the reservation's first two
parts, for the region `res-low`).

**Not in the samples**: the return address of the title's bind call (15.9 item 3); the object
and its making stand for it.
**Still owed**: on against off for the fixed layout as two plain runs; the removal's three
deciders (14.9); what makes the film stand after the beach shot.

## 16. The title's constants table: its users, the cure built, the standing film, the switches and the keys (2026-11-28, from 13:00; built and tested, not run on the title)

Offline work after run `place1` (15.11): about 95 % of the constants still copied a frame are one
table of the title's. No title run in this section.

### 16.1 The table's users (build 1.0.2.1; each line **read** in the decompiled C and the disassembly, or **derived**)

Two buffer objects that are globals of the image, made together:

| object | elements | bytes | the title's own copy (an array of the image) |
|---|---|---|---|
| `title+0x849ac40` | 0x7e3 of 16 bytes | 0x7e30 (32,304) | `title+0x8492e10` |
| `title+0x8492dd0` (the sister) | 0xd6 of 16 bytes | 0xd60 (3,424) | `title+0x8492070` |

- **Made** (**read**): `title+0x15e3f90`, called with 2 (one caller, `title+0x57780e0`), makes both
  through `title+0xb69420(object, elements, 16, 1, initialiser, usage 0x104, 0)` (calls at
  `title+0x15e4051` and `title+0x15e40a1`). That routine calls the creation at `title+0xb694ca`
  (a call of the jump at `title+0x4ec54f0`, which goes to `title+0x6dc20`).
- **The creation** `title+0x6dc20(object, initialiser)` (**read**): the initialiser is three
  words, bytes to copy in, how many, and memory to use instead of allocating. With no memory
  named it takes memory of the title's general heaps (`title+0x2474690`), sets bit 4 of the
  object's byte at +0x10 (the object owns the memory) and copies the bytes in. With memory
  named it copies nothing and does not own the memory. Then it places a resource at that
  address (device method 0x428) and keeps the memory at object+0x18, the resource at
  object+0x20, and, for usage bit 4, a constant buffer view record of the address at
  object+0x38.
- **The bytes copied in at the creation** (**read**, disassembly of `title+0x15e3ffb` to
  `title+0x15e40a1`): a block of `title+0x15e3f90`'s own stack, taken with the stack probe
  right before each call and written by nothing. So the tables start with whatever that stack
  held; the title relies on no starting value.
- **Written** (**read**): `title+0x545bfa0` (16,351 bytes; one caller, `title+0xd3ac70`, which
  has no caller in the index: reached through a pointer). It fills the two arrays of the image
  (with `title+0x545ff80`) and sends each array **whole** to its object: a state change through
  `title+0x4dbce00` (code 0x119, guarded by the object's word at +0x12), an update record
  {kind 1, the array, its size, the object, offset 0}, `title+0x52dd400`, which goes to
  `title+0x4f4210`, then the state back (0x107).
- **How the update reaches the buffer** (**read**, `title+0x4f4210`, kind 1 into a buffer): for a
  size below the word at `title+0x75df1cc`, a block of the transient pool
  (`title+0x4d9f3e0(context, size, 0x10)`), a processor copy array to block, the list's method
  0x78 (`CopyBufferRegion`: destination the object's resource, source the pool's resource at the
  block's offset), then the block is given back (`title+0x4da9f50`). Otherwise a temporary
  buffer object (`title+0xad0ad0`), locked, written, unlocked, and the same list call. The value
  of the word at `title+0x75df1cc` is **not read** (it is data set at run time).
- **How often** (**derived**, not read): at most once for each call of `title+0x545bfa0`; how
  often its caller runs in a frame is not read. The count of the new line (16.3) will say it.
- **Bound** (**read**): `title+0x50cfe60` (15 callers) binds the larger object as a constant
  buffer slot (the context's slot cache at +0x5540, the list's method +0x98, the slot's key at
  `title+0x849b42c`). **Measured** in `place1` (15.11): about 430 binds a frame through the table
  of views, read at offsets the programs compute, 13.4 MB a frame copied for them.
- **Other references** (**read**): `title+0x3273ad0` hands both objects to a visitor as
  `(object, key, 7, 0 or 1)` (a declaration, not a lock); `title+0x3271f00(1)` releases both at
  shutdown.
- **Processor reads of the tables' memory** (**derived**): none found. No code that names the
  objects reads their memory (+0x18) or their resource (+0x20) on the processor; only the state
  word at +0x12 is read. The title's own copy is the two arrays. A generic lock by other code is
  not excluded by a search by name; **measured** in `place1`, the larger table had the class
  "written once" with the lock hooks placed, so no lock of it was seen in that run.
- **Threads** (**derived**, not read): the update is recorded on the thread that runs
  `title+0x545bfa0` (its context at TLS+0x12a8); the binds come from the threads that record
  lists.

### 16.2 The form chosen

The processor does not read the table back, so the first form of the brief holds: **the table's
memory is card memory the processor maps, and the views are bound in it.**

1. The creation is answered with memory of ours: at its first instruction the initialiser's third
   word is set to a place in a buffer of ours. The title's routine then places its resource
   there by its own code, copies nothing in (the bytes were unwritten stack, 16.1) and owns no
   memory. No instruction of the title's is changed beyond the creation's existing hook.
2. The title's copy into a table (`CopyBufferRegion` on our list) is recorded **on the card, at its
   place in the list**: out of the title's graphics buffer on the card where the pool's block
   lies there (the redirect), else out of the list's upload memory filled at submission. A view
   ahead of the copy reads the old bytes, a view behind it the new ones, as on the console.
3. A view of a table is bound in the buffer of ours at the card's address of its first byte, for
   a translation that reads tables' constants as raw bytes (form 2, or the fixed layout with
   `VICTORY_TITLE_ROOTS_CBV=1`). Nothing is copied and no fill is queued.

The second form of the brief (one copy per list and table generation) is not built: it is not
needed while the first holds.

What it leans on, and what shows if it does not hold:

- Nothing reads the tables' memory on the processor (16.1). A reader would read card memory
  through the bus (0.8 to 3.4 microseconds a load) and get the bytes the card has. A view the
  module refuses is such a reader: counted in the line, and to be 0.
- The switch is read once; where a table lies is decided when the title makes it. It cannot be
  alternated in a run.
- The copy on the card uses the layer's pattern for card copies at their place
  (`host::place::wait_for_all` before and behind it). The debug layer is not installed, so the
  state rules are checked only by the card test's results (16.4), as for the owned buffer.

### 16.3 What was built (branch `fast/rootlayout`; switch `VICTORY_CONSTANTS_TABLE=1`, off by default)

- `crates/victory-gpu/src/consttable.rs` (new): the two tables as read; the byte check of the
  build (`build_checked`: both `lea rcx, [object]`, both calls of `title+0xb69420`, that
  routine's call of the jump, and the jump to the creation, each at its offset and pointing
  where read); the decision for a creation (`creation`: the object, its elements, its usage, the
  initialiser's words and the return address `title+0xb694cf` must all be as read, else the
  table is left alone and the log says why); the buffer of ours (64 KiB, the larger table at 0,
  the sister at 0x8000); the binds, the copy and the line.
- `crates/victory-gpu/src/host/tablecopy.rs` (new): `HostList::table_copy`, the card copy at its
  place.
- Small edits in shared files: `port_classes.rs` (`making` calls `consttable::making` first),
  `list.rs` (`copy_buffer_region` asks `consttable::copy` first), `draw.rs` (`table_constant` and
  `table_constants_rest` ask `consttable::bind` and `consttable::slot` first), `constplace.rs`
  (a region `own-table`, the 13th, for copies out of the buffer; the frame line calls the
  table's line), `host.rs` and `lib.rs` (the modules; `constants_table_wanted`),
  `victory-hle/src/lib.rs` (its re-export), `apps/victory/src/run.rs` (a block that places the
  creation's hook `buffer_hook::MAKING` for this switch where neither `VICTORY_PORT_CLASSES` nor
  `VICTORY_OWN_RESOURCES` placed it; the classes stay off in that case).
- **The seam in the owned buffer's file** (`ownbuf.rs`, my copy; for the owned-buffer agent to
  take over): `ownbuf::mapped_beside(bytes: u64) -> Option<(ID3D12Resource, usize, u64)>`: a
  second buffer made as `B` is (`make_buffer(device, bytes rounded up to 64 KiB, true)`), zeroed,
  returned as (buffer, the mapping's address, the card's address), heap and buffer kept for the
  run. A second small buffer and not room in `B`: `B`'s layout is the title's graphics buffer
  under the redirect, and the table must also work without the redirect. (`make_buffer`'s own
  log line still says `B`.)
- With the switch off nothing changes: `consttable::making`, `bind`, `slot` and `copy` return at
  their first test (the switch, or a start address of 0), and the launcher's block is not
  entered.
- The line, once a frame line: `constants table per frame (VICTORY_CONSTANTS_TABLE, n of 2 tables
  over card memory of ours): … views bound in it (… root views, … slots of the table of views; …
  KB named, none copied, no fill); … views refused and copied out of card memory by the
  processor [why]; the title's copies into it: … on the card at their place (… out of the title's
  buffer on the card, … through upload memory; … KB), … left to the processor at submission
  (… KB)`. The bytes still copied stay in `constants in place per frame` by region; a copy out
  of the buffer of ours is the region `own-table`.
- `tools/bench/rootlayout/constplace_lines.py` reads the new line by set (checked against a line
  in the runtime's format and a made-up log).
- What depends on other switches: the translation must read tables' constants raw (form 2 or
  the fixed layout's raw form), else the creation is left alone and the log says so; card
  memory the processor maps must exist (Resizable BAR), else the same.
- Beside the classes and the owned resources (**read**): the creation's initialiser then names
  bytes and memory instead of bytes alone. `port_classes::class_of` and `ownres::buffer_made`
  both decide by the bytes bit alone, so the table keeps its class in both ("written once,
  filled"; "R4 with bytes"). Under `VICTORY_OWN_RESOURCES` that module therefore still takes the
  table's range as its own (`plausible` accepts any address), now at an address in the buffer of
  ours. This module asks first in the bind and in the copy, so the table's views and copies are
  its; the two switches together are **not tested**. The seam for the owned-resources agent:
  leave out ranges for which `consttable::holds(address)` is true. (The same table is taken as
  "with bytes" by that module today although the title rewrites it through the list: that is
  there without this switch.)

### 16.4 Built and tested (**measured**, 2026-11-28 13:10 to 13:30, through the machine queue; `diag` profile, `--features diagnostics`)

- The app builds (`cargo build --profile diag -p victory --features diagnostics --bins`, exit 0;
  no warning in the files of this section).
- The tests of `consttable`, `constplace` and `rootlayout`: 33 passed, 0 failed, 1 ignored (the
  timing test, ignored by design). Eight of them are the new module's pure tests: the
  instructions read point where read; the build check takes the image as read and refuses
  another displacement, another instruction or nothing readable at each of the six places; the
  tables lie apart on 256 bytes; only the two creations made as read are brought (another
  object is not this module's; other elements, another usage, no initialiser, memory already
  named, other bytes, another or no return address are each left alone);
  a copy is taken only wholly inside the buffer; a table's view is bound at the card's address
  of its first byte; the line's text; with the switch off nothing is brought or bound.
- The new card test (RTX 3080 Ti),
  `a_copy_on_the_card_into_the_tables_buffer_is_read_behind_it_and_not_ahead_of_it`: three
  rounds, each one list with a dispatch reading the table through a raw root view,
  `HostList::table_copy` of new bytes into the table, and the same dispatch again. In every
  round the first dispatch added up the old bytes, the second the new ones, and the mapping
  showed the new bytes afterwards; the new bytes came out of a second buffer of the card's in
  two rounds and through the list's upload memory in one. No device removal.
- The whole of `victory-gpu`'s tests: 770 passed, 0 failed, 47 ignored; the replay test 1
  passed.
- The five commits between `c3cecb1b5` and `420235af2` were built and tested as their sum, not
  one by one.

**Not measured:** anything on the title. Whether the title's creation takes the memory, how
often the table is written a frame, and the picture are for the run (16.7).

### 16.5 The standing film of run `place1` (frames 5152 to 5559, 16.8 s; from the run's log and frames only, **measured** there)

- Frames were presented all through: 408 captured frames in the 16.8 s, the picture changing by
  0.29 of 255 a frame on average (one dark standing picture).
- The title drew less: the two A/B phases that lie in the stretch (32 and 33) have 860 and 911
  draws a frame (38.4 and 40.5 ms a frame), against 3,104 to 3,386 in the car scene before and
  2,619 after.
- No load and no wait is named in the log for the stretch: the periodic lines only, and one
  warning of a view without a mirror.
- The ocean's read-backs (`texback`, every 128th logged) run from 17:31:42 to 17:31:45.2 and
  stop 0.6 s before the stretch. Run 23 has them too (up to the 512th).
- Pipelines first bound: 11 at frame 5149, 2 at 5151, 2 at 5153, 1 at 5154, then none until
  frame 5554; 33 at 5564 and 22 at 5569. So the film's next scene begins to draw at the
  stretch's end, not before.
- The alternation: `VICTORY_CONSTANTS_READ_LENGTH` goes from on to off at frame 5144 (164.49 s of
  the capture's clock) and the stretch begins at frame 5152 (165.21 s), 0.72 s later. It goes
  from on to off again at frame 5538 (180.51 s), and the film goes on at frame 5559 (182.0 s),
  1.5 s later. The one long gap between frames inside the stretch (1.06 s, frames 5536 to 5537,
  from 179.38 s) ends at 180.44 s, just before that change. The stretch thus spans one whole
  phase with the switch off and one whole phase with it on: it does not follow the switch's
  state. The other 29 phase changes of the run show no gap above 0.26 s and no standing
  picture (other long gaps: 1.07 s at 105.20 s, 0.51 s at 91.83 s).

So both ends lie within 1.5 s after a change of the switch from on to off, and that is the only
thing in the files that coincides with them. Nothing in the files explains the stretch. It stays
on watch; a run without `VICTORY_AB` that shows it again clears the alternation, and one that
does not show it leaves the alternation as the lead.

### 16.6 The switches of run `place1` and the two keys (**read** in the code; for the tone steps with a library warmed from empty)

The two keys, as the code forms them:

- **The translation key** (`shader_cache::build`; the run printed `d665f6ac…`): the translator's
  version number (`TRANSLATOR_VERSION`, 1; its sources only with `VICTORY_SHADER_KEY=source`), the
  entry format, the loop limit, the group-sync mode, the values of thirteen named switches
  (`VICTORY_WAVE_WIDE`, `_WAVE_DEEP_SKIPS`, `_WAVE_OWN_BITS`, `_WAVE_LOCAL`, `_LDS_FLAGS`,
  `_F16_NEAREST`, `_HELPER_OWN`, `_FIRSTLANE_OWN`, `_FIRST_HALF`, `_STRICT_JOINS`,
  `_MESH_OUTPUT_STRICT`, `_BVH_FENCES`, `_BVH_BOUNDS`), the clean-up passes (`VICTORY_SHADER_OPT`),
  `VICTORY_PORT_CBV` and its in-the-slots form, `VICTORY_TABLE_SLOT_WORDS`, the form of
  `VICTORY_ROOT_CONSTANTS`, `VICTORY_TITLE_ROOTS` with its two variants, and five host facts
  (`host_settings`: the widest wave, the view heap's null slot, raw twins, the RDNA bits, the
  split of dispatches `VICTORY_DISPATCH_SPLIT`). A shader with a loop limit of its own
  (`VICTORY_SHADER_LOOP_LIMITS`) and the fixed layout's form have keys of their own on top.
- **The pipeline library's key**: the library file has no key of ours (the driver takes or
  refuses the blob). Each pipeline in it is named by `library::name`: a hash of the kind, the
  host root signature's bytes, the bytes of every host shader of the pipeline, and the graphics
  state as text. The warm step's set name (`94e57b128fdccbc5`, `known::fingerprint`) is the
  translation key hashed with the driver's version.

So generated code that differs gives another name in the library: **no switch can change a
shader or a root signature and still load the old pipeline.** What a switch could do is change
the code without changing the translation key, so that the store serves a translation made under
the other setting.

| switch (as set in `place1`) | changes | in the translation key | in the library's names |
|---|---|---|---|
| `VICTORY_ROOT_CONSTANTS=2` (the run; the launch settings say 1) | generated code and the host root signature (raw root views for tables' constants) | yes | yes (code and root signature) |
| `VICTORY_TABLE_SLOT_WORDS=1` (launch settings) | generated code | yes | yes (code) |
| the host's facts (waves of 32 lanes, null slot 999,999, no raw twins, not RDNA) | generated code | yes | yes (code) |
| the redirect's set, 12 names (`VICTORY_OWN_BUFFER`, `_MAPPED`, `_MARKS`, `_POOL_LINES`, `_DIRECT`, `_FILLS_CARD`, `_COPIES_CARD`, `_HEAP_READS`, `_WIDE`, `_FORCE`, `_REDIRECT`, `_REDIRECT_RECORDS`) | neither: named in no file of the translator, the shader store or the pipeline code | no, and none needed (**measured**: the plan printed the same key with and without the set, at the end of this section) | no, none needed |
| `VICTORY_CONSTANTS_IN_PLACE=1`, `VICTORY_CONSTANTS_READ_LENGTH` (alternated) | neither: what is bound and how much is copied at a bind | no, none needed (**measured** for the first, as above) | no, none needed |
| `VICTORY_AB`, `VICTORY_TIMELINE`, `VICTORY_CAPTURE*` | neither (an alternation naming `VICTORY_TITLE_ROOTS` is in the key; this run's named the read length only) | no | no |
| `VICTORY_UPSCALER=6` (launch settings) | which of the title's programs run (a title patch); no translation | no, none needed | no, none needed |
| `VICTORY_AMBIENT=0.8` (launch settings) | the picture's light, by passes of ours behind the title's resolve; no translation and no title pipeline. Whether its own pipelines go through the library is **not read** | no | not read |
| the title patches and ports of the launch settings (`VICTORY_PORT_CONSTANTS`, `_PORT_DESCRIPTORS`, `_PORT_BUFFERS`, `_PORT_CLASSES`, `_PORT_JOURNAL`, `VICTORY_TABLE_BATCH`, `VICTORY_SHOW_AFTER` and the rest of the file) | neither: none is named in the translator, the shader store or the pipeline code (`VICTORY_TABLE_BATCH` and `VICTORY_SHOW_AFTER` are named in the view heap's code, at the bind) | no | no |
| `VICTORY_PIPELINE_BOOK=1`, `VICTORY_PIPELINE_WORKERS=4` | which pipelines are known and when they are made, not what they hold | no | no |
| `VICTORY_ROOT_SRV_DIRECT` (unset) | the host root signature only | no (no code changes) | yes (root signature) |
| `VICTORY_LIBRARY_STATIC_SAMPLERS` (unset: kept in the library) | whether pipelines with static samplers are loaded from the library or compiled in every run | no | no (see below) |

Code that can change without the translation key changing (not switches of this run, but the
paths that exist):

1. **The translator's own sources.** The key holds the version number, which is 1; an entry made
   by an earlier build of the translator is served as it is in a run (counted as stale) unless
   `VICTORY_SHADER_FRESH=1`; the warm step always translates such entries again. Not the case in
   `place1` (**read**): the translator's sources are the same in the binary that warmed
   (`3f2f116a6`) and the one that ran (`8fc0be92a`), `git diff` over `crates/victory-shader` is
   empty.
2. **Diagnostics switches the translator reads that are not in the key**: `VICTORY_WAVE_WHY`,
   `VICTORY_DESC_WHY`, `VICTORY_WAVE_DUMP`, `VICTORY_SHADER_CENSUS`, `VICTORY_DXIL` (the validator's
   path). None was set in `place1`. They are read as flags for log lines; that none changes the
   code was **not read to the end**.

**What the code itself names as a cause of steps in the light with a loaded library**
(`pipeline/library.rs`, `with_static_samplers`; found on an RTX 4070 SUPER, 2026-11-26, in the
fork this comes from): the driver keeps static samplers in a table of its own and puts their
places in that table into the compiled pipeline. A pipeline loaded from the library keeps the
places of the process that stored it; where the loading process made other static samplers
first, it reads through other samplers. The comment gives `PS_CompositeNMB` reading its
colour-grading tables unfiltered: "posterized light in steps of 0.44 stops with green and magenta
fringes". The cure there is to compile such pipelines in every run
(`VICTORY_LIBRARY_STATIC_SAMPLERS=0`); here the default was turned to keep them in the library,
so that a timed run has every pipeline before it starts, with the comment "Whether this PC's
driver shows the posterized light at all is not known". In `place1` every pipeline was loaded
(`made=0`, **measured**), from a library four warm processes stored. This is independent of both
keys and of how the library was made, so it fits a library that bands wherever it is loaded.
Not tested here; the one test is a picture run with `VICTORY_LIBRARY_STATIC_SAMPLERS=0` on the
same library (such a run compiles pipelines, so it is no time).

**Measured** for the table above (the warm step's plans of 2026-11-28 10:16, file
`warm-place-a.txt` beside the staged binary): the translation key `d665f6ac…` with the redirect's
set and `VICTORY_CONSTANTS_IN_PLACE=1`, the same key with all of them removed, and `3d4699ac…`
with form 1. **Searched** (a script over the sources): of the 57 names of the launch settings
and the 23 of the run's own set, the translator's sources name `VICTORY_AB` (for the root
layout's alternation), `VICTORY_ROOT_CONSTANTS` and `VICTORY_TABLE_SLOT_WORDS`; the shader store
names the last two; the pipeline code names `VICTORY_AB`, `VICTORY_PIPELINE_BOOK` and
`VICTORY_PIPELINE_WORKERS`. What reaches the translator through the layer instead of the
environment is the five host facts, all in the key.

### 16.7 The one run the table's cure needs

The combined run's own set with `VICTORY_CONSTANTS_TABLE=1` added, with form 2
(`VICTORY_ROOT_CONSTANTS=2`) and card memory the processor maps; the redirect is not needed for
the cure but decides which source the card copies from. No translation and no pipeline changes
with the switch (it is in neither key and needs none), so the library of the combined run
serves. It must not be alternated (`VICTORY_AB` must not name it). To read in the log:

1. at the start, "buffer classes: the title's buffer creation patched at its beginning" (the
   launch settings have `VICTORY_PORT_CLASSES=1`), or the launcher's "constants table: … patched";
2. one line "a buffer of ours in card memory the processor maps stands for the title's two
   constants tables" and two lines "the title makes this table over card memory of ours", for
   `title+0x8492dd0` and `title+0x849ac40`; a line "this table is not made as read" instead means
   the cure did nothing, and says why;
3. `constants table per frame`: 2 of 2 tables; about 430 views bound in it a frame (the figure
   of `place1`); 0 views refused; the title's copies on the card (their number a frame is the
   answer to "how often", 16.1), 0 left to the processor;
4. `constants in place per frame`: `heaps-9 computed` down by about 13.4 MB a frame, and no
   region `own-table`;
5. no device removal, and the picture from the capture: the tables feed about 430 binds a
   frame, so a wrong table would show widely.

A run alone is not needed unless the combined run loses the device with the switch on; then the
switch-off run of the same set is the comparison.

## 17. The combined branch `fast/combined` and its check run (2026-11-28, from 13:35)

### 17.1 The branch (worktree `.worktrees\combined`; local only)

- Base: the trunk `fast/ownbuffer` at `a6cca7d1c` (the redirect's run 24, its notes and the
  account's counter fix `d6c042d90`, and the chain sampler of run 25, which acts only with
  `VICTORY_CHAIN_SAMPLE`). The owned-buffer agent's worktree had one uncommitted file
  (`timeline/report.rs`); it was not touched and is not in this branch.
- `76f3e60e0`: merge of `fast/rootlayout` `49a6aa5cf`. No conflict of text (`run.rs`, `host.rs`,
  `lib.rs`, `ownbuf.rs`, `ownbuf/redirect.rs` merged by themselves).
- `baa057fc3`: merge of `fast/ownres` `6a75b0b98` (it holds the trunk at `1832d4df1`; the trunk
  changed none of its files since). No conflict of text (`run.rs`, `port_classes.rs`).
- `f03c4cfe5`: the one seam that needed code, `ownres::buffer_made` (17.2).
- Not in it: `fast/bindholders`; the `card_steps::holder` seam for copies that touch the
  reservation (they stay refused, as on `fast/ownres`).
- **No conflict of design was found between the branches.** What each claims of title memory
  does not overlap in what was read: the owned resources answer for units of the tiled heap and
  title buffers outside the reservation; constants in place binds views in the reservation's
  pool and placeholders (`B`); the constants tables take two buffer objects out of the general
  heaps into a buffer of ours, and the one place two modules would both have claimed them is
  the seam below. `VICTORY_CARD_COPIES` takes the submission's `Step::Copy` steps; the title's
  copy into a constants table never becomes one (it is recorded on the card at its place in
  the list by `consttable::copy` before `buffer_copy`).

### 17.2 The seams

| seam | how it stands in the combined tree |
|---|---|
| `ownbuf::extent`, `ownbuf::redirect_low`, `ownbuf::redirect::low_start`, `ownbuf::mapped_beside` (the root layout's, in the owned-buffer agent's files) | merged as text onto the trunk's `ownbuf.rs` and `ownbuf/redirect.rs` (the trunk added 40 and 20 lines there since the base, elsewhere in the files); they build and their tests pass against the trunk's newer code. No change was needed. |
| `ownres::buffer_made` and `consttable::holds` | `f03c4cfe5`: a made buffer whose range lies in the constants tables' buffer of ours is not taken as an owned range (the object stays in the census counts). With `VICTORY_CONSTANTS_TABLE` off `holds` is false for every address. |
| `shadow.rs` `lookup` asking `ownres::copy_size(key.1, len)` (the owned resources', in the owned-buffer agent's file) | stands on the trunk's `shadow.rs` unchanged (line 7290); `copy_size` gives the old size unless `VICTORY_OWN_RESOURCES_SMALL` is on and the key is a unit's. |
| `port_classes::making` (both branches touched the file) | the root layout's call of `consttable::making` first, then the classes' own work; the owned resources' `locked_over` is elsewhere in the file. |
| `run.rs` (both) | the owned resources' counts for the flag stores' stubs, and the root layout's block that places the creation's hook for `VICTORY_CONSTANTS_TABLE` alone; the block is not entered when the classes or the owned resources placed the hook. |

### 17.3 Switches (**read**)

The combined tree names fifteen switches the trunk does not: `VICTORY_CARD_COPIES`,
`VICTORY_CARD_COPIES_CHECK`, `VICTORY_LAND_AT_LOCK`, `VICTORY_OWN_RESOURCES_SMALL`,
`VICTORY_CONSTANTS_IN_PLACE`, `VICTORY_CONSTANTS_READ_LENGTH`, `VICTORY_CONSTANTS_TABLE`,
`VICTORY_TITLE_ROOTS` and its seven companions. Each is read as off unless set, except
`VICTORY_TITLE_ROOTS_LATCH`, which is on unless `0` and acts only under `VICTORY_TITLE_ROOTS`.
So with none set the combined binary takes the trunk's paths (**derived** from how each name is
read and from each branch's own "without the switch nothing changes" tests; **not measured** by a
title run without switches).

### 17.4 Built and tested (**measured**, 13:42 to 14:13, through the machine queue, commit `f03c4cfe5`)

| what | result |
|---|---|
| `cargo build --profile diag -p victory --features diagnostics --bins` | exit 0 |
| `victory-gpu` tests (`diag`, diagnostics, one thread, output shown) | 789 passed, 0 failed, 47 ignored |
| the card tests among them (RTX 3080 Ti) | ran, none skipped: 3 copies on the card into the tables' buffer read behind and not ahead; 8 tellings through raw root views in 2 of 2 kinds of memory; 6 stores through the mapping read through raw root views |
| `victory-loader` tests (`diag`, diagnostics) | 92 + 2 + 1 passed, 0 failed |
| `victory-hle` tests (`diag`, diagnostics) | 174 + 1 + 1 passed, 0 failed, 7 ignored |
| `cargo build --profile diag -p victory --bins` (no diagnostics) | exit 0 |

The panics in the `victory-gpu` output are the tests that make one on purpose
(`a_panicking_job_reaches_the_caller`, `worker_panic_refuses_pipeline_and_notifies_waiters`).

### 17.5 Staged

`bench\rootlayout-exe\victory.exe` is the diagnostics build of `f03c4cfe5` (with its `.pdb`,
`victory-play.exe`, `victory-warm.exe`); the binary before it is beside it as
`victory-8fc0be92a.exe`. Cache: `cache-place` (form 2), its library made from empty on
2026-11-28 10:25 and used by two title runs since. The translator's sources and the pipeline
code are the same in `8fc0be92a` and `f03c4cfe5` (**read**: `git diff` over `crates/victory-shader`,
`pipeline/`, `shader_cache.rs`, `rootcb.rs`, `descriptor/` is empty; `rootlayout.rs` differs by
one card test), so the cache's translations and library are this binary's too.

### 17.6 Run `place1` on the picture agent's measure (**measured** offline, frames on disk)

`fast/picture`'s `tools/bench/levels.py` (hollow levels) through the owned-resources agent's
`closeup_levels.py`, world seconds 120 to 138 of `place1`'s dense capture: **43 of 45 frames with
10 or more hollow levels (17 to 40 each)**. So `place1` is banded by the same measure that found
the owned-resources agent's two runs clean (0 of 39, 1 of 32).

The same stretch of four earlier runs of this branch (captures of every 8th frame, placed by
the first frame-rate line of 500 draws, which lies about 5 s late): `p4-ab1` and `p4-ab2` (the
fixed layout with tables' constants raw by stage, `cache-p4`), `rl2-on1` (the fixed layout,
`cache-b`) and `rl2-off1` (no switch, `cache-b`) have 0 hollow levels in the close-up's frames;
all four, the run without any switch among them, have 8 to 17 in a scene just before it, so
that scene's figure is the film's and not a fault.

What `place1` has that none of the clean runs has together: the redirect with form 2 and
`VICTORY_CONSTANTS_IN_PLACE`. Raw reading of tables' constants alone is not it (`p4-ab1`, `p4-ab2`
clean), and the redirect with form 1 is not it (the owned-resources agent's runs clean). Which
of form 2 under the redirect, the bind in place, or the library made for that pair it is, is
**not known**; no run of this section separates them.

### 17.7 The check run, written before it: `combined1`

One run, granted, queued once at 14:20 after the plan (`combined1-plan.txt`: 83,619 pipelines
known, 3,263 made before, 0 bad, **0 to make, 0 to put in the pipeline library**, translation
`d665f6ac…`) and a warm `--again` directly before it. The process list held no shell or run of
this branch's; the queue held another agent's test and the picture agent's run, which go first.

Settings (`run_combined.sh` in the session's scratch folder; each name taken from its agent's
notes): the installed settings, then

- the redirect's run-24 set (`tools/bench/ownbuf/go.py` "24"): `VICTORY_OWN_BUFFER=1`, `_MAPPED`,
  `_MARKS`, `_POOL_LINES`, `_DIRECT`, `_FILLS_CARD`, `_COPIES_CARD`, `_HEAP_READS`, `_WIDE`, `_FORCE`,
  `_REDIRECT=1`, `_REDIRECT_RECORDS=1`; the capture (`VICTORY_CAPTURE_WORLD=1`, `_DENSE=all`, run
  24's `_FULL` list); the timeline at run 24's windows (200, 208, 216, 224 s, 8 frames each).
  **No `VICTORY_AB`** (run 24 alternated `VICTORY_OWN_RESOURCES`);
- the owned resources (`re_notes/ownres.md` 11.6, 14, 17): `VICTORY_OWN_RESOURCES=1`,
  `VICTORY_OWN_RESOURCES_COPIES=1`, `VICTORY_OWN_RESOURCES_SMALL=1`, `VICTORY_PORT_WRITES_FLAGS=1`,
  `VICTORY_CARD_COPIES=1` with `VICTORY_CARD_COPIES_CHECK=1` (their companions `VICTORY_CARD_STEPS=2`
  and `VICTORY_RELAY=2` are installed), `VICTORY_LAND_AT_LOCK=1` (its companion
  `VICTORY_CARD_ONLY=auto` is installed);
- the root layout's: `VICTORY_ROOT_CONSTANTS=2`, `VICTORY_CONSTANTS_IN_PLACE=1`,
  `VICTORY_CONSTANTS_TABLE=1`. `VICTORY_CONSTANTS_READ_LENGTH` is not set;
- `--console series-s`, `--sample 150`, cache `cache-place`, frames in `frames-combined1`, the
  timeline in `tl-combined1`.

The account (`own buffer account [...]`) is on by itself with the redirect in a diagnostics
build.

What will be read, in this order: the device kept or lost; driver background, `slow_loads`,
"being made"; the hooks' own words at the start (the constants tables made over card memory of
ours or not, and why); the picture (the whole film, the close-up by hollow levels, 165 to 182 s,
the card changes); then against run 24: root-constant copies by region with the tables' line,
window refreshes over the tiled heap, guard faults, write watch, landings, the card copies'
check, reads of the mapping; frame time as a time only if the driver's background is quiet.

### 17.8 The run as it ran: `combined1` (`20261128-143240-combined1`, binary `f03c4cfe5`, 14:32)

**The device was kept**: the whole film ran (340.5 s: 38.6 to the press, 54.9 from the press to the
world, 247.3 s of the world in 4,085 dense frames), no device-removal line, outcome ok (exit code
1 as run 24's). The hooks' own words at the start: "the title makes this table over card memory
of ours" twice (both tables), 5 of the title's flag stores patched, the redirect in place,
constants in place on.

**Gates: not clean, on two counts** (**measured**).

- Driver background 121.6 ms a frame (median 122, 44 to 329). Frame ms below is a figure, not a
  time.
- `slow_loads` 229 (47.6 s) at the early line, 248 (67.5 s) at the end; the library loaded whole.
- **Three host pipelines were made in the run**, although the plan directly before it showed 0 to
  make and 0 to put in the library. They are compute programs the title bound for the first time
  at frame 3787 (world second 112): `5c7115296f0a8c41` (14,816 bytes), `2133abe5e36f8449`
  (65,460), `25ec3eb56b6b4711` (68,196). Translated 0.2 to 1.9 s after the bind, made 12.6, 30.4
  and 34.7 s after it (world seconds 124.4, 142.3, 146.5) while the driver's threads were busy.
  **586 dispatches were dropped while they were being made**; six of the 47 world frame lines
  show "being made" above 0 (world seconds 116 to 142; the six earlier lines with a count lie
  before the world, while loading). By the rule the run is neither a time nor a picture result
  between world seconds 112 and 147.
- Why the plan did not know them (**measured**): no run log of 27 or 28 November in the bench
  folder names any of the three; the title binds a somewhat different set of compute programs
  from run to run (this run bound 7 that run 24 did not, run 24 bound 48 that this run did not,
  `place1` 49; every run creates the same 2,742 compute pipelines). The plan lists what this
  cache has seen bound, and `cache-place` had seen two runs. The library saved the three
  (`made=3`), so the next run of this cache has them; a cache this young can meet others.
- Draws dropped without a host pipeline: 167 a frame (run 24: 183), the ray-tracing structure
  builder's stage, which is off (118 a frame), and refused compute programs. The same in kind and
  size as run 24.

### 17.9 The picture (**looked at**: sheets in `bench\rootlayout-exe\sheets-combined1\`)

**Not whole.** What was looked at: the film every 5 s (`film-5-245-by-5.png`), run 24's film at
the same places (`run24-film-8.4-243.4-by-5.png`; this run's world second is 3.0 to 3.6 s ahead of
run 24's at every still card), one-second sheets of 160 to 183 s of this run and of the same
place in run 24, `place1`, `ownres-units`, `ownres-copies` and `ownres-check-ua-split`, the full
frames at 126 and 136 s of this run and run 24, and strips at seven card changes.

**1. Content of the film is missing between about world seconds 155 and 187** (new in this
report; **looked at** and **measured** by draws a frame):

- the beach (155 to 161 s) shows the two people in their clothes of the earlier scenes under a
  paler light; run 24 shows other clothes (a printed shirt, a checked shirt), more people and
  palms;
- the two cards after it (deer, shark) are a black card with a square window onto the world
  instead of the animal's shape with its picture;
- the bar scene has no room: the two people stand before the open world (cars, bollards); run 24
  shows the room with its neon sign. Draws a frame there: 466 and 1,435 (world seconds 163, 168)
  against 4,045 and 3,764 in run 24 at the same place;
- the kitchen scene after the cage card has no room either: the woman stands before the evening
  sky (639 to 906 draws a frame against 1,355 to 1,734);
- from about 188 s the rooms are there again (the sofa scenes are whole).

**Which runs have it** (draws a frame of the frame lines in world seconds 156 to 195; a bar
scene shows as a line of 2,800 draws or more; the last column looked at where a capture exists):

| run (28 November) | set beside run 24's redirect | driver background, ms a frame | most draws | the place, looked at |
|---|---|---|---|---|
| `ownbuf-24` 11:26 | alternates `VICTORY_OWN_RESOURCES` | 0.7 | 4,045 at 165 s | whole |
| `place1` 12:14 | form 2, constants in place | 119.9 | 3,099 at 168 s | one saved frame at 163.4 s shows the world without its content; the bar comes |
| `ownres-copies` 12:21 | card copies alternating, landing at the lock | 174.9 | 3,987 at 162 s | whole |
| `place1` 12:27 | form 2, constants in place, read length alternating | 114.1 | 3,391 at 187 s | beach in the earlier clothes; **the film stands 15.0 s** (165.8 to 180.8 s) on the world without its content; then cards and bar whole |
| `ownres-units` 13:04 | owned resources with `_COPIES` and `_SMALL`, flags alternating (binary `f49acb203`, no code of this branch) | 130.5 | 2,011 at 178 s | beach whole; **deer and shark cards as windows, bar without its room**; kitchen whole |
| `combined1` 14:32 | all of 17.7 | 121.6 | 1,435 at 168 s | beach in the earlier clothes, cards as windows, bar and kitchen without their rooms |
| `ownres-check-ua-split` 14:47 | owned resources as above, flags, `VICTORY_PIECE_SPLIT=1`, `VICTORY_CARD_UA=check` (binary `aab6c50e7`) | 98.2 | 3,385 at 169 s | whole |

By the same count over all 121 runs of 27 and 28 November that have a world marker and 195 s of
world (**measured**): the bar shows in 114 (2,996 to 5,152 draws), 52 of them with a driver
background of 80 ms a frame or more; it comes late in 2 (`tf-census` 27 November 02:57, 4,603
draws at 189 s, driver 217 ms; `place1` 12:27); it does not show in 5: `p1-poolcpu` (27
November, driver 1,012 ms; 2,722 draws, just under the line), `bh-check` (27 November 22:25,
driver 95 ms, 1,917 draws), `ownres-units`, `picture-L` (driver 715 ms) and `combined1`. Every one
of these seven has a driver background of 95 ms a frame or more, but the count by draws is not
the whole list (see the correction below).

What follows from the table (**derived**), and what does not:

- the fault is not this merge's and not one switch's: `ownres-units` has it with none of the root
  layout's switches, `place1` has a form of it (the film waits, then is whole) with none of the
  owned resources', and two runs of other branches on 27 November have it;
- a busy driver alone does not give it (52 runs show the bar with one), and the redirect alone
  does not (run 24, `ownres-copies`). **Corrected the same evening from the research agent's
  reading** (its tables: `inventory.tsv`, `aligned.txt`, `companions.tsv` in that session's scratch
  folder): this note first said the fault "has come only with a busy driver". That is wrong. Two
  faulty runs had a quiet driver (`bh-ab2` at 47 and 28 ms a frame, `bh-m1` at 0.0); a busy driver
  only raises the rate (12 % against 4 % of runs). The count by draws above also misjudged
  `bh-m1` as whole (a line of 5,152 draws at 163 s): the frames decide, draws alone do not. What
  tracks the fault in that reading: `VICTORY_OWN_RESOURCES=1` with `_COPIES` and `_SMALL` together
  with the redirect's records on for the whole film, faulty in 4 of 5 runs with a known outcome
  (`combined1`, `ownres-units`, `bh-m1`, `ownbuf-25`); the one whole run of that set also had the
  piece split on; owned resources without the redirect whole in 3 of 3; elsewhere about 5 to 6 %
  of runs, also before the redirect existed;
- the standing film of `place1` (16.5) lies at this same place of the film: there the title
  waited for the content, here and in `ownres-units` it went on without it. That the three are
  one cause is **assumed**, not shown;
- the one run with the owned resources' set that is whole has the piece split on. Whether the
  piece split cures it or the run fell on the good side is **not known**: one run each.
- The cause is **not known**. The full captures cannot show it: `VICTORY_CAPTURE_FULL` has no
  frame between 151 and 196 s, which is why `ownres-units` was read as whole in its own note.

**2. The close-up** (the picture agent's hollow levels, `closeup_levels.py` with `fast/picture`'s
`levels.py`): 31 of 38 frames in 120 to 138 s with 10 or more hollow levels (17 to 38); the seven
without are the next scene (the car from outside, 135.8 s on). Over the close-up itself (117.9 to
135.1 s here) every frame has 17 to 39. **Run 24 measures the same**: every frame of its close-up
(120.8 to 138.7 s) has 20 to 39, the scene after it 0 to 2. So the combined set neither adds the
bands nor removes them against run 24; the full frame at 126 s shows the steps in the red light
on the face. The stretch lies inside the being-made window (112 to 147 s).

**3. The standing stretch**: without `VICTORY_AB` the film did not stand. The longest still
picture of the world is 2.2 s (a title card, 13.5 s), between 160 and 190 s 1.8 s and 1.1 s
(cards); `place1` by the same measure stands 15.0 s (frames 5162 to 5540), run 24 1.1 s. One run:
it agrees with "the standing follows an alternation's change" and does not prove it, and item 1
puts a second reading beside it (the title waiting for content).

**4. Card changes** (strips of every frame at 105, 107, 162, 166, 171, 228 and 243 s; four looked
at): single frames of the card before between frames of the card after (frame 3726; frames 3746
to 3748 alternate snake, crocodile, snake, crocodile), one black frame at the cut from the beach
(4525). Run 24 has the same kind at the same changes (frames 4333 and 4334; 5175 and 5176; 6979
and 6980). Frames 12 or more apart from the frame before that are followed by another such frame:
71 of 164 here, 78 of 164 in run 24. Nothing new in kind.

**5. Beside the task**: the dark shape in the beach's sky stands where the sun is; it is in run
24 and in every redirect run looked at, and an earlier run of this branch (`p4-ab2`, frame 4780)
shows a sun there.

### 17.10 The account against run 24

World seconds 10 to 150, the stretch before item 1 of 17.9, so both runs draw the same film
(3,011 and 2,878 draws a frame). Run 24's figures are its phases with `VICTORY_OWN_RESOURCES` on
(59 account lines); this run's 133 lines. Script: `account_stretch.py` in the session's scratch
folder; outputs `combined1-against-24-10-150.txt` and `combined1-against-24.txt` (10 to 240 s)
beside the staged binary. All **measured**; a frame.

| line | run 24 | `combined1` |
|---|---|---|
| root-constant copies, all | 4,949 copies, 17.07 MB | 913 copies, 0.58 MB |
| of them out of title buffer objects in the general heaps | 1,350, 16.01 MB | 813, 0.57 MB |
| the reservation's fourth part | 2,067, 651 KB | 0 |
| the reservation's pool | 1,339, 309 KB | 53, 1.9 KB |
| the reservation's fifth part | 152, 96 KB | 0 |
| the tiled heap's card side | 40, 4.4 KB | 47, 5.1 KB |
| the tables' line (world mean) | not there | 2 of 2 tables; 1,206 views bound in it (812 root views, 394 table slots; 15.6 MB named, none copied); 0 refused; the title's 2.00 copies into it on the card at their place (34.9 KB), 0 left to the processor |
| views bound in `B` in place (world mean) | not there | 9,764 (4.1 MB named, none copied) |
| fills at the submission | 4,929, 17.20 MB | 728, 0.63 MB |
| refreshes of windows over the tiled heap's card side (copy kind `window`) | 113.6, 301.9 MB asked, 11.19 MB copied, 12.83 ms | 18.1, 26.1 MB asked, 1.52 MB copied, 1.41 ms |
| other refreshes there (copy kinds `card-copy` and `title-buffer`) | 0.02, 0.02 MB copied, 0.02 ms | 109.1 (5.3 and 103.8), 3.72 MB copied (2.58 and 1.15), 4.91 ms (1.51 and 3.40) |
| all refreshes | 1,076, 1,879 MB asked, 17.15 MB copied, 15.67 ms | 1,255, 1,888 MB asked, 10.64 MB copied, 9.64 ms |
| guard faults | 114.3 (tiled processor side 108.5, below 4 GiB 5.8) | 66.1 (60.5 and 5.6) |
| blocks made read-only | 176.8, 12.2 MB | 144.2, 9.0 MB |
| write watch: askings, MB asked about | 707.8, 471 MB | 881.5, 164 MB |
| write watch: kernel askings, MB the kernel walked | 195.1, 908 MB | 201.6, 850 MB (general heaps 530, other 320) |
| landings into title memory | 149.9 pieces, 1.54 MB | 143.5 pieces, 1.30 MB |
| sends to the card's copies | 125.0 ranges, 2.23 MB | 149.6 ranges, 4.85 MB (tiled heap 2.57 MB, the units' own copies) |
| title copy commands on the processor | 8.9, 36.7 KB, 2.78 ms | 3.0, 1.28 KB, 0.49 ms |
| counted reads of the mapping (world mean) | 11 to 12 reads, 38 KB, 1.3 to 1.5 ms | 9.1 reads, 2.9 KB, 0.13 ms |
| the card copies' check, whole run | not there | 7,736 alike, 0 differing, 0 unreadable, all into the general heaps; 2.66 copies a frame that no flight blocked |
| all steps of the submission | 6,162 steps, 36.8 MB, 19.67 ms | 2,162 steps, 16.3 MB, 10.55 ms |
| frame ms (`stretch.py`, 10 to 150 s) | 56.4 (driver quiet: a time) | 72.1 (driver background 121.6 ms a frame: a figure, not a time) |

Beside the table, from `stretch.py` over the same stretch (figures, same caveat): the recording
threads' list calls 202 to 251 ms a frame in all, the submission 40.5 to 48.0 ms; inside the
submission the fills fell 4.10 to 1.15 ms, "planning steps done on the card" rose 0.61 to
3.00 ms and "waiting for flights" 0.67 to 5.64 ms. Whether those two rises are the cost of the
copies on the card and of landing at the lock or the busy machine is **not known** from one run
with a busy driver.
The timeline was written (`tl-combined1\timeline.200.json` and three more) and not read for
times, for the same reason.

The owned resources' own lines (world means): answers from units' own copies held 4,556 and
taken 97.7 a frame; refused, no unit 5,004, kind not answered 468.5, unit not final 2.6. Flag
stores looked at and left out: `+0x4e9d2ae` 98.9 and 98.7, `+0x4e9d821` 114.5 and 114.1,
`+0x4e9d84f` 43.9 and 43.7. `VICTORY_CARD_ONLY`: 39 copies card-only (147.7 MB closed), 0.03
promoted and 0 demoted a frame, no tripwire hit.

### 17.11 What still runs as unified memory in this run, by size (**measured**, 10 to 150 s, a frame)

1. The kernel's write watch: 850 MB walked in 202 askings (the general heaps 530 MB, memory
   outside the regions 320 MB). Unchanged by anything in this merge (908 MB in run 24).
2. Refreshes of copies of the general heaps: 814 a frame, 829 MB asked about, 5.4 MB copied,
   3.2 ms; and of the reservation's first pool 310 a frame, 971 MB asked about, nothing copied.
3. Refreshes over the tiled heap's card side: 127 a frame, 30 MB asked about, 5.2 MB copied,
   6.3 ms (windows 18 a frame, 1.5 MB, 1.4 ms; copy kind `title-buffer` 104 a frame, 1.15 MB,
   3.4 ms; copy kind `card-copy` 5 a frame, 2.6 MB, 1.5 ms).
4. Sends to the card's copies: 4.85 MB (general heaps 2.28 MB; tiled heap 2.57 MB, which run 24
   does not have).
5. Landings into title memory: 1.30 MB in 143.5 pieces (class unknown 805 KB, read-back 403 KB,
   card-only 87 KB).
6. Guards: 144 blocks made read-only (9.0 MB) and 66 faults, 60.5 of them on the tiled heap's
   processor side.
7. Root-constant copies: 0.58 MB in 913 copies, nearly all out of other title buffer objects in
   the general heaps made through `title+0xb694cf` with usage 0x104 (the largest places by their
   makers are in 16's lists: `< title+0xccc594`, `< title+0xcd3955`, `< title+0xcca1c9`,
   `< title+0x5708fec`, `< title+0x570ad81`); why not in place: elsewhere than `B` 2,637 binds,
   read past the title's view 338, no constant buffer there 52.
8. Title copy commands on the processor: 3.0, 1.28 KB.
9. Counted reads of the mapping: 9.1, 2.9 KB.

Textures and the tiled heap's streamed pages are outside the account's regions and are not
measured by this run.

### 17.12 After the run: what was merged into `fast/combined` (2026-11-28, 15:10 to 16:20)

Asked for by the orchestrating session after `combined1`, without a new title run.

| commit | what |
|---|---|
| `0c6cbb12a` | merge of `fast/ownres` `9df231583` (`VICTORY_PIECE_SPLIT`, `VICTORY_CARD_UA`, the no-unit refusals by side). One conflict of text, `crates/victory-hle/src/lib.rs`: both sides added re-exports for the launcher at one place; both kept. |
| `afe294a12` | seam, `apps/victory/src/run.rs`: the merged block for the classes and the owned resources now also runs for `VICTORY_CARD_UA` and places the hook at the creation's beginning; the constants tables' own placing is left out then too (it would have found its bytes changed and said "not patched" although the first placing serves the tables). |
| `5cc4b2781` | **a fix in the owned-resources agent's file**, `cardua.rs`: `fast/ownres` `9df231583` does not build without the diagnostics feature (E0425: `cardua::locked`, always compiled, calls `port_classes::way_at`, which is behind the feature; **measured** at `afe294a12`). The way's name is asked only with the feature; without it the warning's field is `None`. For that agent to take or to do its own way. |
| `56e174837` | merge of the trunk's tip `fast/ownbuffer` `f3fcf3ce9`. No conflict of text (`run.rs`, `ownbuf.rs`). |
| `baf5fa924` | merge of `fast/fencewait` `395383b26` (`VICTORY_FENCE_WAIT`). No conflict of text (`run.rs`, the three crates' `lib.rs`, `queue.rs`). |
| `a639e26c4` | merge of `fast/bindholders` at its tip `363e301ce` (the views table without a shared write lock as the default path; binding by holder behind its switches). No conflict of text (`run.rs`, `draw.rs`, `lib.rs`, `ownbuf.rs`, `ownbuf/redirect.rs`, `shadow.rs`). |

**Left out: `fast/ownres` `4f23a29b6`** (the piece split's count of the tiled heap's failure-flag
stores, the revised `VICTORY_CARD_UA` rule with its census, the account's rows by the title's
declared regions). It merges as text and needs more than that (**read**, not built):

- its `ownbuf/account.rs` replaces the ten regions by eight fixed rows and one row for each
  region the title declared (`REGIONS` = 8 + 28), and renumbers them (`other` moves from 9 to 7;
  `heaps-9` and `pool-a` are gone);
- the trunk's chain sampler (`chainsample.rs`, in the trunk since `a6cca7d1c`, which
  `fast/ownres` does not hold) is built on the ten: it packs the account's region into four bits
  beside the instruction (`chainsample.rs:223` at the trunk's tip), numbers its places by it, and
  names them from a table of its own with the image at place 11; a test of it holds the table
  against the account's names;
- in test builds the merged `account.rs` has two functions named `region_name` (the trunk's test
  helper and the owned resources' new one), so the suite would not compile.

With `VICTORY_CHAIN_SAMPLE` unset nothing of this runs. Which of the two gives way is those two
agents' decision. The form that keeps both as they are alone is small: the chain sampler asks a
ten-region function of its own (the old numbering: rows 0 to 6 as they are, the general heaps and
the transient pool by the address's top bits, the rest "other"), and the trunk's test helper goes;
the other form widens the sampler to the declared rows. The merge is kept on the local tag
`combined-with-ownres-4f23a29b6` (`cae94d4a2`); the branch was moved back before it. So the staged
binary has the piece split and **not** the failure count nor the declared regions' rows.

**Seams read after the merges.** `redirect::moved()` reads `PLACE[0]` and `PLACE[2]`, stored as
the reservation's start and the mapping's end (`redirect.rs:314` to `316`); the trunk's tip
changed nothing in that file since the base. `ownbuf::extent`, `redirect_low`, `mapped_beside`
and `redirect::low_start` stand; `ownres::buffer_made` still leaves out `consttable::holds`;
`shadow.rs` still asks `ownres::copy_size`. In `draw.rs` the tables' calls (`consttable::bind`,
`consttable::slot`) stand behind `table_constant_at`, which takes a view from a holder's run only
under the binding-by-holder switches.

**Switches** (**read**): the names new against `f03c4cfe5` are `VICTORY_PIECE_SPLIT`,
`VICTORY_CARD_UA` with three numbers, `VICTORY_FENCE_WAIT`, `VICTORY_OWN_BUFFER_TWIN`, two of
the chain sampler's, `VICTORY_TABLE_READS`, `VICTORY_VIEWS_SHAPES`, the binding by holder's
(`VICTORY_BIND_*`) and `VICTORY_VIEWS_FRONT`. All are off unless set, **except
`VICTORY_VIEWS_FRONT`, which is on unless `0`**: with no switch set the combined binary takes the
trunk's paths except the views table's naming of placed views, which is that merge's purpose.

**Built and tested** (**measured**, through the machine queue):

| what | `afe294a12` (with the piece split) | `a639e26c4` (the sum) |
|---|---|---|
| build, `diag` with diagnostics | exit 0 | exit 0 |
| `victory-gpu` | 797 passed, 0 failed, 47 ignored | 818 passed, 0 failed, 49 ignored |
| the card tests (RTX 3080 Ti) | ran | ran: 3 copies on the card into the tables' buffer read behind and not ahead; 8 tellings through raw root views in 2 of 2 kinds of memory; 6 stores through the mapping read through raw root views |
| `victory-loader` | 98 + 2 + 1 passed | 103 + 2 + 1 passed |
| `victory-hle` | 174 + 1 + 1 passed, 7 ignored | 174 + 1 + 1 passed, 7 ignored |
| build, `diag` without diagnostics | **exit 101** (E0425, above) | exit 0 (with `5cc4b2781`) |

**Staged**: `bench\rootlayout-exe\victory.exe` is the diagnostics build of `a639e26c4` (sha1
`1d86cc15…`); beside it `victory-afe294a12.exe` and `victory-f03c4cfe5.exe` (the check run's).
The translator's and the pipelines' code is the same as in `f03c4cfe5` (**read**: the diff over
`crates/victory-shader`, `pipeline/`, `shader_cache.rs`, `rootcb.rs`, `rootlayout.rs` is empty),
and the plan names the same translation (`d665f6ac…`).

### 17.13 What the plan missed, and the cache made ready (**read** and **measured**)

How the plan chooses (**read**, `apps/victory/src/warm.rs`, `pipeline/library.rs`): `warm --used`
makes the known pipelines whose key is in the cache's `pipelines\early-pipelines.txt`. A run
starts those early, and when it saves the library it writes the list again with what it drew
with.

**This sharpens 17.8.** The early lists of the caches on this machine are nearly one list
(**measured** over 15 cache folders: 3,255 to 3,263 keys in common with `cache-place`'s 3,266;
the keys do not depend on the root-constant form; `cache-b` and `cache-p4` hold another root
layout's forms and are no comparison). The programs run 24 bound and `combined1` did not are in
it. **The three compute programs of `combined1` are in no other cache's list**: no recorded run
on this machine had drawn with them. So it was not a young cache: at world second 112 the title
took a compute path no earlier run took. Whether that is a rare path of the film or an effect of
this run's set is **not known** (the constants tables' cure ran for the first time in it; the
picture goes wrong 43 s later).

What was done: seven keys that other caches hold and `cache-place` did not (five from the
binding-by-holder agent's cache, one each from `next-exe` and `picture-exe\cache-M`) were added
to its list. Keys only, as text; nothing of a library or a translation was copied. The list
before is kept as `bench\rootlayout-exe\early-pipelines-cache-place-before-union.txt`; the script
is `union_early.py` in the session's scratch folder. The plan then showed 10 to make and 10 to
put in the library: the seven and the three of the run, which the warm step's own lists did not
hold. Warmed at 16:22 with the staged binary of `a639e26c4` (not a title run): 10 made in 17 s
(none refused, no process ended), 10 in the library in 1 s, none not saved. **The plan after it:
83,619 known, 3,273 made before, 0 bad, 0 to make, 0 to put in the pipeline library**,
translation `d665f6ac…`.

What this does not close: a program no run has drawn with can still come. The title creates
2,742 compute pipelines in every run and binds about 1,040 to 1,076 of them. Closing the class
means warming every compute pipeline (about 1,700 more) through `warm --these`, which needs a
picker of the compute keys in the known list. **Not built.**

### 17.14 The next combined run (proposed; not queued)

**Settings** (`run_combined.sh` in the session's scratch folder carries them): the set of
`combined1` (17.7) and

- `VICTORY_PIECE_SPLIT=1` (`VICTORY_CARD_UA` and `VICTORY_CARD_UA_CENSUS` unset);
- `VICTORY_FENCE_WAIT=1`;
- nothing for the views table (its front is the default; every `VICTORY_BIND_*` unset,
  `VICTORY_OWN_BUFFER_TWIN` and `VICTORY_CHAIN_SAMPLE` unset);
- `VICTORY_LOG=info,victory_hle::modules::dstorage=debug`;
- whole film, no `VICTORY_AB`, the timeline at 200, 208, 216 and 224 s, dense capture with the
  world, `--console series-s`, cache `cache-place`.

**The DirectStorage lines** (**read**, `crates/victory-hle/src/modules/dstorage.rs`, and
`crates/victory-core/src/logging.rs`): the module has five debug lines. One sums every 5 s
(`dstorage.rs:947`: requests, MB a second, busy and reading workers, staging waits, waiting
reads). One is printed at every `Submit` of the title's (`dstorage.rs:1490`). Three come only
with a failure. **Measured** in `combined1`'s four timeline windows: 5, 17, 20 and 21 `Submit`
calls in 8 frames each, so some tens of lines a second in the world, far under the bound given.
The loading before the world has no window and is **not measured**; count the lines there after
the run. The filter is a valid `EnvFilter` text, and the installed settings set no `VICTORY_LOG`
(read in `combined1`'s `result.json`), so nothing is overridden. An unreadable filter falls back
to the default level without a word: check that the 5 s lines are there.

**What it is to show beyond `combined1`**: the device kept; the bar scene by both the frames (a
one-second sheet of 155 to 190 s) and the draws a frame in 5 s steps from 140 to 195 s; whether
the piece split keeps the film whole under the set that tracked the fault; "being made" 0 and
`made=0` at the last library line; the views path's time on the title's threads against run
25's 35.6 ms; the chain's `Sleep` part gone; the account against `combined1` and run 24; the
frame as a time only with a quiet driver.

**What it cannot show as staged**: allocation failures of the piece split and the account by
the title's declared regions, both in `4f23a29b6`, which is left out (17.12).

**Whether to wait.** For the research agent's reading: no need, it is in (17.9's correction)
and the run is itself the test of its one open point (the piece split). For `4f23a29b6` and the
owned-resources agent's further counts: yes, if the seam with the chain sampler is settled
within the time one run takes, because a run without the failure count cannot say "allocation
failures 0" and would have to be repeated for it. If it is not settled soon, the run as staged
still answers the film's content, the views table, the fence wait and the pipelines.

**The driver's threads**: this folder's binary is new again, and a new binary or a newly warmed
library runs with busy driver threads in its first runs. The frame will
probably be a figure again and not a time; a time needs a second run of the same binary.

### 17.15 The owned resources' tip merged with the seam decided, and the run's set changed (2026-11-28, from 16:27)

Decided by the orchestrating session on 17.12's open point: the small form. The chain sampler
asks a ten-region function of its own, the trunk's test helper goes, the account's rows stay as
the owned-resources agent built them.

| commit | what |
|---|---|
| `3a56f025a` | merge of `fast/ownres` `65c2c822d` (on top of `4f23a29b6`): the piece split's count of the tiled heap's failure-flag stores, the revised `VICTORY_CARD_UA` with its census (both unset in the combined run), the account's rows by the title's declared regions; the line `own resources on the title's threads, a second` and `VICTORY_DSTORAGE_LINE`. No conflict of text. The merge alone does not build its tests (two `region_name` under `cfg(test)`). |
| `8f95ddb34` | the seam: `chainsample::region` and `region_outside` (the ten regions in the old numbering, which a fault cell's key and a sample's word hold in four bits and `PLACES` names), through `ownbuf::redirect_part` (a small accessor of the reservation's parts, diagnostics builds). `account::region_name` under `cfg(test)` (the trunk's helper) is gone; the sampler's test holds its places against its own regions. |
| `bf42c91fc` | the sampler's region count is used outside the tests too (a warning of the build before; no change of behaviour). |
| `b5a90a352` | `VICTORY_FAULT_BOOK_WORLD=1` (off unless set): the fault book's moments count in seconds of the film. See below. |

**Why the sampler keeps the ten** (**read**): beside the four bits, the declared regions' table
is behind a read-write lock (`declared::row`), and the sampler's rule is to ask no lock (its
fault count runs in the guard-fault handler). With `VICTORY_CHAIN_SAMPLE` unset nothing of it
runs. The other seams of 17.12 stand: `cardua::wanted()` (the switch or a census) is what the
launcher's creation-hook block and my `afe294a12` both ask, and `4f23a29b6` changed only the
allocation patch to `patch_wanted()`; the gate of `5cc4b2781` (`port_classes::way_at` only with
diagnostics) merged with the agent's rewrite of `cardua.rs` and still stands at its line.

**The fault book's clock** (**read** and **measured**). `VICTORY_FAULT_BOOK_AT` counts from the
first call of `faultbook::frame()`, the first frame's end, about 1.2 s after the log's first
line. The world (the first frame of 500 draws) began 60 to 119 s after the log's first line in
today's 37 runs with a world (`clock_offset.py`; this folder's runs: 82.4, 94.9, 86.5), and in
the owned resources' two runs the books asked at 120, 128, 136, 144 were written at 38.1, 46.4,
53.8, 62.2 s and at 30.0, 38.6, 46.8, 54.1 s of the film. So `152,156,160,164` as given would
have lain at about 66 to 80 s of the film, not at the cut to the bar. With the new switch the
moments count from the capture's world start (`capture::world_began`, which needs
`VICTORY_CAPTURE_WORLD`; the run sets it), and no book begins before it. **The timeline's
moments are on the first clock too** (`combined1`: 200 s was 114.6 s of the film); they are
left as granted, and the report names the film seconds they fell on.

**The run's set, as now granted** (`run_combined.sh`): 17.14's, with `VICTORY_DSTORAGE_LINE=1`
in place of the `VICTORY_LOG` filter, and `VICTORY_FAULT_BOOK=<bench\rootlayout-exe\books-<label>\book>`,
`VICTORY_FAULT_BOOK_AT=152,156,160,164`, `VICTORY_FAULT_BOOK_WORLD=1`.

**Built and tested** (**measured**, through the machine queue, 16:31 to 17:01):

| what | result |
|---|---|
| build, `diag` with diagnostics, `8f95ddb34` | exit 0 |
| `victory-gpu`, `b5a90a352` | 822 passed, 0 failed, 49 ignored; the card tests ran (the same 10 expected panics of tests of panics as before) |
| `victory-loader`, `b5a90a352` | 105 + 2 + 1 passed |
| `victory-hle`, `b5a90a352` | 174 + 1 + 1 passed, 7 ignored |
| build, `diag` without diagnostics, `b5a90a352` | exit 0 |
| build, `diag` with diagnostics, `b5a90a352` (the staged one) | exit 0 |

**Staged** (17:01): `bench\rootlayout-exe\victory.exe` is the diagnostics build of `b5a90a352`
(sha1 `b5f97d23...`); beside it `victory-a639e26c4.exe` (sha1 `1d86cc15...`) and the older ones.
**The plan** with it (17:01): 83,619 known, 3,273 made before, 0 bad, 0 to make, 0 to put in the
pipeline library, translation `d665f6ac...` (the same as before: nothing of the translator or the
pipelines changed).

**Full-size frames.** Asked by the orchestrating session after the user saw coarse meshes on the
screen: the picture is also to be judged shot by shot at full size from 100 s of the film on.
The run's `VICTORY_CAPTURE_FULL` therefore names every second from 100 to 246 (and the seven
earlier ones). **Read** (`capture.rs`, `full`): a full-size picture is taken only of a frame that
is saved anyway (every 16th), as one copy of its rows and a file made by a thread of its own, so
the title's side pays one copy of the picture about once a second; the file's making is a
thread's work for a fraction of a second each. Run 24's capture has full-size frames at 98, 121,
126, 131, 136, 151, 196 and 206 s only; elsewhere its half-size frames are the reference.

### 17.16 The run `combined2` (2026-11-28, 17:02 local; binary `b5a90a352`): the film is faulty again, the reads are late (**measured**)

Run folder `%LOCALAPPDATA%\DexNom Runtime\bench\20261128-170207-combined2`; the set of 17.15
(`combined1`'s set, `VICTORY_PIECE_SPLIT=1`, `VICTORY_FENCE_WAIT=1`, `VICTORY_DSTORAGE_LINE=1`,
fault books at 152,156,160,164 on the film's clock). Outputs beside the staged binary:
`combined2.txt`, `combined2-cut-seconds.txt`, `combined2-all-seconds.txt`, `combined2-shots.txt`,
`combined2-timeline-rank.txt`, `combined2-against-combined1-10-150.txt`, `sheets-combined2\`.

**Gates.** Device kept, outcome ok, 331.3 s, the world 247.0 s (from 22:03:24.647 UTC). Driver
background 118.5 ms a frame (median 125.0): busy, so 66.93 ms a frame over 29 lines is a figure,
not a time. This was the first title run of this binary and the first after the library's warm of
16:22. Library: made 0, loaded 3,255, 0 dropped while being made; no frame line of the world with
"being made". 0 failed reads. Failure-flag stores of the tiled heap 0 0 0 through the whole run
(heap 1,426 to 2,595 of 3,977 MB). Peak pagefile 23,267 MB; working set at the 12,000 MB ceiling.

**The disturbance of the other agent's search** (22:07:30 to 22:10:10 UTC) begins at film second
245.4: it covers the film's last 1.6 s only. The timeline's windows (film seconds 124.1, 130.9,
139.0, 147.0), the four fault books (156.5, 159.2, 161.8, 165.3) and every frame line before
243.7 s lie before it.

**The picture, shot by shot against run 24** (`shots.py`; this run's saved frames above run 24's
at the same film place; run 24 lies 4.7 to 4.9 s behind from 100 s on). Looked at, not counted:

| film s | what is seen | this run / run 24 |
| --- | --- | --- |
| 52.3 to about 55 | card: art missing, text on black | `frame-2686.png` / `frame-3479.png` |
| 99.5 to 152.4 | whole (apart 0.0 to 5.5, detail 0.94 to 1.04); the close-up banded in both | full size: `full-3726-126s.png` / `full-4695-131s.png`, `full-4046-146s.png` / `full-5047-151s.png` |
| 152.4 to 157.0, 160.4 to 164.7 | cards whole | `frame-4166.png` / `frame-5175.png`, `frame-4254.png` / `frame-5263.png` |
| 157.0 to 160.3 | the beach: the bridge and the boat in the middle distance missing for the whole shot; the black shape in the sky and the black patches at the glare are in run 24 too | `frame-4198.png`, `frame-4238.png` (= `full-4238-160s.png`) / `frame-5223.png`, `frame-5255.png` |
| 164.7 to 168.0 | the bar: no room, the characters before the open world, a flat block at the right; never arrives in the shot | `full-4374-165s.png` / `frame-5327.png` |
| 168.1 to 171.5 | card: art missing, text over the city | `full-4454-168s.png` / `frame-5367.png` |
| 171.6 to 173.0 | card: art and ground missing, text on black | `full-4550-172s.png` / `frame-5439.png` |
| 173.1 to 176.5 | card: the card before it in grey with smears | `frame-4590.png` / `frame-5471.png` |
| 176.6 to 180.3 | the kitchen: no room, no props; the woman in the beach clothes (177.1 s), then in an orange top (179.9 s) | `full-4686-177s.png`, `full-4766-180s.png` / `frame-5559.png`, `frame-5631.png` |
| 180.4 to 181.5 | her right clothes; fridge, hood and stove as plain blocks, still above the city | `frame-4782.png` / `frame-5655.png` |
| 181.6 on | the kitchen whole by 182.1 s (5.5 s after the cut) | `full-4806-182s.png` / `frame-5687.png` |
| 187.6 to 222.3 | rooms whole; the man in the earlier green shirt, not the tank top, to the end of the couch scene (never arrives) | `frame-5006.png`, `frame-5270.png`, `full-5686-221s.png` / `frame-5903.png`, `frame-6175.png`, `frame-6647.png` |
| 222.3 to 244 | equal to run 24 (apart 0.0 to 0.3) | |

Not judged: 244 s on (run 24's capture ends); full size against full size only where run 24 has
full frames (126 and 146 s here). The trunk's run 27 sheet `s27-bar.png` shows the same two
faults (the beach in other clothes, the woman before the dark horizon with a block at the left).
Draws a frame misjudge: 411 to 1,132 at 156 to 164 s where the cards are whole.

**The reads are late.** The line "dstorage a second" has three stretches with five to six of the
six workers inside the file read and little read: 40 to 54 s (3.9 to 50 MB/s, 300 to 970 requests
waiting), 156 to 176 s (1.2 to 36 MB/s against 83 to 241 at 153 to 155 s and 144 to 371 when the
queue drains at 177 to 180 s; longest request 148 to 763 ms; 420 to 1,670 waiting, 2,934 at 177 s,
0 at 180 s), 224 to 237 s (3.5 to 48 MB/s; no fault seen in the picture there). Staging waits 0,
failed reads 0. So requests were issued, stood and came late; none was refused. The textures
brought show it: from 150.9 to 171.8 s this run uploaded 6,315 textures (317 MB), run 24 over the
same film 28,986 (1,419 MB); at the film's end 174,567 (8,038 MB) against 195,807 (9,266 MB).
The disk alone (`disk_reads.py`: six threads, 48 KiB buffered random reads of the six largest
archives, nothing else running) gives 3,630 reads a second, 178 MB/s, median 1.50 ms, longest
70 ms. **Not known** why the reads are slow in those stretches. Run 24 had the same working-set
ceiling and a whole film; it has no request line. Checks proposed: outside counters beside the
next run (`\Memory\Pages Output/sec`, `\PhysicalDisk(_Total)\Avg. Disk sec/Read`), a run with
`VICTORY_DSTORAGE_IO=direct`, a run with the ceiling lifted.

**The owned resources' hooks at the cut.** 154 to 156 s: hooks 348 to 536 ms a second and
`flush()` 333 to 524 ms a second over all title threads, longest single call 85.4 ms, the table
lock's longest wait 16.2 ms, 7 to 8 frames a second with a longest frame of 366 to 546 ms. From
157 s on 4 to 210 ms a second. No call or lock wait of hundreds of ms. Fault books (40 frames
each): 72.0, 16.9, 51.7, 33.8 guard faults a frame on the tiled heap's processor side, 2.01, 0.46,
1.53, 2.53 ms a frame.

**The frame, from the timeline** (four windows of 8 frames in the close-up, 3,000 to 3,600 draws;
32 frames of 58.5 ms; `combined1` 74.6 ms; the driver busy in both):

- The chain behind the present, 55.76 ms a frame: our list threads 12.97 (recording 5.21, long
  list calls 4.09, woken and not running 1.75); our submitting thread 9.78 (the present 3.21, the
  lists' steps 2.36); the card running 9.76; the title's threads 7.62 (0.89 of it our descriptor
  writes on them); relay and landing 3.45; other helpers 2.35; parts under 0.15 ms, not
  attributed, 8.95. "A wait nobody seen here ended (Sleep)" 0.06 ms (`combined1` 9.00).
- Threads' running time a frame, 586.4 ms (ten of twelve processors): our list threads 164.0
  (list calls 94.8, of them `execute_indirect` 66.6), the title's job workers 102.1, the driver
  74.5, this run's diagnostics 47.9, DirectStorage workers 45.6, the title's five threads idling
  at `title+0x43c421e` 43.3 (`combined1` 80.2), our submitting thread 33.8, relay and landing
  29.7, other helpers 22.8, heap sync 5.8, the presenting thread 4.6, the render thread 3.6.
- The card: 25.13 ms running 19.1 submissions, 32.20 ms idle a frame.
- The views path on the title's threads: "a view written into a descriptor slot" 3.20 ms a frame
  in 32.9 calls (run 25: 35.6 ms); "descriptors copied by the device, one range" 11.42 ms in 36.7
  calls, longest 26.25 ms.
- Waits we end on the title's threads: the render thread in `fencewait::poll` 27.49 ms a frame
  (24.22 ended by the relay, 3.27 by the submitting thread); the presenting thread 23.29 ms a
  frame in "a present waits for the one before it to be sent".

**The account, 10 to 150 s, against `combined1`:** the submission's steps 10.55 to 7.04 ms a
frame; refreshes 10.64 MB and 9.64 ms to 8.65 MB and 6.17 ms; guards 144.2 blocks and 66.1 faults
to 85.9 and 27.1 (the piece split); root-constant copies 0.58 to 0.57 MB; card sends 4.85 to
4.22 MB. Card copies checked: 7,469 alike, 0 differing. Views round trip 586,191 checked, 0 faults.

**After the run:** `fast/bindholders` `9bb67e8b0` merged as `e62567ee3` (no conflict of text);
suites on it: `victory-gpu` 823 passed, 0 failed, 49 ignored; `victory-loader` 105 + 2 + 1;
`victory-hle` 174 + 1 + 1, 7 ignored; the build without diagnostics exit 0. Not staged: the
staged binary is still `b5a90a352`.
