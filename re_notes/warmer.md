# The warm step (`victory warm`): review, refactoring, switches

Branch `fast/warmer` from `fast/combined` `d0484f74c`, 2026-11-28. **Nothing here has been
compiled or run**: the machine was paused for every compiler and every `victory.exe` while this
was written. Figures are marked: *read* (in code, file and line of `d0484f74c`), *measured*
(in a named file, by someone else), *derived* (from what), *assumed*.

## 1. What a warm step does today (defaults, `--used --jobs 4`, N pipelines to make)

The step (parent process, `warm.rs` `step`):

1. Opens the shader cache, makes a D3D12 device (the fingerprint asks the host for its driver
   version, `known.rs:328`), reads the whole of `known-pipelines.bin` for the keys, and the four
   lists. Under `VICTORY_TITLE_ROOTS` it also adds the other layout's keys to
   `early-pipelines.txt` and rewrites that file.
2. Phase "make": `ceil(N/40)` processes, `--jobs` at a time, each at idle priority. A process
   makes its 40 pipelines one after another on one thread and prints `at n` before and
   `made n ms there` after each. The step appends `fingerprint key` to `warm-done.txt` as each
   `made` line arrives. A process that ends badly or is silent for 180 s costs the pipeline after
   its last `made` line, which goes to `warm-bad.txt`; the rest of its 40 go to a new process.
3. Phase "library": `ceil(N/500)` processes one after another, each on one thread: opens the
   library's file, runs every pipeline through it (loaded if there, else compiled again and
   stored), then serialises the whole library into a new file and renames it over the old one.
   Only after a process ended well are its keys appended to `warm-library.txt`.

What is waited for, and by whom:

| who | waits for |
|---|---|
| a job thread of the step | its process's next line (a blocking read of the pipe) |
| a watchdog thread per process | 500 ms at a time; ends the process after 180 s without a line |
| each making process, at its end | the driver's commit event, up to 60 s (`background.rs:302`), in silence |
| the step's main thread (library phase) | one library process at a time |
| the launcher | the step's lines |

By construction, for N = 3,300 (*derived* from the code; file sizes *measured* with `ls` in the
installed `cache\pipelines` on 2026-11-28: `known-pipelines.bin` 50.3 MB, `known-shaders.bin`
198.8 MB, `host-pipelines.bin` 293.1 MB for 3,255 pipelines on top of 22 MB):

| what | count |
|---|---|
| processes started | 1 + 83 + 7 = 91, each of the 90 children with a D3D12 device of its own |
| compiles asked of the driver | 2 x N = 6,600: once in a making process, once more in a library process |
| translations fetched | every shader of every pipeline, in both phases |
| the book read | 90 times: all of `known-pipelines.bin` and a header walk over all of `known-shaders.bin`, about 249 MB a process, about 22 GB through the file cache |
| driver commit waits | 83, each up to 60 s |
| library opens / saves | 7 / 7 |
| bytes of library written | about 1.15 GB from an empty library (saves at 500, 1,000 ... 3,300 pipelines of about 83 KB each), plus the size of what the library held before, 7 times |
| `early-pipelines.txt`, `slow-pipelines.txt` rewritten | 7 times each (every library save, `library.rs:741`) |

Measured before (*measured*, `plan.md`, the entry on the installed cache's warm of 2026-11-28
01:01-01:23): 3,255 made in 770 s with 4 processes, then **3,255 in the library in 1,289 s**.
The serial second phase is 63 % of the step: 396 ms a pipeline on one thread. The writes above
cannot account for it on an NVMe (*assumed*: seconds), so the second compile is not cheap even
with the driver's cache filled; the timing lines of section 4 are there to show it.

## 2. What the fingerprint covers (*read*: `known.rs:328-335`, `shader_cache.rs:86-185`)

