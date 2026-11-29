"""Writes the switch set of the split run combined8c: combined8b's (combined8b-env.txt) with
VICTORY_MEMORY_ANNOUNCED=check in place of =1 and the output folders of this run; nothing else.
Usage: python -I make_env8c.py <combined8b-env.txt> <out env file> <rootlayout-exe dir>"""
import sys
from pathlib import Path

source, out, folder = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
lines = source.read_text(encoding="utf-8").splitlines()
env = dict(line.partition("=")[::2] for line in lines if line)
assert env["VICTORY_MEMORY_ANNOUNCED"] == "1"
env["VICTORY_MEMORY_ANNOUNCED"] = "check"
assert "VICTORY_AB" not in env and "VICTORY_HOST_LISTS" not in env and "VICTORY_PROOF" not in env
assert env["VICTORY_TIMELINE"].endswith("tl-combined8b\\timeline.json")
env["VICTORY_TIMELINE"] = f"135,8,{folder / 'tl-combined8c' / 'timeline.json'}"
assert env["VICTORY_CAPTURE"].endswith("frames-combined8b")
env["VICTORY_CAPTURE"] = str(folder / "frames-combined8c")
out.write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8", newline="\n")
print(f"~ VICTORY_MEMORY_ANNOUNCED=check (was 1); folders of combined8c; {len(env)} switches written to {out}")
