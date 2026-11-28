"""One picture above another (half-size saved frames, or crops of full-size ones), for looking.

    python pair.py <tools/bench folder> <out.png> <top.png> <bottom.png> [x0,y0,x1,y1] [gain]
"""
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, sys.argv[1])
from flashes import write_png  # noqa: E402
from picdiff import read_png  # noqa: E402

out, top, bottom = Path(sys.argv[2]), sys.argv[3], sys.argv[4]
box = [int(v) for v in sys.argv[5].split(",")] if len(sys.argv) > 5 else None
gain = float(sys.argv[6]) if len(sys.argv) > 6 else 1.0
parts = []
for p in (top, bottom):
    a = read_png(Path(p))[:, :, :3]
    if box:
        a = a[box[1]:box[3], box[0]:box[2]]
    parts.append(np.clip(a.astype(np.float32) * gain, 0, 255).astype(np.uint8))
w = max(p.shape[1] for p in parts)
pad = [np.pad(p, ((0, 0), (0, w - p.shape[1]), (0, 0))) for p in parts]
out.parent.mkdir(parents=True, exist_ok=True)
write_png(out, np.concatenate([pad[0], np.zeros((6, w, 3), np.uint8), pad[1]], axis=0))
print(out.name, parts[0].shape, parts[1].shape)
