"""A sheet of this run's saved frames (left) beside a reference run's (right) at the same film
seconds, each picture a quarter of the saved half-size frame, with the A/B bits of the left one.

    python sheet3.py <tools/bench folder> <index.json> <run frames> <ref frames> <out.png> <phases.json> <s> [<s>..]

index.json: {"c3": [[film s, file]..], "c2": [...]} (saved frames by the log's time of saving).
phases.json: [[film start, film end, bits]..] of the run.
"""
import json
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, sys.argv[1])
from flashes import write_png  # noqa: E402
from picdiff import read_png  # noqa: E402

index = json.load(open(sys.argv[2]))
run, ref, out = Path(sys.argv[3]), Path(sys.argv[4]), Path(sys.argv[5])
phases = json.load(open(sys.argv[6]))
seconds = [float(s) for s in sys.argv[7:]]


def nearest(rows, s):
    return min((r for r in rows if r[1].startswith("frame-")), key=lambda r: abs(r[0] - s))


def small(path):
    a = read_png(path)[:, :, :3]
    return a[::2, ::2]


rows = []
for s in seconds:
    (ts, a), (tr, b) = nearest(index["c3"], s), nearest(index["c2"], s)
    bits = next((p[2] for p in phases if p[0] <= ts < p[1]), "?")
    left, right = small(run / a), small(ref / b)
    h = min(left.shape[0], right.shape[0])
    w = min(left.shape[1], right.shape[1])
    diff = float(np.abs(left[:h, :w].astype(int) - right[:h, :w].astype(int)).mean())
    print(f"{s:6.1f} s: run {a} at {ts:.1f} (bits {bits}) | ref {b} at {tr:.1f} | mean abs diff {diff:.1f}")
    gap = np.full((h, 6, 3), 255, np.uint8)
    rows.append(np.concatenate([left[:h, :w], gap, right[:h, :w]], axis=1))
    rows.append(np.full((6, rows[-1].shape[1], 3), 255, np.uint8))
write_png(out, np.concatenate(rows[:-1], axis=0))
print("written", out)
