#!/usr/bin/env bash
# combined8 on the coordinator's word: the suites and the build (chain8a.sh, a slot a step), then,
# only if they passed and wrote the tested commit, the machine turn (run8.sh in one whole-queue
# entry: build check, staging with keep-copies, plan, rest, probes, the run).
# Restartable: chain8a starts again from its first suite; run8 never starts a second title run.
# Usage: bash tools/bench/combined/turn8.sh   (from the worktree of fast/combined8)
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined8-chain"
cd "$WT" || exit 1
COMMIT="$(git rev-parse --short=9 HEAD)"
bash "$WT/tools/bench/combined/chain8a.sh"
code=$?
[ $code -ne 0 ] && { echo "[turn8] $(date -u +%FT%TZ) chain8a exit $code: no run" | tee -a "$LOGS/chain.txt"; exit $code; }
[ "$(tr -d ' \r\n' < "$LOGS/tested-commit.txt")" = "$COMMIT" ] || { echo "[turn8] $(date -u +%FT%TZ) tested commit is not $COMMIT: no run" | tee -a "$LOGS/chain.txt"; exit 1; }
python -I "$WT/tools/bench/cargo_slot.py" --all -- bash "$WT/tools/bench/combined/run8.sh"
code=$?
echo "[turn8] $(date -u +%FT%TZ) run8 exit $code" | tee -a "$LOGS/chain.txt"
exit $code
