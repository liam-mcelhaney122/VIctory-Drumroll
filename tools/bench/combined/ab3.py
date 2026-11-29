"""Reads the run combined3's log: the gates, the A/B phases and the pairs of each switch, the lines
of the merged branches by switch setting. Reads only; prints text.

    python -I ab3.py <run folder> [--film-from S] [--film-to S]

Phases: `VICTORY_AB=8,VICTORY_HEAP_NOTES,VICTORY_INDIRECT_REPEAT`: bit 0 heap notes, bit 1 repeat
(ab.rs). A once-a-second line is taken into phase k when the second before it lies wholly inside
the phase and not in its first second (the phase line's own figures leave that second out too).
Pairs: for switch s, each phase with s on against the mean of the nearest phase before and the
nearest after that have s off and the other switch as it is in the on phase.
"""
import argparse
import datetime
import re
import statistics
from collections import Counter, defaultdict
from pathlib import Path

ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
PHASE = re.compile(r"A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+), (\d+) draws a frame")
FRAME = re.compile(r"([\d.]+) fps, ([\d.]+) ms/frame .*?, (\d+) draws/frame, dropped (\d+) without a host pipeline \((\d+) being made\) and (\d+) indirect")
TEX = re.compile(r"textures picked by index: (\d+) uploaded so far \((\d+) MB\), (\d+) waiting")
SLOTS = re.compile(r"texture slots written so far: (\d+) placed, (\d+) of objects")
DRIVER = re.compile(r"driver background threads: (\d+) threads, ([\d.]+) ms CPU per frame")
LIB = re.compile(r"host pipeline library saved .*?made=(\d+) loaded=(\d+)")
COST = re.compile(r"indirect executions per frame, list threads together \(VICTORY_INDIRECT_COSTS=1; VICTORY_INDIRECT_REPEAT now (on|off)\): (.*)$")
LOCKS = re.compile(r"host heap locks per frame \(VICTORY_HEAP_NOTES now (\d)\): (.*)$")
FENCES = re.compile(r"the title's fences set by the relay per frame: (.*)$")
BLAME = re.compile(r"waited for flights, per frame: ([\d.]+) ms in ([\d.]+) waits for (.*?) \(last at (0x[0-9a-f]+)\).*?not done on the card: (.*)$")
TL = re.compile(r"the timeline begins \(VICTORY_TIMELINE\)")
WORLD = re.compile(r"the first frame of 500 draws or more: frames")
DSTOR = re.compile(r"dstorage a second \(VICTORY_DSTORAGE_LINE\): last [\d.]+ s requests=(\d+) mb_per_s=([\d.]+) busy_workers=([\d.]+) reading_workers=([\d.]+) staging_waits=(\d+) longest_request_ms=([\d.]+) waiting=(\d+)")
ASIDE = re.compile(r"VICTORY_CAPTURE_ASIDE: since the start (\d+) saved frames written by the thread aside, (\d+) on the submitting thread")
NUM = re.compile(r"-?\d+(?:\.\d+)?")


def when(line):
    m = STAMP.match(line)
    return datetime.datetime.fromisoformat(m.group(1)).replace(tzinfo=datetime.timezone.utc).timestamp() if m else None


def numbers(text):
    """The words and numbers of a line's tail: [(label before the number, number)]."""
    out, last = [], 0
    for m in NUM.finditer(text):
        label = text[last:m.start()].strip(" ,;:()")
        out.append((label, float(m.group())))
        last = m.end()
    return out


