"""Disassemble one function of the title's image by image offset, from the user's own dump.

    python dis.py <functions.sqlite> <exe> <rva hex> [--mark <rva hex> ...] [--max N]

Bounds come from the function table (.pdata); calls and jumps through the import table are named
(`dll!func`), direct calls show the callee's image offset. Lines given with --mark are flagged.
Read-only: nothing is written anywhere.
"""
import argparse
import sqlite3
import capstone

ap = argparse.ArgumentParser()
ap.add_argument("db")
ap.add_argument("exe")
ap.add_argument("rva", type=lambda v: int(v, 16))
ap.add_argument("--mark", type=lambda v: int(v, 16), action="append", default=[])
ap.add_argument("--max", type=int, default=400)
a = ap.parse_args()

con = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
cur = con.cursor()
base = int(dict(cur.execute("select key, value from meta"))["imagebase"], 16)
sections = cur.execute("select name, va, vsize, raw_off, raw_size from sections").fetchall()
func = cur.execute("select addr, size from funcs where addr <= ? order by addr desc limit 1", (base + a.rva,)).fetchone()
start, size = func[0] - base, func[1]
if not (start <= a.rva < start + size):
    print(f"note: {a.rva:#x} lies past the end of the function at {start:#x} (+{size}); showing the next {a.max} instructions from {a.rva:#x}")
    start, size = a.rva, 0x400
imports = {}
for dll, name, _ordinal, _ilt, iat_rva, thunk_va, _callers in cur.execute("select * from imports"):
    if iat_rva:
        imports[iat_rva] = f"{dll}!{name}"
    if thunk_va:
        imports[thunk_va - base if thunk_va >= base else thunk_va] = f"{dll}!{name} (thunk)"


def offset(rva):
    for _name, va, vsize, raw_off, raw_size in sections:
        if va <= rva < va + max(vsize, raw_size):
            return raw_off + (rva - va)
    raise SystemExit(f"{rva:#x} is in no section")


with open(a.exe, "rb") as fh:
    fh.seek(offset(start))
    code = fh.read(size)

md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
md.detail = True
print(f"function image+{start:#x}, {size} bytes")
count = 0
for ins in md.disasm(code, start):
    note = ""
    if ins.mnemonic in ("call", "jmp") or ins.mnemonic.startswith("j"):
        op = ins.operands[0] if ins.operands else None
        if op is not None and op.type == capstone.x86.X86_OP_IMM:
            target = op.imm
            if target in imports:
                note = f"  ; -> {imports[target]}"
            elif not (start <= target < start + size):
                callee = cur.execute("select addr from funcs where addr <= ? order by addr desc limit 1", (base + target,)).fetchone()
                note = f"  ; -> image+{target:#x}" + ("" if callee and callee[0] - base == target else " (inside a function)")
        elif op is not None and op.type == capstone.x86.X86_OP_MEM and op.mem.base == capstone.x86.X86_REG_RIP:
            slot = ins.address + ins.size + op.mem.disp
            note = f"  ; [{slot:#x}]" + (f" = {imports[slot]}" if slot in imports else "")
    elif any(o.type == capstone.x86.X86_OP_MEM and o.mem.base == capstone.x86.X86_REG_RIP for o in ins.operands):
        for o in ins.operands:
            if o.type == capstone.x86.X86_OP_MEM and o.mem.base == capstone.x86.X86_REG_RIP:
                slot = ins.address + ins.size + o.mem.disp
                note = f"  ; image+{slot:#x}" + (f" = {imports[slot]}" if slot in imports else "")
    flag = " <<<" if any(ins.address <= m < ins.address + ins.size or m == ins.address + ins.size for m in a.mark) else ""
    print(f"  {ins.address:#9x}  {ins.mnemonic:8s} {ins.op_str}{note}{flag}")
    count += 1
    if count >= a.max:
        print("  ...")
        break
