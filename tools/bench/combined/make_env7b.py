"""Writes the sets of combined7's warm (combined7w) and repeat (combined7b) from combined7-env.txt.
Only the output folders differ (so run 7's frames and timeline are not written over); the warm
adds VICTORY_SAVE_AT_CLOSE=1 (a binary of f3d5a261f or later reads it; run 7's binary ignores it).
Usage: python -I make_env7b.py <combined7-env.txt> <rootlayout-exe dir> <out dir>"""
import sys
from pathlib import Path

source, folder, out = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
base = {}
for line in source.read_text(encoding="utf-8").splitlines():
    key, _, value = line.partition("=")
    if key:
        base[key] = value
assert base["VICTORY_TIMELINE"].endswith(str(folder / "tl-combined7" / "timeline.json")), base["VICTORY_TIMELINE"]
assert base["VICTORY_CAPTURE"] == str(folder / "frames-combined7"), base["VICTORY_CAPTURE"]
assert "VICTORY_SAVE_AT_CLOSE" not in base
for label, extra in (("combined7w", {"VICTORY_SAVE_AT_CLOSE": "1"}), ("combined7b", {})):
    env = dict(base)
    env["VICTORY_TIMELINE"] = base["VICTORY_TIMELINE"].replace("tl-combined7", f"tl-{label}")
    env["VICTORY_CAPTURE"] = str(folder / f"frames-{label}")
    env.update(extra)
    differs = sorted(k for k in env if env[k] != base.get(k))
    assert set(differs) <= {"VICTORY_TIMELINE", "VICTORY_CAPTURE", "VICTORY_SAVE_AT_CLOSE"}, differs
    path = out / f"{label}-env.txt"
    path.write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8", newline="\n")
    print(f"{path}: {len(env)} switches; differs from combined7-env.txt in {differs}")
