"""Median of 'processors busy X, outside this process Y' over film seconds [a, b) after the port
line's world instant, for a clean log. Usage: python -I otherbusy.py <clean log> a b [a b ...]"""
import re
import sys
from datetime import datetime, timezone
from statistics import median

RE = re.compile(r"processors busy ([0-9.]+), outside this process ([0-9.]+)")


def t(s):
    main, _, frac = s.rstrip("Z").partition(".")
    return datetime.fromisoformat(main).replace(tzinfo=timezone.utc).timestamp() + float("0." + (frac or "0"))


world, rows = None, []
for line in open(sys.argv[1], encoding="utf-8", errors="replace"):
    if world is None and "port conditions: the world began" in line:
        world = t(line[:27])
    if world is not None and (m := RE.search(line)):
        rows.append((t(line[:27]) - world, float(m.group(1)), float(m.group(2))))
spans = [float(x) for x in sys.argv[2:]]
for a, b in zip(spans[::2], spans[1::2]):
    sel = [r for r in rows if a <= r[0] < b]
    if sel:
        print(f"{a:.0f}-{b:.0f} s: {len(sel)} s, busy median {median(r[1] for r in sel):.2f}, outside median {median(r[2] for r in sel):.2f}, outside max {max(r[2] for r in sel):.2f}")
