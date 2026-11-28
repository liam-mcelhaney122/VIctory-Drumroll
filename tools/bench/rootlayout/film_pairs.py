"""A VICTORY_AB run against a run without the alternation, phase by phase over the same seconds
of the film: for every phase of the first run in the world, its figures and the second run's
over the same world seconds (seconds since the capture's "first frame of 500 draws or more"
line; a second after the phase's start left out), then by set of switches the two means over
those phases, the mean and the median difference, the median ratio and how many phases lower.

    python film_pairs.py <A/B run folder> <plain run folder> [--from <world s>] [--to <world s>] [--phases]

The film is the same in every run, so a phase and the plain run's stretch show the same shots;
the line "draws" says how well that holds (a ratio near 1). A phase with fewer than 3 seconds
of lines in either run is left out. Reads only.
"""
import statistics
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import stretch as S  # noqa: E402

KEYS = [
    "frame_ms", "frame_ms/kcall", "draws", "calls", "lists_ms", "lists_us/call", "submit_ms", "submit_ms/kcall", "s_fills", "s_steps", "s_refresh",
    "prep_ms", "tab_made", "tab_made/kcall", "tab_cbv", "p1_fills", "p1_fill_kb", "alloc_fills", "h_views", "h_const", "title_sets", "unchanged",
]


def main():
    args = sys.argv[1:]
    lo, hi, each = 0.0, 1e9, False
    paths = []
    while args:
        a = args.pop(0)
        if a == "--from":
            lo = float(args.pop(0))
        elif a == "--to":
            hi = float(args.pop(0))
        elif a == "--phases":
            each = True
        else:
            paths.append(a)
    if len(paths) != 2:
        raise SystemExit(__doc__)
    ab, spans = S.read(paths[0], None, with_phases=True)
    plain = S.read(paths[1], None)
    last = max(at for at, *_ in plain)
    sets = {}
    for begin, end, bits in spans:
        a, b = begin + 1.2, end + 0.2
        if a < lo or b > hi or b > last:
            continue
        x, y = S.column(ab, a, b), S.column(plain, a, b)
        if x["seconds"] < 3.0 or y["seconds"] < 3.0:
            continue
        sets.setdefault(bits, []).append((a, b, x, y))
        if each:
            print(
                f"  world {a:6.1f} to {b:6.1f} bits {bits}: draws {x.get('draws', 0):5.0f} against {y.get('draws', 0):5.0f}, "
                f"list calls {x.get('calls', 0):6.0f} against {y.get('calls', 0):6.0f}, us a call {x.get('lists_us/call', 0):5.2f} against {y.get('lists_us/call', 0):5.2f}, "
                f"frame {x['frame_ms']:5.1f} against {y['frame_ms']:5.1f} ms"
            )
    for bits in sorted(sets):
        rows = sets[bits]
        print(f"bits {bits}: {len(rows)} phases, world seconds {rows[0][0]:.0f} to {rows[-1][1]:.0f} ({Path(paths[0]).name} against {Path(paths[1]).name} over the same seconds):")
        print(f"  {'':16s} {'plain run':>11s} {'this set':>11s} {'difference':>11s} {'median':>10s} {'ratio':>7s}  lower")
        for k in KEYS:
            pairs = [(x[k], y[k]) for _, _, x, y in rows if k in x and k in y]
            if not pairs:
                continue
            d = [x - y for x, y in pairs]
            r = [x / y for x, y in pairs if y]
            print(
                f"  {k:16s} {statistics.fmean(y for _, y in pairs):11.2f} {statistics.fmean(x for x, _ in pairs):11.2f} {statistics.fmean(d):+11.2f} "
                f"{statistics.median(d):+10.2f} {statistics.median(r) if r else float('nan'):7.3f}  {sum(1 for v in d if v < 0)} of {len(d)}"
            )


if __name__ == "__main__":
    main()
