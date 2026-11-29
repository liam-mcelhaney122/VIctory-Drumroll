# combined6 reading helper (small): run with python -I in a folder holding r5.log and r6.log, the two runs' run.log with ANSI colour codes stripped (sed "s/[[0-9;]*m//g").
import sys, re, datetime as dt
sys.path.insert(0, r"C:\Users\Liam\Desktop\dexnom-victory\.worktrees\combined\tools\bench\combined")
import ab4
ST = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
for path, marker in (("r5.log", "the first frame of 500 draws or more"), ("r6.log", "port conditions: the world began")):
    w = None; rows = []
    for line in open(path, encoding="utf-8", errors="replace"):
        m = ST.match(line)
        if not m: continue
        t = dt.datetime.fromisoformat(m.group(1)[:26])
        if w is None and marker in line: w = t
        g = ab4.LAG.search(line)
        if g and w is not None:
            rows.append(((t - w).total_seconds(), ab4.lag_fields(g.group(1))))
    film = [(s, f) for s, f in rows if 0 <= s <= 196.7]
    bound = [(s, f) for s, f in film if ab4.read_bound(f)[0]]
    done = sum(f.get("done", 0) for s, f in film)
    print(path, "lag lines in film", len(film), "read-bound", len(bound), "requests done", done)
    for s, f in bound:
        print(f"   {s:6.1f} s lat {f.get('lat')} batch {f.get('batch')} on-proc {ab4.read_bound(f)[1]}")
    print("   keys:", sorted(film[0][1].keys()) if film else None)
print("totals over film 0-196.7 s:")
for path, marker in (("r5.log", "the first frame of 500 draws or more"), ("r6.log", "port conditions: the world began")):
    w = None; tot = {}
    for line in open(path, encoding="utf-8", errors="replace"):
        m = ST.match(line)
        if not m: continue
        t = dt.datetime.fromisoformat(m.group(1)[:26])
        if w is None and marker in line: w = t
        g = ab4.LAG.search(line)
        if g and w is not None and 0 <= (t - w).total_seconds() <= 196.7:
            for k, v in ab4.lag_fields(g.group(1)).items():
                if isinstance(v, (int, float)): tot[k] = tot.get(k, 0) + v
    print(" ", path, {k: round(v, 1) for k, v in sorted(tot.items())})
