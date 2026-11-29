"""A repeat's set: the step's set with its capture and timeline folders renamed to the repeat's
(frames-<label>r, tl-<label>r), so a repeat never writes into the step's folders (run9.sh's fault:
run 9's dense stream and timeline were overwritten by its repeat). Refuses a set whose two folder
switches do not name the step's folders; checks that nothing else changed.

    python -I repeat_env.py <step env file> <out env file> <step label> <repeat label>"""
import sys
from pathlib import Path

src, out, step, rep = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3], sys.argv[4]
lines = src.read_text(encoding="utf-8").splitlines()
done = set()
new = []
for line in lines:
    key, _, value = line.partition("=")
    if key == "VICTORY_CAPTURE":
        assert value.endswith(f"\\frames-{step}"), value
        value = value[: -len(step)] + rep
        done.add(key)
    elif key == "VICTORY_TIMELINE":
        tail = f"\\tl-{step}\\timeline.json"
        assert value.endswith(tail), value
        value = value[: -len(tail)] + f"\\tl-{rep}\\timeline.json"
        done.add(key)
    new.append(f"{key}={value}" if key else line)
assert done == {"VICTORY_CAPTURE", "VICTORY_TIMELINE"}, done
differ = [(a, b) for a, b in zip(lines, new) if a != b]
assert len(differ) == 2 and len(lines) == len(new), differ
out.write_text("".join(f"{line}\n" for line in new), encoding="utf-8", newline="\n")
print(f"{out.name}: {len(new)} switches; the capture and timeline folders of {rep}")
