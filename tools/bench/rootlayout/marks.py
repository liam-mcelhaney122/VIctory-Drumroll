"""Running stacks of a run's stack samples that hold given marks, and the innermost frames under a mark.

    python marks.py <run folder> <mark>[,<mark>...] [--under <mark>]
"""
import collections
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import stacks as S  # noqa: E402

run = Path(sys.argv[1])
marks = sys.argv[2].split(",")
under = sys.argv[sys.argv.index("--under") + 1] if "--under" in sys.argv else None
counts = collections.Counter()
inner = collections.Counter()
callers = collections.Counter()
running = total = 0
for sample in sorted((run / "stacks").glob("sample-*.txt")):
    for frames in S.parse(sample.read_text(encoding="utf-8", errors="replace")):
        if not frames:
            continue
        total += 1
        if any(w in frames[0] for w in S.WAITS):
            continue
        running += 1
        for m in marks:
            if any(m in f for f in frames):
                counts[m] += 1
        if under and any(under in f for f in frames):
            at = next(i for i, f in enumerate(frames) if under in f)
            inner[frames[0][:110]] += 1
            # the frame just inside the mark (called by it)
            callers[frames[at - 1][:110] if at > 0 else "(itself)"] += 1
print(f"{total} stacks, {running} running")
for m in marks:
    print(f"  {m}: {counts[m]} ({counts[m] * 1000 / max(running, 1):.0f} per 1,000 running)")
if under:
    print(f"called directly by {under}:")
    for k, v in callers.most_common(14):
        print(f"  {v:4d}  {k}")
    print(f"innermost frames under {under}:")
    for k, v in inner.most_common(14):
        print(f"  {v:4d}  {k}")
