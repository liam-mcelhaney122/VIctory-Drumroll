"""Sort a run's once-a-second lines by VICTORY_AB phase (or take the whole world part of a run
without phases) and print, per set of switches, the medians over its phases and each "on" phase
against the mean of the "off" phases around it.

    python phases_rl.py <run folder> [--from <seconds in the world>] [--whole]

Reads only. The figures are the ones the root-layout runs are judged by.
"""
import argparse
import datetime
import re
import statistics
import sys
from pathlib import Path

ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
PHASE = re.compile(r"A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+), (\d+) draws a frame")
N = r"([\d.]+)"

LINES = [
    ("list calls translated by threads of ours per frame", [
        ("calls", r"\): (\d+) in "),
        ("lists_ms", r" in ([\d.]+) ms \(all threads\)"),
    ]),
    ("descriptor tables per frame:", [
        ("tab_asked", r": (\d+) tables made afresh asked"),
        ("tab_again", r", (\d+) of them the list's own again"),
        ("tab_made", r", (\d+) made \("),
        ("tab_cbv", r"made \((\d+) holding a constant buffer\)"),
        ("tab_slots", r"with (\d+) slots"),
        ("view_tabs", r"; (\d+) root views bound as tables"),
    ]),
    ("renderer port 1 (VICTORY_PORT_CONSTANTS=1)", [
        ("p1_fills", r"on the CPU: (\d+) fills read out of them"),
        ("p1_fill_kb", r"fills read out of them \(([\d.]+) KB\)"),
    ]),
    ("preparing per frame, the submitting thread", [
        ("s_ask", r": " + N + r" ms asking the write watch"),
        ("s_under", r", " + N + r" putting the title's bytes under"),
        ("s_steps", r", " + N + r" in the lists' steps"),
        ("s_refresh", r"\(refreshes " + N + r" in"),
        ("s_fills", r"copies and fills " + N + r","),
        ("s_snap", r", " + N + r" snapshots"),
        ("s_cardcopy", r", " + N + r" for copies in the card's memory"),
        ("s_send", r", " + N + r" sending the lists"),
        ("s_lock", r"ahead of these " + N + r" waiting for the submission lock"),
        ("s_plan", r", " + N + r" planning steps done on the card"),
        ("s_flights", r", " + N + r" waiting for flights"),
        ("s_records", r", " + N + r" the heaps' records and what is swept"),
        ("s_endrec", r"at the end " + N + r" waiting for the heaps' records"),
    ]),
    ("the card's clock per frame", [
        ("card_idle", r"nothing of ours queued " + N + r" ms"),
        ("card_busy_pct", r"about (\d+)% busy"),
        ("card_wait", r"stood waiting for the card " + N + r" ms"),
    ]),
    ("root arguments per frame", [
        ("title_sets", r"\): (\d+) set by the title"),
        ("h_const", r"host calls in binds (\d+) constants"),
        ("h_words", r"constants \((\d+) of them our host words\)"),
        ("h_views", r", (\d+) views and one-view tables"),
        ("h_tabviews", r"tables \((\d+) of them tables' constant buffers"),
        ("h_inplace", r", (\d+) of those at the title's bytes in place"),
        ("h_owned", r", (\d+) in the owned buffer\)"),
        ("h_sigs", r", (\d+) root signatures;"),
        ("unchanged", r"; (\d+) left out as unchanged"),
        ("binds_fixed", r"binds (\d+) with fixed layouts"),
        ("binds_pipe", r", (\d+) with per-pipeline ones"),
    ]),
    ("constants as root views per frame", [
        ("rc_bound", r": (\d+) bound by draws"),
        ("rc_again", r", (\d+) of them a copy the list had already"),
        ("rc_copies", r"\((\d+) copies made"),
        ("rc_kb", r"copies made, ([\d.]+) KB"),
        ("rc_missing", r", ([\d.]+) with no constant buffer there"),
        ("rc_short", r", ([\d.]+) read past the buffer's size"),
        ("rc_rest", r", ([\d.]+) through a table of views"),
        ("rc_placed", r", (\d+) where the card has the bytes"),
    ]),
    ("fills out of the title's frame blocks done when recorded", [
        ("alloc_fills", r"per frame: (\d+) fills of"),
        ("alloc_kb", r"fills of ([\d.]+) KB"),
    ]),
    ("host state given to lists per frame", [
        ("ss_const", r"root constants (\d+) \("),
        ("ss_views", r"title root views (\d+) \("),
        ("ss_ours", r"root views of ours (\d+) \("),
    ]),
    ("draws/frame, dropped", [
        ("prep_ms", r"\(" + N + r" preparing"),
        ("copies_ms", r"preparing: copies " + N + r" ms"),
        ("copies_mb", r"preparing: copies [\d.]+ ms " + N + r" MB"),
    ]),
    ("constants in place per frame", [
        ("cp_bound", r"\): (\d+) views bound in the buffer"),
        ("cp_binds", r"left as copies: (\d+) binds"),
        ("cp_copies", r"binds, (\d+) copies made"),
        ("cp_kb", r"copies made, " + N + r" KB copied"),
        ("cp_read_kb", r"KB copied, " + N + r" KB of them read"),
    ]),
]
SUBMIT = ["s_ask", "s_under", "s_steps", "s_snap", "s_cardcopy", "s_send", "s_lock", "s_plan", "s_flights", "s_records", "s_endrec"]


