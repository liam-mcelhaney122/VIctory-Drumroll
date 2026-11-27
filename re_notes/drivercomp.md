# Why the driver's compiler ran through whole runs whose pipelines all came from the library

Date: 2026-11-27. Installed binaries: `fast/next` c48287999 (built 23:54; runs s-4, s-5, stacks,
stacks2) and the 00:29 rebuild (run s-6). PC: RTX 3080 Ti, driver 621.14, Developer Mode off.

Tags: **[read]** taken from a file or log; **[measured]** a measurement of mine (here only
read-only queries of cache files, no title run); **[derived]** concluded from the above;
**[assumed]** not checked.

## Short answer

1. In the affected runs the NVIDIA driver compiled shaders that it already had in its cache,
   with 1 to 3 bits different in the stored IR. The pipeline library gave the D3D12 objects, but
   the driver did not find its own binary for them under the key it computed this time. So it
   compiled again: about 1,000 times while stacks2 was loading, about 100 times in s-6. Then,
   in the world, its background threads kept compiling and storing about one new variant a
   second for the rest of the run. The good runs added about 10 entries each. **[measured]**
   What the toggled bits mean, and so what makes the driver's key differ in one run and not
   another, is not established. **[derived/open]**
2. The log signature: by world entry, no line says the background work has `gone quiet`, or
   the `driver background threads` lines stay above about 300 ms a frame after world entry.
   The earliest marker in today's logs is a `host pipeline library saved bytes=0 … made=0`
   line (2 of 2 affected runs, 0 of 3 good ones). The direct marker is the new
   `slow_loads=` count on `host pipelines all made` and on the save line, from this branch.
   Outside the log: new keys in the driver's cache (`D3DSCache\<app>\…VEN_10DE….dxcache`;
   queries below).
3. What would stop it: Developer Mode on, which makes the existing
   `VICTORY_D3D12_BACKGROUND=0` take effect (`SetBackgroundProcessingMode(DISABLE_BACKGROUND_WORK)`
   answers 0x887a002d today). Cost: one Windows setting. It would not stop the compiles inside
   `LoadPipeline` during loading, only the endless background work. Whether shaders left
   unoptimised run slower on the card is not measured. Cheaper partial steps are listed at the
   end.

## Evidence

### The four runs and s-6 [read: run.log, summary.txt]

Per 10 s from the first log line: `pso` = host pipeline lines, `bg` = driver background ms a frame.

- **Good runs (s-4, s-5, stacks).** About 1,724 PSOs arrive in the first 10 s and are all
  loaded by +8 s. The background threads spend 31 to 36 s of CPU and log `gone quiet` at
  +14 to +16 s. At world entry (+50 s) there is a short burst (40 to 364 ms a frame for one
  bin), then about 0 for the rest of the run. The whole run spends 45 to 106 s of
  background CPU.
- **stacks2.** Only 1,223 PSOs arrive in the first 10 s, then 152, 122, 260 and 43 straggle
  in until +50 s (`host pipelines all made … loaded=2919` only at 05:24:58). There is no
  `gone quiet` line. The background threads run at 100 to 130 ms a frame during loading,
  then at 400 to 900 ms a frame from world entry to the end: 655 s of CPU in total.
- **s-6 (new exe).** Loading looks normal: 1,945 loaded by +10 s and `gone quiet` at +17 s.
  From world entry (+55 s) the background threads run at 370 to 830 ms a frame to the end.
- **Same work in every run.** Host PSO lines are 2,930 or 2,931 in every run, `made=0`, and
  the line counts per module are within a few percent between s-5 and stacks2. The early
  list and the library file are identical at the start of s-4, s-5, stacks and stacks2:
  `early-pipelines.txt` was not rewritten until stacks2's save at 00:24:45, and
  `host-pipelines.bin` has not changed since 00:10:36.
- **The stack sampler is not the cause.** The samples were taken 00:25:59 to 00:26:58
  local, after stacks2's background work had already failed to go quiet during loading
  (from 00:24:16) and after the world-entry jump (00:25:23). **[read: file times; derived]**
- **What the busy threads are.** `D3D Background Thread 0`–`3` start in D3D12Core
  (`D3D12GetInterface+0x23964`), call into nvwgf2umx and then nvgpucomp64, in 22 to 25 of
  25 samples. That is the runtime's background-processing thread pool (DirectX spec
  "BackgroundProcessing": drivers "submit CPU tasks (typically PSO recompiles) to the D3D
  runtime for low priority execution"). **[read]**

