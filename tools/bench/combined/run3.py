"""The combined3 run's two title-side steps with its switch set (combined3-env.txt).

    python -I run3.py plan <exe> <env file> [warm]   the warm step's plan (or, with `warm`, a warm
                                                     with VICTORY_WARM_TIMING=1), the run's env
                                                     less the switches that only write outputs
    python -I run3.py run <exe> <env file> <label> <note>
                                                     bench.py run with exactly that set
                                                     (--no-settings: launch-settings.txt as it is
                                                     today is not read; combined2's copy of it is
                                                     in the env file)
"""
import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
install = Path(os.environ["LOCALAPPDATA"]) / "DexNom Runtime"


def read_env(path):
    pairs = []
    for line in Path(path).read_text(encoding="utf-8").splitlines():
        key, _, value = line.partition("=")
        if key:
            pairs.append((key, value))
    return pairs


def main():
    what, exe, env_file = sys.argv[1], sys.argv[2], sys.argv[3]
    pairs = read_env(env_file)
    if what == "plan":
        env = {k: v for k, v in os.environ.items() if not k.startswith("VICTORY_")}
        outputs = ("VICTORY_TIMELINE", "VICTORY_CAPTURE", "VICTORY_AB", "VICTORY_FAULT_BOOK", "VICTORY_DSTORAGE_LINE", "VICTORY_READ_SITES")
        for key, value in pairs:
            if not key.startswith(outputs):
                env[key] = value
        env["VICTORY_DATA_DIR"] = str(install / "state")
        warm = len(sys.argv) > 4 and sys.argv[4] == "warm"
        if warm:
            env["VICTORY_WARM_TIMING"] = "1"
        print({k: env[k] for k in ("VICTORY_CACHE_DIR", "VICTORY_ROOT_CONSTANTS", "VICTORY_UPSCALER") if k in env}, flush=True)
        command = [exe, "warm", "--jobs", "4", "--used"] + ([] if warm else ["--plan"])
        return subprocess.call(command, env=env)
    label, note = sys.argv[4], sys.argv[5]
    command = [sys.executable, "-I", str(HERE.parent / "bench.py"), "run", "--label", label, "--exe", exe,
               "--console", "series-s", "--settle", "45", "--sample", "150", "--no-settings", "--note", note]
    for key, value in pairs:
        command += ["--env", f"{key}={value}"]
    return subprocess.call(command)


if __name__ == "__main__":
    sys.exit(main())
