"""The draw census (`VICTORY_DRAW_CENSUS=1`, `crates/victory-gpu/src/drawcensus.rs`) by stretch.

    python tools/bench/drawcensus.py <run folder> [--top N] [--ab]

Reads the run log's `draw census ...` lines. The world is entered at the first frame line with 600
draws or more (as `stretches.py`); the stretches are light 30-80 s, heavy 80-115 s, steady
115-160 s. Every figure is per frame: counts summed over the stretch's lines divided by their
frames. With `--ab`, only frame lines in phases where the census counted (its counts are not 0)
are used, and frame times are compared on/off by the `VICTORY_AB` phase lines.

Standard library only.
"""
import collections
import datetime
import pathlib
import re
import sys

ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
FRAME = re.compile(r"victory_gpu::host: ([0-9.]+) fps, ([0-9.]+) ms/frame .*?, (\d+) draws/frame")
PAIR = re.compile(r"(\w+)=(0x[0-9a-f]+|-?[0-9.]+)")
WINDOWS = (("light", 30, 80), ("heavy", 80, 115), ("steady", 115, 160))


def num(v):
    return int(v, 16) if v.startswith("0x") else float(v)


def read(folder):
    log = folder / "run.clean.log"
    if not log.exists():
        log = folder / "run.log"
    frames, census, rows, holders = [], [], [], []
    with log.open("r", encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            if "fps," not in raw and "draw census" not in raw:
                continue
            line = ANSI.sub("", raw)
            m = STAMP.match(line)
            if not m:
                continue
            at = datetime.datetime.fromisoformat(m.group(1)[:26])
            f = FRAME.search(line)
            if f:
                frames.append((at, float(f.group(2)), int(f.group(3))))
                continue
            i = line.find("draw census ")
            if i < 0:
                continue
            body = line[i + len("draw census "):]
            pairs = {k: num(v) for k, v in PAIR.findall(body)}
            if body.startswith("frame "):
                census.append((at, pairs))
            elif body.startswith("row "):
                pairs["kind"] = re.search(r"kind=(\w+)", body).group(1)
                rows.append((at, pairs))
            elif body.startswith("holders "):
                holders.append((at, body))
    start = next((at for at, _, d in frames if d >= 600), None)
    return start, frames, census, rows, holders


def rel(start, at):
    return (at - start).total_seconds()


def main():
    args = sys.argv[1:]
    top = 15
    if "--top" in args:
        i = args.index("--top")
        top = int(args[i + 1])
        del args[i : i + 2]
    folder = pathlib.Path(args[0])
    start, frames, census, rows, holders = read(folder)
    if start is None:
        print("no world entry (no frame line with 600 draws or more)")
        return
    for name, lo, hi in WINDOWS:
        part = [p for at, p in census if lo <= rel(start, at) < hi and p.get("passes", 0) > 0]
        n = sum(p["frames"] for p in part)
        if not n:
            print(f"== {name} {lo}-{hi}s: no census lines")
            continue
        s = collections.Counter()
        for p in part:
            s.update({k: v for k, v in p.items() if isinstance(v, (int, float))})
        pf = lambda k: s[k] / n
        ft = [ms for at, ms, _ in frames if lo <= rel(start, at) < hi]
        print(f"== {name} {lo}-{hi}s: {n:.0f} frames counted, frame {sum(ft) / max(len(ft), 1):.1f} ms")
        print(f"  passes {pf('passes'):.1f}  draws {pf('draws'):.0f} (outside the loop {pf('draws_outside'):.0f}, outside a pass {pf('draws_no_pass'):.0f})"
              f"  indirect {pf('indirect'):.0f} (outside {pf('indirect_outside'):.0f})")
        print(f"  loops {pf('loops'):.0f}  entries {pf('entries'):.0f}  handled {pf('handled'):.0f}")
        print(f"  tables {pf('tables_graphics'):.0f} graphics + {pf('tables_compute'):.0f} compute, slots {pf('slots'):.0f};"
              f" tables given from outside the fill {pf('given'):.0f} (and {pf('given_none'):.0f} given as none)")
        outcomes = ["default", "own", "new", "same_now", "same_before", "moved", "rewritten", "full"]
        for r in range(3):
            cells = [pf(f"r{r}_{o}") for o in outcomes]
            print(f"  run {r}: " + "  ".join(f"{o} {c:.0f}" for o, c in zip(outcomes, cells)))
        outside = sum(pf(f"r{r}_{o}") for r in range(3) for o in outcomes[2:])
        same = sum(pf(f"r{r}_{o}") for r in range(3) for o in ("same_now", "same_before"))
        before = sum(pf(f"r{r}_same_before") for r in range(3))
        print(f"  slots from outside holders {outside:.0f}: record unchanged {same:.0f} ({100 * same / max(outside, 1):.1f} %),"
              f" of them first bound this frame {before:.0f}")
        print(f"  of the outside holders' slots, holders in the image {pf('static_slots'):.0f};"
              f" own holders' slots: record as at its last fill {pf('own_same'):.0f}, changed {pf('own_changed'):.0f}, first {pf('own_new'):.0f}")
        for k in ("index", "constant", "placed", "other"):
            print(f"    kind {k}: {pf('kind_' + k):.0f} slots, {pf('same_' + k):.0f} unchanged")
        print(f"  distinct holders {pf('distinct'):.0f} (new {pf('distinct_new'):.0f}); last seen 1 frame before {pf('gap_1'):.0f}, 2-10 {pf('gap_10'):.0f},"
              f" 11-100 {pf('gap_100'):.0f}, more {pf('gap_more'):.0f}; known >=1 frame {pf('age_1'):.0f}, >=10 {pf('age_10'):.0f}, >=100 {pf('age_100'):.0f}")
        for w in ("constant", "view"):
            print(f"  {w} copies {pf(w + '_calls'):.0f}, {pf(w + '_bytes') / 1024:.0f} KiB; same bytes as the source's last copy {pf(w + '_same'):.0f}"
                  f" ({pf(w + '_same_bytes') / 1024:.0f} KiB), changed {pf(w + '_changed'):.0f}, new source {pf(w + '_new'):.0f}, not hashed {pf(w + '_big'):.0f}")
        print(f"  ms a frame of the title's threads inside the hooks: {s['hook_ms_per_frame'] / len(part):.3f} + fills {s['fill_ms_per_frame'] / len(part):.3f}")
        for kind, key, sort in (("pass", ("function", "id"), "runs"), ("handler", ("vtable", "handler"), "calls"), ("site", ("ret", "wrapper"), "draws")):
            sums = collections.defaultdict(collections.Counter)
            fr = collections.Counter()
            for at, p in rows:
                if p["kind"] != kind or not (lo <= rel(start, at) < hi):
                    continue
                k = tuple(int(p[x]) for x in key) + ((int(p["threads"]),) if kind == "pass" else ())
                sums[k[:2]].update({x: v for x, v in p.items() if isinstance(v, (int, float)) and x not in key})
            # the rows' blocks (one a 5 s, all rows of a block logged within a second): their frames
            blocks = {at.replace(microsecond=0): p["frames"] for at, p in rows if lo <= rel(start, at) < hi}
            nf = sum(blocks.values()) or 1
            items = sorted(sums.items(), key=lambda kv: -kv[1].get("draws", 0) - kv[1].get("indirect", 0) - kv[1].get(sort, 0) / 1000)
            print(f"  {kind}s ({len(items)}):")
            for k, c in items[:top]:
                cols = {x: v / nf for x, v in c.items() if x not in ("frames", "threads", "cycles")}
                label = f"{k[0]:#x}/{k[1]}" if kind == "pass" else (f"vt {k[0]:#x} fn {k[1]:#x}" if kind == "handler" else f"ret {k[0]:#x} w{k[1]}")
                print(f"    {label:28s} " + " ".join(f"{x} {v:.1f}" for x, v in cols.items() if v))
    for at, body in holders[-3:]:
        print(f"[{rel(start, at):.0f}s] {body.strip()}")


if __name__ == "__main__":
    main()
