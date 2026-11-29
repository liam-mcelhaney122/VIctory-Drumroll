"""Mean R, G, B of the picture (inside the letterbox, y 70-1010) of every full capture in a folder
(full-<frame>-<second>s.png), to compare two runs' grades shot by shot.
Usage: python -I fullcolour.py <capture folder>"""
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from cardnoise import read_png  # noqa: E402

folder = Path(sys.argv[1])
rows = []
for p in folder.glob("full-*.png"):
    m = re.match(r"full-(\d+)-(\d+)s\.png", p.name)
    if m:
        rows.append((int(m.group(1)), int(m.group(2)), p))
for frame, second, p in sorted(rows):
    img = read_png(p)
    body = img[70:1010].reshape(-1, 3).mean(axis=0)
    # (Mean absolute difference of horizontal neighbours inside the letterbox.)
    noise = float(abs(img[70:1010].astype("int16")[:, 1:] - img[70:1010].astype("int16")[:, :-1]).mean())
    print(f"{second:4d}s frame {frame:6d}  rgb {body[0]:6.1f} {body[1]:6.1f} {body[2]:6.1f}  noise {noise:6.2f}")
