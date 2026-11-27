#!/usr/bin/env python3
"""Sort a VICTORY_AB run's once-a-second lines by phase and compare the switches' settings.

    python tools/bench/abphases.py <bench dir of the run> [--from <world seconds>] [--stacks]

A run with `VICTORY_AB=<seconds>,<switch>[,<switch>]` changes its switches at presents, phase
after phase; each phase's end is a log line ("A/B phase <n> bits <b> ..."). The runtime's
per-frame lines come once a second in such a run. This puts each of them into the phase it was
logged in (a line that lies within a second of a phase's start is left out: it carries frames of
the phase before), prints every phase's figures, and then, for each set of switches, the medians
over its phases, and each phase against the mean of its neighbours of the set before in time and
after (the scene's load drifts, so a set is judged against what lies around it).

With `--stacks`: the stack samples of the run (`bench.py --stacks`) sorted the same way by the
time each was written, and how many of 1,000 running stacks hold `State::bind` and `tables`.
Reads only; prints text.
"""
from __future__ import annotations

import argparse
import datetime
import os
import re
import statistics
import sys
from pathlib import Path

ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
PHASE = re.compile(r"A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+), (\d+) draws a frame")

# name, what marks the line, the figures taken from it (name, pattern with one group)
LINES = [
    ("thin", "list calls translated by threads of ours per frame", [
        ("calls", r"\): (\d+) in "),
        ("translate_ms", r" in ([\d.]+) ms \(all threads\)"),
    ]),
    ("tables", "descriptor tables per frame:", [
        ("asked", r": (\d+) tables made afresh asked"),
        ("again", r", (\d+) of them the list's own again"),
        ("made", r", (\d+) made \("),
        ("made_cbv", r"made \((\d+) holding a constant buffer\)"),
        ("slots", r"with (\d+) slots"),
    ]),
    ("own", "tables of the title's own slots per frame", [
        ("own_read", r": (\d+) read by draws"),
        ("own_left", r", (\d+) of them left as they"),
    ]),
    ("port", "renderer port 1 (VICTORY_PORT_CONSTANTS=1)", [
        ("fills", r"on the CPU: (\d+) fills read out of them"),
        ("fill_kb", r"fills read out of them \(([\d.]+) KB\)"),
    ]),
    ("host", "preparing per frame, the submitting thread", [
        ("steps_ms", r", ([\d.]+) in the lists' steps"),
        ("copies_fills_ms", r"copies and fills ([\d.]+),"),
    ]),
    ("rootcb", "constants as root views per frame", [
        ("root_bound", r": (\d+) bound by draws"),
        ("root_again", r", (\d+) of them a copy the list had already"),
        ("root_copies", r"\((\d+) copies made"),
        ("root_kb", r"copies made, ([\d.]+) KB"),
        ("root_early", r"KB, (\d+) of them at the recording"),
        ("root_missing", r", ([\d.]+) with no constant buffer there"),
        ("root_short", r", ([\d.]+) read past the buffer's size"),
        ("root_rest", r", ([\d.]+) through a table of views"),
        ("elsewhere", r"; (\d+) tables found by their views"),
    ]),
    ("reads", "views of tables gone through by draws per frame", [
        ("buffer_views", r"\): (\d+) buffer views"),
        ("buffer_skipped", r"buffer views, (\d+) of them skipped"),
        ("texture_views", r"; (\d+) texture views"),
        ("texture_skipped", r"texture views, (\d+) of them skipped"),
    ]),
    ("cardsteps", "steps done on the card instead of waiting for flights", [
        ("card_fills", r"\): ([\d.]+) fills"),
        ("refused", r"; ([\d.]+) submissions refused and waited"),
    ]),
    ("census", "table census per frame, sets of views over frames", [
        ("views_same_frame", r"same frame (\d+),"),
        ("views_1", r"frames before (\d+)/"),
        ("views_2", r"frames before \d+/(\d+)/"),
        ("views_3", r"frames before \d+/\d+/(\d+)/"),
        ("views_4", r"frames before \d+/\d+/\d+/(\d+),"),
        ("views_never", r"never in the last 64 frames (\d+)"),
    ]),
]


