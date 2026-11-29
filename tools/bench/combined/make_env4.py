"""Writes the switch set of the run combined4: combined3's recorded set (its result.json, the same
94 switches as combined3-env.txt) with the differences of the combined4 brief.
Usage: python -I make_env4.py <combined3 result.json> <out env file> <rootlayout-exe dir>"""
import json
import sys
from pathlib import Path

source, out, folder = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
env = dict(json.loads(source.read_text(encoding="utf-8"))["meta"]["env"])
changes = []


def drop(key):
    if key in env:
        changes.append(f"- {key}={env.pop(key)}")


def put(key, value):
    old = env.get(key)
    if old != value:
        changes.append(f"{'~' if old is not None else '+'} {key}={value}" + (f" (was {old})" if old is not None else ""))
    env[key] = value


# VICTORY_HEAP_NOTES is on by default now and not alternated; VICTORY_INDIRECT_REPEAT not set.
drop("VICTORY_HEAP_NOTES")
drop("VICTORY_INDIRECT_REPEAT")
assert env.get("VICTORY_INDIRECT_COSTS") == "1" and env.get("VICTORY_CAPTURE_ASIDE") == "1"
# The new lines and the check of merged reads.
put("VICTORY_TEXWAIT", "1")
put("VICTORY_STREAM_LAG", "1")
put("VICTORY_DSTORAGE_MERGE_CHECK", "100")
# Two entries: four combinations, one 8 s phase each (ab.rs); FLIP_AT_LANDING and RECHECK_LEAN
# joined by '+' change together.
put("VICTORY_AB", "8,VICTORY_DSTORAGE_MERGE,VICTORY_FLIP_AT_LANDING+VICTORY_RECHECK_LEAN")
# Timeline: 8 frames each in phases 24-27 (bits 0, 1, 2, 3). combined3 asked 196+204+212+220 and
# its windows began 2.2, 1.3, 1.3, 1.3 s into their phases (the timeline's clock 1.8 s ahead of the
# phases' for the first window, 2.7 s for the others); bh-l1 measured 0.15 and 1.2-1.5 s. Two
# seconds later each: 4.2 and 3.3 s into the phase by combined3's offsets, 5.9 and 4.5-4.8 s by
# bh-l1's.
put("VICTORY_TIMELINE", f"198+206+214+222,8,{folder / 'tl-combined4' / 'timeline.json'}")
# The read census in three windows of film seconds, outside the timeline's (which fell at film
# 123-146 s in combined3): before the bar, at the first cut, near the end.
put("VICTORY_READ_SITES", "0x948a00000+0x4fd00000")
put("VICTORY_READ_SITES_CENSUS", "1")
put("VICTORY_READ_SITES_WORLD", "1")
put("VICTORY_READ_SITES_AT", "60,100,236")
put("VICTORY_READ_SITES_FRAMES", "20")
# Capture as combined3's, plus full size in the first seconds after the cuts (about 100, 157,
# 165, 177 s; the film's seconds shift by a few between runs, so a few seconds around each).
full = sorted(
    set(int(s) for s in env["VICTORY_CAPTURE_FULL"].split(","))
    | set(range(98, 105)) | set(range(155, 161)) | set(range(163, 168)) | set(range(175, 181))
)
put("VICTORY_CAPTURE_FULL", ",".join(str(s) for s in full))
put("VICTORY_CAPTURE", str(folder / "frames-combined4"))
put("VICTORY_CACHE_DIR", str(folder / "cache-place"))
out.write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8")
print("\n".join(changes))
print(f"{len(env)} switches written to {out}")
