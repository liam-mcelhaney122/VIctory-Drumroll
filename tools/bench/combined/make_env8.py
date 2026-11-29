"""Writes the switch set of the run combined8: combined7's (combined7-env.txt) with the differences
of the combined8 brief and nothing else. Prints each change.
Usage: python -I make_env8.py <combined7-env.txt> <out env file> <rootlayout-exe dir> [stage ...]
The stages named after the folder are those merged so far, each adding its switches:
  rest              stage A's branch (fast/nativedesc cafebb880, A2 + A3 + places per copy):
                    VICTORY_TABLES_REST=1, _CHECK=64, VICTORY_VIEW_PLACES_CELLS unset (2^17 places
                    in sets of four)
  hostlists=<value> the revised stage C0 (fast/hostlists0 171c63998): VICTORY_HOST_LISTS=<value>
                    (the coordinator's word), VICTORY_HOST_LISTS_ORACLE=16
  create            stage A's second revision (fast/nativedesc 3d56507d2): VICTORY_VIEW_PLACES_AT_CREATE=1,
                    VICTORY_TABLES_AT_FILL_STOP=1, VICTORY_VIEW_PLACES_CENSUS=1 (fixed, not alternated)
  census            the watch-and-guard census (fast/heapbufs 44e1eb0e3): VICTORY_ASK_CENSUS=1,
                    VICTORY_CARD_UA_CENSUS=1, VICTORY_PROOF=1 (counting form; never trip here)
VICTORY_SAVE_AT_CLOSE=1 always (fast/combined f3d5a261f: every judged run books what it made)."""
import sys
from pathlib import Path

source, out, folder = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
stages = {}
for arg in sys.argv[4:]:
    name, _, value = arg.partition("=")
    stages[name] = value
assert set(stages) <= {"rest", "hostlists", "create", "census"}, stages
assert "create" not in stages or "rest" in stages, stages
assert "hostlists" not in stages or stages["hostlists"].startswith("pass="), stages
env = {}
for line in source.read_text(encoding="utf-8").splitlines():
    key, _, value = line.partition("=")
    if key:
        env[key] = value
changes = []


def put(key, value):
    old = env.get(key)
    if old != value:
        changes.append(f"{'~' if old is not None else '+'} {key}={value}" + (f" (was {old})" if old is not None else ""))
    env[key] = value


def keep(key, value):
    assert env.get(key) == value, (key, env.get(key))


# Nothing alternates.
assert "VICTORY_AB" not in env
# Stage B, port line (fast/portline a3b28682c): announced memory answered from the announcements
# alone; VICTORY_UPLOAD_OWN (the arenas unwatched) and VICTORY_UNWATCHED_CPU stay as run 7's.
put("VICTORY_MEMORY_ANNOUNCED", "1")
keep("VICTORY_UPLOAD_OWN", "1")
keep("VICTORY_UNWATCHED_CPU", "1")
# Stage B, textures (fast/owntex 80f97c92f): the pure observer; the lock hook it needs for the
# locked tiled-heap memory is installed with VICTORY_OWN_RESOURCES. No sample: observe takes none.
keep("VICTORY_OWN_RESOURCES", "1")
assert "VICTORY_OWN_TEXTURES" not in env and "VICTORY_OWN_TEXTURES_SAMPLE" not in env
put("VICTORY_OWN_TEXTURES", "observe")
# Stage A2 stays as run 7's; A3 beside it when stage A's branch is merged.
keep("VICTORY_TABLES_AT_FILL", "1")
keep("VICTORY_TABLES_AT_FILL_CHECK", "64")
keep("VICTORY_VIEW_PLACES", "1")
keep("VICTORY_VIEW_PLACES_CHECK", "64")
if "rest" in stages:
    assert env.get("VICTORY_VIEW_PLACES_CELLS") == "524288"
    changes.append(f"- VICTORY_VIEW_PLACES_CELLS={env.pop('VICTORY_VIEW_PLACES_CELLS')}")
    put("VICTORY_TABLES_REST", "1")
    put("VICTORY_TABLES_REST_CHECK", "64")
if "create" in stages:
    put("VICTORY_VIEW_PLACES_AT_CREATE", "1")
    put("VICTORY_TABLES_AT_FILL_STOP", "1")
    put("VICTORY_VIEW_PLACES_CENSUS", "1")
# fast/landread a95b914c6: the check again with the census on the pool, as its notes 10 ask.
keep("VICTORY_LAND_READ_ONLY", "check")
keep("VICTORY_READ_SITES", "0x948a00000+0x4fd00000")
keep("VICTORY_READ_SITES_CENSUS", "1")
keep("VICTORY_PORT_DESCRIPTORS", "1")
if "census" in stages:
    # (The card-UA census reads the land check's read census over the pool, kept above.)
    put("VICTORY_ASK_CENSUS", "1")
    put("VICTORY_CARD_UA_CENSUS", "1")
    put("VICTORY_PROOF", "1")
assert "VICTORY_CARD_UA" not in env and env.get("VICTORY_PROOF", "1") == "1"
# Stage C0 (revised fast/hostlists0): the passes of the coordinator's word as host lists, every
# 16th list compared by the oracle; the census stays.
keep("VICTORY_THIN", "1")
keep("VICTORY_LIST_CENSUS", "1")
if "hostlists" in stages:
    put("VICTORY_HOST_LISTS", stages["hostlists"])
    put("VICTORY_HOST_LISTS_ORACLE", "16")
# A bench run books the pipelines it made at the harness's close.
assert "VICTORY_SAVE_AT_CLOSE" not in env
put("VICTORY_SAVE_AT_CLOSE", "1")
# Captures and the timeline as run 7's, in folders of this run.
keep("VICTORY_CAPTURE_WORLD", "1")
keep("VICTORY_CAPTURE_ASIDE", "1")
keep("VICTORY_TIMELINE_WORLD", "1")
keep("VICTORY_CAPTURE_DENSE", "160-172")
keep("VICTORY_CAPTURE_DENSE_DIV", "1")
put("VICTORY_TIMELINE", f"135,8,{folder / 'tl-combined8' / 'timeline.json'}")
put("VICTORY_CAPTURE", str(folder / "frames-combined8"))
keep("VICTORY_CACHE_DIR", str(folder / "cache-place"))
for key in env:
    assert not key.startswith("VICTORY_WARM_"), key
out.write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8", newline="\n")
print("\n".join(changes))
print(f"{len(env)} switches written to {out} (stages: {', '.join(f"{k}={v}" if v else k for k, v in stages.items()) or 'none'})")
