"""Reads the run combined5's log: gates, A/B phases and pairs, the bind split line, the indirect
cost line and the list threads' line by phase setting, the shortcut's check, the census, the
streaming lag. Reads only; prints text.

    python -I ab5.py <run folder> [--quiet-ms 10] [--exclude-phases 7,12,29] [--film-from 113 --film-to 153]

Phases: `VICTORY_AB=8,VICTORY_BIND_SAME`: bit 0 the shortcut (ab.rs). A once-a-second line belongs
to phase k when the second before it lies wholly inside the phase and not in its first second.
Pairs: each on phase against the mean of the nearest off phase before and after; only phases
whose driver lines are all at or under --quiet-ms ms a frame, not in --exclude-phases (the census
windows' phases), inside the world. Medians "over quiet phases" are medians of per-phase medians
of the once-a-second lines, over the phases kept, by bit; --film-from/--film-to narrow them to a
film stretch as well.
"""
import argparse
import datetime
import re
import statistics
from collections import defaultdict
from pathlib import Path

import importlib.util

_spec = importlib.util.spec_from_file_location("ab4", Path(__file__).resolve().parent / "ab4.py")
ab4 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(ab4)

SPLIT = re.compile(r"binds per frame by part, all threads \(VICTORY_BIND_SPLIT=1; ms a frame; VICTORY_BIND_SAME now (on|off), check every (\d+)\): (.*)$")
KIND = re.compile(r"(indirect|direct draws|direct dispatches): ([\d.]+) ms in ([\d.]+) binds \(([\d.]+) us each\):(.*?) \| counts:(.*)$")
PARTS = ["early textures", "heaps", "signature and pipeline", "tables", "memory by address", "words", "tables' constant views",
         "root views", "root UAVs", "vertex buffers", "index buffer", "targets", "the heap pass"]
COUNTS = ["failed", "heap sets", "root signatures set", "kept (signatures)", "pipelines set", "kept (pipelines)", "stages with tables",
          "able to be taken again", "same inputs, nothing changed", "same inputs, the list changed", "other inputs", "taken again", "checked",
          "check differences", "checked walks with entry work", "root constant sets", "same values", "root view sets", "same address",
          "compute root sets", "vertex buffer sets", "same views", "index buffer sets", "same view", "binds whose targets moved the epoch"]
CHECKWARN = re.compile(r"VICTORY_BIND_SAME_CHECK: a stage's tables taken again would have differed")
COST = re.compile(r"indirect executions per frame, list threads together \(VICTORY_INDIRECT_COSTS=1; VICTORY_INDIRECT_REPEAT now \w+\): all calls ([\d.]+) ms \(([\d.]+) calls, ([\d.]+) us each\): checks ([\d.]+) clamp ([\d.]+) bind ([\d.]+) the host's ExecuteIndirect ([\d.]+) after ([\d.]+)")
THIN = re.compile(r"list calls translated by threads of ours per frame \(VICTORY_THIN\): (\d+) in ([\d.]+) ms \(all threads\)")


