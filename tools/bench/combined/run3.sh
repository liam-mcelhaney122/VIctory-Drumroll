#!/usr/bin/env bash
# The combined3 chain, part 2 (holding every slot of the machine queue): stage the built binary in
# rootlayout-exe with the old one kept (checked by sha256), the plan (a timed warm only if the
# plan has pipelines to make), a quiet machine at least ten minutes after the build, the run.
# Usage: bash run3.sh <commit> <build end, unix seconds>
set -u
COMMIT="$1"; BUILT="$2"
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined3-chain"
step() { echo "[run3] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
digest() { sha256sum < "$1" | cut -d' ' -f1; }
WR="$(cygpath -w "$R")"
OLD="$(tr -d ' \r\n' < "$R/staged-commit.txt")"
step "staged now: $OLD; to stage: $COMMIT"
# 1. Keep the staged files (checked copies), then stage the new ones.
for pair in "victory.exe:victory-$OLD.exe" "victory.pdb:victory-$OLD.pdb" "victory-warm.exe:victory-warm-$OLD.exe" "victory-play.exe:victory-play-$OLD.exe"; do
  src="${pair%%:*}"; dst="${pair#*:}"
  [ -f "$R/$src" ] || { step "no $src staged: stop"; exit 1; }
  want="$(digest "$R/$src")"
  if [ -f "$R/$dst" ]; then
    [ "$(digest "$R/$dst")" = "$want" ] || { step "$dst exists and differs from $src: stop"; exit 1; }
  else
    cp -p "$R/$src" "$R/$dst" || { step "keep-copy $dst failed: stop"; exit 1; }
    [ "$(digest "$R/$dst")" = "$want" ] || { step "keep-copy $dst differs: stop"; exit 1; }
  fi
  step "kept $src as $dst ($want)"
done
for f in victory.exe victory.pdb victory-warm.exe victory-play.exe; do
  cp "$WT/target/diag/$f" "$R/$f" || { step "staging $f failed: stop"; exit 1; }
  [ "$(digest "$R/$f")" = "$(digest "$WT/target/diag/$f")" ] || { step "staged $f differs from the build: stop"; exit 1; }
done
echo "$COMMIT" > "$R/staged-commit.txt"
step "staged $COMMIT: victory.exe sha256 $(digest "$R/victory.exe")"
# 2. The plan with the run's set.
EXE="$WR\\victory.exe"
ENVF="$(cygpath -w "$WT/tools/bench/combined/combined3-env.txt")"
python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENVF" > "$LOGS/plan.txt" 2>&1
step "plan exit $?: $(grep -E 'to make|to put in' "$LOGS/plan.txt" | tr '\n' ' ')"
plan_ok() { grep -qE '; 0 to make, ' "$1" && grep -qE '^0 to put in the pipeline library' "$1"; }
if ! plan_ok "$LOGS/plan.txt"; then
  lib="$R/cache-place/pipelines/host-pipelines.bin"
  step "the plan has work: a warm with VICTORY_WARM_TIMING=1; library before $(stat -c %s "$lib" 2>/dev/null) bytes"
  python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENVF" warm > "$LOGS/warm.txt" 2>&1
  step "warm exit $?; library after $(stat -c %s "$lib" 2>/dev/null) bytes"
  python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENVF" > "$LOGS/plan2.txt" 2>&1
  step "plan again: $(grep -E 'to make|to put in' "$LOGS/plan2.txt" | tr '\n' ' ')"
  plan_ok "$LOGS/plan2.txt" || { step "the plan still has work: no run"; exit 4; }
fi
# 3. A quiet machine: ten minutes after the build, no compiler, no other title or test binary.
deadline=$(( $(date +%s) + 2700 ))
while :; do
  busy="$(tasklist //FO CSV //NH | grep -iE '^"(cargo|rustc|link|victory[^"]*)\.exe"' | cut -d, -f1 | sort | uniq -c | tr '\n' ' ')"
  since=$(( $(date +%s) - BUILT ))
  if [ -z "$busy" ] && [ $since -ge 600 ]; then break; fi
  if [ "$(date +%s)" -ge $deadline ]; then step "no quiet machine in 45 minutes (busy: $busy): no run"; exit 5; fi
  sleep 15
done
step "quiet: $since s after the build, nothing compiling or running"
mkdir -p "$R/frames-combined3" "$R/tl-combined3"
# 4. The run.
NOTE="combined run 3: fast/combined $COMMIT (d0484f74c + fast/heaplocks c29404355 + fast/listexec 48a3ebc09 + fast/submitpath e936b35d6 + fast/warmer b089d70c0); combined2's recorded set without the fault books and the dense capture, full size at 27 seconds, VICTORY_INDIRECT_COSTS=1, VICTORY_CAPTURE_ASIDE=1, VICTORY_AB=8,VICTORY_HEAP_NOTES,VICTORY_INDIRECT_REPEAT (four combinations), timeline 196+204+212+220 x 8 frames; cache-place"
python -I "$WT/tools/bench/combined/run3.py" run "$EXE" "$ENVF" combined3 "$NOTE" > "$LOGS/bench.txt" 2>&1
step "bench exit $?"
step "written: frames $(du -sm "$R/frames-combined3" | cut -f1) MB, timeline $(du -sm "$R/tl-combined3" | cut -f1) MB"
