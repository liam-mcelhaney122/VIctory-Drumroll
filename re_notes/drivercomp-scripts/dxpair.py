"""Read-only: decompress the driver cache's values and look for new entries whose content repeats an
older entry's except for a few bytes (what differs is then what the driver keyed on)."""
import sqlite3, sys, urllib.parse, pathlib, hashlib, collections, zstandard, struct
path = pathlib.Path(sys.argv[1])
lo, hi = map(int, sys.argv[2].split("-"))
db = sqlite3.connect("file:" + urllib.parse.quote(path.as_posix()) + "?mode=ro&immutable=1", uri=True)
dz = zstandard.ZstdDecompressor()
kinds = {k: struct.unpack("<Q", v[:8])[0] for k, v in db.execute("select keyid, value from vals where type=1")}
def body(v):
    try:
        return dz.decompress(v, max_output_size=64 << 20)
    except Exception as e:
        return b""
# Index old kind-128 bodies by (length, hash of body with the first 64 bytes cut) and by length.
old_by_len = collections.defaultdict(list)
old_exact = {}
for keyid, value in db.execute("select keyid, value from vals where type=0 and keyid < ? and keyid >= ?", (lo, lo - 40000)):
    if kinds.get(keyid) not in (128,): continue
    b = body(value)
    if not b: continue
    old_exact.setdefault(hashlib.blake2b(b, digest_size=16).digest(), keyid)
    old_by_len[len(b)].append(keyid)
print("old kind-128 bodies indexed:", len(old_exact))
n = exact = samelen = 0
examples = []
for keyid, value in db.execute("select keyid, value from vals where type=0 and keyid between ? and ?", (lo, hi)):
    if kinds.get(keyid) != 128: continue
    b = body(value)
    n += 1
    h = hashlib.blake2b(b, digest_size=16).digest()
    if h in old_exact:
        exact += 1; continue
    cands = old_by_len.get(len(b), [])
    if cands:
        samelen += 1
        if len(examples) < 6:
            ok = cands[0]
            ob = body(db.execute("select value from vals where type=0 and keyid=?", (ok,)).fetchone()[0])
            diff = [i for i in range(len(b)) if b[i] != ob[i]]
            examples.append((keyid, ok, len(b), len(diff), diff[:12]))
print(f"new kind-128 in {lo}-{hi}: {n}; identical body to an older one: {exact}; same length as an older one: {samelen}")
for e in examples:
    print("  new", e[0], "old", e[1], "len", e[2], "differing bytes", e[3], "first at", e[4])
# Show the head of one new and one old body
for k in (lo, examples[0][1] if examples else lo - 1):
    v = db.execute("select value from vals where type=0 and keyid=?", (k,)).fetchone()
    if v:
        b = body(v[0]); print(k, len(b), b[:96].hex())
