#!/usr/bin/env bash
# combined run 10's machine turn on the coordinator's word, in one whole-queue entry:
#   python -I tools/bench/cargo_slot.py --all -- bash tools/bench/combined/run10.sh
# (started by turn10.sh, detached, so that no task of the agent's can stop it half-way).
# 1. No run if the crates' sources differ from those chain10 tested ($LOGS/tested-commit.txt); the
#    build check (cargo directly: every slot is held); the staging with checked keep-copies of run
#    9's binaries and the plans of every set (stage10.sh, restartable); a warm only if a plan has
#    work. The reference (run 9's judged run: combined9r if it ran, else combined9) must exist.
# 2. The card-UA table every run starts from: cache-place\card-ua\makers.txt as run 9's turn left
#    it, kept as makers-before-run10.txt, put back before every run if it differs; each run's kept
#    as makers-after-<label>.txt; at the end the starting table goes back.
# 3. A rest of 10 minutes, then the host-list series 10a to 10f, 5 minutes' rest between steps.
#    After each: its readings into $R/combined10-readings; judge10.py and picture10.py against the
#    reference. The series ENDS at the first step judged "end" or not whole ($LOGS/series-end.txt).
# 4. 11a, whatever step the series ended at: judge10.py for the record, check11.py, checks9.py, the
#    picture against 10a's judged run. Its checks are "all 0" when the device was kept, checks9.py
#    and check11.py both exit 0.
# 5. 12a (10a's set with VICTORY_CARD_UA_HEAP=1, VICTORY_OWN_HEAP_MOST=65536): readings and the
#    picture against 10a's judged run; it ends nothing.
# 6. The time forms, each after 10 minutes' rest: 10t (run 9's time set, host lists as 10a, three
#    timeline windows), 10u (10t's with VICTORY_TABLE_MOVES=1), then 10t2 and 10u2 the same again
#    (the time is not reproducible run to run); the u forms only if 11a's checks were all 0.
# Every run: if its library line counts a pipeline made or dropped being made since the start (run
# 9's rule), a warm with its set, the plans, 5 minutes' rest and the run once more as <label>r with
# a set of its own (repeat_env.py: frames-<label>r, tl-<label>r); that one is read. Never a third.
# Each run's library files are logged before and after it (size, lines, time) and around each warm.
# Restartable: a second try repeats 1; it never starts a run noted as started in $LOGS, never goes
# on past the series' end, and does nothing once $LOGS/series-done.txt is written.
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
B="$LOCALAPPDATA/DexNom Runtime/bench"
LOGS="$R/combined10-chain"
L9="$R/combined9-chain"
READ="$R/combined10-readings"
C="$WT/tools/bench/combined"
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
STEPS="combined10a combined10b combined10c combined10d combined10e combined10f"
TIMES="combined10t combined10u combined10t2 combined10u2"
PLANS="$STEPS combined11a combined12a $TIMES"
cd "$WT" || exit 1
COMMIT="$(git rev-parse --short=9 HEAD)"
step "the word's turn at $COMMIT"
[ -f "$LOGS/series-done.txt" ] && { step "the turn was done before: $(cat "$LOGS/series-done.txt"); nothing to do"; exit 0; }
[ -f "$LOGS/series-end.txt" ] && step "the host-list series ended before: $(cat "$LOGS/series-end.txt"); 11a, 10t and 10u are left"
[ -n "$(git status --porcelain --untracked-files=no)" ] && { step "tracked files changed: stop"; exit 1; }
for s in $PLANS; do
  git ls-files --error-unmatch "tools/bench/combined/$s-env.txt" > /dev/null 2>&1 || { step "$s-env.txt is not committed: stop"; exit 1; }
done
for f in judge10.py picture10.py stage10.sh check11.py checks9.py repeat_env.py otherbusy.py cardnoise.py madeinfilm.py drvstretch.py dropped.py tlgroups.py; do
  git ls-files --error-unmatch "tools/bench/combined/$f" > /dev/null 2>&1 || { step "$f is not committed: stop"; exit 1; }
done
export CARGO_BUILD_JOBS=6
TESTED="$(tr -d ' \r\n' < "$LOGS/tested-commit.txt" 2>/dev/null)"
if [ -n "$TESTED" ] && git diff --quiet "$TESTED" HEAD -- crates apps Cargo.toml Cargo.lock; then
  step "crates, apps and Cargo files unchanged since $TESTED (its suites stand)"
