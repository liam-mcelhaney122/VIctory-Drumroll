"""The lines of `VICTORY_CONSTANTS_IN_PLACE` / `VICTORY_CONSTANTS_READ_LENGTH` of a run, by set of
the run's VICTORY_AB switches (or for the whole world part without phases): views bound in the
buffer, and what stays a copy by where its bytes lie and by kind of bind, a frame (the mean of
the lines of the world in each set); the line of `VICTORY_CONSTANTS_TABLE` (the title's constants
tables over card memory of ours: views bound in it, the title's copies into it on the card and
left to the processor) where the run has it; then the largest places as the run wrote them out.

    python constplace_lines.py <run folder> [--draws 500] [--places 3]

Reads only.
"""
import argparse
import datetime
import re
import statistics
from pathlib import Path

ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
PHASE = re.compile(r"A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+), (\d+) draws a frame")
FRAME = re.compile(r"([\d.]+) ms/frame \(([\d.]+) preparing: copies ([\d.]+) ms ([\d.]+) MB.*?(\d+) draws/frame, dropped (\d+) without a host pipeline \((\d+) being made\)")
HEAD = re.compile(
    r"constants in place per frame \(VICTORY_CONSTANTS_IN_PLACE now ([^,]+), VICTORY_CONSTANTS_READ_LENGTH now (\w+)\): (\d+) views bound in the buffer where the title wrote them "
    r"\((\d+) in the pool, (\d+) in the fourth placeholder, (\d+) in the fifth; ([\d.]+) KB named, none copied, no fill\); left as copies: (\d+) binds, (\d+) copies made, "
    r"([\d.]+) KB copied, ([\d.]+) KB of them read by the programs at most; by where the bytes lie \(binds/copies made/KB copied/KB read at most\): \[(.*?)\]; why not in place: \[(.*?)\]"
)
ROOT = re.compile(r"constants as root views per frame.*?: (\d+) bound by draws, (\d+) of them a copy the list had already \((\d+) copies made, ([\d.]+) KB")
# `VICTORY_CONSTANTS_TABLE` (crate::consttable::line_text).
TABLE = re.compile(
    r"constants table per frame \(VICTORY_CONSTANTS_TABLE, (\d+) of (\d+) tables over card memory of ours\): ([\d.]+) views bound in it \(([\d.]+) root views, ([\d.]+) slots of the table of views; "
    r"([\d.]+) KB named, none copied, no fill\); ([\d.]+) views refused and copied out of card memory by the processor \[(.*?)\]; the title's copies into it: ([\d.]+) on the card at their place "
    r"\(([\d.]+) out of the title's buffer on the card, ([\d.]+) through upload memory; ([\d.]+) KB\), ([\d.]+) left to the processor at submission \(([\d.]+) KB\)"
)
TABLE_NAMES = [
    "views bound in it", "root views", "slots of the table of views", "KB named", "views refused", "copies on the card", "out of the title's buffer", "through upload memory", "KB copied on the card",
    "copies left to the processor", "KB left to the processor",
]
CELL = re.compile(r"(root|table|computed) (\d+)/(\d+)/([\d.]+)/([\d.]+)")
PLACES = "constants left as copies, the largest places since the last such line: "
TOTALS = ["bound in the buffer", "in the pool", "in the fourth", "in the fifth", "KB named", "copy binds", "copies made", "KB copied", "KB read at most"]


def stamp(text):
    m = STAMP.match(text)
    if not m:
        return None
    t = datetime.datetime.strptime(m.group(1)[:26], "%Y-%m-%dT%H:%M:%S.%f")
    return t.replace(tzinfo=datetime.timezone.utc).timestamp()


def cells(text):
    """`region: kind a/b/c/d, kind ...; region: ...` as {(region, kind): [binds, copies, KB, KB read]}."""
    out = {}
    for part in text.split("; "):
        region, _, rest = part.partition(": ")
        for kind, *figures in CELL.findall(rest):
            out[(region, kind)] = [float(f) for f in figures]
    return out


