"""Keys of the pipeline books of two caches against their early lists (keys only are read)."""
import os, struct, sys
from pathlib import Path
B = Path(os.environ["LOCALAPPDATA"]) / "DexNom Runtime" / "bench"
def keys(p):
    out, n = [], 0
    with open(p, "rb") as f:
        while True:
            head = f.read(4)
            if len(head) < 4:
                break
            size = struct.unpack("<I", head)[0]
            entry = f.read(16)
            if len(entry) < 16:
                break
            f.seek(size - 16, 1)
            out.append(entry.hex())
    return out
def early(p):
    return {l.strip() for l in open(p, encoding="utf-8") if l.strip()}
mine = keys(B / "rootlayout-exe/cache-b/pipelines/known-pipelines.bin")
own = keys(B / "ownbuffer-exe/cache-own/pipelines/known-pipelines.bin")
roots = keys(B / "rootlayout-exe/cache-b/pipelines/known-roots.bin")
print("my book:", len(mine), "entries,", len(set(mine)), "keys; rooted (fixed-layout form):", len(set(roots)))
print("owned-buffer book:", len(own), "entries,", len(set(own)), "keys")
ms, os_, rs = set(mine), set(own), set(roots)
print("owned-buffer keys not in my book:", len(os_ - ms), "; my per-pipeline-form keys not in theirs:", len((ms - rs) - os_))
eb = early(B / "rootlayout-exe/cache-b/pipelines/early-pipelines.txt")
ep = early(B / "rootlayout-exe/cache-p4/pipelines/early-pipelines.txt")
eo = early(B / "ownbuffer-exe/cache-own/pipelines/early-pipelines.txt")
print("early lists: cache-b", len(eb), "(per-pipeline form", len(eb - rs), ", fixed form", len(eb & rs), "); cache-p4", len(ep), "; cache-own", len(eo))
print("cache-own early keys not in my book:", len(eo - ms), "; not in cache-b's early list:", len(eo - eb), "; cache-b per-pipeline early keys not in cache-own's:", len((eb - rs) - eo))
print("cache-own early keys that are of the fixed form:", len(eo & rs))
