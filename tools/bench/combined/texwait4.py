"""The texture queue line (VICTORY_TEXWAIT=1) of a run: medians by A/B phase bits (quiet phases'
inner seconds or all), sums of the flip counts, and the per-second series in given film windows.
    python -I texwait4.py <run folder> [--around 98,157,165,177] [--width 6]"""
import argparse
import datetime
import re
import statistics
from collections import defaultdict
from pathlib import Path

ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
WORLD = re.compile(r"the first frame of 500 draws or more: frames")
PHASE = re.compile(r"A/B phase (\d+) bits (\d+) on")
T = re.compile(
    r"\(VICTORY_TEXWAIT=1\): (\d+) slots; due now: (\d+) never looked at, (\d+) memory away at the last look, (\d+) uploaded in part, (\d+) uploaded whole for a look again; "
    r"not due: (\d+) never looked at \((\d+) held for room.*?\), (\d+) memory away, (\d+) in part, (\d+) uploaded whole for a look again; the oldest not shown whole has waited (\d+) ms due, (\d+) ms not due; "
    r"slots shown late: (\d+) new to the slot, (\d+) a sharper level, (\d+) of them with their upload run; uploads (\d+) whole (\d+) in part (\d+) MB, of slots that waited for memory (\d+) told by the mapping (\d+) found by a look; "
    r"(\d+) passes, stopped at the bytes (\d+), the time (\d+), the commit guard or staging (\d+); (\d+) refused for room; made after the upload: (\d+) at a pass \((\d+) ms from the asking\), (\d+) at the landing \((\d+) ms\), (\d+) by the uploads ahead \((\d+) ms\); VICTORY_FLIP_AT_LANDING (on|off)")
NAMES = ["slots", "due_new", "due_away", "due_partly", "due_recheck", "later_new", "held", "later_away", "later_partly", "later_recheck",
         "oldest_due_ms", "oldest_later_ms", "late_new", "late_sharper", "late_ready", "up_whole", "up_partly", "up_mb", "up_told", "up_looked",
         "passes", "stop_bytes", "stop_time", "stop_guard", "refused_room", "flip_pass", "flip_pass_ms", "flip_landing", "flip_landing_ms", "flip_ahead", "flip_ahead_ms"]


def when(line):
    m = STAMP.match(line)
    return datetime.datetime.fromisoformat(m.group(1)).replace(tzinfo=datetime.timezone.utc).timestamp() if m else None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("run")
    ap.add_argument("--around", default="98,157,165,177")
    ap.add_argument("--width", type=float, default=6.0)
    a = ap.parse_args()
    rows, phases, world, prev = [], [], None, None
    with open(Path(a.run) / "run.log", "rb") as fh:
        for raw in fh:
            line = ANSI.sub("", raw.decode("utf-8", "replace"))
            t = when(line)
            if t is None:
                continue
            if world is None and WORLD.search(line):
                world = t
            if m := PHASE.search(line):
                phases.append((int(m.group(1)), int(m.group(2)), prev if prev else t - 8, t))
                prev = t
            if m := T.search(line):
                rows.append((t, dict(zip(NAMES, (int(x) for x in m.groups()[:-1]))), m.groups()[-1]))
    film = lambda t: t - world
    bits_of = lambda t: next((b for n, b, s, e in phases if s + 1.0 <= t - 1.0 and t <= e), None)
    print(f"{len(rows)} lines")
    by = defaultdict(list)
    for t, r, flip in rows:
        b = bits_of(t)
        if b is not None and world and t >= world:
            by[b].append((r, flip))
    keys = ["slots", "due_new", "due_away", "due_partly", "due_recheck", "later_new", "later_away", "later_partly", "later_recheck", "held",
            "oldest_due_ms", "late_new", "late_sharper", "late_ready", "up_whole", "up_partly", "up_mb", "stop_bytes", "stop_time", "stop_guard", "refused_room"]
    print("world seconds by phase bits, medians (flip counts summed, their ms as count-weighted means):")
    for b in sorted(by):
        rs = [r for r, _ in by[b]]
        med = {k: statistics.median(r[k] for r in rs) for k in keys}
        sums = {s: sum(r[f"flip_{s}"] for r in rs) for s in ("pass", "landing", "ahead")}
        ms = {s: (sum(r[f"flip_{s}"] * r[f"flip_{s}_ms"] for r in rs) / sums[s]) if sums[s] else float("nan") for s in sums}
        flips = sorted({f for _, f in by[b]})
        print(f" bits {b} ({len(rs)} s, flip at landing {'/'.join(flips)}): " + ", ".join(f"{k} {v:g}" for k, v in med.items()))
        print(f"    made after upload: at a pass {sums['pass']} ({ms['pass']:.0f} ms), at the landing {sums['landing']} ({ms['landing']:.0f} ms), ahead {sums['ahead']} ({ms['ahead']:.0f} ms)")
    allw = [r for t, r, _ in rows if world and t >= world]
    print("whole world, medians: " + ", ".join(f"{k} {statistics.median(r[k] for r in allw):g}" for k in keys))
    for c in (float(x) for x in a.around.split(",")):
        print(f"\naround film {c:g} s (series):  film  bits slots due:new/away/part/rechk later:new/away/part/rechk held oldest_due_ms late:new/sharp/ready up:whole/part/MB flips:pass/landing")
        for t, r, flip in rows:
            if world and abs(film(t) - c - a.width / 2) <= a.width / 2 + 2:
                print(f"  {film(t):6.1f} {bits_of(t)} {r['slots']:5d}  {r['due_new']}/{r['due_away']}/{r['due_partly']}/{r['due_recheck']}  "
                      f"{r['later_new']}/{r['later_away']}/{r['later_partly']}/{r['later_recheck']}  {r['held']}  {r['oldest_due_ms']}  "
                      f"{r['late_new']}/{r['late_sharper']}/{r['late_ready']}  {r['up_whole']}/{r['up_partly']}/{r['up_mb']}  {r['flip_pass']}/{r['flip_landing']}")


if __name__ == "__main__":
    main()
