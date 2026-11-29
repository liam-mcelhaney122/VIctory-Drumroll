"""Writes the switch set of the run combined3: combined2's recorded set (result.json, which holds
launch-settings.txt as it was then plus that run's --env) with the differences of the combined3
brief. Usage: python -I make_env3.py <combined2 result.json> <out env file> <rootlayout-exe dir>"""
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


# Fault books: left out (their writes are large and not asked for).
for key in ("VICTORY_FAULT_BOOK", "VICTORY_FAULT_BOOK_AT", "VICTORY_FAULT_BOOK_WORLD"):
    drop(key)
# Capture lighter: no dense stream (combined2 wrote 1,683 MB of it), full size at a short list.
drop("VICTORY_CAPTURE_DENSE")
full = list(range(120, 153, 2)) + [156, 160, 165, 168, 172, 177, 180, 182, 186, 190]
put("VICTORY_CAPTURE_FULL", ",".join(str(s) for s in full))
put("VICTORY_CAPTURE", str(folder / "frames-combined3"))
# The new switches.
put("VICTORY_INDIRECT_COSTS", "1")
put("VICTORY_CAPTURE_ASIDE", "1")
put("VICTORY_AB", "8,VICTORY_HEAP_NOTES,VICTORY_INDIRECT_REPEAT")
# Timeline: 8 frames each, mid-phase of A/B phases 24 to 27 (bits 0, 1, 2, 3).
put("VICTORY_TIMELINE", f"196+204+212+220,8,{folder / 'tl-combined3' / 'timeline.json'}")
# The read census of the write-combined heap, one window after the timeline's, near the film's end
# (fast/submitpath 494658d4d; VICTORY_SAFE_COPY left at its default).
put("VICTORY_READ_SITES", "0x948a00000+0x4fd00000")
put("VICTORY_READ_SITES_CENSUS", "1")
put("VICTORY_READ_SITES_WORLD", "1")
put("VICTORY_READ_SITES_AT", "236")
put("VICTORY_READ_SITES_FRAMES", "20")
put("VICTORY_CACHE_DIR", str(folder / "cache-place"))
out.write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8")
print("\n".join(changes))
print(f"{len(env)} switches written to {out}")
