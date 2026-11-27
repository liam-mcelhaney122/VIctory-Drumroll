"""A switch's effect with the film held: this run's one-second lines minus another run's at the same film time.

    python tools/bench/ab_film.py <A/B log> <baseline log> <seconds a phase> <switch> [<switch> ...]

Film time is seconds since the first frame line with 600 draws or more. For each second of the A/B
run between 12 and 165 s of film, each figure minus the median of the baseline run's lines within
3 s of the same film time; then, per switch, the median of those differences with it on and with it
off, and on minus off. The baseline run has no switch on, so what the film does cancels and what a
switch does remains (plus what differs between the two runs as a whole, which is in both columns).
"""
import re
import statistics
import sys
from datetime import datetime

ab_log, base_log, seconds, switches = sys.argv[1], sys.argv[2], float(sys.argv[3]), sys.argv[4:]
ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
F = r"([\d.]+)"
FRAME = re.compile(r"victory_gpu::host: [\d.]+ fps, [\d.]+ ms/frame .*?, (\d+) draws/frame")
PATS = {
    "work": (re.compile(rf"per frame \(VICTORY_ASYNC_SUBMIT\): {F} in .*?that thread worked {F} ms; threads of the title waited {F} ms for room in the line, {F} ms at presents"),
             [None, "the submitting thread's work, ms", None, "the title waited at presents, ms"]),
    "prep": (re.compile(
        rf"preparing per frame, the submitting thread: {F} ms asking the write watch \({F} of them finding what to ask\), {F} putting the title's bytes under flights' writes, "
        rf"{F} in the lists' steps \(refreshes {F} in (\d+) flushes of (\d+), (\d+) of them known to copy nothing, (\d+) on several threads, {F} one at a time in (\d+) before "
        rf"shader writes; copies and fills {F}, the refreshes before copies among them\), {F} snapshots, {F} for copies in the card's memory, {F} sending the lists.*?"
        rf"ahead of these {F} waiting for the submission lock, {F} planning steps done on the card"),
        ["  asking the write watch, ms", None, None, "  the lists' steps, ms", "    refreshes, ms", None, None, None, None, None, None, "    copies and fills, ms", None,
         "  copies in the card's memory, ms", None, None, "  planning card steps, ms"]),
    "ask": (re.compile(
        rf"asking about title memory per frame, all threads: (\d+) kernel askings over (\d+) MB \({F} ms, (\d+) pages of 4 KiB found written, (\d+) askings refused\).*?"
        rf"(\d+) blocks made read-only, (\d+) opened by ourselves; {F} ms waiting for the guards, {F} ms changing protections"),
        [None, "MB in kernel askings", None, None, "kernel askings refused", "blocks made read-only", None, "ms waiting for the guards (all threads)", "ms changing protections (all threads)"]),
    "thin": (re.compile(rf"list calls translated by threads of ours per frame \(VICTORY_THIN\): (\d+) in {F} ms"), [None, "list calls translated, ms summed over threads"]),
}


def read(path):
    world, phases, rows = None, [], {}
    for raw in open(path, encoding="utf-8", errors="replace"):
        line = ANSI.sub("", raw)
        m = STAMP.match(line)
        if not m:
            continue
        t = datetime.fromisoformat(m.group(1)).timestamp()
        p = re.search(r"A/B phase (\d+) bits (\d+)", line)
        if p:
            phases.append((t, int(p.group(1))))
            continue
        if world is None:
            f = FRAME.search(line)
            if f and int(f.group(1)) >= 600:
                world = t
        for pat, labels in PATS.values():
            mm = pat.search(line)
            if mm:
                for label, value in zip(labels, mm.groups()):
                    if label is not None:
                        rows.setdefault(label, []).append((t, float(value)))
                break
    return world, phases, rows


world, phases, mine = read(ab_log)
base_world, _, base = read(base_log)
start = phases[0][0] - seconds * (phases[0][1] + 1)
short = [s.replace("VICTORY_", "") for s in switches]
print(f"film time 12 to 165 s; the A/B run entered the world {world - start:.1f} s after its first phase began\n")
print("| per frame, this run minus the other at the same film time | " + " | ".join(f"{s}: off | on | on - off" for s in short) + " |")
print("|---|" + "---|---|---|" * len(short))
for labels in (l for _, l in PATS.values()):
    for label in labels:
        if label is None or label not in mine or label not in base:
            continue
        there = sorted((t - base_world, v) for t, v in base[label])
        diffs = []
        for t, v in mine[label]:
            film, end, begin = t - world, t - start, t - start - 1.0
            pa, pe = int(begin / seconds), int((end - 0.01) / seconds)
            if not 12 <= film <= 165 or pa != pe or begin - pa * seconds < 1.0:
                continue
            near = [b for bt, b in there if abs(bt - film) <= 3.0]
            if near:
                diffs.append((pa % (1 << len(switches)), v - statistics.median(near)))
        cells = []
        for k in range(len(switches)):
            off = [d for bits, d in diffs if not bits >> k & 1]
            on = [d for bits, d in diffs if bits >> k & 1]
            if off and on:
                a, b = statistics.median(off), statistics.median(on)
                cells.append(f"{a:+.1f} | {b:+.1f} | {b - a:+.1f}")
            else:
                cells.append("| |")
        print(f"| {label} | " + " | ".join(cells) + " |")
