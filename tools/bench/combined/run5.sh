#!/usr/bin/env bash
# The combined5 chain on the owner's word, in one whole-queue entry:
#   python -I tools/bench/cargo_slot.py --all -- bash tools/bench/combined/run5.sh
# 1. The suites again only if the crates' sources differ from those chain5a tested
#    ($R/combined5-chain/tested-commit.txt); the build check (cargo directly: every slot is held);
#    the staging with checked keep-copies and the plan (stage5.sh); a warm with
#    VICTORY_WARM_TIMING=1 only if the plan has work; the probe tool built.
# 2. A rest of 15 minutes, nothing written but this log.
# 3. The read probe (writetail -refonly, 30 s, six cold reads in flight, its own band each time):
#    passes at p95 under 10 ms and no read over 100 ms in cold seconds; if not, 5 minutes and
#    again, at most four more times.
# 4. The run, whatever the last probe said, once nothing compiles or runs.
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined5-chain"
mkdir -p "$LOGS"
step() { echo "[run5] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
cd "$WT" || exit 1
COMMIT="$(git rev-parse --short=9 HEAD)"
step "the word's chain at $COMMIT"
[ -n "$(git status --porcelain --untracked-files=no)" ] && { step "tracked files changed: stop"; exit 1; }
export CARGO_BUILD_JOBS=6
TESTED="$(tr -d ' \r\n' < "$LOGS/tested-commit.txt" 2>/dev/null)"
if [ -n "$TESTED" ] && git diff --quiet "$TESTED" HEAD -- crates apps Cargo.toml Cargo.lock; then
  step "crates, apps and Cargo files unchanged since $TESTED (its suites stand)"
else
  step "sources changed since '$TESTED': the suites again"
  for crate in victory-gpu victory-loader victory-hle; do
    cargo test --profile diag -p "$crate" --features diagnostics > "$LOGS/test-word-$crate.txt" 2>&1
    step "test $crate exit $?: $(grep -E '^test result:' "$LOGS/test-word-$crate.txt" | head -1)"
  done
fi
cargo build --profile diag -p victory --features diagnostics --bins > "$LOGS/build-word.txt" 2>&1
code=$?
step "build exit $code: $(grep -cE '^\s+Compiling ' "$LOGS/build-word.txt") crates compiled"
[ $code -ne 0 ] && { step "build failed: no run"; exit 3; }
bash "$WT/tools/bench/combined/stage5.sh" "$COMMIT"
code=$?
EXE="$(cygpath -w "$R")\\victory.exe"
ENVF="$(cygpath -w "$WT/tools/bench/combined/combined5-env.txt")"
plan_ok() { grep -qE '; 0 to make, ' "$1" && grep -qE '^0 to put in the pipeline library' "$1"; }
if [ $code -eq 4 ]; then
  lib="$R/cache-place/pipelines/host-pipelines.bin"
  step "the plan has work: a warm with VICTORY_WARM_TIMING=1; library before $(stat -c %s "$lib" 2>/dev/null) bytes"
  python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENVF" warm > "$LOGS/warm.txt" 2>&1
  step "warm exit $?; library after $(stat -c %s "$lib" 2>/dev/null) bytes"
  python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENVF" > "$LOGS/plan-after-warm.txt" 2>&1
  step "plan again: $(grep -E 'to make|to put in' "$LOGS/plan-after-warm.txt" | tr '\n' ' ')"
  plan_ok "$LOGS/plan-after-warm.txt" || { step "the plan still has work: no run"; exit 4; }
elif [ $code -ne 0 ]; then
  step "staging or plan failed (exit $code): no run"; exit 1
fi
(cd "$WT/tools/streamlag" && go build -o "$LOGS/writetail.exe" ./writetail) > "$LOGS/probe-build.txt" 2>&1 || { step "probe tool not built: no run"; exit 6; }
step "probe tool built; rest of 15 minutes begins"
rest_end=$(( $(date +%s) + 900 ))
while [ "$(date +%s)" -lt $rest_end ]; do sleep 20; done
step "rest over"
G='C:\Users\Liam\Downloads\GTA6.Xbox.v1.0.2.1'
SIZES="$(cygpath -w "$WT/re_notes/mergedreads-data/stretch-sizes-st-base-150-175.tsv")"
# 16 bands of the last 22 % of every package (1.4 % each). Run 4's probe read band 9; these read
# bands PROBE_FIRST (10) on (each a band not read since the 20:01 test; the first try of 02:49 read band 10).
passed=0
for n in 1 2 3 4 5; do
  band=$(( ${PROBE_FIRST:-10} - 1 + n ))
  "$LOGS/writetail.exe" -refonly -sizes "$SIZES" -game "$G" -ref 30 -bands 16 -band $band \
    -procs "$(cygpath -w "$LOGS/probe-$n-processes.txt")" > "$LOGS/probe-$n.tsv" 2> "$LOGS/probe-$n.err"
  pcode=$?
  PROBE_END="$(date -u +%FT%TZ)"
  step "probe $n (band $band) exit $pcode: $(grep -E '^# (ref|probe|failed)' "$LOGS/probe-$n.tsv" | tr '\n' ' ')"
  if [ $pcode -eq 0 ]; then passed=1; break; fi
  [ $n -lt 5 ] && { rest_end=$(( $(date +%s) + 300 )); while [ "$(date +%s)" -lt $rest_end ]; do sleep 20; done; }
done
step "probes: $( [ $passed -eq 1 ] && echo passed || echo 'none passed' ); the last ended $PROBE_END; the run follows"
deadline=$(( $(date +%s) + 2700 ))
while :; do
  busy="$(MSYS_NO_PATHCONV=1 tasklist /FO CSV /NH | grep -iE '^"(cargo|rustc|link|victory[^"]*)\.exe"' | cut -d, -f1 | sort | uniq -c | tr '\n' ' ')"
  [ -z "$busy" ] && break
  [ "$(date +%s)" -ge $deadline ] && { step "no quiet machine in 45 minutes (busy: $busy): no run"; exit 5; }
  sleep 15
done
step "quiet: nothing compiling or running; the run starts"
mkdir -p "$R/frames-combined5" "$R/tl-combined5"
NOTE="combined run 5: fast/combined $COMMIT (combined4's 3cbacc9b6 + VICTORY_FLIP_AT_LANDING on by default + fast/drawbind b676976e9 + fast/submitpath 84780e92c); combined4's set without the merged-reads alternation and its check and without the lean re-check, + VICTORY_BIND_SPLIT=1, VICTORY_BIND_SAME_CHECK=64, VICTORY_AB=8,VICTORY_BIND_SAME, timeline 198+206 x 8 frames, read census at world 20,112,157,177,222 s x 20 frames (layer's own reads apart); cache-place; after a 15 min rest and read probes (combined5-chain/probe-*.tsv)"
python -I "$WT/tools/bench/combined/run3.py" run "$EXE" "$ENVF" combined5 "$NOTE" > "$LOGS/bench.txt" 2>&1
step "bench exit $?"
step "written: frames $(du -sm "$R/frames-combined5" | cut -f1) MB, timeline $(du -sm "$R/tl-combined5" | cut -f1) MB"
