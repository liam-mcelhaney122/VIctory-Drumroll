"""Repeats and processor time per step from a run's streaming log (VICTORY_DSTORAGE_LOG).

    python tools/bench/dstorage_repeats.py <dstorage.log> <bench run folder>

1. Processor time per step: a least-squares fit, over the requests of each stretch, of each
   request's cycle count (QueryThreadCycleTime) on its step times (read, inflate, bcpack, the
   destination's rest, the remainder): the cycles per nanosecond of each step, i.e. how much of
   that step's wall time the worker was running, and so its processor milliseconds.
2. Repeats: for every request of a file range already unpacked earlier in the run, the bytes of
   other distinct ranges unpacked since that range's last request (its LRU reuse distance). A
   store of unpacked ranges of N MB kept least-recently-used would have answered the repeats
   whose distance is below N: their count, bytes and worker time, per stretch and per size.
Counts and times only: nothing of the title's data is read.
"""
import collections
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import dstorage_census as census  # noqa: E402

SIZES_MB = (64, 128, 256, 512, 1024, 2048, 4096)


def solve(rows, ys):
    """Least squares by the normal equations (small k)."""
    k = len(rows[0])
    a = [[0.0] * k for _ in range(k)]
    b = [0.0] * k
    for r, y in zip(rows, ys):
        for i in range(k):
            b[i] += r[i] * y
            for j in range(k):
                a[i][j] += r[i] * r[j]
    # Gaussian elimination.
    for i in range(k):
        p = max(range(i, k), key=lambda r: abs(a[r][i]))
        a[i], a[p] = a[p], a[i]
        b[i], b[p] = b[p], b[i]
        if abs(a[i][i]) < 1e-12:
            continue
        for r in range(k):
            if r != i:
                f = a[r][i] / a[i][i]
                for c in range(i, k):
                    a[r][c] -= f * a[i][c]
                b[r] -= f * b[i]
    return [b[i] / a[i][i] if abs(a[i][i]) > 1e-12 else 0.0 for i in range(k)]


class Fenwick:
    def __init__(self, n):
        self.t = [0] * (n + 1)

    def add(self, i, v):
        i += 1
        while i < len(self.t):
            self.t[i] += v
            i += i & -i

    def total(self, i):
        """Sum of [0, i)."""
        s = 0
        while i > 0:
            s += self.t[i]
            i -= i & -i
        return s


