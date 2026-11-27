"""What each switch of an A/B run does to the submitting thread's one-second lines, with the scene held.

    python tools/bench/ab_fit.py <log> <seconds a phase> <from s> <to s> <switch> [<switch> ...]

Every second's lines (the submitting thread's work, its parts, the askings, the list calls
translated) are joined; each figure is fitted by least squares on the switches (0 or 1) and on two
measures of how much the title drew and streamed in that second: list calls translated, refreshes in
the flushes and pages the watch found written, all per frame. The coefficient of a switch is what it adds to the figure in ms a frame
(or in the figure's own unit) with the scene held; its standard error follows. Seconds that
straddle two phases and the first second of a phase are left out.
"""
import re
import sys
from datetime import datetime

import numpy as np

log, seconds, t_from, t_to, switches = sys.argv[1], float(sys.argv[2]), float(sys.argv[3]), float(sys.argv[4]), sys.argv[5:]
ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
F = r"([\d.]+)"
PATS = {
    "work": (re.compile(rf"per frame \(VICTORY_ASYNC_SUBMIT\): {F} in .*?that thread worked {F} ms; threads of the title waited {F} ms for room in the line, {F} ms at presents"),
             ["subs", "work", None, "present"]),
    "prep": (re.compile(
        rf"preparing per frame, the submitting thread: {F} ms asking the write watch \({F} of them finding what to ask\), {F} putting the title's bytes under flights' writes, "
        rf"{F} in the lists' steps \(refreshes {F} in (\d+) flushes of (\d+), (\d+) of them known to copy nothing, (\d+) on several threads, {F} one at a time in (\d+) before "
        rf"shader writes; copies and fills {F}, the refreshes before copies among them\), {F} snapshots, {F} for copies in the card's memory, {F} sending the lists.*?"
        rf"ahead of these {F} waiting for the submission lock, {F} planning steps done on the card, {F} waiting for flights, {F} the heaps' records"),
        ["ask", None, "under", "steps", "refresh", None, "refreshes", None, None, None, None, "fills", None, "cardc", "send", None, "plan", "flights", None]),
    "ask": (re.compile(
        rf"asking about title memory per frame, all threads: (\d+) kernel askings over (\d+) MB \({F} ms, (\d+) pages of 4 KiB found written, (\d+) askings refused\).*?"
        rf"(\d+) blocks made read-only, (\d+) opened by ourselves; {F} ms waiting for the guards, {F} ms changing protections"),
        [None, "asked_mb", "kernel_ms", "written", "refused", "protected", None, "guard_wait", "protect_ms"]),
    "thin": (re.compile(rf"list calls translated by threads of ours per frame \(VICTORY_THIN\): (\d+) in {F} ms"), ["calls", "thin_ms"]),
}
NAMES = {
    "work": "the submitting thread's work, ms", "ask": "  asking the write watch, ms", "under": "  under flights' writes, ms", "steps": "  the lists' steps, ms",
    "refresh": "    refreshes, ms", "fills": "    copies and fills, ms", "cardc": "  copies in the card's memory, ms", "send": "  sending, ms", "plan": "  planning card steps, ms",
    "flights": "  waiting for flights, ms", "present": "the title waited at presents, ms", "thin_ms": "list calls translated, ms summed over threads",
    "asked_mb": "MB in kernel askings (all threads)", "kernel_ms": "ms in kernel askings (all threads)", "refused": "kernel askings refused", "protected": "blocks made read-only",
    "guard_wait": "ms waiting for the guards (all threads)", "protect_ms": "ms changing protections (all threads)",
}


def when(line):
    m = STAMP.match(line)
    return datetime.fromisoformat(m.group(1)).timestamp() if m else None


phases, seconds_seen = [], {}
for raw in open(log, encoding="utf-8", errors="replace"):
    line = ANSI.sub("", raw)
    t = when(line)
    if t is None:
        continue
    m = re.search(r"A/B phase (\d+) bits (\d+)", line)
    if m:
        phases.append((t, int(m.group(1))))
        continue
    for name, (pat, labels) in PATS.items():
        m = pat.search(line)
        if m:
            # The lines of one second come within a few milliseconds of one another.
            row = seconds_seen.setdefault(round(t * 4) / 4, {})
            for label, value in zip(labels, m.groups()):
                if label is not None:
                    row[label] = float(value)
            break
start = phases[0][0] - seconds * (phases[0][1] + 1)
n_sw = len(switches)
rows = []
for t, row in sorted(seconds_seen.items()):
    end, begin = t - start, t - start - 1.0
    if begin < t_from or end > t_to or not {"work", "ask", "calls", "refreshes"} <= row.keys():
        continue
    pa, pe = int(begin / seconds), int((end - 0.01) / seconds)
    if pa != pe or begin - pa * seconds < 1.0:
        continue
    row["bits"] = pa % (1 << n_sw)
    rows.append(row)
print(f"{len(rows)} seconds between {t_from:.0f} and {t_to:.0f} s; each figure = a + sum of switches + b * list calls + c * refreshes in the flushes + d * pages found written\n")
short = [s.replace("VICTORY_", "") for s in switches]
X = np.array([[1.0] + [float(r["bits"] >> k & 1) for k in range(n_sw)] + [r["calls"] / 1000.0, r["refreshes"] / 1000.0, r["written"] / 1000.0] for r in rows])
print("| per frame | median, all | " + " | ".join(f"{s}: adds (+- s.e.)" for s in short) + " |")
print("|---|---|" + "---|" * n_sw)
for key, name in NAMES.items():
    if not all(key in r for r in rows):
        continue
    y = np.array([r[key] for r in rows])
    beta, *_ = np.linalg.lstsq(X, y, rcond=None)
    resid = y - X @ beta
    sigma2 = resid @ resid / max(len(y) - X.shape[1], 1)
    se = np.sqrt(np.diag(sigma2 * np.linalg.inv(X.T @ X)))
    print(f"| {name} | {np.median(y):.1f} | " + " | ".join(f"{beta[1 + k]:+.2f} (+- {se[1 + k]:.2f})" for k in range(n_sw)) + " |")
