"""From the port line reader's 'frame time by interval' rows: per film stretch, the intervals wholly
inside it, their frame-weighted driver background (ms of the driver's threads a frame), how many are
busy (1 ms or more a frame), and the frame time. Usage: python -I drvstretch.py name=portline.txt ..."""
import re
import sys

ROW = re.compile(r"^\s*([0-9.]+)-\s*([0-9.]+) s\s+(\d+) frames\s+([0-9.]+) ms\s+([0-9.]+)(\*?)")
STRETCHES = [(21, 113), (113, 155), (178, 1e9)]
for arg in sys.argv[1:]:
    name, _, path = arg.partition("=")
    rows = [(float(a), float(b), int(f), float(ms), float(d), s == "*") for a, b, f, ms, d, s in (m.groups() for m in map(ROW.match, open(path, encoding="utf-8")) if m)]
    cells = []
    for lo, hi in STRETCHES:
        sel = [r for r in rows if r[0] >= lo and r[1] <= hi]
        frames = sum(r[2] for r in sel)
        drv = sum(r[4] * r[2] for r in sel) / frames if frames else float("nan")
        busy = sum(r[5] for r in sel)
        cells.append(f"{drv:5.2f} ms/frame driver, {busy}/{len(sel)} busy")
    print(f"{name:4} " + " | ".join(cells))
