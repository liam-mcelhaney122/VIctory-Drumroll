"""The redirect's sampler, added up: where the processor's threads were while a register of theirs
pointed into B's mapping (VICTORY_OWN_BUFFER_SAMPLE), the title's places by routine.

    python sampler.py <redirect-sites.tsv> <index.tsv of the decompiled C> [frames]

`redirect-sites.tsv` lies beside the run's captured frames; `index.tsv` gives each routine's image
offset and size (read-only; only offsets and sizes are read). With the run's frame count the
table is in ms a frame, else in ms a second. One look stands for the period's time of its thread:
derived, not exact (see `ownbuf/redirect.rs`).
"""
import bisect
import sys

sites, index = sys.argv[1], sys.argv[2]
frames = float(sys.argv[3]) if len(sys.argv) > 3 else None
head, rows = {}, []
for line in open(sites, encoding="utf-8"):
    cells = line.rstrip("\n").split("\t")
    if line.startswith("#"):
        head[cells[0][2:]] = cells[1:]
    elif len(cells) == 5:
        rows.append((cells[0], int(cells[1], 16), cells[2], cells[3], int(cells[4])))
seconds, ms = float(head["seconds"][0]), float(head["ms a look"][0])
starts, sizes = [], []
for line in open(index, encoding="utf-8"):
    cells = line.split("\t")
    if cells[0].startswith("+0x"):
        starts.append(int(cells[0][1:], 16))
        sizes.append(int(cells[1]))


def routine(offset):
    i = bisect.bisect_right(starts, offset) - 1
    if i >= 0 and offset < starts[i] + sizes[i]:
        return f"title+{starts[i]:#x}"
    return f"title+{offset & ~0xff:#x}.. (no routine in the index)"


per = (lambda looks: looks * ms / frames) if frames else (lambda looks: looks * ms / seconds)
unit = "ms a frame" if frames else "ms a second"
by = {}
for kind, at, name, part, n in rows:
    key = (routine(at) if kind == "title" else (name.split(" < ")[0] or f"{at:#x} (seen once)"), kind)
    cell = by.setdefault(key, {"pool": 0, "P4": 0, "P5": 0, "places": 0})
    cell[part] += n
    cell["places"] += 1
looks = [int(v) for v in head["looks"]]
print(f"{seconds:.0f} s sampled, one look = {ms} ms of its thread; {looks[0]} looks, {looks[1]} in the title's code, {looks[2]} in the runtime's;")
print(f"with a register in B's mapping: {looks[3]} in the title's code ({per(looks[3]):.2f} {unit}), {looks[4]} in the runtime's ({per(looks[4]):.2f} {unit})")
print(f"{'routine':70} {'whose':6} {unit:>12} {'pool':>8} {'P4':>8} {'P5':>8} places")
for (name, kind), c in sorted(by.items(), key=lambda kv: -(kv[1]["pool"] + kv[1]["P4"] + kv[1]["P5"]))[:60]:
    total = c["pool"] + c["P4"] + c["P5"]
    print(f"{name[:70]:70} {kind:6} {per(total):12.3f} {per(c['pool']):8.3f} {per(c['P4']):8.3f} {per(c['P5']):8.3f} {c['places']}")
