"""The census of the refreshes that are looked at, by where the refreshed memory comes from.

    python refreshcensus.py <copy-changes file prefix> <window> [--frames N] [--top N] [--by place|way|class]

Reads `<prefix>.<window>.tsv` (`crates/victory-gpu/src/copychanges.rs`, every copy's row with the
refreshes' census columns: looked, found, firsts, looked_ns, bars, class, buffer_start, buffer_len,
way) and `<prefix>.<window>.big.tsv` (big copies by the MiB their refreshes begin in).

A "looked-at" refresh is one `Shadow::update` did (the watch asked or the memory compared), not one
answered with nothing asked (`known`) or by a seal. Groups: the title's buffer object at the copy's
start, by its way of making (or by place, or by class); copies with no buffer object at their start
are "window" (memory outside the layer's buffers) or "layer buffer". Times are the refreshes' own,
summed over threads, with the record on (slower than without it).

Standard library only.
"""
import collections
import sys

BARS = [
    "sealed",
    "could be",
    "in place",
    "not watched",
    "guarded",
    "watch unknown",
    "changes only",
    "window, left",
    "shader writes",
    "too big",
]


def read(path):
    with open(path, encoding="utf-8") as fh:
        lines = fh.read().splitlines()
    head = lines[0].split("\t")
    return [dict(zip(head, line.split("\t"))) for line in lines[1:] if line and not line.startswith("#")]


def num(v):
    return int(v, 0) if v.startswith("0x") else int(v)


def main():
    args = sys.argv[1:]
    opts = {"--frames": "40", "--top": "25", "--by": "way"}
    for k in list(opts):
        if k in args:
            i = args.index(k)
            opts[k] = args[i + 1]
            del args[i : i + 2]
    prefix, window = args[0], args[1]
    frames = float(opts["--frames"])
    top = int(opts["--top"])
    rows = read(f"{prefix}.{window}.tsv")

    def group(r):
        kind = num(r["kind"])
        if num(r["len"]) >= 128 << 20:
            return f"big copy {r['start']}+{r['len']} ({r['what']})"
        way = r.get("way", "")
        if not way:
            return "window (no buffer object at its start)" if kind & 1 else "layer's buffer (no buffer object at its start)"
        whole = num(r["buffer_start"]) == num(r["start"]) and num(r["buffer_len"]) >= num(r["len"])
        tag = "" if whole else " [copy != buffer]"
        if opts["--by"] == "class":
            return r["class"] + tag
        if opts["--by"] == "place":
            # "title+0x.. < title+0x.., usage .." -> the place (the second call)
            parts = way.split(",")[0].split(" < ")
            return f"{r['class']}: {parts[-1]}{tag}"
        return f"{r['class']}: {way}{tag}"

    g = collections.defaultdict(collections.Counter)
    bars = collections.defaultdict(lambda: [0] * len(BARS))
    for r in rows:
        k = group(r)
        s = g[k]
        s["copies"] += 1
        s["bytes"] += num(r["len"])
        for c in ("refreshes", "known", "sealed", "looked", "found", "firsts", "looked_ns", "ns", "written", "differed", "first", "comparing_ns", "frames", "written_frames"):
            s[c] += num(r[c])
        s["found_copies"] += 1 if num(r["found"]) else 0
        b = [int(x) for x in r["bars"].split(",")]
        bars[k] = [a + c for a, c in zip(bars[k], b)]
    total = collections.Counter()
    for s in g.values():
        total.update(s)
    print(f"window {window}, {frames:.0f} frames; per frame: refreshes {total['refreshes'] / frames:.0f} ({total['known'] / frames:.0f} known, {total['sealed'] / frames:.0f} sealed), "
          f"looked at {total['looked'] / frames:.0f} in {total['looked_ns'] / 1e6 / frames:.2f} ms (record's compare {total['comparing_ns'] / 1e6 / frames:.2f}), "
          f"found {total['found'] / frames:.0f}, first takings {total['firsts'] / frames:.0f}, {total['written'] / 1024 / frames:.0f} KB written, {total['differed'] / 1024 / frames:.0f} KB differing")
    print(f"{'group':90s} {'copies':>6s} {'MB':>7s} {'looked':>7s} {'found':>6s} {'first':>6s} {"ms":>6s} {"net":>6s} {"%ms":>5s} {'KBwr':>8s} {'KBdif':>8s} {'known':>6s} | bars of looked-at")
    order = sorted(g.items(), key=lambda kv: -kv[1]["looked_ns"])
    for k, s in order[:top]:
        b = bars[k]
        bt = ", ".join(f"{BARS[i]} {b[i] / frames:.0f}" for i in range(len(BARS)) if b[i] / frames >= 0.5)
        print(f"{k[:90]:90s} {s['copies']:6d} {s['bytes'] / 1048576:7.1f} {s['looked'] / frames:7.1f} {s['found'] / frames:6.1f} {s['firsts'] / frames:6.1f} "
              f"{s["looked_ns"] / 1e6 / frames:6.2f} {(s["looked_ns"] - s["comparing_ns"]) / 1e6 / frames:6.2f} {100 * s['looked_ns'] / max(total['looked_ns'], 1):5.1f} {s['written'] / 1024 / frames:8.1f} {s['differed'] / 1024 / frames:8.1f} "
              f"{s['known'] / frames:6.1f} | {bt}")
    print()
    print("copies by the time of their looked-at refreshes:")
    for r in sorted(rows, key=lambda r: -num(r["looked_ns"]))[:top]:
        print(f"  {r['start']}+{r['len']} {r['what']}: looked {num(r['looked']) / frames:.1f} found {num(r['found']) / frames:.1f} {num(r['looked_ns']) / 1e6 / frames:.3f} ms, "
              f"refreshed {r['refreshed_from']}+{r['refreshed_len']}, written in {r['written_frames']}/{r['frames']} frames, {num(r['written']) / 1024 / frames:.1f} KB wr, "
              f"{num(r['differed']) / 1024 / frames:.1f} KB dif; bars {r['bars']}; {r['class']}: {r['way'][:90]}")
    try:
        big = read(f"{prefix}.{window}.big.tsv")
    except OSError:
        return
    print()
    print("big copies by the MiB their refreshes begin in (top by time):")
    for r in sorted(big, key=lambda r: -num(r["ns"]))[:top]:
        print(f"  {r['copy_start']} MiB {num(r['mib']):#x}: {num(r['refreshes']) / frames:.1f} refreshes ({num(r['known']) / frames:.1f} known, {num(r['looked']) / frames:.1f} looked, "
              f"{num(r['found']) / frames:.1f} found) over {num(r['bytes']) / 1048576 / frames:.1f} MB, {num(r['ns']) / 1e6 / frames:.3f} ms, "
              f"{num(r['written']) / 1024 / frames:.1f} KB wr, {num(r['differed']) / 1024 / frames:.1f} KB dif")


if __name__ == "__main__":
    main()
