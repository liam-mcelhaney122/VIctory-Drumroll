"""What the frame waits on, from a run's timeline summaries (timeline.<second>.txt), added up over
the windows given and stated per frame. Reads only.

    python -I tl_rank.py <timeline.N.txt>... [--top 30] [--skip-over MS]

Per section of the summaries: the chain behind the present by cause (and, from the chain's own
listing, by whose thread each part ran on), the card's running and idle time, the threads' running
time by owner, the spans and kernel calls, the render thread's waits, the title's Sleep waits.
A window whose mean frame is over --skip-over ms is listed and left out of the sums (a hitch).
Every figure is a mean per frame over the frames of the windows kept.
"""
import argparse
import collections
import re

ap = argparse.ArgumentParser()
ap.add_argument("files", nargs="+")
ap.add_argument("--top", type=int, default=30)
ap.add_argument("--skip-over", type=float, default=0.0)
a = ap.parse_args()

HEAD = re.compile(r"^(\d+) frames in ([\d.]+) ms \(([\d.]+) ms a frame\); (\d+) events")
FRAME = re.compile(r"^frame of ([\d.]+) ms, present on (\d+) ")
MS = re.compile(r"^\s+([\d.]+) ms\s+(.*)$")
THREAD = re.compile(r"^\s+([\d.]+) ran\s+([\d.]+) waited\s+(\d+) (\".*?\"|\(.*?\))\s*(.*)$")
PART = re.compile(r"^\s+([\d.]+) \+\s*([\d.]+)\s+(\d+) (\".*?\"|\(.*?\))\s+(.*)$")
SPAN = re.compile(r"^\s+([\d.]+) ms in\s+([\d.]+), longest\s+([\d.]+)\s+(.*)$")
CALL = re.compile(r"^\s+([\d.]+) ms in\s+([\d.]+)\s+(.*)$")
CARD = re.compile(r"^the card, per frame: ([\d.]+) ms running ([\d.]+) submissions, ([\d.]+) ms idle between them")
IMAGE = re.compile(r"victory-image-([0-9a-f]{16})")


def owner(label):
    """Whose thread a label is."""
    n = label.strip('"')
    if label.startswith("("):
        if "victory-image-" in label:
            return "title"
        if label.startswith("(nv") or label.startswith("(d3d") or label.startswith("(dxg") or label.startswith("(D3D"):
            return "the driver and the runtime"
        return "other threads of the process"
    if n == "title-main":
        return "title"
    if n == "victory-submit":
        return "our submitting thread"
    if n.startswith("victory-list"):
        return "our list threads"
    if n in ("victory-relay", "victory-late-wait") or n.startswith(("victory-land-", "victory-under-", "victory-views-", "victory-records-")):
        return "our relay and landing"
    if n == "victory-heap-sync":
        return "our heap sync"
    if n.startswith("dstorage"):
        return "our DirectStorage workers"
    if n.startswith("D3D Background"):
        return "the driver and the runtime"
    if n in ("victory-sample", "victory-timeline", "victory dense capture", "victory-caption", "victory-meter"):
        return "this run's diagnostics (timeline, capture)"
    if n.startswith("victory-pipelines"):
        return "our pipeline workers"
    if n.startswith("victory-wide") or n in ("victory-aside", "victory-known", "victory-trim", "victory-card-awake", "victory-card-clock"):
        return "our other helpers"
    if "XMA" in n:
        return "our audio decoder"
    return "our other threads" if n.startswith("victory") else "other threads of the process"