def reasons(text):
    out = {}
    for part in text.split(", "):
        m = re.match(r"(.*) (\d+)$", part.strip())
        if m:
            out[m.group(1)] = float(m.group(2))
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("run")
    ap.add_argument("--draws", type=int, default=500)
    ap.add_argument("--places", type=int, default=3, help="how many of the written-out blocks of largest places to show, from the last")
    a = ap.parse_args()
    phases, heads, frames, roots, places, tables = [], [], [], [], [], []
    draws = 0
    with open(Path(a.run) / "run.log", encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            text = ANSI.sub("", raw)
            at = stamp(text)
            if at is None:
                continue
            m = PHASE.search(text)
            if m:
                phases.append((at, int(m.group(2)), m.group(3), int(m.group(8))))
                continue
            m = FRAME.search(text)
            if m:
                draws = int(m.group(5))
                frames.append((at, draws, [float(m.group(i)) for i in (1, 2, 3, 4)], int(m.group(7))))
                continue
            m = HEAD.search(text)
            if m:
                heads.append((at, draws, m.group(1), m.group(2), [float(m.group(i)) for i in range(3, 12)], cells(m.group(12)), reasons(m.group(13))))
                continue
            m = ROOT.search(text)
            if m:
                roots.append((at, draws, [float(m.group(i)) for i in range(1, 5)]))
                continue
            m = TABLE.search(text)
            if m:
                figures = [float(m.group(i)) for i in (3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14)]
                tables.append((at, draws, figures, (int(m.group(1)), int(m.group(2))), m.group(8)))
                continue
            if PLACES in text:
                places.append((at, draws, text[text.index(PLACES) + len(PLACES):].strip()))

    def set_of(at):
        """The bits and names of the phase a line at `at` lies in (a second after its start to its end); None between."""
        for i, (end, bits, names, _) in enumerate(phases):
            begin = phases[i - 1][0] if i else end - 8.0
            if begin + 1.2 <= at <= end + 0.2:
                return bits, names
        return None

    def by_set(rows):
        out = {}
        for row in rows:
            if row[1] < a.draws:
                continue
            key = set_of(row[0]) if phases else (0, "the whole world part")
            if key is not None:
                out.setdefault(key, []).append(row)
        return out

    world = [f for f in frames if f[1] >= a.draws]
    print(f"{len(world)} frame lines of the world ({a.draws} draws a frame or more); with pipelines being made: {sum(1 for f in world if f[3])}")
    said = sorted({(h[2], h[3]) for h in heads if h[1] >= a.draws})
    print("the switches as the lines say them (in place, read length):", said)
    print()
    print("per set, the frame line (mean of its lines): ms a frame, preparing ms, copies to the card ms and MB")
    for (bits, names), rows in sorted(by_set(frames).items()):
        m = [statistics.fmean(r[2][i] for r in rows) for i in range(4)]
        print(f"  bits {bits} [{names}] {len(rows)} lines: {m[0]:.1f} ms a frame, {m[1]:.1f} preparing, copies {m[2]:.1f} ms {m[3]:.1f} MB")
    print()
    print("per set, constants as root views (the runtime's older line): bound, again, copies made, KB")
    for (bits, names), rows in sorted(by_set(roots).items()):
        m = [statistics.fmean(r[2][i] for r in rows) for i in range(4)]
        print(f"  bits {bits} [{names}] {len(rows)} lines: {m[0]:.0f} bound, {m[1]:.0f} again, {m[2]:.0f} copies made, {m[3]:.1f} KB")
    if tables:
        print()
        print("per set, the title's constants tables over card memory of ours (VICTORY_CONSTANTS_TABLE), a frame:")
        for (bits, names), rows in sorted(by_set(tables).items()):
            brought = sorted({r[3] for r in rows})
            print(f"  bits {bits} [{names}] {len(rows)} lines; tables brought (of how many), as the lines say: {brought}")
            for i, name in enumerate(TABLE_NAMES):
                print(f"    {name:30s} {statistics.fmean(r[2][i] for r in rows):10.2f}")
            why = sorted({r[4] for r in rows if r[4]})
            print(f"    refused, by why (the lines' own words): {why if why else 'none'}")
    for (bits, names), rows in sorted(by_set(heads).items()):
        print()
        print(f"bits {bits} [{names}]: {len(rows)} lines, a frame:")
        for i, name in enumerate(TOTALS):
            print(f"  {name:22s} {statistics.fmean(r[4][i] for r in rows):10.1f}")
        keys = sorted({k for r in rows for k in r[5]})
        table = []
        for key in keys:
            mean = [sum(r[5].get(key, [0, 0, 0, 0])[i] for r in rows) / len(rows) for i in range(4)]
            table.append((key, mean))
        print("  region      kind       binds   copies  KB copied  KB read at most")
        for (region, kind), mean in sorted(table, key=lambda t: -t[1][2]):
            print(f"  {region:11s} {kind:9s} {mean[0]:7.1f} {mean[1]:8.1f} {mean[2]:10.1f} {mean[3]:10.1f}")
        regions = sorted({k[0] for k in keys})
        print("  by region, all kinds:")
        for region in sorted(regions, key=lambda r: -sum(m[2] for (g, _), m in table if g == r)):
            total = [sum(m[i] for (g, _), m in table if g == region) for i in range(4)]
            print(f"  {region:11s} {'':9s} {total[0]:7.1f} {total[1]:8.1f} {total[2]:10.1f} {total[3]:10.1f}")
        why = sorted({k for r in rows for k in r[6]})
        print("  why not in place: " + ", ".join(f"{k} {sum(r[6].get(k, 0) for r in rows) / len(rows):.0f}" for k in why))
    print()
    shown = [p for p in places if p[1] >= a.draws]
    blocks = []
    for p in shown:
        if blocks and p[0] - blocks[-1][-1][0] < 0.5:
            blocks[-1].append(p)
        else:
            blocks.append([p])
    print(f"{len(blocks)} blocks of largest places written out in the world; the last {min(a.places, len(blocks))}:")
    for block in blocks[-a.places:]:
        print()
        for at, _, text in block:
            head, _, rest = text.partition("; [")
            print(f"  {head}")
            for place in rest.rstrip("]").split(" | "):
                print(f"      {place}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
