"""What a run of the owned buffer says, from its log and summary. Reads only.

    python after.py <bench folder of the run> [--skip <from>-<to> ...] [--world 1000] [--keys ...]

- whether its times are measurements (`being made` drops, the driver's background threads);
- frame time by set of A/B switches over the phases in the world (draws a frame at least
  `--world`), with the phases that overlap a `--skip` window (seconds since B was made) left out:
  per set the phases, the mean of their medians and means, and each phase against the mean of the
  phases just before and after it (the film's load drifts);
- the last lines of the kinds that matter (verify, tripwire, tellings by kind, fills, probe).
"""
import argparse
import datetime
import re
import statistics
from pathlib import Path

ap = argparse.ArgumentParser()
ap.add_argument("folder")
ap.add_argument("--skip", action="append", default=[])
ap.add_argument("--world", type=float, default=1000.0)
ap.add_argument("--width", type=int, default=1500)
ap.add_argument("--keys", nargs="*", default=None)
a = ap.parse_args()

ansi = re.compile(r"\x1b\[[0-9;]*m")
stamp = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
phase = re.compile(r"A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+), (\d+) draws a frame")
KEYS = a.keys or [
    "own buffer (VICTORY_OWN_BUFFER=1)",
    "card memory the processor maps",
    "own buffer (VICTORY_OWN_BUFFER) per frame",
    "own buffer verify",
    "own buffer check, the tripwire",
    "own buffer: fills out of the buffer",
    "own buffer: beside B per frame",
    "own buffer bus probe",
    "read sites",
    "device removed",
    "DXGI_ERROR",
]


def when(line):
    m = stamp.match(line)
    return datetime.datetime.fromisoformat(m.group(1)[:26]).timestamp() if m else None


folder = Path(a.folder)
made = None
phases = []
being = []
last = {k: [] for k in KEYS}
count = {k: 0 for k in KEYS}
with open(folder / "run.log", encoding="utf-8", errors="replace") as f:
    for raw in f:
        line = ansi.sub("", raw.rstrip("\n"))
        t = when(line)
        if made is None and "own buffer (VICTORY_OWN_BUFFER=1)" in line:
            made = t
        m = phase.search(line)
        if m and t is not None:
            phases.append((t, int(m.group(1)), int(m.group(2)), m.group(3), int(m.group(4)), float(m.group(5)), float(m.group(6)), float(m.group(7)), int(m.group(8))))
        m = re.search(r"without a host pipeline \((\d+) being made\)", line)
        if m and int(m.group(1)) and t is not None:
            being.append((t, int(m.group(1))))
        if "without a host pipeline: being made" in line and t is not None:
            being.append((t, 1))
        for k in KEYS:
            if k in line:
                count[k] += 1
                last[k] = (last[k] + [line])[-2:]

print(f"run {folder.name}")
summary = folder / "summary.txt"
if summary.exists():
    for line in summary.read_text(encoding="utf-8", errors="replace").splitlines():
        if line.startswith(("ms per frame ", "driver background", "draws dropped", "draws per frame")) or " (ok)" in line or "(failed" in line:
            print("  " + line[:150])
world_from = min((p[0] for p in phases if p[8] >= a.world), default=None)
late = [b for b in being if world_from is not None and b[0] >= world_from - 8.0]
print(f"  lines with 'being made' drops: {len(being)} in all, {len(late)} from the world's first phase on (largest {max((b[1] for b in late), default=0)})  -> {'NOT a measurement' if late else 'ok'}")
print(f"  B made at log time {made}")

skips = []
for s in a.skip:
    lo, hi = s.split("-")
    skips.append((float(lo), float(hi)))
rows = []
for i, p in enumerate(phases):
    t, n, bits, names, frames, mean, median, p90, draws = p
    start = phases[i - 1][0] if i else t - 8.0
    rel = (start - made, t - made) if made else (0.0, 0.0)
    world = draws >= a.world
    skipped = any(rel[0] < hi and lo < rel[1] for lo, hi in skips)
    rows.append((n, bits, names, frames, mean, median, p90, draws, rel, world, skipped))
sets = {}
for i, r in enumerate(rows):
    n, bits, names, frames, mean, median, p90, draws, rel, world, skipped = r
    if not world or skipped:
        continue
    near = [rows[j][5] for j in (i - 1, i + 1) if 0 <= j < len(rows) and rows[j][9] and not rows[j][10]]
    against = median / statistics.fmean(near) if len(near) == 2 else None
    sets.setdefault(bits, {"names": names, "med": [], "mean": [], "p90": [], "draws": [], "against": [], "frames": 0})
    s = sets[bits]
    s["med"].append(median)
    s["mean"].append(mean)
    s["p90"].append(p90)
    s["draws"].append(draws)
    s["frames"] += frames
    if against is not None:
        s["against"].append(against)
print(f"\nphases: {len(rows)} in all, {sum(1 for r in rows if r[9])} in the world, {sum(1 for r in rows if r[9] and r[10])} of those skipped")
print("set  phases frames  median ms  mean ms   p90 ms  draws  ms/1000 draws  against neighbours  switches on")
for bits in sorted(sets):
    s = sets[bits]
    med, mean, draws = statistics.fmean(s["med"]), statistics.fmean(s["mean"]), statistics.fmean(s["draws"])
    ag = f"{statistics.fmean(s['against']):.3f} (n={len(s['against'])})" if s["against"] else "-"
    print(f"{bits:3d}  {len(s['med']):6d} {s['frames']:6d}  {med:9.1f} {mean:8.1f} {statistics.fmean(s['p90']):8.1f} {draws:6.0f}  {med / draws * 1000:13.1f}  {ag:18s}  [{s['names']}]")
print("\nper phase in the world (start-end s since B was made):")
for r in rows:
    n, bits, names, frames, mean, median, p90, draws, rel, world, skipped = r
    if world:
        print(f"  phase {n:3d} bits {bits:2d} {rel[0]:6.1f}-{rel[1]:6.1f}  {frames:4d} frames  median {median:6.1f}  mean {mean:6.1f}  {draws:5d} draws{'  SKIPPED' if skipped else ''}")
for k in KEYS:
    print(f"\n=== {k!r}: {count[k]} lines")
    for line in last[k]:
        at = line.find(k)
        print("   ", line[max(0, at - 40): at + a.width])
