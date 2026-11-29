"""combined6a: the deer card's fault by numbers, frame by frame.

    python -I cardnoise.py <capture folder with dense.vfr> [png ...]

For a picture (1920x1080 RGB) two figures over the right-hand background (x 1150-1900, y 560-900,
where the deer card has no picture and no text): `noise`, the mean absolute difference between
horizontally neighbouring pixels (the blue noise of run 6's faulty frames; a plain dark background
is near 0), and the region's mean R, G, B (the purple and blue cast). PNG files named on the line
are measured the same way (run 6's full-size frames, to calibrate); then every frame of dense.vfr,
with its film second. Needs numpy (flashes.py's reader for the stream)."""
import struct
import sys
import zlib
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import flashes  # noqa: E402


def read_png(path):
    data = Path(path).read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", path
    pos, idat, w = 8, [], None
    while pos < len(data):
        n, kind = struct.unpack(">I4s", data[pos:pos + 8])
        body = data[pos + 8:pos + 8 + n]
        if kind == b"IHDR":
            w, h, depth, ctype = struct.unpack(">IIBB", body[:10])
            assert depth == 8 and ctype in (2, 6), (depth, ctype)
            ch = 3 if ctype == 2 else 4
        elif kind == b"IDAT":
            idat.append(body)
        pos += 12 + n
    raw = zlib.decompress(b"".join(idat))
    stride = w * ch
    out = np.zeros((h, stride), dtype=np.uint8)
    prev = np.zeros(stride, dtype=np.int32)
    for y in range(h):
        f = raw[y * (stride + 1)]
        line = np.frombuffer(raw, dtype=np.uint8, count=stride, offset=y * (stride + 1) + 1).astype(np.int32)
        if f == 0:
            cur = line
        elif f == 2:
            cur = (line + prev) & 255
        else:
            cur = np.zeros(stride, dtype=np.int32)
            for x in range(stride):
                a = cur[x - ch] if x >= ch else 0
                b = prev[x]
                c = prev[x - ch] if x >= ch else 0
                if f == 1:
                    p = a
                elif f == 3:
                    p = (a + b) >> 1
                else:
                    pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                    p = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                cur[x] = (line[x] + p) & 255
        out[y] = cur
        prev = cur
    return out.reshape(h, w, ch)[:, :, :3]


def measure(rgb):
    if rgb.shape[1] != 1920:
        # (Half-size pictures: the same region at half the coordinates.)
        region = rgb[280:450, 575:950].astype(np.int32)
    else:
        region = rgb[560:900, 1150:1900].astype(np.int32)
    noise = float(np.abs(np.diff(region, axis=1)).mean())
    r, g, b = (float(region[:, :, i].mean()) for i in range(3))
    return noise, r, g, b


def main():
    folder = Path(sys.argv[1])
    for png in sys.argv[2:]:
        n, r, g, b = measure(read_png(png))
        print(f"{Path(png).name:28s} noise {n:6.2f}  rgb {r:6.1f} {g:6.1f} {b:6.1f}")
    frames = flashes.frames_of(folder / "dense.vfr")
    with open(folder / "dense.vfr", "rb") as fh:
        for f in frames:
            fh.seek(f.at)
            rgb = np.frombuffer(fh.read(f.width * f.height * 3), dtype=np.uint8).reshape(f.height, f.width, 3)
            n, r, g, b = measure(rgb)
            film = (f.ms - f.world_ms) / 1000
            print(f"frame {f.frame} film {film:7.2f}  noise {n:6.2f}  rgb {r:6.1f} {g:6.1f} {b:6.1f}")


if __name__ == "__main__":
    main()
