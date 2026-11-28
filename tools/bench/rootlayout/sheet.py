"""A sheet of twelve of a run's saved frames (and the loud-colour figures over all of them), for a
run without A/B phases. Uses tools/bench/picdiff.py's reader.

    python sheet.py <frames folder> <sheet.png> [--from <frame number>] [--pick n,n,...] [--full]
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import numpy as np  # noqa: E402
import picdiff  # noqa: E402

folder, out = Path(sys.argv[1]), sys.argv[2]
start = int(sys.argv[sys.argv.index("--from") + 1]) if "--from" in sys.argv else 0
frames = sorted((int(p.stem.split("-")[1]), p) for p in folder.glob("frame-*.png") if p.stem.split("-")[1].isdigit())
frames = [(n, p) for n, p in frames if n >= start and p.stat().st_size > 100_000]
if "--pick" in sys.argv:
    want = [int(x) for x in sys.argv[sys.argv.index("--pick") + 1].split(",")]
    pick = [(n, p) for n, p in frames if n in want]
else:
    got = np.array([picdiff.figures(picdiff.read_png(p)) for _, p in frames])
    q = lambda col, pct: float(np.percentile(got[:, col], pct))  # noqa: E731
    print(f"{len(frames)} frames; green median/p99/max {q(0, 50):.3f}/{q(0, 99):.3f}/{q(0, 100):.3f}; magenta p90/p99/max {q(1, 90):.2f}/{q(1, 99):.2f}/{q(1, 100):.2f}; "
          f"black median/p90 {q(2, 50):.1f}/{q(2, 90):.1f}; flat saturated cells p99/max {q(3, 99):.2f}/{q(3, 100):.2f}")
    pick = [frames[i * (len(frames) - 1) // 11] for i in range(12)] if len(frames) >= 12 else frames
step = 1 if "--full" in sys.argv else 2
pictures = [picdiff.read_png(p)[::step, ::step] for _, p in pick]
h, w, _ = pictures[0].shape
cols = 4 if len(pictures) > 4 else len(pictures)
rows = (len(pictures) + cols - 1) // cols
sheet = np.zeros((rows * h, cols * w, 3), dtype=np.uint8)
for i, picture in enumerate(pictures):
    sheet[(i // cols) * h:(i // cols + 1) * h, (i % cols) * w:(i % cols + 1) * w] = picture[:h, :w]
picdiff.write_png(out, sheet)
print("sheet of frames " + " ".join(str(n) for n, _ in pick), "size", sheet.shape)
