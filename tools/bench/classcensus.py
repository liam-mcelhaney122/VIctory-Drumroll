"""The census of title buffer objects by way of making (`VICTORY_PORT_CLASSES_FILE`), as tables.

    python classcensus.py <file.tsv> [--top N]

The file is what `victory_gpu::port_classes` writes at the end of each copy-changes window
(`VICTORY_COPY_CHANGES` with `VICTORY_PORT_CLASSES=look` or `1`): one row per way the title made
buffers (the call the creation returned to, the call above it, the usage word, the memory flags,
what the creation was handed), with the buffers made and alive, the class, what the layer did
for them in the windows (refreshes, askings, bytes found written and differing) and the nets.
Printed: the sums by class and by what decided it, per frame of the windows; the ways the layer
spends most on; and what lay in no buffer object the title told of.
"""
import collections
import csv
import sys

WHY = ["nothing decides it", "a row of the table", "loaded resource, no unordered access", "bytes copied in, no unordered access", "unordered access, no row", "no unordered access, made empty"]
INIT = {0: "empty", 1: "bytes copied in", 2: "memory brought", 3: "bytes into memory brought"}


def main():
    args = sys.argv[1:]
    top = 30
    if "--top" in args:
        i = args.index("--top")
        top = int(args[i + 1])
        del args[i : i + 2]
    rows, tail = [], {}
    with open(args[0], encoding="utf-8") as fh:
        lines = fh.read().splitlines()
    header = lines[0].split("\t")
    for line in lines[1:]:
        if line.startswith("#"):
            parts = line[1:].strip().split("\t")
            tail = {parts[i]: int(parts[i + 1]) for i in range(0, len(parts) - 1, 2)}
            continue
        if line:
            rows.append(dict(zip(header, line.split("\t"))))
    frames = max(tail.get("frames", 1), 1)
    num = lambda r, k: int(r[k], 0) if r[k].startswith("0x") else int(r[k])
    mb = lambda b: b / 1048576.0

    def sums(key):
        out = collections.defaultdict(lambda: collections.Counter())
        for r in rows:
            s = out[key(r)]
            s["ways"] += 1
            for k in ("made", "alive", "alive_bytes", "bytes", "locked_by_title", "refreshed_buffers", "differing_buffers", "refreshes", "known", "sealed", "classed", "shader_copies", "ns", "asked_bytes", "written", "differed", "first", "up", "fetched", "faults", "net_locked", "net_changed", "net_written"):
                s[k] += num(r, k)
        return out

    def line(name, s):
        return (
            f"{name:58s} {s['ways']:5d} {s['made']:8d} {s['alive']:7d} {mb(s['alive_bytes']):8.1f} | {s['refreshes'] / frames:8.1f} {s['known'] / frames:7.1f} {s['sealed'] / frames:7.1f} "
            f"{s['classed'] / frames:7.1f} {s['ns'] / 1e6 / frames:6.2f} {mb(s['asked_bytes']) / frames:8.1f} {s['written'] / 1024 / frames:8.1f} {s['differed'] / 1024 / frames:8.1f} | "
            f"{s['refreshed_buffers']:7d} {s['differing_buffers']:6d} {s['locked_by_title']:6d} {s['faults']:6d} {s['net_written']:6d}"
        )

    head = (
        f"{'':58s} {'ways':>5s} {'made':>8s} {'alive':>7s} {'MB':>8s} | {'refr/f':>8s} {'known':>7s} {'sealed':>7s} {'class':>7s} {'ms/f':>6s} {'MBask/f':>8s} {'KBwr/f':>8s} {'KBdif/f':>8s} | "
        f"{'refr.b':>7s} {'diff.b':>6s} {'locked':>6s} {'faults':>6s} {'told':>6s}"
    )
    print(f"{args[0]}: {len(rows)} ways of making, {frames} frames of windows{', the classes ' + ('acting' if tail['acting'] else 'looking') if 'acting' in tail else ''}")
    print("\nby class and what decides it:")
    print(head)
    by = sums(lambda r: (r["class"], WHY[int(r["why"]) % len(WHY)]))
    for (cls, why), s in sorted(by.items(), key=lambda kv: -kv[1]["ns"]):
        print(line(f"{cls}: {why}", s))
    total = collections.Counter()
    for s in by.values():
        total.update(s)
    print(line("all buffer objects the title told of", total))
    o = tail
    print(
        f"\nin no buffer object the title told of, per frame: {o.get('outside_window', 0) / frames:.1f} refreshes of windows, {o.get('outside_buffer', 0) / frames:.1f} of the layer's buffers; "
        f"{mb(o.get('asked_window', 0)) / frames:.1f} and {mb(o.get('asked_buffer', 0)) / frames:.1f} MB of them in askings; {o.get('past', 0) / frames:.1f} refreshes reached past their buffer"
    )
    print("\nby the usage word:")
    print(head)
    for usage, s in sorted(sums(lambda r: r["usage"]).items(), key=lambda kv: -kv[1]["ns"]):
        print(line(f"usage {usage}", s))
    print("\nby the call the creation returned to (the factory):")
    print(head)
    for path, s in sorted(sums(lambda r: r["path"]).items(), key=lambda kv: -kv[1]["ns"]):
        print(line(f"title+{path}" if path != "0x0" else "not seen", s))
    print(f"\nthe {top} ways the layer spends most on (refresh time, then askings):")
    print(head)
    ranked = sorted(rows, key=lambda r: -(num(r, "ns") + num(r, "asked_bytes") // 64))
    for r in ranked[:top]:
        s = collections.Counter({k: num(r, k) for k in r if k not in ("path", "place", "usage", "flags", "init", "table", "class", "why")})
        s["ways"] = 1
        name = f"{r['path']}<{r['place']} u{r['usage']} f{r['flags']} {INIT.get(int(r['init']), 'init?')[:10]} {r['class'][:8]}"
        print(line(name, s))


if __name__ == "__main__":
    main()