else
  step "sources changed since '$TESTED': no run (run chain10.sh first)"; exit 1
fi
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
bash "$C/stage10.sh" "$COMMIT"
code=$?
EXE="$(cygpath -w "$R")\\victory.exe"
STAGED="$(digest "$R/victory.exe")"
# (A repeat's set is its own file in $LOGS, with its own folders.)
env_path() { if [ -f "$LOGS/$1-env.txt" ]; then echo "$LOGS/$1-env.txt"; else echo "$C/$1-env.txt"; fi; }
env_of() { cygpath -w "$(env_path "$1")"; }
warm_and_plan() {
  # warm_and_plan <why> <tag> <set>: a warm with that set, then the plans of every set.
  step "$1: a warm with VICTORY_WARM_TIMING=1 and $3's set; library before: $(library_state)"
  python -I "$C/run3.py" plan "$EXE" "$(env_of "$3")" warm > "$LOGS/warm-$2.txt" 2>&1
  step "warm exit $?; library after: $(library_state)"
  local ok=0 s
  for s in $PLANS; do
    python -I "$C/run3.py" plan "$EXE" "$(env_of "$s")" > "$LOGS/plan-$s-$2.txt" 2>&1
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
step "library before the turn: $(library_state)"

UA="$R/cache-place/card-ua"
ua_copy() {
  # ua_copy <from> <to>: a copy checked by digest; a failed one stops the turn.
  cp -p "$UA/$1" "$UA/$2" && [ "$(digest "$UA/$1")" = "$(digest "$UA/$2")" ] || { step "card-ua table copy $1 -> $2 failed: stop"; exit 1; }
  step "card-ua table: $1 copied to $2 ($(digest "$UA/$2" | cut -c1-16), $(head -1 "$UA/$2" | tr -d '\r'))"
}
if [ ! -f "$UA/makers-before-run10.txt" ]; then
  ls "$LOGS"/run-started-*.txt > /dev/null 2>&1 && { step "a run started but makers-before-run10.txt is missing: stop"; exit 1; }
  ua_copy makers.txt makers-before-run10.txt
fi
START_TABLE="$(digest "$UA/makers-before-run10.txt")"
stop_here() { step "$1: stop, restartable"; ua_copy makers-before-run10.txt makers.txt; exit 5; }

title_run() {
  # title_run <label> <note>; never twice for one label.
  local label="$1" note="$2" envf
  envf="$(env_path "$label")"
  [ -f "$LOGS/run-started-$label.txt" ] && { step "$label was started by this chain before ($(cat "$LOGS/run-started-$label.txt")): not again"; return 7; }
  [ -f "$envf" ] || { step "no set for $label"; return 1; }
  grep -qE "^VICTORY_CAPTURE=.*\\\\frames-$label\$" "$envf" || { step "$label's set does not capture into frames-$label: no run"; return 1; }
  quiet || return 5
  [ "$(digest "$R/victory.exe")" = "$STAGED" ] || { step "the staged victory.exe changed: no $label"; return 1; }
  if [ "$(digest "$UA/makers.txt")" != "$START_TABLE" ]; then
    ua_copy makers-before-run10.txt makers.txt
  fi
  step "quiet: nothing compiling or running; $label starts (staged $STAGED; card-ua table $(digest "$UA/makers.txt" | cut -c1-16)); library before: $(library_state)"
  mkdir -p "$R/frames-$label" "$R/tl-$label"
  echo "$(date -u +%FT%TZ) $COMMIT $STAGED" > "$LOGS/run-started-$label.txt"
  python -I "$C/run3.py" run "$EXE" "$(cygpath -w "$envf")" "$label" "$note" > "$LOGS/bench-$label.txt" 2>&1
  step "$label bench exit $?"
  step "$label written: frames $(du -sm "$R/frames-$label" | cut -f1) MB, timeline $(du -sm "$R/tl-$label" | cut -f1) MB"
  step "$label library after: $(library_state)"
  ua_copy makers.txt "makers-after-$label.txt"
  return 0
}
made_in() {
  # Pipelines made or dropped being made since the start (the last library line); "unknown" if none.
  local line m d
  line="$(sed 's/\x1b\[[0-9;]*m//g' "$(log_of "$1")" | grep -oE 'host pipeline library counts since the start .*' | tail -1)"
  m="$(echo "$line" | sed -nE 's/.* made=([0-9]+).*/\1/p')"; d="$(echo "$line" | sed -nE 's/.*dropped_being_made=([0-9]+).*/\1/p')"
  [ -z "$m" ] && { echo unknown; return; }
  echo $(( m + d ))
}
readings() {
  local label="$1" log clean; log="$(log_of "$label")"
  (cd "$WT/tools/bench/portline" && go run . -log "$(cygpath -w "$log")") > "$READ/portline-$label.txt" 2>&1
  step "$label port line reader exit $?"
  (cd "$C/frame6" && go run . -log "$(cygpath -w "$log")") > "$READ/frame-$label.txt" 2>&1
  step "$label frame6 (frame time and the driver's background by interval) exit $?"
  clean="$READ/clean-$label.tmp"
  sed 's/\x1b\[[0-9;]*m//g' "$log" > "$clean"
  python -I "$C/otherbusy.py" "$(cygpath -w "$clean")" 21 113 113 155 178 1000 > "$READ/otherbusy-$label.txt" 2>&1
  step "$label load outside the process exit $?"
  python -I "$C/madeinfilm.py" "$(cygpath -w "$clean")" > "$READ/madeinfilm-$label.txt" 2>&1
  step "$label pipelines being made in the film exit $?"
  # (run 9's readers, so the figures compare: dropped draws up to the close request; the driver's
  # background by stretch from the port line reader's intervals; the timeline's thread groups.)
  local close; close="$(grep -m1 'port conditions: the window was asked to close' "$clean" | cut -c1-23)"
  python -I "$C/dropped.py" "$(cygpath -w "$clean")" "${close:-9999}" > "$READ/dropped-$label.txt" 2>&1
  step "$label dropped draws exit $?: $(cut -c1-300 "$READ/dropped-$label.txt")"
  rm -f "$clean"
  python -I "$C/drvstretch.py" "$label=$(cygpath -w "$READ/portline-$label.txt")" > "$READ/drvstretch-$label.txt" 2>&1
  step "$label driver by stretch exit $?"
  local tl
  for tl in "$R/tl-$label"/timeline*.txt; do
    [ -f "$tl" ] || continue
    python -I "$C/tlgroups.py" "$label=$(cygpath -w "$tl")" > "$READ/tlgroups-$label-$(basename "$tl" .txt).txt" 2>&1
    step "$label timeline groups $(basename "$tl") exit $?"
  done
  python -I "$C/densenoise.py" "$(cygpath -w "$R/frames-$label")" > "$READ/densenoise-$label.txt" 2>&1
  step "$label dense noise exit $?"
  python -I "$C/cardnoise.py" "$(cygpath -w "$R/frames-$label")" > "$READ/cardnoise-$label.txt" 2>&1
  step "$label dense region colour exit $?"
  python -I "$C/fullcolour.py" "$(cygpath -w "$R/frames-$label")" > "$READ/fullcolour-$label.txt" 2>&1
  step "$label full colour exit $?"
  python -I "$C/judge10.py" "$(cygpath -w "$log")" > "$READ/judge-$label.txt" 2>&1
  echo $? > "$READ/judge-$label.exit"
  step "$label judge exit $(cat "$READ/judge-$label.exit"): $(tail -1 "$READ/judge-$label.txt" | cut -c1-900)"
}
run_step() {
  # run_step <label> <note>: the run, its readings, and a repeat if it made pipelines. Sets LABEL to
  # the run that counts. Returns 0, or 2 if the repeat made pipelines again or no warm could clear
  # the plans (the step has no result).
  local s="$1" note="$2" made
  LABEL=$s
  if [ ! -f "$LOGS/run-started-$s.txt" ]; then
    title_run "$s" "$note" || stop_here "$s not run (title_run exit $?)"
  fi
  if [ ! -f "$LOGS/run-started-${s}r.txt" ]; then
    [ -f "$READ/judge-$s.exit" ] || readings "$s"
    made="$(made_in "$s")"
    step "$s: pipelines made or dropped being made since the start: $made"
    [ "$made" = 0 ] && return 0
    step "$s made pipelines ($made): neither a time nor a picture result; a warm and $s once more (${s}r)"
    warm_and_plan "$s made pipelines" "after-$s" "$s" || { step "$s: a plan still has work after the warm: no repeat"; return 2; }
    python -I "$C/repeat_env.py" "$(env_path "$s")" "$LOGS/${s}r-env.txt" "$s" "${s}r" > /dev/null 2>&1 || { step "${s}r's set not written: no repeat"; return 2; }
    step "rest of 5 minutes"; rest 300
    title_run "${s}r" "$note; repeated after a warm ($s made $made pipelines)" || stop_here "${s}r not run"
  fi
  LABEL=${s}r
  [ -f "$READ/judge-${s}r.exit" ] || readings "${s}r"
  made="$(made_in "${s}r")"
  step "${s}r: pipelines made or dropped being made since the start: $made"
  [ "$made" = 0 ] && return 0
  return 2
}
picture() {
  # picture <reference frames label> <label>: picture10.py's exit.
  python -I "$C/picture10.py" "$(cygpath -w "$R/frames-$1")" "$(cygpath -w "$R/frames-$2")" > "$READ/picture-$2.txt" 2>&1
  local p=$?
  step "$2 picture against $1 exit $p: $(grep -E '^summary:' "$READ/picture-$2.txt" | cut -c1-300); $(tail -1 "$READ/picture-$2.txt" | cut -c1-900)"
  return $p
}
end_series() { echo "$(date -u +%FT%TZ) $1" > "$LOGS/series-end.txt"; step "THE SERIES ENDS: $1"; }

step "rest of 10 minutes before the first run"; rest 600
first=1
for s in $STEPS; do
  [ -f "$LOGS/series-end.txt" ] && break
  if [ -f "$LOGS/verdict-$s.txt" ]; then
    step "$s judged before: $(cat "$LOGS/verdict-$s.txt")"; first=0; continue
  fi
  [ $first -eq 1 ] || [ -f "$LOGS/run-started-$s.txt" ] || { step "rest of 5 minutes before $s"; rest 300; }
  first=0
  lists="$(grep -E '^VICTORY_HOST_LISTS=' "$C/$s-env.txt" | cut -d= -f2-)"
  run_step "$s" "combined run 10 step $s: fast/combined10 $COMMIT, set $s-env.txt (run 9's judged set with VICTORY_HOST_LISTS=$lists); cache-place; reference $REF"
  rs=$?
  label=$LABEL
  outcome="$(python -I -c "import json,sys;print(json.load(open(sys.argv[1]))['outcome'])" "$(cygpath -w "$(dirname "$(log_of "$label")")/result.json")" 2>&1)"
  j="$(cat "$READ/judge-$label.exit" 2>/dev/null)"
  picture "$REF" "$label"; p=$?
  why=""
  [ $rs -ne 0 ] && why="no result: pipelines made in the repeat too or the plans not cleared"
  [ "$outcome" = ok ] || why="${why:+$why; }the bench's outcome is '$outcome'"
  case "$j" in
    0|3) ;;
    *) why="${why:+$why; }judge: $(tail -1 "$READ/judge-$label.txt" | cut -c1-600)" ;;
  esac
  [ $p -eq 0 ] || why="${why:+$why; }$(tail -1 "$READ/picture-$label.txt" | cut -c1-600)"
  if [ -n "$why" ]; then
    echo "end ($label)" > "$LOGS/verdict-$s.txt"
    end_series "$label: $why"
    break
  fi
  echo "go ($label)" > "$LOGS/verdict-$s.txt"
  step "$s: go on ($label judged)"
