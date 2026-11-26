#!/usr/bin/env python3
"""Rank the title's write-fault sites from a fault book (VICTORY_FAULT_BOOK=<file>).

    python tools/bench/faultsites.py <file>.0.bin [<file>.1.bin ...] [--log <run log>] [--base 0x...] [--top 30]

The runtime writes 40-byte records for 40 frames from each asked time (crates/victory-gpu/src/
faultbook.rs): ticks of the performance counter, three words a, b, c, the thread, and what:
0 a frame ended; 1 a write fault opened block a (b: blocks opened << 32 | ns waiting for the
guards' lock; c: ns with it); 9 the instruction at a made that fault (block b); 10 a store (the
instruction at a) was done beside the guard of block b; 2-7 what else happened to blocks.

A `Site` record follows its `Fault` record on the same thread, so each fault's nanoseconds are
booked to the instruction that made it. Addresses are absolute; with the image's base (`--base`,
or found in `--log` as the lowest address the log names for the title's image) they are printed
as image offsets, the form the reference fork's comments and a disassembler use.
"""
from __future__ import annotations

import argparse
import collections
import re
import struct
import sys
from pathlib import Path

RECORD = struct.Struct("<qQQQII")
FRAME, FAULT, TAKEN, KNOWN, ASKED, OURS, ALIAS, OPEN, SITE, STORED = 0, 1, 2, 3, 4, 5, 6, 7, 9, 10
NAMES = {0: "frames", 1: "faults", 2: "taken", 3: "known", 4: "asked", 5: "ours", 6: "alias", 7: "open", 9: "sites", 10: "stored"}


def read(path: Path):
    data = path.read_bytes()
    return [RECORD.unpack_from(data, i) for i in range(0, len(data) - RECORD.size + 1, RECORD.size)]


def base_from_log(log: Path) -> int | None:
    pattern = re.compile(r"(?:image|title)[^\n]{0,80}?(?:base|at|mapped)[= ]+(0x[0-9a-fA-F]{9,16})")
    with log.open("r", encoding="utf-8", errors="replace") as fh:
        for line in fh:
            m = pattern.search(line)
            if m:
                return int(m.group(1), 16)
    return None


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("books", nargs="+")
    ap.add_argument("--log")
    ap.add_argument("--base", type=lambda v: int(v, 16))
    ap.add_argument("--top", type=int, default=30)
    ap.add_argument("--page", type=lambda v: int(v, 16), default=0x1000, help="group sites by this many bytes of code as well")
    a = ap.parse_args()
    base = a.base if a.base is not None else (base_from_log(Path(a.log)) if a.log else None)

    kinds = collections.Counter()
    frames = 0
    sites = collections.defaultdict(lambda: [0, 0, 0, set(), set()])  # faults, wait ns, held ns, blocks, threads
    stored = collections.Counter()
    for book in a.books:
        last_fault = {}
        for at, wa, wb, wc, thread, what in read(Path(book)):
            kinds[what] += 1
            if what == FRAME:
                frames += 1
            elif what == FAULT:
                last_fault[thread] = (wb & 0xFFFFFFFF, wc)
            elif what == SITE:
                wait, held = last_fault.pop(thread, (0, 0))
                s = sites[wa]
                s[0] += 1
                s[1] += wait
                s[2] += held
                s[3].add(wb)
                s[4].add(thread)
            elif what == STORED:
                stored[wa] += 1
    frames = max(frames, 1)
    print("records: " + ", ".join(f"{NAMES.get(k, k)} {v}" for k, v in sorted(kinds.items())))
    total = sum(s[0] for s in sites.values())
    total_ns = sum(s[1] + s[2] for s in sites.values())
    print(f"{frames} frames; {total / frames:.0f} write faults a frame at {len(sites)} instructions; "
          f"{total_ns / frames / 1e6:.2f} ms a frame in them (waiting for the guards' lock and holding it)")
    if base is None and sites:
        lowest = min(sites)
        print(f"no image base given: addresses are absolute (lowest site {lowest:#x})")

    def name(address: int) -> str:
        return f"image+{address - base:#x}" if base is not None and address >= base else f"{address:#x}"

    print(f"\n{'faults/frame':>12s} {'ms/frame':>9s} {'blocks':>7s} {'threads':>7s}  instruction")
    ranked = sorted(sites.items(), key=lambda kv: -(kv[1][1] + kv[1][2]))
    for address, (count, wait, held, blocks, threads) in ranked[: a.top]:
        print(f"{count / frames:12.1f} {(wait + held) / frames / 1e6:9.3f} {len(blocks):7d} {len(threads):7d}  {name(address)}")

    groups = collections.defaultdict(lambda: [0, 0, set()])
    for address, (count, wait, held, _, _) in sites.items():
        g = groups[address // a.page * a.page]
        g[0] += count
        g[1] += wait + held
        g[2].add(address)
    print(f"\nby {a.page:#x} bytes of code:\n{'faults/frame':>12s} {'ms/frame':>9s} {'sites':>6s}  code")
    for start, (count, ns, members) in sorted(groups.items(), key=lambda kv: -kv[1][1])[: a.top // 2]:
        print(f"{count / frames:12.1f} {ns / frames / 1e6:9.3f} {len(members):6d}  {name(start)}")
    if stored:
        print(f"\nstores done beside the guards: {sum(stored.values()) / frames:.1f} a frame at {len(stored)} instructions")
    return 0


if __name__ == "__main__":
    sys.exit(main())
