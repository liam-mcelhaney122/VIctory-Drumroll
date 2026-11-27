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
  counted (reason "host refused"). Host words: visibility all, one register per stage (b0, b1),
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

## 4. Statements to check with a run (section 4 of the brief, filled after the code)

See the end of this note (written after the implementation).
