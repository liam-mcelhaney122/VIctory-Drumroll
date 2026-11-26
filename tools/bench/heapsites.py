#!/usr/bin/env python3
"""Name the stacks of a heap profile (`heap-profile-<pid>.txt`) and sum them by owning function.

    python tools/bench/heapsites.py "%LOCALAPPDATA%/DexNom Runtime/cache/heap-profile-1234.txt" \
        --exe target/release/victory.exe

A diagnostics build run with VICTORY_HEAP_PROFILE=1 writes the profile with each memory line: the
stacks holding the most estimated live bytes of our own heap, frames as `module+0xRVA`. This
resolves the frames of the given exe with cdb against the PDB beside it (or --symbols), drops the
allocator's and the standard library's frames from the top of each stack, and prints
(a) the top stacks with names and (b) a table by owning function: the first frame inside
victory_gpu::, victory_hle::, victory_shader::, victory_loader:: or victory::.

The exe must be the very build that wrote the profile: offsets into another build name the wrong
functions without any error.
"""
from __future__ import annotations

import argparse
import re
import struct
import subprocess
import sys
import tempfile
from collections import defaultdict
from pathlib import Path

CDB_CANDIDATES = [
    r"C:\Program Files (x86)\Windows Kits\10\Debuggers\x64\cdb.exe",
    r"C:\Program Files\Windows Kits\10\Debuggers\x64\cdb.exe",
]
BATCH = 400

HEADER = re.compile(r"^#(\d+) bytes (\d+) \(.*?\) blocks (\d+) mean (\d+) B samples (\d+)")
FRAME = re.compile(r"^  (\S+?)\+0x([0-9a-fA-F]+)\s*$")
TOTALS = re.compile(r"^estimated live: (\d+) bytes .*? in (\d+) blocks; exact .*?: (\d+) bytes .*? in (\d+) blocks")
OWNER = re.compile(r"^[<&\s]*(?:dyn\s+)?(victory(?:_gpu|_hle|_shader|_loader)?)::")
# Frames of the allocator itself and of the libraries between it and the code that asked.
ALLOCATOR = re.compile(
    r"^[<&\s]*(?:alloc::|core::|std::|hashbrown::|__rust_|__rg_|__rdl_|__rustc::"
    r"|victory_gpu::copystat::(?:_::|heapprof::(?:made|released|resizing|maybe_sample|sampled)\b"
    r"|impl\$\d+::(?:alloc|alloc_zeroed|dealloc|realloc)\b|Counting\b))"
)


def parse(path: Path):
    stacks, totals = [], None
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        m = TOTALS.match(line)
        if m:
            totals = tuple(int(x) for x in m.groups())
            continue
        m = HEADER.match(line)
        if m:
            rank, nbytes, blocks, mean, samples = (int(x) for x in m.groups())
            stacks.append({"rank": rank, "bytes": nbytes, "blocks": blocks, "samples": samples, "frames": []})
            continue
        m = FRAME.match(line)
        if m and stacks:
            stacks[-1]["frames"].append((m.group(1), int(m.group(2), 16)))
    return stacks, totals


def image_base(exe: Path) -> int:
    data = exe.read_bytes()[:4096]
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe:pe + 4] != b"PE\0\0":
        raise SystemExit(f"{exe}: not a PE image")
    magic = struct.unpack_from("<H", data, pe + 24)[0]
    if magic != 0x20B:
        raise SystemExit(f"{exe}: not a 64-bit image")
    return struct.unpack_from("<Q", data, pe + 24 + 24)[0]


LN_LINE = re.compile(r"^\([0-9a-fA-F`]+\)\s+(.+?)(?:\s+\|\s+\(|$)")


def resolve(cdb: str, exe: Path, symbols: Path, rvas: list[int]) -> dict[int, str]:
    """Function name with offset for each RVA (module prefix removed), by cdb on the image file."""
    base = image_base(exe)
    names: dict[int, str] = {}
    for start in range(0, len(rvas), BATCH):
        chunk = rvas[start:start + BATCH]
        script = "".join(f".echo HS_{rva:x}\nln {base + rva:#x}\n" for rva in chunk) + ".echo HS_END\nq\n"
        with tempfile.NamedTemporaryFile("w", suffix=".txt", delete=False) as f:
            f.write(script)
            script_path = f.name
        try:
            out = subprocess.run(
                [cdb, "-z", str(exe), "-y", str(symbols), "-cf", script_path],
                capture_output=True, text=True, errors="replace", timeout=600,
            ).stdout
        finally:
            Path(script_path).unlink(missing_ok=True)
        current = None
        for line in out.splitlines():
            line = line.strip()
            # The prompt may precede the echo on the same line.
            m = re.search(r"HS_([0-9a-f]+|END)$", line)
            if m:
                current = None if m.group(1) == "END" else int(m.group(1), 16)
                continue
            if current is None or current in names:
                continue
            m = LN_LINE.match(line)
            if m:
                name = m.group(1).strip()
                names[current] = name.split("!", 1)[1] if "!" in name else name
    return names


