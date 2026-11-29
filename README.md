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

Today, a frame goes through extra steps: commands are recorded, read again and converted; memory changes are tracked and copied; then the GPU runs the work. The project aims to remove these stages one by one.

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
