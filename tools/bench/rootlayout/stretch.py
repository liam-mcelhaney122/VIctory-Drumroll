"""Two or more runs over the same stretches of the film: per-frame figures averaged over windows
of world time (seconds since the capture's "first frame of 500 draws or more" line).

    python stretch.py --windows 46-76,76-106 <run folder>[@bits] [<run folder>[@bits] ...]

`@bits`: of a VICTORY_AB run, only the lines inside phases with those bits (a second after a
phase's start left out). A line stands for the time since the line of its kind before it; frame
time is that time over the frames in it, counts a frame are weighted by the frames. Reads only.
"""
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import phases_rl as P  # noqa: E402

FRAME = re.compile(r": ([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) preparing.*?([\d.]+) on the GPU; .*?(\d+) draws/frame, dropped (\d+) without")
START = "the first frame of 500 draws or more"


def read(run, bits, with_phases=False):
    phases, rows, start = [], [], None
    last = {}
    fps = None
    with open(Path(run) / "run.log", encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            text = P.ANSI.sub("", raw)
            at = P.stamp(text)
            if at is None:
                continue
            if start is None and START in text:
                start = at
                continue
            m = P.PHASE.search(text)
            if m:
                phases.append((at, int(m.group(2))))
                continue
            m = FRAME.search(text)
            if m:
                fps = float(m.group(1))
                got = {"fps": fps, "prep_ms": float(m.group(3)), "draws": float(m.group(5)), "dropped": float(m.group(6))}
                rows.append((at, at - last.get("frame", at), fps, got))
                last["frame"] = at
                continue
            for mark, figures in P.LINES:
                if mark in text:
                    got = {}
                    for figure, pattern in figures:
                        f = re.search(pattern, text)
                        if f:
                            got[figure] = float(f.group(1))
                    if all(k in got for k in P.SUBMIT):
                        got["submit_ms"] = sum(got[k] for k in P.SUBMIT)
                    if fps:
                        rows.append((at, at - last.get(mark, at), fps, got))
                    last[mark] = at
                    break
    if start is None:
        raise SystemExit(f"{run}: no world start line")

    def inside(at):
        if bits is None:
            return True
        for i, (end, b) in enumerate(phases):
            begin = phases[i - 1][0] if i else end - 8.0
            if begin + 1.2 <= at <= end + 0.2:
                return b == bits
        return False

    kept = [(at - start, dur, f, got) for at, dur, f, got in rows if dur > 0 and inside(at)]
    if not with_phases:
        return kept
    # Each phase as world seconds (begin, end) and its bits; the first one's begin is not known.
    spans = [((phases[i - 1][0] if i else end - 8.0) - start, end - start, b) for i, (end, b) in enumerate(phases)]
    return kept, spans


def column(rows, lo, hi):
    """The figures of `rows` over world seconds [lo, hi): a frame, weighted by the frames."""
    sums, weights, keys = {}, {}, []
    secs = frames = 0.0
    for at, dur, fps, got in rows:
        if not lo <= at < hi:
            continue
        w = dur * fps
        if "fps" in got:
            secs += dur
            frames += w
        for k, v in got.items():
            sums[k] = sums.get(k, 0.0) + v * w
            weights[k] = weights.get(k, 0.0) + w
            if k not in keys:
                keys.append(k)
    col = {k: sums[k] / weights[k] for k in sums if weights[k]}
    col["frame_ms"] = 1000.0 * secs / frames if frames else float("nan")
    col["seconds"] = secs
    if "calls" in col and col["calls"]:
        for k in ("tab_made", "p1_fills", "h_views", "h_tabviews", "tab_cbv", "h_const", "submit_ms", "s_fills"):
            if k in col:
                col[k + "/kcall"] = col[k] * 1000.0 / col["calls"]
        col["lists_us/call"] = col.get("lists_ms", 0.0) * 1000.0 / col["calls"]
        col["frame_ms/kcall"] = col["frame_ms"] * 1000.0 / col["calls"]
    col["_keys"] = keys
    return col


def main():
    args = sys.argv[1:]
    windows = [(46.0, 106.0)]
    if args and args[0] == "--windows":
        windows = [tuple(float(x) for x in w.split("-")) for w in args[1].split(",")]
        args = args[2:]
    runs = []
    for a in args:
        path, _, bits = a.rpartition("@") if "@" in a[3:] else (a, "", "")
        runs.append((path, int(bits) if bits != "" else None))
    data = [read(path, bits) for path, bits in runs]
    for lo, hi in windows:
        print(f"world seconds {lo:.0f} to {hi:.0f}:")
        table = [column(rows, lo, hi) for rows in data]
        keys = [k for col in table for k in col.get("_keys", [])]
        keys = list(dict.fromkeys(keys))
        order = ["seconds", "frame_ms"] + [k for k in keys if k != "fps"] + ["tab_made/kcall", "tab_cbv/kcall", "p1_fills/kcall", "h_views/kcall", "h_tabviews/kcall", "lists_us/call"]
        for k in order:
            if k != "_keys" and any(k in col for col in table):
                print(f"  {k:16s} " + " ".join(f"{col[k]:11.2f}" if k in col else "          -" for col in table))
    print("columns: " + "; ".join(f"{Path(p).name}{'' if b is None else ' bits ' + str(b)}" for p, b in runs))


if __name__ == "__main__":
    main()
