"""Writes dense-stream frames as PNG (full size, RGB) and prints each one's whole-picture mean colour,
noise inside the letterbox and the share of pixels equal to the previous frame.
Usage: python -I dumpframes.py <bench dir with flashes.py> <capture folder> <out dir> <prefix> frame ..."""
import struct
import sys
import zlib
from pathlib import Path

import numpy as np

sys.path.insert(0, sys.argv[1])
import flashes  # noqa: E402

folder, out, prefix = Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4]
wanted = [int(a) for a in sys.argv[5:]]
out.mkdir(parents=True, exist_ok=True)
stream = flashes.Stream(folder)
data = np.memmap(stream.path, dtype=np.uint8, mode="r")
index = {f.frame: i for i, f in enumerate(stream.frames)}


def picture(i):
    f = stream.frames[i]
    return np.asarray(data[f.at:f.at + f.width * f.height * 3]).reshape(f.height, f.width, 3)


def png(path, img):
    h, w, _ = img.shape
    raw = b"".join(b"\x00" + img[y].tobytes() for y in range(h))

    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)

    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b""))


for fr in wanted:
    i = index.get(fr)
    if i is None:
        print(f"frame {fr}: not in the stream")
        continue
    img = picture(i)
    prev = picture(i - 1) if i > 0 else None
    same = float((img == prev).all(axis=2).mean()) if prev is not None else float("nan")
    inner = img[70:1010].astype(np.int16)
    noise = float(np.abs(np.diff(inner, axis=1)).mean())
    mean = img.reshape(-1, 3).mean(axis=0)
    path = out / f"{prefix}-{fr}.png"
    png(path, img)
    print(f"frame {fr}: mean {mean[0]:.1f}/{mean[1]:.1f}/{mean[2]:.1f}, noise {noise:.2f}, same as previous {same:.3f} -> {path}")
