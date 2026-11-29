"""Writes the sets of run 10's machine turn. The host-list series 10a to 10f and 11a come from run 9's
judged set (combined9-env.txt); the time forms 10t and 10u from run 9's time set (combined9t-env.txt,
every census, check, oracle and proof off). Each step changes VICTORY_HOST_LISTS where named, its own
capture and timeline folders (frames-<label>, tl-<label>), and, on the coordinator's word for every
run of the turn, VICTORY_CAPTURE_WORLD_ALSO (single frames' operations at the beach shot: in this
build about frames 2,215 to 2,240 after the capture's world, a spread for the varying frame rate).
Checks that each source set carries what its steps need and prints every difference against it.

    python -I make_env10.py <combined9-env.txt> <combined9t-env.txt> <out dir> <rootlayout-exe dir>

Steps:
  combined10a  pass=0x111c540,pass=0x1353d40   run 9's set: the two passes on this tip
  combined10b  set=depth
  combined10c  set=depth,set=gbuffer
  combined10d  set=depth,set=gbuffer,set=mixed
  combined10e  set=depth,set=gbuffer,set=mixed,set=scene,set=compute
  combined10f  all
  combined11a  10a's, + VICTORY_TABLE_MOVES=1, VICTORY_TABLE_MOVES_CHECK=64, VICTORY_OUTSIDE_REUSE=check
  combined10t  run 9's time set, host lists as 10a, VICTORY_TABLE_MOVES unset
  combined10u  10t's, + VICTORY_TABLE_MOVES=1 (run only if 11a's checks were all 0)"""
import sys
from pathlib import Path

TWO = "pass=0x111c540,pass=0x1353d40"
# Every fifth frame from 2,150 to 2,330 after the capture's world (the coordinator's second word: the
# shot fell at 2,214-2,243 in 9r and 2,239-2,269 in 9t). Also in the time forms: the switch costs
# those frames alone (capture.rs: the list check per operation runs in every run with
# VICTORY_CAPTURE_WORLD), and at this build's rate they fall between the stretches (about film
# 155-172 s; to be confirmed from each run's captures).
ALSO = ",".join(str(f) for f in range(2150, 2331, 5))
# The time forms' timeline: 8 frames at film 70, 135 and 185 s, one window in each stretch
# (timeline/record.rs `parse`: "<from>+<from>..,<frames>,<file>", a file each, timeline.<s>.json).
TIME_WINDOWS = "70+135+185"
# label: (source, host lists, switches added)
STEPS = [
    ("combined10a", "judged", TWO, {}),
    ("combined10b", "judged", "set=depth", {}),
    ("combined10c", "judged", "set=depth,set=gbuffer", {}),
    ("combined10d", "judged", "set=depth,set=gbuffer,set=mixed", {}),
    ("combined10e", "judged", "set=depth,set=gbuffer,set=mixed,set=scene,set=compute", {}),
    ("combined10f", "judged", "all", {}),
    ("combined11a", "judged", TWO, {"VICTORY_TABLE_MOVES": "1", "VICTORY_TABLE_MOVES_CHECK": "64", "VICTORY_OUTSIDE_REUSE": "check"}),
    # 12a: stage B a step further (the coordinator's third word): the heap form decides.
    ("combined12a", "judged", TWO, {"VICTORY_CARD_UA_HEAP": "1", "VICTORY_OWN_HEAP_MOST": "65536"}),
    ("combined10t", "time", TWO, {}),
    ("combined10u", "time", TWO, {"VICTORY_TABLE_MOVES": "1"}),
    # (The time is not reproducible run to run: each time form twice.)
    ("combined10t2", "time", TWO, {}),
    ("combined10u2", "time", TWO, {"VICTORY_TABLE_MOVES": "1"}),
]

judged_src, time_src, out_dir, folder = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3]), Path(sys.argv[4])


def read(path):
    env = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        key, _, value = line.partition("=")
        if key:
            assert key not in env, key
            env[key] = value
    return env


bases = {"judged": read(judged_src), "time": read(time_src)}
common = {
    "VICTORY_HOST_LISTS": TWO,
    "VICTORY_THIN": "1",
    "VICTORY_SAVE_AT_CLOSE": "1",
    "VICTORY_TIMELINE_WORLD": "1",
    "VICTORY_CAPTURE_WORLD": "1",
    "VICTORY_CAPTURE_DENSE": "160-172",
    "VICTORY_CACHE_DIR": str(folder / "cache-place"),
    "VICTORY_CAPTURE_WORLD_ALSO": "2690,2700,2785,2800",
}
for form, run in (("judged", "combined9"), ("time", "combined9t")):
    b = bases[form]
    for key, value in common.items():
        assert b.get(key) == value, (form, key, b.get(key), value)
    assert b["VICTORY_CAPTURE"] == str(folder / f"frames-{run}"), b["VICTORY_CAPTURE"]
    assert b["VICTORY_TIMELINE"] == f"135,8,{folder / f'tl-{run}' / 'timeline.json'}", b["VICTORY_TIMELINE"]
    assert "VICTORY_AB" not in b and "VICTORY_HOST_TEXTURES_LATE" not in b
    assert not any(k.startswith("VICTORY_WARM_") for k in b)
    for key in ("VICTORY_TABLE_MOVES", "VICTORY_TABLE_MOVES_CHECK", "VICTORY_OUTSIDE_REUSE"):
        assert key not in b, (form, key)
j, t = bases["judged"], bases["time"]
assert j.get("VICTORY_HOST_LISTS_ORACLE") == "16" and j.get("VICTORY_LIST_CENSUS") == "1"
assert j.get("VICTORY_VIEW_PLACES_CHECK") == "64"
# (The time form as run 9's integrator wrote it: no oracle, census, check or proof.)
for key in ("VICTORY_HOST_LISTS_ORACLE", "VICTORY_LIST_CENSUS", "VICTORY_PROOF", "VICTORY_VIEW_PLACES_CHECK", "VICTORY_TABLES_AT_FILL_CHECK", "VICTORY_OWN_HEAP_CHECK"):
    assert key not in t, ("time", key)
for label, form, lists, extra in STEPS:
    base = bases[form]
    env = dict(base)
    env["VICTORY_HOST_LISTS"] = lists
    env["VICTORY_CAPTURE"] = str(folder / f"frames-{label}")
    windows = TIME_WINDOWS if form == "time" else "135"
    env["VICTORY_TIMELINE"] = f"{windows},8,{folder / f'tl-{label}' / 'timeline.json'}"
    env["VICTORY_CAPTURE_WORLD_ALSO"] = ALSO
    if label == "combined12a":
        assert base.get("VICTORY_CARD_UA_HEAP") == "check" and base.get("VICTORY_OWN_HEAP") == "1" and "VICTORY_OWN_HEAP_MOST" not in base
    env.update(extra)
    assert list(env)[: len(base)] == list(base)
    changes = [f"{k}={env[k]} (was {base[k]})" for k in base if env[k] != base[k]] + [f"+ {k}={env[k]}" for k in env if k not in base]
    path = out_dir / f"{label}-env.txt"
    path.write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8", newline="\n")
    print(f"{label}: {len(env)} switches, against {'combined9' if form == 'judged' else 'combined9t'}-env.txt: " + "; ".join(changes))
