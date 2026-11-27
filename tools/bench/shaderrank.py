#!/usr/bin/env python3
"""Rank a replayed frame's pipelines by the card's time, with what each translated program is.

    python tools/bench/shaderrank.py --report replay.txt [--listing listing.txt]
        [--census census32.tsv] [--census-wide census64.tsv] [--top 40] [--tsv out.tsv]

Inputs, all made by `victory replay` (docs/replay.md):

- `--report`: the text of `victory replay <capture> --loops 6 --timing detailed --top 3000`
  (its "costliest pipelines" lines: milliseconds, commands, the pipeline's name);
- `--listing`: the text of `victory replay <capture> --listing 0..99999`: which commands run each
  pipeline (dispatches with their thread groups, indirect calls, draws, mesh dispatches);
- `--census`: `census.tsv` of `--retranslate <folder> --host-wave 32` run with
  `VICTORY_SHADER_CENSUS=1`: the console program (wave size, thread group, group-shared bytes)
  and the translated module's instructions by kind;
- `--census-wide`: the same of `--host-wave 64`: what the program is where a host wave holds a
  console wave. The difference of the two is what the 32-lane lowering adds.

Prints a table of the costliest pipelines and totals by stage; `--tsv` writes every pipeline.
A command's time in a replay is from the end of the one before to its own end, so it is a share
of its list, not a cost alone (docs/replay.md).

Standard library only.
"""
from __future__ import annotations

import argparse
import collections
import re
import sys
from pathlib import Path

ROW = re.compile(r"^\s+([\d.]+)\s+(\d+)\s+(.*)$")
SHADER = re.compile(r"\b(compute|mesh|vertex|pixel) ([0-9a-f]{16})\b")
GROUPS = re.compile(r"Dispatch(Mesh)? \{ groups: \[(\d+), (\d+), (\d+)\] \}")
# The kinds of the census worth a column (emit::census::KINDS), in the table's order.
SHOWN = ("total", "barrier", "wave_op", "lds_load", "lds_store", "atomic", "guard_select", "loop_counter", "blocks")


def read_report(text: str):
    """The last report of the text: ({kind: (ms, commands)}, [(ms, commands, name)], frame ms)."""
    kinds, shaders, frame = {}, [], None
    section = None
    for line in text.splitlines():
        m = re.match(r"^(.*): ([\d.]+) ms on the card \(median of (\d+)\)", line)
        if m:
            kinds, shaders, frame, section = {}, [], float(m[2]), None
            continue
        if "by kind of command" in line:
            section = "kinds"
            continue
        if "costliest pipelines" in line:
            section = "shaders"
            continue
        m = ROW.match(line)
        if not m or section is None:
            if line.strip() and not line.startswith("    "):
                section = None
            continue
        ms, n, name = float(m[1]), int(m[2]), m[3].strip()
        if section == "kinds":
            kinds[name] = (ms, n)
        else:
            shaders.append((ms, n, name))
    return kinds, shaders, frame


def plain_name(name: str) -> str:
    """A pipeline's name without the DXIL hashes the report adds."""
    return re.sub(r" \(DXIL [0-9a-f ]*\)$", "", name)


def read_listing(text: str):
    """Per pipeline name: commands by kind, and the thread groups of its direct dispatches."""
    out = collections.defaultdict(lambda: collections.Counter())
    bound = None
    for line in text.splitlines():
        m = re.match(r"^\d+ Pipeline \d+ ?(.*)$", line)
        if m:
            bound = m[1].strip()
            continue
        if line.startswith("list "):
            bound = None
            continue
        m = re.match(r"^\d+ (Draw|DrawIndexed|Dispatch|DispatchMesh|Indirect) \{", line)
        if not m or bound is None:
            continue
        c = out[bound]
        c[m[1]] += 1
        g = GROUPS.search(line)
        if g:
            c["groups"] += int(g[2]) * int(g[3]) * int(g[4])
    return out


def read_census(path: Path):
    """{hash: {column: text}} of a census.tsv."""
    lines = path.read_text(encoding="utf-8").splitlines()
    if not lines:
        return {}
    head = lines[0].split("\t")
    return {row[0]: dict(zip(head, row)) for row in (line.split("\t") for line in lines[1:]) if len(row) == len(head)}


def stage_of(name: str) -> str:
    stages = [s for s, _ in SHADER.findall(name)]
    if "compute" in stages:
        return "compute"
    if "mesh" in stages:
        return "mesh"
    if "vertex" in stages:
        return "vertex"
    return "other"


