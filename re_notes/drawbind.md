# The bind of a draw, split by part (`fast/drawbind`, 2026-11-28 evening)

Branch `fast/drawbind` off `fast/combined` `f8c2027c9`. Module `crates/victory-gpu/src/bindsplit.rs`;
the hooks in `draw.rs` (`State::bind` / `bind_parts`, `prepare_for` / `prepare_parts`,
`stage_tables`, `table_inputs`, `seen_view`, `seen_words`, `heap_buffers`). Every figure below is
marked **read** (in code), **measured** (in a named file), **derived** (from what) or
**assumed**. Nothing here was run in the title.

## 1. What the bind does per draw (read)

`execute_indirect` (and a direct draw, `draw.rs` `prepare`) calls `prepare_for`, which calls
`bind`, then sets the vertex buffers, the index buffer and the targets' states. `bind` does, per
call, for the graphics or compute root:

| part | what it does | per draw? |
|---|---|---|
| early textures | `early_textures`: the texture pass for textures picked by index, within a budget | every bind asks; work only while the pass has some |
| heaps | `SetDescriptorHeaps` | only when the title's heaps (or the fallback/sampler need) change |
| signature, pipeline | `Set*RootSignature`, `SetPipelineState` | only when they change (`host_roots`, `host_pipeline`) |
| tables | `State::tables` per stage: tables of the title's own slots (mirror each entry into the host heap slot, make its view readable), tables past the host's slots or with constant buffers copied into dynamic slots (`fresh_tables`, keyed by a hash of every record of the table, read from title memory), root SRVs/UAVs as one-view tables | every bind, every stage, every group; readiness kept per list by epoch (`OWN_TABLES_ONCE`, `READS_ONCE`) |
| memory by address | `memory_ready` for shaders that read title memory by address | per bind of such a shader |
| words | the user-data block (`Set*Root32BitConstants`): tables' byte offsets, title constants, our words | every bind, the whole block (compute always; graphics unless `VICTORY_SAME_STATE`) |
| tables' constant views | `table_constant` per register, `Set*RootConstantBufferView/ShaderResourceView` | every bind |
| root views | title root views (`root_view_at`: find the host copy, refresh), ours (`SLOT_MEMORY`, `SLOT_STRIDES`) | every bind |
| the heap pass | inside `heap_buffers` (the `SLOT_STRIDES` view): the pass over the heap's buffers and textures, once a frame a heap, by the first bind that asks | once a frame a heap, but inside a draw |
| root UAVs | `root_uav` | every bind of a writer |
| vertex, index | `shadow::find_any` + `refresh` per slot, `IASet*` | every draw (filtered only by `VICTORY_SAME_STATE`) |
| targets | `ensure_state` per target and depth | every draw (a barrier only when the state moves) |

So the earlier agent's reading ("everything set again per draw") is right for the host *calls*
(words, views, buffers; root signature and pipeline are already filtered), but the calls are not
where the time is (section 2).

## 2. Where the time goes, from what exists (measured, older runs; not this split)

