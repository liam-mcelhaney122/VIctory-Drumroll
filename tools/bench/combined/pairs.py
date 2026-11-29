"""Means and medians of "name value" pieces of a per-second line kind over a film window, for lines
whose names hold digits (regions like x948a00000-gfx-wc) or whose lists vary in length.
Usage: python -I pairs.py <clean log> <from RFC3339> <to RFC3339> <substring>
The body after the first ": " is cut at commas, semicolons and colons; a piece "words N" (or
"words=N") gives the name "words" the value N; a name missing in a line counts 0 there. A mean
here is a mean of seconds, not of frames."""
import re
import sys
from collections import defaultdict
from datetime import datetime, timezone
from statistics import mean, median

log, start, end, needle = sys.argv[1:5]


def stamp(s):
    s = s.rstrip("Z")
    main, _, frac = s.partition(".")
    return datetime.fromisoformat(main).replace(tzinfo=timezone.utc).timestamp() + (float("0." + frac) if frac else 0.0)


t0, t1 = stamp(start), stamp(end)
PIECE = re.compile(r"^(.*?[^\d\s])[ =](-?\d+(?:\.\d+)?)$")
rows = []
for line in open(log, encoding="utf-8", errors="replace"):
    if not line.startswith("2026") or needle not in line:
        continue
    head, _, rest = line.rstrip("\n").partition(" ")
    try:
        t = stamp(head)
    except ValueError:
        continue
    if not (t0 <= t < t1):
        continue
    body = rest.split(": ", 1)[1] if ": " in rest else rest
    found = {}
    prefix = ""
    for raw in re.split(r"[,;]", body):
        # A piece "by region: res-pool 191" keeps its heading "by region" for the name.
        if ":" in raw:
            heading, _, raw = raw.rpartition(":")
            prefix = heading.strip().split("(")[0].strip()[-30:] + ": "
        piece = raw.strip().strip("()").strip()
        m = PIECE.match(piece)
        if m:
            found[prefix + m.group(1).strip()] = float(m.group(2))
    rows.append(found)
print(f"{len(rows)} lines")
names = []
for r in rows:
    for k in r:
        if k not in names:
            names.append(k)
for k in names:
    vals = [r.get(k, 0.0) for r in rows]
    print(f"  {k[-80:]:>80} | mean {mean(vals):12.3f} median {median(vals):12.3f}")
