"""Noise frames of a dense capture, and what a frame shares with its neighbours.
Usage: python -I densenoise.py <capture folder> [frame ...]
Without frames: every frame's noise over the whole picture inside the letterbox (mean absolute
difference of horizontal neighbours, y 70-1010) and over the bars (y 0-50 and 1030-1080), its header
flags (1: the window's back buffer, 2: a breaking experiment), and the frames whose picture noise is
more than 5 times the stream's median (named "noise frames"). With frames: for each, the share of
its pixels equal to the frame before and to the frame after, inside the letterbox."""
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import flashes  # noqa: E402

folder = Path(sys.argv[1])
wanted = [int(a) for a in sys.argv[2:]]
stream = flashes.Stream(folder)
frames = stream.frames
data = np.memmap(stream.path, dtype=np.uint8, mode="r")


def picture(f):
    return np.asarray(data[f.at:f.at + f.width * f.height * 3]).reshape(f.height, f.width, 3)


def noise(img):
    a = img.astype(np.int16)
    return float(np.abs(np.diff(a, axis=1)).mean())


if not wanted:
    rows = []
    for f in frames:
        img = picture(f)
        rows.append((f.frame, f.flags, noise(img[70:1010]), float(np.concatenate([img[0:50], img[1030:1080]]).astype(np.int16).mean())))
    med = float(np.median([r[2] for r in rows]))
    flags = sorted({r[1] for r in rows})
    print(f"{len(rows)} frames, picture noise median {med:.2f}, header flags seen {flags}")
    for fr, fl, n, bars in rows:
        if n > 5 * med:
            print(f"noise frame {fr}: picture noise {n:.2f} (median {med:.2f}), bars mean {bars:.2f}, flags {fl}")
else:
    by = {f.frame: i for i, f in enumerate(frames)}
    for fr in wanted:
        i = by[fr]
        img = picture(frames[i])[70:1010]
        out = [f"frame {fr} flags {frames[i].flags} ms {frames[i].ms}"]
        for j, name in ((i - 1, "before"), (i + 1, "after")):
            if 0 <= j < len(frames):
                other = picture(frames[j])[70:1010]
                same = float((img == other).all(axis=2).mean())
                out.append(f"{name} {frames[j].frame}: {same * 100:.2f} % of pixels equal")
        print("; ".join(out))
