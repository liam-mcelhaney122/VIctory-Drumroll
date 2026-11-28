"""Per-second lines of a run joined to its A/B phases: the median over phases of each set of the
mean within the phase (its first second left out). Read-only.

    python -I by_set.py <run.log>
"""
import re
import statistics
import sys
from datetime import datetime

ESC = re.compile(r"\x1b\[[0-9;]*m")
WANT = {
    "frame ms": (r"ms/frame \(", r"([\d.]+) ms/frame"),
    "preparing ms": (r"preparing: copies", r"\(([\d.]+) preparing"),
    "copies to the card ms": (r"preparing: copies", r"preparing: copies ([\d.]+) ms"),
    "copies to the card MB": (r"preparing: copies", r"preparing: copies [\d.]+ ms ([\d.]+) MB"),
    "copying back ms": (r"copying back", r"; ([\d.]+) copying back"),
    "copying back MB": (r"copying back", r"copying back ([\d.]+) MB"),
    "title copies moved (no flight)": (r"no flight blocked", r"by destination: ([\d.]+) below 4 GiB, ([\d.]+) the tiled heap, ([\d.]+) the general heaps, ([\d.]+) above"),
    "card steps: fills, buffer copies, KB, refused and waited": (r"steps done on the card instead", r": ([\d.]+) fills, ([\d.]+) buffer copies, ([\d.]+) KB; ([\d.]+) submissions refused"),
    "relay: landing ms": (r"the relay per frame", r"was ([\d.]+) ms landing in all"),
    "relay: fetches ms": (r"the relay per frame", r"and ([\d.]+) ms for fetches"),
    "landed MB new": (r"landed per frame", r"with a new byte \(([\d.]+) MB\)"),
    "card copies: MB sent up, pieces compared, fetched, fetched MB": (r"per frame: [\d.]+ MB sent up", r"([\d.]+) MB sent up in [\d.]+ ranges, ([\d.]+) pieces compared on the card, ([\d.]+) of them fetched \(([\d.]+) MB\)"),
    "guard faults": (r"copies per frame:", r"(\d+) guard faults"),
    "write-watch MB checked": (r"copies per frame:", r"([\d.]+) MB checked"),
    "card-only kept for a lock": (r"kept off card-only", r"\(VICTORY_LAND_AT_LOCK\) ([\d.]+) a frame"),
}
phases = []
rows = []
for raw in open(sys.argv[1], encoding="utf-8", errors="replace"):
    line = ESC.sub("", raw)
    try:
        when = datetime.fromisoformat(line[:26])
    except ValueError:
        continue
    m = re.search(r"A/B phase (\d+) bits (\d+) on", line)
    if m:
        phases.append((when, int(m.group(2)), int(m.group(1))))
        continue
    for name, (key, pat) in WANT.items():
        if re.search(key, line):
            v = re.search(pat, line)
            if v:
                rows.append((when, name, [float(x) for x in v.groups()]))
by = {}
start = None
for end, bits, n in phases:
    if start is not None and n >= 2:
        inside = [r for r in rows if start < r[0] <= end]
        for name in WANT:
            vals = [r[2] for r in inside if r[1] == name][1:]
            if vals:
                mean = [statistics.mean(v[i] for v in vals) for i in range(len(vals[0]))]
                by.setdefault((bits, name), []).append(mean)
    start = end
for name in WANT:
    out = []
    for bits in sorted({b for b, _ in by}):
        got = by.get((bits, name))
        if got:
            med = [statistics.median(m[i] for m in got) for i in range(len(got[0]))]
            out.append(f"set {bits}: " + "/".join(f"{x:.2f}" for x in med) + f" ({len(got)} phases)")
    print(f"{name}: " + "; ".join(out))
