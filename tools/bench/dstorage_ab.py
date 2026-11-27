"""The storage workers' processor time and the frame, by VICTORY_AB phase.

    python tools/bench/dstorage_ab.py <dstorage.log> <bench run folder>

For a run with VICTORY_AB=<s>,<switch> and VICTORY_DSTORAGE_LOG: each phase's end line in run.log
("A/B phase n bits b ...") gives its frames (mean, median, draws); each request of the log is put
in the phase it finished in (the phase's first second left out, as the runtime does for frames).
Per phase: requests, unpacked MB and the workers' thread cycles a second (as ms of processor at
4.2 cycles a ns, the counter's rate measured on a busy loop), and per frame. Then, over the phases
inside each stretch since world entry, the means for the switch off and on, and a least-squares
fit frame = base + k x draws/1000 + s x switch over all phases from 30 s on.
Counts and times only.
"""
import datetime
import pathlib
import re
import statistics
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import dstorage_census as census  # noqa: E402
import dstorage_repeats as repeats  # noqa: E402

ANSI = re.compile(r"\x1b\[[0-9;]*m")
PHASE = re.compile(r"^(\S+)Z.*A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+), (\d+) draws a frame")
RATE = 4.2


def main():
    log, folder = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    entry = census.world_entry(folder)
    phases = []
    run_log = folder / "run.clean.log"
    if not run_log.exists():
        run_log = folder / "run.log"
    for raw in run_log.open(encoding="utf-8", errors="replace"):
        m = PHASE.match(ANSI.sub("", raw))
        if m:
            end = datetime.datetime.fromisoformat(m.group(1)[:26]).replace(tzinfo=datetime.timezone.utc).timestamp() * 1000
            phases.append({"end": end, "n": int(m.group(2)), "on": int(m.group(3)) & 1, "frames": int(m.group(5)),
                           "mean": float(m.group(6)), "median": float(m.group(7)), "draws": int(m.group(9))})
    for i, p in enumerate(phases):
        p["start"] = phases[i - 1]["end"] if i else p["end"] - 8000
        p["cycles"] = p["req"] = p["out"] = p["hits"] = 0
    _, requests, steps = census.read_log(log)
    j = 0
    for r in sorted(requests, key=lambda r: r["done"]):
        while j < len(phases) and r["done"] >= phases[j]["end"]:
            j += 1
        if j == len(phases):
            break
        p = phases[j]
        if r["done"] < p["start"] + 1000:
            continue
        t = steps.get((r["lane"], r["seq"]))
        p["req"] += 1
        p["out"] += r["dst"]
        p["cycles"] += t["cycles"] if t else 0
        # A hit reads its piece and decodes nothing.
        p["hits"] += bool(t and r["options"] & (census.ZLIB | census.BCPACK) and t["inflate"] == 0 and t["bcpack"] == 0 and t["read"] > 0)
    print(f"{'phase':>5} {'world s':>8} {'on':>3} {'frames':>6} {'mean':>6} {'median':>6} {'draws':>6} {'req/s':>6} {'hits%':>6} {'MB/s':>6} {'cpu ms/s':>9} {'ms/frame':>9}")
    rows = []
    for p in phases:
        secs = (p["end"] - p["start"] - 1000) / 1000
        if secs <= 0 or not p["frames"]:
            continue
        w = (p["start"] - entry) / 1000
        cpu = p["cycles"] / RATE / 1e6 / secs
        per_frame = cpu * p["mean"] / 1000
        rows.append((w, p, cpu, per_frame))
        print(f"{p['n']:>5} {w:>8.0f} {p['on']:>3} {p['frames']:>6} {p['mean']:>6.1f} {p['median']:>6.1f} {p['draws']:>6} {p['req'] / secs:>6.0f}"
              f" {100 * p['hits'] / max(p['req'], 1):>6.0f} {p['out'] / 1e6 / secs:>6.1f} {cpu:>9.0f} {per_frame:>9.1f}")
    print()
    for name, lo, hi in census.WINDOWS:
        for on in (0, 1):
            sel = [x for x in rows if lo <= x[0] < hi and x[1]["on"] == on]
            if sel:
                print(f"{name:>7} store {'on ' if on else 'off'}: {len(sel)} phases, frame mean {statistics.mean(x[1]['mean'] for x in sel):.1f} ms,"
                      f" median {statistics.median(x[1]['median'] for x in sel):.1f}, draws {statistics.mean(x[1]['draws'] for x in sel):.0f},"
                      f" storage processor {statistics.mean(x[2] for x in sel):.0f} ms/s = {statistics.mean(x[3] for x in sel):.1f} ms a frame")
    fit = [x for x in rows if x[0] >= 30]
    if len(fit) >= 4:
        c = repeats.solve([(1.0, x[1]["draws"] / 1000, x[1]["on"]) for x in fit], [x[1]["mean"] for x in fit])
        resid = [x[1]["mean"] - (c[0] + c[1] * x[1]["draws"] / 1000 + c[2] * x[1]["on"]) for x in fit]
        sd = statistics.pstdev(resid)
        print(f"\nfit over {len(fit)} phases from 30 s: frame = {c[0]:.1f} + {c[1]:.2f} x draws/1000 + {c[2]:+.2f} x store (residual sd {sd:.1f} ms;"
              f" standard error of the store term about {sd / (len(fit) ** 0.5) * 2:.1f})")


if __name__ == "__main__":
    main()
