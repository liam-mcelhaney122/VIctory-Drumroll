"""Per world second (from the first frame of 500 draws), the title's draws and what the owned
resources did, for comparing a faulty run with a whole one at the bar (155-187 s). Read-only.

    python -I film_seconds.py <run.log> [from] [to]
"""
import re
import sys
from datetime import datetime

ESC = re.compile(r"\x1b\[[0-9;]*m")
lo, hi = (float(sys.argv[2]), float(sys.argv[3])) if len(sys.argv) > 3 else (120.0, 200.0)
world = None
rows = {}


def row(t):
    return rows.setdefault(int(t), {})


NUM = r"([\d.]+)"
for raw in open(sys.argv[1], encoding="utf-8", errors="replace"):
    line = ESC.sub("", raw)
    try:
        when = datetime.fromisoformat(line[:26])
    except ValueError:
        continue
    if world is None:
        if "the first frame of 500 draws or more" in line:
            world = when
        continue
    t = (when - world).total_seconds()
    if not lo <= t < hi:
        continue
    r = row(t)
    m = re.search(r"([\d.]+) ms/frame .*?(\d+) draws/frame, dropped (\d+)", line)
    if m:
        r["ms"], r["draws"], r["drop"] = float(m.group(1)), int(m.group(2)), int(m.group(3))
    m = re.search(r"own resources a frame: chunks given addresses " + NUM + r" processor \(" + NUM + r" KB\) " + NUM + r" card \(" + NUM + r" KB\), given back " + NUM
                  + r"; write-backs \(done\) " + NUM + r" \(" + NUM + r" KB made final.*?pages being written " + NUM + r", written " + NUM + r" \(" + NUM + r" KB final\)", line)
    if m:
        g = [float(x) for x in m.groups()]
        r.update(chunks=g[0] + g[2], chunk_kb=g[1] + g[3], back=g[4], done=g[5], done_kb=g[6], pages_w=g[7], pages=g[8], pages_kb=g[9])
    m = re.search(r"units " + r"(\d+) \(([\d.]+) MB\), final (\d+)", line)
    if m:
        r["units"], r["final"] = int(m.group(1)), int(m.group(3))
    m = re.search(r"refused: no unit ([\d.]+), leaves its unit [\d.]+, unit not final ([\d.]+), meets a processor part [\d.]+, kind not answered ([\d.]+)", line)
    if m:
        r["nounit"], r["notfinal"], r["kind"] = (float(x) for x in m.groups())
    m = re.search(r"title waited at presents[^\d]*([\d.]+)", line)
    if m:
        r["presents"] = float(m.group(1))
keys = ["draws", "drop", "ms", "chunks", "chunk_kb", "back", "done", "done_kb", "pages_w", "pages", "pages_kb", "units", "final", "notfinal", "kind"]
print("s    " + " ".join(f"{k:>8s}" for k in keys))
for s in sorted(rows):
    r = rows[s]
    print(f"{s:<4d} " + " ".join(f"{r[k]:8.1f}" if isinstance(r.get(k), float) else f"{r[k]:8d}" if k in r else f"{'-':>8s}" for k in keys))
