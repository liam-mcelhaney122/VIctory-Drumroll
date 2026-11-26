#!/usr/bin/env python3
"""Sum up the read diagnostic's lines of a run (`VICTORY_READ_SITES`, crates/victory-gpu/src/readsites.rs).

    python tools/bench/readsites.py <run folder or run.log> [--exe <victory.exe of the run>] [--wide N]

Per window (one for each time of VICTORY_READ_SITES_AT): what was guarded (the copies a length stood
for, the copies shaders wrote, the other views of the named pages, the title's Map calls and how
many addresses show each range's pages), the frames it had, and for every range the title touched
the pages it read first and wrote first (summed over the frames, and in how many frames there were
any); how many ranges nothing of the title's touched; the window's own closing lines (instructions,
where, faults in full); and the layer's own copies by who asked, summed over the window per caller.
With --exe, addresses in the runtime itself (`victory.exe+0x...`) are named with llvm-symbolizer
against the PDB beside that exe: it must be the very build that wrote the log.

Reads the log only; standard library only.
"""
from __future__ import annotations

import argparse
import collections
import re
import shutil
import subprocess
from pathlib import Path

ANSI = re.compile(r"\x1b\[[0-9;]*m")
FRAME = re.compile(
    r"read sites \(VICTORY_READ_SITES\) in a frame: (\d+) pages read first.*?; (.*); the layer's copies touched (\d+) pages first "
    r"\((\d+) guarded again after them\); (\d+) notes lost; (\d+) guard faults after the window"
)
RANGE = re.compile(r"(0x[0-9a-f]+)\+(0x[0-9a-f]+): (\d+) pages read first by the title, (\d+) written first")
QUIET = re.compile(r"(\d+) of the (\d+) ranges: nothing of the title's")
VIEW = re.compile(r'"(0x[0-9a-f]+)\+(0x[0-9a-f]+) shows (0x[0-9a-f]+)"')
ASKED = re.compile(r"by who asked \(one in (\d+) looked at\): (\d+) pages of (0x[0-9a-f]+) (read|written): (.*)")
OURS = re.compile(r"victory\.exe\+(0x[0-9a-f]+)")
SYMBOLIZER = [r"C:\Program Files\LLVM\bin\llvm-symbolizer.exe"]
OWN = ("victory_gpu::", "<victory_gpu::", "victory_hle::", "<victory_hle::", "victory_loader::", "<victory_loader::", "victory::")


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
    """The function of ours at each offset of `exe`: the outermost of the inlined ones that is the runtime's own."""
    tool = symbolizer()
    if not tool or not offsets:
        return {}
    out = subprocess.run(
        [tool, f"--obj={exe}", "--relative-address", "-f", "-C", "-s", *offsets], capture_output=True, text=True, check=False
    ).stdout
    named = {}
    for offset, block in zip(offsets, out.strip().split("\n\n")):
        functions = [r for r in block.splitlines() if r.strip()][0::2]
        own = [f for f in functions if f.startswith(OWN)]
        if functions and functions[0] != "??":
            named[offset] = re.sub(r" \(\.llvm\.\d+\)", "", (own or functions)[-1])
    return named


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("run", type=Path)
    ap.add_argument("--exe", type=Path)
    ap.add_argument("--wide", type=int, default=600, help="characters of a long line shown (0: all)")
    a = ap.parse_args()
    cut = (lambda t: t if not a.wide or len(t) <= a.wide else t[: a.wide] + " ...")

    windows = []
    before = []  # lines of the window about to begin
    current = None
    for line in lines_of(a.run):
        text = line.split("victory_gpu::readsites: ", 1)[-1]
        if "image mapped" in line and "preferred=0x140000000" in line:
            print(line.split("victory_loader::windows: ", 1)[-1])
        elif "these ranges of title memory get guard pages" in text:
            print(cut(text))
        elif "the named ranges are guarded" in text:
            current = {"at": line[:27], "begin": before + [text], "frames": 0, "ranges": {}, "quiet": None, "layer": [], "lost": 0, "late": 0,
                       "closing": [], "asked": collections.Counter(), "every": 1}
            windows.append(current)
            before = []
        elif (m := FRAME.search(text)) and current is not None:
            current["frames"] += 1
            current["layer"].append(int(m[3]))
            current["lost"] += int(m[5])
            current["late"] += int(m[6])
            if q := QUIET.search(m[2]):
                current["quiet"] = (int(q[1]) if current["quiet"] is None else min(current["quiet"][0], int(q[1])), int(q[2]))
            for r in RANGE.finditer(m[2]):
                entry = current["ranges"].setdefault(f"{r[1]}+{r[2]}", [0, 0, 0, 0])
                read, wrote = int(r[3]), int(r[4])
                entry[0] += read
                entry[1] += wrote
                entry[2] += read > 0
                entry[3] += wrote > 0
        elif (m := ASKED.search(text)) and current is not None:
            current["every"] = int(m[1])
            current["asked"][(m[3], m[4], m[5])] += int(m[2])
        elif "read sites (VICTORY_READ_SITES)" in text and "in a frame" not in text:
            if current is not None and ("over the window" in text or ", where:" in text or "a fault in full" in text):
                current["closing"].append(text)
            else:
                # The lines a window says before it guards: copies, Map calls, views.
                if "shown at other addresses" in text:
                    views = VIEW.findall(text)
                    text = (f"read sites: pages of the named ranges are shown at {len(views)} other runs of addresses "
                            f"({sum(int(v[1], 16) for v in views) / 1e6:.1f} MB), guarded too: " + " ".join(f"{v[0]}+{v[1]}>{v[2]}" for v in views))
                before.append(text)

    offsets = sorted({m[1] for w in windows for line in w["closing"] + [k[2] for k in w["asked"]] for m in OURS.finditer(line)})
    named = names(a.exe, offsets) if a.exe else {}
    name = lambda t: OURS.sub(lambda m: named.get(m[1], m[0]), t)
    for i, w in enumerate(windows):
        layer = w["layer"] or [0]
        print(f"\nwindow {i + 1}, guarded at {w['at']}: {w['frames']} frames; the layer's copies touched {sum(layer) / len(layer):.0f} pages first a frame "
              f"(most {max(layer)}); notes lost {w['lost']}, guard faults after the window {w['late']}")
        for line in w["begin"]:
            print("  " + cut(line.replace("read sites (VICTORY_READ_SITES)", "read sites")))
        touched = {k: v for k, v in w["ranges"].items() if v[0] or v[1]}
        quiet = len(w["ranges"]) - len(touched) if w["quiet"] is None else w["quiet"][0]
        total = len(w["ranges"]) if w["quiet"] is None else w["quiet"][1]
        print(f"  ranges: {total}; nothing of the title's touched {quiet} of them in any frame" + (" (the fewest in a frame)" if w["quiet"] else ""))
        if touched:
            print(f"  {'range the title touched':28} {'read first: pages':>18} {'frames':>7} {'written first: pages':>21} {'frames':>7}")
            for key, (rs, ws, rf, wf) in touched.items():
                print(f"  {key:28} {rs:18} {rf:7} {ws:21} {wf:7}")
        for line in w["closing"]:
            print("  " + cut(name(line.replace("read sites (VICTORY_READ_SITES)", "read sites"))))
        if w["asked"]:
            print(f"  the layer's own copies that touched a page first, pages a frame by who asked (one fault in {w['every']} looked at):")
            for (start, kind, above), pages in w["asked"].most_common(30):
                print(f"    {pages / max(1, w['frames']):9.1f}  {start} {kind:7} {name(above)}")
    if not windows:
        print("no window of the read diagnostic in this log")
        for line in before:
            print("  " + cut(line))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
