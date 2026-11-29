"""Writes the switch set of the split run combined8a: combined8's (combined8-env.txt) with exactly
VICTORY_VIEW_PLACES_AT_CREATE taken out and the output folders of this run; nothing else.
Usage: python -I make_env8a.py <combined8-env.txt> <out env file> <rootlayout-exe dir>"""
import sys
from pathlib import Path

source, out, folder = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
lines = source.read_text(encoding="utf-8").splitlines()
env = dict(line.partition("=")[::2] for line in lines if line)
assert env.pop("VICTORY_VIEW_PLACES_AT_CREATE") == "1"
assert "VICTORY_AB" not in env
assert env["VICTORY_TIMELINE"].startswith("135,8,") and env["VICTORY_TIMELINE"].endswith("tl-combined8\\timeline.json")
env["VICTORY_TIMELINE"] = f"135,8,{folder / 'tl-combined8a' / 'timeline.json'}"
assert env["VICTORY_CAPTURE"].endswith("frames-combined8")
env["VICTORY_CAPTURE"] = str(folder / "frames-combined8a")
out.write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8", newline="\n")
print(f"- VICTORY_VIEW_PLACES_AT_CREATE=1; timeline and capture folders of combined8a; {len(env)} switches written to {out}")
