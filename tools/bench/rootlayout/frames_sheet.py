"""A sheet of a dense capture's frames, every frame of a span, by frame number or by second of
the world (the frames' own clock, counted from the first frame of the world).

    python frames_sheet.py <capture folder> <sheet.png> frames:<a>-<b> | seconds:<from>-<to> [across] [step]

`across` frames to a row (4), each taken every `step`th pixel of the capture's small size (1).
Prints frame, second and the A/B switches on, row by row, so a place on the sheet is a frame.
A second of the world is not a place in the film: a run whose film stood still is behind from
there on, so find the same picture in the other capture before comparing two runs.
"""
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from flashes import NO_AB, Stream, write_png  # noqa: E402


def main():
    stream = Stream(Path(sys.argv[1]))
    kind, span = sys.argv[3].split(":")
    lo, hi = (float(x) for x in span.split("-"))
    across = int(sys.argv[4]) if len(sys.argv) > 4 else 4
    step = int(sys.argv[5]) if len(sys.argv) > 5 else 1
    world = [(i, f) for i, f in enumerate(stream.frames) if f.world_frame > 0]
    if not world:
        print("no frame of the world in the capture")
        return 1
    t0 = world[0][1].ms
    picked = []
    for i, f in world:
        second = (f.ms - t0) / 1000.0
        if (kind == "frames" and lo <= f.frame <= hi) or (kind == "seconds" and lo <= second <= hi):
            picked.append((i, f, second))
    if not picked:
        print("no frame in the span")
        return 1
    print(f"{len(picked)} frames; switches {stream.switches}")
    h, w = picked[0][1].height // step, picked[0][1].width // step
    rows = (len(picked) + across - 1) // across
    sheet = np.zeros((rows * h, across * w, 3), dtype=np.uint8)
    for n, (i, f, second) in enumerate(picked):
        r, c = divmod(n, across)
        p = stream.picture(i)[::step, ::step][:h, :w]
        sheet[r * h:r * h + p.shape[0], c * w:c * w + p.shape[1]] = p
        sheet[r * h, c * w:(c + 1) * w] = 90
        sheet[r * h:(r + 1) * h, c * w] = 90
        on = "" if f.bits == NO_AB else " on: " + ",".join(s for k, s in enumerate(stream.switches) if f.bits >> k & 1)
        print(f"  row {r + 1} column {c + 1}: frame {f.frame}, {second:7.2f} s{on}")
    write_png(Path(sys.argv[2]), sheet)
    stream.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
