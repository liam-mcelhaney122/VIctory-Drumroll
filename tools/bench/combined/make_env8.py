"""Writes the switch set of the run combined8: combined7's (combined7-env.txt) with the differences
of the combined8 brief and nothing else. Prints each change.
Usage: python -I make_env8.py <combined7-env.txt> <out env file> <rootlayout-exe dir> [stage ...]
The stages named after the folder are those merged so far, each adding its switches:
  rest       stage A's branch (fast/nativedesc with A3): VICTORY_TABLES_REST=1, _CHECK=64
  hostlists  the revised stage C0 (fast/hostlists0): VICTORY_HOST_LISTS=three passes, _ORACLE=16
  census     the watch-and-guard census (fast/heapbufs): its switch, to be written here from its
             notes when it is named (until then naming it is an error)"""
import sys
from pathlib import Path

source, out, folder = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
stages = set(sys.argv[4:])
assert stages <= {"rest", "hostlists", "census"}, stages
assert "census" not in stages, "the census's switch is not written yet: read its notes first"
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
    put("VICTORY_TABLES_REST", "1")
    put("VICTORY_TABLES_REST_CHECK", "64")
# Stage C0 (revised fast/hostlists0): three passes as host lists, every 16th compared by the
# oracle; the census stays.
keep("VICTORY_THIN", "1")
keep("VICTORY_LIST_CENSUS", "1")
if "hostlists" in stages:
    put("VICTORY_HOST_LISTS", "pass=0x657280,pass=0x1353d40,pass=0x111c540")
    put("VICTORY_HOST_LISTS_ORACLE", "16")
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
print(f"{len(env)} switches written to {out} (stages: {', '.join(sorted(stages)) or 'none'})")
