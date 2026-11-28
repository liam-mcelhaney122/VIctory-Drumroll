"""The title's memory regions by its own declaration, and what the layer still does in each. Read-only.

    python -I region_map.py <run.log> <image base hex> <fault book>.bin [...]

- Regions: the log's `title memory asked for as protection P, kind K, flags F: N times, M MB, last
  A+S` lines (xmem's `note_protection`; said at the 1st, 2nd, 4th... call of each (P, K, F), so a
  call between two powers of two is not in the log). `K` is the host's kind (the page-size bits
  taken off, MEM_WRITE_WATCH added by xmem), not the title's.
- Names from the kit (`xmem.h:59-89`; `xmemvirtualalloc.md`: protections 127-137).
- Guard faults: the fault books' Site records (what 9: a the instruction, b the 64 KiB block), per
  frame (what 0), split by declared region exactly.
- The layer's account lines (`own buffer account [watch|refresh|guard|land]`), averaged over the
  lines after the world begins, by the account's regions (`ownbuf/account.rs`: heaps-9 is all of
  0x9_0000_0000-0x9_ffff_ffff, pool-a all of 0xa_..., tiled-cpu/-card the tiled heap's sides, res-*
  the reservation).
"""
import collections
import re
import struct
import sys

ESC = re.compile(r"\x1b\[[0-9;]*m")
log, base = sys.argv[1], int(sys.argv[2], 16)
books = sys.argv[3:]

PROTECT = [(0x1, "NOACCESS"), (0x2, "READONLY"), (0x4, "READWRITE"), (0x200, "NOCACHE"), (0x400, "WRITECOMBINE"),
           (0x800, "GRAPHICS_NOACCESS"), (0x1000, "GRAPHICS_READONLY"), (0x2000, "GRAPHICS_READWRITE"),
           (0x20000, "GRAPHICS_COHERENT"), (0x40000, "GRAPHICS_NOCACHE")]


def protect_name(p):
    names = [n for bit, n in PROTECT if p & bit]
    rest = p & ~sum(b for b, _ in PROTECT)
    return "|".join(names) + (f"|{rest:#x}" if rest else "")


def flags_name(f):
    kind = {0x1: "CPU", 0x3: "GRAPHICS", 0x7: "GRAPHICS_32BIT_ADDRESS"}.get(f & 0x7, f"{f & 0x7:#x}")
    out = [kind]
    if f & 0x10:
        out.append("TOOL")
    if f & 0x20:
        out.append("MAPPABLE")
    if f & 0x40:
        out.append("2MB_ALIGN")
    bw = {0x080: "STD_BW_REQ", 0x180: "STD_BW_PREF", 0x280: "GPU_OPTBW_REQ", 0x380: "GPU_OPTBW_PREF"}.get(f & 0x380)
    if bw:
        out.append(bw)
    rest = f & ~0x3f7
    if rest:
        out.append(f"{rest:#x}")
    return "|".join(out)


def kind_name(k):
    out = []
    for bit, n in [(0x1000, "COMMIT"), (0x2000, "RESERVE"), (0x40000, "RESERVE_PLACEHOLDER(host)"), (0x200000, "WRITE_WATCH(host)")]:
        if k & bit:
            out.append(n)
    return "|".join(out)


regions = {}
world = None
lines = []
for raw in open(log, encoding="utf-8", errors="replace"):
    line = ESC.sub("", raw)
    m = re.search(r"title memory asked for as protection (0x[0-9a-f]+), kind (0x[0-9a-f]+), flags (0x[0-9a-f]+): (\d+) times, (\d+) MB, last (0x[0-9a-f]+)\+(0x[0-9a-f]+)", line)
    if m:
        p, k, f = (int(m.group(i), 16) for i in (1, 2, 3))
        at, size = int(m.group(6), 16), int(m.group(7), 16)
        regions[at] = (size, p, k, f)
        continue
    if world is None and "the first frame of 500 draws or more" in line:
        world = True
    if world:
        m = re.search(r"own buffer account \[(watch|refresh|guard|land)\] per frame \([^)]*\): (.*)$", line)
        if m:
            lines.append((m.group(1), m.group(2)))

acc = collections.defaultdict(lambda: [0.0] * 4)
count = collections.Counter()
for kind, body in lines:
    count[kind] += 1
    for key, nums in re.findall(r"([\w.-]+)=([\d./]+)", body):
        region = key.split(".")[0]
        for i, x in enumerate(nums.split("/")[:4]):
            acc[(kind, region)][i] += float(x)
per_region = collections.defaultdict(dict)
for (kind, region), v in acc.items():
    per_region[region][kind] = [x / max(count[kind], 1) for x in v]

REC = struct.Struct("<qQQQII")
frames = 0
faults = collections.Counter()
sites = collections.defaultdict(collections.Counter)
for path in books:
    data = open(path, "rb").read()
    for i in range(0, len(data) - REC.size + 1, REC.size):
        _at, a, b, c, thread, what = REC.unpack_from(data, i)
        if what == 0:
            frames += 1
        elif what == 9:
            addr = b << 16
            owner = next((r for r, (s, *_rest) in regions.items() if r <= addr < r + s), None)
            faults[owner] += 1
            site = f"title+{a - base:#x}" if base <= a < base + 0x0B06_D000 else f"{a:#x}"
            sites[owner][site] += 1
n = max(frames, 1)

print("| base | size | XMemFlags | protection | host kind | guard faults a frame (top instructions) |")
print("|---|---|---|---|---|---|")
for at in sorted(regions):
    size, p, k, f = regions[at]
    top = ", ".join(f"{s} {c / n:.1f}" for s, c in sites[at].most_common(3))
    print(f"| `{at:#x}` | {size / 2**20:.1f} MB | {flags_name(f)} | {protect_name(p)} | {kind_name(k)} | {faults[at] / n:.1f} {('(' + top + ')') if top else ''} |")
if faults[None]:
    top = ", ".join(f"{s} {c / n:.1f}" for s, c in sites[None].most_common(3))
    print(f"| outside the logged regions | | | | | {faults[None] / n:.1f} ({top}) |")
print(f"\n{frames} frames in the books; {sum(faults.values()) / n:.1f} faults a frame in all")
print("\n| account region | watch: askings, MB asked, kernel askings, MB walked | refresh: count, MB asked, KB copied, ms | guard: blocks, MB, faults | land: count, KB |")
print("|---|---|---|---|---|")
for region in sorted(per_region):
    d = per_region[region]
    f = lambda kind, k: "/".join(f"{x:.2f}" for x in d.get(kind, [0.0] * 4)[:k])
    print(f"| {region} | {f('watch', 4)} | {f('refresh', 4)} | {f('guard', 3)} | {f('land', 2)} |")
print(f"\naccount lines averaged: {dict(count)}")
