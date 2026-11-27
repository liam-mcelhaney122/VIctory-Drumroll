"""The one-second lines of an A/B run by which switch was on in their second, and the phases' own lines.

    python tools/bench/ab_table.py <log> <seconds a phase> <from s> <to s> <switch> [<switch> ...]

Times are seconds after the first phase began. Only lines whose span lies in one phase are taken
(the first second of a phase is left out). For each switch: the median of the lines of the phases
with it on against those with it off, whatever the other switches were (they are on in half of
each); then the phases' own frame lines as ms a frame and ms per 1,000 draws.
"""
import re
import statistics
import sys
from datetime import datetime

log, seconds, t_from, t_to, switches = sys.argv[1], float(sys.argv[2]), float(sys.argv[3]), float(sys.argv[4]), sys.argv[5:]
ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
F = r"([\d.]+)"
# name: (pattern, labels (None: left out), the seconds a line covers)
PATS = {
    "work": (
        re.compile(rf"submissions prepared by a thread of ours, per frame \(VICTORY_ASYNC_SUBMIT\): {F} in .*?that thread worked {F} ms; threads of the title waited {F} ms for room in the line, {F} ms at presents"),
        ["submissions a frame", "the submitting thread's work ms", None, "the title waited at presents ms"],
        1.0,
    ),
    "prep": (
        re.compile(
            rf"preparing per frame, the submitting thread: {F} ms asking the write watch \({F} of them finding what to ask\), {F} putting the title's bytes under flights' writes, "
            rf"{F} in the lists' steps \(refreshes {F} in (\d+) flushes of (\d+), (\d+) of them known to copy nothing, (\d+) on several threads, {F} one at a time in (\d+) before "
            rf"shader writes; copies and fills {F}, the refreshes before copies among them\), {F} snapshots, {F} for copies in the card's memory, {F} sending the lists.*?"
            rf"ahead of these {F} waiting for the submission lock, {F} planning steps done on the card, {F} waiting for flights, {F} the heaps' records"
        ),
        ["asking ms", "  finding what to ask", "under flights' writes ms", "the lists' steps ms", "  refreshes ms", None, "  refreshes in flushes", "  known to copy nothing", None, None, None,
         "  copies and fills ms", None, "copies in the card's memory ms", "sending ms", None, "planning card steps ms", "waiting for flights ms", "heaps' records ms"],
        1.0,
    ),
    "ask": (
        re.compile(
            rf"asking about title memory per frame, all threads: (\d+) kernel askings over (\d+) MB \({F} ms, (\d+) pages of 4 KiB found written, (\d+) askings refused\).*?"
            rf"view ranges: (\d+) answered by their bits, (\d+) by the guards whole, (\d+) block by block; (\d+) blocks made read-only, (\d+) opened by ourselves; "
            rf"{F} ms waiting for the guards, {F} ms changing protections"
        ),
        ["kernel askings", "  MB asked", "  ms in them (all threads)", "  pages found written", "  askings refused", "view ranges answered by their bits", None, "  block by block",
         "blocks made read-only", None, "ms waiting for the guards (all threads)", "ms changing protections (all threads)"],
        1.0,
    ),
    "port1": (re.compile(rf"renderer port 1 .*?per frame on the CPU: (\d+) fills read out of them \({F} KB\)"), ["fills at submission out of port-1 memory", "  their KB"], 1.0),
    "early": (re.compile(rf"VICTORY_ALLOC_FILLS\) per frame: (\d+) fills of {F} KB"), ["fills done when recorded", "  their KB"], 1.0),
    "cut": (re.compile(rf"VICTORY_ASK_CUT\) per frame: (\d+) refresh ranges cut, {F} MB not asked about"), ["refresh ranges cut from askings", "  MB not asked about"], 1.0),
    "heap": (re.compile(rf"VICTORY_ALLOC_HEAP\): {F} askings a frame, {F} MB of blocks"), ["heap askings answered from the records", "  MB of blocks named an asking"], 1.0),
    "thin": (re.compile(rf"list calls translated by threads of ours per frame \(VICTORY_THIN\): (\d+) in {F} ms"), ["list calls translated", "  ms a frame, threads summed"], 1.0),
    "copies": (re.compile(r"copies per frame: .*?; (\d+) page faults; .*?; (\d+) guard faults;"), ["page faults a frame", "guard faults a frame"], 5.0),
    "frame": (re.compile(rf"victory_gpu::host: {F} fps, {F} ms/frame .*?, (\d+) draws/frame"), [None, "ms a frame (frame line)", "draws a frame"], 5.0),
}


