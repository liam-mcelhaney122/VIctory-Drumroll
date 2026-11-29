"""Run 10's picture verdict for one step against the reference run (run 9's judged run), from the
full captures (full-<frame>-<second>s.png) and the dense capture. Conservative: when in doubt, "not
whole". It cannot see a fault a thumbnail does not show (a shadow, a grade a few levels off): the
captures are kept for reading by eye; this only decides whether the series may go on.

    python -I picture10.py <reference capture folder> <step capture folder>

Each picture (inside the letterbox, y 70-1010) is reduced to a grid of 16 by 32 cells, each cell's
mean R, G, B. A step's full capture at second s is matched to the nearest reference picture (mean
absolute difference over cells and channels, in levels) among the reference's full captures within
s +- 8 s and its dense frames within s +- 8 s (both clocks count from the capture's world). The
limits were set on runs judged whole by eye (combined.md 16.3); a step is "whole" only if
  - it has the reference's number of full captures, give or take two (the film ran to its end),
  - no full capture is black (mean below 3 levels) where its nearest reference picture is not,
  - matched in order (a monotone alignment of least total distance: each capture to a reference
    picture not before the previous capture's), at least 85 % of its full captures lie nearer
    than 14 levels to their match, and none 60 or more (a picture unlike anything the reference
    shows in order near that second; whole runs reached 57 where a capture fell in the
    reference's gap between 104 and 120 s),
  - its dense capture has no more noise frames (densenoise.py's rule: picture noise above 5 times
    the stream's median) than the reference's, and it has one.
Prints one line per capture, the beach shot's colour (full captures at 160 to 163 s of both runs),
the summary, and a last line "picture: whole" or "picture: NOT whole (<reasons>)". Exit 0 whole,
1 not whole, 2 nothing to judge."""
import re
import sys
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parent))
from cardnoise import read_png  # noqa: E402
import flashes  # noqa: E402

WINDOW, NEAR, FAR, SHARE, COUNT, BLACK = 8, 14.0, 60.0, 0.85, 2, 3.0
ref_dir, step_dir = Path(sys.argv[1]), Path(sys.argv[2])


def captures(folder):
    rows = []
    for p in folder.glob("full-*.png"):
        m = re.match(r"full-(\d+)-(\d+)s\.png$", p.name)
        if m:
            rows.append((int(m.group(2)), int(m.group(1)), p))
    return sorted(rows)


