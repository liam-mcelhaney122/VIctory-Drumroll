"""The list census (VICTORY_LIST_CENSUS) over a film window: host lists on the title's threads and
the stream on our list threads, by method and by pass, as medians and means of the seconds.
Usage: python -I forms8.py <clean log> <from RFC3339> <to RFC3339> [pass ...]"""
import re
import sys
from collections import defaultdict
from datetime import datetime, timezone
from statistics import mean, median

log, start, end, passes = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4:]


def stamp(s):
    s = s.rstrip("Z")
    main, _, frac = s.partition(".")
    return datetime.fromisoformat(main).replace(tzinfo=timezone.utc).timestamp() + (float("0." + frac) if frac else 0.0)


t0, t1 = stamp(start), stamp(end)
vals = defaultdict(list)
n = 0
HEAD = r"(\d+) calls ([0-9.]+) ms in ([0-9.]+) lists \(kind 0 (\d+)/([0-9.]+) ms, kind 2 (\d+)/([0-9.]+) ms\)"
for line in open(log, encoding="utf-8", errors="replace"):
    if "list::forms: list calls per frame" not in line:
        continue
    t = stamp(line.split(" ", 1)[0])
    if not (t0 <= t < t1):
        continue
    n += 1
    # (A second with no host call prints "0 calls 0.00 ms in 0.0 lists stream, ...".)
    host_part, _, rest = re.split(r";? stream, list threads: ", line, maxsplit=1)[0], None, re.split(r";? stream, list threads: ", line, maxsplit=1)[1]
    stream_part, _, pass_part = rest.partition("; by pass: ")
    for side, text in (("host", host_part.split("title's threads: ", 1)[1]), ("stream", stream_part)):
        m = re.match(HEAD, text)
        if m is None:
            m0 = re.match(r"(\d+) calls ([0-9.]+) ms in ([0-9.]+) lists", text)
            for k, v in zip(["calls", "ms", "lists", "k0calls", "k0ms", "k2calls", "k2ms"], list(m0.groups()) + ["0"] * 4):
                vals[f"{side} {k}"].append(float(v))
            continue
        for k, v in zip(["calls", "ms", "lists", "k0calls", "k0ms", "k2calls", "k2ms"], m.groups()):
            vals[f"{side} {k}"].append(float(v))
        methods = text.split("by method: ", 1)[1] if "by method: " in text else ""
        seen = set()
        for mm in re.finditer(r"([a-z_0-9]+) (\d+) ([0-9.]+) ms (\d+) ns", methods):
            vals[f"{side} {mm.group(1)} calls"].append(float(mm.group(2)))
            vals[f"{side} {mm.group(1)} ms"].append(float(mm.group(3)))
            seen.add(mm.group(1))
    for mm in re.finditer(r"title\+(0x[0-9a-f]+) host (\d+)/([0-9.]+) ms stream (\d+)/([0-9.]+) ms", pass_part):
        if mm.group(1) in passes or not passes:
            vals[f"pass {mm.group(1)} host calls"].append(float(mm.group(2)))
            vals[f"pass {mm.group(1)} host ms"].append(float(mm.group(3)))
            vals[f"pass {mm.group(1)} stream calls"].append(float(mm.group(4)))
            vals[f"pass {mm.group(1)} stream ms"].append(float(mm.group(5)))
    m = re.search(r"lists replayed by list threads ([0-9.]+), host lists at submission ([0-9.]+), left out without a recording ([0-9.]+)", pass_part)
    if m:
        for k, v in zip(["replayed", "host at submission", "left out"], m.groups()):
            vals[k].append(float(v))
print(f"{n} lines")
for k, v in vals.items():
    # A method or pass missing from a line's list (outside its top) is not counted as 0 here.
    print(f"  {k:>40} | mean {mean(v):10.2f} median {median(v):10.2f} lines {len(v)}")
