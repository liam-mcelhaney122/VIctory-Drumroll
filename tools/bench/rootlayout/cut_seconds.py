"""Second by second of the film (from the first frame of 500 draws), what the title streamed, what
the owned resources' hooks cost its threads, and DirectStorage's requests. Reads only.

    python -I cut_seconds.py <run.log> [from] [to]

Three tables: (1) draws, frame ms, chunks given addresses, streamed pages written, write-backs
done, units (the lines `film_seconds.py` of the owned resources' notes reads); (2) the line
`own resources on the title's threads, a second`: all hooks' calls and ms, the longest single call
and its hook, flush, the table lock's wait and its longest, the longest frame, the tiled heap's MB
in use and its limit, the failure-flag stores since the start; (3) the line `dstorage a second`.
"""
import re
import sys
from datetime import datetime

ESC = re.compile(r"\x1b\[[0-9;]*m")
lo, hi = (float(sys.argv[2]), float(sys.argv[3])) if len(sys.argv) > 3 else (150.0, 170.0)
NUM = r"([\d.]+)"
world = None
film, costs, reads = {}, {}, {}
for raw in open(sys.argv[1], encoding="utf-8", errors="replace"):
    if world is None and "the first frame of 500 draws or more" not in raw:
        continue
    line = ESC.sub("", raw)
    try:
        when = datetime.fromisoformat(line[:26])
    except ValueError:
        continue
    if world is None:
        world = when
        continue
    t = (when - world).total_seconds()
    if not lo <= t < hi:
        continue
    s = int(t)
    r = film.setdefault(s, {})
    m = re.search(r"([\d.]+) ms/frame .*?(\d+) draws/frame, dropped (\d+)", line)
    if m:
        r["ms"], r["draws"], r["drop"] = float(m.group(1)), int(m.group(2)), int(m.group(3))
    m = re.search(r"own resources a frame: chunks given addresses " + NUM + r" processor \(" + NUM + r" KB\) " + NUM + r" card \(" + NUM + r" KB\), given back " + NUM
                  + r"; write-backs \(done\) " + NUM + r" \(" + NUM + r" KB made final.*?pages being written " + NUM + r", written " + NUM + r" \(" + NUM + r" KB final\)", line)
    if m:
        g = [float(x) for x in m.groups()]
        r.update(chunks=g[0] + g[2], back=g[4], done=g[5], pages=g[8])
    m = re.search(r"units (\d+) \(([\d.]+) MB\), final (\d+)", line)
    if m:
        r["units"], r["final"] = int(m.group(1)), int(m.group(3))
    m = re.search(r"guard faults ([\d.]+)", line)
    if m and "tiled" in line and "faults" not in r:
        r["faults"] = float(m.group(1))
    m = re.search(r"own resources on the title's threads, a second of (\d+) frames \(calls/ms/longest ms\): (.*?); the table's lock waited " + NUM + r" ms, longest " + NUM
                  + r" ms; longest frame (\d+) ms; the tiled heap (\d+) of (\d+) MB, its failure-flag stores since the start (\d+) (\d+) (\d+)", line)
    if m:
        calls = ms = 0.0
        worst, flush = (0.0, "-"), (0, 0.0, 0.0)
        for part in m.group(2).split(", "):
            pm = re.match(r"(\S+) (\d+)/([\d.]+)/([\d.]+)$", part.strip())
            if not pm:
                continue
            name, n, total, most = pm.group(1), int(pm.group(2)), float(pm.group(3)), float(pm.group(4))
            if name == "flush":
                flush = (n, total, most)
            else:
                calls += n
                ms += total
            if most > worst[0]:
                worst = (most, name)
        costs[s] = dict(frames=int(m.group(1)), calls=calls, ms=ms, worst=worst, flush=flush, wait=float(m.group(3)), wait_max=float(m.group(4)),
                        frame=int(m.group(5)), used=int(m.group(6)), limit=int(m.group(7)), failed=(int(m.group(8)), int(m.group(9)), int(m.group(10))))
    if "dstorage a second" in line:
        d = {}
        for key in ("requests", "mb_per_s", "busy_workers", "reading_workers", "staging_waits", "longest_request_ms", "waiting"):
            km = re.search(key + r"=([\d.]+)", line)
            if km:
                d[key] = float(km.group(1))
        km = re.search(r"last ([\d.]+) s", line)
        d["span"] = float(km.group(1)) if km else 0.0
        prev = reads.get(s)
        if prev:  # two lines in one second: add the requests, keep the worst
            d["requests"] = d.get("requests", 0) + prev.get("requests", 0)
            d["longest_request_ms"] = max(d.get("longest_request_ms", 0), prev.get("longest_request_ms", 0))
            d["waiting"] = max(d.get("waiting", 0), prev.get("waiting", 0))
        reads[s] = d

if world is None:
    sys.exit("no world in this log")


def cell(v, width=7, digits=0):
    if v is None:
        return f"{'-':>{width}s}"
    return f"{v:{width}.{digits}f}"


print(f"film seconds {lo:.0f} to {hi:.0f}")
print("s     draws   ms/fr  chunks   pages    done   units   final")
for s in sorted(film):
    r = film[s]
    if not r:
        continue
    print(f"{s:<4d} " + " ".join(cell(r.get(k)) for k in ("draws", "ms", "chunks", "pages", "done", "units", "final")))
print("\nown resources on the title's threads, a second (hooks without flush: calls, ms; the longest call; flush: calls, ms, longest; lock wait ms, longest; longest frame; heap MB of limit; failure stores since the start)")
print("s    frames   calls      ms  longest call          flush n      ms longest  lockwait longest  frame ms   heap/limit  failed")
for s in sorted(costs):
    c = costs[s]
    print(f"{s:<4d} {c['frames']:6d} {c['calls']:7.0f} {c['ms']:7.2f}  {c['worst'][0]:7.2f} {c['worst'][1]:<13s} {c['flush'][0]:7d} {c['flush'][1]:7.2f} {c['flush'][2]:7.2f}  "
          f"{c['wait']:8.2f} {c['wait_max']:7.2f}  {c['frame']:8d}  {c['used']:5d}/{c['limit']:<5d} {c['failed'][0]} {c['failed'][1]} {c['failed'][2]}")
print("\ndstorage a second (requests, MB/s, busy workers, reading workers, staging waits, longest request ms, waiting)")
print("s    requests    MB/s    busy reading staging longest ms waiting")
for s in sorted(reads):
    d = reads[s]
    print(f"{s:<4d} {cell(d.get('requests'), 8)} {cell(d.get('mb_per_s'), 7, 1)} {cell(d.get('busy_workers'), 7, 2)} {cell(d.get('reading_workers'), 7, 2)} "
          f"{cell(d.get('staging_waits'), 7)} {cell(d.get('longest_request_ms'), 10, 1)} {cell(d.get('waiting'), 7)}")
missing = [s for s in range(int(lo), int(hi)) if s not in reads]
if missing:
    print(f"seconds without a dstorage line (no request ended in them): {' '.join(str(s) for s in missing)}")