done

# 11a, whatever step the series ended at.
s=combined11a
if [ ! -f "$LOGS/verdict-$s.txt" ]; then
  REF10="$(sed -nE 's/^[a-z]+ \((combined10ar?)\).*/\1/p' "$LOGS/verdict-combined10a.txt" 2>/dev/null)"
  [ -n "$REF10" ] || REF10=combined10a
  [ -f "$LOGS/run-started-$s.txt" ] || { step "rest of 5 minutes before $s"; rest 300; }
  run_step "$s" "combined run 10, step 11a: fast/combined10 $COMMIT, set $s-env.txt (10a's set with VICTORY_TABLE_MOVES=1, _CHECK=64, VICTORY_OUTSIDE_REUSE=check); cache-place"
  rs=$?
  label=$LABEL
  python -I "$C/check11.py" "$(cygpath -w "$(log_of "$label")")" > "$READ/check11-$label.txt" 2>&1
  c11=$?
  step "$label own lines exit $c11: $(tr '\n' ' ' < "$READ/check11-$label.txt" | cut -c1-900)"
  python -I "$C/checks9.py" "$(cygpath -w "$(log_of "$label")")" > "$READ/checks-$label.txt" 2>&1
  c9=$?
  step "$label places and fill checks exit $c9: $(tr '\n' ' ' < "$READ/checks-$label.txt" | cut -c1-900)"
  picture "$REF10" "$label"
  kept=1; grep -q '^device: kept' "$READ/judge-$label.txt" || kept=0
  if [ $rs -eq 0 ] && [ $kept -eq 1 ] && [ $c11 -eq 0 ] && [ $c9 -eq 0 ]; then
    echo "checks all 0 ($label)" > "$LOGS/verdict-$s.txt"
  else
    echo "checks not all 0 ($label: result $rs, device kept $kept, check11 exit $c11, checks9 exit $c9)" > "$LOGS/verdict-$s.txt"
  fi
  step "$s: $(cat "$LOGS/verdict-$s.txt")"
