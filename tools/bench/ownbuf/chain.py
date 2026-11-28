"""What the title's threads were found at (VICTORY_CHAIN_SAMPLE_FILE), between two of the file's tables, per frame.

    python tools/bench/ownbuf/chain.py <chain.tsv> [--from S] [--to S] [--top N] [--ab BITS] [--function NAME]

The file holds a table every ten seconds and one at each phase of VICTORY_AB, each all of it since
the sampler began; the tables nearest to --from and --to (seconds since the sampler began; default:
the first and the last) are taken apart. With --ab only the stretches between two tables in which
the switches of VICTORY_AB stood as BITS (a bit each, as the S row's last column says) are added up.
Every figure is per frame presented in what is added up: ms of wall time over all sampled threads,
and of it the ms on a processor (the thread's cycles in that time). --function prints one line for
the title function of that name (title+0x...) and ends.
"""
import argparse
import collections

WAITS = ("NtWait", "ZwWait", "NtDelayExecution", "NtRemoveIoCompletion", "NtSignalAndWait", "NtYieldExecution", "NtUserMsgWait", "NtUserGetMessage")
MAPPED = ("res-pool", "res-p4", "res-p5")


def tables(path):
    out, now = [], None
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            row = line.rstrip("\n").split("\t")
            if row[0] == "S":
                now = {"S": row, "T": {}, "K": {}, "B": {}, "F": {}, "R": {}}
            elif now is None:
                continue
            elif row[0] == "T" and len(row) >= 9:
                now["T"][row[1]] = ([int(row[2]), int(row[3]), int(row[4])], row[5:9])
            elif row[0] == "K" and len(row) >= 14:
                now["K"][tuple(row[1:6] + row[10:14])] = [int(x) for x in row[6:10]]
            elif row[0] == "B" and len(row) >= 7:
                now["B"][tuple(row[1:4])] = [int(x) for x in row[4:7]]
            elif row[0] == "F" and len(row) >= 5:
                now["F"][tuple(row[1:3])] = [int(x) for x in row[3:5]]
            elif row[0] == "R" and len(row) >= 7:
                now["R"][row[1]] = [int(x) for x in row[2:7]]
            elif row[0] == "E":
                out.append(now)
                now = None
    return out


