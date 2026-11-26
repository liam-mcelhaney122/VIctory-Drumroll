#!/usr/bin/env python3
"""Who waits for which lock: folds the stack samples of tools/bench/stacks.py by the runtime
function that is blocked.

    python tools/bench/lockwaits.py <run folder>/stacks [--top 40]

A thread blocked on a std Mutex, RwLock, Condvar or Once shows `futex::wait_on_address` as its
innermost runtime frame, which says nothing. This prints, for every blocked thread sample, the
first frames above the std/core/alloc ones (the function that took the lock and its callers), and
the same for threads blocked in the kernel on an event or a handle. Counts are thread samples;
with N samples taken, a count of N means one thread stood there the whole time.
"""
from __future__ import annotations

import argparse
import collections
import re
import sys
from pathlib import Path

THREAD = re.compile(r"Id: [0-9a-f]+\.([0-9a-f]+) Suspend.*?(?:\"([^\"]*)\")?\s*$")
FRAME = re.compile(r"^(?:[0-9a-f]{2} )?(?:[0-9a-f]{8}`[0-9a-f]{8} [0-9a-f]{8}`[0-9a-f]{8}|\(Inline Function\) -+`-+)\s+(.+?)\s*$")
OFFSET = re.compile(r"\+0x[0-9a-f]+$")
GENERIC = re.compile(r"<.*")
STD = ("victory!std::", "victory!core::", "victory!alloc::", "victory!windows::", "victory!windows_core::")
WAITS = ("NtWaitFor", "ZwWaitFor", "NtDelayExecution", "ZwDelayExecution", "NtRemoveIoCompletion",
         "NtWaitForWorkViaWorkerFactory", "NtSignalAndWaitForSingleObject", "NtUserMsgWaitForMultipleObjectsEx",
         "NtUserGetMessage", "NtReadFile", "NtYieldExecution", "WaitForSynchronizationObject", "NtUserMessageCall")


def stacks(text: str):
    frames, name = None, ""
    for line in text.splitlines():
        m = THREAD.search(line)
        if m:
            if frames:
                yield name, frames
            frames, name = [], (m.group(2) or "")
            continue
        f = FRAME.match(line)
        if f and frames is not None:
            site = OFFSET.sub("", f.group(1))
            if site.startswith("victory_image_") or site.startswith("victory-image-"):
                site = "title"
            frames.append(site)
    if frames:
        yield name, frames


def short(frame: str) -> str:
    return GENERIC.sub("", frame.replace("victory!", ""))


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("folder")
    ap.add_argument("--top", type=int, default=40)
    ap.add_argument("--depth", type=int, default=5)
    args = ap.parse_args()
    files = sorted(Path(args.folder).glob("sample-*.txt"))
    if not files:
        print("no sample-*.txt there", file=sys.stderr)
        return 1
    locks = collections.Counter()
    lock_first = collections.Counter()
    kernel = collections.Counter()
    running = collections.Counter()
    by_thread: dict[str, collections.Counter] = {}
    title_waits = collections.Counter()
    for file in files:
        for _name, frames in stacks(file.read_text(encoding="utf-8", errors="replace")):
            if not frames:
                continue
            # What each kind of thread is doing: in title code, in ours, blocked on a lock, or waiting.
            first = frames[0]
            has_title = "title" in frames
            ours_any = any(f.startswith("victory!") and not f.startswith(STD) for f in frames)
            blocked = any("futex" in f or "RtlWaitOnAddress" in f or "ZwWaitForAlertByThreadId" in f for f in frames[:8])
            waiting = any(w in first for w in WAITS)
            if blocked or waiting:
                state = ("waiting under our code" if ours_any else
                         "waiting under title code" if has_title else "waiting")
            elif first == "title":
                state = "running title code"
            elif first.startswith("victory!") or ours_any:
                state = "running our code"
            else:
                state = "running other code (" + first.split("!")[0] + ")"
            label = _name or ("title threads without a name" if has_title else "other threads without a name")
            by_thread.setdefault(label, collections.Counter())[state] += 1
            if has_title and not ours_any and (blocked or waiting):
                # A title thread waiting in the title's own code: on what, called from where in the title.
                system = [f.split("!")[-1] for f in frames if not f.startswith("victory!") and f != "title"][:3]
                title_waits[" <- ".join(system)] += 1
            top = frames[0]
            ours = [f for f in frames if f.startswith("victory!") and not f.startswith(STD)]
            # collapse repeats (inlined frames print the same function several times)
            chain = []
            for f in ours:
                s = short(f)
                if not chain or chain[-1] != s:
                    chain.append(s)
            under_title = "title" in frames
            tail = " <- title" if under_title else ""
            if any("futex" in f or "WaitOnAddress" in f or "RtlWaitOnAddress" in f for f in frames[:8]) and chain:
                kind = "lock"
                for f in frames[:10]:
                    if "condvar" in f.lower():
                        kind = "condvar"
                    elif "once" in f.lower():
                        kind = "once"
                    elif "rwlock" in f.lower():
                        kind = "rwlock"
                    elif "thread::park" in f or "Parker" in f:
                        kind = "park"
                locks[f"[{kind}] " + " <- ".join(chain[:args.depth]) + tail] += 1
                lock_first[f"[{kind}] {chain[0]}"] += 1
            elif any(w in top for w in WAITS):
                if chain:
                    kernel[f"{top.split('!')[-1]}: " + " <- ".join(chain[:args.depth]) + tail] += 1
            elif chain:
                running[" <- ".join(chain[:args.depth]) + tail] += 1
    n = len(files)
    print(f"{n} samples. A count of {n} is one thread standing there all the time.\n")
    print("== by thread name: what its threads were doing (thread samples) ==")
    for label, states in sorted(by_thread.items(),
                                key=lambda item: -sum(v for k, v in item[1].items() if k.startswith("running"))):
        busy = sum(v for k, v in states.items() if k.startswith("running"))
        total = sum(states.values())
        if busy == 0 and "title" not in label:
            continue
        detail = ", ".join(f"{k} {v}" for k, v in states.most_common())
        print(f"{total:6d} samples, {busy:5d} running  {label}: {detail}")
    print()
    print(f"== title threads waiting in the title's own code, by the system call ({sum(title_waits.values())} thread samples) ==")
    for key, count in title_waits.most_common(12):
        print(f"{count:6d}  {key}")
    print()
    for title, counter in (("blocked on a std lock, by the function holding the wait", lock_first),
                           ("blocked on a std lock, with callers", locks),
                           ("blocked in the kernel under a runtime function", kernel),
                           ("running in a runtime function", running)):
        total = sum(counter.values())
        print(f"== {title} ({total} thread samples, {total / n:.1f} threads at a time) ==")
        for key, count in counter.most_common(args.top):
            print(f"{count:6d}  {key}")
        print()
    return 0


if __name__ == "__main__":
    sys.exit(main())
