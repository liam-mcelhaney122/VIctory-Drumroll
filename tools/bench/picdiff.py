#!/usr/bin/env python3
"""Compare pictures the runtime wrote: two of the same frame, or the frames of a run by phase.

    python tools/bench/picdiff.py <a.png> <b.png> [--out <difference.png>]
    python tools/bench/picdiff.py --run <bench dir> --frames <capture folder> [--sheets <folder>]

Two pictures (a replay's with one set of shaders and with another): how many pixels differ at
all, by more than 2, 8 and 32 of 255 in any channel, the mean and the greatest difference, and
where they lie (a grid of 8 by 8 cells, the share of pixels in each that differ by more than 8).
With --out: the difference, times eight.

A run with `VICTORY_AB` and `VICTORY_CAPTURE` (`--run`, `--frames`): each saved frame is put into
the A/B phase it was written in (by the file's time and the log's phase lines), and for each set
of switches: how many frames, and over them the share of strongly green, strongly magenta and
black pixels and of flat saturated 16x16 cells (the figures `re_notes/tables.md` section 8 uses:
a wrong view shows as a flat block of one loud colour). With --sheets: a sheet of twelve frames
of each set, to look at.

Reads the runtime's own PNG files only (8-bit RGB, no row filters: `capture.rs`). Needs numpy.
"""
from __future__ import annotations

import argparse
import datetime
import os
import re
import struct
import sys
import zlib
from pathlib import Path

import numpy as np


def read_png(path) -> np.ndarray:
    data = Path(path).read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"{path}: not a PNG")
    at, idat, size, kind = 8, [], None, None
    while at < len(data):
        (n,) = struct.unpack(">I", data[at:at + 4])
        tag = data[at + 4:at + 8]
        body = data[at + 8:at + 8 + n]
        if tag == b"IHDR":
            w, h, depth, colour, _c, _f, interlace = struct.unpack(">IIBBBBB", body)
            if depth != 8 or colour not in (2, 6) or interlace:
                raise ValueError(f"{path}: not 8-bit RGB or RGBA without interlace")
            size, kind = (w, h), 3 if colour == 2 else 4
        elif tag == b"IDAT":
            idat.append(body)
        at += 12 + n
    w, h = size
    raw = np.frombuffer(zlib.decompress(b"".join(idat)), dtype=np.uint8).reshape(h, w * kind + 1)
    if raw[:, 0].any():
        raise ValueError(f"{path}: rows with a filter (not one of the runtime's pictures)")
    return raw[:, 1:].reshape(h, w, kind)[:, :, :3]


def write_png(path, rgb: np.ndarray) -> None:
    h, w, _ = rgb.shape
    raw = np.zeros((h, w * 3 + 1), dtype=np.uint8)
    raw[:, 1:] = rgb.reshape(h, w * 3)

    def chunk(tag: bytes, body: bytes) -> bytes:
        return struct.pack(">I", len(body)) + tag + body + struct.pack(">I", zlib.crc32(tag + body) & 0xFFFFFFFF)

    Path(path).write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                           + chunk(b"IDAT", zlib.compress(raw.tobytes(), 3)) + chunk(b"IEND", b""))


