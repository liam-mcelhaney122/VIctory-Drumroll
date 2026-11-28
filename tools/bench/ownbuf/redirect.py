"""A redirect run (and a run without it beside it): the world's frames from the dense capture, and the
log's per-frame lines in the world: frame time, the redirect's counted reads of B's mapping by kind,
the title's allocator calls. Reads only.

    python redirect.py <bench folder of the run> <capture folder> <tools/bench folder>
"""
import datetime
import re
import statistics
import sys
from pathlib import Path

folder, cap, bench = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
sys.path.insert(0, str(bench))
from flashes import Stream  # noqa: E402

s = Stream(cap)
fs = [f for f in s.frames if f.world_frame > 0]
span = (fs[-1].ms - fs[0].ms) / 1000
print(f"capture: {len(s.frames)} frames, {len(fs)} in the world over {span:.1f} s = {span * 1000 / (len(fs) - 1):.1f} ms a frame")
# by 30 s of the world
t0 = fs[0].ms
for a in range(0, int(span) + 1, 30):
    n = [f for f in fs if a * 1000 <= f.ms - t0 < (a + 30) * 1000]
    if len(n) > 1:
        print(f"  world {a:3}-{a + 30:3} s: {len(n):4} frames, {(n[-1].ms - n[0].ms) / (len(n) - 1):6.1f} ms a frame")

ansi = re.compile(r"\x1b\[[0-9;]*m")
stamp = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
lines = [ansi.sub("", l) for l in open(folder / "run.log", encoding="utf-8", errors="replace")]


def when(l):
    m = stamp.match(l)
    return datetime.datetime.fromisoformat(m.group(1)).timestamp() if m else None


host = re.compile(r"victory_gpu::host: ([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) preparing: copies ([\d.]+) ms ([\d.]+) MB.*?(\d+) draws/frame, dropped (\d+) without a host pipeline \((\d+) being made")
world_from = None
rows = []
for l in lines:
    m = host.search(l)
    if m:
        t = when(l)
        v = [float(x) for x in m.groups()]
        if world_from is None and v[5] >= 1000:
            world_from = t - 5
        rows.append((t, v))
world_to = rows[-1][0]
print(f"world by the log (first line of 1000 draws a frame, less 5 s): {world_to - world_from:.0f} s")
inw = [v for t, v in rows if world_from is not None and t >= world_from + 5]
print(f"host lines in the world: {len(inw)}; ms/frame mean {statistics.mean(v[1] for v in inw):.1f} median {statistics.median(v[1] for v in inw):.1f}; preparing {statistics.mean(v[2] for v in inw):.1f}; copies {statistics.mean(v[3] for v in inw):.1f} ms {statistics.mean(v[4] for v in inw):.1f} MB; being made {sum(v[7] for v in inw):.0f}; dropped mean {statistics.mean(v[6] for v in inw):.0f}")

kinds = {}
tot = []
other = {"give-backs": [], "write-backs": [], "heap writers": [], "submissions without a telling": []}
allocs = []
piece = re.compile(r"([^\[\];]+?): (\d+) reads of ([\d.]+) KB, ([\d.]+) ms \(([\d.]+) us a read\)")
for l in lines:
    t = when(l)
    if t is None or world_from is None or t < world_from + 5:
        continue
    if "own buffer redirect (VICTORY_OWN_BUFFER_REDIRECT) per frame" in l:
        m = re.search(r"counted: (\d+) reads of ([\d.]+) KB, ([\d.]+) ms \[(.*?)\];", l)
        if not m:
            continue
        tot.append((float(m.group(1)), float(m.group(2)), float(m.group(3))))
        seen = set()
        for p in piece.finditer(m.group(4)):
            k = p.group(1).strip()
            seen.add(k)
            kinds.setdefault(k, []).append((float(p.group(2)), float(p.group(3)), float(p.group(4))))
        for k in kinds:
            if k not in seen:
                kinds[k].append((0.0, 0.0, 0.0))
        for k in other:
            m2 = re.search(r"([\d.]+) " + re.escape(k), l)
            if m2:
                other[k].append(float(m2.group(1)))
    if "VICTORY_OWN_BUFFER_ALLOC_COUNT) per frame" in l:
        m = re.search(r"slab pops ([\d.]+) and ([\d.]+) of the second slab;\s+pool-block takes ([\d.]+) and ([\d.]+); fixed-size pool takes ([\d.]+), of them ([\d.]+)", l)
        if m:
            allocs.append([float(x) for x in m.groups()])
if tot:
    print(f"redirect lines in the world: {len(tot)} (each a mean per frame over its interval; below the mean and median of the lines)")
    print(f"  all counted: {statistics.mean(x[0] for x in tot):.0f} reads, {statistics.mean(x[1] for x in tot):.0f} KB, {statistics.mean(x[2] for x in tot):.1f} ms mean, {statistics.median(x[2] for x in tot):.1f} ms median")
    for k, v in sorted(kinds.items(), key=lambda kv: -statistics.mean(x[2] for x in kv[1])):
        n, kb, ms = (statistics.mean(x[i] for x in v) for i in range(3))
        print(f"  {k[:80]:80} {n:8.0f} reads {kb:8.1f} KB {ms:7.2f} ms (median {statistics.median(x[2] for x in v):.2f}); {ms * 1000 / n if n else 0:7.1f} us a read, {kb / 1024 / ms * 1000 if ms else 0:6.1f} MB/s")
    for k, v in other.items():
        if v:
            print(f"  {k}: mean {statistics.mean(v):.1f}, median {statistics.median(v):.1f} a frame")
if allocs:
    names = ["slab pops", "second slab's pops", "pool-block takes", "second pool-block takes", "fixed-size pool takes", "of them from a pool in the mapping"]
    print(f"allocator lines in the world: {len(allocs)}")
    for i, n in enumerate(names):
        col = [a[i] for a in allocs]
        print(f"  {n:40} mean {statistics.mean(col):7.1f} median {statistics.median(col):7.1f} max {max(col):7.1f} a frame")
