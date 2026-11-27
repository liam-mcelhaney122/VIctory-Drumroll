"""Read-only: when the driver's cache entries were last used and added, per minute (local time)."""
import sqlite3, sys, urllib.parse, pathlib, datetime, collections
path = pathlib.Path(sys.argv[1])
since = sys.argv[2] if len(sys.argv) > 2 else "2026-11-26 23:00"
db = sqlite3.connect("file:" + urllib.parse.quote(path.as_posix()) + "?mode=ro&immutable=1", uri=True)
t0 = datetime.datetime.strptime(since, "%Y-%m-%d %H:%M").timestamp()
rows = db.execute(
    "select k.keyid, k.last_accessed, coalesce(sum(length(v.value)),0), count(v.type) "
    "from keys k left join vals v on v.keyid = k.keyid group by k.keyid order by k.keyid").fetchall()
print("keys", len(rows), "max keyid", rows[-1][0])
# keyid order = insertion order; the first time a keyid appears after earlier ones gives the add time only
# approximately (last_accessed >= added), so report per minute: entries last used then, and new keyids
# whose last_accessed is in the minute (an upper bound on when they were added).
used = collections.Counter(); used_mb = collections.Counter()
for keyid, la, size, nv in rows:
    if la >= t0:
        m = datetime.datetime.fromtimestamp(la).strftime("%m-%d %H:%M")
        used[m] += 1; used_mb[m] += size
for m in sorted(used):
    print(f"{m} last-used {used[m]:6d} entries {used_mb[m]/1e6:9.1f} MB")
old = sum(1 for r in rows if r[1] < t0)
print("entries last used before", since, ":", old, f"{sum(r[2] for r in rows if r[1] < t0)/1e6:.0f} MB")
# keyid ranges by first-seen minute: the highest keyid last used in each minute
hi = {}
for keyid, la, size, nv in rows:
    if la >= t0:
        m = datetime.datetime.fromtimestamp(la).strftime("%m-%d %H:%M")
        hi[m] = max(hi.get(m, 0), keyid)
print("highest keyid per minute:", sorted(hi.items())[-40:])
