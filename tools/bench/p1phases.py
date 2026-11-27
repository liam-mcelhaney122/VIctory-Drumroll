#!/usr/bin/env python3
"""The submitting thread's work and its parts by A/B phase, each on-phase against its neighbours.

    python tools/bench/p1phases.py <bench dir of the run> [--from <world seconds>] [--draws 500]

For a run with `VICTORY_AB=<seconds>,<switch>` (one switch): every once-a-second line is put into
the phase it was logged in (a line within a second of the phase's start is left out: it carries
frames of the phase before). Per phase the medians of: the frame (ms), the submitting thread's work
(`that thread worked`), its parts from the line "preparing per frame, the submitting thread"
(asking, under = putting the title's bytes under flights' writes, steps, refreshes, copies and
fills, cardc = copies in the card's memory, planning = planning steps done on the card), MB to the
card and ms copying back (frame line), the card's idle time with nothing of ours queued (card
line), fills done on the card, the merge under flights' writes (runs, MB), and the pool's census
(`VICTORY_POOL_CPU` and `VICTORY_POOL_EARLY` lines).

Then each on-phase minus the mean of the off-phase before it and the one after it (the scene's
load drifts from phase to phase: a phase is judged against what lies around it), and the mean of
those differences with its standard error. Reads only; prints text.
"""
from __future__ import annotations

import argparse
import datetime
import re
import statistics
from pathlib import Path

ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
PHASE = re.compile(r"A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+), (\d+) draws a frame")

LINES = [
    ("victory_gpu::host: ", r" fps, ", [
        ("frame", r"fps, ([\d.]+) ms/frame"),
        ("up_mb", r"copies [\d.]+ ms ([\d.]+) MB"),
        ("back_ms", r"; ([\d.]+) copying back"),
        ("draws", r"\), (\d+) draws/frame"),
    ]),
    ("behind", "submissions prepared by a thread of ours, per frame", [
        ("work", r"that thread worked ([\d.]+) ms"),
    ]),
    ("prep", "preparing per frame, the submitting thread", [
        ("ask", r"thread: ([\d.]+) ms asking"),
        ("under", r", ([\d.]+) putting the title's bytes"),
        ("steps", r", ([\d.]+) in the lists' steps"),
        ("refr", r"\(refreshes ([\d.]+) in"),
        ("fills", r"copies and fills ([\d.]+),"),
        ("flushes", r"refreshes [\d.]+ in (\d+) flushes"),
        ("refreshes", r"flushes of (\d+),"),
        ("nothing", r", (\d+) of them known to copy nothing"),
        ("one_ms", r"threads, ([\d.]+) one at a time"),
        ("snap", r"\), ([\d.]+) snapshots"),
        ("cardc", r", ([\d.]+) for copies in the card's memory"),
        ("send", r", ([\d.]+) sending the lists"),
        ("plan", r", ([\d.]+) planning steps done on the card"),
    ]),
    ("card", "the card's clock per frame", [
        ("card_idle", r"nothing of ours queued ([\d.]+) ms"),
        ("card_busy_pct", r"the card about (\d+)% busy"),
    ]),
    ("cardsteps", "steps done on the card instead of waiting for flights", [
        ("card_fills", r"\): ([\d.]+) fills"),
    ]),
    ("under", "title bytes put in under flights' shader writes per frame", [
        ("under_pages", r": (\d+) pages looked at"),
        ("under_runs", r", (\d+) changed runs"),
        ("under_mb", r"changed runs, ([\d.]+) MB"),
    ]),
    ("pool", "as processor-only memory (VICTORY_POOL_CPU", [
        ("cut", r"submissions\): ([\d.]+) declarations cut"),
        ("flag_pool", r"found ([\d.]+) pieces of the pool changed"),
        ("flag_on", r"changed \(([\d.]+) while acting"),
        ("flag_rest", r"slice\), ([\d.]+) of the rest"),
        ("land_pool", r"landed ([\d.]+) MB in the pool"),
        ("land_rest", r"while acting\), ([\d.]+) MB in the rest"),
        ("under_pool_runs", r"writes ([\d.]+) runs \(([\d.]+) MB\) in the pool"),
        ("under_rest_runs", r"in the pool, ([\d.]+) \(([\d.]+) MB\) in the rest"),
        ("sent_pool", r"sent up ([\d.]+) MB into the pool"),
        ("sent_rest", r"into the pool, ([\d.]+) MB into the rest"),
    ]),
    ("early", "root constants out of the title's pool of frame blocks", [
        ("early_pool", r": ([\d.]+) copies a frame"),
        ("early_rest", r"out of the pool, ([\d.]+) \("),
        ("early_checked", r"submission ([\d.]+) a frame"),
        ("early_bad", r"a frame, ([\d.]+) of them with other bytes"),
    ]),
    ("thin", "list calls translated by threads of ours per frame", [
        ("translate_ms", r" in ([\d.]+) ms"),
    ]),
]
ORDER = [f for _, _, fs in LINES for f, _ in fs]