def main() -> int:
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("--report", required=True)
    a.add_argument("--listing")
    a.add_argument("--census")
    a.add_argument("--census-wide")
    a.add_argument("--top", type=int, default=40)
    a.add_argument("--tsv")
    args = a.parse_args()

    kinds, shaders, frame = read_report(Path(args.report).read_text(encoding="utf-8", errors="replace"))
    if not shaders:
        print("no 'costliest pipelines' lines in the report: run the replay with --timing detailed", file=sys.stderr)
        return 1
    listing = read_listing(Path(args.listing).read_text(encoding="utf-8", errors="replace")) if args.listing else {}
    census = read_census(Path(args.census)) if args.census else {}
    wide = read_census(Path(args.census_wide)) if args.census_wide else {}

    rows = []
    for ms, n, name in shaders:
        plain = plain_name(name)
        row = {"ms": ms, "commands": n, "name": plain, "stage": stage_of(plain)}
        use = listing.get(plain)
        if use:
            row["dispatches"] = use["Dispatch"]
            row["indirects"] = use["Indirect"]
            row["draws"] = use["Draw"] + use["DrawIndexed"] + use["DispatchMesh"]
            row["groups"] = use["groups"]
        # The program the table describes: the compute one, else the mesh or vertex one.
        found = dict((s, h) for s, h in SHADER.findall(plain))
        main_hash = found.get("compute") or found.get("mesh") or found.get("vertex")
        row["hash"] = main_hash or ""
        c, w = census.get(main_hash or ""), wide.get(main_hash or "")
        if c:
            row.update({"wave64": c["wave64"], "threads": c["threads"], "lds_bytes": c["lds_bytes"], "code_bytes": c["code_bytes"]})
            for k in SHOWN:
                row[k] = int(c[k])
                if w:
                    row[k + "_wide"] = int(w[k])
        rows.append(row)

    total = sum(r["ms"] for r in rows)
    print(f"frame: {frame} ms on the card; {len(rows)} pipelines, their commands' shares sum to {total:.2f} ms")
    if kinds:
        print("by kind of command: " + ", ".join(f"{k} {ms:.2f} ms in {n}" for k, (ms, n) in sorted(kinds.items(), key=lambda kv: -kv[1][0])))
    by_stage = collections.defaultdict(lambda: [0.0, 0, 0])
    for r in rows:
        s = by_stage[r["stage"]]
        s[0] += r["ms"]
        s[1] += r["commands"]
        s[2] += 1
    print("by stage of the pipeline: " + ", ".join(f"{k} {v[0]:.2f} ms in {v[1]} commands of {v[2]} pipelines" for k, v in sorted(by_stage.items(), key=lambda kv: -kv[1][0])))
    if census:
        # What the split in two host waves is worth looking at: compute programs by form.
        forms = collections.defaultdict(lambda: [0.0, 0, 0])
        for r in rows:
            if r["stage"] != "compute" or "barrier" not in r:
                continue
            added = r["barrier"] - r.get("barrier_wide", r["barrier"])
            form = ("console wave64" if r["wave64"] == "1" else "console wave32") + (
                f", {added} barriers added on 32 lanes" if added else ", no barrier added" if wide else ""
            )
            f = forms[form]
            f[0] += r["ms"]
            f[1] += r["commands"]
            f[2] += 1
        print("compute pipelines by form: " + "; ".join(f"{k}: {v[0]:.2f} ms in {v[1]} commands of {v[2]}" for k, v in sorted(forms.items(), key=lambda kv: -kv[1][0])))

    def cell(r, k):
        if k not in r:
            return "-"
        if k + "_wide" in r and r[k + "_wide"] != r[k]:
            return f"{r[k]} ({r[k + '_wide']})"
        return str(r[k])

    print()
    print("ms\tcmds\tus/cmd\tgroups\twave\tthreads\tlds\t" + "\t".join(SHOWN) + "\tpipeline")
    for r in rows[: args.top]:
        each = 1000 * r["ms"] / max(r["commands"], 1)
        wave = {"1": "64", "0": "32"}.get(r.get("wave64", ""), "-")
        print(
            f"{r['ms']:.2f}\t{r['commands']}\t{each:.1f}\t{r.get('groups', '-')}\t{wave}\t{r.get('threads', '-')}\t{r.get('lds_bytes', '-')}\t"
            + "\t".join(cell(r, k) for k in SHOWN)
            + f"\t{r['name']}"
        )
    if args.tsv:
        cols = ["ms", "commands", "stage", "hash", "dispatches", "indirects", "draws", "groups", "wave64", "threads", "lds_bytes", "code_bytes"]
        cols += [k + s for k in SHOWN for s in ("", "_wide")] + ["name"]
        with open(args.tsv, "w", encoding="utf-8", newline="\n") as f:
            f.write("\t".join(cols) + "\n")
            for r in rows:
                f.write("\t".join(str(r.get(c, "")) for c in cols) + "\n")
        print(f"\nall {len(rows)} pipelines: {args.tsv}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
