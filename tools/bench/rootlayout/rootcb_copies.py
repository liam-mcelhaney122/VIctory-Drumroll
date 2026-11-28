"""Run 23 (or any run with VICTORY_ROOT_CONSTANTS and the owned buffer): root-constant copies a
frame against the fills the card does from B, over the lines of the world (500 draws a frame or
more by the frame line before them). Reads a cleaned run.log. Usage: python rootcb_copies.py <log>"""
import re
import statistics
import sys

DRAWS = re.compile(r"(\d+) draws/frame")
ROOT = re.compile(
    r"constants as root views per frame \(VICTORY_ROOT_CONSTANTS=(\d).*?: (\d+) bound by draws, (\d+) of them a copy the list had already "
    r"\((\d+) copies made, ([\d.]+) KB, (\d+) of them at the recording.*?\), ([\d.]+) with no constant buffer there \(zeros\), "
    r"([\d.]+) read past the buffer's size, ([\d.]+) through a table of views, (\d+) where the card has the bytes"
)
FILLS = re.compile(
    r"fills out of the buffer done on the card from B per frame .*?: ([\d.]+) \(([\d.]+) KB\); left to the CPU[^:]*: ([\d.]+); "
    r"fills out of the pool on the processor: ([\d.]+) \(([\d.]+) KB"
)
POOL = re.compile(r"root constants' copies asked out of the pool \(.*?\): ([\d.]+) \(([\d.]+) KB\), ([\d.]+) of them starting on 256 bytes, ([\d.]+) off 16")

draws = 0
root, fills, pool, rest_line = [], [], [], None
for line in open(sys.argv[1], encoding="utf-8", errors="replace"):
    m = DRAWS.search(line)
    if m and "fps" in line:
        draws = int(m.group(1))
        continue
    if draws < 500:
        continue
    m = ROOT.search(line)
    if m:
        root.append([float(x) for x in m.groups()[1:]])
        continue
    m = FILLS.search(line)
    if m:
        fills.append([float(x) for x in m.groups()])
        if rest_line is None:
            rest_line = line[line.index("fills out of the buffer"):][:900]
        m = POOL.search(line)
        if m:
            pool.append([float(x) for x in m.groups()])


def mean(rows, i):
    return statistics.fmean(r[i] for r in rows) if rows else float("nan")


print(f"world lines: {len(root)} root-constant lines, {len(fills)} fill lines")
names = ["bound", "again", "copies made", "their KB", "at the recording", "no buffer", "read past the size", "through a table of views", "where the card has the bytes"]
for i, n in enumerate(names):
    print(f"  {n:30s} {mean(root, i):10.1f}")
names = ["fills done on the card from B", "their KB", "left to the CPU", "pool fills on the processor", "their KB"]
for i, n in enumerate(names):
    print(f"  {n:30s} {mean(fills, i):10.1f}")
if pool:
    print(f"  root constants out of the pool {mean(pool, 0):10.1f} ({mean(pool, 1):.1f} KB), on 256 bytes {mean(pool, 2):.1f}, off 16 {mean(pool, 3):.1f}; {len(pool)} lines")
c, k = mean(root, 2), mean(root, 3)
f, fk = mean(fills, 0), mean(fills, 1)
print(f"copies not filled from B: {c - f:.1f} a frame, {k - fk:.1f} KB ({(k - fk) / max(c - f, 1e-9):.2f} KB each); from B {fk / max(f, 1e-9) * 1024:.0f} bytes each")
print("the fills line as it reads:", rest_line)