class Window:
    def __init__(self, path):
        self.path = path
        self.frames, self.ms, self.mean = 0, 0.0, 0.0
        self.frame_ms, self.present = [], None
        self.chain, self.by_thread = {}, {}
        self.parts = collections.Counter()  # (tid, label, cause) -> ms over the window
        self.card = None
        self.card_idle = {}
        self.threads = {}  # (tid, label) -> (ran, waited, spans text)
        self.spans, self.waits, self.calls = {}, [], {}
        section = None
        for raw in open(path, encoding="utf-8", errors="replace"):
            line = raw.rstrip("\n")
            if (m := HEAD.match(line)):
                self.frames, self.ms, self.mean = int(m.group(1)), float(m.group(2)), float(m.group(3))
                continue
            if (m := FRAME.match(line)):
                self.frame_ms.append(float(m.group(1)))
                self.present = m.group(2)
                section = "frame"
                continue
            if line and not line.startswith(" "):
                if line.startswith("the chain back through all frames"):
                    section = "chain"
                elif line.startswith("by thread, per frame"):
                    section = "by_thread"
                elif line.startswith("that chain, oldest first"):
                    section = "parts"
                elif (m := CARD.match(line)):
                    self.card = (float(m.group(1)), float(m.group(2)), float(m.group(3)))
                    section = "card"
                elif line.startswith("threads, per frame"):
                    section = "threads"
                elif line.startswith("spans and kernel calls"):
                    section = "spans"
                elif line.startswith("waits of 50 us or more"):
                    section = "waits"
                elif line.startswith("list calls of 50 us or more"):
                    section = "calls"
                else:
                    section = None
                continue
            if section == "chain" and (m := MS.match(line)):
                self.chain[m.group(2)] = float(m.group(1))
            elif section == "by_thread" and (m := MS.match(line)):
                self.by_thread[m.group(2)] = float(m.group(1))
            elif section == "parts" and (m := PART.match(line)):
                self.parts[(m.group(3), m.group(4), m.group(5).strip())] += float(m.group(2))
            elif section == "card" and (m := MS.match(line)):
                self.card_idle[m.group(2)] = float(m.group(1))
            elif section == "threads" and (m := THREAD.match(line)):
                self.threads[(m.group(3), m.group(4))] = (float(m.group(1)), float(m.group(2)), m.group(5).strip())
            elif section == "spans" and (m := SPAN.match(line)):
                self.spans[m.group(4)] = (float(m.group(1)), float(m.group(2)), float(m.group(3)))
            elif section == "waits" and (m := SPAN.match(line)):
                self.waits.append((float(m.group(1)), float(m.group(2)), float(m.group(3)), m.group(4)))
            elif section == "calls" and (m := CALL.match(line)):
                self.calls[m.group(3)] = (float(m.group(1)), float(m.group(2)))


windows = [Window(p) for p in a.files]
main_image = None
for w in windows:
    for (_tid, label) in w.threads:
        if (m := IMAGE.search(label)) and "+0x2215ea1" in label:
            main_image = m.group(1)
            break


def short(text):
    if main_image:
        text = text.replace(f"victory-image-{main_image}", "title")
    return text


print("windows:")
kept = []
for w in windows:
    out = a.skip_over and w.mean > a.skip_over
    print(f"  {w.path[-17:]:>17s}: {w.frames} frames, {w.mean:6.1f} ms a frame; frames {' '.join(f'{f:.0f}' for f in w.frame_ms)}{'   LEFT OUT' if out else ''}")
    if not out:
        kept.append(w)
frames = sum(w.frames for w in kept)
print(f"kept: {len(kept)} windows, {frames} frames, {sum(w.ms for w in kept) / frames:.1f} ms a frame\n")


def mean(pick):
    """Per frame over the kept windows: {key: value}, each window's value weighted by its frames."""
    total = collections.Counter()
    for w in kept:
        for k, v in pick(w).items():
            total[k] += v * w.frames
    return {k: v / frames for k, v in total.items()}


def table(title, rows, top=None, fmt="{:8.2f} ms  {}"):
    print(title)
    for k, v in sorted(rows.items(), key=lambda kv: -kv[1])[: top or a.top]:
        print("  " + fmt.format(v, short(k)))
    print(f"  {sum(rows.values()):8.2f} ms  all {len(rows)} rows\n")


present = {w.present for w in kept}
presenter = present.pop() if len(present) == 1 else None
# The render thread: the one whose wait is the fence's (ours, VICTORY_FENCE_WAIT) or the title's
# poll with Sleep beside it.
render = None
for w in kept:
    for _ms, _n, _lg, text in w.waits:
        if "fencewait::poll" in text or "+0x4fb0c2" in text:
            render = text.strip().split(" ", 1)[0]
            break
    if render:
        break

