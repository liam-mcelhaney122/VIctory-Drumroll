#!/usr/bin/env bash
# Waits for the detached series (turn10.sh) to end, at most 100 minutes a call (an agent's
# background task is stopped at two hours; call it again if it says "still running"). Prints the
# chain log's new lines as they come. Exit 0 when turn10-ended.txt is newer than turn10-started.txt,
# 2 when it is still running at the limit.
set -u
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined10-chain"
deadline=$(( $(date +%s) + ${1:-6000} ))
seen=$(wc -l < "$LOGS/chain.txt" 2>/dev/null || echo 0)
while :; do
  now=$(wc -l < "$LOGS/chain.txt" 2>/dev/null || echo 0)
  [ "$now" -gt "$seen" ] && { sed -n "$((seen + 1)),${now}p" "$LOGS/chain.txt"; seen=$now; }
  if [ -f "$LOGS/turn10-ended.txt" ] && [ "$LOGS/turn10-ended.txt" -nt "$LOGS/turn10-started.txt" ]; then
    echo "ended: $(cat "$LOGS/turn10-ended.txt")"; exit 0
  fi
  [ "$(date +%s)" -ge $deadline ] && { echo "still running"; exit 2; }
  sleep 30
done
