"""One-frame regions of a dense capture: frames in which a sizeable part of the picture stands apart
from both neighbours while those two agree there (a stray triangle shown for one frame).

    python oneframe.py <capture folder> [--area 1.5] [--apart 10] [--agree 5] [--settle 1.0] [--save <folder>]

Per frame i: the share of pixels (of the 480x270 picture, by luma and by the largest channel
difference) where frame i lies at least `--apart` from frame i-1 and from frame i+1, while i-1 and
i+1 lie within `--agree` of each other. Frames with a share of `--area` percent or more are listed
with their second in the world and the A/B switches on, and counted per switch (frames in the first
`--settle` seconds of a phase left out). A frame whose neighbours disagree over most of the picture
(a cut of the film) cannot count: the agreeing pixels are few.
"""
import argparse
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from flashes import NO_AB, Stream, write_png  # noqa: E402

ap = argparse.ArgumentParser()
ap.add_argument("folder")
ap.add_argument("--area", type=float, default=1.5)
ap.add_argument("--apart", type=float, default=10.0)
ap.add_argument("--agree", type=float, default=5.0)
ap.add_argument("--settle", type=float, default=1.0)
ap.add_argument("--save")
a = ap.parse_args()

s = Stream(Path(a.folder))
n = len(s.frames)
found = []
phase_start = {}
for f in s.frames:
    phase_start.setdefault(f.phase, f.ms)
prev = s.picture(0).astype(np.int16)
cur = s.picture(1).astype(np.int16)
for i in range(1, n - 1):
    nxt = s.picture(i + 1).astype(np.int16)
    apart_prev = np.abs(cur - prev).max(axis=2)
    apart_next = np.abs(cur - nxt).max(axis=2)
    agree = np.abs(nxt - prev).max(axis=2)
    mask = (apart_prev >= a.apart) & (apart_next >= a.apart) & (agree <= a.agree)
    share = 100.0 * mask.mean()
    if share >= a.area:
        f = s.frames[i]
        ys, xs = np.nonzero(mask)
        found.append((i, f, share, (xs.min() * 4, ys.min() * 4, xs.max() * 4, ys.max() * 4), float((cur - (prev + nxt) // 2)[mask].mean())))
    prev, cur = cur, nxt

names = s.switches


def text(bits):
    if bits == NO_AB:
        return "(no A/B)"
    on = [names[k].replace("VICTORY_", "") for k in range(len(names)) if bits >> k & 1]
    return " | ".join(on) if on else "(all off)"


world0 = next((f.ms for f in s.frames if f.world_ms != 0xFFFFFFFFFFFFFFFF), s.frames[0].ms)
print(f"{n} frames; {len(found)} frames with a one-frame region of {a.area} % or more of the picture")
print("  frame        s   share  box (full picture)        light  phase  switches on")
for i, f, share, box, light in found:
    settling = (f.ms - phase_start[f.phase]) / 1000.0 < a.settle
    print(f"  {f.frame:6d} {(f.world_ms if f.world_ms != 0xFFFFFFFFFFFFFFFF else 0) / 1000.0:8.2f} {share:6.1f}%  {str(box):26s} {light:+6.1f}  {f.phase:5d}  {text(f.bits)}{'  [settling]' if settling else ''}")

# Per set of switches and per switch: frames that count, findings.
counted = [f for f in s.frames if (f.ms - phase_start[f.phase]) / 1000.0 >= a.settle and f.world_ms != 0xFFFFFFFFFFFFFFFF]
hits = [(i, f) for i, f, *_ in found if (f.ms - phase_start[f.phase]) / 1000.0 >= a.settle and f.world_ms != 0xFFFFFFFFFFFFFFFF]
print("\nby set of switches on: world frames that count, one-frame regions, per 1000 frames")
for bits in sorted({f.bits for f in counted}):
    fr = sum(1 for f in counted if f.bits == bits)
    h = sum(1 for _, f in hits if f.bits == bits)
    print(f"  {text(bits):50s} {fr:6d} {h:4d} {1000.0 * h / max(fr, 1):7.2f}")
print("\nper switch: frames on / off, findings on / off, per 1000 on / off")
for k, name in enumerate(names):
    on = sum(1 for f in counted if f.bits >> k & 1)
    off = len(counted) - on
    hon = sum(1 for _, f in hits if f.bits >> k & 1)
    hoff = len(hits) - hon
    print(f"  {name:40s} {on:6d} {off:6d}   {hon:4d} {hoff:4d}   {1000.0 * hon / max(on, 1):7.2f} {1000.0 * hoff / max(off, 1):7.2f}")

if a.save:
    out = Path(a.save)
    out.mkdir(parents=True, exist_ok=True)
    for i, f, *_ in found[:60]:
        strip = np.concatenate([s.picture(i - 1), s.picture(i), s.picture(i + 1)], axis=1)
        write_png(out / f"one-{f.frame:06d}.png", np.ascontiguousarray(strip))
