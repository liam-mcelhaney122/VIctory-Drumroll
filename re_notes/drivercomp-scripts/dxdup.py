"""Read-only: do the entries added in a keyid range repeat values stored earlier under other keys?"""
import sqlite3, sys, urllib.parse, pathlib, hashlib, collections, datetime
path = pathlib.Path(sys.argv[1])
ranges = [tuple(map(int, r.split("-"))) for r in sys.argv[2:]]
db = sqlite3.connect("file:" + urllib.parse.quote(path.as_posix()) + "?mode=ro&immutable=1", uri=True)
first = {}   # value hash -> first keyid
per_key = collections.defaultdict(dict)
types = collections.Counter()
for keyid, typ, value in db.execute("select keyid, type, value from vals order by keyid"):
    h = hashlib.blake2b(value, digest_size=16).digest()
    types[typ] += 1
    per_key[keyid][typ] = (h, len(value))
    first.setdefault((typ, h), keyid)
print("value types", dict(types))
for lo, hi in ranges:
    n = rep = rep0 = 0
    size_new = 0
    sizes = collections.Counter()
    for k in range(lo, hi + 1):
        if k not in per_key: continue
        n += 1
        v = per_key[k]
        if 0 in v:
            sizes[min(v[0][1] // 16384, 20)] += 1
            if first[(0, v[0][0])] < lo: rep0 += 1
            else: size_new += v[0][1]
        if all(first[(t, h)] < lo for t, (h, _) in v.items()): rep += 1
    print(f"keys {lo}-{hi}: {n}; type-0 value seen before this range under another key: {rep0}; all values seen before: {rep}; new type-0 bytes {size_new/1e6:.1f} MB")
    print("   type-0 sizes in 16 KB buckets:", sorted(sizes.items()))
# what the 40-byte type-1 values look like for a few new keys
for lo, hi in ranges[:3]:
    for k in range(lo, min(lo + 3, hi + 1)):
        row = db.execute("select type, value from vals where keyid=? order by type", (k,)).fetchall()
        print(k, [(t, (v[:40].hex() if t else v[:8].hex()), len(v)) for t, v in row])
