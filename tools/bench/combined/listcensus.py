"""Medians over the film of the list census line: host lists on the title's threads (calls, ms,
lists; per method calls, ms, ns a call) and the stream on list threads (calls, ms), and the two
host passes. Usage: python -I listcensus.py <clean log> <from RFC3339> <to RFC3339>"""
import re
import sys
from collections import defaultdict
from statistics import median

log, a, b = sys.argv[1:4]
HEAD = re.compile(r"host lists, title's threads: ([0-9.]+) calls ([0-9.]+) ms in ([0-9.]+) lists")
STREAM = re.compile(r"stream, list threads: ([0-9.]+) calls ([0-9.]+) ms in ([0-9.]+) lists")
METHOD = re.compile(r"([a-z_]+) ([0-9.]+) ([0-9.]+) ms ([0-9.]+) ns")
PASS = re.compile(r"title\+(0x[0-9a-f]+) host ([0-9.]+)/([0-9.]+) ms stream ([0-9.]+)/([0-9.]+) ms")
host, stream, methods, passes = [], [], defaultdict(list), defaultdict(list)
for line in open(log, encoding="utf-8", errors="replace"):
    if "list calls per frame (VICTORY_LIST_CENSUS)" not in line or not (a <= line[:27] < b):
        continue
    h, s = HEAD.search(line), STREAM.search(line)
    if not h or not s:
        continue
    host.append([float(x) for x in h.groups()])
    stream.append([float(x) for x in s.groups()])
    part = line[h.end():s.start()]
    for m in METHOD.finditer(part):
        methods[m.group(1)].append((float(m.group(2)), float(m.group(3)), float(m.group(4))))
    for m in PASS.finditer(line):
        passes[m.group(1)].append([float(x) for x in m.groups()[1:]])
n = len(host)
med = lambda rows, i: median(r[i] for r in rows)
print(f"{n} lines; host lists on the title's threads: {med(host,0):.0f} calls, {med(host,1):.2f} ms in {med(host,2):.1f} lists (medians)")
print(f"stream on list threads: {med(stream,0):.0f} calls, {med(stream,1):.2f} ms in {med(stream,2):.1f} lists")
for name, rows in sorted(methods.items(), key=lambda kv: -median(r[1] for r in kv[1])):
    if len(rows) >= n // 2:
        print(f"  host {name}: {median(r[0] for r in rows):.0f} calls, {median(r[1] for r in rows):.2f} ms, {median(r[2] for r in rows)/1000:.1f} us a call ({len(rows)} lines)")
for p in ("0x111c540", "0x1353d40"):
    rows = passes.get(p, [])
    if rows:
        print(f"  pass +{p}: host {median(r[0] for r in rows):.0f} calls {median(r[1] for r in rows):.2f} ms, stream {median(r[2] for r in rows):.0f} calls {median(r[3] for r in rows):.2f} ms ({len(rows)} lines)")
