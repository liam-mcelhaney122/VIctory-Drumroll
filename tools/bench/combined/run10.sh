#!/usr/bin/env bash
# combined run 10, the host-lists series, on the coordinator's word, in one whole-queue entry:
#   python -I tools/bench/cargo_slot.py --all -- bash tools/bench/combined/run10.sh
# (started by turn10.sh, detached, so that no task of the agent's can stop it half-way).
# 1. No run if the crates' sources differ from those chain10 tested ($LOGS/tested-commit.txt); the
#    build check (cargo directly: every slot is held); the staging with checked keep-copies of run
#    9's binaries and the plans of the six sets (stage10.sh, restartable); a warm only if a plan
#    has work. The reference run (run 9's judged run: combined9r if it ran, else combined9) must
#    have run.
# 2. The card-UA table the series starts from: cache-place\card-ua\makers.txt as run 9's turn left
#    it, kept as makers-before-run10.txt; put back before every step (each step's census rewrites
#    it), each step's own kept as makers-after-<label>.txt; at the end the starting table goes back.
# 3. A rest of 10 minutes, then the steps 10a to 10f (combined10<x>-env.txt), one title run each,
#    each once nothing compiles or runs, with 5 minutes' rest between them. After each:
#    judge10.py on its log (device, the stage C line, the oracle, the pipelines) and picture10.py
#    against the reference's captures; the step's readings (port line reader, frame6, densenoise,
#    fullcolour) into $R/combined10-readings.
#    - judge "repeat" (a pipeline made or dropped being made): a warm, the six plans, the table put
#      back, 5 minutes' rest and the step once more as combined10<x>r; that one is judged. Never a
#      third.
#    - the series ENDS at the first step judged "end" or whose picture is not whole (or whose
#      verdict could not be read): written to $LOGS/series-end.txt, no further step.
# Restartable: a second try repeats 1; it never starts a run noted as started in $LOGS and never
# goes on past a step whose verdict ended the series. Writes $LOGS/series-done.txt at the end.
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
B="$LOCALAPPDATA/DexNom Runtime/bench"
LOGS="$R/combined10-chain"
L9="$R/combined9-chain"
READ="$R/combined10-readings"
mkdir -p "$LOGS" "$READ"
step() { echo "[run10] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
digest() { sha256sum < "$1" | cut -d' ' -f1; }
P="$R/cache-place/pipelines"
library_state() {
  for f in host-pipelines.bin early-pipelines.txt known-pipelines.bin known-shaders.bin slow-pipelines.txt; do
    printf '%s %s bytes, %s lines, mtime %s; ' "$f" "$(stat -c %s "$P/$f" 2>/dev/null)" "$(wc -l < "$P/$f" 2>/dev/null)" "$(stat -c %y "$P/$f" 2>/dev/null | cut -c1-19)"
  done
}
plan_ok() { grep -qE '; 0 to make, ' "$1" && grep -qE '^0 to put in the pipeline library' "$1"; }
rest() { local end=$(( $(date +%s) + $1 )); while [ "$(date +%s)" -lt $end ]; do sleep 20; done; }
quiet() {
  local deadline=$(( $(date +%s) + 2700 )) busy
  while :; do
    busy="$(MSYS_NO_PATHCONV=1 tasklist /FO CSV /NH | grep -iE '^"(cargo|rustc|link|victory[^"]*)\.exe"' | cut -d, -f1 | sort | uniq -c | tr '\n' ' ')"
    [ -z "$busy" ] && return 0
    [ "$(date +%s)" -ge $deadline ] && { step "no quiet machine in 45 minutes (busy: $busy)"; return 1; }
    sleep 15
  done
}
log_of() { echo "$(ls -d "$B/"*-"$1" 2>/dev/null | tail -1)/run.log"; }
finish() { step "$1"; echo "$(date -u +%FT%TZ) $1" > "$LOGS/series-done.txt"; }
STEPS="combined10a combined10b combined10c combined10d combined10e combined10f"
# (Every set planned; 11a runs after the series whatever step it ended at.)
PLANS="$STEPS combined11a"
cd "$WT" || exit 1
COMMIT="$(git rev-parse --short=9 HEAD)"
step "the word's series at $COMMIT"
[ -f "$LOGS/verdict-combined11a.txt" ] && { step "11a was run before: $(cat "$LOGS/verdict-combined11a.txt"); nothing to do"; exit 0; }
[ -f "$LOGS/series-end.txt" ] && step "the host-list series ended before: $(cat "$LOGS/series-end.txt"); only 11a is left"
[ -n "$(git status --porcelain --untracked-files=no)" ] && { step "tracked files changed: stop"; exit 1; }
for s in $PLANS; do
  git ls-files --error-unmatch "tools/bench/combined/$s-env.txt" > /dev/null 2>&1 || { step "$s-env.txt is not committed: stop"; exit 1; }
done
for f in judge10.py picture10.py stage10.sh check11.py checks9.py; do
  git ls-files --error-unmatch "tools/bench/combined/$f" > /dev/null 2>&1 || { step "$f is not committed: stop"; exit 1; }
done
export CARGO_BUILD_JOBS=6
TESTED="$(tr -d ' \r\n' < "$LOGS/tested-commit.txt" 2>/dev/null)"
if [ -n "$TESTED" ] && git diff --quiet "$TESTED" HEAD -- crates apps Cargo.toml Cargo.lock; then
  step "crates, apps and Cargo files unchanged since $TESTED (its suites stand)"
else
  step "sources changed since '$TESTED': no run (run chain10.sh first)"; exit 1
fi
# The reference: run 9's judged run.
REF=combined9
[ -f "$L9/run-started-combined9r.txt" ] && REF=combined9r
[ -f "$L9/run-started-$REF.txt" ] || { step "run 9's $REF never started: no reference, no series"; exit 1; }
REFF="$R/frames-$REF"
ls "$REFF"/full-*.png > /dev/null 2>&1 || { step "no full captures in frames-$REF: no series"; exit 1; }
step "reference: $REF ($(ls "$REFF"/full-*.png | wc -l) full captures)"
cargo build --profile diag -p victory --features diagnostics --bins > "$LOGS/build-word.txt" 2>&1
code=$?
step "build exit $code: $(grep -cE '^\s+Compiling ' "$LOGS/build-word.txt") crates compiled"
[ $code -ne 0 ] && { step "build failed: no run"; exit 3; }
bash "$WT/tools/bench/combined/stage10.sh" "$COMMIT"
code=$?
EXE="$(cygpath -w "$R")\\victory.exe"
STAGED="$(digest "$R/victory.exe")"
env_of() { cygpath -w "$WT/tools/bench/combined/$1-env.txt"; }
warm_and_plan() {
  # (The warm with the step's set; then the plans of all six.)
  local lib="$P/host-pipelines.bin"
  step "$1: a warm with VICTORY_WARM_TIMING=1 and $3's set; library before $(stat -c %s "$lib" 2>/dev/null) bytes"
  python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$(env_of "$3")" warm > "$LOGS/warm-$2.txt" 2>&1
  step "warm exit $?; library after $(stat -c %s "$lib" 2>/dev/null) bytes"
  local ok=0 s
  for s in $PLANS; do
    python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$(env_of "$s")" > "$LOGS/plan-$s-$2.txt" 2>&1
    step "plan $s again: $(grep -E 'to make|to put in' "$LOGS/plan-$s-$2.txt" | tr '\n' ' ')"
    plan_ok "$LOGS/plan-$s-$2.txt" || ok=1
  done
  return $ok
}
if [ $code -eq 4 ]; then
  warm_and_plan "a plan has work" first combined10f || { step "a plan still has work: no run"; exit 4; }
elif [ $code -ne 0 ]; then
  step "staging or plan failed (exit $code): no run"; exit 1
fi
step "library before: $(library_state)"

UA="$R/cache-place/card-ua"
ua_copy() {
  # ua_copy <from> <to>: a copy checked by digest; a failed one stops the series before any run.
  cp -p "$UA/$1" "$UA/$2" && [ "$(digest "$UA/$1")" = "$(digest "$UA/$2")" ] || { step "card-ua table copy $1 -> $2 failed: stop"; exit 1; }
  step "card-ua table: $1 copied to $2 ($(digest "$UA/$2" | cut -c1-16), $(head -1 "$UA/$2" | tr -d '\r'))"
}
if [ ! -f "$UA/makers-before-run10.txt" ]; then
  ls "$LOGS"/run-started-*.txt > /dev/null 2>&1 && { step "a step ran but makers-before-run10.txt is missing: stop"; exit 1; }
  ua_copy makers.txt makers-before-run10.txt
fi
START_TABLE="$(digest "$UA/makers-before-run10.txt")"

title_run() {
  # title_run <label> <env file> <note>; never twice for one label.
  local label="$1" envf="$2" note="$3"
  [ -f "$LOGS/run-started-$label.txt" ] && { step "$label was started by this chain before ($(cat "$LOGS/run-started-$label.txt")): not again"; return 7; }
  quiet || return 5
  [ "$(digest "$R/victory.exe")" = "$STAGED" ] || { step "the staged victory.exe changed: no $label"; return 1; }
  # (Every step starts from the same card-UA table.)
  if [ "$(digest "$UA/makers.txt")" != "$START_TABLE" ]; then
    ua_copy makers-before-run10.txt makers.txt
  fi
  step "quiet: nothing compiling or running; $label starts (staged $STAGED; card-ua table $(digest "$UA/makers.txt" | cut -c1-16))"
  mkdir -p "$R/frames-$label" "$R/tl-$label"
  echo "$(date -u +%FT%TZ) $COMMIT $STAGED" > "$LOGS/run-started-$label.txt"
  python -I "$WT/tools/bench/combined/run3.py" run "$EXE" "$envf" "$label" "$note" > "$LOGS/bench-$label.txt" 2>&1
  step "$label bench exit $?"
  step "$label written: frames $(du -sm "$R/frames-$label" | cut -f1) MB, timeline $(du -sm "$R/tl-$label" | cut -f1) MB"
  step "$label library after: $(library_state)"
  ua_copy makers.txt "makers-after-$label.txt"
  return 0
}
readings() {
  local label="$1" log; log="$(log_of "$label")"
  (cd "$WT/tools/bench/portline" && go run . -log "$(cygpath -w "$log")") > "$READ/portline-$label.txt" 2>&1
  step "$label port line reader exit $?"
  (cd "$WT/tools/bench/combined/frame6" && go run . -log "$(cygpath -w "$log")") > "$READ/frame-$label.txt" 2>&1
  step "$label frame6 exit $?"
  python -I "$WT/tools/bench/combined/densenoise.py" "$(cygpath -w "$R/frames-$label")" > "$READ/densenoise-$label.txt" 2>&1
  step "$label dense noise exit $?"
  python -I "$WT/tools/bench/combined/fullcolour.py" "$(cygpath -w "$R/frames-$label")" > "$READ/fullcolour-$label.txt" 2>&1
  step "$label full colour exit $?"
}
judge() {
  # judge <label>: 0 go on, 1 the series ends, 3 a pipeline was made (repeat).
  local label="$1" log; log="$(log_of "$label")"
  [ -f "$log" ] || { step "$label: no run.log"; return 1; }
  local outcome; outcome="$(python -I -c "import json,sys;print(json.load(open(sys.argv[1]))['outcome'])" "$(cygpath -w "$(dirname "$log")/result.json")" 2>&1)"
  step "$label bench outcome: $outcome"
  python -I "$WT/tools/bench/combined/judge10.py" "$(cygpath -w "$log")" > "$READ/judge-$label.txt" 2>&1
  local j=$?
  step "$label judge exit $j: $(tail -1 "$READ/judge-$label.txt" | cut -c1-900)"
  python -I "$WT/tools/bench/combined/picture10.py" "$(cygpath -w "$REFF")" "$(cygpath -w "$R/frames-$label")" > "$READ/picture-$label.txt" 2>&1
  local p=$?
  step "$label picture exit $p: $(grep -E '^summary:' "$READ/picture-$label.txt" | cut -c1-300); $(tail -1 "$READ/picture-$label.txt" | cut -c1-900)"
  [ "$outcome" = ok ] || { step "$label: the bench's outcome is '$outcome'"; return 1; }
  case $j in
    0) ;;
    3) return 3 ;;
    *) return 1 ;;
  esac
  [ $p -eq 0 ] || return 1
  return 0
}
end_series() { echo "$(date -u +%FT%TZ) $1" > "$LOGS/series-end.txt"; step "THE SERIES ENDS: $1"; }

