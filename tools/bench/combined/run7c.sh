#!/usr/bin/env bash
# combined7's repeat on the coordinator's word (after the warm combined7w), in one whole-queue entry:
#   python -I tools/bench/cargo_slot.py --all -- bash tools/bench/combined/run7c.sh
# The staged binary as it is: the warm's (36113bba8's tree = f3d5a261f, sha256 cf5b3b2c...), not
# restaged; set combined7c-env.txt = run 7's set + VICTORY_SAVE_AT_CLOSE=1 (so a pipeline first
# drawn here is booked at the close), own output folders. Plan (a plan-driven warm only if it has
# work), library state, a rest of 15 minutes, the read probe from band PROBE_FIRST (15), the run;
# after it the library state and the save line. Never a second run.
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined7c-chain"
P="$R/cache-place/pipelines"
mkdir -p "$LOGS"
step() { echo "[run7c] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
digest() { sha256sum < "$1" | cut -d' ' -f1; }
EXPECT="cf5b3b2c3729206c43594bc3b3dcb8c8b0f5a0f80c0ba69a3f79a62297cf0cd3"
cd "$WT" || exit 1
step "the word's chain at $(git rev-parse --short=9 HEAD)"
[ -f "$LOGS/run-started.txt" ] && { step "a run was started by this chain before ($(cat "$LOGS/run-started.txt")): no second run"; exit 7; }
git ls-files --error-unmatch tools/bench/combined/combined7c-env.txt > /dev/null 2>&1 || { step "combined7c-env.txt is not committed: stop"; exit 1; }
[ "$(digest "$R/victory.exe")" = "$EXPECT" ] || { step "the staged victory.exe is not the warm's $EXPECT: stop"; exit 1; }
step "staged victory.exe is the warm's ($EXPECT)"
library_state() {
  for f in host-pipelines.bin early-pipelines.txt known-pipelines.bin known-shaders.bin slow-pipelines.txt; do
    printf '%s %s bytes, %s lines, mtime %s; ' "$f" "$(stat -c %s "$P/$f" 2>/dev/null)" "$(wc -l < "$P/$f" 2>/dev/null)" "$(stat -c %y "$P/$f" 2>/dev/null | cut -c1-19)"
  done
}
EXE="$(cygpath -w "$R")\\victory.exe"
ENVF="$(cygpath -w "$WT/tools/bench/combined/combined7c-env.txt")"
plan_ok() { grep -qE '; 0 to make, ' "$1" && grep -qE '^0 to put in the pipeline library' "$1"; }
python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENVF" > "$LOGS/plan.txt" 2>&1
step "plan: $(grep -E 'to make|to put in' "$LOGS/plan.txt" | tr '\n' ' ')"
if ! plan_ok "$LOGS/plan.txt"; then
  step "the plan has work: a warm with VICTORY_WARM_TIMING=1"
  python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENVF" warm > "$LOGS/warm.txt" 2>&1
  python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENVF" > "$LOGS/plan-after-warm.txt" 2>&1
  step "plan again: $(grep -E 'to make|to put in' "$LOGS/plan-after-warm.txt" | tr '\n' ' ')"
  plan_ok "$LOGS/plan-after-warm.txt" || { step "the plan still has work: no run"; exit 4; }
fi
step "library before: $(library_state)"
(cd "$WT/tools/streamlag" && go build -o "$LOGS/writetail.exe" ./writetail) > "$LOGS/probe-build.txt" 2>&1 || { step "probe tool not built: no run"; exit 6; }
step "probe tool built; rest of 15 minutes begins"
rest_end=$(( $(date +%s) + 900 ))
while [ "$(date +%s)" -lt $rest_end ]; do sleep 20; done
step "rest over"
G='C:\Users\Liam\Downloads\GTA6.Xbox.v1.0.2.1'
SIZES="$(cygpath -w "$WT/re_notes/mergedreads-data/stretch-sizes-st-base-150-175.tsv")"
passed=0
for n in 1 2 3 4 5; do
  band=$(( (${PROBE_FIRST:-15} - 1 + n) % 16 ))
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
[ "$(digest "$R/victory.exe")" = "$EXPECT" ] || { step "the staged victory.exe changed during the wait: no run"; exit 1; }
step "quiet: nothing compiling or running; the repeat starts"
mkdir -p "$R/frames-combined7c" "$R/tl-combined7c"
echo "$(date -u +%FT%TZ)" > "$LOGS/run-started.txt"
NOTE="combined run 7, repeated (combined7c): the warm's staged binary cf5b3b2c (fast/combined f3d5a261f's tree: run 7's 7babb6c70 + VICTORY_SAVE_AT_CLOSE) with run 7's set + VICTORY_SAVE_AT_CLOSE=1, own output folders; cache-place; after a 15 min rest and read probes (combined7c-chain/probe-*.tsv)"
python -I "$WT/tools/bench/combined/run3.py" run "$EXE" "$ENVF" combined7c "$NOTE" > "$LOGS/bench.txt" 2>&1
step "bench exit $?"
step "written: frames $(du -sm "$R/frames-combined7c" | cut -f1) MB, timeline $(du -sm "$R/tl-combined7c" | cut -f1) MB"
step "library after: $(library_state)"
CLOG="$(ls -d "$LOCALAPPDATA/DexNom Runtime/bench/"*-combined7c 2>/dev/null | tail -1)/run.log"
step "the save at the close: $(sed 's/\x1b\[[0-9;]*m//g' "$CLOG" | grep -E 'VICTORY_SAVE_AT_CLOSE\)' | tail -1 | cut -c1-300)"
