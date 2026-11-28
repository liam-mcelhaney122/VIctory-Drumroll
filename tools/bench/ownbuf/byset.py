"""Numbers of the owned buffer's per-frame lines by A/B set: the median over the lines of each set's
phases in the world (a line within a second of a phase's start is left out). Reads only.

    python byset.py <bench folder of the run> [--world 1000]
"""
import datetime
import re
import statistics
import sys
from pathlib import Path

folder = Path(sys.argv[1])
world = float(sys.argv[sys.argv.index("--world") + 1]) if "--world" in sys.argv else 1000.0
ansi = re.compile(r"\x1b\[[0-9;]*m")
stamp = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z")
phase = re.compile(r"A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+), (\d+) draws a frame")
PATS = [
    ("take_batch ms on the submitting thread", r"([\d.]+) ms on the submitting thread"),
    ("joined: MB looked at", r"joined, at submission: [\d.]+ tellings, ([\d.]+) MB looked at"),
    ("joined: MB sent", r"joined, at submission: [\d.]+ tellings, [\d.]+ MB looked at, ([\d.]+) MB sent"),
    ("joined: pieces", r"joined, at submission: [\d.]+ tellings, [\d.]+ MB looked at, [\d.]+ MB sent in (\d+) pieces"),
    ("joined: ms", r"joined, at submission: [^;\]]*pieces, ([\d.]+) ms"),
    ("reads: MB looked at", r"submitted lists read: [\d.]+ tellings, ([\d.]+) MB looked at"),
    ("reads: MB sent", r"submitted lists read: [\d.]+ tellings, [\d.]+ MB looked at, ([\d.]+) MB sent"),
    ("reads: ms", r"submitted lists read: [^;\]]*pieces, ([\d.]+) ms"),
    ("heap at submission: MB named", r"material heap at submission: [\d.]+ tellings naming ([\d.]+) MB"),
    ("arenas at submission: MB named", r"arenas at submission: [\d.]+ tellings naming ([\d.]+) MB"),
    ("net: KB sent", r"net[^;\]]*?([\d.]+) KB sent"),
    ("fills on the card from B", r"now (?:true|false)\): ([\d.]+) \("),
    ("fills on the card from B KB", r"now (?:true|false)\): [\d.]+ \(([\d.]+) KB"),
    ("fills out of the pool on the processor", r"fills out of the pool on the processor: ([\d.]+)"),
    ("heap told by reads: sources", r"VICTORY_OWN_BUFFER_HEAP_READS\) per frame: ([\d.]+) fills"),
    ("heap told by reads: KB named", r"told at their submission \(([\d.]+) KB named"),
    ("submissions", r"([\d.]+) submissions;"),
    # The redirect's lines (VICTORY_OWN_BUFFER_REDIRECT): reads of B's mapping the layer still makes.
    ("redirect: counted reads of the mapping", r"as far as they are counted: ([\d.]+) reads"),
    ("redirect: counted reads, KB", r"as far as they are counted: [\d.]+ reads of ([\d.]+) KB"),
    ("redirect: counted reads, ms", r"as far as they are counted: [\d.]+ reads of [\d.]+ KB, ([\d.]+) ms"),
    ("redirect: records out of the mapping, ms", r"see the records' line\): [\d.]+ reads of [\d.]+ KB, ([\d.]+) ms"),
    ("redirect: copies of title memory out of it, ms", r"the first four among them\): [\d.]+ reads of [\d.]+ KB, ([\d.]+) ms"),
    ("redirect: copies of title memory out of it, KB", r"the first four among them\): [\d.]+ reads of ([\d.]+) KB"),
    ("redirect: sync out of the mapping, ms", r"runs of marked slots\): [\d.]+ reads of [\d.]+ KB, ([\d.]+) ms"),
    ("redirect: title copies at their place, ms", r"title copies at their place: [\d.]+ reads of [\d.]+ KB, ([\d.]+) ms"),
    ("redirect: title copies at the submission, ms", r"title copies at the submission: [\d.]+ reads of [\d.]+ KB, ([\d.]+) ms"),
    ("records: read from the side store", r"on the mapping: ([\d.]+) from the side store"),
    ("records: from the side store, ms", r"from the side store \(([\d.]+) ms"),
    ("records: read out of the mapping", r"us a read\), ([\d.]+) out of the mapping"),
    ("records: out of the mapping, ms", r"out of the mapping \(([\d.]+) ms"),
    ("records: differed (a line)", r"compared: (\d+) differed"),
    ("records: agreed at a second look (a line)", r"differed, (\d+) more agreed"),
    ("sync: runs from the side store", r"the sync: ([\d.]+) runs"),
    ("sync: slots differed (a line)", r"out of the mapping (\d+) slots differed"),
    ("side store: records from our calls", r"the side store got ([\d.]+) records"),
    ("side store: KB from copies", r"records from our calls and ([\d.]+) KB"),
    ("copies beside B: from B on the card", r"B itself\); ([\d.]+) copies given"),
    ("copies beside B: from B on the card, KB", r"from B on the card, ([\d.]+) KB"),
    ("copies beside B: read whole", r"; ([\d.]+) refreshes READ WHOLE"),
    ("copies beside B: read whole, KB", r"READ WHOLE out of the mapping, ([\d.]+) KB"),
    # Run 24: placed copies out of the mapping, the sentinel, the forgetting.
    ("placed out of the mapping: left to the landing", r"REDIRECT_PLACED\): ([\d.]+) left to the landing"),
    ("placed out of the mapping: left to the landing, KB", r"left to the landing, ([\d.]+) KB"),
    ("placed out of the mapping: read all the same", r"; ([\d.]+) read on the processor all the same"),
    ("sentinel: frames (a line)", r"(\d+) sentinel frames"),
    ("sentinel: records compared (a line)", r"(\d+) records compared"),
    ("sentinel: agreed (a line)", r"records compared, (\d+) agreed"),
    ("sentinel: agreed at a second look (a line)", r"agreed, (\d+) more agreed at a second look; differing by kind"),
    ("sentinel: (1) both device records, not the same", r"\(1\) [^:;]*: (\d+)"),
    ("sentinel: (2) mapping a device record, side none", r"\(2\) [^:;]*: (\d+)"),
    ("sentinel: (3) mapping other data, side an old record", r"\(3\) [^:;]*: (\d+)"),
    ("sentinel: (4) neither a device record", r"\(4\) [^:;]*: (\d+)"),
    ("forget: blocks", r"per frame: ([\d.]+) blocks,"),
    ("forget: MB", r"blocks, ([\d.]+) MB,"),
    ("forget: ms", r"blocks, [\d.]+ MB, ([\d.]+) ms"),
    ("forget: takes left alone", r"ms; ([\d.]+) takes left alone"),
]
pats = [(n, re.compile(p)) for n, p in PATS]