fi

# 12a, after 11a and before the time forms: 10a's set with the heap form deciding
# (VICTORY_CARD_UA_HEAP=1) and VICTORY_OWN_HEAP_MOST=65536. It ends nothing; read from its readings
# and the picture against 10a's judged run.
s=combined12a
if [ ! -f "$LOGS/verdict-$s.txt" ]; then
  REF10="$(sed -nE 's/^[a-z]+ \((combined10ar?)\).*/\1/p' "$LOGS/verdict-combined10a.txt" 2>/dev/null)"
  [ -n "$REF10" ] || REF10=combined10a
  [ -f "$LOGS/run-started-$s.txt" ] || { step "rest of 5 minutes before $s"; rest 300; }
  run_step "$s" "combined run 10, step 12a: fast/combined10 $COMMIT, set $s-env.txt (10a's set with VICTORY_CARD_UA_HEAP=1, VICTORY_OWN_HEAP_MOST=65536); cache-place"
  rs=$?
  picture "$REF10" "$LABEL"; p=$?
  kept=1; grep -q '^device: kept' "$READ/judge-$LABEL.txt" || kept=0
  echo "done ($LABEL; result $rs, device kept $kept, picture exit $p)" > "$LOGS/verdict-$s.txt"
  step "$s: $(cat "$LOGS/verdict-$s.txt")"
