"""Frame time of an A/B run's phases against a reference run over the same milliseconds of the world
(both dense captures; the film runs on the clock, so the same window is the same shots).

    python windows.py <capture of the A/B run> <capture of the reference> [--settle 1000]

Per set: the phases' mean frame time (window / frames in it, the first `--settle` ms of a phase left
out), the reference's over the same windows, and the ratio of the two sums.
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from flashes import Stream  # noqa: E402

settle = float(sys.argv[sys.argv.index("--settle") + 1]) if "--settle" in sys.argv else 1000.0
a, r = Stream(Path(sys.argv[1])), Stream(Path(sys.argv[2]))


def world(s):
    """(ms since the first frame of the world, frame) of the frames in the world."""
    fs = [f for f in s.frames if f.world_frame > 0]
    t0 = fs[0].ms
    return [(f.ms - t0, f) for f in fs]


wa, wr = world(a), world(r)
print(f"world frames: {len(wa)} over {wa[-1][0] / 1000:.1f} s; reference {len(wr)} over {wr[-1][0] / 1000:.1f} s")
phases = {}
for t, f in wa:
    p = phases.setdefault(f.phase, [f.bits, t, t, 0])
    p[2] = t
    p[3] += 1
sets = {}
end = wr[-1][0]
for k in sorted(phases):
    bits, t0, t1, _ = phases[k]
    lo, hi = t0 + settle, t1
    if hi - lo < 3000 or hi > end:
        continue
    na = sum(1 for t, _ in wa if lo <= t < hi)
    nr = sum(1 for t, _ in wr if lo <= t < hi)
    if na == 0 or nr == 0:
        continue
    s = sets.setdefault(bits, [0.0, 0, 0, 0])
    s[0] += hi - lo
    s[1] += na
    s[2] += nr
    s[3] += 1
names = a.switches
print("set  phases  ms a frame  reference in the same windows  ratio  switches on")
for bits in sorted(sets):
    ms, na, nr, n = sets[bits]
    on = " ".join(x.replace("VICTORY_OWN_BUFFER_", "") for i, x in enumerate(names) if bits >> i & 1) or "(none)"
    print(f"{bits:3d}  {n:6d}  {ms / na:10.1f}  {ms / nr:29.1f}  {nr / na:5.2f}  {on}")