def med(values):
    return statistics.median(values) if values else float("nan")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("run")
    ap.add_argument("--film-from", type=float, default=10.0)
    ap.add_argument("--film-to", type=float, default=244.0)
    a = ap.parse_args()
    lines = []
    with open(Path(a.run) / "run.log", "rb") as f:
        for raw in f:
            line = ANSI.sub("", raw.decode("utf-8", "replace")).rstrip("\r\n")
            t = when(line)
            if t is not None:
                lines.append((t, line))
    world = next((t for t, l in lines if WORLD.search(l)), None)
    phases = []  # (number, bits, start, end, frames, median, draws)
    prev_end = None
    for t, l in lines:
        m = PHASE.search(l)
        if m:
            n, bits = int(m.group(1)), int(m.group(2))
            start = prev_end if prev_end is not None else t - 8.0
            phases.append(dict(n=n, bits=bits, start=start, end=t, frames=int(m.group(4)), mean=float(m.group(5)),
                               median=float(m.group(6)), p90=float(m.group(7)), draws=int(m.group(8))))
            prev_end = t
    film = lambda t: t - world if world else float("nan")
    print(f"world began {datetime.datetime.fromtimestamp(world, datetime.timezone.utc).isoformat() if world else 'never'}; {len(phases)} phases")

    def phase_of(t, span=1.0):
        for p in phases:
            if p["start"] + 1.0 <= t - span and t <= p["end"]:
                return p
        return None

    # Gates.
    drv = [(t, float(DRIVER.search(l).group(2))) for t, l in lines if DRIVER.search(l)]
    drv_world = [v for t, v in drv if world and a.film_from <= film(t) <= a.film_to]
    print(f"driver background ms a frame, film {a.film_from:.0f}-{a.film_to:.0f} s: median {med(drv_world):.1f}, mean {statistics.fmean(drv_world) if drv_world else float('nan'):.1f}, lines {len(drv_world)}")
    dropped = [(film(t), int(m.group(4)), int(m.group(5)), int(m.group(6))) for t, l in lines if (m := FRAME.search(l)) and world and t >= world]
    print(f"world frame lines {len(dropped)}; with draws dropped without a host pipeline {sum(1 for d in dropped if d[1])}, max {max((d[1] for d in dropped), default=0)}; "
          f"with 'being made' > 0: {sum(1 for d in dropped if d[2])}; indirect dropped max {max((d[3] for d in dropped), default=0)}")
    for t, l in lines:
        if LIB.search(l):
            print("library:", l[l.find("host pipeline library"):])
    for t, l in lines:
        if TL.search(l):
            p = phase_of(t, 0.0)
            print(f"timeline window began at film {film(t):.1f} s, phase {p['n'] if p else '?'} bits {p['bits'] if p else '?'}, {t - p['start'] if p else float('nan'):.2f} s into it")
    aside = [l for t, l in lines if ASIDE.search(l)]
    if aside:
        print("capture aside, last line:", aside[-1][aside[-1].find("VICTORY_CAPTURE_ASIDE"):])

    # Phases in the film part asked.
    inside = [p for p in phases if world and a.film_from <= film(p["start"]) and film(p["end"]) <= a.film_to]
    print(f"\nphases wholly in film {a.film_from:.0f}-{a.film_to:.0f} s: {len(inside)}")
    print(" n bits  film s       frames median   p90  draws")
    for p in inside:
        print(f"{p['n']:3d} {p['bits']:3d}  {film(p['start']):6.1f}-{film(p['end']):6.1f} {p['frames']:5d} {p['median']:6.1f} {p['p90']:6.1f} {p['draws']:6d}")
    by_n = {p["n"]: p for p in inside}
    for bit, name in ((0, "VICTORY_HEAP_NOTES"), (1, "VICTORY_INDIRECT_REPEAT")):
        ratios, per_draw = [], []
        for p in inside:
            if not p["bits"] >> bit & 1:
                continue
            want = p["bits"] & ~(1 << bit)
            before = next((by_n[k] for k in range(p["n"] - 1, p["n"] - 5, -1) if k in by_n and by_n[k]["bits"] == want), None)
            after = next((by_n[k] for k in range(p["n"] + 1, p["n"] + 5) if k in by_n and by_n[k]["bits"] == want), None)
            around = [q for q in (before, after) if q]
            if not around:
                continue
            off = statistics.fmean(q["median"] for q in around)
            ratios.append(p["median"] / off)
            off_d = statistics.fmean(q["median"] / max(q["draws"], 1) for q in around)
            per_draw.append((p["median"] / max(p["draws"], 1)) / off_d)
        lower = sum(1 for r in ratios if r < 1.0)
        print(f"{name}: {len(ratios)} pairs, median ratio on/off {med(ratios):.3f} (geomean {statistics.geometric_mean(ratios) if ratios else float('nan'):.3f}), "
              f"{lower} of {len(ratios)} lower; per draw {med(per_draw):.3f}")
        on = [p["median"] for p in inside if p["bits"] >> bit & 1]
        off = [p["median"] for p in inside if not p["bits"] >> bit & 1]
        print(f"   medians of phase medians: on {med(on):.1f} ms ({len(on)}), off {med(off):.1f} ms ({len(off)})")

    # Lines by setting.
    def by_setting(pattern, side_of):
        groups = defaultdict(list)
        for t, l in lines:
            m = pattern.search(l)
            if not m:
                continue
            p = phase_of(t)
            if not p or p not in inside:
                continue
            groups[side_of(m, p)].append(numbers(m.group(m.lastindex)))
        return groups

    def show(title, groups):
        print(f"\n{title}")
        for key in sorted(groups):
            rows = groups[key]
            labels = [lab for lab, _ in rows[0]]
            cols = list(zip(*[[v for _, v in r] for r in rows if len(r) == len(labels)]))
            print(f"  {key}: {len(rows)} lines (medians)")
            print("   " + "; ".join(f"{lab} {med(c):.2f}" for lab, c in zip(labels, cols)))

    show("indirect cost line, by phase bits (repeat flag in the line)", by_setting(COST, lambda m, p: f"bits {p['bits']} repeat {m.group(1)}"))
    show("host heap lock line, by phase bits", by_setting(LOCKS, lambda m, p: f"bits {p['bits']} notes {m.group(1)}"))
    show("fence sets by the relay, by phase bits", by_setting(FENCES, lambda m, p: f"bits {p['bits']}"))

    # Textures picked by index, per phase: uploads a second and the queue.
    print("\ntextures picked by index, by phase bits: uploads per frame line (difference), waiting (median)")
    tex = [(t, int(m.group(1)), int(m.group(2)), int(m.group(3))) for t, l in lines if (m := TEX.search(l)) and FRAME.search(l)]
    slots = [(t, int(m.group(1))) for t, l in lines if (m := SLOTS.search(l)) and FRAME.search(l)]
    per = defaultdict(lambda: ([], [], [], []))
    for (t0, n0, mb0, _), (t1, n1, mb1, w1) in zip(tex, tex[1:]):
        p = phase_of(t1)
        if p and p in inside and phase_of(t0, 0.0) is p:
            per[p["bits"]][0].append(n1 - n0)
            per[p["bits"]][1].append(mb1 - mb0)
            per[p["bits"]][2].append(w1)
    for (t0, s0), (t1, s1) in zip(slots, slots[1:]):
        p = phase_of(t1)
        if p and p in inside and phase_of(t0, 0.0) is p:
            per[p["bits"]][3].append(s1 - s0)
    for bits in sorted(per):
        up, mb, w, s = per[bits]
        print(f"  bits {bits}: {len(up)} line pairs; uploads {med(up):.0f} ({statistics.fmean(up) if up else 0:.1f} mean), MB {med(mb):.0f}, waiting {med(w):.0f}, placed slots written {med(s):.0f}")

    # Waits for flights: the refusal causes.
    causes, fills = Counter(), defaultdict(lambda: [0.0, 0])
    for t, l in lines:
        m = BLAME.search(l)
        if m and world and t >= world:
            causes[m.group(5)] += 1
            key = (m.group(3), m.group(4), m.group(5))
            fills[key][0] += float(m.group(1))
            fills[key][1] += 1
    print("\nwaits for flights in the world, lines by cause of the card steps' refusal:")
    for c, n in causes.most_common():
        print(f"  {n:5d}  {c}")
    print("  largest by ms-lines (what waited, last address, cause):")
    for key, (ms, n) in sorted(fills.items(), key=lambda kv: -kv[1][0])[:12]:
        print(f"  {ms:8.1f} ms-lines in {n:4d} lines  {key[0]} at {key[1]}: {key[2]}")

    # Streaming: read-bound stretches.
    print("\nstreaming seconds with 5 or more busy workers and under 50 MB/s (film s):")
    slow = [(film(t), float(m.group(2)), float(m.group(3)), int(m.group(7))) for t, l in lines if (m := DSTOR.search(l)) and world and t >= world and float(m.group(3)) >= 5 and float(m.group(2)) < 50]
    run, out = [], []
    for s in slow:
        if run and s[0] - run[-1][0] > 2.5:
            out.append(run)
            run = []
        run.append(s)
    if run:
        out.append(run)
    for r in out:
        print(f"  {r[0][0]:6.1f} to {r[-1][0]:6.1f}: {len(r)} lines, {min(x[1] for x in r):.1f} to {max(x[1] for x in r):.1f} MB/s, waiting up to {max(x[3] for x in r)}")


if __name__ == "__main__":
    main()
