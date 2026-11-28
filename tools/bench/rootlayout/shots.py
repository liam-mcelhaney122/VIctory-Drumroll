"""Shot by shot from a second of the film on: a run's dense capture against a reference run's, for
judging whether meshes and backgrounds are whole at the start of each shot. Reads the captures,
writes pictures and a table into <out>.

    python shots.py <tools/bench folder> <capture> <reference capture> <out folder> [--from 100] [--to 250] [--above 12]

- The cuts of the run: frames of the world 12 or more apart from the frame before (as cuts.py);
  cuts less than 0.35 s apart count as one (its last frame begins the shot).
- For each shot two probes: 0.5 s after its start and 0.4 s before its end (one, in the middle,
  for a shot under 1.2 s). The reference's frame for a probe is the one most alike (the pictures at
  an eighth of the dense size, mean absolute difference) within 8 s of where the last matched
  probe put the film; a probe whose best is over --alike (10) is not matched and takes the
  reference frame at the film place of the last match (said in the table).
- Detail: the mean absolute Laplacian of the luma of the dense picture (480x270), the run's over
  the reference's. A coarse mesh or a missing background lowers it; a different camera place does
  too, so it only orders the shots for looking.
- Pictures: for each probe the run's saved frame nearest to it inside the shot (frame-N.png, half
  size) above the reference's nearest saved frame, as shot-<second>-<a|b>.png, and the names of the
  full-size files of the same frames where they exist.
"""
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, sys.argv[1])
from flashes import Stream, write_png  # noqa: E402
from picdiff import read_png  # noqa: E402

args = sys.argv[5:]


def opt(name, default):
    return float(args[args.index(name) + 1]) if name in args else default


lo, hi, above, alike = opt("--from", 100.0), opt("--to", 250.0), opt("--above", 12.0), opt("--alike", 10.0)
mine_dir, ref_dir, out = Path(sys.argv[2]), Path(sys.argv[3]), Path(sys.argv[4])
out.mkdir(parents=True, exist_ok=True)