`fingerprint = BLAKE3(translation key, driver version)[..16]`. The translation key holds: the
translator's version number (`TRANSLATOR_VERSION`; its sources only with
`VICTORY_SHADER_KEY=source`), the cache entries' format, the loop limit, the group barriers'
mode, the values of thirteen `VICTORY_*` translation switches, the clean-up passes, the on-only
switches (`VICTORY_PORT_CBV`, in-slot constants, `VICTORY_TABLE_SLOT_WORDS`,
`VICTORY_ROOT_CONSTANTS`, `VICTORY_TITLE_ROOTS` with its two variants), and five host settings
(widest wave, view heap limit, raw twins, RDNA bits, split group base). The driver version is
`CheckInterfaceSupport(IDXGIDevice)`.

**The executable is not in it.** A new build with the same translator version, the same
switches and the same driver has the same fingerprint. So "a new binary planned 3,268 of 3,268"
is not explained by the fingerprint being too wide. What does give "N of N to make", by the
code: `--again` (the plan counts everything whatever the lists say, `warm.rs:103`); a cache
folder without `warm-done.txt`; a translation switch set in one invocation and not the other;
a bumped translator version; a changed driver. The plan's own first line tells which: with
`--again` it still says "3268 made before", with a changed fingerprint "0 made before (NEW)".
The installed `warm-done.txt` holds three fingerprints from three days (*measured*: 2,642 /
3,195 / 3,255 lines), so it does change, but with translation switches and the driver.

It is **too narrow**, not too wide. A pipeline's name in the library is a hash of its root
signature blob, its translated code and its state description (`library.rs:593`); the
fingerprint is a stand-in for "did any name change". It misses:

- the code of `victory-gpu` that builds root signatures and state descriptions, and its
  switches that are not translation switches (a root layout change renames every pipeline);
