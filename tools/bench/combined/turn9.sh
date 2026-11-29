#!/usr/bin/env bash
# combined9 on the coordinator's word: the suites and the build (chain9.sh, a slot a step), then,
# only if they passed and wrote the tested commit, the machine turn (run9.sh in one whole-queue
# entry: build check, staging with keep-copies, both plans, rest, one probe, run 9, run 9t, readings).
# Restartable: chain9 starts again from its first suite; run9 never starts a run twice.
# Usage: bash tools/bench/combined/turn9.sh   (from the worktree of fast/combined9; in the
# background with a timeout of 7,200,000 ms or more)
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined9-chain"
mkdir -p "$LOGS"
cd "$WT" || exit 1
COMMIT="$(git rev-parse --short=9 HEAD)"
bash "$WT/tools/bench/combined/chain9.sh"
code=$?
[ $code -ne 0 ] && { echo "[turn9] $(date -u +%FT%TZ) chain9 exit $code: no run" | tee -a "$LOGS/chain.txt"; exit $code; }
[ "$(tr -d ' \r\n' < "$LOGS/tested-commit.txt")" = "$COMMIT" ] || { echo "[turn9] $(date -u +%FT%TZ) tested commit is not $COMMIT: no run" | tee -a "$LOGS/chain.txt"; exit 1; }
python -I "$WT/tools/bench/cargo_slot.py" --all -- bash "$WT/tools/bench/combined/run9.sh"
code=$?
echo "[turn9] $(date -u +%FT%TZ) run9 exit $code" | tee -a "$LOGS/chain.txt"
exit $code
