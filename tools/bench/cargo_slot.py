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

Two `--all` commands must not each hold one slot and wait for the other (that never ends, and every
build queues behind them): only one of them at a time takes slots (a gate, `all.lock`), and one that
gets no further slot for a while lets go of what it holds and starts again, which also ends a wait
against a copy of this script from before the gate.

Builds and benchmark runs take turns in the order they came (a ticket each, a locked file in
`queue/` named by its time): a build waits for the benchmark runs that asked before it, a benchmark
run for the builds and runs that asked before it. Before, every waiting benchmark run went ahead of
every build; with ten checkouts asking for runs one after another a build waited 23 minutes
(2026-11-26), and its checkout's own run with it. A ticket whose owner is gone is nobody's lock
and is thrown away by the next one to look.
"""
from __future__ import annotations

import msvcrt
import os
import random
import subprocess
import sys
import tempfile
import time
from pathlib import Path

SLOTS = 2
FOLDER = Path(tempfile.gettempdir()) / "victory-cargo-slots"
# Seconds an `--all` command keeps some of the slots without getting another, before it lets go.
PATIENCE = 180.0


def try_lock(index):
    """The lock of slot `index`, or of the gate (`index` "all"), if nobody holds it."""
    FOLDER.mkdir(parents=True, exist_ok=True)
    handle = open(FOLDER / ("all.lock" if index == "all" else f"slot-{index}.lock"), "a+b")
    try:
        handle.seek(0)
        msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
        return handle
    except OSError:
        handle.close()
        return None


class Ticket:
    """A place in the line: a file named by the time it was made, locked while its owner waits."""

    def __init__(self, kind: str):
        folder = FOLDER / "queue"
        folder.mkdir(parents=True, exist_ok=True)
        self.kind = kind
        self.path = folder / f"{time.time_ns():020d}-{os.getpid()}-{kind}.ticket"
        self.handle = open(self.path, "a+b")
        self.handle.seek(0)
        msvcrt.locking(self.handle.fileno(), msvcrt.LK_NBLCK, 1)

    def behind(self, kinds) -> bool:
        """Whether someone of `kinds` who asked before this one is still waiting."""
        for path in sorted(self.path.parent.glob("*.ticket")):
            if path.name >= self.path.name:
                break
            if path.name.rsplit("-", 1)[-1].removesuffix(".ticket") not in kinds:
                continue
            try:
                handle = open(path, "a+b")
            except OSError:
                continue
            try:
                handle.seek(0)
                msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
            except OSError:
                # Its owner holds it: alive, and waiting.
                handle.close()
                return True
            # Nobody's: its owner ended without taking it away.
            handle.close()
            try:
                path.unlink()
            except OSError:
                pass
        return False

    def done(self):
        if self.handle is not None:
            self.handle.close()
            self.handle = None
            try:
                self.path.unlink()
            except OSError:
                pass


def gate_free() -> bool:
    """Whether no `--all` command holds the gate (none runs, none is taking its slots)."""
    handle = try_lock("all")
    if handle is None:
        return False
    handle.close()
    return True


def take(count: int, tick: float = 2.0):
    held = []
    waited = False
    ticket = Ticket("one")
    try:
        while len(held) < count:
            # A benchmark run that asked first goes first, and one that has the gate is running or
            # taking its slots: a slot that came free was taken by the next build before the
            # benchmark's next look, for as long as builds kept coming. One that asked later waits
            # for this build (`take_all`).
            if not held and (ticket.behind(("all",)) or not gate_free()):
                if not waited:
                    print("[cargo_slot] a benchmark run asked first or is running: this build waits for it...", file=sys.stderr, flush=True)
                    waited = True
                time.sleep(tick)
                continue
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
                time.sleep(tick)
    finally:
        ticket.done()
    return held


def take_all(patience: float = PATIENCE, pause=lambda: time.sleep(random.uniform(3.0, 9.0)), tick: float = 2.0):
    """Every slot, and the gate: no other `--all` command takes slots meanwhile."""
    waited = False
    ticket = Ticket("all")
    try:
        # The builds and the benchmark runs that asked before this one go first.
        while ticket.behind(("one", "all")):
            if not waited:
                print("[cargo_slot] builds or benchmark runs asked first: waiting for my turn...", file=sys.stderr, flush=True)
                waited = True
            time.sleep(tick)
        gate = try_lock("all")
        while gate is None:
            if not waited:
                print("[cargo_slot] waiting for another benchmark run to end...", file=sys.stderr, flush=True)
                waited = True
            time.sleep(tick)
            gate = try_lock("all")
    finally:
        # With the gate held, builds wait for it; the ticket has done its work.
        ticket.done()
    held = []
    last = time.monotonic()
    while len(held) < SLOTS:
        for index in range(SLOTS):
            if any(h.name.endswith(f"slot-{index}.lock") for h in held):
                continue
            handle = try_lock(index)
            if handle:
                held.append(handle)
                last = time.monotonic()
        if len(held) == SLOTS:
            break
        if not waited:
            print(f"[cargo_slot] waiting for {SLOTS - len(held)} build slot(s)...", file=sys.stderr, flush=True)
            waited = True
        if held and time.monotonic() - last > patience:
            # Whoever holds the rest may be waiting for these (a copy of this script without the gate).
            print("[cargo_slot] no further slot in a while: letting go and starting again", file=sys.stderr, flush=True)
            for handle in held:
                handle.close()
            held = []
            pause()
            last = time.monotonic()
            continue
        time.sleep(tick)
    return [gate, *held]


def main() -> int:
    args = sys.argv[1:]
    if args and args[0] == "--all":
        # Hold every slot while another command runs: `cargo_slot.py --all -- <command...>`.
        command = args[2:] if len(args) > 1 and args[1] == "--" else args[1:]
        held = take_all()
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
