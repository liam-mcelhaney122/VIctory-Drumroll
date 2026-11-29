"""The timeline summary's 'threads, per frame: running, waiting ...' section summed by group of
threads (the title's threads, list threads, submit, aside, views/landing, streaming, heap-sync,
sample/meter, other of ours), and the title's threads' spans of ours summed by span name.
Usage: python -I tlgroups.py name=timeline.txt ..."""
import re
import sys
from collections import defaultdict

ROW = re.compile(r"^\s*([0-9.]+) ran\s+([0-9.]+) waited\s+(\d+) (\"[^\"]*\"|\([^)]*\))\s*(.*)$")
SPAN = re.compile(r"([^,]+?) ([0-9.]+)(?:,|$)")


def group(name):
    if name.startswith("(victory-image"):
        return "title"
    n = name.strip('"')
    for prefix, g in (("victory-list-pool", "list pool"), ("victory-list", "list threads"), ("victory-submit", "submit"), ("victory-aside", "aside"),
                      ("victory-views", "views (landing jobs)"), ("dstorage", "streaming"), ("victory-heap-sync", "heap-sync"),
                      ("victory-sample", "sampler/meter"), ("victory-meter", "sampler/meter")):
        if n.startswith(prefix):
            return g
    return "other"


for arg in sys.argv[1:]:
    label, _, path = arg.partition("=")
    text = open(path, encoding="utf-8").read()
    head = text.splitlines()[0]
    sec = text.split("threads, per frame: running, waiting in what is wrapped, outermost spans of ours", 1)[1].split("spans and kernel calls", 1)[0]
    ran, waited, count = defaultdict(float), defaultdict(float), defaultdict(int)
    title_spans = defaultdict(float)
    for line in sec.splitlines():
        m = ROW.match(line)
        if not m:
            continue
        g = group(m.group(4))
        ran[g] += float(m.group(1))
        waited[g] += float(m.group(2))
        count[g] += 1
        if g == "title":
            for s in SPAN.finditer(m.group(5)):
                title_spans[s.group(1).strip()] += float(s.group(2))
    print(f"== {label}: {head}")
    for g in sorted(ran, key=lambda g: -ran[g]):
        print(f"   {g:22} {count[g]:3} threads  ran {ran[g]:7.1f} ms a frame  waited {waited[g]:7.1f}")
    top = sorted(title_spans.items(), key=lambda kv: -kv[1])[:10]
    print("   title threads' spans of ours (ms a frame, summed): " + "; ".join(f"{k} {v:.1f}" for k, v in top))
