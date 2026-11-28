"""Writes a store's wanted.txt (the keys `victory condition` unpacks) from a run's streaming log.

    python tools/bench/dstorage_wanted.py <dstorage.log> <game folder> <store folder>

The runtime's store writes wanted.txt itself as a run asks for pieces; this makes the same list
from a log taken without the store, so a store can be conditioned ahead of its first run. Keys
only (the title's path, the file's size and modified time, offset, packed, intermediate and
unpacked sizes, codec): nothing of the title's data is read or written.
"""
import os
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import dstorage_census as census  # noqa: E402


def main():
    log, game, store = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3])
    files, requests, steps = census.read_log(log)
    stamp = {}
    for address, path in files.items():
        rest = path.split(":\\", 1)[1] if ":\\" in path else path
        try:
            st = os.stat(game / rest)
            stamp[address] = (path, st.st_size, st.st_mtime_ns)
        except OSError:
            pass
    store.mkdir(parents=True, exist_ok=True)
    seen, lines = set(), []
    for r in requests:
        o = r["options"]
        if o & census.MEMORY or not o & (census.ZLIB | census.BCPACK) or r["file"] not in stamp:
            continue
        t = steps.get((r["lane"], r["seq"]))
        both = o & census.ZLIB and o & census.BCPACK
        mid = t["mid"] if (t and both) else 0
        path, size, mtime = stamp[r["file"]]
        line = f"{path}\t{size}\t{mtime}\t{r['offset']}\t{r['src']}\t{mid}\t{r['dst']}\t{o & (census.ZLIB | census.BCPACK):x}"
        if line not in seen:
            seen.add(line)
            lines.append(line)
    with open(store / "wanted.txt", "a", encoding="utf-8", newline="\n") as fh:
        fh.write("".join(l + "\n" for l in lines))
    print(f"{len(lines)} keys written to {store / 'wanted.txt'}")


if __name__ == "__main__":
    main()
