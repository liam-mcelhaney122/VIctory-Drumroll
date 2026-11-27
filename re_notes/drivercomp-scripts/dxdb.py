"""Read-only look at a D3DSCache SQLite file (immutable: no -shm/-wal is made or touched)."""
import sqlite3, sys, urllib.parse, pathlib
path = pathlib.Path(sys.argv[1])
uri = "file:" + urllib.parse.quote(path.as_posix()) + "?mode=ro&immutable=1"
db = sqlite3.connect(uri, uri=True)
for (name, sql) in db.execute("select name, sql from sqlite_master"):
    print(name, "|", sql)
for (name,) in db.execute("select name from sqlite_master where type='table'"):
    cols = [r[1] for r in db.execute(f"pragma table_info('{name}')")]
    n = db.execute(f"select count(*) from '{name}'").fetchone()[0]
    print(f"table {name}: {n} rows, columns {cols}")
    blobcols = [c for c in cols if c.lower() in ("value", "data", "blob", "v")]
    for c in blobcols:
        tot = db.execute(f"select sum(length({c})), max(length({c})), avg(length({c})) from '{name}'").fetchone()
        print(f"   {c}: total {tot[0]} max {tot[1]} avg {tot[2]}")
    for row in db.execute(f"select * from '{name}' limit 3"):
        print("   ", [ (x[:24].hex() + f"..({len(x)})") if isinstance(x, (bytes, bytearray)) else x for x in row])