def stamp(text):
    m = STAMP.match(text)
    if not m:
        return None
    t = datetime.datetime.strptime(m.group(1)[:26], "%Y-%m-%dT%H:%M:%S.%f")
    return t.replace(tzinfo=datetime.timezone.utc).timestamp()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("run")
    ap.add_argument("--from", dest="start", type=float, default=0.0)
    ap.add_argument("--draws", type=int, default=500)
    ap.add_argument("--show", action="store_true", help="every phase's row")
    a = ap.parse_args()
    run = Path(a.run)
    phases, lines = [], []
    with open(run / "run.log", encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            text = ANSI.sub("", raw)
            at = stamp(text)
            if at is None:
                continue
            m = PHASE.search(text)
            if m:
                phases.append((at, int(m.group(1)), int(m.group(2)), m.group(3), int(m.group(4)), float(m.group(5)), float(m.group(6)), float(m.group(7)), int(m.group(8))))
                continue
            for mark, figures in LINES:
                if mark in text:
                    got = {}
                    for figure, pattern in figures:
                        f = re.search(pattern, text)
                        if f:
                            got[figure] = float(f.group(1))
                    lines.append((at, got))
                    break
    if not phases:
        print("no A/B phases in the log")
        return 1
    world = next((p for p in phases if p[8] >= a.draws), None)
    if world is None:
        print("no phase in the world")
        return 1
    first = world[0]
    rows = []
    for i, p in enumerate(phases):
        end, number, bits, names, frames, mean, median, p90, draws = p
        begin = phases[i - 1][0] if i else end - 8.0
        if draws < a.draws or end - first < a.start:
            continue
        got = {}
        for at, figures in lines:
            if begin + 1.2 <= at <= end + 0.2:
                for k, v in figures.items():
                    got.setdefault(k, []).append(v)
        row = {"phase": number, "bits": bits, "names": names, "frames": frames, "mean_ms": mean, "median_ms": median, "p90_ms": p90, "draws": draws, "end": end - first}
        for k, v in got.items():
            row[k] = statistics.mean(v)
        if all(k in row for k in SUBMIT):
            row["submit_ms"] = sum(row[k] for k in SUBMIT)
        if "h_const" in row:
            row["h_calls"] = row["h_const"] + row.get("h_views", 0.0) + row.get("h_sigs", 0.0)
        if row.get("calls"):
            k = 1000.0 / row["calls"]
            row["frame/kcall"] = row["mean_ms"] * k
            row["lists_us/call"] = row.get("lists_ms", 0.0) * k
            for name in ("submit_ms", "s_steps", "s_fills", "tab_made", "p1_fills", "alloc_fills", "h_calls", "h_views", "h_const", "title_sets"):
                if name in row:
                    row[name + "/kcall"] = row[name] * k
        rows.append(row)
    keys = []
    for r in rows:
        for k in r:
            if k not in keys and k not in ("phase", "bits", "names", "end"):
                keys.append(k)
    if a.show:
        for r in rows:
            print(f"phase {r['phase']} at {r['end']:.0f} s bits {r['bits']}: " + ", ".join(f"{k} {r[k]:.1f}" for k in keys if k in r))
        print()
    sets = sorted({r["bits"] for r in rows})
    names = {r["bits"]: r["names"] for r in rows}
    print("medians over the phases of each set of switches:")
    for k in keys:
        cells = []
        for bits in sets:
            mine = [r[k] for r in rows if r["bits"] == bits and k in r]
            cells.append(f"{statistics.median(mine):10.2f}" if mine else "         -")
        print(f"  {k:14s} " + " ".join(cells))
    print("  sets: " + "; ".join(f"bits {b} [{names[b]}] {sum(1 for r in rows if r['bits'] == b)} phases" for b in sets))
    base = sets[0]
    for bits in sets[1:]:
        print()
        print(f"bits {bits} [{names[bits]}] against bits {base} around it (by pairs, a phase and the mean of its two neighbours of the other set: over those pairs the neighbours' mean, the phases' mean and the mean difference; then the median difference, the median ratio, and how many phases lower):")
        for k in keys:
            diffs, ratios, refs, vals = [], [], [], []
            for i, r in enumerate(rows):
                if r["bits"] != bits or k not in r:
                    continue
                before = next((q for q in reversed(rows[:i]) if q["bits"] == base), None)
                after = next((q for q in rows[i + 1:] if q["bits"] == base), None)
                around = [q for q in (before, after) if q is not None and k in q]
                if len(around) < 2:
                    continue
                ref = statistics.mean(q[k] for q in around)
                diffs.append(r[k] - ref)
                refs.append(ref)
                vals.append(r[k])
                if ref:
                    ratios.append(r[k] / ref)
            if diffs:
                ratio = f"{statistics.median(ratios):.3f}" if ratios else "-"
                # (The two medians are over the same pairs: the same stretches of the film.)
                print(f"  {k:18s} {statistics.mean(refs):10.2f} {statistics.mean(vals):10.2f} {statistics.mean(diffs):+10.2f}   median {statistics.median(diffs):+10.2f}  ratio {ratio}  ({sum(1 for d in diffs if d < 0)} of {len(diffs)} lower)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
