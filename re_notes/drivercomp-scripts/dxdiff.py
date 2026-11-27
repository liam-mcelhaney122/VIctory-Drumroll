"""Read-only: for new kind-128 (bitcode) entries in a keyid range, find the older entry of the same
shader (same length, fewest differing bytes) and print the differing bytes, to see what changed."""
import sqlite3, sys, urllib.parse, pathlib, collections, zstandard, struct
path = pathlib.Path(sys.argv[1])
lo, hi = map(int, sys.argv[2].split("-"))
limit = int(sys.argv[3]) if len(sys.argv) > 3 else 40
db = sqlite3.connect("file:" + urllib.parse.quote(path.as_posix()) + "?mode=ro&immutable=1", uri=True)
dz = zstandard.ZstdDecompressor()
kinds = {k: struct.unpack("<Q", v[:8])[0] for k, v in db.execute("select keyid, value from vals where type=1")}
def body(v):
    try: return dz.decompress(v, max_output_size=64 << 20)
    except Exception: return b""
old = collections.defaultdict(list)
for keyid, value in db.execute("select keyid, value from vals where type=0 and keyid < ?", (lo,)):
    if kinds.get(keyid) == 128:
        b = body(value)
        if b: old[len(b)].append((keyid, b))
patterns = collections.Counter()
shown = 0
for keyid, value in db.execute("select keyid, value from vals where type=0 and keyid between ? and ?", (lo, hi)):
    if kinds.get(keyid) != 128: continue
    b = body(value)
    best = None
    for ok, ob in old.get(len(b), [])[-400:]:
        d = [i for i in range(len(b)) if b[i] != ob[i]]
        if best is None or len(d) < len(best[1]): best = (ok, d, ob)
        if len(d) <= 4: break
    if best is None: patterns["no same-length older"] += 1; continue
    ok, d, ob = best
    if len(d) > 16: patterns["differs a lot"] += 1; continue
    pat = " ".join(f"{ob[i]:02x}>{b[i]:02x}" for i in d)
    patterns[pat] += 1
    if shown < limit:
        ctx = lambda x: x[max(0, d[0] - 8): d[-1] + 9].hex()
        print(f"new {keyid} old {ok} len {len(b)} at {d}: old {ctx(ob)} new {ctx(b)}")
        shown += 1
print("patterns:")
for p, c in patterns.most_common(25):
    print(f"  {c:5d}  {p}")
