"""The plain run (combined-plain1) against run 5 (combined5), by film stretch.

    python -I plain1.py <plain run folder> <plain chain folder> <run 5 folder>

Both logs are read the same way: the frame line (victory_gpu::host "<fps> fps, <ms> ms/frame ...
<draws> draws/frame, dropped <n> without a host pipeline (<m> being made)") is written every 5 s
in both builds and gives the mean of the last second; the world begins at the first such line
with 500 draws or more (a plain build has no "first frame of 500 draws" line: capture is
diagnostics only), so film seconds carry up to 5 s of uncertainty in both runs alike. Run 5's
own marker is printed beside it.

Driver background threads, ms a frame: run 5 from its copystat line (nearest within 3 s); the
plain run from drvsample.tsv (outside, once a second), the delta over the frame line's second
divided by that second's frames. Quiet: at or under 10 ms a frame (ab5.py's default).

The plain run also has the caption (captions.tsv: fps, ms/frame, draws of every second, read
from outside); its stretches are printed with the world from the first caption of 500 draws.
"""
import bisect
import datetime
import re
import statistics
import sys
from pathlib import Path

ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
FRAME = re.compile(r"([\d.]+) fps, ([\d.]+) ms/frame .*?, (\d+) draws/frame, dropped (\d+) without a host pipeline \((\d+) being made\)")
DRIVER = re.compile(r"driver background threads: (\d+) threads, ([\d.]+) ms CPU per frame")
ACCOUNT = re.compile(r"the process ran (\d+) ms user \+ (\d+) ms kernel on all threads")
WORLD = re.compile(r"the first frame of 500 draws or more")
LIBRARY = re.compile(r"host pipeline library (counts|saved).*")
CAPTION = re.compile(r"^(\d+) fps ([\d.]+) ms/frame (\d+) draws/frame")
STRETCHES = ((21, 113), (113, 155), (178, 211), (211, 243), (30, 80), (80, 115), (115, 160), (155, 190))
QUIET = 10.0
CAP = 34.0  # a second's mean at the title's 33.3 ms cap reads 33.3-33.5


def when(line):
    m = STAMP.match(line)
    if not m:
        return None
    t = datetime.datetime.fromisoformat(m.group(1)[:26]).replace(tzinfo=datetime.timezone.utc)
    return t.timestamp()


def read_log(folder):
    frames, driver, account, marker, library = [], [], [], None, []
    with open(Path(folder) / "run.log", "rb") as fh:
        for raw in fh:
            if b"fps," not in raw and b"driver background" not in raw and b"the process ran" not in raw \
                    and b"first frame of 500" not in raw and b"host pipeline library" not in raw:
                continue
            line = ANSI.sub("", raw.decode("utf-8", "replace")).rstrip("\r\n")
            t = when(line)
            if t is None:
                continue
            if m := FRAME.search(line):
                frames.append((t, float(m.group(1)), float(m.group(2)), int(m.group(3)), int(m.group(4)), int(m.group(5))))
            elif m := DRIVER.search(line):
                driver.append((t, float(m.group(2))))
            elif m := ACCOUNT.search(line):
                account.append((t, int(m.group(1)) + int(m.group(2))))
            elif marker is None and WORLD.search(line):
                marker = t
            elif m := LIBRARY.search(line):
                library.append(m.group(0)[:300])
    return frames, driver, account, marker, library


def read_tsv(path, parse):
    rows = []
    p = Path(path)
    if not p.exists():
        return rows
    for line in p.read_text(encoding="utf-8", errors="replace").splitlines():
        if not line or line.startswith("#") or line.startswith("unix_ms"):
            continue
        parts = line.split("\t")
        r = parse(parts)
        if r is not None:
            rows.append(r)
    return rows


def cumulative_at(samples, t):
    """Linear interpolation of a cumulative counter [(t, value)] at t (None outside)."""
    ts = [s[0] for s in samples]
    i = bisect.bisect_left(ts, t)
    if i == 0 or i >= len(samples):
        return None
    (t0, v0), (t1, v1) = samples[i - 1], samples[i]
    return v0 + (v1 - v0) * (t - t0) / max(t1 - t0, 1e-9)


def per_frame(samples, t, fps, span=1.0):
    a, b = cumulative_at(samples, t - span), cumulative_at(samples, t)
    if a is None or b is None or fps <= 0:
        return None
    return (b - a) / (fps * span)


def nearest(rows, t, within=3.0):
    best = min(rows, key=lambda r: abs(r[0] - t), default=None)
    return best[1] if best and abs(best[0] - t) <= within else None


def med(xs):
    return statistics.median(xs) if xs else float("nan")


def stretch_rows(points):
    """points: (film s, ms, draws, driver or None, cpu or None). Medians over quiet points."""
    out = []
    for lo, hi in STRETCHES:
        inside = [p for p in points if lo <= p[0] < hi]
        known = [p for p in inside if p[3] is not None]
        quiet = [p for p in inside if p[3] is not None and p[3] <= QUIET]
        busy = [p for p in known if p[3] > QUIET]
        ms = [p[1] for p in quiet]
        out.append(dict(lo=lo, hi=hi, n=len(inside), quiet=len(quiet), busy=len(busy), unknown=len(inside) - len(known),
                        median=med(ms), mean=statistics.fmean(ms) if ms else float("nan"),
                        cap=(sum(1 for x in ms if x <= CAP) / len(ms)) if ms else float("nan"),
                        draws=med([p[2] for p in quiet]), driver=med([p[3] for p in quiet]),
                        cpu=med([p[4] for p in quiet if p[4] is not None]),
                        all_median=med([p[1] for p in inside])))
    return out