def stamp(text: str) -> float | None:
    m = STAMP.match(text)
    if not m:
        return None
    t = datetime.datetime.strptime(m.group(1)[:26], "%Y-%m-%dT%H:%M:%S.%f")
    return t.replace(tzinfo=datetime.timezone.utc).timestamp()


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("run")
    ap.add_argument("--from", dest="start", type=float, default=0.0)
    ap.add_argument("--draws", type=int, default=500)
    a = ap.parse_args()
    run = Path(a.run)
    phases = []
    lines = []
    with open(run / "run.log", encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            text = ANSI.sub("", raw)
            at = stamp(text)
            if at is None:
                continue
            m = PHASE.search(text)
            if m:
                phases.append((at, int(m.group(1)), int(m.group(2)), m.group(3), int(m.group(8))))
                continue
            for name, mark, figures in LINES:
                if mark in text and (name != "victory_gpu::host: " or "victory_gpu::host: " in text):
                    got = {}
                    for figure, pattern in figures:
                        f = re.search(pattern, text)
                        if f:
                            got[figure] = float(f.group(1))
                    lines.append((at, got))
                    break
    if not phases:
        print("no A/B phases in the log")
        return 1
    world = next((p for p in phases if p[4] >= a.draws), None)
    if world is None:
        print("no phase in the world")
        return 1
    first = world[0]
    rows = []
    for i, (end, number, bits, names, draws) in enumerate(phases):
        begin = phases[i - 1][0] if i else end - 8.0
        if draws < a.draws or end - first < a.start:
            continue
        got: dict[str, list[float]] = {}
        for at, figs in lines:
            if begin + 1.0 <= at <= end:
                for k, v in figs.items():
                    got.setdefault(k, []).append(v)
        med = {k: statistics.median(v) for k, v in got.items()}
        if "frame" in med and "card_idle" in med:
            med["card_occ"] = med["frame"] - med["card_idle"]
        rows.append((end - first, number, bits, names, med))
    keys = ORDER[:]
    keys.insert(keys.index("card_busy_pct") + 1, "card_occ")
    print(f"{'t':>6} {'ph':>3} {'on':>3} " + " ".join(f"{k[:10]:>10}" for k in keys))
    for t, number, bits, names, med in rows:
        print(f"{t:6.0f} {number:3d} {bits:3d} " + " ".join(f"{med.get(k, float('nan')):10.2f}" for k in keys))
    print()
    print("each on-phase against the mean of the off-phases before and after it:")
    diffs: dict[str, list[float]] = {}
    ons = {k: [] for k in keys}
    offs = {k: [] for k in keys}
    for i, (_, _, bits, _, med) in enumerate(rows):
        for k in keys:
            if k in med:
                (ons if bits else offs)[k].append(med[k])
        if not bits or i == 0 or i + 1 >= len(rows):
            continue
        before, after = rows[i - 1], rows[i + 1]
        if before[2] or after[2]:
            continue
        for k in keys:
            if k in med and k in before[4] and k in after[4]:
                diffs.setdefault(k, []).append(med[k] - (before[4][k] + after[4][k]) / 2)
    print(f"{'figure':>16} {'off med':>9} {'on med':>9} {'paired d':>9} {'+-se':>7} {'n':>3}")
    for k in keys:
        d = diffs.get(k, [])
        if not d and not ons[k]:
            continue
        mean = statistics.fmean(d) if d else float("nan")
        se = statistics.stdev(d) / len(d) ** 0.5 if len(d) > 1 else float("nan")
        off = statistics.median(offs[k]) if offs[k] else float("nan")
        on = statistics.median(ons[k]) if ons[k] else float("nan")
        print(f"{k:>16} {off:9.2f} {on:9.2f} {mean:9.2f} {se:7.2f} {len(d):3d}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
