#!/usr/bin/env python3
"""Read the rows of a buffer map (VICTORY_BUFFER_MAP_OUT=<file>, crates/victory-gpu/src/bufmap.rs).

    python tools/bench/bufmap.py <file>.<n>.tsv [--buffer 0x...] [--runs] [--block 0x... --block ...]

The runtime writes one line per 64 KiB block and frame in which anything happened to the block
(bytes marked to go up by reason, bytes sent by what the card was known to hold, declared,
compared, fetched, landed, copied by the layer, pages touched by code, write faults). This prints,
per buffer: megabytes a frame in each column; with --runs the runs of neighbouring blocks that did
the same kind of thing over the window (processor only, shaders only, both, neither) with their
megabytes a frame; with --block the frames of one block, a line each, to see what follows what.
"""
from __future__ import annotations

import argparse
import collections
import sys

BLOCK = 64 << 10


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("rows")
    ap.add_argument("--buffer", type=lambda v: int(v, 16), help="only this buffer (its start)")
    ap.add_argument("--runs", action="store_true", help="runs of blocks by who wrote them")
    ap.add_argument("--block", type=lambda v: int(v, 16), action="append", default=[], help="offset of a block to list frame by frame")
    a = ap.parse_args()

    with open(a.rows, encoding="utf-8") as fh:
        head = fh.readline().rstrip("\n").split("\t")
        columns = head[3:]
        frames = set()
        # buffer -> block -> column sums; buffer -> block -> frame -> row
        sums = collections.defaultdict(lambda: collections.defaultdict(lambda: [0] * len(columns)))
        per_frame = collections.defaultdict(dict)
        for line in fh:
            parts = line.rstrip("\n").split("\t")
            if len(parts) != len(head):
                continue
            frame, buffer, block = int(parts[0]), int(parts[1], 16), int(parts[2], 16)
            frames.add(frame)
            if a.buffer is not None and buffer != a.buffer:
                continue
            values = [int(v) for v in parts[3:]]
            row = sums[buffer][block]
            for i, v in enumerate(values):
                row[i] += v
            if block in a.block:
                per_frame[(buffer, block)][frame] = values
    n = max(len(frames), 1)
    col = {name: i for i, name in enumerate(columns)}
    real, same, echo, unknown = (col[f"sent: {k}"] for k in ("real", "same as last sent", "echo of a fetch", "not known"))
    new, held = col["fetched: new pages"], col["fetched: same pages"]

    def mb(v: int) -> str:
        return f"{v / 1e6 / n:.2f}"

    print(f"{len(frames)} frames ({min(frames, default=0)}..{max(frames, default=0)})")
    for buffer, blocks in sorted(sums.items()):
        total = [sum(b[i] for b in blocks.values()) for i in range(len(columns))]
        print(f"\n{buffer:#x}: {len(blocks)} blocks with anything; MB a frame (pages and faults: a frame):")
        for i, name in enumerate(columns):
            if total[i]:
                unit = f"{total[i] / n:.1f}" if "pages" in name and "fetched" not in name or "faults" in name else mb(total[i])
                print(f"  {name:32s} {unit}")
        if a.runs:
            def kind(row):
                cpu, shader = row[real] > 0, row[new] > 0
                return "both" if cpu and shader else "processor" if cpu else "shaders" if shader else "neither"

            runs = []
            for block in sorted(blocks):
                k = kind(blocks[block])
                if runs and runs[-1][0] == k and runs[-1][2] == block:
                    runs[-1][2] = block + BLOCK
                    runs[-1][3] = [x + y for x, y in zip(runs[-1][3], blocks[block])]
                else:
                    runs.append([k, block, block + BLOCK, list(blocks[block])])
            print("  runs of blocks (who wrote in the window): from..to, MB a frame sent real / same / echo / not known, fetched new / same, landed, copied by the layer")
            for k, lo, hi, row in runs:
                print(
                    f"    {k:9s} +{lo:#x}..{hi:#x} ({(hi - lo) // BLOCK:4d} blocks)  sent {mb(row[real])} / {mb(row[same])} / {mb(row[echo])} / {mb(row[unknown])}"
                    f"  fetched {mb(row[new])} / {mb(row[held])}  landed {mb(row[col['landed']])}  copied {mb(row[col['layer copied']])}"
                )
    for (buffer, block), rows in sorted(per_frame.items()):
        print(f"\n{buffer:#x} block +{block:#x}, frame by frame (columns that are ever set):")
        used = [i for i in range(len(columns)) if any(r[i] for r in rows.values())]
        print("  frame  " + "  ".join(columns[i] for i in used))
        for frame in sorted(frames):
            r = rows.get(frame)
            print(f"  {frame:5d}  " + ("  ".join(str(r[i]) for i in used) if r else "-"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