def main():
    files, requests, steps = census.read_log(pathlib.Path(sys.argv[1]))
    entry = census.world_entry(pathlib.Path(sys.argv[2]))
    requests.sort(key=lambda r: r["start"])

    def window(r):
        s = (r["done"] - entry) / 1000
        for name, lo, hi in census.WINDOWS:
            if lo <= s < hi:
                return name
        return "before" if s < 30 else "after"

    # 1. Cycles per nanosecond of each step.
    names = ("read", "inflate", "bcpack", "dest_rest", "rest")
    per = collections.defaultdict(lambda: ([], [], collections.Counter()))
    for r in requests:
        t = steps.get((r["lane"], r["seq"]))
        if not t:
            continue
        packed = r["options"] & (census.ZLIB | census.BCPACK)
        two = (r["options"] & census.ZLIB) and (r["options"] & census.BCPACK)
        inside = (t["bcpack"] if r["options"] & census.BCPACK else 0) + (t["inflate"] if (r["options"] & census.ZLIB and not two) else 0) + (0 if packed else t["read"])
        outside = (t["read"] if packed else 0) + (t["inflate"] if two else 0)
        x = (t["read"], t["inflate"], t["bcpack"], t["dest"] - t["fill"] + max(t["fill"] - inside, 0), t["wall"] - t["dest"] - outside)
        rows, ys, sums = per[window(r)]
        rows.append(x)
        ys.append(t["cycles"])
        for n, v in zip(names, x):
            sums[n] += v
        sums["cycles"] += t["cycles"]
        sums["wall"] += t["wall"]
    spans = {"before": None, "light": 50, "heavy": 35, "steady": 45, "after": None}
    print("cycles per ns of each step (fit), and processor ms per second of the stretch (at the fit)")
    for w in ("before", "light", "heavy", "steady", "after"):
        if w not in per:
            continue
        rows, ys, sums = per[w]
        c = solve(rows, ys)
        d = spans[w] or 1
        line = "  ".join(f"{n} {c[i]:.2f}/ns {c[i] * sums[n] / 1e6 / d / 3.7:.0f} ms" for i, n in enumerate(names))
        print(f"{w:>7s} ({len(rows)} req): {line}  | cycles {sums['cycles'] / 1e6 / d:.0f} M/s, wall {sums['wall'] / 1e6 / d:.0f} ms/s")
    print("(ms here assume 3.7 cycles a ns, the 5600X's base clock; the bench measures the counter's rate)")

    # 2. Reuse distances.
    key = lambda r: (r["file"], r["offset"], r["src"], r["dst"], r["options"] & ~census.PAGES)
    n = len(requests)
    tree = Fenwick(n)
    last = {}
    size_at = {}
    hits = {s: collections.Counter() for s in SIZES_MB}
    hit_bytes = {s: collections.Counter() for s in SIZES_MB}
    hit_ms = {s: collections.Counter() for s in SIZES_MB}
    hit_cycles = {s: collections.Counter() for s in SIZES_MB}
    totals = collections.Counter()
    total_cycles = collections.Counter()
    for i, r in enumerate(requests):
        k = key(r)
        w = window(r)
        totals[w] += 1
        t = steps.get((r["lane"], r["seq"]))
        total_cycles[w] += t["cycles"] if t else 0
        if k in last:
            j = last[k]
            distance = tree.total(i) - tree.total(j + 1)
            for s in SIZES_MB:
                if distance + r["dst"] <= s << 20:
                    hits[s][w] += 1
                    hit_bytes[s][w] += r["dst"]
                    hit_ms[s][w] += t["wall"] / 1e6 if t else 0
                    hit_cycles[s][w] += t["cycles"] if t else 0
            tree.add(j, -r["dst"])
        tree.add(i, r["dst"])
        last[k] = i
    print("\nan LRU store of unpacked ranges: requests it would have answered (share of the stretch's requests, of its cycles)")
    print(f"{'MB':>6s}" + "".join(f"{w:>34s}" for w in ("light", "heavy", "steady")))
    for s in SIZES_MB:
        cells = []
        for w, lo, hi in census.WINDOWS:
            cells.append(f"{hits[s][w] / (hi - lo):7.0f}/s {100 * hits[s][w] / max(totals[w], 1):4.0f}% {100 * hit_cycles[s][w] / max(total_cycles[w], 1):4.0f}%cyc {hit_bytes[s][w] / 1e6 / (hi - lo):5.1f}MB/s")
        print(f"{s:>6d}" + "".join(f"{c:>34s}" for c in cells))
    film = [r for r in requests if 0 <= (r["done"] - entry) / 1000 < 160]
    distinct = {}
    for r in film:
        distinct.setdefault(key(r), r["dst"])
    whole = {}
    for r in requests:
        whole.setdefault(key(r), r)
    by = collections.Counter()
    for r in whole.values():
        by[census.codec(r["options"])] += r["dst"]
    print(f"\nworld entry to 160 s: {len(film)} requests, {len(distinct)} distinct ranges, {sum(distinct.values()) / 1e6:.0f} MB unpacked once")
    print(f"whole run: {len(requests)} requests, {len(whole)} distinct ranges, {sum(r['dst'] for r in whole.values()) / 1e6:.0f} MB unpacked once,"
          f" {sum(r['src'] for r in whole.values()) / 1e6:.0f} MB packed; by codec (MB unpacked): " + ", ".join(f"{k} {v / 1e6:.0f}" for k, v in by.most_common()))


if __name__ == "__main__":
    main()
