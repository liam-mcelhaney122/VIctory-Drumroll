"""Reads the run combined4's log: gates, A/B phases and pairs, and the lines of the merged branches
by phase setting. Reads only; prints text.

    python -I ab4.py <run folder> [--quiet-ms 10] [--exclude-phases 7,12,29]

Phases: `VICTORY_AB=8,VICTORY_DSTORAGE_MERGE,VICTORY_FLIP_AT_LANDING+VICTORY_RECHECK_LEAN`: bit 0
merged reads, bit 1 the two texture switches together (ab.rs). A once-a-second line belongs to
phase k when the second before it lies wholly inside the phase and not in its first second.
Pairs: for a bit, each phase with it on against the mean of the nearest phase before and after
with it off and the other bit as in the on phase; only phases whose driver lines are all at or
under --quiet-ms ms a frame, and not in --exclude-phases (the census windows' phases).
"""
import argparse
import datetime
import re
import statistics
from collections import defaultdict
from pathlib import Path

ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
PHASE = re.compile(r"A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+), (\d+) draws a frame")
FRAME = re.compile(r"([\d.]+) fps, ([\d.]+) ms/frame .*?, (\d+) draws/frame, dropped (\d+) without a host pipeline \((\d+) being made\) and (\d+) indirect")
DRIVER = re.compile(r"driver background threads: (\d+) threads, ([\d.]+) ms CPU per frame")
LIBC = re.compile(r"host pipeline library counts (since the start|at the end of the run)")
LIBSAVED = re.compile(r"host pipeline library saved")
CREATION = re.compile(r"dropped while being made: (\d+)")
TL = re.compile(r"the timeline begins \(VICTORY_TIMELINE\)")
WORLD = re.compile(r"the first frame of 500 draws or more: frames")
TEXWAIT = re.compile(r"texture queue a second \(VICTORY_TEXWAIT=1\): (.*)$")
LEAN = re.compile(r"looks at textures after their whole upload, a second: (\d+) made, (\d+) found changed; VICTORY_RECHECK_LEAN (on|off): (\d+) slots .*?: (\d+) in sampled slots with it on, (\d+) with it off")
LEANWARN = re.compile(r"VICTORY_RECHECK_LEAN would miss it")
LAG = re.compile(r"streaming lag a second \(VICTORY_STREAM_LAG\): (.*)$")
CHECK = re.compile(r"dstorage merge check .*?compared=(\d+) bytes=(\d+) differed=(\d+) failed=(\d+)")
CHECKWARN = re.compile(r"dstorage merge check: (a joined read's slice differs|the request's own read failed)")
CENSUS = re.compile(r"read (census|sites)", re.I)
NUM = re.compile(r"-?\d+(?:\.\d+)?")


def when(line):
    m = STAMP.match(line)
    return datetime.datetime.fromisoformat(m.group(1)).replace(tzinfo=datetime.timezone.utc).timestamp() if m else None


def med(v):
    return statistics.median(v) if v else float("nan")


def ms3(text):
    text = text.strip(" ;,")
    if text == "-":
        return None
    try:
        a, b, c = (float(x) for x in text.split("/"))
        return a, b, c
    except ValueError:
        return None


def numbers(text):
    out, last = [], 0
    for m in NUM.finditer(text):
        out.append((text[last:m.start()].strip(" ,;:()"), float(m.group())))
        last = m.end()
    return out