- Run 3 (`bench\20261128-194920-combined3\run.log`, one line at 00:52:03 world, not a median):
  indirect executions 113.19 ms a frame over the list threads, of it bind 96.24 (4,252 calls);
  list calls translated 36,349 in 195.1 ms (all list threads). Binds counted by `rootlayout`
  6,978 a frame, 1,920 root signatures set, 10,746 constant sets, 7,687 views and one-view tables.
  `samestate` with its switch off counts calls only: root constants 10,758, our root views 24,572,
  vertex buffers 4,133, index buffers 132 a frame. Descriptor tables: 5,428 made-afresh tables
  asked (1,557 the list's own again), 3,871 made with 22,908 slots; 3,447 root views as tables
  (2,751 made); 9,342 tables of the title's own slots read, 4,920 left as they were.
- The only runs with `VICTORY_TABLE_COSTS=1` are of 2026-11-27 (e.g.
  `bench\20261127-114322-vs-store\run.log`, line at 16:45:15; another switch set, a day older):
  `State::tables` 86.7 ms a frame on all threads, of it own entries mirrored 23.6 (13,950, 1.69 us
  each), own entries made readable 18.1, views looked up for tables made afresh 14.0 (3,413, 4.1
  us each), made readable 10.8 (18,331), own entries skipped 6.1 (54,831), own checked 4.0, own
  tables 2.6, slots taken 2.1, keys 1.6, again 0.9, the rest about 3.
- **Derived** from that line: the tables were about 45 % of the list threads (86.7 of about 190
  ms); of the tables, about 15 ms (keys, own tables, again, own checked, own skipped: 18 %) is
  finding that nothing changed, about 71 ms is first work in a list (an entry mirrored, a view
  made readable, a table's slots made). The API calls the bind makes (about 25,000 a frame,
  **derived** from the counts above) cost tens of nanoseconds each on the processor: a few ms.

That is a reading, not the split: the split (section 3) is what a timing run gives.

## 3. The split (`VICTORY_BIND_SPLIT=1`, read once; built)

One line a frame (with the tables line): per kind of call (indirect executions, direct draws,
direct dispatches) milliseconds a frame by part (the twelve parts of section 1 plus the heap pass)
and counts: binds, failed, heap sets, root signatures set/kept, pipelines set/kept, stages with
tables, of them able to be taken again, same inputs and nothing changed, same inputs but the list
changed, other inputs, taken, checked, check differences, checked walks with entry work, graphics
root constant sets and of them the values the list had, graphics root view sets (all kinds and
one-view tables) and of them the address it had, compute root sets, vertex buffer sets and same
views, index sets and same view, binds whose targets moved the epoch.

"The same value" is per recording (`HostList::life`) and per root signature: `SetGraphics
RootSignature` and `SetDescriptorHeaps` leave the root arguments undefined, so `Seen` forgets
them there (D3D12 rule, **read** in the API's documented behaviour; the code already resets
`host_roots` on a heap change). Cost: one `rdtsc` (no fence) a part, about 15 parts a bind, some
7,000 binds a frame: about 1-2 ms a frame of list-thread time (**derived**, at 10-20 ns a read).
`VICTORY_TABLE_COSTS=1` still splits the tables part further (it costs more: two fenced reads a
lap).

## 4. What a port would do, and what the earlier switches cover

(Section 5 of the reply carries the same in prose; kept short here.)

- **Redone although nothing changed:** the graphics user-data block, root views and vertex/index
  buffers set again with the values the list has (`VICTORY_SAME_STATE` filters exactly these;
  merged off; `fast/drawstate` measured vertex buffers repeating 95 %, index 70 %, list threads
  x0.95, no frame change in `next-ab3`); the tables' readiness checks for tables already ready
  (keys, own tables, own checked, own skipped: about 15 ms a frame in the 11-27 line), which
  `VICTORY_BIND_SAME` (section 5) takes where a stage's inputs did not change.
- **Only because the console's descriptor model differs:** the mirror of the title's records into
  the host heap (the title writes 32-byte records naming our views; the host needs its own
  descriptors); tables past the host's 720,000 slots or holding constant buffers copied into
  dynamic slots per list (heap capped at 1,000,000 on this card, **measured** in run 3's log);
  hashing a table's records to find it again. Binding by holder (`VICTORY_BIND_HOLDERS`, late and
  ahead) moves the making to the fill and binds a run by copy: list threads x0.83-0.91, frame
  x0.97-0.99 (`bindholders.md` 8, 10.19); it is unset on `fast/combined`. The title's root layouts
  (`VICTORY_TITLE_ROOTS`) halve views and cut root-signature sets 57 % but raise constant calls
  8,402 to 14,355 and lost the device in 4 of 5 runs and 3 of 3 alternated (`rootlayout.md` 14,
  memory note): parked.
- **Per draw by design of today's layer, not of a port:** readiness per list and per view
  (`readable`: a buffer's host copy refreshed, a texture uploaded and moved to a readable state)
  for every first read of a view in each of about 225 lists a frame; the epoch throws it away at
  every texture transition and copy in the list (`VICTORY_MOVED_ONLY` keeps what a move does not
  concern: 6-9 % of the own-slot tables; not in run 3's set). A port's renderer issues its
  barriers per pass and its uploads when the data change: that is P1/P2 (unified memory), not the
  bind. Lock-free notes for the heap (`VICTORY_HEAP_NOTES`) took the heap's lock waits to 0 with no
  frame gain (run 3), so the locks are not what the present waits on.
- **Really needed per draw on a PC:** the table offsets or handles that differ, the root views
  and constants that differ, the pipeline when it changes, and barriers when a resource's use
  changes.

## 5. Built: a stage's tables taken from its walk before (`VICTORY_BIND_SAME`)

`State::stage_tables` (in front of `State::tables`): for a graphics stage whose tables are not
per bind (no stores, no table constant buffer, no UAV in a table, no ambient stand-in or probe,
neither `crate::bindholders::used()` nor `crate::tablefill::used()`), the inputs are compared with
the same stage's (by its place in the pipeline) walk before in this recording: the plan, the
recording, the heaps, the tested depth target, every group's title table address and every
indexed table's constant, and the list's epoch, writes and card-only count as that walk left them.
If all are equal, the walk's offsets and its tested-depth read are taken and `State::tables` is
not run; otherwise it is walked and remembered. Read at every bind (`crate::opted!`), so
`VICTORY_AB=<s>,VICTORY_BIND_SAME` alternates it. The remembered walks are forgotten when the
list's dynamic slots are given back (`release_dynamic_slots`) and on the title's reset
(`State::default`).

Why this is safe (**read**, and what the check tests): with the epoch, writes and card-only count
unchanged, `State::tables` finds every table it made or read at that epoch ready for the same
reader (`FreshTable::ready`, `OwnTables::ready`, `listcost::known_ready`) and only pushes their
offsets; what differs is that it reads the title's records again (to hash them, and `shown`). So
the shortcut assumes the title does not rewrite a table's records between two draws of one list
while that list is translated (the assumption `crate::indirectcall` already makes for its repeat,
and the console's own rule: the card reads the records when it runs the list).

The check `VICTORY_BIND_SAME_CHECK=<n>` (read once, 0 by default): every n-th stage that would be
taken is walked as well; differences counted (offsets, tested depth read, the walk moved the
list's epoch, writes or card-only count) and the first logged; walks that went through an entry
or made a table are counted apart (work the shortcut left out; not by itself a wrong binding).

What it can remove at most (**derived**, from section 2's older line): the part of the ~15 ms a
frame of "finding nothing changed" that falls on stages whose inputs repeat; how many do is the
split's count "same inputs, nothing changed". It does not touch the ~71 ms of first work.

## 6. Tests

(Filled in below as run.)

## 7. The proposed run

See the reply; written there with what each outcome means.
