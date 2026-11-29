#!/usr/bin/env bash
# The title's requests of st-base's log replayed through our own queues and
# workers (dstorage.rs `replay_a_streaming_log`), no title, one queue entry
# holding every slot. From the worktree root:
#   python -I tools/bench/cargo_slot.py --all -- bash tools/streamlag/replay-queues.sh
# Six windows of 20 s of world time (world w = 1795815384202 + w*1000 ms in
# that log), merged reads off / serial / spread / spread / serial / off.
set -u
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
OUT="$ROOT/re_notes/mergedreads-data/replay-queues-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$OUT"
{
  echo "start $(date '+%F %T')"
  MSYS_NO_PATHCONV=1 /c/Windows/System32/tasklist.exe /fo csv /nh | cut -d, -f1 | sort | uniq -c | sort -rn | head -30
} > "$OUT/before.txt" 2>&1
if MSYS_NO_PATHCONV=1 /c/Windows/System32/tasklist.exe /fo csv /nh | grep -qi '^"victory.exe"'; then echo "a victory.exe runs: no replay" >> "$OUT/before.txt"; exit 6; fi
w() { echo $((1795815384202 + $1 * 1000)); }
export VICTORY_REPLAY_LOG='C:\Users\Liam\AppData\Local\Temp\claude\0a4fa67e713e57f0\4f45035f-f462-4ce2-9862-71a4d3d195f1\scratchpad\run7\dstorage.log'
export VICTORY_REPLAY_GAME='C:\Users\Liam\Downloads\GTA6.Xbox.v1.0.2.1'
export VICTORY_REPLAY_WINDOWS="$(w 150)-$(w 170):off,$(w 150)-$(w 170):off,$(w 150)-$(w 170):serial,$(w 150)-$(w 170):spread,$(w 150)-$(w 170):spread,$(w 150)-$(w 170):serial,$(w 150)-$(w 170):off"
export VICTORY_STREAM_LAG=1 VICTORY_DSTORAGE_WORKERS=6 VICTORY_INFLATE=libdeflate
cd "$ROOT"
cargo test --release -p victory-hle --features diagnostics -- replay_a_streaming_log --ignored --nocapture --test-threads=1 > "$OUT/replay.txt" 2>&1
echo "exit $? $(date '+%F %T')" >> "$OUT/before.txt"
