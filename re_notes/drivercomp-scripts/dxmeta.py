"""Read-only: the 40-byte type-1 records of the driver cache, split into fields, per keyid range."""
import sqlite3, sys, urllib.parse, pathlib, struct, collections
path = pathlib.Path(sys.argv[1])
ranges = [tuple(map(int, r.split("-"))) for r in sys.argv[2:]]
db = sqlite3.connect("file:" + urllib.parse.quote(path.as_posix()) + "?mode=ro&immutable=1", uri=True)
rec = {}
for keyid, value in db.execute("select keyid, value from vals where type=1"):
    if len(value) == 40:
        rec[keyid] = struct.unpack("<QQQQQ", value)
def rng(k):
    for i, (lo, hi) in enumerate(ranges):
        if lo <= k <= hi: return i
    return -1
# Field statistics per range
for i, (lo, hi) in enumerate(ranges + [(0, ranges[0][0] - 1)]):
    ks = [k for k in rec if lo <= k <= hi]
    kinds = collections.Counter(rec[k][0] for k in ks)
    f4 = collections.Counter(rec[k][4] for k in ks)
    f1lo = collections.Counter(rec[k][1] & 0xFFFFFFFF for k in ks)
    print(f"range {lo}-{hi}: {len(ks)} kinds {dict(kinds.most_common(6))}")
    print(f"   field4 values {[(hex(a), b) for a, b in f4.most_common(4)]}")
    print(f"   field1 low32 most common {[(hex(a), b) for a, b in f1lo.most_common(5)]}")
# Does field1 (shader id?) of new entries appear in older entries?
older = collections.defaultdict(list)
for k, r in rec.items():
    older[r[1]].append(k)
for i, (lo, hi) in enumerate(ranges):
    ks = [k for k in rec if lo <= k <= hi]
    seen = sum(1 for k in ks if any(o < lo for o in older[rec[k][1]]))
    print(f"range {lo}-{hi}: field1 seen in an older entry for {seen} of {len(ks)}")
