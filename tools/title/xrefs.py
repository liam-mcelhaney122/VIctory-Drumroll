"""Direct calls and jumps to an image offset of the title's image, from the user's own dump.

    python xrefs.py <functions.sqlite> <exe> <rva hex> [<rva hex> ...]

Scans the executable sections for `call rel32` (E8) and `jmp rel32` (E9) whose target is one of the
given image offsets, and names the function each lies in (bounds from the function table, .pdata).
A byte pattern, not a disassembly: a hit inside data or in the middle of an instruction is possible
and each is to be confirmed with dis.py (`--mark <site>`). Calls through a register or a table are
not found. Read-only: nothing is written anywhere.
"""
import argparse
import sqlite3
import struct

ap = argparse.ArgumentParser()
ap.add_argument("db")
ap.add_argument("exe")
ap.add_argument("rva", type=lambda v: int(v, 16), nargs="+")
a = ap.parse_args()

con = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
cur = con.cursor()
base = int(dict(cur.execute("select key, value from meta"))["imagebase"], 16)
sections = cur.execute("select name, va, vsize, raw_off, raw_size from sections").fetchall()
targets = set(a.rva)

with open(a.exe, "rb") as fh:
    for name, va, vsize, raw_off, raw_size in sections:
        if not name.startswith(".text") and name not in ("PAGE", "INIT", ".orpc"):
            continue
        fh.seek(raw_off)
        code = fh.read(min(vsize, raw_size))
        for opcode, kind in ((b"\xe8", "call"), (b"\xe9", "jmp")):
            at = code.find(opcode)
            while at != -1 and at + 5 <= len(code):
                site = va + at
                target = (site + 5 + struct.unpack_from("<i", code, at + 1)[0]) & 0xFFFFFFFF
                if target in targets:
                    func = cur.execute("select addr, size from funcs where addr <= ? order by addr desc limit 1", (base + site,)).fetchone()
                    inside = func and func[0] - base <= site < func[0] - base + func[1]
                    where = f"in the function at image+{func[0] - base:#x} (+{func[1]})" if inside else "in no function of the table"
                    print(f"{kind} at image+{site:#x} -> image+{target:#x}, {where}")
                at = code.find(opcode, at + 1)