# The title's threads by where they idle (their largest wait's place), to tell the kinds apart.
idle_at = {}
for w in kept:
    best = {}
    for ms, _n, _longest, text in w.waits:
        cells = [c.strip() for c in text.split(" | ")]
        if len(cells) < 3:
            continue
        tid = cells[0].split(" ", 1)[0]
        where = cells[1]
        if ms > best.get(tid, (0, ""))[0]:
            best[tid] = (ms, where)
    for tid, (_ms, where) in best.items():
        idle_at.setdefault(tid, collections.Counter())[where] += 1
idle_at = {tid: c.most_common(1)[0][0] for tid, c in idle_at.items()}


def kind(tid, label):
    o = owner(label)
    if o != "title":
        return o
    if tid == render:
        return "title: the render thread (it waits for the fence)"
    if tid == presenter:
        return "title: the presenting thread"
    if label.strip('"') == "title-main":
        return "title: title-main"
    where = short(idle_at.get(tid, "no wait of 50 us seen"))
    where = where.split(" < ")[0]
    return f"title: threads idling in {where}"


chain = mean(lambda w: w.chain)
table("the chain behind the present, per frame, by cause (the summaries' own table):", chain)

# The chain's parts by whose thread they ran on (parts of 0.15 ms or more only).
by_kind, by_kind_cause = collections.Counter(), collections.Counter()
for w in kept:
    for (tid, label, cause), ms in w.parts.items():
        k = kind(tid, label)
        by_kind[k] += ms / frames
        by_kind_cause[(k, cause)] += ms / frames
listed = sum(by_kind.values())
print(f"the chain's listed parts (0.15 ms or more: {listed:.2f} of {sum(chain.values()):.2f} ms a frame), by whose thread, then by cause:")
for k, v in sorted(by_kind.items(), key=lambda kv: -kv[1]):
    print(f"  {v:8.2f} ms  {k}")
    causes = sorted(((c, ms) for (kk, c), ms in by_kind_cause.items() if kk == k), key=lambda cm: -cm[1])
    for c, ms in causes[:8]:
        if ms >= 0.05:
            print(f"      {ms:8.2f}  {short(c)}")
print()

cards = [w.card for w in kept if w.card]
if cards:
    n = sum(w.frames for w in kept if w.card)
    run = sum(w.card[0] * w.frames for w in kept if w.card) / n
    subs = sum(w.card[1] * w.frames for w in kept if w.card) / n
    idle = sum(w.card[2] * w.frames for w in kept if w.card) / n
    print(f"the card, per frame: {run:.2f} ms running {subs:.1f} submissions, {idle:.2f} ms idle between them")
    for w in kept:
        if w.card:
            print(f"    {w.path[-17:]}: {w.card[0]:.2f} running, {w.card[2]:.2f} idle")
    table("  of the idle time, by what the chain to the next submission was:", mean(lambda w: w.card_idle), top=14)

ran, waited, count = collections.Counter(), collections.Counter(), collections.Counter()
single = {}
for w in kept:
    seen = collections.Counter()
    for (tid, label), (r, wt, spans) in w.threads.items():
        if label.strip('"') == "victory-sample" and r == 0.0:
            continue
        k = kind(tid, label)
        ran[k] += r * w.frames / frames
        waited[k] += wt * w.frames / frames
        seen[k] += 1
        key = f"{tid} {label}" if owner(label) == "title" else label
        prev = single.get(key, (0.0, 0.0, ""))
        single[key] = (prev[0] + r * w.frames / frames, prev[1] + wt * w.frames / frames, spans or prev[2])
    for k, n in seen.items():
        count[k] = max(count[k], n)
print("threads' running time per frame, by owner (ran ms; threads; their wrapped waiting ms):")
for k, v in sorted(ran.items(), key=lambda kv: -kv[1]):
    print(f"  {v:8.1f} ran  {count[k]:3d} threads  {waited[k]:8.1f} waited  {k}")
print(f"  {sum(ran.values()):8.1f} ran  all\n")
print(f"the {a.top} threads that ran most, per frame (spans as the last window kept gives them):")
for key, (r, wt, spans) in sorted(single.items(), key=lambda kv: -kv[1][0])[: a.top]:
    print(f"  {r:6.1f} ran {wt:6.1f} waited  {short(key):58s} {short(spans)[:150]}")
print()

