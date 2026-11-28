"""The warm step for the owned buffer's runs: the staged binary makes every pipeline its cache's
lists name and puts it in that cache's library, with the environment bench.py gives a run
(launch-settings.txt, then overrides). After rootlayout-exe\\warm.py and bindholders-exe\\warm.py.

    python warm_own.py [--again] [KEY=VALUE ...]

`--again` makes the pipelines the library already holds once more (the driver's own cache is
warm afterwards: directly before a run, with the binary staged before).

The cache is bench\\ownbuffer-exe\\cache-own, never the installed one.
"""
import os
import re
import subprocess
import sys
from pathlib import Path

install = Path(os.environ["LOCALAPPDATA"]) / "DexNom Runtime"
exe = install / "bench" / "ownbuffer-exe" / "victory.exe"
cache = install / "bench" / "ownbuffer-exe" / "cache-own"
if not (cache / "pipelines" / "known-pipelines.bin").is_file():
    sys.exit(f"no cache at {cache}")
env = dict(os.environ)
for line in (install / "launch-settings.txt").read_text(encoding="utf-8").splitlines():
    line = line.strip()
    if not line or line.startswith("#") or "=" not in line:
        continue
    key, _, value = line.partition("=")
    key, value = key.strip(), value.strip()
    if re.fullmatch(r"VICTORY_[A-Z0-9_]+", key) and key not in ("VICTORY_DATA_DIR", "VICTORY_CACHE_DIR"):
        env[key] = value
env["VICTORY_DATA_DIR"] = str(install / "state")
env["VICTORY_CACHE_DIR"] = str(cache)
flags = [a for a in sys.argv[1:] if a.startswith("--")]
for pair in (a for a in sys.argv[1:] if not a.startswith("--")):
    key, _, value = pair.partition("=")
    if value:
        env[key] = value
    else:
        env.pop(key, None)
print({k: v for k, v in env.items() if k in ("VICTORY_CACHE_DIR", "VICTORY_AB", "VICTORY_OWN_BUFFER")}, flush=True)
sys.exit(subprocess.call([str(exe), "warm", "--jobs", "4", "--used", *flags], env=env))
