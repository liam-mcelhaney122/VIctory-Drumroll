"""Writes the switch set of the run combined7: combined6's (combined6-env.txt) with the differences
of the combined7 brief and nothing else. Prints each change.
Usage: python -I make_env7.py <combined6-env.txt> <out env file> <rootlayout-exe dir> <check|off>
The last argument is VICTORY_OWN_TEXTURES: `check` keeps run 6's two texture lines, `off` takes
them out as the split run 6a did (the coordinator's word after 6a)."""
import sys
from pathlib import Path

source, out, folder, textures = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4]
assert textures in ("check", "off"), textures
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


def keep(key, value):
    assert env.get(key) == value, (key, env.get(key))


# Nothing alternates: the pool's block count and the host heap's layout are fixed at start.
assert "VICTORY_AB" not in env
# Stage A2 (fast/tablesfill): host tables written at the title's fill, from the view places; the
# pool patch to 144 blocks (the default of VICTORY_TABLES_AT_FILL_BLOCKS) comes with it. Every
# 64th fill and bind on a thread checked. The places stay as in run 6, their check at 64.
keep("VICTORY_VIEW_PLACES", "1")
keep("VICTORY_VIEW_PLACES_CHECK", "64")
put("VICTORY_TABLES_AT_FILL", "1")
put("VICTORY_TABLES_AT_FILL_CHECK", "64")
# 2^19 cells (the default 2^16): with about 10,000 live views (nativedesc.md 3.A, tablesfill.md
# 1.1) a view shares its cell with another about once in 50 (1 - e^(-10000/524288)), against
# about once in 7 with 2^16. Cost: 2 x 524,288 descriptors of 32 bytes in a heap the card does not
# see (32 MiB) and 524,288 cells of at most 192 bytes (at most 96 MiB, written whole at start).
put("VICTORY_VIEW_PLACES_CELLS", "524288")
# Step C1a (fast/hostlists0): the census of the stream alone, by pass; no host lists.
keep("VICTORY_THIN", "1")
put("VICTORY_LIST_CENSUS", "1")
assert "VICTORY_HOST_LISTS" not in env and "VICTORY_HOST_LISTS_ORACLE" not in env
# fast/landread's check form, with the read census moved from the general heap (answered by run
# 6) to the pool of run 4's census; the windows as run 6's.
put("VICTORY_LAND_READ_ONLY", "check")
put("VICTORY_READ_SITES", "0x948a00000+0x4fd00000")
keep("VICTORY_READ_SITES_CENSUS", "1")
keep("VICTORY_READ_SITES_WORLD", "1")
keep("VICTORY_READ_SITES_AT", "60,112,177")
keep("VICTORY_READ_SITES_FRAMES", "10,20,20")
# As run 6.
keep("VICTORY_MEMORY_ANNOUNCED", "check")
keep("VICTORY_DSTORAGE_MERGE", "1")
keep("VICTORY_DSTORAGE_MERGE_CHECK", "100")
keep("VICTORY_OWN_RESOURCES", "1")
# The own heap's revision (fast/ownheap fba035ab8, on the coordinator's word): its check at level
# 1 (no read of card memory; a mutex and a map lookup at each event).
keep("VICTORY_OWN_HEAP", "1")
put("VICTORY_OWN_HEAP_CHECK", "1")
if textures == "check":
    keep("VICTORY_OWN_TEXTURES", "check")
    keep("VICTORY_OWN_TEXTURES_SAMPLE", "16")
else:
    drop("VICTORY_OWN_TEXTURES")
    drop("VICTORY_OWN_TEXTURES_SAMPLE")
# One timeline window of 8 frames at film 135 s, in the quiet stretch 120-150 s, clear of the
# census windows (112 s, 20 frames, about 1 s; 177 s): VICTORY_TIMELINE_WORLD=1 counts the
# window's seconds from the world's first frame (crate::capture::world_began, which needs
# VICTORY_CAPTURE_WORLD), not from the process's start.
keep("VICTORY_CAPTURE_WORLD", "1")
keep("VICTORY_CAPTURE_ASIDE", "1")
put("VICTORY_TIMELINE", f"135,8,{folder / 'tl-combined7' / 'timeline.json'}")
put("VICTORY_TIMELINE_WORLD", "1")
# Captures: run 6's full captures and sheets, plus every frame of film 160-172 s at full size
# (as run 6a: a box of one pixel).
put("VICTORY_CAPTURE", str(folder / "frames-combined7"))
put("VICTORY_CAPTURE_DENSE", "160-172")
put("VICTORY_CAPTURE_DENSE_DIV", "1")
keep("VICTORY_CACHE_DIR", str(folder / "cache-place"))
for key in env:
    assert not key.startswith("VICTORY_WARM_"), key
out.write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8", newline="\n")
print("\n".join(changes))
print(f"{len(env)} switches written to {out}")