spans = mean(lambda w: {k: v[0] for k, v in w.spans.items()})
counts = mean(lambda w: {k: v[1] for k, v in w.spans.items()})
longest = {}
for w in kept:
    for k, v in w.spans.items():
        longest[k] = max(longest.get(k, 0.0), v[2])
print("spans and kernel calls, all threads, per frame (a span counts what lies in it): ms, calls, longest")
for k, v in sorted(spans.items(), key=lambda kv: -kv[1])[: a.top + 20]:
    print(f"  {v:8.2f} ms in {counts[k]:8.1f}, longest {longest[k]:7.2f}  {short(k)}")
print("\nthe submitting thread's steps (spans named submit: and the line:), per frame: ms, calls, longest")
for k, v in sorted(spans.items(), key=lambda kv: -kv[1]):
    if k.startswith(("submit:", "the line:")):
        print(f"  {v:8.2f} ms in {counts[k]:8.1f}, longest {longest[k]:7.2f}  {k}")
print("\nspans of the views' and descriptors' writes on the title's threads, per frame:")
for k, v in sorted(spans.items(), key=lambda kv: -kv[1]):
    if "descriptor" in k or "view written" in k:
        print(f"  {v:8.2f} ms in {counts[k]:8.1f}, longest {longest[k]:7.2f}  {k}")
KERNEL = re.compile(r"^(kernel: )?((Get|Reset)WriteWatch|Virtual\w+|(Un)?MapViewOfFile\w*|Nt\w+|Zw\w+|FlushInstructionCache|DiscardVirtualMemory)$")
kernel = {k: v for k, v in spans.items() if KERNEL.match(k)}
print(f"  kernel calls together: {sum(kernel.values()):.2f} ms a frame ({', '.join(f'{k} {v:.2f} in {counts[k]:.1f}' for k, v in sorted(kernel.items(), key=lambda kv: -kv[1])[:8])})\n")

# The render thread's waits and the title's Sleep waits.
waits = collections.Counter()
wcount = collections.Counter()
wlong = {}
for w in kept:
    for ms, n, lg, text in w.waits:
        waits[text] += ms * w.frames / frames
        wcount[text] += n * w.frames / frames
        wlong[text] = max(wlong.get(text, 0.0), lg)
if render:
    print(f"the render thread's ({render}) waits of 50 us or more, per frame: ms, waits, longest | what at where | ended by")
    rows = [(t, v) for t, v in waits.items() if t.startswith(render + " ")]
    for t, v in sorted(rows, key=lambda tv: -tv[1])[:14]:
        print(f"  {v:8.2f} ms in {wcount[t]:6.1f}, longest {wlong[t]:7.2f}  {short(t.split(' | ', 1)[1])[:230]}")
    print()
print("the title's Sleep waits of 50 us or more, per frame, by calling place:")
sleeps = collections.Counter()
scount = collections.Counter()
for t, v in waits.items():
    cells = [c.strip() for c in t.split(" | ")]
    if len(cells) >= 2 and cells[1].startswith("Sleep at"):
        place = short(cells[1])
        sleeps[place] += v
        scount[place] += wcount[t]
for place, v in sorted(sleeps.items(), key=lambda kv: -kv[1])[:12]:
    print(f"  {v:8.2f} ms in {scount[place]:7.1f}  {place[:200]}")
print(f"  {sum(sleeps.values()):8.2f} ms  all\n")

print("waits ended by our threads, on the title's threads, per frame (a wait we end; top):")
rows = []
for t, v in waits.items():
    cells = [c.strip() for c in t.split(" | ")]
    if len(cells) < 3:
        continue
    tid, _, label = cells[0].partition(" ")
    if owner(label) == "title" and '"victory' in cells[2]:
        rows.append((v, wcount[t], wlong[t], kind(tid, label), cells[1], cells[2]))
for v, n, lg, k, where, ended in sorted(rows, reverse=True)[:14]:
    print(f"  {v:8.2f} ms in {n:6.1f}, longest {lg:7.2f}  {k} | {short(where)[:120]} | {ended}")
print()

calls = mean(lambda w: {k: v[0] for k, v in w.calls.items()})
table("list calls of 50 us or more, per frame:", calls, top=8)
