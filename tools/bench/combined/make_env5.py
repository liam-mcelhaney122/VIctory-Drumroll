"""Writes the switch set of the run combined5: combined4's (combined4-env.txt) with the differences
of the combined5 brief. Prints each change.
Usage: python -I make_env5.py <combined4-env.txt> <out env file> <rootlayout-exe dir>"""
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
    if key in env:
        changes.append(f"- {key}={env.pop(key)}")


def put(key, value):
    old = env.get(key)
    if old != value:
        changes.append(f"{'~' if old is not None else '+'} {key}={value}" + (f" (was {old})" if old is not None else ""))
    env[key] = value


# Merged reads out of the alternation and unset; its check gone. Flip at the landing is the
# default now (not named); the lean re-check unset.
drop("VICTORY_DSTORAGE_MERGE_CHECK")
for key in ("VICTORY_DSTORAGE_MERGE", "VICTORY_FLIP_AT_LANDING", "VICTORY_RECHECK_LEAN", "VICTORY_HEAP_NOTES",
            "VICTORY_TITLE_ROOTS", "VICTORY_MOVED_ONLY", "VICTORY_READ_SITES_REARM", "VICTORY_BIND_SAME"):
    drop(key)
for key in ("VICTORY_TEXWAIT", "VICTORY_STREAM_LAG", "VICTORY_INDIRECT_COSTS", "VICTORY_CAPTURE_ASIDE"):
    assert env.get(key) == "1", key
# The bind's split and the shortcut's check; the shortcut alternated alone (two combinations, one
# 8 s phase each: bit = phase % 2).
put("VICTORY_BIND_SPLIT", "1")
put("VICTORY_BIND_SAME_CHECK", "64")
put("VICTORY_AB", "8,VICTORY_BIND_SAME")
# Timeline: 8 frames each, asked at process 198 and 206 s. combined4: the process clock 3.4 s ahead
# of the phases' (window 199.3 s = phase 24 + 3.89 s), asked 198 began at 199.3 and asked 206 at
# 209.8; the world 69.0 s after the first present. So phase 24 (bit 0, off) about 3 to 6.4 s in,
# phase 25 (bit 1, on) likewise: film about 127 and 137 s, in the quiet 113 to 153 s.
put("VICTORY_TIMELINE", f"198+206,8,{folder / 'tl-combined5' / 'timeline.json'}")
# The census at five film seconds (two steady stretches, two scene cuts, the end), 20 frames each,
# the old re-arm.
put("VICTORY_READ_SITES", "0x948a00000+0x4fd00000")
put("VICTORY_READ_SITES_CENSUS", "1")
put("VICTORY_READ_SITES_WORLD", "1")
put("VICTORY_READ_SITES_AT", "20,112,157,177,222")
put("VICTORY_READ_SITES_FRAMES", "20")
# Capture as combined4's (the same seconds); its own folders.
put("VICTORY_CAPTURE", str(folder / "frames-combined5"))
put("VICTORY_CACHE_DIR", str(folder / "cache-place"))
for key in env:
    assert not key.startswith("VICTORY_WARM_"), key
out.write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8", newline="\n")
print("\n".join(changes))
print(f"{len(env)} switches written to {out}")
