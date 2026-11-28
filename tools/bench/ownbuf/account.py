"""The owned buffer's account lines (`own buffer account [section] per frame (...): key=a/b/c; ...`)
added up by A/B set: for each section and key the mean over the lines of each set's phases in the
world (a line within a second of a phase's start is left out; a key a line does not name counts as
0 there). Without A/B phases: over all lines from `--from` seconds of the log on. Reads only.

    python account.py <bench folder of the run> [--world 1000] [--top 14] [--from 0]
"""
import datetime
import re
import sys
from pathlib import Path

folder = Path(sys.argv[1])


def opt(name, default):
    return float(sys.argv[sys.argv.index(name) + 1]) if name in sys.argv else default


world, top, start_at = opt("--world", 1000.0), int(opt("--top", 14)), opt("--from", 0.0)
ansi = re.compile(r"\x1b\[[0-9;]*m")
stamp = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
phase = re.compile(r"A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+), (\d+) draws a frame")
account = re.compile(r"own buffer account \[(\w+)\] per frame \(([^)]*)\): (.*)$")


def when(line):
    m = stamp.match(line)
    return datetime.datetime.fromisoformat(m.group(1)[:26]).timestamp() if m else None


phases, lines, what, first = [], [], {}, None
with open(folder / "run.log", encoding="utf-8", errors="replace") as f:
    for raw in f:
        line = ansi.sub("", raw).rstrip()
        t = when(line)
        if t is None:
            continue
        first = first if first is not None else t
        m = phase.search(line)
        if m:
            phases.append((t, int(m.group(2)), m.group(3), float(m.group(8))))
            continue
        m = account.search(line)
        if m:
            what[m.group(1)] = m.group(2)
            pairs = {}
            for pair in m.group(3).split("; "):
                if "=" in pair:
                    k, v = pair.split("=", 1)
                    pairs[k] = [float(x) for x in v.split("/")]
            lines.append((t, m.group(1), pairs))

# (set, names) -> list of (start, end)
spans = {}
before = None
for end, bits, names, draws in phases:
    begin = before if before is not None else end - 8
    before = end
    if draws >= world:
        spans.setdefault((bits, names), []).append((begin + 1.0, end))
if not phases and first is not None:
    spans[(0, "no A/B")] = [(first + start_at, float("inf"))]

sections = []
for _, s, _ in lines:
    if s not in sections:
        sections.append(s)
sets = sorted(spans)
for section in sections:
    print(f"\n[{section}] {what[section]}")
    table, counts = {}, []
    for i, key in enumerate(sets):
        mine = [p for t, s, p in lines if s == section and any(a <= t <= b for a, b in spans[key])]
        counts.append(len(mine))
        for pairs in mine:
            for k, v in pairs.items():
                row = table.setdefault(k, [None] * len(sets))
                row[i] = [x + y for x, y in zip(row[i], v)] if row[i] else list(v)
    for k, row in table.items():
        table[k] = [[x / max(counts[i], 1) for x in cell] if cell else None for i, cell in enumerate(row)]
    head = "    " + " " * 46 + "".join(f"| set {bits} [{names or 'all off'}] ({counts[i]} lines) ".ljust(40) for i, (bits, names) in enumerate(sets))
    print(head)

    def weight(row):
        # The second value (bytes) where there is one, else the first; the largest over the sets.
        return max((cell[1] if len(cell) > 1 else cell[0]) for cell in row if cell)

    ordered = sorted(table.items(), key=lambda kv: -weight(kv[1]))
    for k, row in ordered[:top]:
        cells = "".join(("| " + ("/".join(f"{x:.2f}" for x in cell) if cell else "-")).ljust(40) for cell in row)
        print(f"    {k:46s}{cells}")
    width = max((len(cell) for row in table.values() for cell in row if cell), default=0)

    def summed(rows):
        return [[sum(row[i][j] for row in rows if row[i]) for j in range(width)] for i in range(len(sets))]

    if len(ordered) > top:
        cells = "".join(("| " + "/".join(f"{x:.2f}" for x in cell)).ljust(40) for cell in summed([row for _, row in ordered[top:]]))
        print(f"    {'(the other ' + str(len(ordered) - top) + ' keys)':46s}{cells}")
    total = summed(list(table.values())) if table else []
    if total:
        cells = "".join(("| " + "/".join(f"{x:.2f}" for x in cell)).ljust(40) for cell in total)
        print(f"    {'(all keys)':46s}{cells}")
