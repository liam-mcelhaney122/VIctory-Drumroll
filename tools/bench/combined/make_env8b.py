"""Writes the switch set of the split run combined8b: combined8a's (combined8a-env.txt) with exactly
VICTORY_HOST_LISTS, VICTORY_HOST_LISTS_ORACLE and VICTORY_PROOF taken out and the output folders
of this run; nothing else (VICTORY_LIST_CENSUS stays).
Usage: python -I make_env8b.py <combined8a-env.txt> <out env file> <rootlayout-exe dir>"""
import sys
from pathlib import Path

source, out, folder = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
lines = source.read_text(encoding="utf-8").splitlines()
env = dict(line.partition("=")[::2] for line in lines if line)
assert env.pop("VICTORY_HOST_LISTS") == "pass=0x111c540,pass=0x1353d40"
assert env.pop("VICTORY_HOST_LISTS_ORACLE") == "16"
assert env.pop("VICTORY_PROOF") == "1"
assert env["VICTORY_LIST_CENSUS"] == "1"
assert "VICTORY_AB" not in env and "VICTORY_VIEW_PLACES_AT_CREATE" not in env
assert env["VICTORY_TIMELINE"].endswith("tl-combined8a\\timeline.json")
env["VICTORY_TIMELINE"] = f"135,8,{folder / 'tl-combined8b' / 'timeline.json'}"
assert env["VICTORY_CAPTURE"].endswith("frames-combined8a")
env["VICTORY_CAPTURE"] = str(folder / "frames-combined8b")
out.write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8", newline="\n")
print(f"- VICTORY_HOST_LISTS, VICTORY_HOST_LISTS_ORACLE, VICTORY_PROOF; folders of combined8b; {len(env)} switches written to {out}")