- the shader cache's content: an entry an earlier build of the same translator version made is
  served as it is, and `victory shaders` translates such entries again; if they come out
  different the names change under an unchanged key (the launcher runs exactly that order:
  shader step, then the pipeline step's plan);
- `VICTORY_SHADER_LOOP_LIMITS` (keyed per shader, not in the build key);
- the adapter and card setup: D3D12 refuses a library of another adapter;
- the library's file itself: the lists say "in the library" of a file they are not tied to.

No narrower fingerprint can be proven safe, because every input that could be dropped (only the
entry format qualifies) gains nothing, and the misses above are all on the unsafe side. What is
provable is the thing itself: `VICTORY_WARM_VERIFY=1` (section 4).

## 3. The refactoring (behaviour unchanged with no `VICTORY_WARM_*` variable set)

| file | holds |
|---|---|
| `apps/victory/src/warm.rs` | the step (files, phases, lines printed) and what a process does |
| `warm/plan.rs` | what is to make, as pure functions over the lists' text; the two lines the launcher reads |
| `warm/batches.rs` | the processes: started, listened to, replaced; a process's lines parsed in one place |
| `warm/tuning.rs` | the former constants and every switch, read from the environment by a pure function |
| `warm/timing.rs`, `warm/memory.rs` | timing lines; the gate by memory |
| `crates/victory-gpu` `pipeline/library.rs` | counters of the library's work, load-only mode, parts |
| `pipeline/known.rs` | the same, exported to the application |

The constants are now `VICTORY_WARM_AT_ONCE` (40), `VICTORY_WARM_LONGEST_S` (180),
`VICTORY_WARM_LIBRARY_AT_ONCE` (500; 0: one process, one save), `VICTORY_WARM_COMMIT_S` (60;
0: not asked). A process gets at most 4,000 numbers (the command line's length).

Changes a plain step does see, none of them in what is made or stored: `library::pipeline`
counts its work and notes on its thread what it did (atomics and a thread-local); its `load`
argument is `Fn` instead of `FnOnce`; the store is a function of its own.

## 4. The switches (each off unless set)

| switch | what | can it alter what a loaded pipeline is |
|---|---|---|
| `VICTORY_WARM_TIMING=1` | a `warm-timing` line per phase (`timing.rs` names the words); each process makes its device before its first pipeline so that it has a time of its own | no |
| `VICTORY_WARM_VERIFY=1` | the plan comes from loading every pipeline of the step from the library's file in load-only processes; the lists are not read | no (loads only; nothing stored) |
| `VICTORY_WARM_ONCE=1` | making processes serialise what they compiled as parts (`warm-parts\`); the library process loads from the parts and stores, instead of compiling again | **yes**: the stored bytes come from the making process, not the library process (see below) |
| `VICTORY_WARM_LIBRARY_AT_ONCE=0` | one library process, one open, one save | the order and process the pipelines are compiled in changes (one process instead of seven) |
| `VICTORY_WARM_JOBS_BY_MEMORY=1` | a making process starts only while the commit headroom holds `VICTORY_WARM_WORKER_MB` (3500, *assumed*) above `VICTORY_WARM_RESERVE_MB` (2048); `--jobs` is the most | no |
| `VICTORY_WARM_LOCK=1` | one step per cache folder (`warm.lock`); implied by `ONCE` | no |

**Is a pipeline loaded from a part the same object as one made in the library process?** Not
provably. The library stores the driver's own bytes for a pipeline. Today those bytes are made
in the library process (which has made up to 499 other pipelines and their root signatures
before); with parts they are made in a making process (up to 39 before). The note in
`library.rs` `with_static_samplers` says NVIDIA's bytes hold places in a per-process table of
static samplers; if that holds on this card, **both** ways store places that mean something
only in the process that made them, and they are different places. So `ONCE` can change the
picture for pipelines with static samplers exactly as a re-warm in another order can, and needs
its own picture check. It does not add the hazard and does not remove it.

**Written once or appended?** Appending is not possible: the library's file is the host's own
format, written whole by `Serialize`. Once is `VICTORY_WARM_LIBRARY_AT_ONCE=0`.

**How `VERIFY` is safe.** A load that succeeds is the call a run makes, with this build's
description, this driver, this adapter and this file; the host refuses a name whose stored
description differs. "Nothing to make" then means every pipeline of the early list loaded just
now. A pipeline is taken for missing unless it plainly loaded: one with no answer, one the
process ended on, one with a form loaded and a form missing. Known cost: pipelines the driver
refuses to compile (seven in the installed cache, *measured* in `plan.md`) are planned and
tried again by every verified step. It does not cover: the run's environment differing from
the step's, pipelines the early list has not seen, pipelines never kept
(`VICTORY_LIBRARY_STATIC_SAMPLERS=0`).

## 5. Not compiled, not run

Nothing. First, through `tools/bench/cargo_slot.py` once the pause is lifted:

1. `check -p victory-gpu` then `check -p victory` (both with and without
   `--features diagnostics`).
2. `test -p victory warm::` (the pure parts and the process tests; they start `cmd.exe` and
   `ping.exe` only) and `test -p victory the_steps_lines_are_read`.
3. `test -p victory-gpu library::` (three new tests; `a_pipeline_goes_from_a_part_into_the_library`
   needs the card and `dxc.exe`, and is the first evidence for `ONCE`).

Places where the first compile is most likely to object: `warm.rs` `step` (closure captures
and the `&dyn Gate` choice), `batches.rs` `run_batches` (what the scoped threads borrow),
`library.rs` `pipeline` (`load` used twice).

## 6. Concerns about the existing code

Lines are those of `d0484f74c`. None of these is changed by default; where a switch of section 4
answers one, it says so.

1. **The lists stand in for the library's file and are not tied to it** (`warm.rs:66-69`,
   `189-194`). A library a run found rejected and started again empty (`library.rs:549-589`, it
   happened on 2026-11-28 00:29, `plan.md`), one deleted, one copied without its lists or lists
   copied without it: the plan says 0 to make and the run compiles everything. Sure.
   `VICTORY_WARM_VERIFY=1` answers it.
2. **`--again` does not make again what the library holds.** The library process loads first
   (`library.rs:619-643`) and stores only what did not load. Only a deleted
   `host-pipelines.bin` gives a library "warmed from empty". And nothing ever leaves the
   library: every change of names adds a full set beside the old one (580 MB before the
   restart, *measured* in `plan.md`). Sure of the code; what `--again` was believed to do in
   the night's banding runs I cannot know.
3. **The fingerprint is too narrow** (section 2). Sure of what it covers; which of the misses
   has bitten is not known.
4. **A pipeline that got no host pipeline is listed as made and as stored for good**
   (`warm.rs:149`, `189-194`; `known.rs:399-402` reports any failure as "none"). A failure from
   memory running out in a making process is then never tried again under that fingerprint.
   Likelihood on a PC at its commit limit: real; not seen (the same seven every time).
5. **A failed store is silent** (`library.rs:667`): the pipeline is listed as in the library.
6. **`warm-bad.txt` has no fingerprint and no way back** (`warm.rs:70-71`, `153`, `197`): one
   that ended its process once is never tried again by any build. And what ends a process is
   not always the pipeline: memory, a kill, or 180 s of silence at **idle priority**
   (`warm.rs:316`) on a machine where two compilers run. In the library phase the pipeline
   after the last line is blamed whatever ended the process (`warm.rs:250`). The installed
   `warm-bad.txt` is empty (*measured*), so not seen there.
7. **Two writers of one library.** Two steps, or a step and a title run, on one cache each load
   the file, add their own and rename over it (`library.rs:677-764`): the later save drops the
   other's pipelines while the lists keep them. `VICTORY_WARM_LOCK=1` stops two steps; nothing
   stops a run.
8. **Each pipeline is compiled twice and the second time is not cheap** (section 1, 1,289 s
   against 770 s). `VICTORY_WARM_ONCE=1`.
9. **Making processes store every pipeline in a library in memory that is never saved**
   (`library.rs:531-545` opens an empty one without a folder): a refused load, a store and a
   copy of each pipeline's bytes per pipeline, for nothing. Part of the 1 to 3.5 GB a process
   reaches? Not measured.
10. **Every process reads the whole book** (`known.rs:367-377`): about 249 MB, 90 times.
11. **Each making process waits up to 60 s for the driver's commit** (`warm.rs:408`), 83
    times, in silence. Whether the event comes early is not in any log I read;
    `commit_ms` in the timing line says.
12. **A save has 180 s** before the step takes the library process for hung (`warm.rs:345`
    counts silence, and a save prints nothing): a library of several GB on a busy disk would be
    ended in its save, every time.
13. **Every library save rewrites `early-pipelines.txt` and `slow-pipelines.txt`**
    (`library.rs:741-744`) from what that process read at its start, the early list in no
    order; the step itself rewrites the early list under `VICTORY_TITLE_ROOTS`
    (`warm.rs:89-96`, not atomically). The step changes the list that decides what it makes.
14. **The plan needs a D3D12 device** (`known.rs:331`), so the launcher makes one before every
    start of the title just to ask.
15. **Saves are not flushed** (`library.rs:771-793`: mapped write, rename). Safe against a
    process dying; after a power cut the renamed file can hold empty pages.
16. Small: the watchdog is joined by sleeping (`warm.rs:343-350`), up to 0.5 s a process;
    `--limit` cuts the two phases' lists separately (`warm.rs:107`); the default of 8 processes
    on this PC is more than its memory holds (`play_launcher.rs:208-216` says so and passes 2).
17. **Static samplers are loaded from the library by default here** (`library.rs:316-324`),
    against the note above it that says such pipelines may sample through another process's
    samplers. Not mine to change; named because the banding question and `ONCE` both turn on it.
