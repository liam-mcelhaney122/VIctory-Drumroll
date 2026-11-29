#!/usr/bin/env bash
# The write-tail test, in one queue entry holding every slot. From the
# worktree root, only when the orchestrator says so:
#   python -I tools/bench/cargo_slot.py --all -- bash tools/streamlag/writetail/run.sh
# About 33 minutes (60 s reference, the write, 30 minutes of checkpoints,
# 60 s at the last); at most about 42 (the write is capped at 600 s).
# Reads the packages read-only; writes only the scratch folder below (deleted
# at the end) and the results folder in this worktree.
set -u
ROOT=$(cd "$(dirname "$0")/../../.." && pwd)
OUT="$ROOT/re_notes/mergedreads-data/writetail-$(date +%Y%m%d-%H%M%S)"
SCRATCH='C:\Users\Liam\AppData\Local\Temp\victory-writetail'
G='C:\Users\Liam\Downloads\GTA6.Xbox.v1.0.2.1'
mkdir -p "$OUT"
{
  echo "start $(date '+%F %T')"
  echo "--- the last bench runs"
  ls -lt --time-style=+%F_%T "$LOCALAPPDATA/DexNom Runtime/bench" | head -4
} > "$OUT/before.txt" 2>&1
(cd "$ROOT/tools/streamlag" && go build -o "$OUT/writetail.exe" ./writetail) >> "$OUT/before.txt" 2>&1 || { echo "build failed" >> "$OUT/before.txt"; exit 5; }
"$OUT/writetail.exe" \
  -sizes "$(cygpath -w "$ROOT/re_notes/mergedreads-data/stretch-sizes-st-base-150-175.tsv")" \
  -game "$G" \
  -dir "$SCRATCH\\store" \
  -gb 20 -ref 60 -after 0,2,5,10,20,30 -writecap 600 \
  -procs "$(cygpath -w "$OUT/processes.txt")" \
  > "$OUT/writetail.tsv" 2> "$OUT/writetail.err"
code=$?
rmdir "$(cygpath -u "$SCRATCH")" 2>/dev/null
rm -f "$OUT/writetail.exe"
echo "writetail exit $code $(date '+%F %T')" >> "$OUT/before.txt"
exit $code
