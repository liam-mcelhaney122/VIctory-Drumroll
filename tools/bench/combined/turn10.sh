#!/usr/bin/env bash
# combined10's series on the coordinator's word: only if chain10 wrote the tested commit and the
# crates have not changed since, run10.sh in one whole-queue entry. The series takes longer than
# an agent's background task may run (six title runs with rests, maybe repeats: about two hours), so
# this script is started detached (PowerShell Start-Process) and wait10.sh is what the agent waits
# on; nothing of the agent's can then stop the series half-way.
# Usage: bash tools/bench/combined/turn10.sh   (from the worktree of fast/combined10)
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined10-chain"
mkdir -p "$LOGS"
cd "$WT" || exit 1
say() { echo "[turn10] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
TESTED="$(tr -d ' \r\n' < "$LOGS/tested-commit.txt" 2>/dev/null)"
[ -n "$TESTED" ] || { say "no tested commit: no series"; exit 1; }
git diff --quiet "$TESTED" HEAD -- crates apps Cargo.toml Cargo.lock || { say "sources changed since $TESTED: no series"; exit 1; }
echo "$(date -u +%FT%TZ) $$" > "$LOGS/turn10-started.txt"
python -I "$WT/tools/bench/cargo_slot.py" --all -- bash "$WT/tools/bench/combined/run10.sh"
code=$?
say "run10 exit $code"
echo "$(date -u +%FT%TZ) exit $code" > "$LOGS/turn10-ended.txt"
exit $code
