"""Frame lines with draws of pipelines being made, before and after the port line's world instant,
and the library counts line (streamed)."""
import re
import sys

ESC = re.compile(r"\x1b\[[0-9;]*m")
MADE = re.compile(r"\((\d+) being made\)")
world = None
before, after = [], []
for raw in open(sys.argv[1], encoding="utf-8", errors="replace"):
    line = ESC.sub("", raw)
    if world is None and "port conditions: the world began" in line:
        world = line[:27]
    m = MADE.search(line)
    if m and int(m.group(1)) > 0:
        (after if world else before).append((line[:27], int(m.group(1))))
    if "host pipeline library counts since the start" in line:
        last = line.strip()[-160:]
print("world", world)
print("frame lines with draws being made before the world:", len(before), before[:6])
print("after the world:", len(after), after[:20])
print("library:", last)
