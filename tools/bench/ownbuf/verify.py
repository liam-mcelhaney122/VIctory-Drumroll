"""The verifier's lines of a run by A/B set: KB read back and KB that differ, per part, summed over
the lines of each set's phases (a line within a second of a phase's start is left out).

    python verify.py <bench folder of the run> [--lines]      (--lines: every line with a difference
                                                               in the pool or the material heap)
"""
import datetime
import re
import sys
from pathlib import Path

folder = Path(sys.argv[1])
ansi = re.compile(r"\x1b\[[0-9;]*m")
stamp = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
phase = re.compile(r"A/B phase (\d+) bits (\d+) on \[([^\]]*)\]")
part = re.compile(r"([a-z0-9 ]+): ([\d.]+) KB read back, ([\d.]+) KB differ")


def when(line):
    m = stamp.match(line)
    return datetime.datetime.fromisoformat(m.group(1)[:26]).timestamp() if m else None


phases, lines, made = [], [], None
with open(folder / "run.log", encoding="utf-8", errors="replace") as f:
    for raw in f:
        line = ansi.sub("", raw)
        t = when(line)
        if t is None:
            continue
        if made is None and "own buffer (VICTORY_OWN_BUFFER=1)" in line:
            made = t
        m = phase.search(line)
        if m:
            phases.append((t, int(m.group(1)), int(m.group(2)), m.group(3)))
        if "own buffer verify" in line:
            body = line.split("is a fault):", 1)[-1]
            lines.append((t, {m.group(1).strip(): (float(m.group(2)), float(m.group(3))) for m in part.finditer(body)}))


def of(t):
    """The phase a line logged at t belongs to: (number, bits, names), or None near a start."""
    before = None
    for end, n, bits, names in phases:
        if t <= end:
            start = before if before is not None else end - 8
            return None if t - start < 1.0 else (n, bits, names)
        before = end
    return None


sets = {}
for t, parts in lines:
    p = of(t)
    if p is None:
        continue
    s = sets.setdefault(p[1], {"names": p[2], "n": 0, "parts": {}})
    s["n"] += 1
    for k, (read, differ) in parts.items():
        a = s["parts"].setdefault(k, [0.0, 0.0, 0])
        a[0] += read
        a[1] += differ
        a[2] += differ > 0
    if "--lines" in sys.argv and any(parts.get(k, (0, 0))[1] > 0 for k in ("pool", "the material heap", "heap", "material heap")):
        print(f"  {t - made:6.1f} s  phase {p[0]} bits {p[1]}: " + "; ".join(f"{k} {v[1]:.3f} of {v[0]:.1f} KB" for k, v in parts.items() if v[1] > 0))
names = sorted({k for s in sets.values() for k in s["parts"]})
print("KB that differ (lines with a difference / lines) per part, summed over the set's lines; read back in MB")
for bits in sorted(sets):
    s = sets[bits]
    print(f"set {bits:2d} [{s['names']}] {s['n']} lines")
    for k in names:
        if k in s["parts"]:
            read, differ, n = s["parts"][k]
            print(f"      {k:18s} {differ:10.3f} KB differ in {n:3d} lines; {read / 1024:8.1f} MB read back")