def lag_fields(text):
    f = {}
    if m := re.search(r"^(\d+) done \((\d+) failed\)", text):
        f["done"], f["failed"] = int(m.group(1)), int(m.group(2))
    if m := re.search(r"submit to done ms (\S+), to start ms (\S+), start to done ms (\S+);", text):
        f["lat"], f["wait"], f["run"] = ms3(m.group(1)), ms3(m.group(2)), ms3(m.group(3))
    if m := re.search(r"by worker \(wall/on a processor\) \[([^\]]*)\]", text):
        ws = [re.match(r"([\d.]+)s/(\d+)%", w) for w in m.group(1).split()]
        f["workers"] = [(float(w.group(1)), float(w.group(2))) for w in ws if w]
    if m := re.search(r"file reads (\d+) \((\d+) joined ([\d.]+) MB, (\d+) single ([\d.]+) MB; (\d+) joined failed\), ([\d.]+) MB read for ([\d.]+) MB asked, read ms joined (\S+) single (\S+);", text):
        f["reads"], f["joined_reads"], f["single_reads"], f["joined_failed"] = int(m.group(1)), int(m.group(2)), int(m.group(4)), int(m.group(6))
        f["mb_read"], f["mb_asked"] = float(m.group(7)), float(m.group(8))
        f["read_joined"], f["read_single"] = ms3(m.group(9)), ms3(m.group(10))
    if m := re.search(r"merging in (\d+) of (\d+) submits, (\d+) joins of (\d+) requests; submit to done ms joined (\S+) alone (\S+);", text):
        f["merging"], f["submits"], f["joins"], f["joined"] = (int(m.group(i)) for i in range(1, 5))
        f["lat_joined"], f["lat_alone"] = ms3(m.group(5)), ms3(m.group(6))
    if m := re.search(r"disks read ([\d.]+) MB/s at ([\d.]+) ms", text):
        f["disk_mb"], f["disk_ms"] = float(m.group(1)), float(m.group(2))
    return f


