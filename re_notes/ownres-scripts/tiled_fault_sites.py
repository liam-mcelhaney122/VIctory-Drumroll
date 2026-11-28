"""The title's write faults on the tiled heap's processor side, by instruction, from fault books.
Read-only.

    python -I tiled_fault_sites.py <image base hex> <book>.0.bin [...]

A Fault record (1) names the block; the Site record (9) after it on the same thread names the
instruction (`faultbook.rs`). Blocks are 64 KiB; the processor side is 0x1_0000_0000-0x5_0000_0000.
"""
import collections
import struct
import sys

REC = struct.Struct("<qQQQII")
base = int(sys.argv[1], 16)
sites = collections.Counter()
blocks = collections.defaultdict(set)
frames = 0
faults = 0
for path in sys.argv[2:]:
    data = open(path, "rb").read()
    last_fault = {}
    for i in range(0, len(data) - REC.size + 1, REC.size):
        _at, a, b, c, thread, what = REC.unpack_from(data, i)
        if what == 0:
            frames += 1
        elif what == 1:
            last_fault[thread] = a
        elif what == 9:
            block = b
            if 0x1_0000 <= block < 0x5_0000:
                rip = a
                site = f"title+{rip - base:#x}" if base <= rip < base + 0x0b06_d000 else f"{rip:#x}"
                sites[site] += 1
                blocks[site].add(block)
                faults += 1
n = max(frames, 1)
print(f"{frames} frames, {faults} faults on the tiled heap's processor side ({faults / n:.1f} a frame)")
for site, count in sites.most_common(25):
    print(f"  {site:24s} {count / n:6.2f} a frame  {len(blocks[site]):5d} blocks")
