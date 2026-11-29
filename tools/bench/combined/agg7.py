"""Aggregates run 7's per-second lines between the world and the close (film seconds by the world line).
Usage: python -I agg7.py <clean log> <world RFC3339> <close RFC3339>"""
import re
import sys
from collections import defaultdict
from datetime import datetime
from statistics import median

log, world, close = sys.argv[1], sys.argv[2], sys.argv[3]
T = lambda s: datetime.fromisoformat(s.rstrip("Z").split(".")[0] + "+00:00").timestamp() + (float("0." + s.rstrip("Z").split(".")[1]) if "." in s else 0)
w0, c0 = T(world), T(close)
num = r"([0-9.]+)"
fill = defaultdict(list)
check = defaultdict(float)
places = defaultdict(float)
lag = [0, 0, 0, 0]
lagms = []
passes = defaultdict(lambda: [0.0, 0.0, 0])
census = defaultdict(list)
fence = defaultdict(list)
nottake = defaultdict(list)
land = defaultdict(list)
n_lines = defaultdict(int)
pool_last = None
for line in open(log, encoding="utf-8", errors="replace"):
    stamp = line.split(" ", 1)[0]
    if not stamp.startswith("2026"):
        continue
    try:
        t = T(stamp)
    except ValueError:
        continue
    if "pool" in line and "refused" in line and "since the start" in line:
        pool_last = line.strip()
    if t < w0 or t >= c0:
        continue
    film = t - w0
    if "tablesfill: tables at fill per frame" in line:
        n_lines["fill"] += 1
        m = re.search(r"fills (\d+).*slots named (\d+), written from a place (\d+).*not written: constant (\d+), not ours (\d+), no place (\d+), place of another epoch (\d+), claimed by a list (\d+).*?; ([0-9.]+) ms of the title's threads in the fill; binds (\d+), bound as filled (\d+) \((\d+) entries made ready\), ([0-9.]+) ms in those binds; fell back: not filled (\d+), constants through the table (\d+), picked by index (\d+), moved since the fill (\d+), no place (\d+), place stale (\d+), not ours (\d+), changed since the fill (\d+), heap (\d+); check: fills (\d+) \((\d+) slots\), bytes (\d+), resource (\d+), not made (\d+); binds (\d+), records (\d+)", line)
        if m:
            names = ["fills", "slots", "from_place", "constant", "not_ours", "no_place", "other_epoch", "claimed", "fill_ms", "binds", "bound_filled", "entries_ready", "bind_ms", "fb_not_filled", "fb_constants", "fb_index", "fb_moved", "fb_no_place", "fb_stale", "fb_not_ours", "fb_changed", "fb_heap", "ck_fills", "ck_slots", "ck_bytes", "ck_resource", "ck_not_made", "ck_binds", "ck_records"]
            for k, v in zip(names, m.groups()):
                fill[k].append((film, float(v)))
                if k.startswith("ck_"):
                    check[k] += float(v)
    elif "viewplace: view places per frame" in line:
        m = re.search(r"(\d+) makings asked, (\d+) served by a copy, (\d+) made and placed; missed: (\d+) empty cell, (\d+) the same view at another epoch, (\d+) another view in the cell.*check: ([0-9.]+) compared, ([0-9.]+) bytes differed, ([0-9.]+) twins differed, ([0-9.]+) another resource, ([0-9.]+) not made", line)
        if m:
            n_lines["places"] += 1
            for k, v in zip(["asked", "served", "made", "empty", "epoch", "another", "ck_compared", "ck_bytes", "ck_twins", "ck_resource", "ck_not_made"], m.groups()):
                places[k] += float(v)
    elif "ownheap::check: own heap check" in line:
        m = re.search(r"further on than at their preparation: (\d+) / (\d+) / (\d+) / (\d+), ([0-9.]+) ms a submission, ([0-9.]+) ms the most", line)
        if m:
            for i in range(4):
                lag[i] += int(m.group(i + 1))
            lagms.append(float(m.group(6)))
        m = re.search(r"rooms taken again IN THE WINDOW ([0-9.]+)", line)
        if m:
            census["rooms_again"].append(float(m.group(1)))
        m = re.search(r"locks of pool buffers per frame IN THE WINDOW \(a submission that read the buffer had not run\): ([0-9.]+) rotating, ([0-9.]+) plain", line)
        if m:
            census["locks_rot"].append(float(m.group(1)))
            census["locks_plain"].append(float(m.group(2)))
    elif "own heap, what the pool did NOT take" in line:
        vals = re.findall(r"\) ([0-9.]+) \(([0-9.]+), ([0-9.]+)\)", line)
        m = re.findall(r"([0-9.]+) \(([0-9.]+), ([0-9.]+)\)", line)
        for i, (a, b, c) in enumerate(m):
            nottake[i].append((float(a), float(c)))
    elif "list::forms: list calls per frame" in line:
        n_lines["census"] += 1
        m = re.search(r"list threads: ([0-9.]+) calls ([0-9.]+) ms in ([0-9.]+) lists \(kind 0 (\d+)/([0-9.]+) ms, kind 2 (\d+)/([0-9.]+) ms", line)
        if m:
            for k, v in zip(["calls", "ms", "lists", "k0calls", "k0ms", "k2calls", "k2ms"], m.groups()):
                census[k].append(float(v))
        bypass = line.split("by pass: ", 1)[1].split("; lists replayed", 1)[0] if "by pass: " in line else ""
        for part in bypass.split(", "):
            m = re.match(r"(\S+) host (\d+)/([0-9.]+) ms stream (\d+)/([0-9.]+) ms", part.strip())
            if m:
                p = passes[m.group(1)]
                p[0] += float(m.group(4))
                p[1] += float(m.group(5))
                p[2] += 1
    elif "fencewait: fence wait per frame" in line:
        m = re.search(r"waited for the fence: ([0-9.]+) calls, ([0-9.]+) waits, ([0-9.]+) seen met, (\d+) us mean, (\d+) us worst", line)
        if m:
            for k, v in zip(["calls", "waits", "met", "mean_us", "worst_us"], m.groups()):
                fence[k].append(float(v))
        m = re.search(r"timeouts ([0-9.]+)", line)
        if m:
            fence["timeouts"].append(float(m.group(1)))
    elif "landread: landed only where read" in line:
        m = re.search(r"read ([0-9.]+) KB; left on the card ([0-9.]+) KB card-only, ([0-9.]+) KB written once, ([0-9.]+) KB unknown.*census hits on marked pages ([0-9.]+) reads, ([0-9.]+) writes; by instruction since the start: (.*)$", line)
        if m:
            for k, v in zip(["unread_kb", "left_co", "left_wo", "left_unk", "hits_r", "hits_w"], m.groups()[:6]):
                land[k].append(float(v))
            land["last_by_instr"] = m.group(7)

