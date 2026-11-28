"""The fence-wait run (granted 2026-11-28): run 24's set of the owned buffer's runs
(`fast/ownbuffer` tools/bench/ownbuf/go.py entry "24", read from that worktree, not copied by hand)
with VICTORY_OWN_RESOURCES=1 for the whole film, VICTORY_AB=8,VICTORY_FENCE_WAIT, no sampler,
the timeline on; the binary and cache of bench\\fencewait-exe.

    python go.py warm [--again]     the library, from empty, with the run's environment
    python go.py run [--print]      the run, through the build gate
"""
import importlib.util
import os
import re
import subprocess
import sys
from pathlib import Path

WORKTREE = Path(__file__).resolve().parents[3]
INSTALL = Path(os.environ["LOCALAPPDATA"]) / "DexNom Runtime"
STAGE = INSTALL / "bench" / "fencewait-exe"
EXE = STAGE / "victory.exe"
CACHE = STAGE / "cache-fw"
HERE = STAGE / "out"
OWNBUF_GO = WORKTREE.parent / "ownbuffer" / "tools" / "bench" / "ownbuf" / "go.py"

spec = importlib.util.spec_from_file_location("ownbuf_go", OWNBUF_GO)
ownbuf = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ownbuf)
label24, _, env24 = ownbuf.RUNS["24"]
assert env24.get("VICTORY_AB") == "8,VICTORY_OWN_RESOURCES", env24.get("VICTORY_AB")

LABEL = "fencewait-1"
NOTE = (
    "fence wait: run 24's set with VICTORY_OWN_RESOURCES=1 for the whole film and VICTORY_AB=8,VICTORY_FENCE_WAIT "
    "(the title's Sleep(0) poll at +0x4fb0c22 becomes a wait on our fence; off phases sleep as the title); timelines; no sampler"
)
ENV = {
    **ownbuf.BASE,
    "VICTORY_CAPTURE": str(HERE / "cap1"),
    **env24,
    "VICTORY_OWN_RESOURCES": "1",
    "VICTORY_AB": "8,VICTORY_FENCE_WAIT",
    "VICTORY_TIMELINE": "200+208+216+224,8," + str(HERE / "tl1" / "timeline.json"),
    "VICTORY_CACHE_DIR": str(CACHE),
}
ENV = {k: v for k, v in ENV.items() if v != ""}


def warm(flags):
    env = dict(os.environ)
    for line in (INSTALL / "launch-settings.txt").read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, _, value = line.partition("=")
        key, value = key.strip(), value.strip()
        if re.fullmatch(r"VICTORY_[A-Z0-9_]+", key) and key not in ("VICTORY_DATA_DIR", "VICTORY_CACHE_DIR"):
            env[key] = value
    env.update({k: v for k, v in ENV.items() if k not in ("VICTORY_AB", "VICTORY_TIMELINE", "VICTORY_CAPTURE", "VICTORY_CAPTURE_WORLD", "VICTORY_CAPTURE_DENSE", "VICTORY_CAPTURE_FULL")})
    env["VICTORY_DATA_DIR"] = str(INSTALL / "state")
    env["VICTORY_CACHE_DIR"] = str(CACHE)
    print({k: env[k] for k in ("VICTORY_CACHE_DIR",)}, flush=True)
    cmd = [sys.executable, "tools/bench/cargo_slot.py", "--all", "--", str(EXE), "warm", "--jobs", "4", "--used", *flags]
    return subprocess.call(cmd, cwd=WORKTREE, env=env)


def run(show):
    cmd = [sys.executable, "tools/bench/cargo_slot.py", "--all", "--", sys.executable, "tools/bench/bench.py", "run", "--label", LABEL,
           "--console", "series-s", "--sample", "150", "--exe", str(EXE), "--note", NOTE]
    for k, v in ENV.items():
        cmd += ["--env", f"{k}={v}"]
    print(" ".join(f'"{c}"' if " " in c else c for c in cmd), flush=True)
    if show:
        return 0
    library = CACHE / "pipelines" / "host-pipelines.bin"
    if not library.is_file() or library.stat().st_size < 100 << 20:
        print(f"refused: no warmed library at {library}")
        return 2
    for folder in (HERE / "cap1", HERE / "tl1"):
        folder.mkdir(parents=True, exist_ok=True)
    return subprocess.call(cmd, cwd=WORKTREE)


if __name__ == "__main__":
    what = sys.argv[1]
    rest = sys.argv[2:]
    sys.exit(warm(rest) if what == "warm" else run("--print" in rest))
