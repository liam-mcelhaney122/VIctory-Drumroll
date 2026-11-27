#!/usr/bin/env python3
"""The timeline reports of runs side by side (`VICTORY_TIMELINE` with `VICTORY_TIMELINE_SPLIT=1`).

    python tools/bench/splitsum.py <folder of frame.<t>.txt> [<folder> ...]

For each report (one per time asked for): the frame, the card running (the timeline's own
figure), the drawing queue busy, the title's lists, our lists together, and of ours the card
sides brought up to date; then the mean and median over the reports of each folder. Fixed
seconds fall on different shots from run to run, so compare runs by many points, not one.
"""
from __future__ import annotations

import re
import statistics
import sys
from pathlib import Path

FRAME = re.compile(r"^\S+ frames in [\d.]+ ms \(([\d.]+) ms a frame\)")
CARD = re.compile(r"^the card, per frame: ([\d.]+) ms running")
BUSY = re.compile(r"^the drawing queue, per frame.*: ([\d.]+) ms busy, ([\d.]+) ms idle")
PART = re.compile(r"^\s+([\d.]+) ms\s+[\d.]+ stretches\s+(.*)$")


def read(path: Path) -> dict | None:
    out: dict = {"ours": 0.0, "up": 0.0}
    in_split = False
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        if m := FRAME.match(line):
            out.setdefault("frame", float(m.group(1)))
        elif m := CARD.match(line):
            out["card"] = float(m.group(1))
        elif m := BUSY.match(line):
            out["busy"] = float(m.group(1))
            in_split = True
        elif in_split and (m := PART.match(line)):
            ms, what = float(m.group(1)), m.group(2)
            if what.startswith("the title's lists"):
                out["title"] = ms
            elif not what.startswith("the queue idle"):
                out["ours"] += ms
                if what.startswith("card sides brought up"):
                    out["up"] = ms
        elif in_split and not line.strip():
            in_split = False
    return out if "title" in out else None


def main() -> int:
    keys = ["frame", "card", "busy", "title", "ours", "up"]
    for folder in sys.argv[1:]:
        rows = []
        for p in sorted(Path(folder).glob("frame.*.txt"), key=lambda p: float(p.name.split(".")[1])):
            r = read(p)
            if r:
                rows.append((p.name.split(".")[1], r))
        print(f"{folder}")
        print("  at     " + "".join(f"{k:>8}" for k in keys))
        for at, r in rows:
            print(f"  {at:6} " + "".join(f"{r.get(k, float('nan')):8.2f}" for k in keys))
        if rows:
            for name, f in (("mean", statistics.mean), ("median", statistics.median)):
                print(f"  {name:6} " + "".join(f"{f([r[k] for _, r in rows if k in r]):8.2f}" for k in keys))
    return 0


if __name__ == "__main__":
    sys.exit(main())
