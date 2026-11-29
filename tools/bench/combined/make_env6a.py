"""Writes the switch set of the split run combined6a: run 6's (combined6-env.txt) with exactly
VICTORY_OWN_TEXTURES and VICTORY_OWN_TEXTURES_SAMPLE taken out (textures stay on the old path),
every frame of film 160-172 s captured at full size (VICTORY_CAPTURE_DENSE, box of 1 pixel), and
its own capture and timeline folders (outputs only). Prints each change.
Usage: python -I make_env6a.py <combined6-env.txt> <out env file> <rootlayout-exe dir>"""
import sys
from pathlib import Path

source, out, folder = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
env = {}
for line in source.read_text(encoding="utf-8").splitlines():
    key, _, value = line.partition("=")
    if key:
        env[key] = value
changes = []


def drop(key):
    assert key in env, key
    changes.append(f"- {key}={env.pop(key)}")


def put(key, value):
    old = env.get(key)
    if old != value:
        changes.append(f"{'~' if old is not None else '+'} {key}={value}" + (f" (was {old})" if old is not None else ""))
    env[key] = value


# The one difference that matters: textures on the old path.
drop("VICTORY_OWN_TEXTURES")
drop("VICTORY_OWN_TEXTURES_SAMPLE")
# Outputs only: every presented frame of film 160-172 s at full size into dense.vfr, and the run's
# own folders (run 6's are kept as they are).
put("VICTORY_CAPTURE_DENSE", "160-172")
put("VICTORY_CAPTURE_DENSE_DIV", "1")
put("VICTORY_CAPTURE", str(folder / "frames-combined6a"))
put("VICTORY_TIMELINE", f"198,8,{folder / 'tl-combined6a' / 'timeline.json'}")
assert env["VICTORY_CACHE_DIR"] == str(folder / "cache-place")
assert env.get("VICTORY_OWN_RESOURCES") == "1"
assert "VICTORY_AB" not in env
out.write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8", newline="\n")
print("\n".join(changes))
print(f"{len(env)} switches written to {out}")
