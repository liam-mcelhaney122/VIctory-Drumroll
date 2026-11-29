# combined6 reading helper (small): run with python -I in a folder holding r5.log and r6.log, the two runs' run.log with ANSI colour codes stripped (sed "s/[[0-9;]*m//g").
import re, sys, datetime as dt
ST = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
FR = re.compile(r"([\d.]+) fps, ([\d.]+) ms/frame .*?, (\d+) draws/frame")
DRV = re.compile(r"driver background threads: (\d+) threads, ([\d.]+) ms CPU per frame")
def t(s): return dt.datetime.fromisoformat(s[:26])
def read(path, marker):
    w = None; fr = []; dv = []
    for line in open(path, encoding="utf-8", errors="replace"):
        m = ST.match(line)
        if not m: continue
        if w is None and marker in line: w = t(m.group(1))
        f = FR.search(line)
        if f and " fps, " in line: fr.append((t(m.group(1)), float(f.group(2)), int(f.group(3))))
        d = DRV.search(line)
        if d: dv.append((t(m.group(1)), float(d.group(2))))
    return w, fr, dv
w5, f5, d5 = read("r5.log", "the first frame of 500 draws or more")
w6, f6, d6 = read("r6.log", "port conditions: the world began")
def bysec(w, fr):
    return {round((a - w).total_seconds()): (ms, dr) for a, ms, dr in fr if (a - w).total_seconds() > -5}
b5, b6 = bysec(w5, f5), bysec(w6, f6)
print("film s  run5 ms draws | run6 ms draws")
for s in sorted(set(b5) | set(b6)):
    if 85 <= s <= 200 or s % 15 == 0:
        a = b5.get(s); b = b6.get(s)
        print(f"{s:5d}  {a[0] if a else '':>7} {a[1] if a else '':>5} | {b[0] if b else '':>7} {b[1] if b else '':>5}")