def grid(img):
    body = img[70:1010, :, :3].astype(np.float32)
    h, w = body.shape[0] // 16 * 16, body.shape[1] // 32 * 32
    return body[:h, :w].reshape(16, h // 16, 32, w // 32, 3).mean(axis=(1, 3))


def noise(img):
    return float(np.abs(np.diff(img[70:1010, :, :3].astype(np.int16), axis=1)).mean())


def dense(folder):
    """(second, frame, grid) of every dense frame, and the count of noise frames; None if none."""
    if not (folder / "dense.vfr").exists():
        return None, None
    stream = flashes.Stream(folder)
    rows, noises = [], []
    for i, f in enumerate(stream.frames):
        img = stream.picture(i)
        rows.append(((f.ms - f.world_ms) / 1000.0, f.frame, grid(img)))
        noises.append(noise(img))
    stream.close()
    if not noises:
        return rows, None
    med = float(np.median(noises))
    return rows, sum(1 for n in noises if n > 5 * med)


ref, step = captures(ref_dir), captures(step_dir)
if not ref or not step:
    print(f"captures: reference {len(ref)}, step {len(step)}")
    print("picture: NOT whole (no captures to judge)")
    sys.exit(2)
ref_dense, ref_noise = dense(ref_dir)
step_dense, step_noise = dense(step_dir)
cands = [(float(s), f"full {f}", grid(read_png(p))) for s, f, p in ref]
if ref_dense:
    cands += [(s, f"dense {f}", g) for s, f, g in ref_dense]
if ref_dense:
    print(f"reference dense frames: {len(ref_dense)} at {ref_dense[0][0]:.1f}-{ref_dense[-1][0]:.1f} s")
reasons = []
if abs(len(step) - len(ref)) > COUNT:
    reasons.append(f"{len(step)} full captures against the reference's {len(ref)}")
# The order: a monotone alignment (each step capture to a reference picture whose second is not
# before the previous one's, within the window) of least total distance, by dynamic programming.
cands.sort(key=lambda c: c[0])
grids = [grid(read_png(p)) for s, f, p in step]
INF = float("inf")
m = len(cands)
cost = [[INF] * m for _ in step]
back = [[-1] * m for _ in step]
for i, (s, f, p) in enumerate(step):
    dist = [float(np.abs(grids[i] - cg).mean()) if abs(cs - s) <= WINDOW else INF for cs, cn, cg in cands]
    if i == 0:
        cost[0] = dist
        continue
    best, arg = INF, -1
    for j in range(m):
        if cost[i - 1][j] < best:
            best, arg = cost[i - 1][j], j
        if dist[j] < INF and best < INF:
            cost[i][j], back[i][j] = best + dist[j], arg
path = []
j = min(range(m), key=lambda k: cost[-1][k])
if cost[-1][j] == INF:
    reasons.append("no alignment of the step's captures to the reference's pictures in order")
else:
    for i in range(len(step) - 1, -1, -1):
        path.append(j)
        j = back[i][j]
    path.reverse()
near, worst = 0, (0.0, "")
for i, (s, f, p) in enumerate(step):
    if not path:
        break
    cs, cn, cg = cands[path[i]]
    d = float(np.abs(grids[i] - cg).mean())
    free = min(float(np.abs(grids[i] - c[2]).mean()) for c in cands if abs(c[0] - s) <= WINDOW)
    near += d < NEAR
    if d > worst[0]:
        worst = (d, p.name)
    black = float(grids[i].mean()) < BLACK and float(cg.mean()) >= BLACK
    print(f"{s:4d}s frame {f:6d}: in order to reference {cn} at {cs:6.1f} s, {d:6.2f} levels (nearest in any order {free:6.2f})" + (" BLACK" if black else ""))
    if black:
        reasons.append(f"{p.name} is black where the reference's {cn} is not")
    if d >= FAR:
        reasons.append(f"{p.name} in order nearest reference {cn} at {d:.1f} levels (limit {FAR:.0f})")
share = near / len(step)
print(f"summary: {len(step)} step captures, {len(ref)} reference; in order {near} ({share * 100:.0f} %) nearer than {NEAR:.0f} levels; farthest {worst[0]:.2f} ({worst[1]})")
if share < SHARE:
    reasons.append(f"only {share * 100:.0f} % of the captures nearer than {NEAR:.0f} levels to the reference (at least {SHARE * 100:.0f} %)")
for name, rows in (("reference", ref), ("step", step)):
    beach = [(s, read_png(p)[70:1010, :, :3].reshape(-1, 3).mean(axis=0)) for s, f, p in rows if 160 <= s <= 163]
    print(f"beach shot (full captures at 160-163 s), {name}: " + ("; ".join(f"{s} s rgb {c[0]:.1f} {c[1]:.1f} {c[2]:.1f}" for s, c in beach) or "none"))
print(f"dense noise frames: reference {ref_noise}, step {step_noise}")
if step_noise is None:
    reasons.append("the step has no dense capture to read")
elif ref_noise is not None and step_noise > ref_noise:
    reasons.append(f"{step_noise} dense noise frames against the reference's {ref_noise}")
elif ref_noise is None and step_noise > 0:
    reasons.append(f"{step_noise} dense noise frames (the reference has none to read)")
if reasons:
    print("picture: NOT whole (" + "; ".join(reasons) + ")")
    sys.exit(1)
print("picture: whole")
sys.exit(0)
