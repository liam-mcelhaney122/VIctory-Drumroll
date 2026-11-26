#!/usr/bin/env python3
"""Read the rows of a buffer map (VICTORY_BUFFER_MAP_OUT=<file>, crates/victory-gpu/src/bufmap.rs).

    python tools/bench/bufmap.py <file>.<n>.tsv [--buffer 0x...] [--runs] [--block 0x... --block ...]

The runtime writes one line per 64 KiB block and frame in which anything happened to the block
(bytes marked to go up by reason, bytes sent by what the card was known to hold, declared,
compared, fetched, landed, copied by the layer, pages touched by code, write faults). This prints,
per buffer: megabytes a frame in each column; with --runs the runs of neighbouring blocks that did
the same kind of thing over the window (processor only, shaders only, both, neither) with their
megabytes a frame; with --block the frames of one block, a line each, to see what follows what.

    python tools/bench/bufmap.py <file>.<n>.blocks.tsv --blocks [--buffer 0x...] [--frames 60]

reads the window's sums per block instead: runs of neighbouring blocks that were written by the
same side and read by draws in the same ways, and the sums of each kind of run.
"""
from __future__ import annotations

import argparse
import collections
import sys

BLOCK = 64 << 10


def block_runs(path: str, only: int | None, frames: int) -> int:
    """The window's sums per block (`<file>.<n>.blocks.tsv`): runs of neighbouring blocks alike."""
    with open(path, encoding="utf-8") as fh:
        head = fh.readline().rstrip("\n").split("\t")
        col = {name: i for i, name in enumerate(head)}
        rows = [line.rstrip("\n").split("\t") for line in fh]
    kinds = [name for name in head if name.startswith("frames read: ")]
    sent = [col[f"sent: {k}"] for k in ("real", "same as last sent", "echo of a fetch", "not known")]
    fetched = [col["fetched: new pages"], col["fetched: same pages"]]

    def signature(r):
        cpu, shader, both = int(r[col["pages processor only"]]), int(r[col["pages shaders only"]]), int(r[col["pages both"]])
        who = "both, one page" if both else "both, apart" if cpu and shader else "processor" if cpu else "shaders" if shader else "neither"
        read = tuple(k[len("frames read: "):] for k in kinds if int(r[col[k]]) > 0)
        return who, read

    by_buffer: dict[int, list] = {}
    for r in rows:
        buffer = int(r[0], 16)
        if only is None or buffer == only:
            by_buffer.setdefault(buffer, []).append(r)
    for buffer, of in sorted(by_buffer.items()):
        runs = []
        for r in sorted(of, key=lambda r: int(r[1], 16)):
            at, sig = int(r[1], 16), signature(r)
            v = [int(r[i]) for i in sent + fetched] + [int(r[col["frames processor"]]), int(r[col["frames shaders"]]), int(r[col["write faults"]])]
            if runs and runs[-1][0] == sig and runs[-1][2] == at:
                last = runs[-1]
                last[2] = at + BLOCK
                last[3] = [x + y for x, y in zip(last[3][:6], v[:6])] + [max(last[3][6], v[6]), max(last[3][7], v[7]), last[3][8] + v[8]]
            else:
                runs.append([sig, at, at + BLOCK, v])
        print(
            f"\n{buffer:#x}: {len(of)} blocks with anything, {len(runs)} runs; per run: blocks, who wrote, MB a frame up (real/same/echo/not known),"
            f" fetched (new/same), most frames a page was written by the processor / by shaders (of {frames}), write faults a frame, how draws read it"
        )
        totals: dict[tuple, list] = {}
        for sig, lo, hi, v in runs:
            t = totals.setdefault(sig, [0, 0.0, 0.0])
            t[0] += (hi - lo) // BLOCK
            t[1] += sum(v[:4]) / 1e6 / frames
            t[2] += sum(v[4:6]) / 1e6 / frames
            print(
                f"  +{lo:#9x}..{hi:#9x} {(hi - lo) // BLOCK:5d}  {sig[0]:14s} up {v[0] / 1e6 / frames:.2f}/{v[1] / 1e6 / frames:.2f}/{v[2] / 1e6 / frames:.2f}/{v[3] / 1e6 / frames:.2f}"
                f"  fetched {v[4] / 1e6 / frames:.2f}/{v[5] / 1e6 / frames:.2f}  frames {v[6]}/{v[7]}  faults {v[8] / frames:.1f}  read: {', '.join(sig[1]) or '-'}"
            )
        print("  by kind of run: blocks, MB a frame up, MB a frame fetched")
        for sig, t in sorted(totals.items(), key=lambda kv: -kv[1][0]):
            print(f"    {t[0]:5d} blocks  up {t[1]:6.2f}  fetched {t[2]:6.2f}  {sig[0]:14s} read: {', '.join(sig[1]) or '-'}")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("rows")
    ap.add_argument("--blocks", action="store_true", help="the file is <file>.<n>.blocks.tsv: runs of blocks alike, with how draws read them")
    ap.add_argument("--frames", type=int, default=60, help="frames of the window (for --blocks)")
    ap.add_argument("--buffer", type=lambda v: int(v, 16), help="only this buffer (its start)")
    ap.add_argument("--runs", action="store_true", help="runs of blocks by who wrote them")
    ap.add_argument("--block", type=lambda v: int(v, 16), action="append", default=[], help="offset of a block to list frame by frame")
    a = ap.parse_args()
    if a.blocks:
        return block_runs(a.rows, a.buffer, a.frames)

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
