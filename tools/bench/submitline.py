"""The submitting thread's own per-second figures of several runs, over fixed stretches.

    python submit.py <bench dir> label [label ...]

Stretches are seconds since the run entered the world (first frame line with 600 draws or more):
light 30-80, heavy 80-115, steady 115-160. Every figure is the median of the per-second lines of
that stretch: submissions a frame, how many were prepared together with the one before, the
thread's work, the title's wait at presents, the thread's wait for the card, list calls
translated and the time that took on all translating threads.
"""
import datetime
import pathlib
import re
import statistics
import sys

ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z\s+INFO "
FRAME = re.compile(STAMP + r"victory_gpu::host: [0-9.]+ fps, [0-9.]+ ms/frame .*?, (\d+) draws/frame")
BEHIND = re.compile(
    STAMP
    + r"victory_gpu::queue::behind: submissions prepared by a thread of ours, per frame \(VICTORY_ASYNC_SUBMIT\): ([0-9.]+) in .*?"
    r"that thread worked ([0-9.]+) ms; threads of the title waited ([0-9.]+) ms for room in the line, ([0-9.]+) ms at presents"
    r".*?; ([0-9.]+) of the submissions were prepared together"
)
CLOCK = re.compile(STAMP + r"victory_gpu::host: the card's clock per frame: .*?the submitting thread stood waiting for the card ([0-9.]+) ms")
THIN = re.compile(STAMP + r"victory_gpu::list::thin: list calls translated by threads of ours per frame \(VICTORY_THIN\): (\d+) in ([0-9.]+) ms")
PREP = re.compile(
    STAMP
    + r"victory_gpu::host: preparing per frame, the submitting thread: ([0-9.]+) ms asking the write watch .*?, ([0-9.]+) putting the title's bytes"
    r".*?, ([0-9.]+) in the lists' steps \(refreshes ([0-9.]+) in .*?, ([0-9.]+) for copies in the card's memory"
)
WINDOWS = (("light", 30, 80), ("heavy", 80, 115), ("steady", 115, 160))


def at(text):
    return datetime.datetime.fromisoformat(text[:26])


def read(folder: pathlib.Path):
    log = folder / "plain.log"
    if not log.exists():
        log = folder / "run.clean.log"
    if not log.exists():
        log = folder / "run.log"
    start = None
    rows = {"behind": [], "clock": [], "thin": [], "prep": []}
    with log.open("r", encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            if "victory_gpu::" not in raw:
                continue
            line = ANSI.sub("", raw)
            if start is None:
                m = FRAME.match(line)
                if m and int(m.group(2)) >= 600:
                    start = at(m.group(1))
                continue
            for key, pattern in (("behind", BEHIND), ("clock", CLOCK), ("thin", THIN), ("prep", PREP)):
                m = pattern.match(line)
                if m:
                    rows[key].append(((at(m.group(1)) - start).total_seconds(), [float(g) for g in m.groups()[1:]]))
                    break
    return rows


def med(rows, lo, hi, index):
    part = [v[index] for t, v in rows if lo <= t < hi]
    return statistics.median(part) if part else float("nan")


def main():
    bench = pathlib.Path(sys.argv[1])
    head = f"{'run':22s}{'stretch':>8s}{'subs':>6s}{'joined':>7s}{'work':>7s}{'present':>8s}{'card':>6s}{'calls':>7s}{'thin':>7s} | {'ask':>5s}{'under':>6s}{'steps':>6s}{'refr':>6s}{'cardc':>6s}"
    print(head)
    for label in sys.argv[2:]:
        found = sorted(bench.glob(f"*-{label}"))
        if not found:
            continue
        rows = read(found[-1])
        for name, lo, hi in WINDOWS:
            b = lambda i: med(rows["behind"], lo, hi, i)
            p = lambda i: med(rows["prep"], lo, hi, i)
            print(
                f"{label[-22:]:22s}{name:>8s}{b(0):6.1f}{b(4):7.1f}{b(1):7.1f}{b(3):8.1f}{med(rows['clock'], lo, hi, 0):6.1f}"
                f"{med(rows['thin'], lo, hi, 0):7.0f}{med(rows['thin'], lo, hi, 1):7.1f} | {p(0):5.1f}{p(1):6.1f}{p(2):6.1f}{p(3):6.1f}{p(4):6.1f}"
            )


if __name__ == "__main__":
    main()
