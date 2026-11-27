#!/usr/bin/env python3
"""Pictures of whole runs side by side, for a change that is a whole-process choice (no A/B).

    python tools/bench/picruns.py <frames folder> <frames folder> ... [--from 1500] [--sheet out.png]

For each folder of frames the runtime saved (`VICTORY_CAPTURE`): the frames numbered `--from` on,
and over them the shares `picdiff.py` uses (strongly green, strongly magenta, black, flat saturated
16x16 cells) and the mean brightness. Frames do not fall on the same numbers from run to run, so
these are figures over all frames, not frame against frame. With --sheet: one row per folder of
eight frames spread over its frames (half size again), to look at.
"""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
from picdiff import figures, read_png, write_png  # noqa: E402


def frames_of(folder: Path, first: int) -> list[Path]:
    out = []
    for p in folder.glob("frame-*.png"):
        m = re.fullmatch(r"frame-(\d+)\.png", p.name)
        if m and int(m.group(1)) >= first:
            out.append((int(m.group(1)), p))
    return [p for _, p in sorted(out)]


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("folders", nargs="+")
    ap.add_argument("--from", dest="first", type=int, default=1500)
    ap.add_argument("--sheet")
    a = ap.parse_args()
    rows = []
    for f in a.folders:
        paths = frames_of(Path(f), a.first)
        if not paths:
            print(f"{f}: no frames")
            continue
        figs = np.array([figures(read_png(p)) for p in paths])
        bright = np.mean([read_png(p).mean() for p in paths[:: max(1, len(paths) // 40)]])
        g, m, k, flat = figs.mean(axis=0)
        print(f"{Path(f).name}: {len(paths)} frames; green {g:.4f} magenta {m:.4f} black {k:.4f} flat {flat:.4f}; brightness {bright:.1f}")
        if a.sheet:
            pick = [paths[int(i)] for i in np.linspace(0, len(paths) - 1, 8)]
            imgs = [read_png(p)[::2, ::2] for p in pick]
            h = min(i.shape[0] for i in imgs)
            w = min(i.shape[1] for i in imgs)
            rows.append(np.concatenate([i[:h, :w] for i in imgs], axis=1))
    if a.sheet and rows:
        w = min(r.shape[1] for r in rows)
        write_png(a.sheet, np.concatenate([r[:, :w] for r in rows], axis=0))
        print(f"sheet {a.sheet}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
