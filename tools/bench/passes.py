#!/usr/bin/env python3
"""What a replayed frame's passes scale with: the render size, the output size, or neither.

    python tools/bench/passes.py --commands <commands.tsv> --listing <listing.txt>
        [--census <census.tsv>] [--render 1280x720] [--output 1920x1080] [--top 25] [--tsv out.tsv]

`commands.tsv` is what `victory replay --timing detailed --commands-out` writes, best of a run
with `records=direct` (the indirect executions then stand there as direct calls with the numbers
the card computed); `listing.txt` is `--listing` of the same capture (for the viewport each draw
has); `census.tsv` is `--retranslate`'s (`VICTORY_SHADER_CENSUS=1`), for a compute program's
threads a group.

Each command that runs a pipeline is put in a class by the area it covers:

- a dispatch by its groups times the program's threads a group, in two dimensions where the
  program has two (`8x8x1` and 160x90 groups cover 1280x720), else by its number of threads
  against the number of texels;
- a draw by the viewport set before it in its list.

An area is "render" when it is the render size or that size halved one to six times (each
dimension rounded up, and up to one group more: sizes are rounded up to whole groups), "output"
the same of the output size, and "neither" otherwise (shadow maps, cube faces, lists, buffers).
Printed: the time of each class by kind of command, and the costliest of each class. The times
are the replay's shares of a list (a command's time runs from the end of the one before it).

Standard library only.
"""
from __future__ import annotations

import argparse
import collections
import csv
import re
import sys

LIST = re.compile(r"^list (\d+) of submission (\d+)")
COMMAND = re.compile(r"^(\d+) (\w+)")
VIEWPORT = re.compile(r"Viewports \{ all: \[\[([-\d.e]+), ([-\d.e]+), ([-\d.e]+), ([-\d.e]+)")
GROUPS = re.compile(r"(?:Dispatch|DispatchMesh) \{ groups: \[(\d+), (\d+), (\d+)\] \}")
HASH = re.compile(r"\[(compute|mesh|vertex) ([0-9a-f]{16})")


def size(text: str) -> tuple[int, int]:
    w, _, h = text.partition("x")
    return int(w), int(h)


