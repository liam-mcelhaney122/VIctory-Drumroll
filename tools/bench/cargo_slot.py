#!/usr/bin/env python3
"""Run cargo while holding one of a few machine-wide slots.

    python tools/bench/cargo_slot.py test -p victory-gpu
    python tools/bench/cargo_slot.py build --release -p victory --features diagnostics --bins

Several checkouts of this repository are built side by side on one desktop PC whose commit limit
is nearly used up. Two compilers of the large crates at once is what it takes without failing
allocations, so every heavy cargo command goes through here: it waits for a free slot (a locked
file in the temp folder), then runs `cargo <args>` in the current directory with the same exit
code. A benchmark run takes every slot (`--all`, used by the orchestrator) so nothing compiles
while frame times are measured.
"""
from __future__ import annotations

import msvcrt
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

SLOTS = 2
FOLDER = Path(tempfile.gettempdir()) / "victory-cargo-slots"


def try_lock(index: int):
    FOLDER.mkdir(parents=True, exist_ok=True)
    handle = open(FOLDER / f"slot-{index}.lock", "a+b")
    try:
        handle.seek(0)
        msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
        return handle
    except OSError:
        handle.close()
        return None


def take(count: int):
    held = []
    waited = False
    while len(held) < count:
        for index in range(SLOTS):
            if len(held) == count:
                break
            if any(h.name.endswith(f"slot-{index}.lock") for h in held):
                continue
            handle = try_lock(index)
            if handle:
                held.append(handle)
        if len(held) < count:
            if not waited:
                print(f"[cargo_slot] waiting for {count - len(held)} build slot(s)...", file=sys.stderr, flush=True)
                waited = True
            time.sleep(2.0)
    return held


def main() -> int:
    args = sys.argv[1:]
    if args and args[0] == "--all":
        # Hold every slot while another command runs: `cargo_slot.py --all -- <command...>`.
        command = args[2:] if len(args) > 1 and args[1] == "--" else args[1:]
        held = take(SLOTS)
        try:
            return subprocess.call(command)
        finally:
            for handle in held:
                handle.close()
    held = take(1)
    env = dict(os.environ)
    env.setdefault("CARGO_BUILD_JOBS", "6")
    try:
        return subprocess.call(["cargo", *args], env=env)
    finally:
        for handle in held:
            handle.close()


if __name__ == "__main__":
    sys.exit(main())
