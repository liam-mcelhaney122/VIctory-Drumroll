import re, sys, collections
ansi = re.compile(r"\x1b\[[0-9;]*m")
path = sys.argv[1]
step = int(sys.argv[2]) if len(sys.argv) > 2 else 5
t0 = None
bins = collections.defaultdict(lambda: {"pso": 0, "mesh": 0, "bg": "", "fps": "", "other": []})
for line in open(path, encoding="utf-8", errors="replace"):
    line = ansi.sub("", line)
    m = re.match(r"\S+T(\d\d):(\d\d):(\d\d)\.(\d+)Z", line)
    if not m:
        continue
    s = int(m[1]) * 3600 + int(m[2]) * 60 + int(m[3])
    if t0 is None:
        t0 = s
    b = (s - t0) // step * step
    if "pipeline::host: host mesh pipeline" in line:
        bins[b]["mesh"] += 1
    elif "pipeline::host: host pipeline shaders" in line:
        bins[b]["pso"] += 1
    elif "driver background threads:" in line:
        bins[b]["bg"] = re.search(r"(\d+) ms CPU per frame \((\d+)", line).group(1, 2)
    elif " fps, " in line and "victory_gpu::host:" in line:
        bins[b]["fps"] = re.search(r"([\d.]+) fps, ([\d.]+) ms/frame", line).group(1, 2)
    elif re.search(r"pipeline::library:|victory_gpu::background:|all made", line):
        bins[b]["other"].append(line[11:23] + " " + line[60:200].strip())
for b in sorted(bins):
    v = bins[b]
    print(f"+{b:4d}s pso={v['pso']:4d} mesh={v['mesh']:3d} bg={v['bg']} fps={v['fps']}")
    for o in v["other"]:
        print("        ", o)
