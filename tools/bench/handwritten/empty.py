#!/usr/bin/env python3
"""Makes an empty compute shader for every compute program of a census, for `victory replay`.

    python tools/bench/handwritten/empty.py <census.tsv> <out-folder>

`census.tsv` is `victory replay --retranslate`'s with `VICTORY_SHADER_CENSUS=1` (it has each
program's hash and thread group). For every compute program in it the output folder gets
`<hash>.dxil`: a compute shader of the same thread group that does nothing and reads nothing
(so it fits any root signature). A replay with `--shaders <out-folder>` (or a variant with
`shaders=<out-folder>`) then starts every one of the frame's compute passes, with its groups,
barriers, pipeline and root arguments, and runs no shader code in them: what is left of the
compute passes' time is the price of starting them (docs/card-time-nvidia.md). Draws keep their
shaders.

Needs `dxc.exe` (see build.py).
"""
from __future__ import annotations

import csv
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import build  # noqa: E402  (find_dxc)

SOURCE = "[numthreads(X, Y, Z)]\nvoid main() {}\n"


def groups_of(rows) -> dict[str, tuple[int, int, int]]:
    """The thread group of each compute program of a census."""
    out = {}
    for r in rows:
        t = (r.get("threads") or "").split("x")
        if r.get("stage") == "compute" and len(t) == 3 and all(p.isdigit() for p in t):
            out[r["hash"]] = (int(t[0]), int(t[1]), int(t[2]))
    return out


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__)
        return 2
    out = Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    with open(sys.argv[1], encoding="utf-8") as f:
        groups = groups_of(csv.DictReader(f, delimiter="\t"))
    dxc = build.find_dxc()
    if dxc is None or not dxc.exists():
        print("no dxc.exe found (set DXC)")
        return 1
    made: dict[tuple[int, int, int], Path] = {}
    with tempfile.TemporaryDirectory() as scratch:
        source = Path(scratch) / "empty.hlsl"
        source.write_text(SOURCE, encoding="utf-8")
        for size in sorted(set(groups.values())):
            to = Path(scratch) / ("empty-%dx%dx%d.dxil" % size)
            defines = [f"-DX={size[0]}", f"-DY={size[1]}", f"-DZ={size[2]}"]
            code = subprocess.call([str(dxc), "-nologo", "-T", "cs_6_6", "-E", "main", *defines, str(source),
                                    "-Fo", str(to)], stdout=subprocess.DEVNULL)
            if code:
                print(f"{size}: dxc failed")
                return code
            made[size] = to
        for name, size in groups.items():
            shutil.copyfile(made[size], out / f"{name}.dxil")
    print(f"{len(groups)} empty compute shaders of {len(made)} thread groups in {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
