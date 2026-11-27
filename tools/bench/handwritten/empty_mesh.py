#!/usr/bin/env python3
"""Makes a mesh shader that emits nothing for every mesh pipeline of a capture, for `victory replay`.

    victory replay <capture> --dump "[mesh " > dump.txt
    python tools/bench/handwritten/empty_mesh.py dump.txt <capture>/shaders <out-folder>

`dump.txt` is what `--dump "[mesh "` prints (a line for each pipeline with its shaders' files,
which it writes to the capture's `shaders` folder). For every mesh program in it the output
folder gets `<hash>.dxil` (the hash the runtime names the title's program by): a mesh shader of
the same thread group, the same most vertices and primitives and the same output signature
that sets its output counts to nothing. A replay with `shaders=<out-folder>` then starts every
mesh draw of the frame, with its pipeline, root arguments and groups, and runs no geometry code
and shades no pixel in it: what is left of the mesh draws' time is the price of starting them
(docs/card-time-nvidia.md). Pixel shaders are left as they are; a pipeline the driver refuses
with the empty shader (an output signature this script lays out otherwise than the
translator) keeps its own, and the replay says how many.

Left out, and counted: programs with outputs for each primitive, with system values other than
the position, and with output elements that are not float or integer vectors.

Needs `dxc.exe` (see build.py).
"""
from __future__ import annotations

import re
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import build  # noqa: E402  (find_dxc)

PIPELINE = re.compile(r"^pipeline \d+ \[mesh ([0-9a-f]{16})[,\]].*? 25=([0-9a-f]+\.dxil)")
ROW = re.compile(r"^; (\S+)\s+(\d+)\s+([xyzw ]{4})\s+(\d+)\s+(\S+)\s+(\S+)")
MESH_PROPS = re.compile(r"= !\{!(\d+), i32 (\d+), i32 (\d+), i32 (\d+), i32 (\d+)\}")
TOPOLOGY = {1: "line", 2: "triangle"}
TYPES = {"float": "float", "uint": "uint", "int": "int"}


def programs_of(dump: str) -> dict[str, str]:
    """The DXIL file of each mesh program a dump names."""
    out = {}
    for line in dump.splitlines():
        m = PIPELINE.match(line)
        if m:
            out.setdefault(m.group(1), m.group(2))
    return out


def signature_of(listing: str) -> list[tuple[str, int, int, int, str, str]] | None:
    """The rows of a disassembly's output signature: name, index, components, register, system
    value, format. `None` where there is none."""
    lines = listing.splitlines()
    try:
        at = lines.index("; Output signature:")
    except ValueError:
        return None
    rows = []
    for line in lines[at + 4:]:
        m = ROW.match(line)
        if not m:
            break
        rows.append((m.group(1), int(m.group(2)), len(m.group(3).strip()), int(m.group(4)), m.group(5), m.group(6)))
    return rows


def source_of(listing: str) -> tuple[str | None, str]:
    """The source of an empty mesh shader with a disassembled one's shape, or why there is none."""
    rows = signature_of(listing)
    if not rows:
        return None, "no output signature"
    prims = re.search(r"SigPatchConstOrPrimElements: (\d+)", listing)
    if prims and int(prims.group(1)) > 0:
        return None, "outputs for each primitive"
    threads = re.search(r"; NumThreads=\((\d+),(\d+),(\d+)\)", listing)
    props = None
    for m in MESH_PROPS.finditer(listing):
        # (the mesh properties: thread group, most vertices, most primitives, topology, payload)
        if int(m.group(4)) in TOPOLOGY:
            props = m
    if not threads or not props:
        return None, "no mesh properties"
    fields, position = [], None
    for n, (name, index, components, _register, system, kind) in enumerate(rows):
        if system == "POS":
            fields.append(f"    float4 a{n} : SV_Position;")
            position = n
        elif system != "NONE":
            return None, f"a system value ({system})"
        elif kind not in TYPES or not 1 <= components <= 4:
            return None, f"an output of {kind}"
        else:
            mode = "" if kind == "float" else "nointerpolation "
            fields.append(f"    {mode}{TYPES[kind]}{components} a{n} : {name}{index};")
    if position is None:
        return None, "no position"
    vertices, primitives = max(int(props.group(2)), 1), max(int(props.group(3)), 1)
    topology = TOPOLOGY[int(props.group(4))]
    indices = "uint3" if topology == "triangle" else "uint2"
    x, y, z = threads.groups()
    return (
        "struct V {\n" + "\n".join(fields) + "\n};\n"
        f'[outputtopology("{topology}")]\n[numthreads({x}, {y}, {z})]\n'
        f"void main(uint thread : SV_GroupIndex, out vertices V v[{vertices}], out indices {indices} t[{primitives}]) {{\n"
        "    SetMeshOutputCounts(0, 0);\n"
        # (never taken: the validator wants every component of the position written somewhere)
        f"    if (thread > 0xfffffff0) v[0].a{position} = float4(0, 0, 0, 1);\n}}\n"
    ), ""


def main() -> int:
    if len(sys.argv) != 4:
        print(__doc__)
        return 2
    dump, shaders, out = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
    out.mkdir(parents=True, exist_ok=True)
    dxc = build.find_dxc()
    if dxc is None or not dxc.exists():
        print("no dxc.exe found (set DXC)")
        return 1
    programs = programs_of(dump.read_text(encoding="utf-8", errors="replace"))
    made, left = 0, {}
    with tempfile.TemporaryDirectory() as scratch:
        for name, file in sorted(programs.items()):
            listing = subprocess.run([str(dxc), "-dumpbin", str(shaders / file)], capture_output=True, text=True).stdout
            source, why = source_of(listing)
            if source is None:
                left[why] = left.get(why, 0) + 1
                continue
            path = Path(scratch) / f"{name}.hlsl"
            path.write_text(source, encoding="utf-8")
            code = subprocess.call([str(dxc), "-nologo", "-T", "ms_6_6", "-E", "main", str(path), "-Fo",
                                    str(out / f"{name}.dxil")], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            if code:
                left["dxc refused it"] = left.get("dxc refused it", 0) + 1
            else:
                made += 1
    print(f"{made} of {len(programs)} mesh programs have an empty shader in {out}")
    for why, n in sorted(left.items()):
        print(f"  left out, {why}: {n}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
