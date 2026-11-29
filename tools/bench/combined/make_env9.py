"""Writes the switch sets of combined run 9 from run 8b's (combined8b-env.txt): the judged form
(run 9, every check and census) or the time form (run 9t, the same stages with every census and
check off). Prints each change against 8b's set, and for the time form each switch it takes out.

Usage: python -I make_env9.py <combined8b-env.txt> <out env file> <rootlayout-exe dir> <judged|time> [stage ...]

The stages named after the form are those merged (the coordinator's list), each adding its switches:
  places              fast/nativedesc (stale-place fix): VICTORY_VIEW_PLACES_AT_CREATE=1 (both forms);
                      VICTORY_PORT_DESCRIPTORS_COPIERS=1 (judged: a count of copies by caller)
  rest                fast/tablesrest (A3's range fix): VICTORY_TABLES_REST=1 (8b's already); its
                      check _CHECK=64 judged only
  hostlists=<value>   fast/hostlists0: VICTORY_HOST_LISTS=<value> (both), VICTORY_HOST_LISTS_ORACLE=16
                      (judged); hostlists=off: no host lists, the list census alone (judged)
  textures=<value>    fast/owntex: VICTORY_OWN_TEXTURES=observe (judged only: it is a check) or =1
                      (both: it is the stage)
  proof               fast/heapbufs: VICTORY_PROOF=1 (judged: the silent proof, its table at the close)
  notfilled           fast/notfilled: VICTORY_NOT_FILLED_CENSUS=1 (judged)
  pool0               fast/pool0: VICTORY_POOL0_CENSUS=1, VICTORY_STRUCTURE_MEMORY=check (judged)
  cardua              fast/cardua2: VICTORY_CARD_UA=1 (both); the census stays in the judged form
  announced=<j>[/<t>] fast/portline: VICTORY_MEMORY_ANNOUNCED=<j> in the judged form, <t> in the time
                      form (default: the judged value; a time value of "-" leaves it unset)
  land=<trip|1|check> VICTORY_LAND_READ_ONLY in the judged form (default trip: =1 with its tripwire,
                      the module's form for a check run); the time form always takes =1
  judged:KEY=VALUE    a switch a stage's report asks for in the judged form only (a census, a check)
  both:KEY=VALUE      a switch a stage's report asks for in both forms (a start line, a stage)
Kept as fixed (the brief): VICTORY_TABLES_AT_FILL=1 with _BLOCKS=144 (the code's default, set to be
explicit), _CHECK=64 (judged), _STOP=1; VICTORY_VIEW_PLACES=1 with _CHECK=64 (judged);
VICTORY_OWN_HEAP=1 with its check (judged); VICTORY_SAVE_AT_CLOSE=1; the dense capture 160-172 s;
the timeline (8 frames at 135 s) with VICTORY_TIMELINE_WORLD=1."""
import sys
from pathlib import Path

source, out, folder, form = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4]
assert form in ("judged", "time", "time-nocreate"), form
judged = form == "judged"
# time-nocreate: the time form without the places made at creation (the coordinator's rule: 9t
# runs so if run 9's places or fill check, or its cases line, is not 0).
label = {"judged": "combined9", "time": "combined9t", "time-nocreate": "combined9tn"}[form]
stages, extra = {}, []
for arg in sys.argv[5:]:
    if arg.startswith(("judged:", "both:")):
        where, _, pair = arg.partition(":")
        key, eq, value = pair.partition("=")
        assert key.startswith("VICTORY_") and eq, arg
        extra.append((where, key, value))
        continue
    name, _, value = arg.partition("=")
    stages[name] = value
assert set(stages) <= {"places", "rest", "hostlists", "textures", "proof", "cardua", "pool0", "notfilled", "announced", "land"}, stages
assert "announced" in stages, "the announced form is the coordinator's word: name it"
env = {}
for line in source.read_text(encoding="utf-8").splitlines():
    key, _, value = line.partition("=")
    if key:
        env[key] = value
base = dict(env)
gone = []


def put(key, value):
    env[key] = value


def drop(key, why):
    if key in env:
        gone.append(f"{key}={env.pop(key)} ({why})")


def keep(key, value):
    assert env.get(key) == value, (key, env.get(key))


