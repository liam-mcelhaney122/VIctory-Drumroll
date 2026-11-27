#!/usr/bin/env python3
"""Runs several `victory replay` commands one after another under one hold of the machine lock.

    python tools/bench/cargo_slot.py --all -- python tools/bench/replaybatch.py <out-folder> \
        <name>=<args...> -- <name>=<args...> ...

Each command is `victory.exe replay <capture> <args>`; `name` may be followed by `ENV:KEY=VALUE`
words before the arguments. `py:<name>=<script> <args>` runs a Python helper between replays
instead. Output of each goes to <out-folder>/<name>.txt and .err; a line per command with its
exit code and seconds goes to stdout.

The binary and the capture: `REPLAY_EXE` and `REPLAY_CAPTURE` in the environment, by default
`bench\\cardfloor-exe\\victory.exe` and `bench\\cardfloor-capture\\capture-1` in the runtime's
folder. With `REPLAY_SMI=1` the card's clocks, power state and load are sampled ten times a
second into <out-folder>/<name>.smi.csv while each command runs (nvidia-smi), and the processor
time the command's process has used so far five times a second into <name>.cpu.csv (seconds
since its start, user and kernel seconds of all its threads): a replay's own thread does little
while the frame loops, so what the process uses then beyond it is the driver's.

A replay is a heavy job (it fills the card's memory): never start one beside a run of the title,
which is what the lock is for (docs/replay.md).
"""
from __future__ import annotations

import ctypes
import os
import subprocess
import sys
import threading
import time
from pathlib import Path

RUNTIME = Path(os.environ.get("LOCALAPPDATA", "")) / "DexNom Runtime"
SMI_FIELDS = "timestamp,pstate,clocks.gr,clocks.mem,power.draw,utilization.gpu,utilization.memory,temperature.gpu,memory.used"


def groups_of(words: list[str]) -> list[list[str]]:
    """The commands of an argument list: words between `--`."""
    groups, cur = [], []
    for word in words:
        if word == "--":
            if cur:
                groups.append(cur)
            cur = []
        else:
            cur.append(word)
    if cur:
        groups.append(cur)
    return groups


def command_of(words: list[str], exe: str, capture: str, environ: dict) -> tuple[str, list[str], dict]:
    """A group's name, the command it stands for and its environment."""
    name, _, first = words[0].partition("=")
    args = ([first] if first else []) + words[1:]
    env = dict(environ)
    while args and args[0].startswith("ENV:"):
        key, _, value = args.pop(0)[4:].partition("=")
        env[key] = value
    if name.startswith("py:"):
        return name[3:], [sys.executable, *args], env
    return name, [exe, "replay", capture, *args], env


def cpu_seconds(handle) -> tuple[float, float] | None:
    """User and kernel seconds a process has used on all its threads (Windows)."""
    try:
        times = [ctypes.c_ulonglong() for _ in range(4)]
        ok = ctypes.windll.kernel32.GetProcessTimes(ctypes.c_void_p(int(handle)), *[ctypes.byref(t) for t in times])
    except (AttributeError, OSError, ValueError):
        return None
    return (times[3].value / 1e7, times[2].value / 1e7) if ok else None


def watch_cpu(process: subprocess.Popen, path: Path, stop: threading.Event) -> None:
    """Writes the process's processor time to `path` until `stop` is set."""
    began = time.time()
    with open(path, "w", encoding="utf-8") as f:
        f.write("seconds,user_s,kernel_s\n")
        while not stop.wait(0.2):
            used = cpu_seconds(getattr(process, "_handle", 0))
            if used is None:
                break
            f.write(f"{time.time() - began:.2f},{used[0]:.3f},{used[1]:.3f}\n")
            f.flush()


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__)
        return 2
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    exe = os.environ.get("REPLAY_EXE", str(RUNTIME / "bench" / "cardfloor-exe" / "victory.exe"))
    capture = os.environ.get("REPLAY_CAPTURE", str(RUNTIME / "bench" / "cardfloor-capture" / "capture-1"))
    smi = os.environ.get("REPLAY_SMI") == "1"
    print("lock taken", time.strftime("%H:%M:%S"), flush=True)
    worst = 0
    for words in groups_of(sys.argv[2:]):
        name, command, env = command_of(words, exe, capture, os.environ)
        began = time.time()
        watcher = None
        if smi:
            with open(out / f"{name}.smi.csv", "wb") as s:
                try:
                    watcher = subprocess.Popen(
                        ["nvidia-smi", f"--query-gpu={SMI_FIELDS}", "--format=csv", "-lms", "100"],
                        stdout=s, stderr=subprocess.DEVNULL)
                except OSError as e:
                    print(f"{name}: no nvidia-smi ({e})", flush=True)
        stop = threading.Event()
        try:
            with open(out / f"{name}.txt", "wb") as o, open(out / f"{name}.err", "wb") as e:
                process = subprocess.Popen(command, stdout=o, stderr=e, env=env)
                if smi:
                    threading.Thread(target=watch_cpu, args=(process, out / f"{name}.cpu.csv", stop),
                                     daemon=True).start()
                code = process.wait()
        finally:
            stop.set()
            if watcher:
                watcher.terminate()
                watcher.wait()
        print(f"{name}: exit {code} after {time.time() - began:.1f} s", flush=True)
        worst = worst or code
    print("lock released", time.strftime("%H:%M:%S"), flush=True)
    return worst


if __name__ == "__main__":
    sys.exit(main())
