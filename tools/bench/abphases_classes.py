"""One run's per-second figures with a switch on and with it off (`VICTORY_AB`).

    python abphases.py <run folder> <switch> [--from S] [--to S]

A run with `VICTORY_AB=<seconds>,<switch>[,..]` logs a line at the end of each phase naming the
switches that were on in it. Every line of the log whose time lies wholly inside a phase (it
ends at least its own length and a second and a half after the phase began: the frames of the
phase's first second belong to the change; some lines sum one second, some five) is taken for
the state `<switch>` had in that phase, and the
median of each figure is printed for both states, over the seconds since the run entered the
world (first frame line with 600 draws or more) between `--from` and `--to` (30 and 160 unless
given), and for the three fixed stretches (light 30-80, heavy 80-115, steady 115-160).

The scenes of two phases differ, so a figure that follows the scene (frame time, draws) is only
as good as the number of phases; the figures the switch acts on are the ones to read.
"""
import datetime
import pathlib
import re
import statistics
import sys

ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z\s+\w+ "
PHASE = re.compile(STAMP + r"victory_gpu::ab: A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, mean ([0-9.]+) ms, median ([0-9.]+), p90 ([0-9.]+), (\d+) draws a frame")
FRAME = re.compile(STAMP + r"victory_gpu::host: ([0-9.]+) fps, ([0-9.]+) ms/frame \(([0-9.]+) preparing: copies ([0-9.]+) ms ([0-9.]+) MB, textures ([0-9.]+) ms ([0-9.]+) MB.*?, (\d+) draws/frame")
BEHIND = re.compile(STAMP + r"victory_gpu::queue::behind: submissions prepared by a thread of ours, per frame.*?that thread worked ([0-9.]+) ms")
PREP = re.compile(
    STAMP
    + r"victory_gpu::host: preparing per frame, the submitting thread: ([0-9.]+) ms asking the write watch \(([0-9.]+) of them finding what to ask\), ([0-9.]+) putting the title's bytes"
    r".*?, ([0-9.]+) in the lists' steps \(refreshes ([0-9.]+) in ([0-9.]+) flushes of ([0-9.]+), ([0-9.]+) of them known to copy nothing.*?copies and fills ([0-9.]+),.*?, ([0-9.]+) for copies in the card's memory"
)
FRONT = re.compile(STAMP + r"victory_gpu::host: refreshes in front of a submission's steps per frame: ([0-9.]+) ms gathering them from the steps, ([0-9.]+) telling those that copy\s+nothing, ([0-9.]+) refreshing the rest")
ASKING = re.compile(STAMP + r"victory_gpu::host: asking about title memory per frame, all threads: ([0-9.]+) kernel askings over ([0-9.]+) MB \(([0-9.]+) ms, ([0-9.]+) pages of 4 KiB found\s+written")
COPIES = re.compile(STAMP + r"victory_gpu::copystat: copies per frame: .*?; (\d+) refreshes ([0-9.]+) MB.*?; (\d+) watches ([0-9.]+) ms, ([0-9.]+) MB checked.*?; (\d+) guard faults; textures ([0-9.]+) MB watched and changed, ([0-9.]+) MB hashed")
SEAL = re.compile(STAMP + r"victory_gpu::seal: sealed copies \(VICTORY_SEAL_COLD, \w+ now\): (\d+) copies of ([0-9.]+) MB are sealed; per frame: ([0-9.]+) refreshes answered by a seal")
CLASSES = re.compile(STAMP + r"victory_gpu::port_classes: buffer classes \(VICTORY_PORT_CLASSES, (\w+)\): (\d+) title buffer objects alive.*?per frame: ([0-9.]+)\s+refreshes answered by class, ([0-9.]+) first takings")
THIN = re.compile(STAMP + r"victory_gpu::list::thin: list calls translated by threads of ours per frame \(VICTORY_THIN\): (\d+) in ([0-9.]+) ms")
WINDOWS = (("light", 30, 80), ("heavy", 80, 115), ("steady", 115, 160))

