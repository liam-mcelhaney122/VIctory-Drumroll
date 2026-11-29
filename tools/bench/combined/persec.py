"""cardnoise.py output: the region's mean colour and the most noise for each film half-second, and
noise-frame counts, for several runs side by side. Usage: python -I persec.py name=file ..."""
import re
import sys
from collections import defaultdict

RE = re.compile(r"frame +(\d+) film +([0-9.]+) +noise +([0-9.]+) +rgb +([0-9.]+) +([0-9.]+) +([0-9.]+)")
runs = {}
for arg in sys.argv[1:]:
    name, _, path = arg.partition("=")
    by = defaultdict(list)
    for line in open(path, encoding="utf-8", errors="replace"):
        if m := RE.search(line):
            f, t, n, r, g, b = m.groups()
            by[int(float(t) * 2) / 2].append((float(n), float(r), float(g), float(b), int(f)))
    runs[name] = by
keys = sorted({k for by in runs.values() for k in by})
print("film s  " + "  ".join(f"{n:>26}" for n in runs))
for k in keys:
    cells = []
    for by in runs.values():
        rows = by.get(k)
        if rows:
            m = len(rows)
            cells.append(f"{sum(r[1] for r in rows)/m:5.0f}/{sum(r[2] for r in rows)/m:3.0f}/{sum(r[3] for r in rows)/m:3.0f} n{max(r[0] for r in rows):5.1f} f{rows[0][4]}")
        else:
            cells.append(" " * 26)
    print(f"{k:6.1f}  " + "  ".join(f"{c:>26}" for c in cells))