def when(line):
    m = stamp.match(line)
    return datetime.datetime.fromisoformat(m.group(1)[:26]).timestamp() if m else None


phases, lines = [], []
with open(folder / "run.log", encoding="utf-8", errors="replace") as f:
    for raw in f:
        line = ansi.sub("", raw)
        t = when(line)
        if t is None:
            continue
        m = phase.search(line)
        if m:
            phases.append((t, int(m.group(2)), m.group(3), float(m.group(8))))
        elif "own buffer" in line:
            lines.append((t, line))
sets = {}
before = None
for end, bits, names, draws in phases:
    start = before if before is not None else end - 8
    before = end
    if draws < world:
        continue
    s = sets.setdefault(bits, {"names": names, "got": {n: [] for n, _ in pats}})
    for t, line in lines:
        if start + 1.0 <= t <= end:
            for n, p in pats:
                m = p.search(line)
                if m:
                    s["got"][n].append(float(m.group(1)))
for bits in sorted(sets):
    print(f"set {bits} [{sets[bits]['names']}]")
    for n, _ in pats:
        v = sets[bits]["got"][n]
        if v:
            print(f"    {n:52s} median {statistics.median(v):9.2f}  mean {statistics.fmean(v):9.2f}  sum {sum(v):11.1f}  ({len(v)} lines)")
