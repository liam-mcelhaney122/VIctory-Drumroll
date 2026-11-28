"""How fast the disk gives random pieces of the title's archives, with nothing else running: six
threads, buffered reads as the DirectStorage layer does them (a handle each, seek and read), of
48 KiB at random places of the largest archives. Reads only; nothing is kept.

    python -I disk_reads.py <folder of the title> [seconds] [threads] [bytes]
"""
import os
import random
import sys
import threading
import time

folder = sys.argv[1]
seconds = float(sys.argv[2]) if len(sys.argv) > 2 else 10.0
threads = int(sys.argv[3]) if len(sys.argv) > 3 else 6
size = int(sys.argv[4]) if len(sys.argv) > 4 else 48 << 10
files = sorted(((os.path.getsize(os.path.join(folder, n)), n) for n in os.listdir(folder) if n.lower().endswith(".rpf")), reverse=True)
print("archives:", ", ".join(f"{n} {s / 2**30:.1f} GiB" for s, n in files[:12]), f"({len(files)} in all, {sum(s for s, _ in files) / 2**30:.1f} GiB)")
big = [(s, n) for s, n in files if s > 1 << 30][:6]
took = [[] for _ in range(threads)]
stop = time.perf_counter() + seconds


def work(i):
    rng = random.Random(1000 + i)
    handles = [(open(os.path.join(folder, n), "rb", buffering=0), s) for s, n in big]
    while time.perf_counter() < stop:
        f, s = rng.choice(handles)
        at = rng.randrange(0, s - size) & ~0xFFF
        t = time.perf_counter()
        f.seek(at)
        data = f.read(size)
        took[i].append((time.perf_counter() - t, len(data)))
    for f, _ in handles:
        f.close()


start = time.perf_counter()
workers = [threading.Thread(target=work, args=(i,)) for i in range(threads)]
for w in workers:
    w.start()
for w in workers:
    w.join()
wall = time.perf_counter() - start
all_ = sorted(t for per in took for t, _ in per)
n = len(all_)
mb = sum(b for per in took for _, b in per) / 1e6
pick = lambda q: all_[min(n - 1, int(q * n))] * 1000  # noqa: E731
print(f"{threads} threads, {size >> 10} KiB a read, {wall:.1f} s: {n} reads, {n / wall:.0f} a second, {mb / wall:.1f} MB/s; "
      f"ms a read: median {pick(0.5):.2f}, 90% {pick(0.9):.2f}, 99% {pick(0.99):.2f}, 99.9% {pick(0.999):.2f}, longest {all_[-1] * 1000:.1f}; "
      f"reads over 20 ms: {sum(1 for t in all_ if t > 0.02)}, over 100 ms: {sum(1 for t in all_ if t > 0.1)}")
