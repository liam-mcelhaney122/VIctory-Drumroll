#!/usr/bin/env python3
"""Sum up the read diagnostic's lines of a run (`VICTORY_READ_SITES`, crates/victory-gpu/src/readsites.rs).

    python tools/bench/readsites.py <run folder or run.log> [--exe <victory.exe of the run>]

Per window (one for each time of VICTORY_READ_SITES_AT): the frames it had, and for every named range
the pages the title read first and wrote first (summed over the frames, the most in a frame, and in
how many frames there were any); what the layer's own copies touched; then the window's own closing
lines as the runtime wrote them (instructions, where, faults in full, the layer's copies by who
asked). With --exe, addresses in the runtime itself (`victory.exe+0x...`) are named with
llvm-symbolizer against the PDB beside that exe: it must be the very build that wrote the log.

Reads the log only; standard library only.
"""
from __future__ import annotations

import argparse
import re
import shutil
import subprocess
from pathlib import Path

ANSI = re.compile(r"\x1b\[[0-9;]*m")
FRAME = re.compile(r"read sites \(VICTORY_READ_SITES\) in a frame: (\d+) pages read first.*?; (.*); the layer's copies touched (\d+) pages first \((\d+) guarded again")
RANGE = re.compile(r"(0x[0-9a-f]+)\+(0x[0-9a-f]+): (\d+) pages read first by the title, (\d+) written first")
OURS = re.compile(r"victory\.exe\+(0x[0-9a-f]+)")
SYMBOLIZER = [r"C:\Program Files\LLVM\bin\llvm-symbolizer.exe"]


def lines_of(path: Path):
    log = path / "run.log" if path.is_dir() else path
    with open(log, encoding="utf-8", errors="replace") as fh:
        for line in fh:
            if "read sites" in line or "image mapped" in line:
                yield ANSI.sub("", line.rstrip("\n"))


def symbolizer() -> str | None:
    found = shutil.which("llvm-symbolizer")
    return found or next((s for s in SYMBOLIZER if Path(s).is_file()), None)


def names(exe: Path, offsets: list[str]) -> dict[str, str]:
    """The function at each offset of `exe` (the innermost inlined one first, then the function it is in)."""
    tool = symbolizer()
    if not tool or not offsets:
        return {}
    out = subprocess.run(
        [tool, f"--obj={exe}", "--relative-address", "-f", "-C", "-s", *offsets], capture_output=True, text=True, check=False
    ).stdout
    named = {}
    for offset, block in zip(offsets, out.strip().split("\n\n")):
        rows = [r for r in block.splitlines() if r.strip()]
        # Pairs of (function, file:line), innermost first.
        functions = rows[0::2]
        if functions and functions[0] != "??":
            inner, outer = functions[0], functions[-1]
            named[offset] = inner if inner == outer else f"{inner} in {outer}"
    return named


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("run", type=Path)
    ap.add_argument("--exe", type=Path)
    a = ap.parse_args()

    windows = []  # each: {"frames": n, "ranges": {name: [read sum, write sum, read max, write max, frames read, frames written]}, "layer": [..], "closing": [..]}
    current = None
    for line in lines_of(a.run):
        text = line.split("victory_gpu::readsites: ", 1)[-1]
        if "image mapped" in line and "preferred=0x140000000" in line:
            print(line.split("victory_loader::windows: ", 1)[-1])
        elif "the named ranges are guarded" in text or "the host copies of the named lengths now" in text or "these ranges of title memory get guard pages" in text:
            if "the named ranges are guarded" in text:
                current = {"frames": 0, "ranges": {}, "layer": [], "closing": [], "at": line[:27]}
                windows.append(current)
            print(text)
        elif (m := FRAME.search(text)) and current is not None:
            current["frames"] += 1
            current["layer"].append(int(m[3]))
            for r in RANGE.finditer(m[2]):
                entry = current["ranges"].setdefault(f"{r[1]}+{r[2]}", [0, 0, 0, 0, 0, 0])
                read, wrote = int(r[3]), int(r[4])
                entry[0] += read
                entry[1] += wrote
                entry[2] = max(entry[2], read)
                entry[3] = max(entry[3], wrote)
                entry[4] += read > 0
                entry[5] += wrote > 0
        elif "read sites (VICTORY_READ_SITES)" in text and "in a frame" not in text and current is not None:
            current["closing"].append(text)

    offsets = sorted({m[1] for w in windows for line in w["closing"] for m in OURS.finditer(line)})
    named = names(a.exe, offsets) if a.exe else {}
    for i, w in enumerate(windows):
        layer = w["layer"] or [0]
        print(f"\nwindow {i + 1}, guarded at {w['at']}: {w['frames']} frames; the layer's copies touched {sum(layer) / len(layer):.0f} pages first a frame (most {max(layer)})")
        print(f"  {'range':28} {'read first: sum':>16} {'most':>6} {'frames':>7} {'written first: sum':>19} {'most':>6} {'frames':>7}")
        for name, (rs, ws, rm, wm, rf, wf) in w["ranges"].items():
            print(f"  {name:28} {rs:16} {rm:6} {rf:7} {ws:19} {wm:6} {wf:7}")
        for line in w["closing"]:
            print("  " + OURS.sub(lambda m: f"victory.exe+{m[1]} [{named[m[1]]}]" if m[1] in named else m[0], line))
    if not windows:
        print("no window of the read diagnostic in this log")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
