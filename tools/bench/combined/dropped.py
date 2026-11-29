"""Per-frame dropped draws 'dropped N without a host pipeline (M being made) and K indirect' over the
film (after the port line's world instant, before the close request), median and most of N and K.
Usage: python -I dropped.py <clean log> <close RFC3339 prefix>"""
import re
import sys
from statistics import median

RE = re.compile(r"dropped ([0-9.]+) without a host pipeline \(([0-9]+) being made\) and ([0-9.]+) indirect")
world, rows = False, []
for line in open(sys.argv[1], encoding="utf-8", errors="replace"):
    if not world and "port conditions: the world began" in line:
        world = True
    if world and line[:27] < sys.argv[2] and (m := RE.search(line)):
        rows.append(tuple(float(x) for x in m.groups()))
print(f"{len(rows)} lines; dropped without a host pipeline median {median(r[0] for r in rows):.1f} most {max(r[0] for r in rows):.1f}; "
      f"being made most {max(r[1] for r in rows):.0f}; indirect dropped median {median(r[2] for r in rows):.1f} most {max(r[2] for r in rows):.1f}")
