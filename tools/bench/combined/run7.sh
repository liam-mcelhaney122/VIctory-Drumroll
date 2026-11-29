#!/usr/bin/env bash
# The combined7 chain on the owner's word, in one whole-queue entry:
#   python -I tools/bench/cargo_slot.py --all -- bash tools/bench/combined/run7.sh
# 1. The suites again only if the crates' sources differ from those chain7a tested
#    ($R/combined7-chain/tested-commit.txt); the build check (cargo directly: every slot is held);
#    the staging with checked keep-copies and the plan (stage7.sh, restartable); a warm with
#    VICTORY_WARM_TIMING=1 only if the plan has work; the probe tool built.
# 2. A rest of 15 minutes, nothing written but this log.
# 3. The read probe (writetail -refonly, 30 s, six cold reads in flight, its own band each time,
#    bands PROBE_FIRST (10) on: run 6 read 0 to 4, run 6a 5 to 9): passes at p95 under 10 ms, no
#    read over 100 ms in cold seconds, and at least three cold seconds (the tool's own verdict
#    takes one); if not, 5 minutes and again, at most four more times.
# 4. The run, whatever the last probe said, once nothing compiles or runs.
# Restartable: a second try repeats 1 to 3 (the staging finds its own first staging); it never
# starts a second title run: the run's start is noted in $LOGS/run-started.txt first.
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined7-chain"
mkdir -p "$LOGS"
step() { echo "[run7] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
cd "$WT" || exit 1
COMMIT="$(git rev-parse --short=9 HEAD)"
step "the word's chain at $COMMIT"
[ -f "$LOGS/run-started.txt" ] && { step "a title run was started by this chain before ($(cat "$LOGS/run-started.txt")): no second run"; exit 7; }
[ -n "$(git status --porcelain --untracked-files=no)" ] && { step "tracked files changed: stop"; exit 1; }
[ -f "$WT/tools/bench/combined/combined7-env.txt" ] || { step "no combined7-env.txt (VICTORY_OWN_TEXTURES not yet decided): stop"; exit 1; }
git ls-files --error-unmatch tools/bench/combined/combined7-env.txt > /dev/null 2>&1 || { step "combined7-env.txt is not committed: stop"; exit 1; }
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
bash "$WT/tools/bench/combined/stage7.sh" "$COMMIT"
code=$?
EXE="$(cygpath -w "$R")\\victory.exe"
ENVF="$(cygpath -w "$WT/tools/bench/combined/combined7-env.txt")"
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
# 16 bands of the last 22 % of every package (1.4 % each). Bands 9 to 15 were read by tonight's
# probes (run 4: 9; run 5: 10 to 14; the plain run: 15); 0 to 8 by none since the 20:01 test.
passed=0
for n in 1 2 3 4 5; do
  band=$(( (${PROBE_FIRST:-10} - 1 + n) % 16 ))
  "$LOGS/writetail.exe" -refonly -sizes "$SIZES" -game "$G" -ref 30 -bands 16 -band $band \
    -procs "$(cygpath -w "$LOGS/probe-$n-processes.txt")" > "$LOGS/probe-$n.tsv" 2> "$LOGS/probe-$n.err"
  pcode=$?
  PROBE_END="$(date -u +%FT%TZ)"
  cold="$(sed -nE 's/^# probe verdict: [a-z]+ \(cold seconds ([0-9]+),.*/\1/p' "$LOGS/probe-$n.tsv")"
  step "probe $n (band $band) exit $pcode, cold seconds ${cold:-?}: $(grep -E '^# (ref|probe|failed)' "$LOGS/probe-$n.tsv" | tr '\n' ' ')"
  if [ $pcode -eq 0 ] && [ "${cold:-0}" -ge 3 ]; then passed=1; break; fi
  [ $pcode -eq 0 ] && step "probe $n passed the tool's verdict with ${cold:-?} cold seconds: under three, not a pass"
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
mkdir -p "$R/frames-combined7" "$R/tl-combined7"
echo "$(date -u +%FT%TZ) $COMMIT" > "$LOGS/run-started.txt"
TEX="$(grep -E '^VICTORY_OWN_TEXTURES=' "$WT/tools/bench/combined/combined7-env.txt" | cut -d= -f2)"
NOTE="combined run 7: fast/combined $COMMIT (run 6's 281b04967 + fast/tablesfill 324a8468c + fast/hostlists0 4132a09c1 + fast/landread a449b4505 + fast/ownheap fba035ab8 + VICTORY_TIMELINE_WORLD and the sweep scaled with the view places' store); run 6's set + VICTORY_OWN_HEAP_CHECK=1, VICTORY_TABLES_AT_FILL=1 with check 64 (pool 144 blocks), VICTORY_VIEW_PLACES_CELLS=524288, VICTORY_LIST_CENSUS=1 (no host lists), VICTORY_LAND_READ_ONLY=check with the read census on the pool 0x948a00000 at world 60,112,177 s x 10,20,20 frames; VICTORY_OWN_TEXTURES=${TEX:-off}; timeline at film 135 s x 8 frames (VICTORY_TIMELINE_WORLD=1); every frame of film 160-172 s at full size; cache-place; after a 15 min rest and read probes (combined7-chain/probe-*.tsv)"
python -I "$WT/tools/bench/combined/run3.py" run "$EXE" "$ENVF" combined7 "$NOTE" > "$LOGS/bench.txt" 2>&1
step "bench exit $?"
step "written: frames $(du -sm "$R/frames-combined7" | cut -f1) MB, timeline $(du -sm "$R/tl-combined7" | cut -f1) MB"