### The driver's own cache records the difference [measured, read-only]

`%LOCALAPPDATA%\D3DSCache\1a79969127996f49\6F75932F-…_VEN_10DE&DEV_2208&SUBSYS_1535&REV_A1.dxcache`
is an SQLite database. It has the tables `keys(keyid, key, last_accessed)`, `vals(keyid, type,
value)`, `app_id(exe_path = …\DexNom Runtime\victory.exe)` and `compiler_id(NVIDIA_AMPERE_GA102)`.
It holds 84,329 keys and 3.67 GB of zstd values. Each key has a type-0 value (an LLVM bitcode
body, `BC C0 DE`, for kind 128) and a type-1 value of 40 bytes whose first u64 is a kind:
128 and 256 come in pairs, and 16 also appears.

I opened it with `mode=ro&immutable=1`. Its mtime is unchanged and no -shm or -wal file was
touched. Immutable mode does not read the 5 MB -wal, so the latest few minutes of s-6 may be
missing. Keyids grow with insertion, and new keys carry their insertion time as
`last_accessed`. The counts below come from the scratch scripts `dxhist.py`, `dxkinds.py`,
`dxdup.py`, `dxpair.py` and `dxdiff.py`.

| process(es) | keyids added | of which kind-128 pairs | when |
|---|---|---|---|
| warm step (00:03–00:11) | 8,536 | 3,363 | steady 100–200 per 20 s |
| s-4 + s-5 + stacks | 156 | 51 | 1–12 per 20 s |
| stacks2 loading (00:24:00–00:25:00) | 2,166 | 1,005 | 403, 251, 351 per 20 s |
| stacks2 in the world (00:25–00:28) | 638 | 214 | 12–35 pairs + as many kind-16 per 20 s |
| s-6 (00:32:20–00:36:20, partial) | 822 | 309 | 107 in loading, then 11–43 per 20 s |

- Of stacks2's 1,005 new kind-128 bodies, 978 have the same length as an older entry, and
  the nearest older entry differs by 1 to 3 bytes. The differences are single-bit flips
  (`61>69`, `14>94`, `15>95`, `85>a5`, `18>1a`, `c9>c1`), and they go in both directions
  across entries. Only 27 bodies are identical to an older one. So stacks2 recompiled the
  same shaders under a slightly different input, not new shaders. **[measured]**
- The first u64 of kind-16 records' field 1 carries a value that changes per process
  (`0x2e…`/`0x6c…` warm, `0x49…` good runs, `0x8d…` stacks2, `0xd8…` s-6). **[measured]** I
  read these as the background (re-optimised) results, tagged per process. **[assumed]**
- NVIDIA's own `DXCache` series for this program (`0002a9ddd953f4b6`–`bd`, 3,840 MB; the
  `b6` file is exactly 2 GiB) has not been written since 00:10:36, when the warm step's
  last process ended. No title run wrote to it, good or bad. Title runs end through
  `TerminateProcess` (exit code 1, `victory-loader` `end_process`); the warm processes exit
  with code 0. **[read]**

### What follows [derived]

- **The CPU belongs to the driver compiling.** The cost of the affected runs is the driver
  compiling, both inside `LoadPipeline` during loading and on the background threads in
  the world. It is not our code making pipelines: `made=0`, and the library returned every
  pipeline.
- **The slow loads in stacks2 are those compiles.** The library loads straggled for 40 s,
  and the driver added 1,005 compile pairs in those same 60 s. One of the loads took
  ≥ 1,000 ms and longer than recorded before, which set `note_time` → `USED_CHANGED` → the
  `saved bytes=0` line.
- **The in-world work does not converge within a run.** It stores about one new variant
  a second while we create no pipeline. Driver-initiated recompiles are measurement-driven
  (spec: the driver "may instrument workloads in any manner of their choosing"), so the
  workload decides how much there is.

## Hypotheses: status

