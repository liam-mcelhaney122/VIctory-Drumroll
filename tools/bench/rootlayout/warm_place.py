"""The warm step for the run with constants in place (VICTORY_ROOT_CONSTANTS=2 under the redirect):
the binary staged at bench\\rootlayout-exe\\victory.exe and a cache of its own, cache-place.

The cache's book (the title's pipelines and shaders as the title creates them) is a copy of the
redirect runs' own, bench\\ownbuffer-exe\\cache-own (files of its own inside the runtime's
folder, so that a run with this cache adds nothing to that one's book): 58 of its pipelines
are in no book of rootlayout's, 47 of them drawn with (book_keys.py). The early list (keys the
runs drew with) is that cache's too, as a copy of its text. The pipeline library
(host-pipelines.bin) is never copied or linked: it is made here, from empty.

Usage: python warm_place.py <limit|all> [--plan] [--again] KEY=VALUE...   (KEY= removes one)
The environment is launch-settings.txt, then the redirect's set, then form 2 and the switch,
then the overrides."""
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

install = Path(os.environ["LOCALAPPDATA"]) / "DexNom Runtime"
stage = install / "bench" / "rootlayout-exe"
book = install / "bench" / "ownbuffer-exe" / "cache-own" / "pipelines"
exe = stage / "victory.exe"
cache = stage / "cache-place"
(cache / "pipelines").mkdir(parents=True, exist_ok=True)
for name in ("known-pipelines.bin", "known-shaders.bin"):
    to = cache / "pipelines" / name
    if not to.exists():
        shutil.copyfile(book / name, to)
early = cache / "pipelines" / "early-pipelines.txt"
if not early.exists():
    early.write_bytes((book / "early-pipelines.txt").read_bytes())
# The redirect's set (tools/bench/ownbuf/go.py of fast/ownbuffer: CANDIDATE and the redirect).
SET = {
    "VICTORY_OWN_BUFFER": "1",
    "VICTORY_OWN_BUFFER_MAPPED": "1",
    "VICTORY_OWN_BUFFER_MARKS": "1",
    "VICTORY_OWN_BUFFER_POOL_LINES": "1",
    "VICTORY_OWN_BUFFER_DIRECT": "1",
    "VICTORY_OWN_BUFFER_FILLS_CARD": "1",
    "VICTORY_OWN_BUFFER_COPIES_CARD": "1",
    "VICTORY_OWN_BUFFER_HEAP_READS": "1",
    "VICTORY_OWN_BUFFER_WIDE": "1",
    "VICTORY_OWN_BUFFER_FORCE": "1",
    "VICTORY_OWN_BUFFER_REDIRECT": "1",
    "VICTORY_ROOT_CONSTANTS": "2",
    "VICTORY_CONSTANTS_IN_PLACE": "1",
}
env = dict(os.environ)
for line in (install / "launch-settings.txt").read_text(encoding="utf-8").splitlines():
    line = line.strip()
    if not line or line.startswith("#") or "=" not in line:
        continue
    key, _, value = line.partition("=")
    key, value = key.strip(), value.strip()
    if re.fullmatch(r"VICTORY_[A-Z0-9_]+", key) and key not in ("VICTORY_DATA_DIR", "VICTORY_CACHE_DIR"):
        env[key] = value
env.update(SET)
env["VICTORY_DATA_DIR"] = str(install / "state")
env["VICTORY_CACHE_DIR"] = str(cache)
flags = [a for a in sys.argv[2:] if a.startswith("--")]
for pair in [a for a in sys.argv[2:] if not a.startswith("--")]:
    key, _, value = pair.partition("=")
    if value:
        env[key] = value
    else:
        env.pop(key, None)
shown = ("VICTORY_CACHE_DIR", "VICTORY_TITLE_ROOTS", "VICTORY_TITLE_ROOTS_CBV", "VICTORY_ROOT_CONSTANTS", "VICTORY_CONSTANTS_IN_PLACE", "VICTORY_OWN_BUFFER_REDIRECT", "VICTORY_UPSCALER")
print({k: v for k, v in env.items() if k in shown}, flush=True)
args = [str(exe), "warm", "--jobs", "4", "--used"] + flags
if sys.argv[1] != "all":
    args += ["--limit", sys.argv[1]]
sys.exit(subprocess.call(args, env=env))
