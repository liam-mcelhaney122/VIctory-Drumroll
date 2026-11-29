"""Run 9's places and fill checks, read from a run's log (streamed, one pass): the sums of every
difference figure over all lines, and whether the cases line appeared. Exit 0 if every difference
is 0 and there is no cases line, 1 if not, 2 if no check line was found at all.

    python -I checks9.py <run.log>

Places check (viewplace.rs, "view places per frame ..."): "check: N compared, N bytes differed,
N twins differed, N another resource, N not made the old way". Fill check (tablesfill.rs, "tables at
fill per frame ..."): "check: fills N (N slots), bytes N, resource N, not made N; binds N, records N"
(binds is the number compared; records are differences). Cases line (viewplace.rs): "view places:
the checks' differences by case since the start", printed only when a case exists."""
import re
import sys

ESC = re.compile(r"\x1b\[[0-9;]*m")
PLACES = re.compile(r"check: ([0-9.]+) compared, ([0-9.]+) bytes differed, ([0-9.]+) twins differed, ([0-9.]+) another resource, ([0-9.]+) not made the old way")
FILL = re.compile(r"check: fills ([0-9.]+) \(([0-9.]+) slots\), bytes ([0-9.]+), resource ([0-9.]+), not made ([0-9.]+); binds ([0-9.]+), records ([0-9.]+)")
CASES = "view places: the checks' differences by case since the start"

places = [0.0] * 5
fill = [0.0] * 7
lines = {"places": 0, "fill": 0, "places_bad": 0, "fill_bad": 0}
cases = []
with open(sys.argv[1], encoding="utf-8", errors="replace") as log:
    for raw in log:
        if "check: " not in raw and CASES not in raw:
            continue
        line = ESC.sub("", raw)
        if CASES in line:
            cases.append(line.strip()[:600])
            continue
        if "view places per frame" in line and (m := PLACES.search(line)):
            v = [float(x) for x in m.groups()]
            places = [a + b for a, b in zip(places, v)]
            lines["places"] += 1
            lines["places_bad"] += any(x > 0 for x in v[1:])
        elif "tables at fill per frame" in line and (m := FILL.search(line)):
            v = [float(x) for x in m.groups()]
            fill = [a + b for a, b in zip(fill, v)]
            lines["fill"] += 1
            lines["fill_bad"] += any(v[i] > 0 for i in (2, 3, 4, 6))
print(f"places check: {lines['places']} lines, {lines['places_bad']} with a difference; summed a frame over the lines: compared {places[0]:.1f}, bytes {places[1]:.1f}, twins {places[2]:.1f}, another resource {places[3]:.1f}, not made the old way {places[4]:.1f}")
print(f"fill check: {lines['fill']} lines, {lines['fill_bad']} with a difference; summed: fills {fill[0]:.0f} ({fill[1]:.0f} slots), bytes {fill[2]:.0f}, resource {fill[3]:.0f}, not made {fill[4]:.0f}, binds {fill[5]:.0f}, records {fill[6]:.0f}")
print(f"cases lines: {len(cases)}" + (f"; the last: {cases[-1]}" if cases else ""))
if lines["places"] == 0 or lines["fill"] == 0:
    sys.exit(2)
sys.exit(0 if lines["places_bad"] == 0 and lines["fill_bad"] == 0 and not cases else 1)
