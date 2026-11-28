"""By VICTORY_AB set (the mode of the last fence-wait line before each line), in the world (after
--after seconds since the first line): the card's busy share by our clock and the submitting
thread's steps. Reads only.

    python read_more.py <cleaned run.log> [--after 110]
"""
import re
import statistics
import sys
from datetime import datetime

log = sys.argv[1]
after = float(sys.argv[sys.argv.index("--after") + 1]) if "--after" in sys.argv else 110.0
stamp = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
fence = re.compile(r"fence wait per frame \(VICTORY_FENCE_WAIT (on|off)\)")
busy = re.compile(r"the card about (\d+)% busy by this count")
steps = re.compile(r"preparing per frame, the submitting thread: ([\d.]+) ms asking the write watch.*?, ([\d.]+) putting the title's bytes under flights' writes, ([\d.]+) in the lists' steps")
t0, mode = None, None
rows = {"on": {"busy": [], "ask": [], "under": [], "steps": []}, "off": {"busy": [], "ask": [], "under": [], "steps": []}}
for text in open(log, encoding="utf-8", errors="replace"):
    m = stamp.match(text)
    if not m:
        continue
    t = datetime.fromisoformat(m.group(1)).timestamp()
    t0 = t0 or t
    if (f := fence.search(text)):
        mode = f.group(1)
    if mode is None or t - t0 < after:
        continue
    if (b := busy.search(text)):
        rows[mode]["busy"].append(float(b.group(1)))
    if (s := steps.search(text)):
        rows[mode]["ask"].append(float(s.group(1)))
        rows[mode]["under"].append(float(s.group(2)))
        rows[mode]["steps"].append(float(s.group(3)))
for m, r in rows.items():
    print(m, ", ".join(f"{k} median {statistics.median(v):.1f} ({len(v)} lines)" for k, v in r.items() if v))