def when(line):
    m = STAMP.match(line)
    return datetime.fromisoformat(m.group(1)).timestamp() if m else None


phases, seen = [], {name: [] for name in PATS}
for raw in open(log, encoding="utf-8", errors="replace"):
    line = ANSI.sub("", raw)
    t = when(line)
    if t is None:
        continue
    m = re.search(r"A/B phase (\d+) bits (\d+) on \[(.*?)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+), (\d+) draws a frame", line)
    if m:
        phases.append((t, int(m.group(1)), int(m.group(2)), int(m.group(4)), float(m.group(5)), float(m.group(6)), float(m.group(7)), int(m.group(8))))
        continue
    for name, (pat, _, _) in PATS.items():
        m = pat.search(line)
        if m:
            seen[name].append((t, [float(x) for x in m.groups()]))
            break
if not phases:
    sys.exit("no A/B phase lines")
start = phases[0][0] - seconds * (phases[0][1] + 1)
n_sw = len(switches)
short = [s.replace("VICTORY_", "") for s in switches]


def title(bits):
    return " + ".join(s for n, s in enumerate(short) if bits >> n & 1) or "off"


def grouped(name):
    """The lines of `name` by the bits of the phase they lie in."""
    span = PATS[name][2]
    groups = {}
    for t, values in seen[name]:
        end, begin = t - start, t - start - span
        if begin < t_from or end > t_to:
            continue
        pa, pe = int(begin / seconds), int((end - 0.01) / seconds)
        # The line's span lies in one phase, and (for one-second lines) not in its first second.
        if pa != pe or (span <= 1.0 and begin - pa * seconds < 1.0):
            continue
        groups.setdefault(pa % (1 << n_sw), []).append(values)
    return groups


print(f"first phase began {datetime.fromtimestamp(start).isoformat()}; lines between {t_from:.0f} and {t_to:.0f} s after it")
for n, switch in enumerate(short):
    print(f"\n### {switch}: off against on (medians of the lines; the other switches on in half of each)\n")
    print("| per frame | off | on | lines |")
    print("|---|---|---|---|")
    for name, (_, labels, _) in PATS.items():
        groups = grouped(name)
        off = [v for bits, rows in groups.items() if not bits >> n & 1 for v in rows]
        on = [v for bits, rows in groups.items() if bits >> n & 1 for v in rows]
        if not off or not on:
            continue
        for i, label in enumerate(labels):
            if label is None:
                continue
            print(f"| {label} | {statistics.median(r[i] for r in off):.1f} | {statistics.median(r[i] for r in on):.1f} | {len(off)} / {len(on)} |")

print("\n### every combination (medians of the one-second lines)\n")
for name in ("work", "prep", "ask"):
    groups = grouped(name)
    if not groups:
        continue
    order = sorted(groups)
    print("| per frame | " + " | ".join(f"{title(b)} ({len(groups[b])})" for b in order) + " |")
    print("|---|" + "---|" * len(order))
    for i, label in enumerate(PATS[name][1]):
        if label is None:
            continue
        print(f"| {label} | " + " | ".join(f"{statistics.median(r[i] for r in groups[b]):.1f}" for b in order) + " |")
    print()

rows = []
for t, number, bits, frames, mean, median, p90, draws in phases:
    at = t - start
    if at - seconds < t_from or at > t_to or frames < 20 or draws < 600:
        continue
    rows.append((bits, median, mean, draws, 1000.0 * median / max(draws, 1)))
print("### the phases' own lines (medians over phases)\n")
print("| switch | phases off / on | median ms a frame off | on | ms per 1,000 draws off | on | draws a frame off | on |")
print("|---|---|---|---|---|---|---|---|")
for n, switch in enumerate(short):
    off = [r for r in rows if not r[0] >> n & 1]
    on = [r for r in rows if r[0] >> n & 1]
    if off and on:
        m = lambda part, i: statistics.median(r[i] for r in part)
        print(f"| {switch} | {len(off)} / {len(on)} | {m(off, 1):.1f} | {m(on, 1):.1f} | {m(off, 4):.1f} | {m(on, 4):.1f} | {m(off, 3):.0f} | {m(on, 3):.0f} |")
print("\nphase by phase (number, on, frames, median ms, draws):")
for t, number, bits, frames, mean, median, p90, draws in phases:
    print(f"  {number:3d} {title(bits):40s} {frames:4d} {median:6.1f} {draws:5d}  ends {t - start:5.0f} s")
