"""The granted fence-wait run, start to end, one step after the other (each through the build gate):
warm the library from empty, look at the plan, warm --again, look again, and run only when the
plan shows 0 to make and 0 to put in the library. Everything is logged to out/prep.log.

    python prep_and_run.py
"""
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
WORKTREE = HERE.parents[2]
sys.path.insert(0, str(HERE))
import go  # noqa: E402

LOG = go.HERE / "prep.log"
LOG.parent.mkdir(parents=True, exist_ok=True)


def say(text):
    with LOG.open("a", encoding="utf-8") as f:
        f.write(text.rstrip() + "\n")


def step(name, args):
    say(f"== {name}: go.py {' '.join(args)}")
    p = subprocess.run([sys.executable, "-I", str(HERE / "go.py"), *args], cwd=WORKTREE, capture_output=True, text=True, encoding="utf-8", errors="replace")
    out = p.stdout + p.stderr
    lines = [l for l in out.splitlines() if re.search(r"to make|to put|in the library|made in|refused|exit|error|panick", l)]
    say("\n".join(lines[-12:]))
    say(f"-- {name}: exit {p.returncode}")
    return p.returncode, out


def plan_clean(out):
    make = re.search(r"; (\d+) to make", out)
    put = re.search(r"(\d+) to put in the pipeline library", out)
    return bool(make and put and make.group(1) == "0" and put.group(1) == "0")


def main():
    step("warm from empty", ["warm"])
    _, out = step("plan", ["warm", "--plan"])
    if not plan_clean(out):
        step("warm again (more to make)", ["warm"])
    step("warm --again (the driver's cache)", ["warm", "--again"])
    _, out = step("plan before the run", ["warm", "--plan"])
    if not plan_clean(out):
        say("STOP: the plan is not 0 to make and 0 to put in the library; no run")
        return 3
    code, _ = step("the run", ["run"])
    say(f"DONE: the run ended with {code}")
    return code


if __name__ == "__main__":
    sys.exit(main())
