"""Per timeline window (timeline.<s>.json): the waits and spans re_notes/heaplocks.md 5 (2) names, and
the indirect stage spans on the list threads, per frame. Reads only.

    python -I tl_heapwaits.py <timeline.N.json>...
"""
import json
import sys
from collections import defaultdict

for path in sys.argv[1:]:
    data = json.load(open(path, encoding="utf-8"))
    events = data["traceEvents"] if isinstance(data, dict) else data
    names = {}
    for e in events:
        if e.get("ph") == "M" and e.get("name") == "thread_name":
            names[e.get("tid")] = e.get("args", {}).get("name", "")
    ends = sorted(e["ts"] for e in events if e.get("ph") in ("i", "I", "R") and e.get("name") == "a frame ends")
    if len(ends) < 2:
        print(path, "no frame ends")
        continue
    t0, t1, frames = ends[0], ends[-1], len(ends) - 1
    title = lambda tid: "+0x2215ea1" in names.get(tid, "")
    lists = lambda tid: names.get(tid, "").startswith("victory-list-")
    sums = defaultdict(float)
    for e in events:
        if e.get("ph") != "X":
            continue
        a, b = max(e.get("ts", 0), t0), min(e.get("ts", 0) + e.get("dur", 0), t1)
        if b <= a:
            continue
        dur = (b - a) / 1000.0  # clipped to the window's frames
        tid, name, cat = e.get("tid"), e.get("name", ""), e.get("cat", "")
        if cat == "wait":
            at = e.get("args", {}).get("at", "")
            first = at.split(" < ")[0]
            if "descriptor::host::HostHeap::mirror" in first and "copy_simple" in at and title(tid):
                sums["title threads: stripe lock in mirror under the device's copies"] += dur
            if "descriptor::host::HostHeap::queue_texture" in first:
                sums["all threads: queue_texture"] += dur
                if title(tid):
                    sums["title threads: queue_texture"] += dur
            if lists(tid) and any(f"descriptor::host::HostHeap::{k}" in first for k in ("queue_texture", "texture_slot", "tabled_in", "texture_news")):
                sums["list threads: at the texture queue"] += dur
            if "descriptor::view_at" in first:
                sums["all threads: views table lock (view_at)"] += dur
            if "title+0x43c3d5d < title+0x23cf4f2" in at:
                sums["render thread waits for its workers"] += dur
        elif name in ("descriptors copied by the device, one range",) and title(tid):
            sums["title threads: " + name] += dur
        elif name in ("the heap pass: textures", "indirect: the bind", "indirect: the clamp", "indirect: the host's ExecuteIndirect", "a long list call"):
            sums[name] += dur
    print(f"{path.rsplit(chr(92), 1)[-1].rsplit('/', 1)[-1]}: {frames} frames, {(t1 - t0) / 1000 / frames:.1f} ms a frame")
    for k in sorted(sums):
        print(f"   {sums[k] / frames:8.2f} ms a frame  {k}")
