"""Who calls (or jumps to) an address of the title's image: every `call rel32` and `jmp rel32` in
its executable sections whose target is one of the image offsets given, with the function each
lies in, from the user's own dump.

    python callers.py <functions.sqlite> <exe> <rva hex> [<rva hex> ...] [--top N]

A byte scan, not a disassembly: an `E8`/`E9` byte that is the middle of another instruction and
happens to be followed by the right displacement is listed too (rare; `dis.py` at the place
tells). Calls through a register or a table are not found. Read-only: nothing is written
anywhere, and nothing of the image is printed but offsets.
"""
import argparse
import sqlite3

import numpy

ap = argparse.ArgumentParser()
ap.add_argument("db")
ap.add_argument("exe")
ap.add_argument("rva", type=lambda v: int(v, 16), nargs="+")
ap.add_argument("--top", type=int, default=60)
a = ap.parse_args()

con = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
cur = con.cursor()
base = int(dict(cur.execute("select key, value from meta"))["imagebase"], 16)
sections = cur.execute("select name, va, vsize, raw_off, raw_size from sections").fetchall()
funcs = numpy.array([row[0] - base for row in cur.execute("select addr from funcs order by addr")], dtype=numpy.int64)
sizes = dict((row[0] - base, row[1]) for row in cur.execute("select addr, size from funcs"))

found = {target: [] for target in a.rva}
with open(a.exe, "rb") as fh:
    for name, va, vsize, raw_off, raw_size in sections:
        # Code lies where functions do.
        lo = numpy.searchsorted(funcs, va)
        if lo >= len(funcs) or funcs[lo] >= va + max(vsize, raw_size):
            continue
        fh.seek(raw_off)
        data = numpy.frombuffer(fh.read(min(vsize, raw_size)), dtype=numpy.uint8)
        for opcode, kind in ((0xE8, "call"), (0xE9, "jmp")):
            at = numpy.flatnonzero(data[:-4] == opcode)
            # The displacement's four bytes, little-endian, signed.
            disp = (
                data[at + 1].astype(numpy.int64)
                | data[at + 2].astype(numpy.int64) << 8
                | data[at + 3].astype(numpy.int64) << 16
                | data[at + 4].astype(numpy.int64) << 24
            )
            disp = numpy.where(disp >= 1 << 31, disp - (1 << 32), disp)
            target = va + at + 5 + disp
            for wanted in a.rva:
                for place in at[target == wanted]:
                    found[wanted].append((va + int(place), kind))

for wanted, places in found.items():
    print(f"image+{wanted:#x}: {len(places)} direct calls and jumps")
    by_function = {}
    for place, kind in sorted(places):
        i = int(numpy.searchsorted(funcs, place, side="right")) - 1
        start = int(funcs[i]) if i >= 0 else 0
        inside = start + sizes.get(start, 0) > place
        by_function.setdefault(start if inside else None, []).append((place, kind))
    for start, sites in sorted(by_function.items(), key=lambda kv: (kv[0] is None, kv[0] or 0))[: a.top]:
        where = f"function image+{start:#x} ({sizes[start]} bytes)" if start is not None else "outside the function table"
        print(f"  {where}: " + ", ".join(f"{kind} at +{place:#x}" for place, kind in sites[:8]) + (" ..." if len(sites) > 8 else ""))
    if len(by_function) > a.top:
        print(f"  ... and {len(by_function) - a.top} more functions")