fi

# The time forms, each twice: 10t, 10u, 10t2, 10u2; the u forms only if 11a's checks were all 0.
for s in $TIMES; do
  [ -f "$LOGS/verdict-$s.txt" ] && { step "$s done before: $(cat "$LOGS/verdict-$s.txt")"; continue; }
  if [ "${s#combined10u}" != "$s" ] && ! grep -q '^checks all 0' "$LOGS/verdict-combined11a.txt"; then
    echo "left out: 11a's $(cat "$LOGS/verdict-combined11a.txt")" > "$LOGS/verdict-$s.txt"
    step "$s left out: 11a's checks were not all 0 ($(cat "$LOGS/verdict-combined11a.txt"))"
    continue
  fi
  [ -f "$LOGS/run-started-$s.txt" ] || { step "rest of 10 minutes before $s"; rest 600; }
  what="run 9's time set (combined9t-env.txt) with the host lists as in 10a, timeline windows at 70, 135 and 185 s"
  [ "${s#combined10u}" != "$s" ] && what="$what and VICTORY_TABLE_MOVES=1"
  run_step "$s" "combined run 10, time form $s: fast/combined10 $COMMIT, set $s-env.txt ($what); cache-place"
  rs=$?
  picture "$REF" "$LABEL"
  echo "done ($LABEL; result $rs)" > "$LOGS/verdict-$s.txt"
  step "$s: $(cat "$LOGS/verdict-$s.txt")"
done
# The cache keeps the table the turn started from (run 9's turn's).
ua_copy makers-before-run10.txt makers.txt
done_line="done: $(for s in $PLANS; do [ -f "$LOGS/verdict-$s.txt" ] && printf '%s %s; ' "$s" "$(cat "$LOGS/verdict-$s.txt")"; done)"
step "$done_line"
echo "$(date -u +%FT%TZ) $done_line" > "$LOGS/series-done.txt"
