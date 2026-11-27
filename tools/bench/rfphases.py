#!/usr/bin/env python3
"""Per-switch effects of a `VICTORY_AB` run with one or more switches (each a bit), in blocks.

    python tools/bench/rfphases.py <bench dir of the run> [--draws 500] [--from <world seconds>]

The figures of `p1phases.py` (frame, the submitting thread's work and parts), plus CPU user ms per
frame of all threads (the process line), the helper threads' work (`victory-wide-*`, the line of
`crate::refreshcut`), and the counts of `crate::refreshcut`. Phases come as 0, 1, .., 2^k - 1 over
and over; each full block of 2^k phases gives, per switch, the mean of (phase with the bit) minus
(the same phase without it), and these are averaged over the blocks with their standard error. A
phase's figure is the median of its once-a-second lines (a line within a second of its start is
left out). Reads only; prints text.
"""
from __future__ import annotations

import argparse
import re
import statistics
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import p1phases as p1  # noqa: E402

EXTRA = [
    ("account", "the process ran ", [
        ("cpu_user", r"the process ran (\d+) ms user"),
        ("cpu_kernel", r"\+ (\d+) ms kernel"),
    ]),
    ("wide", "the helper threads (victory-wide-*) worked", [
        ("wide_ms", r"worked ([\d.]+) ms a frame"),
    ]),
    ("cut", "refreshes cut (VICTORY_CUT_TO_OBJECT", [
        ("cut_n", r"per frame: ([\d.]+) refreshes reached"),
        ("cut_mb", r"past their buffer object \(([\d.]+) MB"),
        ("cut_to_mb", r", ([\d.]+) MB to the object's end"),
        ("cut_done", r"\), ([\d.]+) of them cut"),
        ("spans", r"cut; ([\d.]+) spans in front"),
        ("hull_mb", r"spans in front of ([\d.]+) MB"),
        ("union_mb", r"their ranges ([\d.]+) MB"),
        ("by_ranges", r", ([\d.]+) spans taken by their ranges"),
        ("checked", r"checked after the refresh ([\d.]+)"),
        ("differing", r", ([\d.]+) of them differing"),
    ]),
    ("front", "refreshes in front of a submission's steps per frame", [
        ("front_refr", r"([\d.]+) refreshing the rest"),
    ]),
    ("watchline", "write-watch", []),
]


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("run")
    ap.add_argument("--from", dest="start", type=float, default=0.0)
    ap.add_argument("--draws", type=int, default=500)
    a = ap.parse_args()
    lines_spec = p1.LINES + [e for e in EXTRA if e[2]]
    keys = [f for _, _, fs in lines_spec for f, _ in fs]
    phases, lines = [], []
    with open(Path(a.run) / "run.log", encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            text = p1.ANSI.sub("", raw)
            at = p1.stamp(text)
            if at is None:
                continue
            m = p1.PHASE.search(text)
            if m:
                phases.append((at, int(m.group(1)), int(m.group(2)), m.group(3), int(m.group(8))))
                continue
            for name, mark, figures in lines_spec:
                if mark in text and (name != "victory_gpu::host: " or "victory_gpu::host: " in text):
                    got = {}
                    for figure, pattern in figures:
                        f = re.search(pattern, text)
                        if f:
                            got[figure] = float(f.group(1))
                    lines.append((at, got))
                    break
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
        rows.append((end - first, number, bits, names, {k: statistics.median(v) for k, v in got.items()}))
    nbits = max(r[2] for r in rows).bit_length()
    size = 1 << nbits
    names = {}
    for r in rows:
        for j in range(nbits):
            if r[2] == 1 << j:
                names[j] = r[3]
    show = [k for k in keys if any(k in r[4] for r in rows)]
    print(f"{'t':>6} {'ph':>3} {'on':>3} " + " ".join(f"{k[:9]:>9}" for k in show))
    for t, number, bits, _, med in rows:
        print(f"{t:6.0f} {number:3d} {bits:3d} " + " ".join(f"{med.get(k, float('nan')):9.2f}" for k in show))
    # Blocks: consecutive phase numbers n .. n + size - 1 with n a multiple of size.
    by_number = {r[1]: r for r in rows}
    blocks = sorted({r[1] // size for r in rows})
    for j in range(nbits):
        print()
        print(f"switch bit {j} ({names.get(j, '?')}): per block, phases with it minus the same without it")
        print(f"{'figure':>12} {'off med':>9} {'on med':>9} {'d mean':>9} {'+-se':>7} {'n':>3} {'lower':>5}")
        for k in show:
            d, on, off = [], [], []
            for b in blocks:
                pairs = []
                for base in range(size):
                    if base & (1 << j):
                        continue
                    lo, hi = by_number.get(b * size + base), by_number.get(b * size + (base | 1 << j))
                    if lo and hi and k in lo[4] and k in hi[4]:
                        pairs.append(hi[4][k] - lo[4][k])
                        on.append(hi[4][k])
                        off.append(lo[4][k])
                if pairs:
                    d.append(statistics.fmean(pairs))
            if not d:
                continue
            se = statistics.stdev(d) / len(d) ** 0.5 if len(d) > 1 else float("nan")
            print(f"{k:>12} {statistics.median(off):9.2f} {statistics.median(on):9.2f} {statistics.fmean(d):9.2f} {se:7.2f} {len(d):3d} {sum(x < 0 for x in d):5d}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
