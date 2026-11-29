"""Writes the switch set of the run combined6: combined5's (combined5-env.txt) with the differences
of the combined6 brief. Prints each change.
Usage: python -I make_env6.py <combined5-env.txt> <out env file> <rootlayout-exe dir>"""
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


# No alternation at all: the new switches act at allocation or creation. The shortcut is off for
# good and its check goes; the bind's split and the indirect costs are answered.
for key in ("VICTORY_AB", "VICTORY_BIND_SAME", "VICTORY_BIND_SAME_CHECK", "VICTORY_BIND_SPLIT", "VICTORY_INDIRECT_COSTS",
            "VICTORY_READ_SITES_REARM"):
    drop(key)
for key in ("VICTORY_TEXWAIT", "VICTORY_STREAM_LAG", "VICTORY_CAPTURE_ASIDE", "VICTORY_DSTORAGE_LINE"):
    assert env.get(key) == "1", key
# Stage B: the heap's buffers in card memory (fast/ownheap's proposed first run: 1,024 MB).
put("VICTORY_OWN_HEAP", "1")
put("VICTORY_OWN_HEAP_MB", "1024")
# Our own memory: upload arenas in place and unwatched; processor-only title memory unwatched;
# memory.rs's directory and arenas: the check form (its author, through the coordinator): the
# watch kept, the kernel's answer compared with the announcements, misses counted and named;
# =1 only after a film with announced_misses 0.
put("VICTORY_UPLOAD_OWN", "1")
put("VICTORY_UNWATCHED_CPU", "1")
put("VICTORY_MEMORY_ANNOUNCED", "check")
# Textures of the tiled heap by announced writes (fast/owntex), its check form: one taken
# texture in 16 stays on the old path and every change the old path finds is compared with the
# announcements. It needs the tiled heap's words from VICTORY_OWN_RESOURCES.
assert env.get("VICTORY_OWN_RESOURCES") == "1", "VICTORY_OWN_RESOURCES"
put("VICTORY_OWN_TEXTURES", "check")
put("VICTORY_OWN_TEXTURES_SAMPLE", "16")
# Stage A: views made once and copied from their place (fast/nativedesc), every 64th hit made
# the old way too and compared; fixed for the whole film.
put("VICTORY_VIEW_PLACES", "1")
put("VICTORY_VIEW_PLACES_CHECK", "64")
# Merged reads for the whole film, with the check every 100th served slice.
put("VICTORY_DSTORAGE_MERGE", "1")
put("VICTORY_DSTORAGE_MERGE_CHECK", "100")
# The read census on the title's general heap (pool 0, "Game Virtual"), three windows (10, 20, 20
# frames) at world 60, 112 and 177 s; no re-arm of touched pages only.
put("VICTORY_READ_SITES", "0x900000000+0x48a00000")
put("VICTORY_READ_SITES_CENSUS", "1")
put("VICTORY_READ_SITES_WORLD", "1")
# (10 frames in the first window, on the coordinator's word: readsites takes one count per
# window since fe61d1512.)
put("VICTORY_READ_SITES_FRAMES", "10,20,20")
put("VICTORY_READ_SITES_AT", "60,112,177")
# One timeline window of 8 frames asked at process 198 s: in run 5 (same arithmetic) the window
# asked at 198 began 1.3 s late, about film 127 s, in the quiet 113-155 s and clear of the
# census window at 112 s (20 frames, about 1 s).
put("VICTORY_TIMELINE", f"198,8,{folder / 'tl-combined6' / 'timeline.json'}")
# Capture as run 5 (same seconds); its own folder.
put("VICTORY_CAPTURE", str(folder / "frames-combined6"))
put("VICTORY_CACHE_DIR", str(folder / "cache-place"))
for key in env:
    assert not key.startswith("VICTORY_WARM_"), key
assert "VICTORY_AB" not in env
out.write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8", newline="\n")
print("\n".join(changes))
print(f"{len(env)} switches written to {out}")
