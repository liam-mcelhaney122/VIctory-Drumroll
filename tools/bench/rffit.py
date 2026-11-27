#!/usr/bin/env python3
"""A least-squares fit of a `VICTORY_AB` run's phase figures on the draws and the switches' bits.

    python tools/bench/rffit.py <bench dir of the run> [--from <world seconds>] [--figures a,b,..]

Per figure: figure ~ c0 + c1 * draws/1000 + sum_j e_j * bit_j over the phases in the world (the
phase medians of `rfphases.py`). The scene's load moves with the draws, and the phases of one
setting can fall on lighter scenes than the other's: a fit on the draws takes that out where the
phase-pairs cannot. Prints each switch's coefficient with its standard error. numpy.
"""
from __future__ import annotations

import argparse
import re
import statistics
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).parent))
import p1phases as p1  # noqa: E402
import rfphases as rf  # noqa: E402


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("run")
    ap.add_argument("--from", dest="start", type=float, default=16.0)
    ap.add_argument("--draws", type=int, default=500)
    ap.add_argument("--figures", default="frame,work,ask,steps,refr,cardc,under,cpu_user,wide_ms,front_refr,refreshes,nothing,up_mb")
    a = ap.parse_args()
    spec = p1.LINES + [e for e in rf.EXTRA if e[2]]
    phases, lines = [], []
    with open(Path(a.run) / "run.log", encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            text = p1.ANSI.sub("", raw)
            at = p1.stamp(text)
            if at is None:
                continue
            m = p1.PHASE.search(text)
            if m:
                phases.append((at, int(m.group(2)), m.group(3), int(m.group(8))))
                continue
            for name, mark, figures in spec:
                if mark in text and (name != "victory_gpu::host: " or "victory_gpu::host: " in text):
                    got = {f: float(x.group(1)) for f, pat in figures if (x := re.search(pat, text))}
                    lines.append((at, got))
                    break
    world = next(p for p in phases if p[3] >= a.draws)
    rows = []
    for i, (end, bits, names, draws) in enumerate(phases):
        begin = phases[i - 1][0] if i else end - 8.0
        if draws < a.draws or end - world[0] < a.start:
            continue
        got: dict[str, list[float]] = {}
        for at, figs in lines:
            if begin + 1.0 <= at <= end:
                for k, v in figs.items():
                    got.setdefault(k, []).append(v)
        rows.append((bits, draws, {k: statistics.median(v) for k, v in got.items()}))
    nbits = max(r[0] for r in rows).bit_length()
    names = {j: next((p[2] for p in phases if p[1] == 1 << j), "?") for j in range(nbits)}
    print(f"{len(rows)} phases; switches: " + ", ".join(f"bit {j} {names[j]}" for j in range(nbits)))
    print(f"{'figure':>11} {'per 1k draws':>13} " + " ".join(f"{names[j][8:][:16]:>22}" for j in range(nbits)))
    for k in a.figures.split(","):
        use = [r for r in rows if k in r[2]]
        if len(use) < nbits + 3:
            continue
        X = np.array([[1.0, r[1] / 1000.0] + [float(r[0] >> j & 1) for j in range(nbits)] for r in use])
        y = np.array([r[2][k] for r in use])
        coef, res, rank, _ = np.linalg.lstsq(X, y, rcond=None)
        dof = max(len(y) - X.shape[1], 1)
        sigma2 = float(((y - X @ coef) ** 2).sum()) / dof
        cov = sigma2 * np.linalg.inv(X.T @ X)
        se = np.sqrt(np.diag(cov))
        print(f"{k:>11} {coef[1]:8.2f}+-{se[1]:4.2f} " + " ".join(f"{coef[2 + j]:12.2f} +- {se[2 + j]:6.2f}" for j in range(nbits)))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
