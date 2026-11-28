"""Start one of the owned buffer's title runs through the build gate (one run at a time).

    python go.py <run> [KEY=VALUE ...]      (extra variables are added; KEY= removes one)
    python go.py <run> --print              (the command only)

The runs' settings are those written in re_notes/ownbuffer.md before each run. The binary is the
staged one; frames go to a folder outside the repository (see HERE).
"""
import os
import subprocess
import sys
from pathlib import Path

WORKTREE = Path(__file__).resolve().parents[3]
# Captures and timelines: a folder outside the repository (OWNBUF_OUT, or beside the staged binary).
HERE = Path(os.environ.get("OWNBUF_OUT") or Path.home() / "AppData/Local/DexNom Runtime/bench/ownbuffer-exe/out")
EXE = Path.home() / "AppData/Local/DexNom Runtime/bench/ownbuffer-exe/victory.exe"
# A cache of the runs' own: a run without one uses the INSTALLED cache and may write it (run 12's
# first try replaced the installed pipeline library).
CACHE = EXE.parent / "cache-own"

BASE = {
    "VICTORY_OWN_BUFFER": "1",
    "VICTORY_OWN_BUFFER_CHECK": "reads",
    "VICTORY_OWN_BUFFER_VERIFY": "1",
    "VICTORY_CAPTURE_WORLD": "1",
    "VICTORY_CAPTURE_DENSE": "all",
    # Plan item V7: full-size frames at shots with skin near the camera (seconds of the world).
    "VICTORY_CAPTURE_FULL": "15,20,40,45,70,75,98,121,126,131,136,151,196,206",
}
NOTES = "VICTORY_OWN_BUFFER_MARKS+VICTORY_OWN_BUFFER_POOL_LINES+VICTORY_OWN_BUFFER_HEAP_HOOKS"
# Run 20's set (the mirror's best: section 26 of the notes), which the redirect's runs stand on.
CANDIDATE = {
    "VICTORY_OWN_BUFFER_CHECK": "",
    "VICTORY_OWN_BUFFER_VERIFY": "",
    "VICTORY_OWN_BUFFER_MAPPED": "1",
    "VICTORY_OWN_BUFFER_MARKS": "1",
    "VICTORY_OWN_BUFFER_POOL_LINES": "1",
    "VICTORY_OWN_BUFFER_DIRECT": "1",
    "VICTORY_OWN_BUFFER_FILLS_CARD": "1",
    "VICTORY_OWN_BUFFER_COPIES_CARD": "1",
    "VICTORY_OWN_BUFFER_HEAP_READS": "1",
    "VICTORY_OWN_BUFFER_WIDE": "1",
    "VICTORY_OWN_BUFFER_FORCE": "1",
}
RUNS = {
    "12": (
        "ownbuf-12-cost-stray",
        "run 12: B in the card's own memory; the cost (notes, lines, heap hooks) and the stray geometry (pool whole, reads full + arenas, force), 6 s phases",
        {
            "VICTORY_AB": f"6,{NOTES},VICTORY_OWN_BUFFER_POOL_WHOLE,"
            "VICTORY_OWN_BUFFER_READS_FULL+VICTORY_OWN_BUFFER_ARENAS_WHOLE+VICTORY_OWN_BUFFER_ARENAS_LEFT,VICTORY_OWN_BUFFER_FORCE",
        },
    ),
    "13": (
        "ownbuf-13-mapped-direct",
        "run 13: B mapped (GPU upload heap); notes and direct tellings, 8 s phases; read sites with the pool at 225 s; bus probe 250-262 s; timelines",
        {
            "VICTORY_OWN_BUFFER_MAPPED": "1",
            "VICTORY_AB": f"8,{NOTES},VICTORY_OWN_BUFFER_DIRECT",
            "VICTORY_READ_SITES": "owned",
            "VICTORY_OWN_BUFFER_READ_SITES_POOL": "1",
            "VICTORY_READ_SITES_AT": "225",
            "VICTORY_READ_SITES_FRAMES": "40",
            "VICTORY_OWN_BUFFER_BUS_PROBE": "250-262",
            "VICTORY_TIMELINE": "168+176+184+192,8," + str(HERE / "tl13" / "timeline.json"),
        },
    ),
    "14": (
        "ownbuf-14-fills-copies-card",
        "run 14: fills out of the pool and title copies out of the buffer on the card from B, 8 s phases (base to be set from run 13)",
        {
            "VICTORY_AB": "8,VICTORY_OWN_BUFFER_FILLS_CARD+VICTORY_OWN_BUFFER_COPIES_CARD",
        },
    ),
    "15": (
        "ownbuf-15-heap-reads",
        "run 15: the material heap told by what the lists read of it (fills' sources at their submission) against its writers' hooks and the bitmap compare; B mapped, notes, pool lines, direct tellings, fills and copies on the card; no tripwire, no verifier; 8 s phases; timelines",
        {
            "VICTORY_OWN_BUFFER_CHECK": "",
            "VICTORY_OWN_BUFFER_VERIFY": "",
            "VICTORY_OWN_BUFFER_MAPPED": "1",
            "VICTORY_OWN_BUFFER_MARKS": "1",
            "VICTORY_OWN_BUFFER_POOL_LINES": "1",
            "VICTORY_OWN_BUFFER_DIRECT": "1",
            "VICTORY_OWN_BUFFER_FILLS_CARD": "1",
            "VICTORY_OWN_BUFFER_COPIES_CARD": "1",
            "VICTORY_AB": "8,VICTORY_OWN_BUFFER_HEAP_HOOKS,VICTORY_OWN_BUFFER_HEAP_READS",
            "VICTORY_TIMELINE": "168+176+184+192,8," + str(HERE / "tl15" / "timeline.json"),
        },
    ),
    "16": (
        "ownbuf-16-wide-arenas-left",
        "run 16: the submission's compare spread over threads (WIDE); the strays' base rate against ARENAS_LEFT and against READS_FULL+ARENAS_WHOLE; B mapped, notes, pool lines, direct tellings, fills and copies on the card, the heap by reads; no tripwire, no verifier; 8 s phases; timelines",
        {
            "VICTORY_OWN_BUFFER_CHECK": "",
            "VICTORY_OWN_BUFFER_VERIFY": "",
            "VICTORY_OWN_BUFFER_MAPPED": "1",
            "VICTORY_OWN_BUFFER_MARKS": "1",
            "VICTORY_OWN_BUFFER_POOL_LINES": "1",
            "VICTORY_OWN_BUFFER_DIRECT": "1",
            "VICTORY_OWN_BUFFER_FILLS_CARD": "1",
            "VICTORY_OWN_BUFFER_COPIES_CARD": "1",
            "VICTORY_OWN_BUFFER_HEAP_READS": "1",
            "VICTORY_AB": "8,VICTORY_OWN_BUFFER_WIDE,VICTORY_OWN_BUFFER_ARENAS_LEFT,VICTORY_OWN_BUFFER_READS_FULL+VICTORY_OWN_BUFFER_ARENAS_WHOLE",
            "VICTORY_TIMELINE": "200+208+216+224,8," + str(HERE / "tl16" / "timeline.json"),
        },
    ),
    "17": (
        "ownbuf-17-off-reference",
        "run 17: the same staged binary with the owned buffer off: the reference time on tonight's driver, the stray count of the path in place, full-size frames for V7; timelines at the same seconds",
        {
            "VICTORY_OWN_BUFFER": "",
            "VICTORY_OWN_BUFFER_CHECK": "",
            "VICTORY_OWN_BUFFER_VERIFY": "",
            "VICTORY_TIMELINE": "200+208+216+224,8," + str(HERE / "tl17" / "timeline.json"),
        },
    ),
    "18": (
        "ownbuf-18-p5-dwords-force",
        "run 18: the strays against P5_DWORDS (a telling in the fifth placeholder sends dwords, not lines) and against FORCE; B mapped, notes, pool lines, direct tellings, fills and copies on the card, the heap by reads, WIDE; no tripwire, no verifier; 6 s phases; timelines",
        {
            "VICTORY_OWN_BUFFER_CHECK": "",
            "VICTORY_OWN_BUFFER_VERIFY": "",
            "VICTORY_OWN_BUFFER_MAPPED": "1",
            "VICTORY_OWN_BUFFER_MARKS": "1",
            "VICTORY_OWN_BUFFER_POOL_LINES": "1",
            "VICTORY_OWN_BUFFER_DIRECT": "1",
            "VICTORY_OWN_BUFFER_FILLS_CARD": "1",
            "VICTORY_OWN_BUFFER_COPIES_CARD": "1",
            "VICTORY_OWN_BUFFER_HEAP_READS": "1",
            "VICTORY_OWN_BUFFER_WIDE": "1",
            "VICTORY_AB": "6,VICTORY_OWN_BUFFER_P5_DWORDS,VICTORY_OWN_BUFFER_FORCE",
            "VICTORY_TIMELINE": "200+208+216+224,8," + str(HERE / "tl18" / "timeline.json"),
        },
    ),
    "19": (
        "ownbuf-19-force-writes-forget",
        "run 19: the strays against FORCE (second run) and against WRITES_FORGET (a list whose shaders write B takes the other copies of its memory again); the candidate otherwise; 6 s phases; timelines",
        {
            "VICTORY_OWN_BUFFER_CHECK": "",
            "VICTORY_OWN_BUFFER_VERIFY": "",
            "VICTORY_OWN_BUFFER_MAPPED": "1",
            "VICTORY_OWN_BUFFER_MARKS": "1",
            "VICTORY_OWN_BUFFER_POOL_LINES": "1",
            "VICTORY_OWN_BUFFER_DIRECT": "1",
            "VICTORY_OWN_BUFFER_FILLS_CARD": "1",
            "VICTORY_OWN_BUFFER_COPIES_CARD": "1",
            "VICTORY_OWN_BUFFER_HEAP_READS": "1",
            "VICTORY_OWN_BUFFER_WIDE": "1",
            "VICTORY_AB": "6,VICTORY_OWN_BUFFER_FORCE,VICTORY_OWN_BUFFER_WRITES_FORGET",
            "VICTORY_TIMELINE": "200+208+216+224,8," + str(HERE / "tl19" / "timeline.json"),
        },
    ),
    "20": (
        "ownbuf-20-candidate-whole",
        "run 20: the candidate with forced tellings for the whole run, no A/B: B mapped, notes, pool lines, direct tellings, fills and copies on the card, the heap by reads, WIDE, FORCE; frame time and stray frames against run 17; timelines",
        {
            "VICTORY_OWN_BUFFER_CHECK": "",
            "VICTORY_OWN_BUFFER_VERIFY": "",
            "VICTORY_OWN_BUFFER_MAPPED": "1",
            "VICTORY_OWN_BUFFER_MARKS": "1",
            "VICTORY_OWN_BUFFER_POOL_LINES": "1",
            "VICTORY_OWN_BUFFER_DIRECT": "1",
            "VICTORY_OWN_BUFFER_FILLS_CARD": "1",
            "VICTORY_OWN_BUFFER_COPIES_CARD": "1",
            "VICTORY_OWN_BUFFER_HEAP_READS": "1",
            "VICTORY_OWN_BUFFER_WIDE": "1",
            "VICTORY_OWN_BUFFER_FORCE": "1",
            "VICTORY_TIMELINE": "200+208+216+224,8," + str(HERE / "tl20" / "timeline.json"),
        },
    ),
    "21": (
        "ownbuf-21-pool-reads-no-net",
        "run 21: the pool's give-backs not told (POOL_READS) and no net under the heap told by reads (NO_NET), on run 20's set; 6 s phases; timelines",
        {
            "VICTORY_OWN_BUFFER_CHECK": "",
            "VICTORY_OWN_BUFFER_VERIFY": "",
            "VICTORY_OWN_BUFFER_MAPPED": "1",
            "VICTORY_OWN_BUFFER_MARKS": "1",
            "VICTORY_OWN_BUFFER_POOL_LINES": "1",
            "VICTORY_OWN_BUFFER_DIRECT": "1",
            "VICTORY_OWN_BUFFER_FILLS_CARD": "1",
            "VICTORY_OWN_BUFFER_COPIES_CARD": "1",
            "VICTORY_OWN_BUFFER_HEAP_READS": "1",
            "VICTORY_OWN_BUFFER_WIDE": "1",
            "VICTORY_OWN_BUFFER_FORCE": "1",
            "VICTORY_AB": "6,VICTORY_OWN_BUFFER_POOL_READS,VICTORY_OWN_BUFFER_NO_NET",
            "VICTORY_TIMELINE": "200+208+216+224,8," + str(HERE / "tl21" / "timeline.json"),
        },
    ),
    "22": (
        "ownbuf-22-redirect",
        "run 22: the bare redirect, whole film: the title's graphics reservation on B's mapping in card memory (the title writes B itself, nothing of the mirror runs), on run 20's set; the sampler and the allocators' call counts; frame time and stray frames against runs 17 and 20; timelines",
        {**CANDIDATE, "VICTORY_OWN_BUFFER_REDIRECT": "1", "VICTORY_OWN_BUFFER_SAMPLE": "10", "VICTORY_OWN_BUFFER_ALLOC_COUNT": "1", "VICTORY_TIMELINE": "200+208+216+224,8," + str(HERE / "tl22" / "timeline.json")},
    ),
    "23": (
        "ownbuf-23-redirect-records",
        "run 23: the redirect with its two largest readers taken away: the heap pass's refreshes of copies beside B are card copies from B (run 22: six copies, 5.6 MB and 203 ms a frame read whole), and the view heap's records are kept in a side store the readers take or compare with (VICTORY_OWN_BUFFER_REDIRECT_RECORDS, 8 s phases: on = side store read, off = mapping read and each record compared); sampler and allocator counters off",
        {**CANDIDATE, "VICTORY_OWN_BUFFER_REDIRECT": "1", "VICTORY_AB": "8,VICTORY_OWN_BUFFER_REDIRECT_RECORDS", "VICTORY_TIMELINE": "200+208+216+224,8," + str(HERE / "tl23" / "timeline.json")},
    ),
    "24": (
        "ownbuf-24-redirect-account",
        "run 24: the redirect with the side store read for the whole film and a sentinel in the compare's place; the side store forgets taken pool blocks; title copies at their place out of the mapping left to the landing; the account of what unified-memory machinery still runs, with VICTORY_OWN_RESOURCES alternated (8 s phases); timelines",
        {
            **CANDIDATE,
            "VICTORY_OWN_BUFFER_REDIRECT": "1",
            "VICTORY_OWN_BUFFER_REDIRECT_RECORDS": "1",
            "VICTORY_AB": "8,VICTORY_OWN_RESOURCES",
            "VICTORY_TIMELINE": "200+208+216+224,8," + str(HERE / "tl24" / "timeline.json"),
        },
    ),
    "25": (
        "ownbuf-25-chain-sample",
        "run 25, a profile and not a time result: what the title's threads in the present's chain do in the 20-48 ms the present waits on them (run 24's timeline). Run 24's settings with VICTORY_OWN_RESOURCES=1 for the whole film (no alternation), all of the title's threads sampled 1,000 times a second (VICTORY_CHAIN_SAMPLE: unwound stacks, cycles, what the instruction touches; the table every 10 s in tl25/chain.tsv), ten timelines of 24 frames whose summary says what the samples in the chain's parts outside our spans were, guard faults by instruction and region; capture off",
        {
            **CANDIDATE,
            "VICTORY_OWN_BUFFER_REDIRECT": "1",
            "VICTORY_OWN_BUFFER_REDIRECT_RECORDS": "1",
            "VICTORY_OWN_RESOURCES": "1",
            "VICTORY_CHAIN_SAMPLE": "1000",
            "VICTORY_CHAIN_SAMPLE_FILE": str(HERE / "tl25" / "chain.tsv"),
            "VICTORY_TIMELINE": "100+120+140+160+180+200+212+224+250+280,24," + str(HERE / "tl25" / "timeline.json"),
            # No frames saved (the orchestrator: capture off unless free).
            "VICTORY_CAPTURE": "",
            "VICTORY_CAPTURE_WORLD": "",
            "VICTORY_CAPTURE_DENSE": "",
            "VICTORY_CAPTURE_FULL": "",
        },
    ),
    "26": (
        "ownbuf-26-twin-records",
        "run 26: the title's record arrays ([object+0x298], read by title+0x3261fd0) answered with ordinary memory beside the fifth part (VICTORY_OWN_BUFFER_TWIN), on and off in 10 s phases; run 25's settings otherwise. The sampler looks at the five workers and the presenting thread only, 2,000 times a second, from 166 s on (the first 100 s of the world without it: the driver's background before and after it starts); a table at each phase. Timelines in both phases, before and with the sampler. No frames saved.",
        {
            **CANDIDATE,
            "VICTORY_OWN_BUFFER_REDIRECT": "1",
            "VICTORY_OWN_BUFFER_REDIRECT_RECORDS": "1",
            "VICTORY_OWN_RESOURCES": "1",
            "VICTORY_AB": "10,VICTORY_OWN_BUFFER_TWIN",
            "VICTORY_CHAIN_SAMPLE": "2000",
            "VICTORY_CHAIN_SAMPLE_FILE": str(HERE / "tl26" / "chain.tsv"),
            # The workers' function and the presenting thread's (run 25's table of threads).
            "VICTORY_CHAIN_SAMPLE_THREADS": "0x43c4140+0x2481e90",
            # The world begins about 66 s after the first present (run 25's log).
            "VICTORY_CHAIN_SAMPLE_AFTER": "166",
            # Four seconds into a phase each: off, on, off, on, off, on without the sampler; then on, off, .. with it.
            "VICTORY_TIMELINE": "104+114+124+134+144+154+174+184+194+204+214+224+244+254,24," + str(HERE / "tl26" / "timeline.json"),
            "VICTORY_CAPTURE": "",
            "VICTORY_CAPTURE_WORLD": "",
            "VICTORY_CAPTURE_DENSE": "",
            "VICTORY_CAPTURE_FULL": "",
        },
    ),
    "22h": (
        "ownbuf-22h-high",
        "run 22h: the address-width question alone: the graphics reservation above 4 GiB as ordinary memory (REDIRECT=high), everything else run 20's set",
        {**CANDIDATE, "VICTORY_OWN_BUFFER_REDIRECT": "high", "VICTORY_TIMELINE": "200+208+216+224,8," + str(HERE / "tl22h" / "timeline.json")},
    ),
}


