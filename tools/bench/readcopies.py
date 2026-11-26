#!/usr/bin/env python3
"""Which host copies the title's own code touched, by what the card-only rule made of each copy.

    python tools/bench/readcopies.py <run folder or run.log> [--top N]

For a run with `VICTORY_READ_SITES=written` (crates/victory-gpu/src/readsites.rs) and, if set,
`VICTORY_CARD_ONLY=auto` (crates/victory-gpu/src/cardonly.rs). It reads from the log:

- the copies shaders ever wrote, as each window listed them;
- the other addresses that show their pages (guarded as ranges of their own), so that a touch
  there is booked to the copy whose page it is;
- per instruction, the 4 KiB pages it touched first (`where:` lines), read or written;
- what the card-only rule said of each copy: card-only, or ordinary and why, and every tripwire hit.

and prints, per class of the rule (card-only; no whole 64 KiB block; a window holds some of its
memory; shown at another address; other reasons; never looked at), how many copies there are and
how many of them the title read or wrote in any window, with the copies and instructions.

A touch is known by its 4 KiB page: a copy that shares a page with other memory is counted as
touched when that page is, whoever's bytes were read; so each copy also says how many of the pages
touched lie wholly inside it (those touches are of its own bytes for certain).
Pages of a card-only copy are closed, not guarded: its readers are the tripwire's hits.

Reads the log only; standard library only.
"""
from __future__ import annotations

import argparse
import bisect
import collections
import re
from pathlib import Path