FIGURES = [
    ("frame, ms", FRAME, 1),
    ("draws a frame", FRAME, 7),
    ("preparing: textures, ms", FRAME, 5),
    ("the submitting thread works, ms", BEHIND, 0),
    ("asking the write watch, ms", PREP, 0),
    ("of it finding what to ask, ms", PREP, 1),
    ("the lists' steps, ms", PREP, 3),
    ("refreshes, ms", PREP, 4),
    ("refreshes in the flushes", PREP, 6),
    ("of them known to copy nothing", PREP, 7),
    ("copies and fills, ms", PREP, 8),
    ("copies in the card's memory, ms", PREP, 9),
    ("gathering the refreshes, ms", FRONT, 0),
    ("telling those that copy nothing, ms", FRONT, 1),
    ("refreshing the rest, ms", FRONT, 2),
    ("kernel askings, all threads", ASKING, 0),
    ("MB in the askings, all threads", ASKING, 1),
    ("askings, ms, all threads", ASKING, 2),
    ("pages of 4 KiB found written", ASKING, 3),
    ("refresh steps (all, sealed ones too)", COPIES, 0),
    ("guard faults", COPIES, 5),
    ("MB of textures hashed", COPIES, 7),
    ("list calls translated, ms", THIN, 1),
    ("copies sealed", SEAL, 0),
    ("refreshes answered by a seal", SEAL, 2),
    ("refreshes answered by class", CLASSES, 2),
    ("first takings", CLASSES, 3),
]
# The lines that sum five seconds (the others one): they count for a phase only if all five lie in it.
SPANS = {id(FRAME): 5.0, id(COPIES): 5.0, id(SEAL): 5.0, id(CLASSES): 5.0}


def at(text):
    return datetime.datetime.fromisoformat(text[:26])


def main():
    args = sys.argv[1:]
    lo, hi = 30.0, 160.0
    for flag in ("--from", "--to"):
        if flag in args:
            i = args.index(flag)
            value = float(args[i + 1])
            del args[i : i + 2]
            if flag == "--from":
                lo = value
            else:
                hi = value
    folder, switch = pathlib.Path(args[0]), args[1]
    log = folder / "run.log"
    phases = []  # (end time, on)
    lines = []  # (time, pattern, groups)
    world = None
    with open(log, encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            line = ANSI.sub("", raw)
            m = PHASE.match(line)
            if m:
                phases.append((at(m.group(1)), switch in m.group(4).split(), int(m.group(5)), float(m.group(7))))
                continue
            for pattern in (FRAME, BEHIND, PREP, FRONT, ASKING, COPIES, THIN, SEAL, CLASSES):
                m = pattern.match(line)
                if m:
                    lines.append((at(m.group(1)), pattern, m.groups()[1:]))
                    if pattern is FRAME and world is None and int(m.group(9)) >= 600:
                        world = at(m.group(1))
                    break
    if world is None or len(phases) < 2:
        raise SystemExit(f"{log}: no world or fewer than two A/B phases (is VICTORY_AB set, with {switch}?)")
    ends = [p[0] for p in phases]

    def state(when, span):
        """Whether the switch was on for the `span` seconds that ended at `when`, if they lie inside one phase."""
        for i, end in enumerate(ends):
            if when <= end:
                began = ends[i - 1] if i else None
                if began is None or (when - began).total_seconds() < span + 1.5:
                    return None
                return phases[i][1]
        return None

    def table(name, a, b):
        print(f"\n{name}: seconds {a:.0f}-{b:.0f} in the world; medians of the lines that lie inside a phase, {switch} off | on (lines)")
        for label, pattern, group in FIGURES:
            values = {False: [], True: []}
            for when, p, groups in lines:
                if p is not pattern:
                    continue
                since = (when - world).total_seconds()
                if not (a <= since < b):
                    continue
                on = state(when, SPANS.get(id(pattern), 1.0))
                if on is None:
                    continue
                values[on].append(float(groups[group]))
            if values[False] and values[True]:
                off, on = statistics.median(values[False]), statistics.median(values[True])
                print(f"  {label:40s} {off:10.1f} | {on:10.1f}   ({len(values[False])} | {len(values[True])})")
        took = {False: [], True: []}
        for end, on, frames, median in phases:
            since = (end - world).total_seconds()
            if a <= since < b and frames:
                took[on].append(median)
        if took[False] and took[True]:
            print(f"  {'frame median by phase, ms':40s} {statistics.median(took[False]):10.1f} | {statistics.median(took[True]):10.1f}   ({len(took[False])} | {len(took[True])} phases)")

    print(f"{folder.name}: {len(phases)} phases, the world from {world.time()}")
    table("all", lo, hi)
    for name, a, b in WINDOWS:
        table(name, a, b)


if __name__ == "__main__":
    main()
