#!/usr/bin/env bash
# The split run combined6a on the coordinator's word, in one whole-queue entry:
#   python -I tools/bench/cargo_slot.py --all -- bash tools/bench/combined/run6a.sh
# Run 6's staged binary as it is (no build, no staging): its sha256 checked; the plan with the
# run's set (0 to make and 0 to put in, else no run: no warm is asked for here); a rest of 15
# minutes; the read probe as in run6.sh on bands 5 to 9 (0 to 4 were read for run 6); the run,
# whatever the last probe said, once nothing compiles or runs. Never a second title run.
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined6a-chain"
mkdir -p "$LOGS"
step() { echo "[run6a] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
digest() { sha256sum < "$1" | cut -d' ' -f1; }
EXPECT="c75b8ed7d1a77e2a800b65f93ed236d4a58dce111f0086d3ce2cee52441cd419"
cd "$WT" || exit 1
step "the word's chain at $(git rev-parse --short=9 HEAD)"
[ -f "$LOGS/run-started.txt" ] && { step "a title run was started by this chain before ($(cat "$LOGS/run-started.txt")): no second run"; exit 7; }
have="$(digest "$R/victory.exe")"
[ "$have" = "$EXPECT" ] || { step "the staged victory.exe is $have, not run 6's $EXPECT: no run"; exit 1; }
step "staged victory.exe is run 6's ($have)"
EXE="$(cygpath -w "$R")\\victory.exe"
ENVF="$(cygpath -w "$WT/tools/bench/combined/combined6a-env.txt")"
step "set $(digest "$WT/tools/bench/combined/combined6a-env.txt")"
python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENVF" > "$LOGS/plan.txt" 2>&1
step "plan exit $?: $(grep -E 'to make|to put in' "$LOGS/plan.txt" | tr '\n' ' ')"
if ! { grep -qE '; 0 to make, ' "$LOGS/plan.txt" && grep -qE '^0 to put in the pipeline library' "$LOGS/plan.txt"; }; then
  step "the plan has work: no run (a warm was not asked for)"; exit 4
fi
(cd "$WT/tools/streamlag" && go build -o "$LOGS/writetail.exe" ./writetail) > "$LOGS/probe-build.txt" 2>&1 || { step "probe tool not built: no run"; exit 6; }
step "probe tool built; rest of 15 minutes begins"
rest_end=$(( $(date +%s) + 900 ))
while [ "$(date +%s)" -lt $rest_end ]; do sleep 20; done
step "rest over"
G='C:\Users\Liam\Downloads\GTA6.Xbox.v1.0.2.1'
SIZES="$(cygpath -w "$WT/re_notes/mergedreads-data/stretch-sizes-st-base-150-175.tsv")"
passed=0
for n in 1 2 3 4 5; do
  band=$(( (${PROBE_FIRST:-5} - 1 + n) % 16 ))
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
step "quiet: nothing compiling or running; the run starts"
mkdir -p "$R/frames-combined6a" "$R/tl-combined6a"
echo "$(date -u +%FT%TZ)" > "$LOGS/run-started.txt"
NOTE="combined run 6a (split): run 6's binary c75b8ed7 and set without VICTORY_OWN_TEXTURES and VICTORY_OWN_TEXTURES_SAMPLE (textures on the old path); every frame of film 160-172 s at full size (VICTORY_CAPTURE_DENSE=160-172, DIV 1); cache-place; after a 15 min rest and read probes (combined6a-chain/probe-*.tsv)"
python -I "$WT/tools/bench/combined/run3.py" run "$EXE" "$ENVF" combined6a "$NOTE" > "$LOGS/bench.txt" 2>&1
step "bench exit $?"
step "written: frames $(du -sm "$R/frames-combined6a" | cut -f1) MB, timeline $(du -sm "$R/tl-combined6a" | cut -f1) MB"
