"""The early list a run under VICTORY_TITLE_ROOTS=1 (no alternation of the layout) binds by:
the fixed layout's form of every title pipeline in the list, and a per-pipeline form only where
the book has no fixed form of that pipeline. Reads the book of a cache folder, prints counts and,
with --write <file>, writes the list there.

    python p4_early.py <cache dir> <early list to read> [--write <file>]
"""
import hashlib
import struct
import sys
from pathlib import Path


def entries(path):
    data = path.read_bytes()
    at = 0
    while at + 4 <= len(data):
        (size,) = struct.unpack_from("<I", data, at)
        if at + 4 + size > len(data):
            break
        yield data[at + 4:at + 4 + size]
        at += 4 + size


def main():
    cache = Path(sys.argv[1]) / "pipelines"
    early = [l for l in Path(sys.argv[2]).read_text(encoding="utf-8").splitlines() if l]
    rooted = {e[:16].hex() for e in entries(cache / "known-roots.bin") if len(e) >= 16}
    group_of, fixed_in_group = {}, set()
    count = 0
    for e in entries(cache / "known-pipelines.bin"):
        count += 1
        key = e[:16].hex()
        group = hashlib.blake2b(e[16:], digest_size=16).digest()
        group_of[key] = group
        if key in rooted:
            fixed_in_group.add(group)
    listed = set(early)
    unknown = [k for k in early if k not in group_of]
    fixed = [k for k in early if k in rooted]
    alone = [k for k in early if k in group_of and k not in rooted and group_of[k] not in fixed_in_group]
    other = [k for k in early if k in group_of and k not in rooted and group_of[k] in fixed_in_group]
    # A per-pipeline key whose fixed sibling is not in the list: the list would lack that pipeline.
    listed_groups = {group_of[k] for k in fixed}
    missing = [k for k in other if group_of[k] not in listed_groups]
    print(f"{count} pipelines in the book, {len(rooted)} ids with a title root signature")
    print(f"early list: {len(early)} keys ({len(listed)} different), {len(unknown)} not in the book")
    print(f"  {len(fixed)} fixed-layout forms")
    print(f"  {len(alone)} per-pipeline forms with no fixed form in the book (kept)")
    print(f"  {len(other)} per-pipeline forms that have a fixed form in the book (left out); {len(missing)} of them with no fixed form in the list")
    if "--write" in sys.argv:
        out = Path(sys.argv[sys.argv.index("--write") + 1])
        keep = sorted(set(fixed) | set(alone) | set(unknown))
        out.write_text("\n".join(keep), encoding="utf-8")
        print(f"wrote {len(keep)} keys to {out}")


main()
