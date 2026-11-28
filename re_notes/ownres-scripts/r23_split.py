"""What run 23's log says of copies, the watch, guards and the relay, averaged over the world part
(from the first frame line with 2,000 draws or more), and the buffer copies placed in card memory by
memory region. Read-only.

    python -I r23_split.py <run.log>
"""
import collections
import re
import statistics
import sys

ESC = re.compile(r"\x1b\[[0-9;]*m")
lines = [ESC.sub("", l) for l in open(sys.argv[1], encoding="utf-8", errors="replace")]
start = next(i for i, l in enumerate(lines) if re.search(r"ms/frame \(.*\), ([0-9]{4,}) draws/frame", l) and int(re.search(r", ([0-9]+) draws/frame", l).group(1)) >= 2000)
world = lines[start:]


def avg(pattern, names):
    rows = [m for m in (re.search(pattern, l) for l in world) if m]
    if not rows:
        return f"(no line: {pattern[:40]})"
    return ", ".join(f"{n} {statistics.mean(float(r.group(i + 1)) for r in rows):.2f}" for i, n in enumerate(names)) + f"  [{len(rows)} lines]"


print("frame line:", avg(r"preparing: copies ([\d.]+) ms ([\d.]+) MB, textures ([\d.]+) ms ([\d.]+) MB; ([\d.]+) on the GPU; ([\d.]+) copying back ([\d.]+) MB",
                         ["copies ms", "copies MB", "textures ms", "textures MB", "gpu ms", "back ms", "back MB"]))
print("copystat:", avg(r"copies per frame: ([\d.]+) submissions; (\d+) title copies ([\d.]+) MB; (\d+) refreshes ([\d.]+) MB, (\d+) skipped ([\d.]+) MB; (\d+) runs ([\d.]+) ms;.*?(\d+) page faults; (\d+) watches ([\d.]+) ms, ([\d.]+) MB checked, ([\d.]+) MB unchanged; ([\d.]+) fallbacks; (\d+) guard faults; textures ([\d.]+) MB watched and changed, ([\d.]+) MB hashed, ([\d.]+) MB of them changed",
                       ["submissions", "title copies", "title copies MB", "refreshes", "refreshes MB", "skipped", "skipped MB", "runs", "runs ms", "page faults", "watches", "watches ms", "watched MB", "unchanged MB", "fallbacks", "guard faults", "tex watched MB", "tex hashed MB", "tex changed MB"]))
print("preparing:", avg(r"([\d.]+) ms asking the write watch .*?([\d.]+) putting the title's bytes under flights' writes, ([\d.]+) in the lists' steps \(refreshes ([\d.]+) in ([\d.]+) flushes of (\d+), (\d+) of them known to copy nothing.*?copies and fills ([\d.]+).*?([\d.]+) for copies in the card's memory, ([\d.]+) sending the lists",
                        ["ask watch ms", "under flights ms", "steps ms", "refreshes ms", "flushes", "refreshes", "known nothing", "copies+fills ms", "card copies ms", "sending ms"]))
print("card copies:", avg(r"per frame: ([\d.]+) MB sent up in (\d+) ranges, (\d+) pieces compared on the card, (\d+) of them fetched \(([\d.]+) MB\)",
                          ["MB sent up", "ranges", "pieces compared", "fetched", "fetched MB"]))
print("asking:", avg(r"(\d+) kernel askings over (\d+) MB \(([\d.]+) ms, (\d+) pages of 4 KiB found written.*?(\d+) blocks made read-only, (\d+) opened by ourselves; ([\d.]+) ms waiting for the guards, ([\d.]+) ms changing protections",
                     ["kernel askings", "MB asked", "ms", "pages written", "blocks guarded", "opened by us", "guard wait ms", "protect ms"]))
print("relay:", avg(r"([\d.]+) flights landed in ([\d.]+) landings.*?waited ([\d.]+) ms for the card with nothing to land and ([\d.]+) ms for fetches.*?was ([\d.]+) ms landing in all",
                    ["flights", "landings", "wait card ms", "fetch ms", "landing ms"]))
print("landed:", avg(r"landed per frame: (\d+) pieces, (\d+) with a new byte; of their (\d+) pages of 4 KiB (\d+) with a new byte \(([\d.]+) MB\)",
                     ["pieces", "new", "pages", "pages new", "MB new"]))
print("texture refreshes:", avg(r"texture refreshes per frame, all threads: ([\d.]+) ms.*?([\d.]+) ms asking the write watch and the guards", ["ms", "asking ms"]))
print("front:", avg(r"refreshes in front of a submission's steps per frame: ([\d.]+) ms gathering.*?([\d.]+) telling those that copy nothing, ([\d.]+) refreshing the rest",
                    ["gather ms", "tell nothing ms", "refresh ms"]))
print("cut:", avg(r"per frame: (\d+) refresh ranges cut, ([\d.]+) MB not asked about", ["ranges cut", "MB not asked"]))
print("own put under flights:", avg(r"title bytes put in under flights' shader writes per frame[^:]*: ([\d.]+)", ["x"]))

regions = collections.Counter()
sizes = collections.Counter()
for l in lines:
    m = re.search(r"a buffer's host copy is in the card's memory.*?start\s*=?\s*(0x[0-9a-f]+).*?(?:len|bytes|size)\s*=?\s*(0x[0-9a-f]+|\d+)", l)
    if not m:
        continue
    at = int(m.group(1), 16)
    n = int(m.group(2), 0)
    r = ("below 4 GiB (32-bit graphics heap)" if at < 1 << 32 else
         "tiled heap, processor side" if at < 0x5_0000_0000 else
         "tiled heap, card side" if at < 0x9_0000_0000 else
         "general heaps 0x9.." if at < 0xa_0000_0000 else "0xa.. and above (transient pool)")
    regions[r] += 1
    sizes[r] += n
print("buffer copies placed in card memory, by region (count, MB):")
for r, c in regions.most_common():
    print(f"  {r}: {c}, {sizes[r] / 1048576:.0f} MB")
