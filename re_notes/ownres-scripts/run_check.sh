#!/bin/sh
# The warm step again, checked (0 to make), then the run ownres-check-ua-split (re_notes/ownres.md 18.4):
# the 18.0 settings plus VICTORY_CARD_UA=check and VICTORY_PIECE_SPLIT=1, run 24's redirect, one run,
# no alternation.
set -e
cd /c/Users/Liam/Desktop/dexnom-victory/.worktrees/ownres
B="$LOCALAPPDATA/DexNom Runtime/bench/ownres-exe"
D="$LOCALAPPDATA/DexNom Runtime/bench/ownres-data"
mkdir -p "$D/cap-check" "$D/tl-check"
# A plain pass first: it must have nothing to make (the library is whole). Then --again, which makes
# every pipeline once more on purpose (the driver's own cache warm before the run).
python -I re_notes/ownres-scripts/warm_ownres.py > "$D/warm-check.txt" 2>&1
grep -E "pipelines known|to make|in the library|made in" "$D/warm-check.txt"
if ! grep -qE "; 0 to make" "$D/warm-check.txt"; then
  echo "WARM: something left to make: no run"
  exit 3
fi
python -I re_notes/ownres-scripts/warm_ownres.py --again > "$D/warm-check-again.txt" 2>&1
grep -E "made in|in the library" "$D/warm-check-again.txt"
python tools/bench/bench.py run --label ownres-check-ua-split --console series-s --exe "$B/victory.exe" --sample 150 \
  --env "VICTORY_CACHE_DIR=$B/cache-own" \
  --env VICTORY_OWN_BUFFER=1 --env VICTORY_OWN_BUFFER_REDIRECT=1 --env VICTORY_OWN_BUFFER_REDIRECT_RECORDS=1 \
  --env VICTORY_OWN_BUFFER_COPIES_CARD=1 --env VICTORY_OWN_BUFFER_DIRECT=1 --env VICTORY_OWN_BUFFER_FILLS_CARD=1 \
  --env VICTORY_OWN_BUFFER_FORCE=1 --env VICTORY_OWN_BUFFER_HEAP_READS=1 --env VICTORY_OWN_BUFFER_MAPPED=1 \
  --env VICTORY_OWN_BUFFER_MARKS=1 --env VICTORY_OWN_BUFFER_POOL_LINES=1 --env VICTORY_OWN_BUFFER_WIDE=1 \
  --env VICTORY_OWN_RESOURCES=1 --env VICTORY_OWN_RESOURCES_COPIES=1 --env VICTORY_OWN_RESOURCES_SMALL=1 \
  --env VICTORY_PORT_WRITES_FLAGS=1 \
  --env VICTORY_CARD_UA=check --env VICTORY_PIECE_SPLIT=1 \
  --env "VICTORY_FAULT_BOOK=$D/check" --env VICTORY_FAULT_BOOK_AT=120,128,136,144 \
  --env "VICTORY_CAPTURE=$D/cap-check" --env VICTORY_CAPTURE_DENSE=all \
  --env VICTORY_CAPTURE_FULL=15,20,40,45,70,75,98,121,126,131,136,151,196,206 --env VICTORY_CAPTURE_WORLD=1 \
  --env "VICTORY_TIMELINE=200+208+216+224,8,$D/tl-check/timeline.json"
