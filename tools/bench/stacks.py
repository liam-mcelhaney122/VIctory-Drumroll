#!/usr/bin/env python3
"""Poor man's sampling profiler for a running victory.exe, no administrator rights needed.

    python tools/bench/stacks.py --pid 1234 --samples 25 --out stacks

Each sample attaches cdb (Debugging Tools for Windows) non-invasively, prints every thread's
stack and detaches; the process is suspended for the moment of the dump only. The folded result
tells where threads are: running in which of our functions, or waiting under which of them.

Symbols come from the .pdb beside the exe (a release build has line tables, which is enough for
function names). Title code has no symbols and shows as `title+rva`.

As the harness's hook:
    bench.py run ... --on-sample "python <repo>/tools/bench/stacks.py --pid {pid} --samples 25 --out {out}/stacks"
"""
from __future__ import annotations

import argparse
import collections
import json
import re
import subprocess
import sys
import time
from pathlib import Path

CDB_CANDIDATES = [
    r"C:\Program Files (x86)\Windows Kits\10\Debuggers\x64\cdb.exe",
    r"C:\Program Files\Windows Kits\10\Debuggers\x64\cdb.exe",
]
THREAD = re.compile(r"Id: [0-9a-f]+\.([0-9a-f]+) Suspend")
# `k` prints "child-sp return-address call-site"; inlined frames have no addresses.
FRAME = re.compile(r"^(?:[0-9a-f]{2} )?(?:[0-9a-f]{8}`[0-9a-f]{8} [0-9a-f]{8}`[0-9a-f]{8}|\(Inline Function\) -+`-+)\s+(.+?)\s*$")
OFFSET = re.compile(r"\+0x[0-9a-f]+$")

# Innermost frames that mean "this thread is not on a CPU".
WAITS = (
    "NtWaitFor", "ZwWaitFor", "NtDelayExecution", "ZwDelayExecution", "WaitForSynchronizationObject", "NtUserMessageCall", "NtRemoveIoCompletion", "NtWaitForWorkViaWorkerFactory",
    "NtWaitForAlertByThreadId", "NtSignalAndWaitForSingleObject", "NtUserMsgWaitForMultipleObjectsEx",
    "NtUserGetMessage", "NtReadFile", "NtDeviceIoControlFile", "NtYieldExecution",
    "NtWaitForKeyedEvent", "NtWaitForDebugEvent", "NtGdiDdDDIWaitForVerticalBlankEvent",
)


def name_of(site: str) -> str:
    site = OFFSET.sub("", site.strip())
    if site.startswith("victory_image_") or site.startswith("victory-image-"):
        return "title"
    if site.startswith("0x") or re.fullmatch(r"[0-9a-f`]+", site):
        return "unknown"
    return site


def parse(text: str):
    """Yields one list of frames (innermost first) per thread."""
    frames = None
    for line in text.splitlines():
        if THREAD.search(line):
            if frames:
                yield frames
            frames = []
            continue
        m = FRAME.match(line)
        if m and frames is not None:
            frames.append(name_of(m.group(1)))
    if frames:
        yield frames


def fold(dumps):
    running_self = collections.Counter()      # innermost frame of running threads
    running_ours = collections.Counter()      # innermost victory! frame of running threads
    running_incl = collections.Counter()      # every distinct victory! frame on a running stack
    waiting_ours = collections.Counter()      # innermost victory! frame of waiting threads
    stacks = collections.Counter()            # running stacks, victory frames only, outermost;..;innermost
    totals = collections.Counter()
    for text in dumps:
        for frames in parse(text):
            if not frames:
                continue
            totals["threads"] += 1
            top = frames[0]
            waiting = any(w in top for w in WAITS)
            ours = [f for f in frames if f.startswith("victory!")]
            if waiting:
                totals["waiting"] += 1
                if ours:
                    waiting_ours[ours[0] + "  <-  " + top] += 1
                continue
            totals["running"] += 1
            running_self[top] += 1
            if ours:
                running_ours[ours[0]] += 1
                for f in set(ours):
                    running_incl[f] += 1
                stacks[";".join(reversed(ours[:12]))] += 1
            elif "title" in frames:
                running_ours["(title code, not in the runtime)"] += 1
            else:
                running_ours["(other: " + top.split("!")[0] + ")"] += 1
    return totals, running_self, running_ours, running_incl, waiting_ours, stacks


def table(counter, total, n):
    lines = []
    for name, count in counter.most_common(n):
        lines.append(f"{count:6d} {100.0 * count / max(1, total):5.1f}%  {name}")
    return "\n".join(lines)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--pid", type=int, default=0)
    ap.add_argument("--refold", action="store_true", help="fold the sample-*.txt already in --out again")
    ap.add_argument("--samples", type=int, default=25)
    ap.add_argument("--interval", type=float, default=1.0, help="seconds between samples")
    ap.add_argument("--depth", type=int, default=48)
    ap.add_argument("--symbols", help="folder with victory.pdb (default: the exe's folder, found by cdb)")
    ap.add_argument("--out", required=True, help="output folder")
    ap.add_argument("--top", type=int, default=60)
    args = ap.parse_args()

    cdb = next((p for p in CDB_CANDIDATES if Path(p).is_file()), None)
    if not cdb:
        print("cdb.exe not found (Windows SDK: Debugging Tools for Windows)", file=sys.stderr)
        return 1
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    dumps = []
    if args.refold:
        dumps = [f.read_text(encoding="utf-8", errors="replace") for f in sorted(out.glob("sample-*.txt"))]
    for i in range(0 if args.refold else args.samples):
        command = [cdb, "-pv", "-p", str(args.pid)]
        if args.symbols:
            command += ["-y", args.symbols]
        command += ["-c", f"~*k {args.depth};qd"]
        started = time.time()
        try:
            done = subprocess.run(command, capture_output=True, text=True, errors="replace", timeout=120,
                                  creationflags=0x08000000)
        except subprocess.TimeoutExpired:
            print(f"sample {i}: cdb timed out", file=sys.stderr)
            continue
        if "Id:" not in done.stdout:
            print(f"sample {i}: no stacks (process gone?)", file=sys.stderr)
            break
        dumps.append(done.stdout)
        (out / f"sample-{i:03d}.txt").write_text(done.stdout, encoding="utf-8")
        time.sleep(max(0.0, args.interval - (time.time() - started)))

    totals, running_self, running_ours, running_incl, waiting_ours, stacks = fold(dumps)
    run = totals["running"]
    report = [
        f"{len(dumps)} samples, {totals['threads']} thread stacks: {run} running, {totals['waiting']} waiting",
        f"(about {run / max(1, len(dumps)):.1f} threads running per sample)",
        "", "== running threads: innermost frame (self) ==", table(running_self, run, args.top),
        "", "== running threads: innermost runtime function ==", table(running_ours, run, args.top),
        "", "== running threads: runtime functions anywhere on the stack (inclusive) ==",
        table(running_incl, run, args.top),
        "", "== waiting threads: which runtime function waits, and on what ==",
        table(waiting_ours, totals["waiting"], args.top),
        "", "== running stacks (runtime frames only, outermost first) ==", table(stacks, run, 40),
    ]
    text = "\n".join(report)
    (out / "report.txt").write_text(text, encoding="utf-8")
    (out / "folded.json").write_text(json.dumps({
        "totals": totals, "running_self": running_self.most_common(300),
        "running_ours": running_ours.most_common(300), "running_inclusive": running_incl.most_common(300),
        "waiting_ours": waiting_ours.most_common(300), "stacks": stacks.most_common(300),
    }, indent=1), encoding="utf-8")
    print(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