step "rest of 10 minutes before the first step"; rest 600
first=1
for s in $STEPS; do
  # (After the series' end no further step of it; 11a below still runs.)
  [ -f "$LOGS/series-end.txt" ] && [ ! -f "$LOGS/verdict-$s.txt" ] && break
  if [ -f "$LOGS/verdict-$s.txt" ]; then
    step "$s judged before: $(cat "$LOGS/verdict-$s.txt")"; first=0; continue
  fi
  [ $first -eq 1 ] || { step "rest of 5 minutes before $s"; rest 300; }
  first=0
  lists="$(grep -E '^VICTORY_HOST_LISTS=' "$WT/tools/bench/combined/$s-env.txt" | cut -d= -f2-)"
  note="combined run 10 step $s: fast/combined10 $COMMIT, set $s-env.txt (run 9's judged set with VICTORY_HOST_LISTS=$lists); cache-place; reference $REF"
  label=$s
  if [ ! -f "$LOGS/run-started-$s.txt" ]; then
    # (A step not run is not a verdict: the series stops here and a restart takes it up.)
    title_run "$s" "$(env_of "$s")" "$note" || { step "$s not run (title_run exit $?): stop, restartable"; ua_copy makers-before-run10.txt makers.txt; exit 5; }
  fi
  if [ -f "$LOGS/run-started-${s}r.txt" ]; then
    label=${s}r; readings "$label"; judge "$label"; v=$?
  else
    readings "$s"; judge "$s"; v=$?
    if [ $v -eq 3 ]; then
      step "$s made pipelines: neither a time nor a picture result; a warm and $s once more (${s}r)"
      warm_and_plan "$s made pipelines" "after-$s" "$s" || { end_series "$s: a plan still has work after the warm"; break; }
      step "rest of 5 minutes"; rest 300
      label=${s}r
      title_run "$label" "$(env_of "$s")" "$note; repeated after a warm ($s made pipelines)" || { step "$label not run: stop, restartable"; ua_copy makers-before-run10.txt makers.txt; exit 5; }
      readings "$label"; judge "$label"; v=$?
      [ $v -eq 3 ] && { end_series "$label made pipelines again (never a third)"; echo "repeat made pipelines" > "$LOGS/verdict-$s.txt"; break; }
    fi
  fi
  if [ $v -ne 0 ]; then
    echo "end ($label)" > "$LOGS/verdict-$s.txt"
    end_series "$label: $(tail -1 "$READ/judge-$label.txt" | cut -c1-600) / $(tail -1 "$READ/picture-$label.txt" | cut -c1-600)"
    break
  fi
  echo "go ($label)" > "$LOGS/verdict-$s.txt"
  step "$s: go on ($label judged)"
