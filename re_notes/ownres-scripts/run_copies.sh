#!/bin/sh
# The warm step again, then the run ownres-copies (re_notes/ownres.md 11.8), one after the other.
set -e
cd /c/Users/Liam/Desktop/dexnom-victory/.worktrees/ownres
B="$LOCALAPPDATA/DexNom Runtime/bench/ownres-exe"
D="$LOCALAPPDATA/DexNom Runtime/bench/ownres-data"
mkdir -p "$D/cap-copies" "$D/tl-copies"
python -I re_notes/ownres-scripts/warm_ownres.py --again
python tools/bench/bench.py run --label ownres-copies --console series-s --exe "$B/victory.exe" --sample 150 \
  --env "VICTORY_CACHE_DIR=$B/cache-own" \
  --env VICTORY_OWN_BUFFER=1 --env VICTORY_OWN_BUFFER_REDIRECT=1 --env VICTORY_OWN_BUFFER_REDIRECT_RECORDS=1 \
  --env VICTORY_OWN_BUFFER_COPIES_CARD=1 --env VICTORY_OWN_BUFFER_DIRECT=1 --env VICTORY_OWN_BUFFER_FILLS_CARD=1 \
  --env VICTORY_OWN_BUFFER_FORCE=1 --env VICTORY_OWN_BUFFER_HEAP_READS=1 --env VICTORY_OWN_BUFFER_MAPPED=1 \
  --env VICTORY_OWN_BUFFER_MARKS=1 --env VICTORY_OWN_BUFFER_POOL_LINES=1 --env VICTORY_OWN_BUFFER_WIDE=1 \
  --env "VICTORY_CAPTURE=$D/cap-copies" --env VICTORY_CAPTURE_DENSE=all \
  --env VICTORY_CAPTURE_FULL=15,20,40,45,70,75,98,121,126,131,136,151,196,206 --env VICTORY_CAPTURE_WORLD=1 \
  --env "VICTORY_TIMELINE=200+208+216+224,8,$D/tl-copies/timeline.json" \
  --env VICTORY_AB=8,VICTORY_CARD_COPIES --env VICTORY_CARD_COPIES_CHECK=1 --env VICTORY_LAND_AT_LOCK=1
