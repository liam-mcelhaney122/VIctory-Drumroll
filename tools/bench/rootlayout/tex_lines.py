"""Frame lines of a run by film second: draws, dropped, textures uploaded so far (MB), waiting,
passed over unmapped. World second 0 is the first frame line of 500 draws or more after the
capture's world line (or the first such line).

    python tex_lines.py <run.log> [from] [to]
"""
import datetime
import re
import sys

lo = float(sys.argv[2]) if len(sys.argv) > 2 else 0.0
hi = float(sys.argv[3]) if len(sys.argv) > 3 else 400.0
stamp = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
pat = re.compile(r"([\d.]+) ms/frame .*?(\d+) draws/frame, dropped (\d+) without.*?textures picked by index: (\d+) uploaded so far \((\d+) MB\), (\d+) waiting, (\d+) passed over unmapped")
world = None
rows = []
for line in open(sys.argv[1], encoding="utf-8", errors="replace"):
    m = stamp.match(line)
    if not m:
        continue
    t = datetime.datetime.fromisoformat(m.group(1))
    if world is None and "the first frame of 500 draws or more" in line:
        world = t
    p = pat.search(line)
    if p and world is not None:
        s = (t - world).total_seconds()
        if lo <= s <= hi:
            rows.append((s,) + tuple(p.groups()))
print("world began", world)
print("    s   ms/fr  draws dropped  uploaded     MB  waiting  unmapped")
for r in rows:
    print(f"{r[0]:6.1f} {float(r[1]):6.1f} {int(r[2]):6d} {int(r[3]):6d} {int(r[4]):9d} {int(r[5]):6d} {int(r[6]):8d} {int(r[7]):9d}")