# 8b's set as read (combined8b-env.txt, 119 switches): nothing alternates; 8b's own folders.
assert "VICTORY_AB" not in env
assert env["VICTORY_CAPTURE"].endswith("frames-combined8b")
for key in ("VICTORY_HOST_LISTS", "VICTORY_PROOF", "VICTORY_CARD_UA", "VICTORY_VIEW_PLACES_AT_CREATE"):
    assert key not in env, key

# Stage A: the fill (A2) and its early stop, the places, A3.
keep("VICTORY_TABLES_AT_FILL", "1")
keep("VICTORY_TABLES_AT_FILL_CHECK", "64")
keep("VICTORY_TABLES_AT_FILL_STOP", "1")
assert "VICTORY_TABLES_AT_FILL_BLOCKS" not in env
put("VICTORY_TABLES_AT_FILL_BLOCKS", "144")
keep("VICTORY_VIEW_PLACES", "1")
keep("VICTORY_VIEW_PLACES_CHECK", "64")
keep("VICTORY_TABLES_REST", "1")
keep("VICTORY_TABLES_REST_CHECK", "64")
keep("VICTORY_PORT_DESCRIPTORS", "1")
if "places" in stages:
    if form != "time-nocreate":
        put("VICTORY_VIEW_PLACES_AT_CREATE", "1")
    put("VICTORY_PORT_DESCRIPTORS_COPIERS", "1")
if "rest" not in stages:
    # A3 not merged in its fixed form: its range read one slot in run 8 (nothing to check).
    drop("VICTORY_TABLES_REST", "fast/tablesrest not merged")
    drop("VICTORY_TABLES_REST_CHECK", "fast/tablesrest not merged")

# Stage B.
keep("VICTORY_OWN_HEAP", "1")
keep("VICTORY_OWN_HEAP_CHECK", "1")
keep("VICTORY_UPLOAD_OWN", "1")
keep("VICTORY_UNWATCHED_CPU", "1")
keep("VICTORY_MEMORY_ANNOUNCED", "1")
announced_j, _, announced_t = stages["announced"].partition("/")
put("VICTORY_MEMORY_ANNOUNCED", announced_j if judged else (announced_t or announced_j))
if env["VICTORY_MEMORY_ANNOUNCED"] == "-":
    env.pop("VICTORY_MEMORY_ANNOUNCED")
keep("VICTORY_LAND_READ_ONLY", "check")
put("VICTORY_LAND_READ_ONLY", (stages.get("land") or "trip") if judged else "1")
assert env["VICTORY_LAND_READ_ONLY"] in ("trip", "1", "check"), env["VICTORY_LAND_READ_ONLY"]
keep("VICTORY_OWN_TEXTURES", "observe")
textures = stages.get("textures", "observe")
assert textures in ("observe", "1"), textures
put("VICTORY_OWN_TEXTURES", textures)
if "proof" in stages:
    put("VICTORY_PROOF", "1")
if "notfilled" in stages:
    # fast/notfilled 1b390f24f: the census of the binds that fall back as not filled (judged only;
    # its three port-line figures are in every build).
    put("VICTORY_NOT_FILLED_CENSUS", "1")
if "pool0" in stages:
    # fast/pool0 64e838804: pool 0's census and the structure block's check (judged only); the
    # census names makers from the class table.
    keep("VICTORY_PORT_CLASSES", "1")
    put("VICTORY_POOL0_CENSUS", "1")
    put("VICTORY_STRUCTURE_MEMORY", "check")
if "cardua" in stages:
    # fast/cardua2 6bc00c4fb, heapbufs notes 12.2: the 270 ways by the census table kept in the
    # cache folder (card-ua\makers.txt), 64 MB; beside it the read-back family's heap form in its
    # check form (judged only: it keeps the old path and counts). Its needs, all in 8b's set:
    put("VICTORY_CARD_UA", "1")
    put("VICTORY_CARD_UA_MB", "64")
    keep("VICTORY_PORT_DESCRIPTORS", "1")
    keep("VICTORY_PORT_CLASSES", "1")
    keep("VICTORY_READ_SITES", "0x948a00000+0x4fd00000")
    keep("VICTORY_OWN_HEAP", "1")
    put("VICTORY_CARD_UA_HEAP", "check")
keep("VICTORY_CARD_UA_CENSUS", "1")
keep("VICTORY_ASK_CENSUS", "1")

# Stage C.
keep("VICTORY_LIST_CENSUS", "1")
hostlists = stages.get("hostlists", "off")
if hostlists != "off":
    assert hostlists.startswith("pass="), hostlists
    put("VICTORY_HOST_LISTS", hostlists)
    put("VICTORY_HOST_LISTS_ORACLE", "16")