def main():
    args = sys.argv[1:]
    run = args.pop(0)
    show = "--print" in args
    args = [a for a in args if a != "--print"]
    label, note, env = RUNS[run]
    env = {**BASE, "VICTORY_CAPTURE": str(HERE / f"cap{run}"), **env, "VICTORY_CACHE_DIR": str(CACHE)}
    env = {k: v for k, v in env.items() if v != ""}
    for a in args:
        if a.startswith("--label="):
            label = a.split("=", 1)[1]
            continue
        if a.startswith("--note="):
            note = a.split("=", 1)[1]
            continue
        k, v = a.split("=", 1)
        if v == "":
            env.pop(k, None)
        else:
            env[k] = v
    for folder in (HERE / f"cap{run}", HERE / f"tl{run}"):
        if folder.name.startswith("tl") or "VICTORY_CAPTURE" in env:
            folder.mkdir(parents=True, exist_ok=True)
    # The sampler's table is added to: an older run's would be read with this one's.
    if not show and env.get("VICTORY_CHAIN_SAMPLE_FILE"):
        Path(env["VICTORY_CHAIN_SAMPLE_FILE"]).unlink(missing_ok=True)
    cmd = [sys.executable, "tools/bench/cargo_slot.py", "--all", "--", sys.executable, "tools/bench/bench.py", "run", "--label", label, "--console", "series-s", "--sample", "150", "--exe", str(EXE), "--note", note]
    for k, v in env.items():
        cmd += ["--env", f"{k}={v}"]
    print(" ".join(f'"{c}"' if " " in c else c for c in cmd), flush=True)
    if show:
        return 0
    library = Path(env["VICTORY_CACHE_DIR"]) / "pipelines" / "host-pipelines.bin"
    install = Path.home() / "AppData/Local/DexNom Runtime/cache"
    if Path(env["VICTORY_CACHE_DIR"]).resolve() == install.resolve() or not library.is_file() or library.stat().st_size < 100 << 20:
        print(f"refused: no warmed cache of the runs' own at {env['VICTORY_CACHE_DIR']}")
        return 2
    return subprocess.call(cmd, cwd=WORKTREE)


if __name__ == "__main__":
    raise SystemExit(main())
