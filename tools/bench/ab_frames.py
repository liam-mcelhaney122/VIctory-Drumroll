"""The frames a run saved (VICTORY_CAPTURE, VICTORY_CAPTURE_WORLD: every 8th world frame), by A/B phase.

    python tools/bench/ab_frames.py <log> <capture folder> <seconds a phase> <switch> [<switch> ...]

Every saved world frame is read (the runtime's own PNG: 8-bit RGB, no row filter) and measured:
mean brightness, the share of pixels that are nearly black, strongly green or strongly magenta
(what a missing or wrong buffer tends to draw), and how far it is from the saved frame before it
and the one after it on a 32x18 grid of brightness. A "blip" is a frame that stands apart from
both its neighbours while those two agree with each other: a picture that came and went within 16
frames. Counted per switch, on against off; the blips are listed with their phase.
"""
import re
import statistics
import struct
import sys
import zlib
from datetime import datetime
from pathlib import Path

import numpy as np

log, folder, seconds, switches = sys.argv[1], Path(sys.argv[2]), float(sys.argv[3]), sys.argv[4:]
ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
short = [s.replace("VICTORY_", "") for s in switches]


def when(line):
    m = STAMP.match(line)
    return datetime.fromisoformat(m.group(1)).timestamp() if m else None


def read_png(path):
    data = path.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", path
    at, idat, size = 8, [], None
    while at < len(data):
        n, kind = struct.unpack(">I4s", data[at : at + 8])
        body = data[at + 8 : at + 8 + n]
        if kind == b"IHDR":
            w, h, depth, colour = struct.unpack(">IIBB", body[:10])
            assert (depth, colour) == (8, 2), (path, depth, colour)
            size = (w, h)
        elif kind == b"IDAT":
            idat.append(body)
        at += 12 + n
    w, h = size
    raw = np.frombuffer(zlib.decompress(b"".join(idat)), dtype=np.uint8).reshape(h, w * 3 + 1)
    assert not raw[:, 0].any(), f"{path}: a row filter"
    return raw[:, 1:].reshape(h, w, 3)


phase_ends, saved, world = [], [], None
for raw in open(log, encoding="utf-8", errors="replace"):
    line = ANSI.sub("", raw)
    t = when(line)
    if t is None:
        continue
    m = re.search(r"A/B phase (\d+) bits (\d+)", line)
    if m:
        phase_ends.append((t, int(m.group(1))))
        continue
    if "the first frame of 500 draws or more" in line:
        world = t
        continue
    m = re.search(r"frame saved.*?frame-(\d+)\.png|frame-(\d+)\.png.*?frame saved", line)
    if m and world is not None:
        saved.append((t, int(m.group(1) or m.group(2))))
if not phase_ends or not saved:
    sys.exit(f"{len(phase_ends)} phase lines, {len(saved)} saved world frames")
start = phase_ends[0][0] - seconds * (phase_ends[0][1] + 1)
n_sw = len(switches)

rows = []
for t, n in saved:
    path = folder / f"frame-{n}.png"
    if not path.exists():
        continue
    px = read_png(path).astype(np.int16)
    r, g, b = px[..., 0], px[..., 1], px[..., 2]
    lum = (r * 2 + g * 5 + b) / 8.0
    h, w = lum.shape
    grid = lum[: h - h % 18, : w - w % 32].reshape(18, h // 18, 32, w // 32).mean(axis=(1, 3))
    phase = int((t - start) / seconds)
    rows.append({
        "n": n, "t": t - start, "phase": phase, "bits": phase % (1 << n_sw), "into": (t - start) - phase * seconds,
        "bright": float(lum.mean()), "black": float((lum < 6).mean() * 100),
        "green": float(((g > 160) & (r < 90) & (b < 90)).mean() * 100),
        "magenta": float(((r > 160) & (b > 160) & (g < 90)).mean() * 100),
        "grid": grid,
    })
rows.sort(key=lambda r: r["n"])
for i, r in enumerate(rows):
    before = rows[i - 1]["grid"] if i > 0 else None
    after = rows[i + 1]["grid"] if i + 1 < len(rows) else None
    r["step"] = float(np.abs(r["grid"] - before).mean()) if before is not None else 0.0
    r["blip"] = False
    if before is not None and after is not None:
        apart = min(float(np.abs(r["grid"] - before).mean()), float(np.abs(r["grid"] - after).mean()))
        around = float(np.abs(after - before).mean())
        # Stands apart from both, and they agree: at least 6 grey levels of 255 on average, three times what lies between them.
        r["apart"], r["around"] = apart, around
        r["blip"] = apart >= 6.0 and apart >= 3.0 * max(around, 1.0)

print(f"{len(rows)} saved world frames read from {folder} ({rows[0]['n']} to {rows[-1]['n']}); phases of {seconds:.0f} s\n")
print("| switch | frames off / on | brightness, median off | on | nearly black %, median off | on | most green % off | on | most magenta % off | on | step from the frame before, median off | on | blips off | on |")
print("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|")
for k, name in enumerate(short):
    off = [r for r in rows if not r["bits"] >> k & 1]
    on = [r for r in rows if r["bits"] >> k & 1]
    if not off or not on:
        continue
    med = lambda part, key: statistics.median(r[key] for r in part)
    most = lambda part, key: max(r[key] for r in part)
    print(
        f"| {name} | {len(off)} / {len(on)} | {med(off, 'bright'):.1f} | {med(on, 'bright'):.1f} | {med(off, 'black'):.1f} | {med(on, 'black'):.1f} | {most(off, 'green'):.3f} | "
        f"{most(on, 'green'):.3f} | {most(off, 'magenta'):.3f} | {most(on, 'magenta'):.3f} | {med(off, 'step'):.2f} | {med(on, 'step'):.2f} | "
        f"{sum(r['blip'] for r in off)} | {sum(r['blip'] for r in on)} |"
    )
print("\nblips (a saved frame apart from the one before and the one after, which agree):")
for r in rows:
    if r["blip"]:
        on = " + ".join(s for k, s in enumerate(short) if r["bits"] >> k & 1) or "all off"
        print(f"  frame {r['n']} at {r['t']:.1f} s ({r['into']:.1f} s into phase {r['phase']}, {on}): apart {r['apart']:.1f}, its neighbours {r['around']:.1f} from each other, brightness {r['bright']:.1f}")
print("\nframes by phase (phase, on, frames, median brightness):")
by = {}
for r in rows:
    by.setdefault(r["phase"], []).append(r)
for phase in sorted(by):
    part = by[phase]
    on = " + ".join(s for k, s in enumerate(short) if part[0]["bits"] >> k & 1) or "all off"
    print(f"  {phase:3d} {on:40s} {len(part):3d} {statistics.median(r['bright'] for r in part):6.1f}  frames {part[0]['n']}..{part[-1]['n']}")