ANSI = re.compile(r"\x1b\[[0-9;]*m")
SPAN = re.compile(r"(0x[0-9a-f]+)\+(0x[0-9a-f]+)")
VIEW = re.compile(r'"(0x[0-9a-f]+)\+(0x[0-9a-f]+) shows (0x[0-9a-f]+)"')
WHERE = re.compile(r", where: (\S+) (read|wrote|executed) in (\d+) of (\d+) frames, (\d+) different pages, on threads (.*?): (.*)$")
RUN = re.compile(r"(0x[0-9a-f]+)\+(0x[0-9a-f]+)\.\.(0x[0-9a-f]+)")
ORDINARY = re.compile(r'a copy stays ordinary.*?copy=(0x[0-9a-f]+)\+(0x[0-9a-f]+) why="([^"]+)"')
CARD = re.compile(r"a copy is card-only.*?copy=(0x[0-9a-f]+)\+(0x[0-9a-f]+)")
PAGE = 4096


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("run", type=Path)
    ap.add_argument("--top", type=int, default=12, help="copies shown per class")
    a = ap.parse_args()
    log = a.run / "run.log" if a.run.is_dir() else a.run

    copies: dict[tuple[int, int], set[int]] = {}  # (start, bytes) -> windows that listed it
    views: list[tuple[int, int, int]] = []  # other address, bytes, named address
    touches = []  # (window, instruction, kind, frames, of, [(from, to)])
    rule: dict[tuple[int, int], str] = {}
    hits = []
    window = -1
    with open(log, encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            if "read sites" not in raw and "VICTORY_CARD_ONLY" not in raw:
                continue
            line = ANSI.sub("", raw.rstrip("\n"))
            if "the named ranges are guarded" in line:
                window += 1
            elif "shaders were ever declared to write, now" in line:
                listed = line.split("(`written`): ", 1)[-1]
                for m in SPAN.finditer(listed):
                    copies.setdefault((int(m[1], 16), int(m[2], 16)), set()).add(window + 1)
            elif "shown at other addresses too" in line:
                views = sorted({(int(v[0], 16), int(v[1], 16), int(v[2], 16)) for v in VIEW.findall(line)} | set(views))
            elif m := WHERE.search(line):
                runs = [(int(r[1], 16) + int(r[2], 16), int(r[1], 16) + int(r[3], 16)) for r in RUN.finditer(m[7])]
                touches.append((window, m[1], m[2], int(m[3]), int(m[4]), runs))
            elif m := CARD.search(line):
                rule[(int(m[1], 16), int(m[2], 16))] = "card-only"
            elif m := ORDINARY.search(line):
                rule.setdefault((int(m[1], 16), int(m[2], 16)), "ordinary: " + m[3])
            elif "tripwire" in line and "per frame" not in line:
                hits.append(line.split("victory_gpu::cardonly: ", 1)[-1])
            elif "tripwire hits:" in line and "tripwire hits: none" not in line:
                hits.append(line.split("tripwire hits: ", 1)[-1])

    if not copies:
        print("no `written` list in this log (VICTORY_READ_SITES=written)")
        return 1
    spans = sorted(copies)
    starts = [s[0] for s in spans]
    longest = max(s[1] for s in spans)
    view_starts = [v[0] for v in views]

    def named(at: int) -> tuple[int, bool]:
        """The address of the named page `at` shows, and whether `at` is another view of it."""
        i = bisect.bisect_right(view_starts, at) - 1
        if i >= 0 and at < views[i][0] + views[i][1]:
            return views[i][2] + (at - views[i][0]), True
        return at, False

    def holders(page: int):
        """The copies with a byte in the 4 KiB page at `page`."""
        i = bisect.bisect_right(starts, page + PAGE - 1) - 1
        while i >= 0 and spans[i][0] + longest > page:
            if spans[i][0] < page + PAGE and page < spans[i][0] + spans[i][1]:
                yield spans[i]
            i -= 1

    # Per copy: pages read, pages written, each directly or through another view; and by which instruction.
    seen = collections.defaultdict(
        lambda: {"read": set(), "wrote": set(), "own": set(), "by": collections.Counter(), "other": 0, "frames": 0, "windows": set()}
    )
    for win, instruction, kind, frames, _of, runs in touches:
        if kind == "executed":
            continue
        for lo, hi in runs:
            for at in range(lo, hi, PAGE):
                page, other = named(at)
                page -= page % PAGE
                for copy in holders(page):
                    entry = seen[copy]
                    entry[kind].add(page)
                    if copy[0] <= page and page + PAGE <= copy[0] + copy[1]:
                        entry["own"].add(page)
                    entry["by"][(instruction, kind)] += 1
                    entry["other"] += other
                    entry["frames"] = max(entry["frames"], frames)
                    entry["windows"].add(win)

    classes = collections.defaultdict(list)
    for copy in spans:
        classes[rule.get(copy, "not looked at by the card-only rule")].append(copy)
    print(f"{len(spans)} copies shaders wrote ({sum(s[1] for s in spans) / 1e6:.1f} MB), {window + 1} windows, "
          f"{len(views)} other runs of addresses showing their pages; tripwire hits: {len(hits)}")
    for hit in hits[:20]:
        print("  tripwire:", hit[:400])
    for name, members in sorted(classes.items(), key=lambda kv: -sum(m[1] for m in kv[1])):
        read = [m for m in members if seen[m]["read"]]
        wrote = [m for m in members if seen[m]["wrote"]]
        own = [m for m in members if seen[m]["own"]]
        mb = lambda ms: sum(m[1] for m in ms) / 1e6
        print(f"\n{name}: {len(members)} copies, {mb(members):.1f} MB; the title read pages of {len(read)} ({mb(read):.1f} MB), "
              f"wrote pages of {len(wrote)} ({mb(wrote):.1f} MB); touched a page that is wholly the copy's own in {len(own)} ({mb(own):.1f} MB)")
        shown = sorted((m for m in members if seen[m]["read"] or seen[m]["wrote"]), key=lambda m: -m[1])[: a.top]
        for start, size in shown:
            entry = seen[(start, size)]
            whole = start % PAGE == 0 and size % PAGE == 0
            pages = -(-(start % PAGE + size) // PAGE)
            by = "; ".join(f"{i.rsplit('.dll', 1)[-1] if 'victory-image' in i else i} {k} {n}" for (i, k), n in entry["by"].most_common(4))
            print(f"  {start:#x}+{size:#x} ({pages} pages{'' if whole else ', shares a page'}): {len(entry['read'])} read, {len(entry['wrote'])} written, "
                  f"{len(entry['own'])} of them wholly its own; "
                  f"in up to {entry['frames']} frames of a window, {len(entry['windows'])} windows"
                  f"{', some through another view' if entry['other'] else ''}; {by}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
