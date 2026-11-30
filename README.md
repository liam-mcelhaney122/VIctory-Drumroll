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

For the ahead-of-time shader and pipeline preparation commands, run conditions, and the switches used in measurements, see [how to run it](docs/port-plan-2026-11-29.md#how-to-run-it). Stage switches are off by default, so a plain launch does not reproduce benchmark configurations.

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
- [`docs/commit-map.txt`](docs/commit-map.txt) — maps commit IDs in older notes to this repository's rebuilt history.

Keep game files and derived data outside this repository; see the [asset policy](docs/asset-policy.md) for the precise rules and its documented BCPack table exception.

## Credits and license

Built on [VIctory](https://github.com/Marvisak/VIctory), [DexNom/VIctory](https://github.com/DexNom/VIctory), and work carried by [VIctory-7900XTX](https://github.com/avatarmanz/VIctory-7900XTX). This fork's changes were made with [Claude Code](https://claude.com/claude-code). The project is GPL-3.0-or-later; see [LICENSE](LICENSE) and the asset policy for the exception.