def two(a_path: str, b_path: str, out: str | None) -> int:
    a, b = read_png(a_path).astype(np.int16), read_png(b_path).astype(np.int16)
    if a.shape != b.shape:
        print(f"sizes differ: {a.shape} and {b.shape}")
        return 1
    most = np.abs(a - b).max(axis=2)
    total = most.size
    over = lambda n: int((most > n).sum())  # noqa: E731
    print(f"{a.shape[1]}x{a.shape[0]}: {over(0)} of {total} pixels differ ({100 * over(0) / total:.3f} %), by more than 2: {over(2)} "
          f"({100 * over(2) / total:.3f} %), more than 8: {over(8)} ({100 * over(8) / total:.4f} %), more than 32: {over(32)} "
          f"({100 * over(32) / total:.4f} %); mean {most.mean():.4f}, greatest {int(most.max())}")
    h, w = most.shape
    print("share of pixels that differ by more than 8, in an 8 by 8 grid (percent):")
    for row in range(8):
        cells = [100 * float((most[row * h // 8:(row + 1) * h // 8, col * w // 8:(col + 1) * w // 8] > 8).mean()) for col in range(8)]
        print("  " + " ".join(f"{c:6.2f}" for c in cells))
    if out:
        loud = np.clip(most * 8, 0, 255).astype(np.uint8)
        write_png(out, np.stack([loud, loud, loud], axis=2))
    return 0


def figures(rgb: np.ndarray) -> tuple[float, float, float, float]:
    """Shares (percent) of strongly green, strongly magenta and black pixels, and of flat saturated 16x16 cells."""
    p = rgb.astype(np.int16)
    r, g, b = p[:, :, 0], p[:, :, 1], p[:, :, 2]
    green = (g > 160) & (r < 90) & (b < 90)
    magenta = (r > 160) & (b > 160) & (g < 90)
    black = (r < 8) & (g < 8) & (b < 8)
    h, w = r.shape
    hc, wc = h // 16, w // 16
    cells = p[:hc * 16, :wc * 16].reshape(hc, 16, wc, 16, 3)
    spread = cells.max(axis=(1, 3)) - cells.min(axis=(1, 3))
    mean = cells.mean(axis=(1, 3))
    flat = (spread.max(axis=2) <= 2) & ((mean.max(axis=2) - mean.min(axis=2)) > 150)
    return 100 * green.mean(), 100 * magenta.mean(), 100 * black.mean(), 100 * flat.mean()


ANSI = re.compile(r"\x1b\[[0-9;]*m")
PHASE = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z.*A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: \d+ frames, .* (\d+) draws a frame")


def by_phase(run: str, frames: str, sheets: str | None, draws: int) -> int:
    phases = []
    with open(Path(run) / "run.log", encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            m = PHASE.match(ANSI.sub("", raw))
            if m:
                t = datetime.datetime.strptime(m.group(1)[:26], "%Y-%m-%dT%H:%M:%S.%f").replace(tzinfo=datetime.timezone.utc).timestamp()
                phases.append((t, int(m.group(2)), int(m.group(3)), m.group(4), int(m.group(5))))
    if not phases:
        print("no A/B phases in the log")
        return 1
    sets: dict[int, list[tuple[int, Path]]] = {}
    names = {}
    outside = 0
    for path in Path(frames).glob("frame-*.png"):
        number = path.stem.split("-")[1]
        if not number.isdigit():
            continue
        at = os.path.getmtime(path)
        phase = next(((i, p) for i, p in enumerate(phases) if at <= p[0]), None)
        # (A frame within a second of a phase's start may be of the phase before.)
        if phase is None or phase[1][4] < draws or (phase[0] and at < phases[phase[0] - 1][0] + 1.0):
            outside += 1
            continue
        sets.setdefault(phase[1][2], []).append((int(number), path))
        names[phase[1][2]] = phase[1][3]
    print(f"{sum(len(v) for v in sets.values())} frames inside phases in the world, {outside} outside or within a second of a change")
    print("set of switches: frames; green share median / p99 / max; magenta p90 / p99 / max; black median / p90; flat saturated cells p99 / max (percent)")
    for bits in sorted(sets):
        mine = sorted(sets[bits])
        got = np.array([figures(read_png(path)) for _, path in mine])
        q = lambda col, pct: float(np.percentile(got[:, col], pct))  # noqa: E731
        print(f"  bits {bits} [{names[bits]}]: {len(mine)}; {q(0, 50):.3f} / {q(0, 99):.3f} / {q(0, 100):.3f}; "
              f"{q(1, 90):.2f} / {q(1, 99):.2f} / {q(1, 100):.2f}; {q(2, 50):.1f} / {q(2, 90):.1f}; {q(3, 99):.2f} / {q(3, 100):.2f}")
        if sheets:
            pick = [mine[i * (len(mine) - 1) // 11] for i in range(12)] if len(mine) >= 12 else mine
            pictures = [read_png(path)[::2, ::2] for _, path in pick]
            h, w, _ = pictures[0].shape
            sheet = np.zeros((3 * h, 4 * w, 3), dtype=np.uint8)
            for i, picture in enumerate(pictures[:12]):
                sheet[(i // 4) * h:(i // 4 + 1) * h, (i % 4) * w:(i % 4 + 1) * w] = picture[:h, :w]
            Path(sheets).mkdir(parents=True, exist_ok=True)
            write_png(Path(sheets) / f"sheet-bits{bits}.png", sheet)
            print("    sheet of frames " + " ".join(str(n) for n, _ in pick))
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("pictures", nargs="*")
    ap.add_argument("--out")
    ap.add_argument("--run")
    ap.add_argument("--frames")
    ap.add_argument("--sheets")
    ap.add_argument("--draws", type=int, default=500)
    a = ap.parse_args()
    if a.run and a.frames:
        return by_phase(a.run, a.frames, a.sheets, a.draws)
    if len(a.pictures) != 2:
        ap.error("two pictures, or --run and --frames")
    return two(a.pictures[0], a.pictures[1], a.out)


if __name__ == "__main__":
    sys.exit(main())