done
# 11a, last, whatever step the series ended at (the coordinator's): 10a's set with the per-copy
# rule of moves, its check and the outside reuse check. It ends nothing; its own lines
# (check11.py), the places and fill checks (checks9.py), judge10.py for the record, and the picture
# against 10a's judged run. A pipeline made: a warm and 11a once more (11ar), as for the steps.
s=combined11a
if [ ! -f "$LOGS/verdict-$s.txt" ]; then
  REF10="$(sed -nE 's/^[a-z]+ \((combined10ar?)\).*/\1/p' "$LOGS/verdict-combined10a.txt" 2>/dev/null)"
  [ -n "$REF10" ] || REF10=combined10a
  step "rest of 5 minutes before $s"; rest 300
  note="combined run 10, step 11a: fast/combined10 $COMMIT, set $s-env.txt (10a's set with VICTORY_TABLE_MOVES=1, _CHECK=64, VICTORY_OUTSIDE_REUSE=check); cache-place"
  label=$s
  [ -f "$LOGS/run-started-$s.txt" ] || title_run "$s" "$(env_of "$s")" "$note" || { step "$s not run: stop, restartable"; ua_copy makers-before-run10.txt makers.txt; exit 5; }
  [ -f "$LOGS/run-started-${s}r.txt" ] && label=${s}r
  readings "$label"
  python -I "$WT/tools/bench/combined/judge10.py" "$(cygpath -w "$(log_of "$label")")" > "$READ/judge-$label.txt" 2>&1
  j=$?
  if [ $j -eq 3 ] && [ "$label" = "$s" ]; then
    step "$s made pipelines: a warm and $s once more (${s}r)"
    if warm_and_plan "$s made pipelines" "after-$s" "$s"; then
      step "rest of 5 minutes"; rest 300
      label=${s}r
      title_run "$label" "$(env_of "$s")" "$note; repeated after a warm ($s made pipelines)" || { step "$label not run: stop, restartable"; ua_copy makers-before-run10.txt makers.txt; exit 5; }
      readings "$label"
      python -I "$WT/tools/bench/combined/judge10.py" "$(cygpath -w "$(log_of "$label")")" > "$READ/judge-$label.txt" 2>&1
      j=$?
    else
      step "$s: a plan still has work after the warm: no repeat"
    fi
  fi
  step "$label judge (for the record) exit $j: $(tail -1 "$READ/judge-$label.txt" | cut -c1-600)"
  python -I "$WT/tools/bench/combined/check11.py" "$(cygpath -w "$(log_of "$label")")" > "$READ/check11-$label.txt" 2>&1
  step "$label own lines: $(tr '\n' ' ' < "$READ/check11-$label.txt" | cut -c1-900)"
  python -I "$WT/tools/bench/combined/checks9.py" "$(cygpath -w "$(log_of "$label")")" > "$READ/checks-$label.txt" 2>&1
  step "$label places and fill checks exit $?: $(tr '\n' ' ' < "$READ/checks-$label.txt" | cut -c1-900)"
  python -I "$WT/tools/bench/combined/picture10.py" "$(cygpath -w "$R/frames-$REF10")" "$(cygpath -w "$R/frames-$label")" > "$READ/picture-$label.txt" 2>&1
  step "$label picture against $REF10 exit $?: $(grep -E '^summary:' "$READ/picture-$label.txt" | cut -c1-300); $(tail -1 "$READ/picture-$label.txt" | cut -c1-600)"
  echo "done ($label; judge exit $j)" > "$LOGS/verdict-$s.txt"
fi
# The cache keeps the table the series started from (run 9's turn's).
ua_copy makers-before-run10.txt makers.txt
finish "done: $(for s in $PLANS; do [ -f "$LOGS/verdict-$s.txt" ] && printf '%s %s; ' "$s" "$(cat "$LOGS/verdict-$s.txt")"; done)"