def read_bound(f):
    busy = [on for wall, on in f.get("workers", []) if wall >= 0.5]
    on_proc = statistics.fmean(busy) if busy else None
    lat = f.get("lat")
    return (len(busy) >= 3 and on_proc is not None and on_proc <= 15.0) or (lat is not None and lat[1] > 1000.0), on_proc


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("run")
    ap.add_argument("--quiet-ms", type=float, default=10.0)
    ap.add_argument("--exclude-phases", default="")
    a = ap.parse_args()
    exclude = {int(x) for x in a.exclude_phases.split(",") if x.strip()}
    lines = []
    with open(Path(a.run) / "run.log", "rb") as fh:
        for raw in fh:
            line = ANSI.sub("", raw.decode("utf-8", "replace")).rstrip("\r\n")
            t = when(line)
            if t is not None:
                lines.append((t, line))
    first_t = lines[0][0] if lines else 0.0
    world = next((t for t, l in lines if WORLD.search(l)), None)
    film = lambda t: t - world if world else float("nan")
    phases, prev_end = [], None
    for t, l in lines:
        if m := PHASE.search(l):
            start = prev_end if prev_end is not None else t - 8.0
            phases.append(dict(n=int(m.group(1)), bits=int(m.group(2)), start=start, end=t, frames=int(m.group(4)),
                               median=float(m.group(6)), p90=float(m.group(7)), draws=int(m.group(8))))
            prev_end = t
    print(f"log from {datetime.datetime.fromtimestamp(first_t, datetime.timezone.utc).isoformat()}; world began "
          f"{datetime.datetime.fromtimestamp(world, datetime.timezone.utc).isoformat() if world else 'never'}; {len(phases)} phases")
    first_present = phases[0]["start"] if phases else None
    if first_present:
        print(f"first phase begins (first present) {datetime.datetime.fromtimestamp(first_present, datetime.timezone.utc).isoformat()}")

    def phase_of(t, span=1.0):
        for p in phases:
            if p["start"] + 1.0 <= t - span and t <= p["end"]:
                return p
        return None

    # Driver background: by phase, and the quiet stretches of the film.
    drv = [(t, float(m.group(2))) for t, l in lines if (m := DRIVER.search(l))]
    for p in phases:
        vals = [v for t, v in drv if p["start"] <= t <= p["end"]]
        p["driver"] = max(vals) if vals else None
        p["quiet"] = bool(vals) and max(vals) <= a.quiet_ms
    print(f"\ndriver background ms a frame by film stretch (lines every few seconds; quiet at or under {a.quiet_ms} ms):")
    run_, out = [], []
    for t, v in drv:
        if not world or t < world:
            continue
        q = v <= a.quiet_ms
        if run_ and run_[-1][2] != q:
            out.append(run_)
            run_ = []
        run_.append((film(t), v, q))
    if run_:
        out.append(run_)
    for r in out:
        vs = [x[1] for x in r]
        print(f"  {r[0][0]:6.1f} to {r[-1][0]:6.1f} s: {'quiet' if r[0][2] else 'busy '} {min(vs):.1f}-{max(vs):.1f} ms ({len(r)} lines)")

    frames = [(film(t), int(m.group(4)), int(m.group(5))) for t, l in lines if (m := FRAME.search(l)) and world and t >= world]
    print(f"\nworld frame lines {len(frames)}; with 'being made' > 0: {sum(1 for f in frames if f[2])} (max {max((f[2] for f in frames), default=0)}); "
          f"with any draw dropped without a host pipeline: {sum(1 for f in frames if f[1])}")
    libc = [l for t, l in lines if LIBC.search(l)]
    if libc:
        print("library counts, last line:", libc[-1][libc[-1].find("victory_gpu"):])
    for t, l in lines:
        if LIBSAVED.search(l):
            print("library saved:", l[l.find("host pipeline library"):])
    cr = [l for t, l in lines if CREATION.search(l)]
    if cr:
        print("creation line, last:", cr[-1][cr[-1].find("title pipelines"):])
    for t, l in lines:
        if TL.search(l):
            p = phase_of(t, 0.0)
            print(f"timeline window began at film {film(t):.1f} s, process {t - first_t:.1f} s, phase {p['n'] if p else '?'} bits {p['bits'] if p else '?'}, "
                  f"{t - p['start'] if p else float('nan'):.2f} s into it")
    print("\nread census / sites lines (film s, phase):")
    for t, l in lines:
        if CENSUS.search(l) and ("census" in l.lower() or "over the window" in l or "are guarded" in l):
            p = phase_of(t, 0.0)
            print(f"  {film(t):7.1f} p{p['n'] if p else '?'}: {l[l.find(' INFO ') + 6 if ' INFO ' in l else l.find(' WARN ') + 6:][:400]}")

    print(f"\nphases (driver max ms a frame; * = quiet, x = excluded):")
    print("  n bits film s          frames median   p90  draws driver")
    for p in phases:
        mark = ("x" if p["n"] in exclude else "") + ("*" if p["quiet"] else "")
        print(f"{p['n']:3d} {p['bits']:3d}  {film(p['start']):6.1f}-{film(p['end']):6.1f} {p['frames']:6d} {p['median']:6.1f} {p['p90']:6.1f} {p['draws']:6d} "
              f"{p['driver'] if p['driver'] is not None else float('nan'):6.1f} {mark}")
    use = [p for p in phases if p["quiet"] and p["n"] not in exclude and world and p["start"] >= world]
    by_n = {p["n"]: p for p in use}
    for bit, name in ((0, "VICTORY_DSTORAGE_MERGE"), (1, "VICTORY_FLIP_AT_LANDING+VICTORY_RECHECK_LEAN")):
        ratios, rows = [], []
        for p in use:
            if not p["bits"] >> bit & 1:
                continue
            want = p["bits"] & ~(1 << bit)
            before = next((by_n[k] for k in range(p["n"] - 1, p["n"] - 5, -1) if k in by_n and by_n[k]["bits"] == want), None)
            after = next((by_n[k] for k in range(p["n"] + 1, p["n"] + 5) if k in by_n and by_n[k]["bits"] == want), None)
            around = [q for q in (before, after) if q]
            if not around:
                continue
            r = p["median"] / statistics.fmean(q["median"] for q in around)
            ratios.append(r)
            rows.append(f"p{p['n']}/{'+'.join('p' + str(q['n']) for q in around)} {r:.3f}")
        print(f"{name}: {len(ratios)} pairs in quiet phases, median on/off {med(ratios):.3f}, {sum(1 for r in ratios if r < 1)} lower; {', '.join(rows)}")

    # Streaming lag by second.
    lag = [(t, lag_fields(m.group(1))) for t, l in lines if (m := LAG.search(l))]
    print(f"\nstreaming lag lines: {len(lag)}; read-bound seconds (busy workers on a processor <= 15 % or submit-to-done p95 > 1 s):")
    bound = []
    for t, f in lag:
        rb, on = read_bound(f)
        if rb:
            bound.append((t, f, on))
    groups, cur = [], []
    for t, f, on in bound:
        if cur and t - cur[-1][0] > 2.5:
            groups.append(cur)
            cur = []
        cur.append((t, f, on))
    if cur:
        groups.append(cur)
    for g in groups:
        p95 = [x[1]["lat"][1] for x in g if x[1].get("lat")]
        print(f"  film {film(g[0][0]):6.1f} to {film(g[-1][0]):6.1f}: {len(g)} s, submit-to-done p95 up to {max(p95, default=0):.0f} ms, "
              f"on a processor {min((x[2] for x in g if x[2] is not None), default=float('nan')):.0f}-{max((x[2] for x in g if x[2] is not None), default=float('nan')):.0f} %")

    def lag_summary(label, items):
        if not items:
            print(f"  {label}: none")
            return
        g = lambda k: [f[k] for _, f in items if k in f]
        lat = [x for x in g("lat") if x]
        per_read = [f["disk_ms"] for _, f in items if "disk_ms" in f]
        print(f"  {label}: {len(items)} s; requests/s median {med(g('done')):.0f}; submit-to-done p50 median {med([x[0] for x in lat]):.1f} ms, "
              f"p95 median {med([x[1] for x in lat]):.1f} ms, worst {max((x[2] for x in lat), default=0):.0f}; file reads/s {med(g('reads')):.0f} "
              f"(joined {sum(g('joined_reads'))}, single {sum(g('single_reads'))}, joined failed {sum(g('joined_failed'))}); MB read/asked "
              f"{sum(g('mb_read')):.0f}/{sum(g('mb_asked')):.0f}; disk ms a read median {med(per_read):.2f}")
        lj = [x for x in g("lat_joined") if x]
        la = [x for x in g("lat_alone") if x]
        print(f"     submit-to-done joined p50/p95 medians {med([x[0] for x in lj]):.1f}/{med([x[1] for x in lj]):.1f} ms ({len(lj)} s), "
              f"alone {med([x[0] for x in la]):.1f}/{med([x[1] for x in la]):.1f} ms ({len(la)} s)")

    print("\nstreaming by merged-reads bit, phases' inner seconds (all seconds, then read-bound ones):")
    bound_t = {t for t, _, _ in bound}
    for bit_on in (0, 1):
        items = [(t, f) for t, f in lag if (p := phase_of(t)) and (p["bits"] & 1) == bit_on]
        lag_summary(f"merge {'on ' if bit_on else 'off'} all", items)
        lag_summary(f"merge {'on ' if bit_on else 'off'} read-bound", [(t, f) for t, f in items if t in bound_t])
    chk = [m for t, l in lines if (m := CHECK.search(l))]
    if chk:
        c = chk[-1]
        print(f"merge check, last line: compared {c.group(1)}, bytes {c.group(2)}, differed {c.group(3)}, failed {c.group(4)}")
    else:
        print("merge check: no summary line")
    print(f"merge check warnings: {sum(1 for t, l in lines if CHECKWARN.search(l))}")

    # Texture queue and the lean form.
    print("\ntexture queue line by phase bits (medians):")
    groups = defaultdict(list)
    for t, l in lines:
        if (m := TEXWAIT.search(l)) and (p := phase_of(t)):
            groups[p["bits"]].append(numbers(m.group(1)))
    for bits in sorted(groups):
        rows = groups[bits]
        labels = [x for x, _ in rows[0]]
        cols = list(zip(*[[v for _, v in r] for r in rows if len(r) == len(labels)]))
        print(f"  bits {bits}: {len(rows)} lines")
        print("   " + "; ".join(f"{lab} {med(c):.1f}" for lab, c in zip(labels, cols)))
    lean = defaultdict(lambda: [0] * 5)
    for t, l in lines:
        if (m := LEAN.search(l)) and (p := phase_of(t)):
            s = lean[(p["bits"], m.group(3))]
            for i, g in enumerate((1, 2, 4, 5, 6)):
                s[i] += int(m.group(g))
    print("lean form, sums by phase bits and the switch as the line says: looks, changed, ended, missed (sampled, on), missed (off)")
    for k in sorted(lean):
        print(f"  bits {k[0]} lean {k[1]}: {lean[k]}")
    print(f"lean warnings (a change past the lean form's last look): {sum(1 for t, l in lines if LEANWARN.search(l))}")


if __name__ == "__main__":
    main()