def split_kinds(text):
    """{kind: (ms, binds, us, {part: ms}, [counts])} of one split line's text."""
    out = {}
    for piece in text.split("; "):
        m = KIND.match(piece.strip())
        if not m:
            continue
        nums = [float(x) for x in re.findall(r"-?\d+(?:\.\d+)?", m.group(5))]
        # part names hold no digits except none; the numbers come one a part, in order
        parts = dict(zip(PARTS, nums)) if len(nums) == len(PARTS) else {}
        counts = [float(x) for x in re.findall(r" (-?\d+(?:\.\d+)?)(?:,|$)", m.group(6))]
        out[m.group(1)] = (float(m.group(2)), float(m.group(3)), float(m.group(4)), parts, counts)
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("run")
    ap.add_argument("--quiet-ms", type=float, default=10.0)
    ap.add_argument("--exclude-phases", default="")
    ap.add_argument("--film-from", type=float, default=-1e9)
    ap.add_argument("--film-to", type=float, default=1e9)
    a = ap.parse_args()
    exclude = {int(x) for x in a.exclude_phases.split(",") if x.strip()}
    lines = []
    with open(Path(a.run) / "run.log", "rb") as fh:
        for raw in fh:
            line = ab4.ANSI.sub("", raw.decode("utf-8", "replace")).rstrip("\r\n")
            t = ab4.when(line)
            if t is not None:
                lines.append((t, line))
    first_t = lines[0][0] if lines else 0.0
    world = next((t for t, l in lines if ab4.WORLD.search(l)), None)
    film = lambda t: t - world if world else float("nan")
    phases, prev_end = [], None
    for t, l in lines:
        if m := ab4.PHASE.search(l):
            start = prev_end if prev_end is not None else t - 8.0
            phases.append(dict(n=int(m.group(1)), bits=int(m.group(2)), start=start, end=t, frames=int(m.group(4)),
                               median=float(m.group(6)), p90=float(m.group(7)), draws=int(m.group(8))))
            prev_end = t
    print(f"log from {datetime.datetime.fromtimestamp(first_t, datetime.timezone.utc).isoformat()}; world began "
          f"{datetime.datetime.fromtimestamp(world, datetime.timezone.utc).isoformat() if world else 'never'}; {len(phases)} phases")
    if phases:
        print(f"first phase begins (first present) {datetime.datetime.fromtimestamp(phases[0]['start'], datetime.timezone.utc).isoformat()}; "
              f"world {world - phases[0]['start'] if world else float('nan'):.1f} s after it")

    def phase_of(t, span=1.0):
        for p in phases:
            if p["start"] + 1.0 <= t - span and t <= p["end"]:
                return p
        return None

    drv = [(t, float(m.group(2))) for t, l in lines if (m := ab4.DRIVER.search(l))]
    for p in phases:
        vals = [v for t, v in drv if p["start"] <= t <= p["end"]]
        p["driver"] = max(vals) if vals else None
        p["quiet"] = bool(vals) and max(vals) <= a.quiet_ms
    print(f"\ndriver background ms a frame by film stretch (quiet at or under {a.quiet_ms} ms):")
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
    frames = [(film(t), int(m.group(4)), int(m.group(5))) for t, l in lines if (m := ab4.FRAME.search(l)) and world and t >= world]
    print(f"\nworld frame lines {len(frames)}; with 'being made' > 0: {sum(1 for f in frames if f[2])} (max {max((f[2] for f in frames), default=0)}); "
          f"with any draw dropped without a host pipeline: {sum(1 for f in frames if f[1])}")
    libc = [l for t, l in lines if ab4.LIBC.search(l)]
    if libc:
        print("library counts, last line:", libc[-1][libc[-1].find("victory_gpu"):])
    for t, l in lines:
        if ab4.LIBSAVED.search(l):
            print("library saved:", l[l.find("host pipeline library"):])
    cr = [l for t, l in lines if ab4.CREATION.search(l)]
    if cr:
        print("creation line, last:", cr[-1][cr[-1].find("title pipelines"):])
    lost = [l for t, l in lines if re.search(r"device (was )?(removed|lost)|DEVICE_REMOVED|DXGI_ERROR_DEVICE", l)]
    print(f"device-loss lines: {len(lost)}" + (f"; first: {lost[0][:300]}" if lost else ""))
    for t, l in lines:
        if ab4.TL.search(l):
            p = phase_of(t, 0.0)
            print(f"timeline window began at film {film(t):.1f} s, process {t - first_t:.1f} s, phase {p['n'] if p else '?'} bits {p['bits'] if p else '?'}, "
                  f"{t - p['start'] if p else float('nan'):.2f} s into it")
    print("\nread census / sites lines (film s, phase):")
    for t, l in lines:
        if ab4.CENSUS.search(l) and ("census" in l.lower() or "over the window" in l or "are guarded" in l):
            p = phase_of(t, 0.0)
            i = l.find(" INFO ") + 6 if " INFO " in l else l.find(" WARN ") + 6
            print(f"  {film(t):7.1f} p{p['n'] if p else '?'}: {l[i:]}")

    print("\nphases (driver max ms a frame; * = quiet, x = excluded):")
    print("  n bits film s          frames median   p90  draws driver")
    for p in phases:
        mark = ("x" if p["n"] in exclude else "") + ("*" if p["quiet"] else "")
        print(f"{p['n']:3d} {p['bits']:3d}  {film(p['start']):6.1f}-{film(p['end']):6.1f} {p['frames']:6d} {p['median']:6.1f} {p['p90']:6.1f} {p['draws']:6d} "
              f"{p['driver'] if p['driver'] is not None else float('nan'):6.1f} {mark}")
    use = [p for p in phases if p["quiet"] and p["n"] not in exclude and world and p["start"] >= world
           and a.film_from <= film(p["start"]) and film(p["end"]) <= a.film_to]
    print(f"phases kept: {[p['n'] for p in use]}")

    # Per-second series by phase.
    series = defaultdict(lambda: defaultdict(list))  # phase n -> key -> values
    said_same = defaultdict(set)
    for t, l in lines:
        p = phase_of(t)
        if not p:
            continue
        if m := SPLIT.search(l):
            said_same[p["n"]].add(m.group(1))
            for kind, (ms, binds, us, parts, counts) in split_kinds(m.group(3)).items():
                series[p["n"]][(kind, "ms")].append(ms)
                series[p["n"]][(kind, "binds")].append(binds)
                series[p["n"]][(kind, "us")].append(us)
                for name, v in parts.items():
                    series[p["n"]][(kind, name)].append(v)
                for name, v in zip(COUNTS, counts):
                    series[p["n"]][(kind, "#" + name)].append(v)
        elif m := COST.search(l):
            for i, name in enumerate(("all", "calls", "us", "checks", "clamp", "bind", "EI", "after"), 1):
                series[p["n"]][("cost", name)].append(float(m.group(i)))
        elif m := THIN.search(l):
            series[p["n"]][("thin", "calls")].append(float(m.group(1)))
            series[p["n"]][("thin", "ms")].append(float(m.group(2)))
    mismatch = [n for n, s in said_same.items() if len(s) > 1 or (s and (("on" in s) != bool(next(p for p in phases if p["n"] == n)["bits"] & 1)))]
    print(f"phases whose split line said another setting than its bit (or both): {mismatch}")

    def over(bit, key):
        per = [ab4.med(series[p["n"]][key]) for p in use if (p["bits"] & 1) == bit and series[p["n"]].get(key)]
        return ab4.med(per), len(per)

    for kind in ("indirect", "direct draws", "direct dispatches"):
        print(f"\nsplit, {kind}: medians over kept phases, off | on (phases)")
        for key in ["ms", "binds", "us"] + PARTS + ["#" + c for c in COUNTS]:
            (off, n0), (on, n1) = over(0, (kind, key)), over(1, (kind, key))
            if n0 or n1:
                print(f"  {key:40s} {off:9.2f} | {on:9.2f}   ({n0} | {n1})")
    print("\nindirect cost line (ms a frame over the list threads), off | on:")
    for key in ("all", "calls", "us", "checks", "clamp", "bind", "EI", "after"):
        (off, n0), (on, n1) = over(0, ("cost", key)), over(1, ("cost", key))
        print(f"  {key:10s} {off:9.2f} | {on:9.2f}   ({n0} | {n1})")
    print("list threads' line (calls, ms a frame all threads), off | on:")
    for key in ("calls", "ms"):
        (off, n0), (on, n1) = over(0, ("thin", key)), over(1, ("thin", key))
        print(f"  {key:10s} {off:9.2f} | {on:9.2f}   ({n0} | {n1})")
    print(f"check warnings (VICTORY_BIND_SAME_CHECK, logged once): {sum(1 for t, l in lines if CHECKWARN.search(l))}")
    for t, l in lines:
        if CHECKWARN.search(l):
            print("  ", l[:600])
    # Sums of the check's counts over the whole film (rates a frame times frames are not kept; sum of per-second rates).
    tot = defaultdict(float)
    for t, l in lines:
        if (m := SPLIT.search(l)) and world and t >= world:
            for kind, (_, _, _, _, counts) in split_kinds(m.group(3)).items():
                for name, v in zip(COUNTS, counts):
                    tot[(kind, name)] += v
    for name in ("taken again", "checked", "check differences", "checked walks with entry work"):
        print(f"  sum over the world's split lines of '{name}' a frame (indirect / direct draws): "
              f"{tot[('indirect', name)]:.1f} / {tot[('direct draws', name)]:.1f}")

    # Frame pairs.
    by_n = {p["n"]: p for p in use}
    for label, val in (("frame median", lambda p: p["median"]), ("frame p90", lambda p: p["p90"]),
                       ("indirect bind stage", lambda p: ab4.med(series[p["n"]][("cost", "bind")])),
                       ("list threads ms", lambda p: ab4.med(series[p["n"]][("thin", "ms")]))):
        ratios, rows = [], []
        for p in use:
            if not p["bits"] & 1:
                continue
            before = next((by_n[k] for k in range(p["n"] - 1, p["n"] - 4, -1) if k in by_n and not by_n[k]["bits"] & 1), None)
            after = next((by_n[k] for k in range(p["n"] + 1, p["n"] + 4) if k in by_n and not by_n[k]["bits"] & 1), None)
            around = [q for q in (before, after) if q]
            if not around:
                continue
            base = statistics.fmean(val(q) for q in around)
            if not base or base != base:
                continue
            r = val(p) / base
            ratios.append(r)
            rows.append(f"p{p['n']}/{'+'.join('p' + str(q['n']) for q in around)} {r:.3f}")
        print(f"VICTORY_BIND_SAME {label}: {len(ratios)} pairs, median on/off {ab4.med(ratios):.3f}, {sum(1 for r in ratios if r < 1)} lower; {', '.join(rows)}")

    # Streaming lag: read-bound seconds.
    lag = [(t, ab4.lag_fields(m.group(1))) for t, l in lines if (m := ab4.LAG.search(l))]
    bound = [(t, f, on) for t, f in lag for rb, on in [ab4.read_bound(f)] if rb]
    print(f"\nstreaming lag lines: {len(lag)}; read-bound seconds (busy workers on a processor <= 15 % or submit-to-done p95 > 1 s): {len(bound)}")
    groups, cur = [], []
    for x in bound:
        if cur and x[0] - cur[-1][0] > 2.5:
            groups.append(cur)
            cur = []
        cur.append(x)
    if cur:
        groups.append(cur)
    for g in groups:
        p95 = [x[1]["lat"][1] for x in g if x[1].get("lat")]
        disk = [x[1]["disk_ms"] for x in g if "disk_ms" in x[1]]
        ph = sorted({p["n"] for x in g if (p := phase_of(x[0], 0.0))})
        print(f"  film {film(g[0][0]):6.1f} to {film(g[-1][0]):6.1f}: {len(g)} s, submit-to-done p95 up to {max(p95, default=0):.0f} ms, "
              f"on a processor {min((x[2] for x in g if x[2] is not None), default=float('nan')):.0f}-{max((x[2] for x in g if x[2] is not None), default=float('nan')):.0f} %, "
              f"disk ms a read up to {max(disk, default=float('nan')):.0f}; phases {ph}")


if __name__ == "__main__":
    main()
