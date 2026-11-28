"""Census of a run's DirectStorage requests from its streaming log (VICTORY_DSTORAGE_LOG).

    python tools/bench/dstorage_census.py <dstorage.log> [<bench run folder>] [--seconds]

Reads the log's F (file), R (request) and T (step times) lines. With the bench run's folder the
seconds are counted from world entry (the first frame line with 600 draws or more, as
stretches.py does) and the light / heavy / steady stretches (30-80, 80-115, 115-160 s) are given
apart; without it, from the first request. Prints, per codec and BC format: requests, packed and
unpacked bytes, and the workers' milliseconds in each step; then the share of each step, the
decoders' throughput, how often the same file range is unpacked again, and with --seconds a line
per second. Counts and times only: nothing of the title's data is read.
"""
import collections
import datetime
import pathlib
import re
import sys

STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z\s+INFO victory_gpu::host: [0-9.]+ fps, [0-9.]+ ms/frame .*?, (\d+) draws/frame")
ANSI = re.compile(r"\x1b\[[0-9;]*m")
WINDOWS = (("light", 30, 80), ("heavy", 80, 115), ("steady", 115, 160))
ZLIB, BCPACK, PAGES, MEMORY = 1, 0xF << 1, 1 << 21, 1 << 22


def world_entry(folder: pathlib.Path):
    """Milliseconds since the epoch of the first frame line with 600 draws or more."""
    log = folder / "run.clean.log"
    if not log.exists():
        log = folder / "run.log"
    with log.open("r", encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            if "fps," not in raw:
                continue
            m = STAMP.match(ANSI.sub("", raw))
            if m and int(m.group(2)) >= 600:
                at = datetime.datetime.fromisoformat(m.group(1)[:26]).replace(tzinfo=datetime.timezone.utc)
                return at.timestamp() * 1000
    return None


def codec(options: int) -> str:
    bc = (options & BCPACK) >> 1
    z = options & ZLIB
    if bc and z:
        return f"zlib+BC{bc}"
    if bc:
        return f"BC{bc}"
    if z:
        return "zlib"
    return "none"


class Sum:
    """Requests and bytes, and the workers' nanoseconds by step. Steps as the runtime times them
    nest: `dest` holds `fill`, which holds what makes the bytes (the read of a raw request, the
    inflate of a zlib request, the unpack of a BCPack request); a packed request's source read,
    and the inflate of a two-stage request, come before `dest`. Here they are split apart:
    read, inflate, bcpack, `fill_rest` (fill minus what ran in it), `dest_rest` (dest minus fill:
    clearing and telling the write watch, the page list, and `scatter`, the copy into pages not in
    one view) and `rest` (wall minus all of these: scheduling, the log)."""
    KEYS = ("n", "packed", "out", "wall", "cycles", "read", "inflate", "bcpack", "fill_rest", "dest_rest", "scatter", "rest", "scattered")
    __slots__ = KEYS

    def __init__(self):
        for k in self.KEYS:
            setattr(self, k, 0)

    def add(self, r, t):
        self.n += 1
        self.packed += r["src"]
        self.out += r["dst"]
        if t is None:
            return
        self.wall += t["wall"]
        self.cycles += t["cycles"]
        self.read += t["read"]
        self.inflate += t["inflate"]
        self.bcpack += t["bcpack"]
        packed = r["options"] & (ZLIB | BCPACK)
        two = (r["options"] & ZLIB) and (r["options"] & BCPACK)
        inside = (t["bcpack"] if r["options"] & BCPACK else 0) + (t["inflate"] if (r["options"] & ZLIB and not two) else 0) + (0 if packed else t["read"])
        outside = (t["read"] if packed else 0) + (t["inflate"] if two else 0)
        self.fill_rest += max(t["fill"] - inside, 0)
        self.dest_rest += t["dest"] - t["fill"]
        self.scatter += t["scatter"]
        self.rest += t["wall"] - t["dest"] - outside
        self.scattered += t["path"] == 2


def read_log(path: pathlib.Path):
    files, requests, steps = {}, [], {}
    with path.open("r", encoding="utf-8", errors="replace") as fh:
        for line in fh:
            p = line.rstrip("\n").split("\t")
            if p[0] == "F" and len(p) >= 3:
                files[p[1]] = p[2]
            elif p[0] == "R" and len(p) >= 13:
                requests.append({
                    "lane": p[1], "seq": p[2], "file": p[3], "offset": int(p[4]), "src": int(p[5]), "dst": int(p[6]),
                    "options": int(p[7], 16), "enq": int(p[8]), "sub": int(p[9]), "start": int(p[10]), "done": int(p[11]),
                    "hr": p[12],
                })
            elif p[0] == "T" and len(p) >= 13:
                steps[(p[1], p[2])] = {
                    "path": int(p[3]), "mid": int(p[4]), "wall": int(p[5]), "cycles": int(p[6]), "read": int(p[7]),
                    "inflate": int(p[8]), "bcpack": int(p[9]), "fill": int(p[10]), "dest": int(p[11]), "scatter": int(p[12]),
                }
    return files, requests, steps


def table(title, groups, seconds=None):
    """Per codec; with `seconds`, counts and times per second of that stretch."""
    print(f"\n{title}")
    print(f"{'codec':>12s}{'requests':>10s}{'packed MB':>11s}{'out MB':>9s}{'wall ms':>10s}{'read':>8s}{'inflate':>9s}"
          f"{'bcpack':>9s}{'fill-rest':>10s}{'dest-rest':>10s}{'(scatter)':>10s}{'rest':>8s}{'Mcycles':>9s}{'scat%':>7s}")
    total = Sum()
    for name in sorted(groups, key=lambda k: -groups[k].wall):
        s = groups[name]
        for k in Sum.KEYS:
            setattr(total, k, getattr(total, k) + getattr(s, k))
        row(name, s, seconds)
    row("all", total, seconds)
    return total


def row(name, s, seconds):
    d = seconds or 1
    ms = lambda ns: ns / 1e6 / d
    print(
        f"{name:>12s}{s.n / d:>10.1f}{s.packed / 1e6 / d:>11.1f}{s.out / 1e6 / d:>9.1f}{ms(s.wall):>10.1f}{ms(s.read):>8.1f}"
        f"{ms(s.inflate):>9.1f}{ms(s.bcpack):>9.1f}{ms(s.fill_rest):>10.1f}{ms(s.dest_rest):>10.1f}{ms(s.scatter):>10.1f}"
        f"{ms(s.rest):>8.1f}{s.cycles / 1e6 / d:>9.0f}{100 * s.scattered / max(s.n, 1):>7.1f}"
    )


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    per_second = "--seconds" in sys.argv
    files, requests, steps = read_log(pathlib.Path(args[0]))
    entry = world_entry(pathlib.Path(args[1])) if len(args) > 1 else None
    if entry is None:
        entry = min(r["start"] for r in requests)
        print("seconds from the first request (no world entry)")
    print(f"{len(files)} files, {len(requests)} requests, {len(steps)} with step times")
    failed = sum(r["hr"] != "0" for r in requests)
    print(f"failed requests: {failed}")

    def window(r):
        s = (r["done"] - entry) / 1000
        for name, lo, hi in WINDOWS:
            if lo <= s < hi:
                return name
        return "before" if s < 30 else "after"

    by_codec = collections.defaultdict(Sum)
    by_window = collections.defaultdict(lambda: collections.defaultdict(Sum))
    seconds = collections.defaultdict(Sum)
    inside = collections.Counter()
    for r in requests:
        t = steps.get((r["lane"], r["seq"]))
        c = codec(r["options"])
        by_codec[c].add(r, t)
        by_window[window(r)][c].add(r, t)
        seconds[int((r["done"] - entry) // 1000)].add(r, t)
    table("whole run, by codec (ms: summed over the workers)", by_codec)
    for name, lo, hi in (("before", -1e9, 30),) + WINDOWS + (("after", 160, 1e9),):
        if name in by_window:
            span = (hi - lo) if name in [w[0] for w in WINDOWS] else None
            table(f"{name} ({lo}-{hi} s)" + (": per second of the stretch" if span else ": in all"), by_window[name], span)

    # Repeats: the same file range with the same options, unpacked again.
    seen = collections.Counter()
    first_bytes = 0
    again = collections.Counter()
    again_bytes = collections.Counter()
    again_ms = collections.Counter()
    for r in requests:
        key = (files.get(r["file"], r["file"]) if not r["options"] & MEMORY else "memory", r["offset"], r["src"], r["dst"], r["options"] & ~PAGES)
        if r["options"] & MEMORY:
            continue
        seen[key] += 1
        if seen[key] == 1:
            first_bytes += r["dst"]
        else:
            w = window(r)
            again[w] += 1
            again_bytes[w] += r["dst"]
            t = steps.get((r["lane"], r["seq"]))
            again_ms[w] += t["wall"] / 1e6 if t else 0
    distinct = len(seen)
    print(f"\nrepeats: {sum(seen.values())} file requests, {distinct} distinct ranges ({first_bytes / 1e6:.1f} MB unpacked once);"
          f" ranges asked more than once: {sum(1 for v in seen.values() if v > 1)}, most often {max(seen.values(), default=0)} times")
    for w in ("before",) + tuple(x[0] for x in WINDOWS) + ("after",):
        if again[w]:
            print(f"  {w:>7s}: {again[w]} repeated requests, {again_bytes[w] / 1e6:.1f} MB, {again_ms[w]:.0f} ms of workers' wall")
    memory = [r for r in requests if r["options"] & MEMORY]
    print(f"memory-source requests: {len(memory)}, {sum(r['dst'] for r in memory) / 1e6:.1f} MB out")
    by_size = collections.Counter()
    for r in requests:
        by_size[min(r["dst"].bit_length(), 30)] += 1
    print("destination sizes (requests by power of two): " + ", ".join(f"<{1 << k >> 10}K:{n}" for k, n in sorted(by_size.items())))

    if per_second:
        print(f"\n{'s':>5s}{'req':>6s}{'out MB':>8s}{'wall ms':>9s}{'bcpack':>8s}{'inflate':>8s}{'read':>7s}{'dest':>7s}")
        for s in sorted(seconds):
            v = seconds[s]
            print(f"{s:>5d}{v.n:>6d}{v.out / 1e6:>8.1f}{v.wall / 1e6:>9.1f}{v.bcpack / 1e6:>8.1f}{v.inflate / 1e6:>8.1f}{v.read / 1e6:>7.1f}{v.dest_rest / 1e6:>7.1f}")


if __name__ == "__main__":
    main()
