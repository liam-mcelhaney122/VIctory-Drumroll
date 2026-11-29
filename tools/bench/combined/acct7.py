"""Mean per-frame refresh rows of the write-combined regions against the own heap's census of what
the pool did not take, over the lines between two times. Usage: python -I acct7.py <log> <from> <to>"""
import re
import sys
from collections import defaultdict

log, t0, t1 = sys.argv[1:4]
rows = defaultdict(lambda: [0.0, 0.0])
n = 0
census = [0.0, 0.0]
m_n = 0
for line in open(log, encoding="utf-8", errors="replace"):
    stamp = line.split(" ", 1)[0]
    if not (t0 <= stamp < t1):
        continue
    if "account [refresh]" in line:
        n += 1
        for name, count, mb, kb, ms in re.findall(r"([a-z0-9-]+\.[a-z-]+\.[a-z-]+)=([0-9.]+)/([0-9.]+)/([0-9.]+)/([0-9.]+)", line):
            rows[name][0] += float(count)
            rows[name][1] += float(kb)
    elif "what the pool did NOT take" in line:
        m_n += 1
        for a, b, c in re.findall(r"([0-9.]+) \(([0-9.]+), ([0-9.]+)\)", line):
            census[0] += float(a)
            census[1] += float(c)
print(f"{n} account lines, {m_n} census lines")
by_region = defaultdict(lambda: [0.0, 0.0])
for name, (c, kb) in sorted(rows.items()):
    region = name.split(".")[0]
    by_region[region][0] += c / n
    by_region[region][1] += kb / n
    if region.endswith("-wc"):
        print(f"  {name:45s} {c / n:8.2f} refreshes {kb / n:9.1f} KB copied")
for region, (c, kb) in sorted(by_region.items()):
    print(f"region {region:28s} {c:8.2f} refreshes {kb:9.1f} KB copied")
print(f"census of what the pool did not take, all five classes: {census[0] / m_n:.2f} refreshes {census[1] / m_n:.1f} KB copied")