def stamp(text: str) -> float | None:
    m = STAMP.match(text)
    if not m:
        return None
    t = datetime.datetime.strptime(m.group(1)[:26], "%Y-%m-%dT%H:%M:%S.%f")
    return t.replace(tzinfo=datetime.timezone.utc).timestamp()


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("run")
    ap.add_argument("--from", dest="start", type=float, default=0.0, help="leave out phases that end before this many seconds after the first phase with draws")
    ap.add_argument("--stacks", action="store_true")
    ap.add_argument("--draws", type=int, default=500, help="a phase counts as in the world from this many draws a frame")
    a = ap.parse_args()
    run = Path(a.run)
    phases = []  # (end time, number, bits, names, frames, median, draws)
    lines = []  # (time, name, {figure: value})
    with open(run / "run.log", encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            text = ANSI.sub("", raw)
            at = stamp(text)
            if at is None:
                continue
            m = PHASE.search(text)
            if m:
                phases.append((at, int(m.group(1)), int(m.group(2)), m.group(3), int(m.group(4)), float(m.group(6)), int(m.group(8))))
                continue
            for name, mark, figures in LINES:
                if mark in text:
                    got = {}
                    for figure, pattern in figures:
                        f = re.search(pattern, text)
                        if f:
                            got[figure] = float(f.group(1))
                    lines.append((at, name, got))
                    break
    if not phases:
        print("no A/B phases in the log")
        return 1
    world = next((p for p in phases if p[6] >= a.draws), None)
    if world is None:
        print("no phase in the world")
        return 1
    first = world[0]
    rows = []
    for i, p in enumerate(phases):
        end, number, bits, names, frames, median, draws = p
        begin = phases[i - 1][0] if i else end - 8.0
        if draws < a.draws or end - first < a.start:
            continue
        got: dict[str, list[float]] = {}
        for at, _name, figures in lines:
            if begin + 1.2 <= at <= end + 0.2:
                for k, v in figures.items():
                    got.setdefault(k, []).append(v)
        row = {"phase": number, "bits": bits, "names": names, "frames": frames, "median_ms": median, "draws": draws, "end": end - first, "begin": begin, "to": end}
        for k, v in got.items():
            row[k] = statistics.mean(v)
        if "translate_ms" in row and row.get("calls"):
            row["us_per_call"] = row["translate_ms"] * 1000.0 / row["calls"]
        if "calls" in row and "made" in row:
            row["made_per_1000_calls"] = row["made"] * 1000.0 / row["calls"]
            row["fills_per_1000_calls"] = row.get("fills", 0.0) * 1000.0 / row["calls"]
        rows.append(row)
    keys = ["median_ms", "draws", "calls", "translate_ms", "us_per_call", "buffer_views", "buffer_skipped", "texture_views", "texture_skipped", "asked", "again", "made", "made_cbv", "slots", "own_read", "own_left",
            "fills", "fill_kb", "copies_fills_ms", "steps_ms", "root_bound", "root_again", "root_copies", "root_kb", "root_early", "root_missing", "root_short",
            "root_rest", "elsewhere", "card_fills", "refused", "views_same_frame", "views_1", "views_2", "views_3", "views_4", "views_never", "made_per_1000_calls", "fills_per_1000_calls"]
    keys = [k for k in keys if any(k in r for r in rows)]
    print("phase  s    bits " + " ".join(f"{k:>12.12}" for k in keys))
    for r in rows:
        print(f"{r['phase']:5d} {r['end']:4.0f} {r['bits']:4d}  " + " ".join(f"{r.get(k, float('nan')):12.2f}" for k in keys))
    sets = sorted({r["bits"] for r in rows})
    names = {r["bits"]: r["names"] for r in rows}
    print()
    print("medians over the phases of each set of switches:")
    for bits in sets:
        mine = [r for r in rows if r["bits"] == bits]
        print(f"  bits {bits} [{names[bits]}] ({len(mine)} phases): " + ", ".join(
            f"{k} {statistics.median(r[k] for r in mine if k in r):.2f}" for k in keys if any(k in r for r in mine)))
    # each phase of a set against its neighbours in time of the base set
    base = sets[0]
    print()
    print(f"each set against bits {base} around it (a phase against the mean of the phase of bits {base} before it and the one after), medians of the ratios:")
    for bits in sets[1:]:
        ratios: dict[str, list[float]] = {}
        for i, r in enumerate(rows):
            if r["bits"] != bits:
                continue
            before = next((q for q in reversed(rows[:i]) if q["bits"] == base), None)
            after = next((q for q in rows[i + 1:] if q["bits"] == base), None)
            around = [q for q in (before, after) if q is not None]
            if len(around) < 2:
                continue
            for k in keys:
                if k in r and all(k in q for q in around):
                    ref = statistics.mean(q[k] for q in around)
                    if ref:
                        ratios.setdefault(k, []).append(r[k] / ref)
        print(f"  bits {bits} [{names[bits]}]: " + ", ".join(
            f"{k} {statistics.median(v):.3f} ({sum(1 for x in v if x < 1)} of {len(v)} lower)" for k, v in ratios.items()))
    # Each switch by itself: pairs of phases that differ in that switch alone, the nearest in
    # time (switch n changes every 2^n phases, so its pairs lie 2^n phases apart).
    by_number = {r["phase"]: r for r in rows}
    print()
    print("each switch by itself (a phase with it on against the phase 2^n before or after that has it off and all else the same), medians of the ratios on/off:")
    for bit in range(len(bin(max(sets))) - 2):
        ratios = {}
        pairs = 0
        for r in rows:
            if not r["bits"] >> bit & 1:
                continue
            other = by_number.get(r["phase"] - (1 << bit))
            if other is None or other["bits"] != r["bits"] ^ (1 << bit):
                other = by_number.get(r["phase"] + (1 << bit))
            if other is None or other["bits"] != r["bits"] ^ (1 << bit):
                continue
            pairs += 1
            for k in keys:
                if k in r and k in other and other[k]:
                    ratios.setdefault(k, []).append(r[k] / other[k])
        name = next((names[b].split(" ")[-1] for b in sets if b == 1 << bit), f"bit {bit}")
        print(f"  {name} ({pairs} pairs): " + ", ".join(
            f"{k} {statistics.median(v):.3f} ({sum(1 for x in v if x < 1)} of {len(v)} lower)" for k, v in ratios.items()))
    if a.stacks:
        stacks(run, rows)
    return 0


def stacks(run: Path, rows: list[dict]) -> None:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import stacks as stacks_tool

    folder = run / "stacks"
    if not folder.is_dir():
        print("no stacks folder")
        return
    marks = ["State::bind", "State::tables", "make_listed_all", "table_entry", "HostHeap::mirror", "readable", "root_constants", "table_constant"]
    per: dict[int, list[int]] = {}
    names = {r["bits"]: r["names"] for r in rows}
    for sample in sorted(folder.glob("sample-*.txt")):
        at = os.path.getmtime(sample)
        row = next((r for r in rows if r["begin"] + 1.0 <= at <= r["to"] + 0.5), None)
        if row is None:
            continue
        counts = per.setdefault(row["bits"], [0] * (len(marks) + 2))
        text = sample.read_text(encoding="utf-8", errors="replace")
        # (As `stacks.py` reads a dump: a thread is running unless its innermost frame waits.)
        for frames in stacks_tool.parse(text):
            if not frames:
                continue
            counts[0] += 1
            if any(w in frames[0] for w in stacks_tool.WAITS):
                continue
            counts[1] += 1
            for k, mark in enumerate(marks):
                if any(mark in f for f in frames):
                    counts[k + 2] += 1
    print()
    print("stack samples by set of switches (stacks, running, then running stacks that hold each mark, and per 1,000 running):")
    for bits, counts in sorted(per.items()):
        running = max(counts[1], 1)
        print(f"  bits {bits} [{names.get(bits, '')}]: {counts[0]} stacks, {counts[1]} running; " + ", ".join(
            f"{mark} {counts[k + 2]} ({counts[k + 2] * 1000 / running:.0f})" for k, mark in enumerate(marks)))


if __name__ == "__main__":
    sys.exit(main())
