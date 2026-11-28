"""What the fence-wait run says, by VICTORY_AB set: phase frame times (each phase against the mean of
its two neighbours of the other set, so the film is nearly the same), the fence-wait line, the
submitting thread's line and the driver's background, from the cleaned log. Reads only.

    python read_run.py <cleaned run.log> [--world-after <seconds since the first line>]
"""
import re
import statistics
import sys
from datetime import datetime

log = sys.argv[1]
after = float(sys.argv[sys.argv.index("--world-after") + 1]) if "--world-after" in sys.argv else 0.0
stamp = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
phase = re.compile(r"A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+), (\d+) draws a frame")
fence = re.compile(
    r"fence wait per frame \(VICTORY_FENCE_WAIT (on|off)\): waited for the fence: ([\d.]+) calls, ([\d.]+) waits, ([\d.]+) seen met, ([\d.]+) us mean, (\d+) us worst; "
    r"slept as the title \(off\): ([\d.]+) calls, ([\d.]+) waits, ([\d.]+) seen met, ([\d.]+) us mean, (\d+) us worst; timeouts ([\d.]+), other predicates ([\d.]+)"
)
line = re.compile(r"that thread worked ([\d.]+) ms; threads of the title waited [\d.]+ ms for room in the line, ([\d.]+) ms at presents")

t0 = None
phases = []
fences = {"on": [], "off": []}
worked = {"on": [], "off": []}
mode = None
for text in open(log, encoding="utf-8", errors="replace"):
    m = stamp.match(text)
    if m:
        t = datetime.fromisoformat(m.group(1)).timestamp()
        t0 = t0 or t
    else:
        continue
    if t - t0 < after:
        continue
    if (p := phase.search(text)):
        phases.append((int(p.group(1)), int(p.group(2)), int(p.group(4)), float(p.group(5)), float(p.group(6)), int(p.group(8)), t - t0))
    if (f := fence.search(text)):
        mode = f.group(1)
        fences[mode].append([float(x) for x in f.groups()[1:]])
    if (w := line.search(text)) and mode:
        worked[mode].append((float(w.group(1)), float(w.group(2))))

print(f"{len(phases)} phases")
for p in phases:
    print(f"  phase {p[0]:3d} {'on ' if p[1] else 'off'} at {p[6]:6.0f} s: {p[2]:4d} frames, mean {p[3]:6.1f} ms, median {p[4]:6.1f}, {p[5]} draws")
ratios = {0: [], 1: []}
for i in range(1, len(phases) - 1):
    a, b, c = phases[i - 1], phases[i], phases[i + 1]
    if a[1] != b[1] and c[1] != b[1] and min(a[2], b[2], c[2]) > 20:
        ratios[b[1]].append(b[3] / ((a[3] + c[3]) / 2))
for bit, rs in ratios.items():
    if rs:
        print(f"set {'on' if bit else 'off'}: {len(rs)} phases against their neighbours, median ratio {statistics.median(rs):.3f}, "
              f"{sum(r < 1 for r in rs)} lower, {sum(r > 1 for r in rs)} higher")
for bit in (0, 1):
    ms = [p[3] for p in phases if p[1] == bit and p[2] > 20]
    if ms:
        print(f"set {'on' if bit else 'off'}: {len(ms)} phases, mean of phase means {statistics.mean(ms):.1f} ms, median {statistics.median(ms):.1f}")
names = ["waited calls", "waited waits", "waited seen", "waited us mean", "waited us worst",
         "slept calls", "slept waits", "slept seen", "slept us mean", "slept us worst", "timeouts", "other"]
for m, rows in fences.items():
    if not rows:
        continue
    cols = list(zip(*rows))
    print(f"fence line, switch {m} ({len(rows)} lines): " + ", ".join(f"{n} {statistics.median(c):.1f}" for n, c in zip(names, cols))
          + f"; worst of worst waited {max(cols[4]):.0f} us, slept {max(cols[9]):.0f} us")
for m, rows in worked.items():
    if rows:
        print(f"submitting thread, switch {m}: worked {statistics.median(r[0] for r in rows):.1f} ms, title waited at presents {statistics.median(r[1] for r in rows):.1f} ms ({len(rows)} lines)")
