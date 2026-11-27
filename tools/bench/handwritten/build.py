#!/usr/bin/env python3
"""Compiles the hand-written shaders of this folder for `victory replay --shaders`.

    python tools/bench/handwritten/build.py <out-folder>

Each `<hash>.hlsl` here does the job of the title's shader of that hash (the hash the runtime
names it by), written by hand from what its translation does and bound the same way: the stage's
user-data dwords as root constants at b0, views taken from the heap by the slot a dword names.
The output is `<out-folder>/<hash>.dxil`, the name `--shaders` looks for, so a replay can run a
pass as translated and as written by hand turn by turn (`--variant "shaders=<out-folder>,..."`,
docs/card-time-nvidia.md). The target profile is the file's `// target:` line (`cs_6_6`).

Needs `dxc.exe` of a Windows SDK (the newest under `Windows Kits\\10\\bin` is taken; `DXC` in the
environment names another).
"""
from __future__ import annotations

import os
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def find_dxc() -> Path | None:
    named = os.environ.get("DXC")
    if named:
        return Path(named)
    kits = Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / "Windows Kits" / "10" / "bin"
    found = sorted(kits.glob("10.*/x64/dxc.exe"), key=lambda p: [int(n) for n in p.parts[-3].split(".")])
    return found[-1] if found else None


def target_of(text: str) -> str:
    """The profile a source names in its `// target:` line."""
    m = re.search(r"^//\s*target:\s*(\w+)\s*$", text, re.MULTILINE)
    return m.group(1) if m else "cs_6_6"


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    dxc = find_dxc()
    if dxc is None or not dxc.exists():
        print("no dxc.exe found (set DXC)")
        return 1
    worst = 0
    for source in sorted(HERE.glob("*.hlsl")):
        target = target_of(source.read_text(encoding="utf-8"))
        made = out / f"{source.stem}.dxil"
        code = subprocess.call(
            [str(dxc), "-nologo", "-T", target, "-E", "main", "-O3", "-HV", "2021", str(source), "-Fo", str(made)],
            stdout=subprocess.DEVNULL)
        print(f"{source.name}: {target}, {'failed' if code else made}")
        worst = worst or code
    return worst


if __name__ == "__main__":
    sys.exit(main())
