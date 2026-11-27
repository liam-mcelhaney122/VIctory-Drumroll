"""Instructions of the title's image that name a global through `[rip+disp32]`, from the user's own
dump.

    python riprefs.py <functions.sqlite> <exe> <rva hex> [<rva hex> ...] [--top N]

Scans the executable section for a 32-bit displacement that, counted from the end of its
instruction, lands on one of the image offsets given (the displacement may be followed by an
immediate of 0, 1, 2 or 4 bytes), then disassembles the function each hit lies in and prints the
instruction that holds it: a hit that is no operand of an instruction there is dropped. Says
whether the instruction writes the global (its first operand is the memory one and the mnemonic is
not a compare or test). Read-only: nothing is written anywhere, and nothing of the image is
printed but single instructions.
"""
import argparse
import sqlite3

import capstone
import numpy

ap = argparse.ArgumentParser()
ap.add_argument("db")
ap.add_argument("exe")
ap.add_argument("rva", type=lambda v: int(v, 16), nargs="+")
ap.add_argument("--top", type=int, default=80)
a = ap.parse_args()

con = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
cur = con.cursor()
base = int(dict(cur.execute("select key, value from meta"))["imagebase"], 16)
sections = cur.execute("select name, va, vsize, raw_off, raw_size from sections").fetchall()
md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
md.detail = True
READS = ("cmp", "test", "bt", "push", "call", "jmp", "vucomiss", "vcomiss", "ucomiss", "comiss")

CHUNK = 8 << 20


def hits(fh, va, raw_off, size, targets):
    """(site of the displacement, target) for every displacement that lands on a target."""
    found = []
    done = 0
    while done < size:
        fh.seek(raw_off + done)
        data = numpy.frombuffer(fh.read(min(CHUNK + 3, size - done)), dtype=numpy.uint8)
        if len(data) < 4:
            break
        n = len(data) - 3
        disp = (
            data[0:n].astype(numpy.int64)
            | data[1 : n + 1].astype(numpy.int64) << 8
            | data[2 : n + 2].astype(numpy.int64) << 16
            | data[3 : n + 3].astype(numpy.int64) << 24
        )
        disp = numpy.where(disp >= 1 << 31, disp - (1 << 32), disp)
        site = va + done + numpy.arange(n, dtype=numpy.int64)
        for tail in (0, 1, 2, 4):
            landed = site + 4 + tail + disp
            for target in targets:
                for at in numpy.flatnonzero(landed == target):
                    found.append((int(site[at]), target))
        done += CHUNK
    return sorted(set(found))


def instruction_at(fh, site):
    row = cur.execute("select addr, size from funcs where addr <= ? order by addr desc limit 1", (base + site,)).fetchone()
    if not row or not (row[0] - base <= site < row[0] - base + row[1]):
        return None, None
    start, size = row[0] - base, row[1]
    for _name, va, vsize, raw_off, raw_size in sections:
        if va <= start < va + max(vsize, raw_size):
            fh.seek(raw_off + (start - va))
            code = fh.read(size)
            break
    else:
        return None, None
    for ins in md.disasm(code, start):
        if ins.address <= site < ins.address + ins.size:
            return start, ins
        if ins.address > site:
            break
    return start, None


with open(a.exe, "rb") as fh:
    for name, va, vsize, raw_off, raw_size in sections:
        if name != ".text":
            continue
        shown = {target: 0 for target in a.rva}
        for site, target in hits(fh, va, raw_off, min(vsize, raw_size), a.rva):
            func, ins = instruction_at(fh, site)
            if ins is None:
                continue
            rip = [o for o in ins.operands if o.type == capstone.x86.X86_OP_MEM and o.mem.base == capstone.x86.X86_REG_RIP]
            if not rip or ins.address + ins.size + rip[0].mem.disp != target:
                continue
            first = ins.operands[0]
            writes = (
                first.type == capstone.x86.X86_OP_MEM
                and first.mem.base == capstone.x86.X86_REG_RIP
                and not ins.mnemonic.startswith(READS)
            )
            kind = "lea" if ins.mnemonic == "lea" else ("WRITES" if writes else "reads")
            shown[target] += 1
            if shown[target] <= a.top:
                print(f"image+{target:#x}: {kind:6s} at image+{ins.address:#x} in image+{func:#x}:  {ins.mnemonic} {ins.op_str}")
        for target, count in shown.items():
            print(f"image+{target:#x}: {count} instructions in all")
