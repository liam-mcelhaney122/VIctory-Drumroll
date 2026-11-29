# combined6 reading helper: python -I lines.py <stripped log> <world marker text> <line text> <film from s> <film to s>
"""Mean of the numbers of one kind of line over film [a, b] s (world from the marker), by position."""
import re, sys, datetime as dt
ST = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
NUM = re.compile(r"(?<![\w.])-?\d+(?:\.\d+)?")
path, marker, pat, a, b = sys.argv[1], sys.argv[2], sys.argv[3], float(sys.argv[4]), float(sys.argv[5])
w = None; rows = []; sample = None
for line in open(path, encoding="utf-8", errors="replace"):
    m = ST.match(line)
    if not m: continue
    t = dt.datetime.fromisoformat(m.group(1)[:26])
    if w is None:
        if marker in line: w = t
        continue
    if pat not in line: continue
    f = (t - w).total_seconds()
    if a <= f <= b:
        body = line[line.index(pat):]
        rows.append([float(x) for x in NUM.findall(body)]); sample = body.strip()
if not rows: print("none"); sys.exit()
k = min(len(r) for r in rows)
means = [sum(r[i] for r in rows) / len(rows) for i in range(k)]
sums = [sum(r[i] for r in rows) for i in range(k)]
print(f"{len(rows)} lines; last: {sample[:900]}")
print("means:", " ".join(f"{x:.1f}" for x in means))
print("sums: ", " ".join(f"{x:.1f}" for x in sums))