def added(some):
    """Tables added up: every count is one since the sampler began, so the sum of some tables less
    the sum of the tables before each of them is what lies in those stretches."""
    out = {"S": list(some[-1]["S"]), "T": {}, "K": {}, "B": {}, "F": {}, "R": {}}
    for i in (2, 3, 7, 8, 9):
        total = sum(float(t["S"][i]) for t in some)
        out["S"][i] = f"{total:.3f}" if i == 2 else str(int(total))
    for t in some:
        for kind in ("K", "B", "F", "R"):
            for key, v in t[kind].items():
                old = out[kind].get(key)
                out[kind][key] = [x + y for x, y in zip(old, v)] if old else list(v)
        for key, (v, names) in t["T"].items():
            old = out["T"].get(key)
            out["T"][key] = ([x + y for x, y in zip(old[0], v)] if old else list(v), names)
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("file")
    ap.add_argument("--from", dest="start", type=float)
    ap.add_argument("--to", dest="end", type=float)
    ap.add_argument("--top", type=int, default=30)
    ap.add_argument("--ab", type=int)
    ap.add_argument("--function")
    args = ap.parse_args()
    all_ = tables(args.file)
    if len(all_) < 2:
        raise SystemExit(f"{len(all_)} whole tables in {args.file}: two are needed")
    secs = [float(t["S"][2]) for t in all_]
    pick = lambda want, default: default if want is None else min(range(len(all_)), key=lambda i: abs(secs[i] - want))
    first, last = pick(args.start, 0), pick(args.end, len(all_) - 1)
    if args.ab is None:
        a, b = all_[first], all_[last]
        said = f"tables {a['S'][1]} ({a['S'][2]} s) to {b['S'][1]} ({b['S'][2]} s)"
    else:
        # The stretches that end with a table whose phase stood so.
        ends = [i for i in range(first + 1, last + 1) if len(all_[i]["S"]) > 12 and all_[i]["S"][12] == str(args.ab)]
        if not ends:
            raise SystemExit(f"no stretch between tables {first} and {last} with the switches at {args.ab}")
        a, b = added([all_[i - 1] for i in ends]), added([all_[i] for i in ends])
        said = f"{len(ends)} stretches with VICTORY_AB's switches at {args.ab}, between tables {first} ({secs[first]} s) and {last} ({secs[last]} s)"
    sa, sb = a["S"], b["S"]
    frames = max(int(sb[3]) - int(sa[3]), 1)
    hz, rate = float(sb[5]), float(sb[6])
    span = float(sb[2]) - float(sa[2])
    ms = lambda ticks: ticks * 1e3 / hz / frames
    cms = lambda cycles: cycles / rate * 1e3 / hz / frames
    print(f"{said}: {span:.1f} s, {frames} frames, {span * 1e3 / frames:.2f} ms a frame")
    process = (int(sb[7]) - int(sa[7])) / 1e4 / frames
    print(f"the process on processors: {process:.1f} ms a frame = {process / (span * 1e3 / frames):.2f} processors busy on average")
    print(f"the sampler's own thread: {cms(int(sb[9]) - int(sa[9])):.2f} ms a frame on a processor; not counted (the sampler late): {ms(int(sb[8]) - int(sa[8])):.2f} ms a frame")
    print(f"a write fault nothing is done about, instruction to instruction: {sb[10]} ns (measured once at the start); faults without a cell: {sb[11]}")

    def diff(kind, n):
        out = {}
        for key, new in b[kind].items():
            new = new[0] if kind == "T" else new
            old = a[kind].get(key)
            old = (old[0] if kind == "T" else old) if old else [0] * n
            d = [x - y for x, y in zip(new, old)]
            if any(d):
                out[key] = d
        return out

    k = diff("K", 4)
    # The buckets.
    buckets = collections.defaultdict(lambda: [0, 0, 0])
    title, title_how = collections.defaultdict(lambda: [0, 0, 0]), collections.defaultdict(lambda: [0, 0, 0])
    title_above = collections.defaultdict(lambda: [0, 0, 0])
    ours, ours_leaf = collections.defaultdict(lambda: [0, 0, 0]), collections.defaultdict(lambda: [0, 0, 0])
    waits, calls, faults, nowhere = (collections.defaultdict(lambda: [0, 0, 0]) for _ in range(4))
    touching, pointing = collections.defaultdict(lambda: [0, 0, 0]), collections.defaultdict(lambda: [0, 0, 0])
    places = collections.defaultdict(lambda: [0, 0, 0])

    def add(table, key, v):
        t = table[key]
        t[0] += v[0]
        t[1] += v[1]
        t[2] += v[2]

    for (cls, place, how, points, dispatch, leaf, s1, s2, s3), v in k.items():
        above = " < ".join(s for s in (s1, s2, s3) if s)
        if dispatch == "1":
            add(buckets, "an exception being dispatched (a fault)", v)
            add(faults, f"{leaf} < {above}", v)
        elif cls == "0":
            add(buckets, "title code", v)
            add(title, leaf, v)
            add(title_above, f"{leaf} < {above}", v)
            add(places, f"{how} {place}" if place else "no memory operand", v)
            if place in MAPPED:
                add(touching, f"{leaf} {how} {place}", v)
            elif points == "1":
                add(pointing, f"{leaf} ({how} {place})" if place else leaf, v)
            if place:
                add(title_how, f"{leaf} {how} {place}", v)
        elif cls == "1":
            add(buckets, "our code", v)
            add(ours, f"{leaf} < {above}", v)
            add(ours_leaf, leaf, v)
        elif cls == "2" and any(w in leaf for w in WAITS):
            add(buckets, "the system, in a wait", v)
            add(waits, f"{leaf} at {above}", v)
        elif cls == "2":
            add(buckets, "the system, another call", v)
            add(calls, f"{leaf} at {above}", v)
        else:
            add(buckets, "code of no module", v)
            add(nowhere, leaf, v)

    def show(name, table, top):
        if not table:
            return
        print(f"\n{name}: ms a frame, of it on a processor, samples a frame")
        rows = sorted(table.items(), key=lambda r: -r[1][0])
        for key, v in rows[:top]:
            print(f"  {ms(v[0]):8.3f} {cms(v[1]):8.3f} {v[2] / frames:8.2f}  {key}")
        rest = rows[top:]
        if rest:
            print(f"  {ms(sum(v[0] for _, v in rest)):8.3f} {cms(sum(v[1] for _, v in rest)):8.3f} {sum(v[2] for _, v in rest) / frames:8.2f}  ({len(rest)} more)")

    if args.function:
        v, at = title.get(args.function, [0, 0, 0]), [0, 0, 0]
        for key, w in touching.items():
            if key.startswith(args.function + " "):
                at = [x + y for x, y in zip(at, w)]
        print(f"{args.function}: {ms(v[0]):.3f} ms a frame found there, {cms(v[1]):.3f} on a processor, {v[2] / frames:.2f} samples a frame; of it at instructions that touched the mapping {ms(at[0]):.3f} ms ({cms(at[1]):.3f} on a processor)")
        return
    show("where the title's threads were, all of them added up", buckets, 10)
    wall, ran = buckets["title code"][0], buckets["title code"][1]
    print(f"\ntitle code: {ms(wall):.2f} ms a frame found there, {cms(ran):.2f} on a processor; the rest ({ms(wall) - cms(ran):.2f}) stood there without one (not given a processor, or in the kernel for a fault)")
    show("title code by function", title, args.top)
    show("title code by function and the frames above", title_above, args.top)
    show("title code by what the instruction touched", places, 40)
    show("title code whose instruction touched the mapping, by function", touching, args.top)
    show("title code with a register pointing into the mapping (the instruction touched something else)", pointing, args.top)
    show("title instructions that touched the mapping", diff("B", 3), args.top)
    show("our code on the title's threads, by function", ours_leaf, args.top)
    show("our code on the title's threads, by function and the frames above", ours, args.top)
    show("the system in a wait, by call and the first frames of ours or the title's above", waits, args.top)
    show("the system in another call", calls, args.top)
    show("exceptions being dispatched", faults, 20)
    show("code of no module (by page)", nowhere, 10)

    print("\nthreads: ms a frame sampled, on a processor; name; where it leaves the image; its function")
    t = diff("T", 3)
    for key, v in sorted(t.items(), key=lambda r: -r[1][1]):
        name, entry, root, gone = b["T"][key][1]
        print(f"  {ms(v[0]):8.2f} {cms(v[1]):8.2f}  {key:>6} {name:44} {entry:18} {root}{' (ended)' if gone == '1' else ''}")

    r = diff("R", 5)
    if r:
        print("\nthreads by the scheduler's word just before each sample: samples; share on a processor, ready for one, waiting, other; ms a frame ready; context switches a frame")
        frame_ms = span * 1e3 / frames
        for key, v in sorted(r.items(), key=lambda row: -row[1][1]):
            n = max(sum(v[:4]), 1)
            name = b["T"].get(key, ([], ["", "", "", ""]))[1]
            print(f"  {n:8d}  {100 * v[0] / n:5.1f}% {100 * v[1] / n:5.1f}% {100 * v[2] / n:5.1f}% {100 * v[3] / n:5.1f}%  {frame_ms * v[1] / n:7.3f}  {v[4] / frames:8.2f}  {key:>6} {name[0]:32} {name[2]}")
        n = max(sum(sum(v[:4]) for v in r.values()), 1)
        ready = sum(v[1] for v in r.values())
        print(f"  all of them: ready for a processor {100 * ready / n:.2f}% of the samples = {frame_ms * len(r) * ready / n:.3f} ms a frame added up over {len(r)} threads")

    f = diff("F", 2)
    if f:
        count = sum(v[0] for v in f.values())
        ticks = sum(v[1] for v in f.values())
        trip = int(sb[10])
        print(f"\nguard faults: {count / frames:.1f} a frame; {ms(ticks):.3f} ms a frame in the handler ({ticks * 1e6 / hz / max(count, 1):.1f} us a fault); with the round trip {ms(ticks) + count * trip / 1e6 / frames:.3f} ms a frame ({ticks * 1e6 / hz / max(count, 1) + trip / 1e3:.1f} us a fault, fault to resume)")
        regions = collections.defaultdict(lambda: [0, 0])
        for (name, place), v in f.items():
            regions[place][0] += v[0]
            regions[place][1] += v[1]
        print("by region: faults a frame, ms a frame in the handler")
        for place, v in sorted(regions.items(), key=lambda r: -r[1][0]):
            print(f"  {v[0] / frames:8.2f} {ms(v[1]):8.3f}  {place}")
        print("by faulting instruction and region: faults a frame, us a fault in the handler")
        rows = sorted(f.items(), key=lambda r: -r[1][0])
        for (name, place), v in rows[: args.top + 10]:
            print(f"  {v[0] / frames:8.2f} {v[1] * 1e6 / hz / max(v[0], 1):8.1f}  {name} ({place})")
        rest = rows[args.top + 10 :]
        if rest:
            print(f"  {sum(v[0] for _, v in rest) / frames:8.2f}           ({len(rest)} more instructions)")


if __name__ == "__main__":
    main()