def show(title, rows):
    print(f"\n{title}")
    print("  stretch     lines quiet busy unk  median   mean  at-cap  all-median  draws  driver  cpu/frame")
    for r in rows:
        print(f"  {r['lo']:3d}-{r['hi']:3d} s  {r['n']:5d} {r['quiet']:5d} {r['busy']:4d} {r['unknown']:3d}  {r['median']:6.1f} {r['mean']:6.1f}  "
              f"{100 * r['cap']:5.0f} %  {r['all_median']:10.1f} {r['draws']:6.0f} {r['driver']:7.1f} {r['cpu']:9.0f}")


def main():
    plain, chain, run5 = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
    samp = read_tsv(chain / "drvsample.tsv", lambda p: (int(p[0]) / 1000, float(p[1]), float(p[2]), int(p[3])) if len(p) >= 4 else None)
    caps = []
    for t, text in read_tsv(chain / "captions.tsv", lambda p: (int(p[0]) / 1000, p[1]) if len(p) >= 2 else None):
        if m := CAPTION.match(text):
            caps.append((t, float(m.group(1)), float(m.group(2)), int(m.group(3))))
    drv_cum = [(s[0], s[2]) for s in samp]
    cpu_cum = [(s[0], s[1]) for s in samp]

    for name, folder in (("plain", plain), ("run 5", run5)):
        frames, driver, account, marker, library = read_log(folder)
        world = next((f[0] for f in frames if f[3] >= 500), None)
        print(f"\n=== {name}: {folder.name}: {len(frames)} frame lines, {len(driver)} driver lines, {len(account)} process lines")
        if world is None:
            print("  no frame line of 500 draws: no world")
            continue
        print(f"  world by the first frame line of 500 draws: {datetime.datetime.fromtimestamp(world, datetime.timezone.utc).isoformat()}"
              + (f"; the log's own marker {world - marker:+.1f} s before it" if marker else "; no marker line (plain build)"))
        made = [f[5] for f in frames if f[0] >= world]
        print(f"  world frame lines with 'being made' > 0: {sum(1 for x in made if x)} of {len(made)} (max {max(made, default=0)})")
        for line in library[-4:]:
            print(f"  library: {line}")
        points = []
        for t, fps, ms, draws, dropped, making in frames:
            if t < world:
                continue
            if name == "plain":
                drv = per_frame(drv_cum, t, fps) if drv_cum else None
                cpu = per_frame(cpu_cum, t, fps) if cpu_cum else None
            else:
                drv = nearest(driver, t)
                cpu = nearest(account, t)
            points.append((t - world, ms, draws, drv, cpu))
        show(f"{name}: frame lines (every 5 s, a second's mean), film s from the frame-line world", stretch_rows(points))
        if marker:
            show(f"{name}: the same frame lines, film s from the log's own marker",
                 stretch_rows([(p[0] + world - marker, *p[1:]) for p in points]))
        busy = [(round(p[0]), round(p[3])) for p in points if p[3] is not None and p[3] > QUIET]
        print(f"  frame lines with a busy driver (film s, ms a frame): {busy}")
        print("  film 150-195 s (film s, ms, draws): " + ", ".join(f"{p[0]:.0f}:{p[1]:.1f}/{p[2]}" for p in points if 150 <= p[0] < 195))
        slow = sorted(points, key=lambda p: -p[1])[:8]
        print("  slowest frame lines (film s, ms, draws, driver): " + ", ".join(
            f"{p[0]:.0f}:{p[1]:.1f}/{p[2]}/{p[3] if p[3] is None else round(p[3])}" for p in slow))

    if caps:
        cw = next((c[0] for c in caps if c[3] >= 500), None)
        frames, *_ = read_log(plain)
        fw = next((f[0] for f in frames if f[3] >= 500), None)
        print(f"\n=== plain: captions ({len(caps)} changes); world by the first caption of 500 draws "
              f"{'none' if cw is None else datetime.datetime.fromtimestamp(cw, datetime.timezone.utc).isoformat()}"
              + (f"; the frame-line world {fw - cw:+.1f} s after it" if cw and fw else ""))
        if cw:
            # A caption is written when its text changes: a text that stood k seconds counts k
            # times (the runtime sets it once a second), each at its own second.
            points = []
            for i, (t, fps, ms, draws) in enumerate(caps):
                if t < cw:
                    continue
                stood = (caps[i + 1][0] - t) if i + 1 < len(caps) else 1.0
                for k in range(max(1, round(stood))):
                    s = t + k
                    points.append((s - cw, ms, draws, per_frame(drv_cum, s, fps) if drv_cum else None,
                                   per_frame(cpu_cum, s, fps) if cpu_cum else None))
            show("plain: captions (every second), film s from the caption world", stretch_rows(points))
            busy = [(round(p[0]), round(p[3])) for p in points if p[3] is not None and p[3] > QUIET]
            print(f"  seconds with a busy driver (film s, ms a frame): {busy}")
            print("  film 150-195 s draws a second: " + " ".join(f"{p[0]:.0f}:{p[2]}" for p in points if 150 <= p[0] < 195))
            slow = sorted([p for p in points if p[0] >= 0], key=lambda p: -p[1])[:12]
            print("  slowest seconds (film s, ms, draws): " + ", ".join(f"{p[0]:.0f}:{p[1]:.1f}/{p[2]}" for p in slow))
            end = max(p[0] for p in points)
            print(f"  captions to film {end:.0f} s")


if __name__ == "__main__":
    main()
