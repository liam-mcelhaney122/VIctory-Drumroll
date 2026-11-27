"""Calls and jumps through an import slot of the title's image, from the user's own dump.

    python iatrefs.py <functions.sqlite> <exe> <import name or iat rva hex> [...]

Scans the executable sections for `call [rip+disp32]` (FF 15) and `jmp [rip+disp32]` (FF 25, also
with a REX.W prefix) whose slot is the import's, and names the function each lies in (bounds from
the function table, .pdata). A jump found in a function of a few bytes is a thunk: its direct
callers (`call rel32`, E8) are listed under it. A byte pattern, not a disassembly: confirm a hit
with dis.py (`--mark <site>`). Read-only: nothing is written anywhere.
"""
import argparse
import sqlite3
import struct

ap = argparse.ArgumentParser()
ap.add_argument("db")
ap.add_argument("exe")
ap.add_argument("what", nargs="+")
a = ap.parse_args()

con = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
cur = con.cursor()
base = int(dict(cur.execute("select key, value from meta"))["imagebase"], 16)
sections = cur.execute("select name, va, vsize, raw_off, raw_size from sections").fetchall()
slots = {}
for item in a.what:
    row = cur.execute("select func, iat_rva from imports where func = ?", (item,)).fetchone()
    if row:
        slots[row[1]] = row[0]
    else:
        slots[int(item, 16)] = item


def function_of(rva):
    row = cur.execute("select addr, size from funcs where addr <= ? order by addr desc limit 1", (base + rva,)).fetchone()
    if row and row[0] - base <= rva < row[0] - base + row[1]:
        return row[0] - base, row[1]
    return None


code = []
with open(a.exe, "rb") as fh:
    for name, va, vsize, raw_off, raw_size in sections:
        if not name.startswith(".text") and name not in ("PAGE", "INIT", ".orpc"):
            continue
        fh.seek(raw_off)
        code.append((va, fh.read(min(vsize, raw_size) if raw_size else vsize)))

hits = {slot: [] for slot in slots}
for va, data in code:
    for opcode in (b"\xff\x15", b"\xff\x25"):
        at = data.find(opcode)
        while at != -1 and at + 6 <= len(data):
            target = va + at + 6 + struct.unpack_from("<i", data, at + 2)[0]
            if target in hits:
                hits[target].append((va + at, "call" if opcode[1] == 0x15 else "jmp"))
            at = data.find(opcode, at + 1)


def direct_callers(rva):
    out = []
    for va, data in code:
        at = data.find(b"\xe8")
        while at != -1 and at + 5 <= len(data):
            if va + at + 5 + struct.unpack_from("<i", data, at + 1)[0] == rva:
                out.append(va + at)
            at = data.find(b"\xe8", at + 1)
    return out


for slot, name in slots.items():
    print(f"{name} (slot image+{slot:#x}): {len(hits[slot])} sites")
    for site, kind in sorted(hits[slot]):
        f = function_of(site)
        where = f"in image+{f[0]:#x} ({f[1]} bytes)" if f else "in no function of the table"
        print(f"  {kind} at image+{site:#x} {where}")
        if kind == "jmp" and (f is None or f[1] <= 16):
            start = f[0] if f else site
            for caller in direct_callers(start):
                g = function_of(caller)
                print(f"    called at image+{caller:#x} " + (f"in image+{g[0]:#x} ({g[1]} bytes)" if g else "in no function of the table"))
