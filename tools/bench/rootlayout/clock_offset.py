"""For each run folder given: how many seconds after the clock of VICTORY_TIMELINE and
VICTORY_FAULT_BOOK_AT (the first frame's end) the world begins (the first frame of 500 draws).
Read-only.

    python -I clock_offset.py <run folder>...
"""
import json
import os
import re
import sys
from datetime import datetime

ESC = re.compile(r"\x1b\[[0-9;]*m")


def stamp(line):
    try:
        return datetime.fromisoformat(line[:26])
    except ValueError:
        return None


for folder in sys.argv[1:]:
    log = os.path.join(folder, "run.log")
    if not os.path.isfile(log):
        continue
    env = {}
    try:
        with open(os.path.join(folder, "result.json"), encoding="utf-8") as f:
            env = (json.load(f).get("meta", {}) or {}).get("env", {}) or {}
    except (OSError, ValueError):
        pass
    timeline = str(env.get("VICTORY_TIMELINE", ""))
    book_at = str(env.get("VICTORY_FAULT_BOOK_AT", ""))
    first_moment = None
    m = re.match(r"(\d+)", timeline)
    if m:
        first_moment = int(m.group(1))
    world = begins = first_line = first_fps = None
    books = []
    with open(log, encoding="utf-8", errors="replace") as f:
        for raw in f:
            if first_line is None:
                first_line = stamp(ESC.sub("", raw))
            if "ms/frame" in raw and first_fps is None:
                first_fps = stamp(ESC.sub("", raw))
            elif "the first frame of 500 draws or more" in raw and world is None:
                world = stamp(ESC.sub("", raw))
            elif "the timeline begins" in raw and begins is None:
                begins = stamp(ESC.sub("", raw))
            elif "book of faults written" in raw:
                books.append(stamp(ESC.sub("", raw)))
    name = os.path.basename(folder.rstrip("/\\"))
    if world is None:
        print(f"{name}: no world")
        continue
    out = [name, f"world {(world - first_line).total_seconds():6.1f} s after the log's first line"]
    if first_fps:
        out.append(f"{(world - first_fps).total_seconds():6.1f} s after the first frame line")
    if begins and first_moment is not None:
        out.append(f"timeline clock: world at {first_moment - (begins - world).total_seconds():6.1f}")
    if books:
        out.append("books written at world " + ",".join(f"{(b - world).total_seconds():.1f}" for b in books) + f" (asked {book_at})")
    print("; ".join(out))