def med(xs):
    return median(xs) if xs else float("nan")

print("lines:", dict(n_lines))
print("== tables at fill (medians of per-frame lines over the film to the close; check sums of per-frame values)")
for k, v in fill.items():
    if not k.startswith("ck_"):
        print(f"  {k:14s} median {med([x for _, x in v]):10.2f}   mean {sum(x for _, x in v) / len(v):10.2f}")
print("  check sums (per-frame values added over lines):", {k: round(v, 2) for k, v in check.items()})
print("== view places (mean of lines)")
for k, v in places.items():
    print(f"  {k:12s} {v / max(n_lines['places'], 1):10.2f}" + ("   sum " + str(round(v, 2)) if k.startswith("ck_") else ""))
print("== own heap lag (counts summed over lines): 0/1/2/3+ =", lag, "worst ms a submission", max(lagms) if lagms else None)
for k in ("rooms_again", "locks_rot", "locks_plain"):
    print(f"  {k}: max {max(census[k]) if census[k] else None}, mean {sum(census[k]) / len(census[k]) if census[k] else None}")
print("== what the pool did not take (mean refreshes a frame, KB copied a frame) by class")
for i, v in sorted(nottake.items()):
    print(f"  class {i}: refreshes {sum(a for a, _ in v) / len(v):.1f}, KB copied {sum(c for _, c in v) / len(v):.1f}")
print("== list census (means of lines)")
for k in ("calls", "ms", "lists", "k0calls", "k0ms", "k2calls", "k2ms"):
    if census[k]:
        print(f"  {k}: {sum(census[k]) / len(census[k]):.2f}")
lines = n_lines["census"] or 1
tot_calls = sum(census["calls"]) / lines if census["calls"] else 0
print(f"  passes ranked by summed stream ms (sum over lines / {lines} lines; lines where a pass is outside the top 12 count 0):")
for name, (calls, ms, seen) in sorted(passes.items(), key=lambda kv: -kv[1][1])[:16]:
    print(f"    {name:18s} calls {calls / lines:8.1f} ({100 * calls / lines / tot_calls:5.1f} % of calls)  ms {ms / lines:7.2f}  in top 12 in {seen} lines")
print("== fence waits (means of lines)")
for k, v in fence.items():
    print(f"  {k}: mean {sum(v) / len(v):.2f}, max {max(v):.2f}")
print("== land read check")
for k, v in land.items():
    if k != "last_by_instr":
        print(f"  {k}: mean {sum(v) / len(v):.2f}, max {max(v):.2f}")
print("  by instruction since the start (last line):", land.get("last_by_instr"))
print("== pool totals since the start (last line of the run):", (pool_last or "")[:1500])
