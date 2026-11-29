"""Writes the sets of run 10's series from run 9's judged set (combined9-env.txt): each step changes
only VICTORY_HOST_LISTS, and the step's own capture and timeline folders (frames-<label>,
tl-<label>). Checks that run 9's set carries what every step needs (the oracle at 16, the census,
the warmed cache folder, the save at the close, the captures, the timeline's world clock) and prints
every difference against run 9's set.

    python -I make_env10.py <combined9-env.txt> <out dir> <rootlayout-exe dir>

Steps (the coordinator's list):
  combined10a  pass=0x111c540,pass=0x1353d40   run 9's set: the two passes on this tip
  combined10b  set=depth
  combined10c  set=depth,set=gbuffer
  combined10d  set=depth,set=gbuffer,set=mixed
  combined10e  set=depth,set=gbuffer,set=mixed,set=scene,set=compute
  combined10f  all"""
import sys
from pathlib import Path

STEPS = [
    ("combined10a", "pass=0x111c540,pass=0x1353d40"),
    ("combined10b", "set=depth"),
    ("combined10c", "set=depth,set=gbuffer"),
    ("combined10d", "set=depth,set=gbuffer,set=mixed"),
    ("combined10e", "set=depth,set=gbuffer,set=mixed,set=scene,set=compute"),
    ("combined10f", "all"),
]

source, out_dir, folder = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
base = {}
for line in source.read_text(encoding="utf-8").splitlines():
    key, _, value = line.partition("=")
    if key:
        assert key not in base, key
        base[key] = value
need = {
    "VICTORY_HOST_LISTS": "pass=0x111c540,pass=0x1353d40",
    "VICTORY_HOST_LISTS_ORACLE": "16",
    "VICTORY_LIST_CENSUS": "1",
    "VICTORY_THIN": "1",
    "VICTORY_SAVE_AT_CLOSE": "1",
    "VICTORY_TIMELINE_WORLD": "1",
    "VICTORY_CAPTURE_WORLD": "1",
    "VICTORY_CAPTURE_DENSE": "160-172",
    "VICTORY_CACHE_DIR": str(folder / "cache-place"),
    "VICTORY_CAPTURE": str(folder / "frames-combined9"),
    "VICTORY_TIMELINE": f"135,8,{folder / 'tl-combined9' / 'timeline.json'}",
}
for key, value in need.items():
    assert base.get(key) == value, (key, base.get(key), value)
assert "VICTORY_AB" not in base and "VICTORY_HOST_TEXTURES_LATE" not in base
assert not any(k.startswith("VICTORY_WARM_") for k in base)
# 11a (the coordinator's, run last whatever step the series ended at): 10a's host lists with stage
# A's per-copy rule of moves deciding, its check every 64th table, and the outside tables' reuse
# check (fast/tablemoves 67dc9df5d). VICTORY_VIEW_PLACES_CHECK is in run 9's set already.
EXTRA = {"combined11a": {"VICTORY_TABLE_MOVES": "1", "VICTORY_TABLE_MOVES_CHECK": "64", "VICTORY_OUTSIDE_REUSE": "check"}}
STEPS.append(("combined11a", STEPS[0][1]))
assert base.get("VICTORY_VIEW_PLACES_CHECK") == "64", base.get("VICTORY_VIEW_PLACES_CHECK")
for key in EXTRA["combined11a"]:
    assert key not in base, key
for label, lists in STEPS:
    env = dict(base)
    env["VICTORY_HOST_LISTS"] = lists
    env.update(EXTRA.get(label, {}))
    env["VICTORY_CAPTURE"] = str(folder / f"frames-{label}")
    env["VICTORY_TIMELINE"] = f"135,8,{folder / f'tl-{label}' / 'timeline.json'}"
    changes = [f"{k}={env[k]} (was {base[k]})" for k in base if env[k] != base[k]] + [f"+ {k}={env[k]}" for k in env if k not in base]
    assert list(env)[: len(base)] == list(base)
    path = out_dir / f"{label}-env.txt"
    path.write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8", newline="\n")
    print(f"{label}: {len(env)} switches, against combined9-env.txt: " + ("; ".join(changes) or "none"))
