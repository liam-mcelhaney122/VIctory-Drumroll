"""Fold cdb stack samples (tools/bench/stacks.py) per thread name: running or waiting, and where.

    python threads.py <run folder>/stacks [--min 3] [--depth 3] [--only NAME]

A thread counts as waiting when its innermost frame is a kernel wait. For each thread name the
running samples are listed by "innermost frame | our innermost frames", the waiting ones by our
innermost frames. `--only` prints deeper stacks of one thread name.
"""
import argparse
import collections
import pathlib
import re

WAIT = (
    "ZwWaitFor", "NtWaitFor", "ZwDelayExecution", "NtDelayExecution", "ZwRemoveIoCompletion", "NtRemoveIoCompletion",
    "NtUserMessageCall", "NtUserGetMessage", "NtUserMsgWaitForMultipleObjectsEx", "ZwReadFile", "NtReadFile",
    "NtGdiDdDDIWaitForSynchronizationObjectFromCpu", "ZwSignalAndWaitForSingleObject", "NtSignalAndWaitForSingleObject",
    "NtWaitForAlertByThreadId", "ZwWaitForAlertByThreadId", "WaitForWorkViaWorkerFactory",
)
NOISE = ("std::", "core::", "alloc::", "catch_unwind", "thread_start", "KERNEL32", "KERNELBASE", "ntdll!Rtl", "hashbrown::")


def short(frame: str) -> str:
    return frame.replace("victory!victory_", "").replace("victory!", "")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("folder")
    ap.add_argument("--min", type=int, default=3)
    ap.add_argument("--depth", type=int, default=3)
    ap.add_argument("--only")
    ap.add_argument("--top", type=int, default=8)
    a = ap.parse_args()
    per = collections.defaultdict(lambda: [0, 0, collections.Counter(), collections.Counter(), set()])
    samples = 0
    for f in sorted(pathlib.Path(a.folder).glob("sample-*.txt")):
        samples += 1
        text = f.read_text(encoding="utf-8", errors="replace")
        for block in re.split(r"\n(?=[.# ]*\s*\d+\s+Id: )", text):
            head = block.split("\n", 1)[0]
            m = re.search(r'Id: [0-9a-f]+\.([0-9a-f]+).*Unfrozen(?:\s+"([^"]*)")?', head)
            if not m:
                continue
            name = re.sub(r"[ -]?\d+$", "", m.group(2) or "(title and unnamed)")
            if a.only and a.only != name:
                continue
            frames = [l.split()[-1].split("+")[0] for l in block.split("\n")[1:] if re.match(r"^[0-9a-f`]+ [0-9a-f`]+ ", l)]
            if not frames:
                continue
            waiting = any(w in frames[0] for w in WAIT)
            ours = [short(x) for x in frames if x.startswith("victory!") and not any(n in x for n in NOISE)]
            entry = per[name]
            entry[4].add(m.group(1))
            where = " < ".join(ours[: a.depth])[:230]
            if waiting:
                entry[1] += 1
                entry[3][where] += 1
            else:
                entry[0] += 1
                inner = frames[0] if not frames[0].startswith("victory!") else ""
                entry[2][(inner + " | " + where)[:260]] += 1
    total = sum(e[0] for e in per.values())
    print(f"{samples} samples; {total} running thread samples ({total / max(samples, 1):.1f} threads busy at a time)")
    for name, (run, wait, rc, wc, tids) in sorted(per.items(), key=lambda kv: -kv[1][0]):
        if run < a.min:
            continue
        print(f"\n### {name}: {len(tids)} threads, running {run} ({run / samples:.2f} at a time), waiting {wait}")
        for where, n in rc.most_common(a.top):
            print(f"   run  {n:4d}  {where}")
        for where, n in wc.most_common(max(3, a.top // 2)):
            print(f"   wait {n:4d}  {where}")


if __name__ == "__main__":
    main()