class Run:
    def __init__(self, folder):
        self.folder = folder
        self.stream = Stream(folder)
        self.world = [(i, f) for i, f in enumerate(self.stream.frames) if f.world_frame > 0]
        t0 = self.world[0][1].ms
        self.sec = np.array([(f.ms - t0) / 1000.0 for _, f in self.world])
        self.frame = np.array([f.frame for _, f in self.world])
        self.saved = sorted(int(p.stem.split("-")[1]) for p in folder.glob("frame-*.png") if p.stem.split("-")[1].isdigit())
        self.full = {int(p.stem.split("-")[1]): p.name for p in folder.glob("full-*.png")}
        self._sig = {}

    def picture(self, k):
        return self.stream.picture(self.world[k][0])

    def luma(self, k):
        p = self.picture(k).astype(np.float32)
        return 0.299 * p[:, :, 0] + 0.587 * p[:, :, 1] + 0.114 * p[:, :, 2]

    def sig(self, k):
        if k not in self._sig:
            y = self.luma(k)
            h, w = y.shape[0] // 8 * 8, y.shape[1] // 8 * 8
            self._sig[k] = y[:h, :w].reshape(h // 8, 8, w // 8, 8).mean(axis=(1, 3))
        return self._sig[k]

    def detail(self, k):
        y = self.luma(k)
        lap = 4 * y[1:-1, 1:-1] - y[:-2, 1:-1] - y[2:, 1:-1] - y[1:-1, :-2] - y[1:-1, 2:]
        return float(np.abs(lap).mean())

    def at(self, s):
        return int(np.argmin(np.abs(self.sec - s)))

    def saved_near(self, frame, first, last):
        """The saved frame nearest to `frame` within [first, last] (frame numbers); None if none."""
        inside = [n for n in self.saved if first <= n <= last]
        return min(inside, key=lambda n: abs(n - frame)) if inside else None


mine, ref = Run(mine_dir), Run(ref_dir)

# The run's cuts.
ks = [k for k in range(len(mine.sec)) if lo - 6.0 <= mine.sec[k] <= hi]
cuts = []
before = None
for k in ks:
    p = mine.picture(k).astype(np.int16)
    if before is not None and before.shape == p.shape and float(np.abs(p - before).mean()) >= above:
        if cuts and mine.sec[k] - mine.sec[cuts[-1]] < 0.35:
            cuts[-1] = k
        else:
            cuts.append(k)
    before = p
if not cuts or mine.sec[cuts[0]] > lo:
    cuts.insert(0, ks[0])
shots = [(cuts[i], (cuts[i + 1] - 1) if i + 1 < len(cuts) else ks[-1]) for i in range(len(cuts))]
shots = [(a, b) for a, b in shots if mine.sec[b] >= lo]

offset = None
rows = []
print(f"{len(shots)} shots from {lo:.0f} s on; the run {mine_dir.name}, the reference {ref_dir.name}")
print("shot  from     len  probe    frame |  ref s  ref frame  apart  matched | detail run   ref  ratio | pictures")
for n, (a, b) in enumerate(shots):
    start, end = float(mine.sec[a]), float(mine.sec[b])
    length = end - start
    if length < 1.2:
        probes = [("a", (start + end) / 2)]
    else:
        # The start, then every 4 s of a long shot, then the end.
        times = [start + 0.5] + [start + 0.5 + 4.0 * j for j in range(1, int((length - 1.4) // 4.0) + 1)] + [max(start + 0.5, end - 0.4)]
        probes = [("abcdefghijklmnopqrstuvwxyz"[j % 26], s) for j, s in enumerate(times)]
    for tag, s in probes:
        k = min(max(mine.at(s), a), b)
        centre = float(mine.sec[k]) + (offset if offset is not None else 0.0)
        # The film runs on the clock: once placed, the reference is looked for close by only (a
        # wide window finds look-alikes of a faulty picture elsewhere in the film).
        # looked for within 8 s, but a frame more than --near (1.5 s) from where the film was last
        # placed counts only if it is nearly the same picture (3 or less apart): the film's place
        # does shift by seconds in the first 100 s, and a faulty picture has look-alikes elsewhere.
        width = 8.0 if offset is not None else 20.0
        cand = np.nonzero(np.abs(ref.sec - centre) <= width)[0]
        if len(cand) == 0:
            continue
        mysig = mine.sig(k)
        d = np.array([float(np.abs(ref.sig(int(c)) - mysig).mean()) for c in cand])
        near = np.abs(ref.sec[cand] - centre) <= opt("--near", 1.5)
        pick = int(np.argmin(d))
        if offset is not None and not near[pick] and d[pick] > 3.0 and near.any():
            pick = int(np.argmin(np.where(near, d, np.inf)))
        best = int(cand[pick])
        apart = float(d[pick])
        matched = apart <= alike and (offset is None or near[pick] or apart <= 3.0)
        if matched:
            offset = float(ref.sec[best] - mine.sec[k])
            r = best
        else:
            r = ref.at(centre)
        dm, dr = mine.detail(k), ref.detail(r)
        # The saved frames nearest to the probes, inside the shot (the reference's within a second).
        mf = mine.saved_near(int(mine.frame[k]), int(mine.frame[a]), int(mine.frame[b]))
        rf = ref.saved_near(int(ref.frame[r]), int(ref.frame[r]) - 14, int(ref.frame[r]) + 14)
        name = f"shot-{start:05.1f}-{tag}.png"
        files = []
        try:
            top = read_png(mine_dir / f"frame-{mf}.png")[:, :, :3] if mf is not None else None
            bottom = read_png(ref_dir / f"frame-{rf}.png")[:, :, :3] if rf is not None else None
            if top is None:
                top = np.repeat(np.repeat(mine.picture(k), 2, axis=0), 2, axis=1)
            if bottom is None:
                bottom = np.repeat(np.repeat(ref.picture(r), 2, axis=0), 2, axis=1)
            w = max(top.shape[1], bottom.shape[1])
            pad = lambda p: np.pad(p, ((0, 0), (0, w - p.shape[1]), (0, 0)))  # noqa: E731
            write_png(out / name, np.concatenate([pad(top), np.zeros((6, w, 3), np.uint8), pad(bottom)], axis=0).astype(np.uint8))
            files.append(name)
        except Exception as e:  # a picture that does not read is said, the table goes on
            files.append(f"(no picture: {e})")
        files.append(f"run frame-{mf}.png" + (f" = {mine.full[mf]}" if mf in mine.full else "") if mf is not None else "run: no saved frame in the shot (dense picture doubled)")
        files.append(f"ref frame-{rf}.png" + (f" = {ref.full[rf]}" if rf in ref.full else "") if rf is not None else "ref: no saved frame near (dense picture doubled)")
        ratio = dm / dr if dr > 0 else 0.0
        rows.append((start, tag, ratio, matched))
        print(f"{n:3d} {start:7.1f} {length:6.1f} {float(mine.sec[k]):6.1f} {int(mine.frame[k]):8d} | {float(ref.sec[r]):6.1f} {int(ref.frame[r]):9d} {apart:6.1f}  {'yes' if matched else 'NO ':7s} | {dm:10.2f} {dr:5.2f} {ratio:6.2f} | {'; '.join(files)}")
unmatched = [f"{s:.1f}{t}" for s, t, _r, m in rows if not m]
low = [f"{s:.1f}{t} ({r:.2f})" for s, t, r, _m in rows if r < 0.75]
print(f"\nprobes not matched to a reference frame: {len(unmatched)} of {len(rows)}: {' '.join(unmatched)}")
print(f"probes with less than three quarters of the reference's detail: {len(low)}: {' '.join(low)}")
