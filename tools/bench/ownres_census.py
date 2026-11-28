#!/usr/bin/env python3
"""Why the bytes a refresh found differing changed: the join of `re_notes/writers-windows.md` 4.3.

    python tools/bench/ownres_census.py <file>.0.bin [<file>.1.bin ...] [--frames N]

Reads the fault books (`VICTORY_FAULT_BOOK=<file>`, builds with diagnostics) of a run made with
`VICTORY_COPY_CHANGES` and `VICTORY_OWN_RESOURCES=census` (or `1`). Records of 40 bytes
(`crates/victory-gpu/src/faultbook.rs`): ticks, words a, b, c, thread, what. The ones used here:

    0 Frame           a frame ended
    1 Fault (a)       a title write opened block a          9 Site (a rip, b block)
    2 Taken [a, b)    blocks taken by a refresh             7 Open (a) a fault someone else opened
    5 Ours [a, b)     we opened the blocks (our writes)
    11 Remapped [a,b] mapped anew; c: 1 processor side, 2 card side, 0 elsewhere, 3 unmapped
    12 Differed (a)   b bytes differed in block a; c: asker (low byte, 0xff unknown), 0x100 when in
                      no title buffer object, bits 16.. what they lie in (`crate::ownres::Lies`)
    13 Chunk [a, b]   a loaded resource's chunk got its address; c: 0 processor part, 1 card part
    14 Done [a, b]    the title said a resource's card part final
    15 Final [a, b]   a batch's pages were written

Blocks are 64 KiB; the tiled heap's processor block `p` and card block `p + 0x40000` are one
(`+0x400000000`). For every Differed record, the events on its block since that block was last
taken decide the cause: a title fault (with its instruction) = **title**, our opening = **ours**, a
remapping = **remap**, a Done or Final = **told**, none = **unrecorded**. Bytes are summed a frame
by cause, by what they lie in (the layer's own reading when it found them), and by in/outside a
buffer object. That table is what `VICTORY_OWN_RESOURCES` can own: only what it shows as told.
"""
from __future__ import annotations

import argparse
import collections
import struct
from pathlib import Path

RECORD = struct.Struct("<qQQQII")
FRAME, FAULT, TAKEN, OURS, OPEN, SITE = 0, 1, 2, 5, 7, 9
REMAPPED, DIFFERED, CHUNK, DONE, FINAL = 11, 12, 13, 14, 15
LIES = ["told done", "made with bytes", "R5 at creation", "told page", "streaming", "filling", "locked/ending", "none (tiled heap)", "none (elsewhere)"]
CAUSES = ["title", "ours", "remap", "told", "unrecorded"]
TWIN = 0x40000


def one(block: int) -> int:
    """The tiled heap's processor block as its card twin; any other block as it is."""
    return block + TWIN if 0x10000 <= block < 0x50000 else block


def cause_of(events: set[str]) -> str:
    """The cause a Differed record is booked to, by what happened to its block since its taking."""
    for c in CAUSES[:-1]:
        if c in events:
            return c
    return "unrecorded"


def join(records):
    """records: iterable of (what, a, b, c). Returns (frames, bytes by (cause, lies, outside), sites)."""
    since: dict[int, set[str]] = collections.defaultdict(set)
    sites: dict[int, int] = {}
    by = collections.Counter()
    title_sites = collections.Counter()
    frames = 0
    last_fault_block = None
    for what, a, b, c in records:
        if what == FRAME:
            frames += 1
        elif what in (FAULT, OPEN):
            since[one(a)].add("title")
            last_fault_block = one(a)
        elif what == SITE:
            sites[one(b)] = a
        elif what == OURS:
            for blk in range(a, b):
                since[one(blk)].add("ours")
        elif what == REMAPPED:
            for blk in range(a, b + 1):
                since[one(blk)].add("remap")
        elif what in (DONE, FINAL):
            for blk in range(a, b + 1):
                since[one(blk)].add("told")
        elif what == TAKEN:
            for blk in range(a, b):
                since.pop(one(blk), None)
        elif what == DIFFERED:
            blk = one(a)
            events = since.get(blk, set())
            cause = cause_of(events)
            lies = (c >> 16) & 0xff
            outside = bool(c & 0x100)
            by[(cause, lies, outside)] += b
            if cause == "title" and blk in sites:
                title_sites[sites[blk]] += b
    del last_fault_block
    return frames, by, title_sites


def read(path: Path):
    data = path.read_bytes()
    for i in range(0, len(data) - RECORD.size + 1, RECORD.size):
        _at, a, b, c, _thread, what = RECORD.unpack_from(data, i)
        yield what, a, b, c


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("books", nargs="+", type=Path)
    ap.add_argument("--frames", type=int, default=0, help="frames to divide by (default: the books' frame records)")
    ap.add_argument("--top", type=int, default=12)
    args = ap.parse_args()
    total = collections.Counter()
    sites = collections.Counter()
    frames = 0
    for book in args.books:
        f, by, s = join(read(book))
        frames += f
        total.update(by)
        sites.update(s)
    n = args.frames or max(frames, 1)
    kb = lambda v: v / n / 1024
    all_bytes = sum(total.values())
    print(f"{len(args.books)} books, {frames} frames; differing {kb(all_bytes):.1f} KB a frame")
    print("by cause:")
    for c in CAUSES:
        v = sum(x for (cause, _, _), x in total.items() if cause == c)
        print(f"  {c:11s} {kb(v):9.1f} KB  {100 * v / max(all_bytes, 1):5.1f} %")
    print("by what the layer found them in (cause columns, KB a frame):")
    print("  " + " " * 20 + "".join(f"{c:>12s}" for c in CAUSES) + "   outside objects")
    for i, name in enumerate(LIES):
        row = [sum(x for (cause, lies, _), x in total.items() if cause == c and lies == i) for c in CAUSES]
        out = sum(x for (_, lies, o), x in total.items() if lies == i and o)
        if any(row):
            print(f"  {name:20s}" + "".join(f"{kb(v):12.1f}" for v in row) + f"   {kb(out):10.1f}")
    told = sum(x for (cause, lies, _), x in total.items() if cause == "told" or lies in (0, 1, 2, 3))
    print(f"told (a Done/Final since the taking, or in a final unit or written page): {kb(told):.1f} KB a frame, {100 * told / max(all_bytes, 1):.1f} %")
    if sites:
        print("title instructions on blocks that differed (bytes a frame):")
        for site, v in sites.most_common(args.top):
            print(f"  {site:#x}  {kb(v):.1f} KB")


if __name__ == "__main__":
    main()