| hypothesis | status | evidence |
|---|---|---|
| The driver re-optimises library pipelines in the background and keeps the result only in its own cache | **Partly true, not sufficient.** Every run spends 31–40 s at the start, good runs too, and results go to D3DSCache, not DXCache. It does not tell good from bad runs. | per-run start burst; DXCache mtimes; D3DSCache kinds |
| `LoadPipeline` fails and the pipeline is made again without our counter | **False.** `made=0`, and `loaded` reaches 2,919/2,926 in all runs. The compiling happens *inside* successful loads (driver-side miss). | library lines; D3DSCache pairs during stacks2 loading |
| The driver's disk cache was evicted or hit its size limit after the warm step | **Not supported.** No key has been removed (keyids contiguous 1..84,329; 47,219 entries last used before 23:00 are still there). The new entries are recompiles under a changed input, not refills. The DXCache `b6` file at exactly 2 GiB could be a cap, but no title run writes DXCache at all. | dxhist, dxdup |
| Loading still going on late in a run | **True for stacks2's loading** (loaded=2574 at +40 s against about 1,900 at +8 s in good runs), but it is the symptom of driver compiles in `LoadPipeline`. False for s-6. | bins |
| The stack sampler changes something | **False as a cause.** The behaviour began before the first cdb attach. It may add to the cost; not measured. | file times |
| Something other than pipelines (buffers) makes the driver compile | **No sign.** The new cache entries are the same shaders' IR again, and the thread stacks are in the shader compiler. Buffer creation does not explain bitcode recompiles. **[derived]** | dxdiff, stacks |
| New exe (s-6) | **Consistent but unproven.** The warm step before s-6 made and stored 0 PSOs ("0 to put in the pipeline library"), so no clean-exiting process of the 00:29 exe had created these PSOs. It does not explain stacks2, which used the same exe as the good runs. | warm logs |

## Open: what makes the driver's input differ in some runs

The flipped bits are inside the driver's stored IR for a given shader. Our DXIL cannot differ:
the library would then refuse the load (name and description mismatch) and `made` would rise.
**[derived, assumes the runtime compares bytecode]** So the varying input is on the driver's
side. Candidates, none checked:

- an optimisation-level or "quick compile, optimise later" flag chosen under load;
- a value the driver specialises on from runtime state, such as root constants, descriptor
  heap placement or sampler state;
- profile data from a previous process.

The toggles go both ways across entries, so the input takes at least two values from run to
run. Telling them apart needs either the meaning of those bits (reverse engineering
nvgpucomp64; not done, heavy) or controlled runs (below).

## Recommendations and costs

1. **Turn on Windows Developer Mode.** Settings → System → For developers. The
   `VICTORY_D3D12_BACKGROUND=0` the install already sets then switches the background
   work off. Cost: a one-time setting. Risk: shaders stay at the driver's first-pass
   quality. Run 54 (notes in `host.rs`) saw 1,000–1,200 ms a frame become 830–950 ms the
   moment the threads stopped. Card-side cost not measured. It does not stop compiles
   inside `LoadPipeline`, which made stacks2's loading 40 s slow.
2. **Measure the slow-load signature in every run.** This branch logs `slow_loads` and
   `slow_loads_ms` (library loads ≥ 100 ms) on `host pipelines all made` and on the save
   line. Cost: two atomics per load. It marks an affected run within the first minute.
3. **Controlled runs (at most 2, through the queue).**
   - (a) Repeat the installed binary twice in a row with no rebuild. If the second run is
     good and adds few D3DSCache keys, "first process of this exe" (s-6) is confirmed.
   - (b) Run with `VICTORY_PIPELINE_WORKERS=1`. If the slow loads and the miss storm go
     away, the driver's choice depends on load concurrency or CPU pressure (the
     quick-compile hypothesis).

   Cost: about 5 min of machine each.
4. **Warm step.** After a rebuild, the warm step now makes 0 PSOs ("2930 made before"), so
   the first title run of a new exe is the first time the driver sees these PSOs from that
   binary (s-6). If (3a) confirms it, the warm step should create (or load) every library
   PSO in a process that waits for `COMMIT_RESULTS` and exits cleanly, as the 00:03–00:10
   step did, whenever `victory.exe` changed. Cost: the 427 s library pass after each
   install, or less if loading is enough.
5. **Not recommended:** `pin` or `low` priority as the fix. Low is already on. The threads
   still took about 3.7 cores, because idle cores exist at 5 fps.

## Not checked

- No title run of mine. Everything about the cause is from logs, stack files, file times and
  the cache database.
- The meaning of the flipped IR bits. The NVIDIA DXCache `.nvph` format.
- Whether `last_accessed` is updated on cache hits (it seems not to be: good runs show almost
  no touched keys).
- The NVIDIA control-panel shader cache size setting. Web sources disagree on the default
  (a 16 GB figure from one secondary source).
- Whether the runtime compares PSO bytecode on `LoadPipeline` or only the container hash.
- The 5 MB D3DSCache -wal (not read in immutable mode).
