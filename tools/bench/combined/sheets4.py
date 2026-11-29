"""Writes index.json (saved frames by film second, from each log's "frame saved" lines) and
phases.json for run 4, then calls sheet3.py for each list of seconds asked.
    python -I sheets4.py <run4 folder> <run3 folder> <frames4> <frames3> <out folder>"""
import datetime
import json
import re
import subprocess
import sys
from pathlib import Path

ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
WORLD = re.compile(r"the first frame of 500 draws or more: frames")
SAVED = re.compile(r"frame saved path=.*[\\/](frame-\d+\.png)")
PHASE = re.compile(r"A/B phase (\d+) bits (\d+) on")


def read(run):
    world, saved, phases, prev = None, [], [], None
    with open(Path(run) / "run.log", "rb") as fh:
        for raw in fh:
            line = ANSI.sub("", raw.decode("utf-8", "replace"))
            m = STAMP.match(line)
            if not m:
                continue
            t = datetime.datetime.fromisoformat(m.group(1)).replace(tzinfo=datetime.timezone.utc).timestamp()
            if world is None and WORLD.search(line):
                world = t
            if s := SAVED.search(line):
                saved.append((t, s.group(1)))
            if p := PHASE.search(line):
                phases.append((prev if prev else t - 8, t, int(p.group(2))))
                prev = t
    return [[t - world, f] for t, f in saved if t >= world], [[s - world, e - world, b] for s, e, b in phases]


def main():
    run4, run3, f4, f3, out = sys.argv[1:6]
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    s4, p4 = read(run4)
    s3, _ = read(run3)
    (out / "index.json").write_text(json.dumps({"c3": s4, "c2": s3}), encoding="utf-8")
    (out / "phases.json").write_text(json.dumps(p4), encoding="utf-8")
    here = Path(__file__).resolve().parent
    sets = {
        "bar-155-190": [155 + i for i in range(0, 36)],
        "cut-100": [96 + 0.5 * i for i in range(0, 20)],
        "early-20-90": list(range(20, 91, 5)),
        "end-195-240": list(range(195, 241, 3)),
    }
    for name, seconds in sets.items():
        subprocess.call([sys.executable, "-I", str(here / "sheet3.py"), str(here.parent), str(out / "index.json"), f4, f3,
                         str(out / f"{name}.png"), str(out / "phases.json")] + [str(s) for s in seconds])
    print(f"{len(s4)} frames of run 4, {len(s3)} of run 3 in the world")


if __name__ == "__main__":
    main()
