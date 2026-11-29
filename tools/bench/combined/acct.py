# combined6 reading helper (small): run with python -I in a folder holding r5.log and r6.log, the two runs' run.log with ANSI colour codes stripped (sed "s/[[0-9;]*m//g").
import re, sys, datetime as dt, collections
ST = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
KIND = re.compile(r"own buffer account \[(\w+)\] per frame \([^)]*\)[^:]*: (.*)$")
def t(s): return dt.datetime.fromisoformat(s[:26])
def run(path, marker, close, region):
    w = None; sums = collections.defaultdict(lambda: None); n = collections.Counter()
    acc = collections.defaultdict(lambda: [0.0]*4)
    for line in open(path, encoding="utf-8", errors="replace"):
        m = ST.match(line)
        if not m: continue
        if w is None:
            if marker in line: w = t(m.group(1))
            continue
        film = (t(m.group(1)) - w).total_seconds()
        if film < 0 or film > close: continue
        k = KIND.search(line)
        if not k: continue
        kind = k.group(1); n[kind] += 1
        for item in k.group(2).split("; "):
            if "=" not in item: continue
            name, vals = item.rsplit("=", 1)
            if not name.startswith(region): continue
            try: v = [float(x) for x in vals.split("/")]
            except ValueError: continue
            row = acc[(kind, name)]
            for i, x in enumerate(v): row[i] += x
    for (kind, name), row in sorted(acc.items()):
        k = n[kind]
        print(f"  [{kind}] {name}: " + "/".join(f"{x/k:.2f}" for x in row if True) + f"  (mean of {k} lines)")
    return n
for path, marker, close in (("r5.log", "the first frame of 500 draws or more", 196.0), ("r6.log", "port conditions: the world began", 196.7)):
    print(path)
    run(path, marker, close, sys.argv[1])
