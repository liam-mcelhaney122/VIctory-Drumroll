"""One sheet of the candidates' frames (cands.py's rule), six to a row at 320x180, in order.

    python thumbs.py <oneframe output> <capture folder> <out.png>

Prints the frame numbers row by row, so a place on the sheet is a frame.
"""
import re
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from flashes import Stream, write_png  # noqa: E402

rows = []
for line in open(sys.argv[1]):
    m = re.match(r"\s+(\d+)\s+[\d.]+\s+([\d.]+)%\s+\(.*?\)\s+([+-][\d.]+)\s+(\d+)\s+(.*)", line)
    if m:
        rows.append((int(m.group(1)), float(m.group(2)), float(m.group(3)), int(m.group(4)), m.group(5).strip()))
cands = [r for r in rows if r[1] >= 2.0 and r[2] <= 4.0]
s = Stream(Path(sys.argv[2]))
idx = {f.frame: i for i, f in enumerate(s.frames)}
W, H, ACROSS = 320, 180, 6
sheet = np.zeros((H * ((len(cands) + ACROSS - 1) // ACROSS), W * ACROSS, 3), dtype=np.uint8)
for k, (fr, *_ ) in enumerate(cands):
    p = s.picture(idx[fr])
    ys = np.arange(H) * p.shape[0] // H
    xs = np.arange(W) * p.shape[1] // W
    y, x = (k // ACROSS) * H, (k % ACROSS) * W
    sheet[y:y + H, x:x + W] = p[ys][:, xs]
    sheet[y:y + H, x] = 90
    sheet[y, x:x + W] = 90
write_png(Path(sys.argv[3]), sheet)
print(len(s.frames), "frames,", len(rows), "hits,", len(cands), "candidates")
for k in range(0, len(cands), ACROSS):
    print(f"row {k // ACROSS:2d}:", [r[0] for r in cands[k:k + ACROSS]])
