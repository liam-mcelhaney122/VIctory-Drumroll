"""Hollow levels (fast/picture's tools/bench/levels.py) of a run's saved frames in a stretch of
world seconds (from the first frame of 500 draws, as VICTORY_CAPTURE_DENSE counts them). Read-only.

    python -I closeup_levels.py <run.log> <capture folder> <levels.py> [from] [to]
"""
import importlib.util
import re
import sys
from datetime import datetime
from pathlib import Path

log, folder, tool = sys.argv[1], Path(sys.argv[2]), sys.argv[3]
lo, hi = (float(sys.argv[4]), float(sys.argv[5])) if len(sys.argv) > 5 else (120.0, 138.0)
spec = importlib.util.spec_from_file_location("levels", tool)
levels = importlib.util.module_from_spec(spec)
spec.loader.exec_module(levels)

ESC = re.compile(r"\x1b\[[0-9;]*m")
world = None
saved = {}
for raw in open(log, encoding="utf-8", errors="replace"):
    line = ESC.sub("", raw)
    if world is None and "the first frame of 500 draws or more: VICTORY_CAPTURE_DENSE counts" in line:
        world = datetime.fromisoformat(line[:26])
    m = re.search(r"frame saved path=.*[\\/](frame-\d+\.png)", line)
    if m and world is not None:
        saved[m.group(1)] = (datetime.fromisoformat(line[:26]) - world).total_seconds()
pictures = [(t, name) for name, t in saved.items() if lo <= t <= hi]
pictures += [(float(p.stem.split("-")[2][:-1]), p.name) for p in folder.glob("full-*-*s.png") if lo <= float(p.stem.split("-")[2][:-1]) <= hi]
rows = []
for t, name in sorted(pictures):
    rows.append((t, name, len(levels.hollow_levels(folder / name))))
for t, name, n in rows:
    print(f"{t:7.1f} s  {name:24s} {n}")
banded = sum(1 for *_, n in rows if n is not None and n >= 10)
print(f"{len(rows)} frames in {lo}-{hi} s; with 10+ hollow levels: {banded}")
