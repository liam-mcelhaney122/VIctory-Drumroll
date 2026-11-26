"""Compare runs over fixed stretches of the opening cutscene, by seconds since entering the world.

    python windows.py <bench dir> label [label ...]

The harness's own headline samples 60 s that start wherever the settle ends, and the cutscene has
a heavy stretch (4,000-6,400 draws a frame) about 80-115 s in, so two headlines are not comparable.
Here the world is entered at the first frame line with 600 draws or more, and three stretches are
reported for every run: light 30-80 s, heavy 80-115 s, steady 115-160 s. Each cell is
"mean/median ms a frame (ms per 1,000 draws, median)". The last columns are per-frame figures of
the frame lines of the whole 30-160 s.
"""
import datetime
import pathlib
import re
import statistics
import sys

ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z\s+INFO "
FRAME = re.compile(STAMP + r"victory_gpu::host: ([0-9.]+) fps, ([0-9.]+) ms/frame .*?, (\d+) draws/frame, dropped (\d+)")
DRIVER = re.compile(STAMP + r"victory_gpu::copystat: driver background threads: \d+ threads, (\d+) ms CPU per frame")
WINDOWS = (("light", 30, 80), ("heavy", 80, 115), ("steady", 115, 160))


def read(folder: pathlib.Path):
    log = folder / "run.clean.log"
    if not log.exists():
        log = folder / "run.log"
    frames, driver = [], []
    with log.open("r", encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            if "fps," not in raw and "driver background threads" not in raw:
                continue
            line = ANSI.sub("", raw)
            m = FRAME.match(line)
            if m:
                at = datetime.datetime.fromisoformat(m.group(1)[:26])
                frames.append((at, float(m.group(3)), int(m.group(4)), int(m.group(5))))
                continue
            m = DRIVER.match(line)
            if m:
                driver.append((datetime.datetime.fromisoformat(m.group(1)[:26]), int(m.group(2))))
    start = next((at for at, _, draws, _ in frames if draws >= 600), None)
    if start is None:
        return [], []
    rel = lambda at: (at - start).total_seconds()
    return [(rel(a), ms, d, dr) for a, ms, d, dr in frames if a >= start], [(rel(a), v) for a, v in driver if a >= start]


def main():
    bench = pathlib.Path(sys.argv[1])
    print(f"{'run':22s}" + "".join(f"{name + f' {lo}-{hi}s':>27s}" for name, lo, hi in WINDOWS) + f"{'draws':>7s}{'dropped':>8s}{'driver':>7s}")
    for label in sys.argv[2:]:
        found = sorted(bench.glob(f"*-{label}"))
        if not found:
            print(f"{label:22s} (no such run)")
            continue
        frames, driver = read(found[-1])
        cells = []
        for _, lo, hi in WINDOWS:
            part = [(ms, d) for t, ms, d, _ in frames if lo <= t < hi]
            if not part:
                cells.append(f"{'-':>27s}")
                continue
            ms = [p[0] for p in part]
            per = statistics.median(p[0] * 1000.0 / p[1] for p in part if p[1])
            cells.append(f"{statistics.mean(ms):9.0f}/{statistics.median(ms):4.0f} ({per:4.1f}){'':6s}")
        whole = [f for f in frames if 30 <= f[0] < 160]
        draws = statistics.mean(f[2] for f in whole) if whole else 0
        dropped = statistics.mean(f[3] for f in whole) if whole else 0
        drv = [v for t, v in driver if 30 <= t < 160]
        print(f"{label:22s}" + "".join(cells) + f"{draws:7.0f}{dropped:8.0f}{(statistics.mean(drv) if drv else 0):7.0f}")


if __name__ == "__main__":
    main()
