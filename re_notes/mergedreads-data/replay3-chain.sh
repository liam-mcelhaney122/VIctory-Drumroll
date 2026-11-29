#!/usr/bin/env bash
# The merged-reads replay (no title), one queue entry holding every slot:
#   python -I tools/bench/cargo_slot.py --all -- bash replay3-chain.sh
# Reads the game's packages read-only; writes only into this scratchpad.
D=/c/Users/Liam/AppData/Local/Temp/claude/0a4fa67e713e57f0/96e8ad38-6bd0-4db5-993b-0a2439c485ca/scratchpad
OUT=$D/replay3
mkdir -p "$OUT"
G='C:\Users\Liam\Downloads\GTA6.Xbox.v1.0.2.1'
{
  echo "start $(date '+%F %T')"
  echo "--- processes now (MSYS_NO_PATHCONV: Git Bash turns /fo into a path otherwise)"
  MSYS_NO_PATHCONV=1 /c/Windows/System32/tasklist.exe /fo csv /nh | cut -d, -f1 | sort | uniq -c | sort -rn | head -40
  echo "--- the last bench runs"
  ls -lt --time-style=+%F_%T "$LOCALAPPDATA/DexNom Runtime/bench" | head -4
} > "$OUT/before.txt" 2>&1
if MSYS_NO_PATHCONV=1 /c/Windows/System32/tasklist.exe /fo csv /nh | grep -qi '^"victory.exe"'; then echo "a victory.exe runs: no replay" >> "$OUT/before.txt"; exit 6; fi
"$D/replay2.exe" \
  -log 'C:\Users\Liam\AppData\Local\Temp\claude\0a4fa67e713e57f0\4f45035f-f462-4ce2-9862-71a4d3d195f1\scratchpad\run7\dstorage.log' \
  -game "$G" \
  -from 1795815534202 -to 1795815559202 \
  -plan "$(cygpath -w "$D/plan-st-base-150-175.tsv")" \
  -alone "$(cygpath -w "$D/alone-st-base-150-175.tsv")" \
  -phases small:6:20,alone:6:60,plan:6:60,alone:6:60,plan:6:60,merged:6:60,small:6:20 \
  > "$OUT/replay3.tsv" 2> "$OUT/replay3.err"
echo "replay2 exit $? $(date '+%F %T')" >> "$OUT/before.txt"
