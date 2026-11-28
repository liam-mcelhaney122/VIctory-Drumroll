"""A sheet of a dense capture's frames at given seconds of the world (one frame a second named,
four to a row, each at the capture's own small size), with the A/B switches on in each.

    python film_sheet.py <capture folder> <sheet.png> <second>[,<second>...] | <from>-<to>:<step>

A second of the world is counted from the first frame of the world, by the frames' own clock.
Prints second, frame number and switches row by row, so a place on the sheet is a frame.
"""
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from flashes import NO_AB, Stream, write_png  # noqa: E402


def seconds_of(text):
    if "-" in text and ":" in text:
        span, step = text.split(":")
        lo, hi = span.split("-")
        return [float(s) for s in np.arange(float(lo), float(hi) + 1e-9, float(step))]
    return [float(s) for s in text.split(",")]


def main():
    stream = Stream(Path(sys.argv[1]))
    world = [(i, f) for i, f in enumerate(stream.frames) if f.world_frame > 0]
    if not world:
        print("no frame of the world in the capture")
        return 1
    t0 = world[0][1].ms
    last = (world[-1][1].ms - t0) / 1000.0
    print(f"{len(world)} frames of the world over {last:.1f} s; switches {stream.switches}")
    picked = []
    for second in seconds_of(sys.argv[3]):
        if second > last + 0.5:
            continue
        i, f = min(world, key=lambda x: abs((x[1].ms - t0) / 1000.0 - second))
        picked.append((second, i, f))
    cols = 4 if len(picked) > 4 else max(len(picked), 1)
    rows = (len(picked) + cols - 1) // cols
    h, w = picked[0][2].height, picked[0][2].width
    sheet = np.zeros((rows * h, cols * w, 3), dtype=np.uint8)
    for n, (second, i, f) in enumerate(picked):
        r, c = divmod(n, cols)
        sheet[r * h:(r + 1) * h, c * w:(c + 1) * w] = stream.picture(i)[:h, :w]
        on = "" if f.bits == NO_AB else " on: " + ",".join(s for k, s in enumerate(stream.switches) if f.bits >> k & 1)
        print(f"  row {r + 1} column {c + 1}: {second:6.1f} s, frame {f.frame}{on}")
    write_png(Path(sys.argv[2]), sheet)
    stream.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
