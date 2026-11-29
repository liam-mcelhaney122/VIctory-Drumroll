#!/usr/bin/env bash
# combined-plain1, in one whole-queue entry (run 5's order):
#   python -I tools/bench/cargo_slot.py --all -- bash tools/bench/combined/run_plain.sh
# 1. The build check (cargo directly: every slot is held; the plain build was made before through
#    one slot); staging with checked keep-copies and the plan (stage_plain.sh: no warm, stop on
#    work); the probe tool and the outside driver sampler built.
# 2. A rest of 15 minutes, nothing written but this log.
# 3. The read probe (writetail -refonly, 30 s, its own band each time): passes at p95 under 10 ms
#    and no read over 100 ms in cold seconds; if not, 5 minutes and again, at most four more times.
# 4. The run, whatever the last probe said, once nothing compiles or runs; drvsample beside it.
# 5. The diagnostics binaries put back (restore_plain.sh), also after a stop past the staging.
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined-plain1-chain"
mkdir -p "$LOGS"
step() { echo "[run_plain] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
cd "$WT" || exit 1
COMMIT="$(git rev-parse --short=9 HEAD)"
step "chain at $COMMIT"
[ -n "$(git status --porcelain --untracked-files=no)" ] && { step "tracked files changed: stop"; exit 1; }
export CARGO_BUILD_JOBS=6
cargo build --profile diag -p victory --bins > "$LOGS/build-check.txt" 2>&1
code=$?
step "build check (diag profile, no features) exit $code: $(grep -cE '^\s+Compiling ' "$LOGS/build-check.txt") crates compiled"
[ $code -ne 0 ] && { step "build failed: no run"; exit 3; }
bash "$WT/tools/bench/combined/stage_plain.sh" "$COMMIT"
code=$?
if [ $code -ne 0 ]; then
  step "staging or plan stopped (exit $code): no run"
  [ "$(tr -d ' \r\n' < "$R/staged-commit.txt")" = "$COMMIT-plain" ] && bash "$WT/tools/bench/combined/restore_plain.sh"
  exit $code
fi
(cd "$WT/tools/streamlag" && go build -o "$LOGS/writetail.exe" ./writetail) > "$LOGS/probe-build.txt" 2>&1 \
  && (cd "$WT/tools/bench/combined/drvsample" && go build -o "$LOGS/drvsample.exe" .) >> "$LOGS/probe-build.txt" 2>&1 \
  || { step "probe tool or sampler not built: no run"; bash "$WT/tools/bench/combined/restore_plain.sh"; exit 6; }
step "probe tool and sampler built; rest of 15 minutes begins"
rest_end=$(( $(date +%s) + 900 ))
while [ "$(date +%s)" -lt $rest_end ]; do sleep 20; done
step "rest over"
G='C:\Users\Liam\Downloads\GTA6.Xbox.v1.0.2.1'
SIZES="$(cygpath -w "$WT/re_notes/mergedreads-data/stretch-sizes-st-base-150-175.tsv")"
# 16 bands of the last 22 % of every package. Run 5 read bands 10 to 14 (and 9 in run 4); these
# read 15, then 0 to 3 (the sequence wraps).
passed=0
for n in 1 2 3 4 5; do
  band=$(( (14 + n) % 16 ))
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
  [ "$(date +%s)" -ge $deadline ] && { step "no quiet machine in 45 minutes (busy: $busy): no run"; bash "$WT/tools/bench/combined/restore_plain.sh"; exit 5; }
  sleep 15
done
step "quiet: nothing compiling or running; the run starts"
EXE="$(cygpath -w "$R")\\victory.exe"
ENVF="$(cygpath -w "$WT/tools/bench/combined/combined-plain1-env.txt")"
"$LOGS/drvsample.exe" -exe "$EXE" -out "$(cygpath -w "$LOGS/drvsample.tsv")" -captions "$(cygpath -w "$LOGS/captions.tsv")" -wait 600 > "$LOGS/drvsample.out" 2>&1 &
SAMPLER=$!
NOTE="combined plain run 1: fast/combined $COMMIT built without the diagnostics feature (profile diag); run 5's set without its instruments (combined-plain1-env.txt), no capture (a plain build has none); cache-place; after a 15 min rest and read probes (combined-plain1-chain/probe-*.tsv); driver threads sampled from outside (drvsample.tsv)"
python -I "$WT/tools/bench/combined/run3.py" run "$EXE" "$ENVF" combined-plain1 "$NOTE" > "$LOGS/bench.txt" 2>&1
step "bench exit $?"
for i in $(seq 1 60); do kill -0 $SAMPLER 2>/dev/null || break; sleep 2; done
kill $SAMPLER 2>/dev/null
step "sampler: $(grep -vc '^#' "$LOGS/drvsample.tsv" 2>/dev/null) lines; $(cat "$LOGS/drvsample.out" 2>/dev/null | tr '\n' ' ')"
bash "$WT/tools/bench/combined/restore_plain.sh"
step "restore exit $?"
