"""Means and medians of every number of a per-second line kind over a film window.
Usage: python -I linestats.py <clean log> <from RFC3339> <to RFC3339> <substring> [substring ...]
For each line holding every substring with a stamp in [from, to): its numbers are put in their
positions by the line's form (the text with numbers replaced by '#'); for the commonest form each
number is printed with the words before it, its mean and median over the lines, and the first and
last value. Lines of other forms are counted and their numbers left out (printed if --all-forms).
A per-frame line's mean here is a mean of seconds, not of frames (a second of few frames weighs as
much as one of many)."""
import re
import sys
from collections import Counter, defaultdict
from datetime import datetime, timezone
from statistics import mean, median

args = sys.argv[1:]
all_forms = "--all-forms" in args
args = [a for a in args if a != "--all-forms"]
log, start, end, needles = args[0], args[1], args[2], args[3:]
NUM = re.compile(r"-?\d+(?:\.\d+)?")


def stamp(s):
    s = s.rstrip("Z")
    main, _, frac = s.partition(".")
    t = datetime.fromisoformat(main).replace(tzinfo=timezone.utc).timestamp()
    return t + (float("0." + frac) if frac else 0.0)


t0, t1 = stamp(start), stamp(end)
forms = defaultdict(list)
for line in open(log, encoding="utf-8", errors="replace"):
    if not line.startswith("2026") or not all(n in line for n in needles):
        continue
    head, _, rest = line.rstrip("\n").partition(" ")
    try:
        t = stamp(head)
    except ValueError:
        continue
    if not (t0 <= t < t1):
        continue
    body = rest.split(": ", 1)[1] if ": " in rest else rest
    forms[NUM.sub("#", body)].append((t, [float(x) for x in NUM.findall(body)], body))
if not forms:
    print("no line")
    sys.exit(1)
ranked = sorted(forms.items(), key=lambda kv: -len(kv[1]))
for k, (form, rows) in enumerate(ranked if all_forms else ranked[:1]):
    print(f"form {k}: {len(rows)} lines, {datetime.fromtimestamp(rows[0][0], timezone.utc):%H:%M:%S} to {datetime.fromtimestamp(rows[-1][0], timezone.utc):%H:%M:%S}")
    parts = form.split("#")
    for i in range(len(rows[0][1])):
        # (The log names a number by the words after it, "12 asked", or before it, "asked=12".)
        before = re.sub(r"\s+", " ", parts[i])[-28:]
        after = re.sub(r"\s+", " ", parts[i + 1])[:52]
        vals = [r[1][i] for r in rows]
        print(f"  [{i:3}] {before!s:>28} # {after!s:<52} | mean {mean(vals):12.3f} median {median(vals):12.3f} first {vals[0]:g} last {vals[-1]:g}")
if len(ranked) > 1 and not all_forms:
    print(f"other forms: {sum(len(r) for _, r in ranked[1:])} lines in {len(ranked) - 1} forms")
