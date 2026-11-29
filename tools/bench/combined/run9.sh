#!/usr/bin/env bash
# combined run 9 and its time form 9t on the coordinator's word, in one whole-queue entry:
#   python -I tools/bench/cargo_slot.py --all -- bash tools/bench/combined/run9.sh
# 1. The suites again only if the crates' sources differ from those chain9 tested
#    ($LOGS/tested-commit.txt); the build check (cargo directly: every slot is held); the staging
#    with checked keep-copies of run 8's binaries and the plans of both sets (stage9.sh,
#    restartable); a warm with VICTORY_WARM_TIMING=1 only if a plan has work; the probe tool built.
# 2. A rest of 15 minutes, nothing written but this log; one read probe for the record (no
#    retries: no probe has passed since run 6, and a probe warms its own band).
# 3. Run 9 (combined9-env.txt, every check and census), once nothing compiles or runs.
# 4. If run 9's log counts a pipeline made or dropped being made: a warm, the plan, and run 9
#    once more (combined9r; said in this log). Never a third.
# 5. A rest of 10 minutes, the plan of 9t's set, run 9t (combined9t-env.txt, censuses and checks
#    off), once nothing compiles or runs.
# 6. The readings of both runs (port line reader, dense noise, full captures' colour) into
#    $R/combined9-readings, after the last run.
# Restartable: a second try repeats 1 and 2; it never starts a run noted as started in $LOGS.
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
B="$LOCALAPPDATA/DexNom Runtime/bench"
LOGS="$R/combined9-chain"
READ="$R/combined9-readings"
mkdir -p "$LOGS" "$READ"
step() { echo "[run9] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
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
clean() { sed 's/\x1b\[[0-9;]*m//g' "$1"; }
cd "$WT" || exit 1
COMMIT="$(git rev-parse --short=9 HEAD)"
step "the word's chain at $COMMIT"
[ -n "$(git status --porcelain --untracked-files=no)" ] && { step "tracked files changed: stop"; exit 1; }
for set in combined9 combined9t combined9tn; do
  git ls-files --error-unmatch "tools/bench/combined/$set-env.txt" > /dev/null 2>&1 || { step "$set-env.txt is not committed: stop"; exit 1; }
done
export CARGO_BUILD_JOBS=6
TESTED="$(tr -d ' \r\n' < "$LOGS/tested-commit.txt" 2>/dev/null)"
if [ -n "$TESTED" ] && git diff --quiet "$TESTED" HEAD -- crates apps Cargo.toml Cargo.lock; then
  step "crates, apps and Cargo files unchanged since $TESTED (its suites stand)"
else
  step "sources changed since '$TESTED': no run (run chain9.sh first)"; exit 1
fi
cargo build --profile diag -p victory --features diagnostics --bins > "$LOGS/build-word.txt" 2>&1
code=$?
step "build exit $code: $(grep -cE '^\s+Compiling ' "$LOGS/build-word.txt") crates compiled"
[ $code -ne 0 ] && { step "build failed: no run"; exit 3; }
bash "$WT/tools/bench/combined/stage9.sh" "$COMMIT"
code=$?
EXE="$(cygpath -w "$R")\\victory.exe"
ENV9="$(cygpath -w "$WT/tools/bench/combined/combined9-env.txt")"
# (The time form's set is chosen after the judged run.)
STAGED="$(digest "$R/victory.exe")"
warm_and_plan() {
  # (The warm with the judged set: its switches are a superset of the time form's but for the
  # checks; the time form's plan is read after it.)
  local lib="$P/host-pipelines.bin"
  step "$1: a warm with VICTORY_WARM_TIMING=1; library before $(stat -c %s "$lib" 2>/dev/null) bytes"
  python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENV9" warm > "$LOGS/warm-$2.txt" 2>&1
  step "warm exit $?; library after $(stat -c %s "$lib" 2>/dev/null) bytes"
  local ok=0 set
  for set in combined9 combined9t combined9tn; do
    python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$(cygpath -w "$WT/tools/bench/combined/$set-env.txt")" > "$LOGS/plan-$set-$2.txt" 2>&1
    step "plan $set again: $(grep -E 'to make|to put in' "$LOGS/plan-$set-$2.txt" | tr '\n' ' ')"
    plan_ok "$LOGS/plan-$set-$2.txt" || ok=1
  done
  return $ok
}
if [ $code -eq 4 ]; then
  warm_and_plan "a plan has work" first || { step "a plan still has work: no run"; exit 4; }
elif [ $code -ne 0 ]; then
  step "staging or plan failed (exit $code): no run"; exit 1
fi
(cd "$WT/tools/streamlag" && go build -o "$LOGS/writetail.exe" ./writetail) > "$LOGS/probe-build.txt" 2>&1 || { step "probe tool not built: no run"; exit 6; }
step "library before: $(library_state)"
step "rest of 15 minutes begins"
rest 900
step "rest over"
G='C:\Users\Liam\Downloads\GTA6.Xbox.v1.0.2.1'
SIZES="$(cygpath -w "$WT/re_notes/mergedreads-data/stretch-sizes-st-base-150-175.tsv")"
# (8c read bands 5 to 9; band 10 next. One probe, for the record only.)
band=${PROBE_BAND:-10}
"$LOGS/writetail.exe" -refonly -sizes "$SIZES" -game "$G" -ref 30 -bands 16 -band $band \
  -procs "$(cygpath -w "$LOGS/probe-1-processes.txt")" > "$LOGS/probe-1.tsv" 2> "$LOGS/probe-1.err"
step "probe (band $band, record only) exit $?: $(grep -E '^# (ref|probe|failed)' "$LOGS/probe-1.tsv" | tr '\n' ' ')"

title_run() {
  # title_run <label> <env file> <note>; never twice for one label.
  local label="$1" envf="$2" note="$3"
  [ -f "$LOGS/run-started-$label.txt" ] && { step "$label was started by this chain before ($(cat "$LOGS/run-started-$label.txt")): not again"; return 7; }
  quiet || return 5
  [ "$(digest "$R/victory.exe")" = "$STAGED" ] || { step "the staged victory.exe changed: no $label"; return 1; }
  step "quiet: nothing compiling or running; $label starts (staged $STAGED)"
  mkdir -p "$R/frames-$label" "$R/tl-$label"
  echo "$(date -u +%FT%TZ) $COMMIT $STAGED" > "$LOGS/run-started-$label.txt"
  python -I "$WT/tools/bench/combined/run3.py" run "$EXE" "$envf" "$label" "$note" > "$LOGS/bench-$label.txt" 2>&1
  step "$label bench exit $?"
  step "$label written: frames $(du -sm "$R/frames-$label" | cut -f1) MB, timeline $(du -sm "$R/tl-$label" | cut -f1) MB"
  step "$label library after: $(library_state)"
  local log; log="$(log_of "$label")"
  step "$label the save at the close: $(clean "$log" | grep -E 'VICTORY_SAVE_AT_CLOSE\)' | tail -1 | cut -c1-300)"
  step "$label library counts: $(clean "$log" | grep -oE 'host pipeline library counts since the start .*' | tail -1)"
  return 0
}
made_in() {
  # Pipelines made or dropped being made over the run (the last library line); 0 if none.
  local line; line="$(clean "$(log_of "$1")" | grep -oE 'host pipeline library counts since the start .*' | tail -1)"
  local m d; m="$(echo "$line" | sed -nE 's/.* made=([0-9]+).*/\1/p')"; d="$(echo "$line" | sed -nE 's/.*dropped_being_made=([0-9]+).*/\1/p')"
  [ -z "$m" ] && { echo unknown; return; }
  echo $(( m + d ))
}
# The card-UA census table (cache-place\card-ua\makers.txt): VICTORY_CARD_UA=1 decides from the table
# it reads at its first lookup, and run 9's census rewrites the file every ten seconds, now with the
# title's copies booked as reads (fast/landread 7900451b4). So 9t is given the table run 9 began
# with (both runs place the same ways), and after 9t the cache keeps run 9's table (CARD_UA_TABLE=run9,
# the default; CARD_UA_TABLE=new gives 9t run 9's table instead). Copies stay inside the cache folder.
UA="$R/cache-place/card-ua"
ua_copy() {
  # ua_copy <from> <to>: a copy checked by digest; a failed one stops the turn before any run.
  cp -p "$UA/$1" "$UA/$2" && [ "$(digest "$UA/$1")" = "$(digest "$UA/$2")" ] || { step "card-ua table copy $1 -> $2 failed: stop"; exit 1; }
  step "card-ua table: $1 copied to $2 ($(digest "$UA/$2" | cut -c1-16), $(head -1 "$UA/$2" | tr -d '\r'))"
}
if [ ! -f "$LOGS/run-started-combined9.txt" ]; then
  ua_copy makers.txt makers-before-run9.txt
fi
NOTE9="combined run 9: fast/combined9 $COMMIT, set combined9-env.txt (every check and census); cache-place; after a 15 min rest and one read probe (combined9-chain/probe-1.tsv)"
title_run combined9 "$ENV9" "$NOTE9" || { step "run 9 not run: stop"; exit 5; }
judged=combined9
made="$(made_in combined9)"
step "run 9: pipelines made or dropped being made over the run: $made"
if [ "$made" != 0 ]; then
  step "run 9 is neither a time nor a picture result: a warm and run 9 once more (combined9r)"
  warm_and_plan "run 9 made pipelines" after9 || { step "a plan still has work after the warm: no repeat, no 9t"; exit 4; }
  # (The repeat begins with run 9's starting table too.)
  if [ ! -f "$LOGS/run-started-combined9r.txt" ]; then
    ua_copy makers.txt makers-after-run9.txt
    ua_copy makers-before-run9.txt makers.txt
  fi
  step "rest of 10 minutes"; rest 600
  title_run combined9r "$ENV9" "combined run 9 repeated after a warm (run 9 made $made pipelines): fast/combined9 $COMMIT, set combined9-env.txt; cache-place" || { step "the repeat not run: stop"; exit 5; }
  judged=combined9r
  step "the repeat: pipelines made or dropped being made: $(made_in combined9r)"
fi
if [ ! -f "$LOGS/run-started-combined9t.txt" ] && [ ! -f "$LOGS/run-started-combined9tn.txt" ]; then
  ua_copy makers.txt makers-after-judged.txt
  if [ "${CARD_UA_TABLE:-run9}" = run9 ]; then
    ua_copy makers-before-run9.txt makers.txt
  else
    step "card-ua table: 9t reads run 9's table (CARD_UA_TABLE=${CARD_UA_TABLE})"
  fi
fi
# The time form's set by the coordinator's rule: if the judged run's places or fill check, or its
# cases line, is not 0, 9t runs without the places made at creation (combined9tn), so that the
# time form has a picture that can be trusted. Either label counts as 9t started.
python -I "$WT/tools/bench/combined/checks9.py" "$(log_of "$judged")" > "$READ/checks-$judged.txt" 2>&1
ccode=$?
step "$judged checks: exit $ccode: $(tr '\n' ' ' < "$READ/checks-$judged.txt" | cut -c1-900)"
if [ -f "$LOGS/run-started-combined9tn.txt" ] || { [ ! -f "$LOGS/run-started-combined9t.txt" ] && [ $ccode -ne 0 ]; }; then
  time=combined9tn
  step "the time form runs without VICTORY_VIEW_PLACES_AT_CREATE (combined9tn-env.txt): $judged's checks are not 0 or not read (exit $ccode)"
else
  time=combined9t
  step "the time form keeps VICTORY_VIEW_PLACES_AT_CREATE=1 (combined9t-env.txt): $judged's checks are 0"
fi
ENVT="$(cygpath -w "$WT/tools/bench/combined/$time-env.txt")"
step "rest of 10 minutes before $time"; rest 600
python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENVT" > "$LOGS/plan-$time-before.txt" 2>&1
step "plan $time: $(grep -E 'to make|to put in' "$LOGS/plan-$time-before.txt" | tr '\n' ' ')"
plan_ok "$LOGS/plan-$time-before.txt" || { step "$time's plan has work: no time form"; exit 4; }
title_run "$time" "$ENVT" "combined run 9t (time form of run 9; $time): fast/combined9 $COMMIT, set $time-env.txt (every census and check off); cache-place; 10 min after $judged" || { step "$time not run"; exit 5; }
step "$time: pipelines made or dropped being made over the run: $(made_in "$time")"
# (The time form's census is off, so it wrote no table; the cache keeps what the judged run booked.)
ua_copy makers-after-judged.txt makers.txt

# The readings, after the last run.
for label in "$judged" "$time"; do
  log="$(log_of "$label")"
  (cd "$WT/tools/bench/portline" && go run . -log "$(cygpath -w "$log")") > "$READ/portline-$label.txt" 2>&1
  step "$label port line reader exit $?"
  python -I "$WT/tools/bench/combined/densenoise.py" "$(cygpath -w "$R/frames-$label")" > "$READ/densenoise-$label.txt" 2>&1
  step "$label dense noise exit $?"
  python -I "$WT/tools/bench/combined/fullcolour.py" "$(cygpath -w "$R/frames-$label")" > "$READ/fullcolour-$label.txt" 2>&1
  step "$label full colour exit $?"
done
step "done: $judged and $time"