# What a stage's report asks for besides.
for where, key, value in extra:
    if judged or where == "both":
        put(key, value)

# The time form: every census and every check out (notes 14.4's list, and the new ones).
if not judged:
    census = "a census: counts, no change of what is drawn"
    check = "a check"
    drop("VICTORY_ASK_CENSUS", census)
    drop("VICTORY_CARD_UA_CENSUS", census)
    drop("VICTORY_VIEW_PLACES_CENSUS", census)
    drop("VICTORY_PORT_DESCRIPTORS_COPIERS", census)
    for key in ("VICTORY_READ_SITES", "VICTORY_READ_SITES_CENSUS", "VICTORY_READ_SITES_WORLD", "VICTORY_READ_SITES_AT", "VICTORY_READ_SITES_FRAMES"):
        drop(key, "the read census: guards the pool's pages in its windows (4.3 ms a frame there)")
    drop("VICTORY_OWN_HEAP_CHECK", check)
    drop("VICTORY_TABLES_AT_FILL_CHECK", check)
    drop("VICTORY_TABLES_REST_CHECK", check)
    drop("VICTORY_VIEW_PLACES_CHECK", check)
    drop("VICTORY_DSTORAGE_MERGE_CHECK", check)
    drop("VICTORY_CARD_COPIES_CHECK", check)
    drop("VICTORY_HOST_LISTS_ORACLE", check)
    drop("VICTORY_PROOF", "the proof: counts the askings and guards it would refuse")
    drop("VICTORY_CARD_UA_HEAP", "=check keeps the old path and counts: a check")
    drop("VICTORY_POOL0_CENSUS", census)
    drop("VICTORY_NOT_FILLED_CENSUS", census)
    drop("VICTORY_STRUCTURE_MEMORY", "=check asks the kernel and compares: a check")
    # fast/ownheap 1bf4844f5: its naming of what the pool did not take is on with
    # VICTORY_OWN_HEAP=1 in diagnostics builds; =0 leaves it out (a census).
    assert "VICTORY_OWN_HEAP_NAMED" not in env
    put("VICTORY_OWN_HEAP_NAMED", "0")
    gone.append("VICTORY_OWN_HEAP_NAMED set to 0 (fast/ownheap's naming: a census, on by default)")
    if env.get("VICTORY_OWN_TEXTURES") == "observe":
        drop("VICTORY_OWN_TEXTURES", "observe stamps and digests: a check")
    # VICTORY_LIST_CENSUS: off in either case (host lists read the pass themselves when a
    # selection names passes; notes 14.4, to be read again in the merged code).
    drop("VICTORY_LIST_CENSUS", census)
    for where, key, value in extra:
        assert where == "both" or key not in env, key

# Captures and the timeline in this run's folders.
keep("VICTORY_CAPTURE_WORLD", "1")
keep("VICTORY_CAPTURE_ASIDE", "1")
keep("VICTORY_TIMELINE_WORLD", "1")
keep("VICTORY_CAPTURE_DENSE", "160-172")
keep("VICTORY_CAPTURE_DENSE_DIV", "1")
keep("VICTORY_SAVE_AT_CLOSE", "1")
put("VICTORY_TIMELINE", f"135,8,{folder / f'tl-{label}' / 'timeline.json'}")
put("VICTORY_CAPTURE", str(folder / f"frames-{label}"))
keep("VICTORY_CACHE_DIR", str(folder / "cache-place"))
for key in env:
    assert not key.startswith("VICTORY_WARM_"), key
if env.get("VICTORY_LAND_READ_ONLY") in ("trip", "check"):
    assert "VICTORY_READ_SITES" in env, "the land check and tripwire see reads only through the read census"

changes = []
for key, value in env.items():
    if key not in base:
        changes.append(f"+ {key}={value}")
    elif base[key] != value:
        changes.append(f"~ {key}={value} (was {base[key]})")
for key in base:
    if key not in env and not any(g.startswith(key + "=") for g in gone):
        changes.append(f"- {key}={base[key]}")
out.write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="utf-8", newline="\n")
print("\n".join(changes))
for g in gone:
    print(f"- {g}")
print(f"{len(env)} switches written to {out} ({form}; stages: {' '.join(sys.argv[5:]) or 'none'})")