def family(w: int, h: int, levels: int = 7) -> list[tuple[int, int]]:
    """A size and its halvings, each dimension rounded up."""
    out = []
    for _ in range(levels):
        out.append((w, h))
        w, h = max(1, (w + 1) // 2), max(1, (h + 1) // 2)
    return out


def level_of(area: tuple[float, float], sizes: list[tuple[int, int]], slack: tuple[int, int]) -> int | None:
    """Which halving of a size an area is: it covers it, with less than `slack` more."""
    for level, (w, h) in enumerate(sizes):
        if w <= area[0] < w + slack[0] and h <= area[1] < h + slack[1]:
            return level
    return None


def count_level(count: int, sizes: list[tuple[int, int]], slack: int) -> int | None:
    """Which halving's number of texels a number of threads is: it covers it, with less than
    `slack` more."""
    for level, (w, h) in enumerate(sizes):
        if w * h <= count < w * h + slack and w * h >= 4096:
            return level
    return None


def classify(kind: str, what: str, threads: tuple[int, int, int] | None, viewport: tuple[float, float] | None,
             render: list[tuple[int, int]], output: list[tuple[int, int]]) -> str:
    """The class of one command: `render/<n>`, `output/<n>` (n: times halved), `neither`,
    `nothing` (no group, no instance) or `unknown` (an indirect execution, a program not in
    the census)."""
    m = GROUPS.search(what)
    if m and what.startswith("Dispatch {"):
        gx, gy, gz = (int(g) for g in m.groups())
        if 0 in (gx, gy, gz):
            return "nothing"
        if threads is None:
            return "unknown"
        tx, ty, tz = threads
        if ty > 1 or gy > 1:
            area = (gx * tx, gy * ty)
            for name, sizes in (("render", render), ("output", output)):
                level = level_of(area, sizes, (tx, ty))
                if level is not None:
                    return f"{name}/{level}"
            return "neither"
        count = gx * tx * gy * ty * gz * tz
        for name, sizes in (("render", render), ("output", output)):
            level = count_level(count, sizes, tx * ty * tz)
            if level is not None:
                return f"{name}/{level}"
        return "neither"
    if what.startswith("Indirect"):
        return "unknown"
    if what.startswith(("Draw", "DispatchMesh")):
        if m and 0 in (int(g) for g in m.groups()):
            return "nothing"
        if re.search(r"instances: 0\b|vertices: 0\b|indices: 0\b", what):
            return "nothing"
        if viewport is None:
            return "unknown"
        for name, sizes in (("render", render), ("output", output)):
            level = level_of(viewport, sizes, (1, 1))
            if level is not None:
                return f"{name}/{level}"
        return "neither"
    return "other"


def viewports(listing) -> dict[tuple[int, int], tuple[float, float]]:
    """For each command of a listing: the viewport set before it in its list."""
    out, place, current = {}, None, None
    for line in listing:
        m = LIST.match(line)
        if m:
            place, current = int(m.group(1)), None
            continue
        m = COMMAND.match(line)
        if not m or place is None:
            continue
        v = VIEWPORT.search(line)
        if v:
            current = (float(v.group(3)), float(v.group(4)))
        elif current is not None:
            out[(place, int(m.group(1)))] = current
    return out


def census_threads(rows) -> dict[str, tuple[int, int, int]]:
    out = {}
    for r in rows:
        t = (r.get("threads") or "").split("x")
        if len(t) == 3 and all(p.isdigit() for p in t):
            out[r["hash"]] = (int(t[0]), int(t[1]), int(t[2]))
    return out


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--commands", required=True)
    p.add_argument("--listing", required=True)
    p.add_argument("--census")
    p.add_argument("--render", default="1280x720")
    p.add_argument("--output", default="1920x1080")
    p.add_argument("--top", type=int, default=25)
    p.add_argument("--tsv")
    a = p.parse_args()
    render, output = family(*size(a.render)), family(*size(a.output))
    with open(a.listing, encoding="utf-8", errors="replace") as f:
        ports = viewports(f)
    threads = {}
    if a.census:
        with open(a.census, encoding="utf-8") as f:
            threads = census_threads(csv.DictReader(f, delimiter="\t"))
    by_class = collections.defaultdict(lambda: collections.defaultdict(lambda: [0.0, 0]))
    rows = []
    with open(a.commands, encoding="utf-8") as f:
        for r in csv.DictReader(f, delimiter="\t", quoting=csv.QUOTE_NONE):
            if r["pipeline"] in ("", "0"):
                continue
            h = HASH.search(r["name"])
            klass = classify(r["kind"], r["what"], threads.get(h.group(2)) if h else None,
                             ports.get((int(r["list"]), int(r["command"]))), render, output)
            ms = float(r["ms"])
            e = by_class[klass][r["kind"]]
            e[0] += ms
            e[1] += 1
            rows.append((ms, klass, r))
    total = sum(e[0] for kinds in by_class.values() for e in kinds.values())
    print(f"{len(rows)} commands that run a pipeline, {total:.2f} ms; render {a.render}, output {a.output}")
    merged = collections.defaultdict(lambda: [0.0, 0])
    for klass, kinds in by_class.items():
        for e in kinds.values():
            merged[klass.split("/")[0]][0] += e[0]
            merged[klass.split("/")[0]][1] += e[1]
    for name, (ms, n) in sorted(merged.items(), key=lambda kv: -kv[1][0]):
        print(f"  {name:8} {ms:7.2f} ms in {n:5} commands ({100 * ms / max(total, 1e-9):.0f} %)")
    print("\nby class and kind of command, ms (commands):")
    for klass, kinds in sorted(by_class.items(), key=lambda kv: -sum(e[0] for e in kv[1].values())):
        ms, n = sum(e[0] for e in kinds.values()), sum(e[1] for e in kinds.values())
        parts = ", ".join(f"{k} {e[0]:.2f} ({e[1]})" for k, e in sorted(kinds.items(), key=lambda kv: -kv[1][0]))
        print(f"  {klass:10} {ms:7.2f} {n:6}  {parts}")
    rows.sort(key=lambda r: -r[0])
    for name in sorted(merged, key=lambda k: -merged[k][0]):
        print(f"\ncostliest of {name}:")
        for ms, klass, r in [x for x in rows if x[1].split("/")[0] == name][:a.top]:
            print(f"  {ms:7.3f}  {klass:9} list {r['list']:>3} cmd {r['command']:>4}  {r['name'][:60]:60}  {r['what'][:70]}")
    if a.tsv:
        with open(a.tsv, "w", encoding="utf-8", newline="") as f:
            f.write("ms\tclass\tlist\tcommand\tkind\tname\twhat\n")
            for ms, klass, r in rows:
                f.write(f"{ms:.5f}\t{klass}\t{r['list']}\t{r['command']}\t{r['kind']}\t{r['name']}\t{r['what']}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