def function(name: str) -> str:
    return re.sub(r"\+0x[0-9a-fA-F]+$", "", name)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("profile", type=Path)
    ap.add_argument("--exe", type=Path, required=True, help="the exe that wrote the profile (victory.exe)")
    ap.add_argument("--symbols", type=Path, help="folder with its PDB (default: the exe's folder)")
    ap.add_argument("--module", help="module name in the profile (default: the exe's file name)")
    ap.add_argument("--top", type=int, default=20, help="stacks printed in full")
    ap.add_argument("--depth", type=int, default=8, help="frames printed per stack")
    args = ap.parse_args()

    cdb = next((p for p in CDB_CANDIDATES if Path(p).is_file()), None)
    if not cdb:
        print("cdb.exe not found (Windows SDK: Debugging Tools for Windows)", file=sys.stderr)
        return 2
    exe = args.exe.resolve()
    module = (args.module or exe.name).lower()
    stacks, totals = parse(args.profile)
    if not stacks:
        print(f"{args.profile}: no stacks", file=sys.stderr)
        return 1
    rvas = sorted({rva for s in stacks for mod, rva in s["frames"] if mod.lower() == module})
    names = resolve(cdb, exe, args.symbols or exe.parent, rvas)
    print(f"{len(names)} of {len(rvas)} {module} frames named")

    def label(mod: str, rva: int) -> str:
        if mod.lower() == module and rva in names:
            return names[rva]
        return f"{mod}+{rva:#x}"

    listed = sum(s["bytes"] for s in stacks)
    whole = totals[0] if totals else listed
    if totals:
        print(f"estimated live {totals[0] / 2**20:.1f} MB in {totals[1]} blocks; exact {totals[2] / 2**20:.1f} MB "
              f"in {totals[3]} blocks; the {len(stacks)} stacks listed hold {listed / 2**20:.1f} MB")

    owners = defaultdict(lambda: [0, 0, 0])
    print(f"\n(a) top {min(args.top, len(stacks))} stacks, allocator and library frames dropped from the top")
    for s in stacks:
        frames = [label(mod, rva) for mod, rva in s["frames"]]
        while len(frames) > 1 and ALLOCATOR.match(frames[0]):
            frames.pop(0)
        owner = next((function(f) for f in frames if OWNER.match(f) and not ALLOCATOR.match(f)), None)
        owner = owner or f"(no runtime frame) {function(frames[0]) if frames else '?'}"
        o = owners[owner]
        o[0] += s["bytes"]
        o[1] += s["blocks"]
        o[2] += 1
        if s["rank"] <= args.top:
            mean = s["bytes"] / s["blocks"] if s["blocks"] else 0
            print(f"\n#{s['rank']} {s['bytes'] / 2**20:.1f} MB ({100 * s['bytes'] / whole:.1f} %) "
                  f"in {s['blocks']} blocks, mean {mean:.0f} B, {s['samples']} samples")
            for f in frames[:args.depth]:
                print(f"    {f}")

    print(f"\n(b) by owning function (first frame in victory*::), share of the estimated total")
    print(f"{'MB':>9} {'blocks':>10} {'mean B':>8} {'share':>7} {'stacks':>6}  function")
    for owner, (nbytes, blocks, n) in sorted(owners.items(), key=lambda kv: -kv[1][0]):
        mean = nbytes / blocks if blocks else 0
        print(f"{nbytes / 2**20:9.1f} {blocks:10d} {mean:8.0f} {100 * nbytes / whole:6.1f}% {n:6d}  {owner}")
    if listed < whole:
        print(f"{(whole - listed) / 2**20:9.1f} {'':10} {'':8} {100 * (whole - listed) / whole:6.1f}%"
              f" {'':6}  (stacks beyond the file's top {len(stacks)})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
