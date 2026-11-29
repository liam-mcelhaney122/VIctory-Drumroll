# VIctory-Drumroll

A fork of [VIctory](https://github.com/DexNom/VIctory), a compatibility layer that
runs an Xbox Series title natively on Windows from files the user supplies.

This fork has one aim: **turn the layer from an emulator into a PC port by removing
whole console-only stages of the frame**, instead of shortening them by a few
milliseconds each. This page is the plan, what is built, and what was measured.

**This repository contains no game files, code or assets.** You need your own copy
of the game. It is not affiliated with or endorsed by the game's developer or
publisher.

Everything below was measured on one machine: Windows 11, AMD Ryzen 5 5600X (six
cores), GeForce RTX 3080 Ti, the Series S profile at 1920x1080, ray tracing off, in
the title's opening film, which is used as a fixed test piece. Figures are marked
as measured, derived or assumed; nothing here is a promise.

## Where it stands (2026-11-29)

**The goal is not met.** None of the three conditions below reads zero over a whole
film yet. `main` is the tree of the latest build that ran the whole film with the
picture whole (run 10 of the combined builds).

Frame time over three stretches of the film, as measured, in milliseconds a frame
(frames a second in brackets):

| Run | 21 to 113 s | 113 to 155 s | 178 s to the close |
|---|---|---|---|
| 6a | 48.8 (20.5) | 43.9 (22.8) | 34.2 (29.2) |
| 7c | 51.3 (19.5) | 49.4 (20.2) | 34.7 (28.8) |
| 10a, the tree on `main` | 60.9 (16.4) | 58.1 (17.2) | 36.0 (27.8) |

Runs sit on two levels that the build does not explain. In the slower runs the card
itself needs longer for the same frame (32 to 36 ms against 25 ms at one film
second), and a run's level follows its place in the machine session: the first runs
of a session are fast, later ones slow. The switch set, the driver, the pipeline
library, the memory pools and the resolution were ruled out. The card's clocks,
temperature and power were not logged in those runs, so the cause is open; later
runs log them once a second.

No build after 6a and 7c is faster. The stages below are judged by their counters
reaching zero, and the frame time is reported as it comes out.

## The goal

One whole-film run of a single build, with every pipeline in the library beforehand
and the picture whole, must show all of these in its log:

- **(A)** no descriptor table is made or converted for a draw;
- **(B)** the write watch is never asked, no title page is guarded for the layer,
  and nothing is copied back from the card that the title's code does not read;
- **(C)** the title's submitted command lists are host lists, with no second pass
  on list threads.

The frame time of that run is then reported as measured. Thirty frames a second is
not promised.

## Why stages and not optimisations

Measured on an earlier combined build (run 4): the frame is one serial path of
41.7 ms made of many links, none of them large. The card running takes 11.1 ms,
binding descriptors per draw 6.5 ms, recording 2.4 ms, threads woken and not yet
running 2.3 ms, one long list call 2.0 ms, the submitting thread's list steps
1.9 ms, landing what the card wrote 1.4 ms, and about 14 ms go to smaller items.

The links exist because the title's frame passes through stages a PC renderer does
not have:

1. The title records its command lists into a stream of ours.
2. Four list threads of ours read that stream again and convert it: 144.5 ms of
   thread time a frame, 86 ms of it binding descriptors.
3. One submitting thread prepares every submission: it mirrors the console's
   unified memory by refreshing copies, waiting for work in flight and asking the
   write watch what changed.
4. The card runs.
5. A relay lands what the card wrote back into title memory, and only then is the
   title's fence set.

Shortening one link by a switch gives its few milliseconds at best and often
nothing, because the machine is nearly full (about 470 ms of thread time a frame on
12 logical processors) and another link takes its place. A port does not shorten
these stages; it does not have them. So the unit of work is a stage removed whole,
judged by the stage being gone from a whole film's log.

## The stages

### A. Descriptors made once

**What is rewritten.** Views are converted to host descriptors where the title
creates or writes them, not at the draw. A descriptor table is known by identity
from the title's side, through hooks at its table filler and fill calls. Whether a
resource is readable is kept per resource across lists.

**What goes away.** The per-draw bind (86 ms of list-thread time a frame), the
hashing of every fresh table, and the per-list readiness work.

**Built so far, each behind a switch with a check mode.**

- `VICTORY_VIEW_PLACES`: a view has a place of its own from the moment the title
  writes it.
- `VICTORY_TABLES_AT_FILL`, `VICTORY_TABLES_REST`: a table is made where the title
  fills it, and kept.
- `VICTORY_TABLE_MOVES`, `VICTORY_OUTSIDE_REUSE`, `VICTORY_ROOT_VIEWS`: later
  work, merged in build 13, which is not on `main` (see below).

**Measured.** Tables taken at the fill: 4,352 a frame in run 11ar, against 1,286 in
run 10a. About 55 % of table binds no longer make or convert a table (derived:
about 6,600 of about 11,900 a frame). The title's root shader-resource and
unordered-access views are still made as one-view tables, 1,520 a frame, and about
84 % of those binds make a new view. The fill itself costs 19.6 ms a frame on title
threads, of which only 2.5 to 4.5 ms are located.

**Open.** The end of the root views: either a store that makes each description
once, which only helps where descriptions repeat, or a plain host root descriptor
with a length passed to the shader, which would change 749 of 3,545 translated
shaders (727 mesh, 16 vertex, 6 compute). A census column in build 13 decides
between them. The rest of the fill's cost is not located.

### B. Memory owned, tracking off

**What is rewritten.** Every region the card reads becomes memory this layer owns
on the card, or an upload that the title's own write announces. The decision is
made per resource where it is created, not per memory region. Read-backs stay only
where the title's code really reads.

**What goes away.** Refreshes, waits for work in flight, the write watch (615 MB
walked a frame at the start), guard pages and their faults, the landing of bytes
nobody reads, and with them the submitting thread's preparation.

**Built so far.**

- `VICTORY_OWN_BUFFER`: the title's 174 MB graphics buffer is one buffer on the
  card that the title writes directly.
- `VICTORY_OWN_HEAP`: buffers that only the title's processor writes live in a pool
  of card memory the processor maps.
- `VICTORY_CARD_UA`, `VICTORY_CARD_UA_HEAP`: buffers that shaders write are made on
  the card by the way the title made them, from a census of earlier runs.
- `VICTORY_CARD_ONLY=auto`, `VICTORY_LAND_READ_ONLY`: copies only shaders write stay
  on the card, and what no title code reads is not landed.
- `VICTORY_OWN_RESOURCES`, `VICTORY_PORT_CLASSES`: loaded resources are taken once
  by the title's own moments and not watched afterwards.

**Measured.** Askings of the write watch fell from 152 to 79.8 a frame (run 9r).
Pages guarded for the layer did not fall: 79.6 a frame. Heap buffers that no
processor code touches still cause about 60 refreshes a frame, nearly all empty.
Run 12a showed a limit: moving 183 MB of card-only buffers into processor-mapped
card memory cost the card about 30 ms a frame, so only buffers the title's
processor really touches go there now.

**Open.** A form that never asks, guards or refreshes the untouched buffers (built,
in check mode only, in build 13). The tiled heap, where only one class has a rule.
Card-only's own guard still counts against (B), so the last step needs a form that
trusts clean films. Then the proof run.

### C. Host lists where the title records

**What is rewritten.** The command-list methods issue host calls on a host list on
the title's own recording threads. Resource states are kept per list and pending
transitions are resolved at submission, as a PC renderer does. A submitted list is
a host list.

**What goes away.** The second pass over every list: the four list threads and
their part of the serial path (about 11 ms), the stream itself, and the hand-over
to the submitting thread.

**Built so far.** `VICTORY_HOST_LISTS=pass=<address>` turns chosen passes into host
lists; `VICTORY_HOST_LISTS_ORACLE` compares them with the old path.

**Measured.** 21.3 of 215.1 lists a frame were host lists in run 10a, with two
passes chosen (the shadow cascades and the depth pre-pass). Those runs named passes
by an address the title reuses, so the figure is a mixture; the naming is fixed in
build 13.

**Open.** Every other pass, then deleting the stream. This stage needs A and B to be
thin first: an earlier form that converted on every call cost 160 to 190 ms a
frame.

### D. The card's own time

The card's time for one steady frame is measured again by replaying a recorded
frame. Then the costliest compute passes are written for this card instead of
translated one for one, programs written for 64 lanes are compiled for 32, and the
shader-read buffers that still sit in shared memory move onto the card. Without
this the card is the floor of the frame whatever A to C remove. Not started.

### E. Streaming as a PC title ships it

Data is conditioned once at install into a store laid out in reading order, read in
large sequential commands and never filled during play. This removes the missing
and late content at scene cuts. Only a stop-gap exists (merged reads, see
`re_notes/mergedreads.md`). Not started as a build.

### F. The title's own frame on this processor

The title's fence is signalled instead of polled, and its worker pool and thread
priorities are set for six cores; its affinity masks name processors this PC does
not have. Small until A to C have freed the processors. Not started.

### After the stages

A pass-level renderer was decided on earlier as the far end. Stages A to C are what
it needs anyway (descriptors that exist, memory this layer owns, host lists), and
they keep the engine's own passes, so it is not started before A to C are measured
together.

## Build 13

Build 13 merges the work that followed run 10: table moves, the root-view store,
the heap rule that takes only touched buffers, the form for untouched buffers, the
tiled heap's first class and the corrected host-list naming. Its tests pass except
for known timing-dependent ones. Its first title run on 2026-11-29 did not reach
the world, so it is not on `main`.

## How runs are judged

- Every pipeline is in the library before a run that is timed or judged. A run in
  which pipelines were still being made is neither a time nor a picture result.
- One film run answers one question. Changes are merged and tested together, and a
  bisect is done only on a regression.
- The picture is judged from frames the layer captures itself, by content and
  order, not by the second of the film.
- A stage is judged by its counters being gone over a whole film, not by a switch
  alternated inside one run.
- No work goes into a few milliseconds inside a stage that A to C remove.

## What is known to be wrong

- The sun's disc and its glare on water are black.
- The colour grade of the beach scene differs between identical runs.
- A median of about 145 to 174 draws a frame are dropped because no host pipeline
  exists for them.
- One test of the write watch can spin for ever
  (`watch::tests::what_the_title_puts_in_beside_a_guard_is_told`), and whether the
  same retry can spin in the title is not known.

## Where things are

- `crates/victory-gpu`: the Direct3D 12 back end, where almost all of this work is.
- `re_notes/`: one file of notes for every piece of work, with what was read in the
  title, what was measured and what stayed open. `re_notes/combined.md` holds the
  combined builds and their runs.
- `tools/bench/`: the unattended harness. `tools/bench/combined/` holds the switch
  set of every combined run as `combined<run>-env.txt`.
- `docs/`: architecture, findings of the earlier work, the replay tool.
- `docs/README-7900XTX.md`: the README this tree carried before, with the older
  switches and the list of what differs from upstream.

Every `VICTORY_...` switch is described in a comment where it is read. The stage
switches are off by default.

## How to run it

You need Windows 10 or 11 x64, a processor with AVX2, a Direct3D 12 card with
shader model 6.6 and mesh shaders, Rust (the toolchain is pinned), the MSVC build
tools, and your own dump of the title.

```powershell
git clone https://github.com/liam-mcelhaney122/VIctory-Drumroll
cd VIctory-Drumroll
copy victory.example.toml victory.toml      # then set your paths, outside this folder
cargo build --locked --profile diag -p victory --features diagnostics
scripts\play.ps1 -Exe <path of your copy's executable>
```

Before the first run, ahead of time (both can be stopped and go on later):

```powershell
target\diag\victory.exe shaders <the shader archives>   # every shader translated
target\diag\victory.exe warm --used                     # pipelines earlier runs drew with
```

The frame times above need the switch set of their run; a plain start runs without
the stage switches.

## About the history

The working clone this was published from was shallow, and 13 of its oldest commits
have parents that upstream no longer serves. The history here was therefore rebuilt
with those 13 commits as roots. The files of every commit are unchanged, but the
ids of 1,616 of the 1,626 commits differ from the ids the notes cite.
[docs/commit-map.txt](docs/commit-map.txt) lists every commit as
`<id in the notes> <id here>`.

## Credits

This is a tree of other people's work with more on top. Commits taken from
elsewhere name the commit and its author.

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its
  contributors: the loader, the runtime services, the Direct3D 12 back end and the
  shader recompiler.
- **[DexNom/VIctory](https://github.com/DexNom/VIctory)**: the tree this fork
  follows.
- **[avatarmanz/VIctory-7900XTX](https://github.com/avatarmanz/VIctory-7900XTX)**:
  the fork whose README is kept as `docs/README-7900XTX.md`; its credits name the
  forks and people that tree carries work from.
- This fork's changes were made with [Claude Code](https://claude.com/claude-code).

## License

GPL-3.0-or-later, as VIctory. See [LICENSE](LICENSE); the one file that is not
covered is named in [docs/asset-policy.md](docs/asset-policy.md).
