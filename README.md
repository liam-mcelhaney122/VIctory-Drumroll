# VIctory-Drumroll

**An experimental Windows compatibility layer and graphics performance project for an Xbox Series title.** This fork of [DexNom/VIctory](https://github.com/DexNom/VIctory) runs title code supplied by the user and translates the console-facing services and graphics work for Windows.

The goal is to remove whole layers of per-frame translation so the title can run more like a native PC port. This is active research: the goal has **not** been met, visuals have known defects, and performance varies. You need your own game files; the project is not affiliated with or endorsed by the game's developer or publisher.

## How it works

```mermaid
flowchart LR
    A[Your own game files] --> B[Loader maps title code]
    B --> C[Compatibility layer\nprovides console services]
    C --> D[Graphics layer\ntranslates GPU work]
    D --> E[Windows Direct3D 12\nand your graphics card]
    A --> F[Shaders and assets\nprepared in a local cache]
    F --> D
```

The title's x86-64 code runs on the host; VIctory supplies services it expects and translates its graphics commands and shaders. Preparing shaders ahead of time helps reduce work during a run. For the components and data paths, see [architecture](docs/architecture.md).

## What we are changing

Today, a frame goes through extra steps: commands are recorded, read again and converted; memory changes are tracked and copied; then the GPU runs the work. The project aims to remove these stages one by one. The terms used here and in the notes are explained in the [dictionary](#dictionary) below.

```mermaid
flowchart TD
    subgraph Today[Current path]
      A[Title records commands] --> B[Layer converts command lists]
      B --> C[Track and copy memory]
      C --> D[GPU renders]
      D --> E[Copy results back when needed]
    end
    subgraph Goal[Direction of work]
      F[Title records host commands] --> G[Resources ready on GPU]
      G --> H[GPU renders]
      H --> I[Read back only what the title needs]
    end
    Today -. remove redundant stages .-> Goal
```

| Work | The idea | Status in the 2026-11-29 snapshot |
| --- | --- | --- |
| **A · Descriptors** | Prepare descriptions of GPU resources when they are written, instead of repeatedly at draw time. | Partial: some table binds avoid conversion; root views and other work remain. |
| **B · Memory** | Give resources suitable GPU memory and avoid unnecessary tracking, refreshes and read-backs. | Partial: write-watch queries fell, but guarded pages and refreshes remain. |
| **C · Command lists** | Record host command lists directly, removing the second translation pass. | Partial: selected passes use host lists; most still use the old path. |
| **D · GPU time** | Measure and improve the GPU's own work. | Not started. |
| **E · Streaming** | Prepare and read game data more efficiently to reduce missing or late content. | A stopgap exists; the planned system is not built. |
| **F · CPU scheduling** | Improve the title's worker scheduling and fence handling on the host CPU. | Not started. |

Success means one complete opening-film run with a complete pipeline library and intact picture, where the counters show **no per-draw descriptor conversion, no layer write-watch or guarded pages and unnecessary read-backs, and no second pass over submitted command lists**. The frame time will be reported as measured; 30 fps is not promised. Details, counters and open questions are in the [full port plan](docs/port-plan-2026-11-29.md) and [combined-run notes](re_notes/combined.md).

## Current results and limitations

The last whole-film build on `main` in the 2026-11-29 snapshot was run 10. On Windows 11 with a Ryzen 5 5600X, RTX 3080 Ti, Series S profile, 1080p and ray tracing off, it measured **16.4, 17.2 and 27.8 fps** across the three recorded stretches. Earlier runs measured faster on the same machine; the cause of the difference remains open. These numbers are not a performance promise for other systems or scenes. See the [full measurements](docs/port-plan-2026-11-29.md#where-it-stands-2026-11-29).

Known issues include black sun and water glare, inconsistent beach colour grading, missing draws when a host pipeline is unavailable, and a write-watch test that can spin indefinitely. A later build 13 did not reach the world on its first title run and is not on `main` in that snapshot.

## Build and run

You need Windows 10 or 11 x64, an AVX2-capable CPU, a Direct3D 12 GPU with shader model 6.6 and mesh shaders, the pinned Rust toolchain, MSVC build tools, and your own title dump.

```powershell
git clone https://github.com/liam-mcelhaney122/VIctory-Drumroll
cd VIctory-Drumroll
copy victory.example.toml victory.toml  # Set paths to your files outside the repo
cargo build --locked --profile diag -p victory --features diagnostics
scripts\play.ps1 -Exe <path to your executable>
```

For the ahead-of-time shader and pipeline preparation commands, run conditions, and the switches used in measurements, see [how to run it](docs/port-plan-2026-11-29.md#how-to-run-it). Stage switches are off by default, so a plain launch does not reproduce benchmark configurations. What each switch does is under [Flags](#flags).

## Flags

Everything optional is set through environment variables named `VICTORY_...`. This tree reads 724 of them. The tables below describe the 46 a person is most likely to set or to meet in the notes; **every flag, with its values, its default and what it does, is in the [complete flag reference](docs/switches.md).**

- **Setting one.** Set it in the shell before starting `victory.exe` (PowerShell: `$env:VICTORY_NAME = "1"`). The launcher also reads lines of the form `VICTORY_NAME=value` from its `launch-settings.txt`.
- **Values.** `1` turns a flag on. `check` runs the new path beside the old one and counts every disagreement. `census` and `look` only count or report. A few flags are on by default and take `0` to turn them off; the tables say so.
- **Defaults.** "Default" is what happens when the flag is not set. The launcher's own settings can differ, and the description says so where that is known.
- **A warning.** The flags of work A, B and C are off by default and most were built to be measured in one run. Many need each other, and a set put together by hand can cost speed, break the picture or lose the graphics device. The set of every measured run is kept in `tools/bench/combined/` as `combined<run>-env.txt`. A plain start with none of them is the supported way to run.

**Everyday settings**

| Flag | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_CONFIG` | a path | ./victory.toml | The config file the layer reads its folders from. An empty value means unset. |
| `VICTORY_GAME_DIR` | a path | the config file's | The folder of the game, overriding the config file. An empty value means unset. |
| `VICTORY_CACHE_DIR` | a path | the config file's, else a default cache folder | The layer's cache folder, overriding the config file. The installed launcher reads it as a folder inside its install folder and passes its own cache folder to the title run. |
| `VICTORY_DATA_DIR` | a path | the config file's, else a default data folder | The layer's data folder (saves and state), overriding the config file. The installed launcher sets it to its own state folder and ignores it in launch-settings.txt. |
| `VICTORY_CONSOLE` | series-s | series-x | Which console model the launcher tells the title it runs on: series-s for the smaller one, anything else the larger one. Also read from launch-settings.txt. |
| `VICTORY_D3D12_ADAPTER` | an adapter index or name | a high-performance SM 6.6 adapter | Chooses the graphics adapter the layer makes its device on. |
| `VICTORY_DISPLAY_MODE` | WxH (for example 1920x1080) | 3840x2160 | The display size the layer reports to the title as the console's display. |
| `VICTORY_OUTPUT` | a size WIDTHxHEIGHT (1920x1080, 2560x1440, 1280x720, 1664x936, 3840x2160) | off | Sets the title's output size by changing its code at load; left alone if the title's code differs from the expected build. |
| `VICTORY_WINDOW_MAX` | a size WIDTHxHEIGHT | the screen's work area | Limits the window to a smaller size than the work area without changing the title's render targets; the picture is scaled to fit. |
| `VICTORY_UPSCALER` | 6 / 7 | off (the title's choice) | Makes the title use its own upscaler (6) or FidelityFX (7). |
| `VICTORY_RENDER_SCALE` | a scale (0.5 to 1.0) | off (the title's 2/3) | Sets the render scale of the title's own upscaler by changing its code at load. |
| `VICTORY_FFX_SCALE` | a scale (0.5 to 1.0) | off | Sets the render scale of the FidelityFX upscaler by changing the title's code at load. |
| `VICTORY_PREPARE` | 0 | on | 0 (in the environment or launch-settings.txt) makes the launcher skip the preparation step (making missing pipelines) before it starts the title, like --no-prepare. |
| `VICTORY_PIPELINE_BOOK` | 1 | off | Keeps every pipeline the title creates on disk in the cache folder, so victory warm can make their host pipelines ahead of a run. |
| `VICTORY_ONE_PAD` | 0 | on | The title sees one controller that is always there, fed by the keyboard and every host pad; 0 shows each host pad as its own device. |
| `VICTORY_WORKING_SET_MAX_MB` | a size in MB | 0 (none) | Sets a hard ceiling on the process's working set when the title first asks for memory; Windows then pages out the least used pages beyond it. |
| `VICTORY_BVH_BUILDER` | 1 | off (play launcher ray-tracing option: 1) | Lets the console's ray-tracing structure builder pipelines run, all or none; also keeps windows of title memory in shared PC memory only. |

**Work A: descriptors**

| Flag | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_VIEW_PLACES` | 1 | off | Host descriptors that draws' tables ask for are copied from a stored place of the view instead of being made again. |
| `VICTORY_VIEW_PLACES_AT_CREATE` | 1 | off | With view places on, the layer's device makes a view's place as soon as the title creates the view, so the table fill finds it made. |
| `VICTORY_TABLE_FILL` | set (any value), or named in VICTORY_AB | off | Patches the title so the layer notes each descriptor table as the title fills it; a draw that binds a noted table then needs its records neither read nor hashed. |
| `VICTORY_TABLES_AT_FILL` | 1 (or named in VICTORY_AB) | off | Descriptor tables are written into host slots when the title fills them, so a draw binds the title's own offset without reading records or making descriptors. Needs VICTORY_VIEW_PLACES. |
| `VICTORY_TABLES_REST` | 1 / all / a list of outside, samplers, picked, pool | off | Takes the tables VICTORY_TABLES_AT_FILL leaves on the old path the same way: tables given from outside, sampler tables, slots picked by index and the pool. Needs VICTORY_TABLES_AT_FILL. |
| `VICTORY_TABLE_MOVES` | 1 (or on) / check | off | Tables taken as they stand are judged out of date by the host copy each slot names, not by one global count of moved buffers; check only counts what the rule would keep. |
| `VICTORY_OUTSIDE_REUSE` | check | off | Counts writes of the layer's device into a slot of a table given from outside while a list that bound the table is not yet submitted or not yet finished; should be zero. |
| `VICTORY_TITLE_ROOTS` | 1 (or named in VICTORY_AB) | off | Draws bind through fixed root layouts made from the title's own root signatures instead of the layer's usual layout; shader translation changes to match. |

**Work B: memory**

| Flag | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_OWN_BUFFER` | 1 | off | Makes the title's 174 MB graphics buffer a buffer of the layer's on the card; processor writes go up when the title hands blocks back or writes ranges back, and nothing of it is refreshed or watched. |
| `VICTORY_OWN_HEAP` | 1 | off | Puts title buffers without unordered access from the title's write-combined heap into a pool of card memory the processor maps, so the card reads the title's own bytes. |
| `VICTORY_CARD_UA` | 0 / 1 / check | off | Unordered-access buffers the title never reads back are given memory in a pool of the layer's in card memory the processor maps, so nothing is refreshed, watched or landed for them. A further value adds a check. |
| `VICTORY_CARD_UA_HEAP` | 1 / check | off | Buffers of the write-combined heap that have unordered access are placed in the own heap's pool; needs VICTORY_OWN_HEAP=1, else it stays off. check (diagnostics builds) keeps the old path and counts. |
| `VICTORY_CARD_ONLY` | 0 / auto / a list of address+length | off | Title buffers whose card copy becomes the only current one: auto picks them by watching frames, a list names them. Their title memory is made inaccessible and a first touch brings the card's bytes back. |
| `VICTORY_LAND_READ_ONLY` | 1 / check | off | 1: what shaders write into title buffers that no title code is known to read is not fetched or landed in title memory. check: everything lands, and title code touching such places first in a frame is counted. |
| `VICTORY_OWN_RESOURCES` | 1 / census | off | Tracks the title's loaded and streamed resources from the moments its code names; copies and textures lying wholly in final units are taken once per generation with no refresh or watch. census only counts. |
| `VICTORY_PORT_CLASSES` | 1 / look | off | Classes every title buffer by what it is for where the title makes it, and acts on the class; look keeps the table and reports what it would do without acting. |
| `VICTORY_OWN_TEXTURES` | 1 / check | off | Brings title textures up to date only when the runtime or the title announces that their bytes changed, with no watch, guard or hash; check keeps a sample of them on the old path. |
| `VICTORY_MEMORY_ANNOUNCED` | 1 / check | off | Memory of the layer's whose writers announce their writes is not write-watched and queries about it are answered from the announcements; check keeps it watched and compares both answers. |
| `VICTORY_UPLOAD_OWN` | 1 / check | off | Upload arenas become plain upload memory that the processor writes and the card reads in place, with nothing watched or refreshed; check keeps them in place but watched. |

**Work C: command lists**

| Flag | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_THIN` | 1 | off (on in the play launcher unless -Safe) | Records title lists into a stream that layer threads translate into host lists. |
| `VICTORY_HOST_LISTS` | a selection: all, kind=<n>, pass=<offset>, set=<name>, terms after ! left out, comma-separated | none | Records the chosen title lists straight onto host lists on the title's own threads, instead of into the stream that layer threads translate. |
| `VICTORY_HOST_LISTS_ORACLE` | a number n (0: off) | off | Records every n-th host list both ways and compares the host calls the two forms make. Needs a diagnostics build. |
| `VICTORY_LIST_CENSUS` | 1 | off | Keeps a census of the title's list calls by method, kind of list and pass. |

**Measuring a run**

| Flag | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_AB` | seconds,switch[,switch...] (switches joined by +) | off | Diagnostics: the named switches are turned on and off at presents every so many seconds, through every combination, and each phase's frame times are logged, so one run measures both sides. Named switches stop following their own variable. |
| `VICTORY_CAPTURE` | a folder | none | Diagnostics builds: presented frames are saved as half-size PNG files in the folder (every frame whose number is a power of two, plus those other capture switches ask for). |
| `VICTORY_TIMELINE` | a file path, or <from s>[+<from s>..],<frames>,<file> | off | Records a timeline of a few frames across all threads (spans, waits and wake-ups, long kernel calls, card work) and writes a Chrome trace and a text summary of what each present waited on. |
| `VICTORY_GPU_TIMING` | 1 (diagnostics builds) | off | Each list of a submission runs and is timed on its own and slow ones are logged with their commands; also turns VICTORY_LATE_WAIT off. |
| `VICTORY_STREAM_LAG` | 0 / 1 / 2 | 0 (off) | Logs once a second what the title's DirectStorage requests met (times, outstanding requests, worker steps, reads); 2 adds a census of the machine's processes. |
| `VICTORY_SAVE_AT_CLOSE` | 1 | off | When the bench harness closes the title's window, first saves the pipeline library, the early list and the book, so a bench run serves as its own warm. |

The notes of newer work can name flags that are not in this tree yet; a flag exists here only if the reference lists it.

## Dictionary

The words this page, the port plan and the notes use, in plain terms.

**The machines**

- **Title.** The game, as the program that runs. "Title code" is the game's own code, as opposed to this project's.
- **Layer.** This project: the code between the title and Windows. It answers the calls the title makes to the console's system and graphics interface.
- **Host.** The PC the title runs on. A "host" thing is the PC's native form of it: a host command list, a host descriptor, a host texture.
- **Card.** The graphics card (GPU) and its own memory (VRAM).
- **Unified memory (shared memory).** On the console the processor and the graphics chip use the same memory. The title writes a texture or a buffer into ordinary memory and the graphics chip sees it at once; nothing is ever sent anywhere. A PC has two memories, system RAM and the card's, so the layer has to fake the shared one. Most of the stages above are parts of that fake.

**Memory (work B)**

- **Page.** Memory is handled in pieces of 4 KB called pages. Protection and tracking work per page.
- **Write watch.** A Windows service that keeps a list of the pages a program has written since it was last asked. The layer uses it to find out what the title changed, because the title never says.
- **Asking (write-watch query).** One question to the write watch: "which pages in this range were written?" Each is a call into Windows.
- **Guard (guarded page).** A lock the layer puts on a title page, by marking it read-only or no-access, so that it is told the moment the title touches it.
- **Guard fault.** What happens when the title touches a guarded page: the processor stops the title's thread, the layer notes the change, lifts the guard and lets the thread go on. This takes thousands of times longer than the write itself.
- **Refresh.** Copying a range of title memory to its copy on the card again, because it changed or might have.
- **Landing (read-back, copy-back).** The opposite direction: bytes the card wrote, such as a compute shader's output, are copied back into title memory. It is needed only where title code reads them.
- **Owned memory.** Memory taken out of the fake: it lives on the card, or the layer is told of every write to it, so it needs no watch, no guard and no refresh.
- **Card-only.** A buffer or texture that only shaders read and write. It can stay on the card with no copy in title memory.
- **Announce.** The layer learns of a write from a call the title already makes (an unlock, a write-back, a "done" mark) instead of finding it by watch or guard.

**Descriptors (work A)**

- **View (descriptor).** A small record that tells a shader how to see a resource: which texture or buffer, which format, which part of it.
- **Descriptor table.** A row of views that a draw binds in one go. The title writes its tables straight into memory in the console's layout; the PC needs them in its own layout.
- **Made or converted.** Building the PC's version of a view or a table from the console's bytes. The cost of work A is doing this at every draw.
- **Fill.** The title's own loops that write views into a table. "At the fill" means the layer does its part once, when the title fills the table, and not again at each draw that uses it.
- **Fallen back.** A table that could not be taken at the fill and was made at the draw after all, the old way.
- **Place.** The slot in the layer's own store where the host version of one view lives. A view with a place does not have to be made again.
- **Root view.** A view bound directly, outside any table.

**Command lists (work C)**

- **Command list.** The batch of instructions for part of a frame: use this shader, bind these tables, draw these triangles. A frame of this title is about 216 lists, recorded on several threads.
- **Submission.** The moment the title hands finished lists to the card, in order.
- **Stream.** The old way: when the title records a command, the layer only writes it down in a format of its own.
- **Second pass.** Threads of the layer walk the stream again and turn every command into a real host command. Each list is so produced twice.
- **Host list.** A list recorded straight into the PC's graphics system at the moment the title makes each call, on the title's own thread. It is submitted as it is; no second pass exists for it.
- **Pass.** One kind of work in the frame, such as shadows, the depth pre-pass or lighting. Passes are moved to host lists one kind at a time.
- **Oracle.** A checker that records a list both ways and compares the two.

**How the work is done and judged**

- **Stage.** A whole piece of work the console's design forces on the layer and a PC renderer does not have. The unit of work here is a stage removed, not made faster.
- **Form.** One way of removing one cause inside a stage, for example "video textures are announced by the title's own write-back call".
- **Switch.** An environment variable named `VICTORY_...` that turns a form on. Stage switches are off by default.
- **Check mode.** A form run beside the old path with every disagreement counted. A form goes from `check` to `1` only after a whole film with no disagreement.
- **Census.** A run that changes nothing and only counts who does what, to decide a rule.
- **Hook, title patch.** A small change to the title's code made in memory when it is loaded, so that the title calls the layer at a chosen point. The bytes are checked first and nothing on disk is changed. Patches fit one build of the title.
- **Pipeline, pipeline library.** A pipeline is a compiled set of shaders with its drawing state. Making one takes long, so they are kept in a library on disk. A run counts only if every pipeline was in the library before it started.
- **Film.** The title's opening cutscene, used as a fixed test piece. A "stretch" is a fixed span of it over which frame time is compared.
- **The world.** The first frame of real 3D content after loading.
- **Device kept or lost.** Whether the graphics device survived the run. A lost device means the driver gave up, and the run does not count.
- **Picture intact (whole).** The frames the layer captured show the film's content in the right order, compared with an earlier good run.
- **Counter.** The layer counts what each stage still does. A stage is finished when its counters read zero over a whole film.
- **Frame time.** Milliseconds from one frame to the next. 33.3 ms is 30 frames a second.

## Explore the project

- [`crates/victory-gpu/`](crates/victory-gpu/) — Direct3D 12 backend and most of the graphics work.
- [`re_notes/`](re_notes/) — research and measurements, including [combined builds](re_notes/combined.md).
- [`tools/bench/`](tools/bench/) — benchmark harness and run configurations.
- [`docs/architecture.md`](docs/architecture.md) — components and how they fit together.
- [`docs/port-plan-2026-11-29.md`](docs/port-plan-2026-11-29.md) — detailed original plan, results, build instructions and credits.
- [`docs/switches.md`](docs/switches.md) — every `VICTORY_...` flag: values, default and what it does.
- [`docs/commit-map.txt`](docs/commit-map.txt) — maps commit IDs in older notes to this repository's rebuilt history.

Keep game files and derived data outside this repository; see the [asset policy](docs/asset-policy.md) for the precise rules and its documented BCPack table exception.

## Credits and license

Built on [VIctory](https://github.com/Marvisak/VIctory), [DexNom/VIctory](https://github.com/DexNom/VIctory), and work carried by [VIctory-7900XTX](https://github.com/avatarmanz/VIctory-7900XTX). This fork's changes were made with [Claude Code](https://claude.com/claude-code). The project is GPL-3.0-or-later; see [LICENSE](LICENSE) and the asset policy for the exception.
