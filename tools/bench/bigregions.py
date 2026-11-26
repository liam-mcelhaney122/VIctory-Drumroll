#!/usr/bin/env python3
"""Lists a running process's biggest allocations and what their bytes look like.

    python tools/bench/bigregions.py --pid 1234 --min-mb 256 --out regions.txt

Walks the address space from outside (VirtualQueryEx), groups regions by allocation base, and for
every allocation of at least --min-mb prints its reserved and committed size, type, protection, how
much is resident (QueryWorkingSetEx on a sample of pages), and a hex and text sample of its first
committed bytes and of a few places further in. For allocations nobody has a name for, the bytes
usually say whose they are (descriptor tables, shader code, vertex data, zeros).

As the harness's hook:
    bench.py run ... --on-sample "python <repo>/tools/bench/bigregions.py --pid {pid} --out regions.txt"
(the hook runs in the run's folder, so a bare file name lands there).
"""
from __future__ import annotations

import argparse
import ctypes
import ctypes.wintypes as wt
import sys

kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
psapi = ctypes.WinDLL("psapi", use_last_error=True)

MEM_COMMIT, MEM_RESERVE, MEM_FREE = 0x1000, 0x2000, 0x10000
TYPES = {0x20000: "private", 0x40000: "mapped", 0x1000000: "image"}
PAGE = 4096


class MEMORY_BASIC_INFORMATION(ctypes.Structure):
    _fields_ = [
        ("BaseAddress", ctypes.c_void_p), ("AllocationBase", ctypes.c_void_p),
        ("AllocationProtect", wt.DWORD), ("PartitionId", wt.WORD), ("RegionSize", ctypes.c_size_t),
        ("State", wt.DWORD), ("Protect", wt.DWORD), ("Type", wt.DWORD),
    ]


class WORKING_SET_EX(ctypes.Structure):
    _fields_ = [("VirtualAddress", ctypes.c_void_p), ("Attributes", ctypes.c_size_t)]


kernel32.OpenProcess.restype = wt.HANDLE
kernel32.OpenProcess.argtypes = [wt.DWORD, wt.BOOL, wt.DWORD]
kernel32.VirtualQueryEx.restype = ctypes.c_size_t
kernel32.VirtualQueryEx.argtypes = [wt.HANDLE, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_size_t]
kernel32.ReadProcessMemory.argtypes = [wt.HANDLE, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_size_t,
                                       ctypes.POINTER(ctypes.c_size_t)]
psapi.QueryWorkingSetEx.argtypes = [wt.HANDLE, ctypes.c_void_p, wt.DWORD]
psapi.GetMappedFileNameW.argtypes = [wt.HANDLE, ctypes.c_void_p, wt.LPWSTR, wt.DWORD]


def protection(p: int) -> str:
    names = {0x01: "noaccess", 0x02: "r", 0x04: "rw", 0x08: "wc(copy)", 0x10: "x", 0x20: "rx", 0x40: "rwx"}
    text = names.get(p & 0xFF, hex(p & 0xFF))
    if p & 0x100:
        text += "+guard"
    if p & 0x400:
        text += "+writecombine"
    return text


def read(handle, address: int, size: int) -> bytes:
    buffer = ctypes.create_string_buffer(size)
    got = ctypes.c_size_t()
    if not kernel32.ReadProcessMemory(handle, address, buffer, size, ctypes.byref(got)):
        return b""
    return buffer.raw[:got.value]


def sample(data: bytes) -> str:
    if not data:
        return "(unreadable)"
    if not any(data):
        return "(all zeros)"
    hexed = " ".join(f"{b:02x}" for b in data[:48])
    text = "".join(chr(b) if 32 <= b < 127 else "." for b in data[:96])
    return f"{hexed} | {text}"


def resident_share(handle, pieces, probes: int = 512) -> float:
    """Share of the committed pages that are in the working set, from evenly spaced probes."""
    pages = []
    total = sum(size for _, size in pieces)
    if total == 0:
        return 0.0
    step = max(PAGE, (total // probes) // PAGE * PAGE)
    for base, size in pieces:
        pages += range(base, base + size, step)
    pages = pages[:probes * 2]
    array = (WORKING_SET_EX * len(pages))()
    for i, address in enumerate(pages):
        array[i].VirtualAddress = address
    if not psapi.QueryWorkingSetEx(handle, array, ctypes.sizeof(array)):
        return -1.0
    return sum(1 for entry in array if entry.Attributes & 1) / len(pages)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--pid", type=int, required=True)
    ap.add_argument("--min-mb", type=int, default=256)
    ap.add_argument("--out")
    args = ap.parse_args()

    handle = kernel32.OpenProcess(0x0400 | 0x0010, False, args.pid)  # query information, read memory
    if not handle:
        print("cannot open the process", file=sys.stderr)
        return 1
    groups: dict[int, dict] = {}
    address = 0
    info = MEMORY_BASIC_INFORMATION()
    while kernel32.VirtualQueryEx(handle, address, ctypes.byref(info), ctypes.sizeof(info)):
        size = info.RegionSize
        if info.State != MEM_FREE and info.AllocationBase:
            g = groups.setdefault(info.AllocationBase, {
                "reserved": 0, "committed": 0, "type": TYPES.get(info.Type, hex(info.Type)),
                "protect": set(), "alloc_protect": info.AllocationProtect, "pieces": []})
            g["reserved"] += size
            if info.State == MEM_COMMIT:
                g["committed"] += size
                g["protect"].add(protection(info.Protect))
                g["pieces"].append((info.BaseAddress, size))
        address = (info.BaseAddress or 0) + size
        if address >= 0x7FFF_FFFF_0000:
            break

    lines = []
    big = sorted(((b, g) for b, g in groups.items() if g["reserved"] >= args.min_mb << 20),
                 key=lambda item: -item[1]["committed"])
    lines.append(f"{len(groups)} allocations; {len(big)} of at least {args.min_mb} MB reserved, by committed size")
    for base, g in big:
        name = ctypes.create_unicode_buffer(520)
        mapped = name.value if psapi.GetMappedFileNameW(handle, base, name, 520) else ""
        share = resident_share(handle, g["pieces"])
        lines.append("")
        lines.append(
            f"{base:#014x}: reserved {g['reserved'] >> 20} MB, committed {g['committed'] >> 20} MB in "
            f"{len(g['pieces'])} runs, about {max(share, 0) * g['committed'] / 2**20:.0f} MB resident, {g['type']}, "
            f"protection {sorted(g['protect'])}, allocated as {protection(g['alloc_protect'])} {mapped}")
        pieces = g["pieces"]
        if not pieces:
            continue
        spots = [pieces[0][0]]
        committed = g["committed"]
        for fraction in (0.1, 0.35, 0.6, 0.85):
            want, seen = int(committed * fraction), 0
            for start, size in pieces:
                if seen + size > want:
                    spots.append((start + (want - seen)) & ~0xFFF)
                    break
                seen += size
        for spot in spots:
            lines.append(f"    {spot:#014x}: {sample(read(handle, spot, 256))}")
    text = "\n".join(lines)
    if args.out:
        with open(args.out, "w", encoding="utf-8") as f:
            f.write(text + "\n")
    print(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
