"""Read-only: driver cache entries added per 20 s (by last_accessed of new keyids), split by kind."""
import sqlite3, sys, urllib.parse, pathlib, struct, collections, datetime
path = pathlib.Path(sys.argv[1]); lo = int(sys.argv[2])
db = sqlite3.connect("file:" + urllib.parse.quote(path.as_posix()) + "?mode=ro&immutable=1", uri=True)
kinds = {k: struct.unpack("<Q", v[:8])[0] for k, v in db.execute("select keyid, value from vals where type=1")}
size = {k: s for k, s in db.execute("select keyid, length(value) from vals where type=0")}
bins = collections.defaultdict(collections.Counter); mb = collections.Counter()
for keyid, la in db.execute("select keyid, last_accessed from keys where keyid >= ?", (lo,)):
    t = datetime.datetime.fromtimestamp(la)
    b = t.replace(second=t.second // 20 * 20, microsecond=0).strftime("%H:%M:%S")
    bins[b][kinds.get(keyid)] += 1; mb[b] += size.get(keyid, 0)
for b in sorted(bins):
    c = bins[b]
    print(f"{b}  pairs(128)={c[128]:4d} 256={c[256]:4d} k16={c[16]:4d} other={sum(v for k, v in c.items() if k not in (16,128,256)):3d}  {mb[b]/1e6:6.1f} MB")
