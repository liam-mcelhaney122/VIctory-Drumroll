#!/usr/bin/env bash
# combined7's warm and repeat on the coordinator's word, in one whole-queue entry:
#   python -I tools/bench/cargo_slot.py --all -- bash tools/bench/combined/run7b.sh
# 1. The build check (cargo directly: every slot is held); run 7's staged binaries kept as
#    victory-7babb6c70.* (checked by sha256), this worktree's diag build (f3d5a261f or later:
#    VICTORY_SAVE_AT_CLOSE) staged for the warm.
# 2. The warm (combined7w): run 7's set plus VICTORY_SAVE_AT_CLOSE=1, own output folders, the whole
#    film; no rest, no probe (its only reading is the library). Before and after: the library's,
#    the early list's and the book's sizes; after: the save line, the mesh pipeline's line, the plan.
#    The repeat goes on only if the save is logged as done and the mesh pipeline
#    (mesh dd7a65a2d5c70fe4, pixel 737a5586bc79fabb) was met in the warm.
# 3. Run 7's binary staged again from its kept copies (sha256 cf37b7cb...), the plan with the
#    repeat's set (a plan-driven warm only if it has work), a rest of 15 minutes, the read probe
#    from band PROBE_FIRST (15), then the repeat (combined7b: run 7's set, own output folders).
# Restartable: a second try never starts a second warm or a second repeat (markers in $LOGS).
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined7b-chain"
P="$R/cache-place/pipelines"
mkdir -p "$LOGS"
step() { echo "[run7b] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
digest() { sha256sum < "$1" | cut -d' ' -f1; }
RUN7="cf37b7cb316a95d59751a4310d62664aca055602ec2b750de07e773d4e76464b"
KEEP=7babb6c70
cd "$WT" || exit 1
COMMIT="$(git rev-parse --short=9 HEAD)"
step "the word's chain at $COMMIT"
[ -f "$LOGS/run-started.txt" ] && { step "the repeat was started by this chain before ($(cat "$LOGS/run-started.txt")): no second run"; exit 7; }
[ -n "$(git status --porcelain --untracked-files=no)" ] && { step "tracked files changed: stop"; exit 1; }
for f in combined7w-env.txt combined7b-env.txt; do
  git ls-files --error-unmatch "tools/bench/combined/$f" > /dev/null 2>&1 || { step "$f is not committed: stop"; exit 1; }
done
TESTED="$(tr -d ' \r\n' < "$R/combined7w-chain/tested-commit.txt" 2>/dev/null)"
if [ -z "$TESTED" ] || ! git diff --quiet "$TESTED" HEAD -- crates apps Cargo.toml Cargo.lock; then
  step "the sources are not those combined7w-chain tested ('$TESTED'): stop"; exit 1
fi
export CARGO_BUILD_JOBS=6
cargo build --profile diag -p victory --features diagnostics --bins > "$LOGS/build-word.txt" 2>&1
code=$?
step "build exit $code: $(grep -cE '^\s+Compiling ' "$LOGS/build-word.txt") crates compiled"
[ $code -ne 0 ] && { step "build failed: no run"; exit 3; }
busy="$(MSYS_NO_PATHCONV=1 tasklist /FO CSV /NH | grep -iE '^"victory[^"]*\.exe"' | cut -d, -f1 | sort | uniq -c | tr '\n' ' ')"
[ -n "$busy" ] && { step "a title process runs ($busy): stop"; exit 1; }
EXE="$(cygpath -w "$R")\\victory.exe"
plan_ok() { grep -qE '; 0 to make, ' "$1" && grep -qE '^0 to put in the pipeline library' "$1"; }
library_state() {
  for f in host-pipelines.bin early-pipelines.txt known-pipelines.bin known-shaders.bin slow-pipelines.txt; do
    printf '%s %s bytes, %s lines, mtime %s; ' "$f" "$(stat -c %s "$P/$f" 2>/dev/null)" "$(wc -l < "$P/$f" 2>/dev/null)" "$(stat -c %y "$P/$f" 2>/dev/null | cut -c1-19)"
  done
}

# --- 1 and 2: the warm -------------------------------------------------------------------------
if [ -f "$LOGS/warm-started.txt" ]; then
  step "the warm was started by this chain before ($(cat "$LOGS/warm-started.txt")): not again"
else
  have="$(digest "$R/victory.exe")"
  if [ "$have" = "$RUN7" ]; then
    for pair in "victory.exe:victory-$KEEP.exe" "victory.pdb:victory-$KEEP.pdb" "victory-warm.exe:victory-warm-$KEEP.exe" "victory-play.exe:victory-play-$KEEP.exe"; do
      src="${pair%%:*}"; dst="${pair#*:}"
      want="$(digest "$R/$src")"
      [ -n "$want" ] || { step "no digest of $src: stop"; exit 1; }
      if [ -f "$R/$dst" ]; then
        [ "$(digest "$R/$dst")" = "$want" ] || { step "$dst exists and differs from $src: stop"; exit 1; }
      else
        cp -p "$R/$src" "$R/$dst" || { step "keep-copy $dst failed: stop"; exit 1; }
        [ "$(digest "$R/$dst")" = "$want" ] || { step "keep-copy $dst differs: stop"; exit 1; }
      fi
      step "kept $src as $dst ($want)"
    done
  elif ! { [ -f "$LOGS/staged-digests.txt" ] && grep -qx "$have" "$LOGS/staged-digests.txt"; }; then
    step "the staged victory.exe is $have: neither run 7's nor one this chain staged: stop"; exit 1
  fi
  [ "$(digest "$R/victory-$KEEP.exe")" = "$RUN7" ] || { step "no kept copy of run 7's binary: stop"; exit 1; }
  for f in victory.exe victory.pdb victory-warm.exe victory-play.exe; do
    cp "$WT/target/diag/$f" "$R/$f" || { step "staging $f failed: stop"; exit 1; }
    [ "$(digest "$R/$f")" = "$(digest "$WT/target/diag/$f")" ] || { step "staged $f differs from the build: stop"; exit 1; }
  done
  digest "$R/victory.exe" >> "$LOGS/staged-digests.txt"
  echo "$COMMIT" > "$R/staged-commit.txt"
  step "staged $COMMIT for the warm: victory.exe sha256 $(digest "$R/victory.exe")"
  grep -qa 'VICTORY_SAVE_AT_CLOSE' "$R/victory.exe" || { step "the staged binary does not know VICTORY_SAVE_AT_CLOSE: stop"; exit 1; }
  WENV="$(cygpath -w "$WT/tools/bench/combined/combined7w-env.txt")"
  python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$WENV" > "$LOGS/plan-warm-before.txt" 2>&1
  step "plan before the warm: $(grep -E 'to make|to put in' "$LOGS/plan-warm-before.txt" | tr '\n' ' ')"
  plan_ok "$LOGS/plan-warm-before.txt" || { step "the plan has work before the warm (not expected): stop"; exit 4; }
  step "library before the warm: $(library_state)"
  deadline=$(( $(date +%s) + 2700 ))
  while :; do
    busy="$(MSYS_NO_PATHCONV=1 tasklist /FO CSV /NH | grep -iE '^"(cargo|rustc|link|victory[^"]*)\.exe"' | cut -d, -f1 | sort | uniq -c | tr '\n' ' ')"
    [ -z "$busy" ] && break
    [ "$(date +%s)" -ge $deadline ] && { step "no quiet machine in 45 minutes (busy: $busy): no warm"; exit 5; }
    sleep 15
  done
  mkdir -p "$R/frames-combined7w" "$R/tl-combined7w"
  echo "$(date -u +%FT%TZ) $COMMIT" > "$LOGS/warm-started.txt"
  NOTE="combined7's warm: fast/combined $COMMIT (run 7's tree + VICTORY_SAVE_AT_CLOSE); run 7's set + VICTORY_SAVE_AT_CLOSE=1, own output folders; cache-place; its only reading is the library"
  python -I "$WT/tools/bench/combined/run3.py" run "$EXE" "$WENV" combined7w "$NOTE" > "$LOGS/bench-warm.txt" 2>&1
  step "warm bench exit $?"
fi
WLOG="$(ls -d "$LOCALAPPDATA/DexNom Runtime/bench/"*-combined7w 2>/dev/null | tail -1)/run.log"
[ -f "$WLOG" ] || { step "no warm run log: stop"; exit 1; }
step "library after the warm: $(library_state)"
saved="$(sed 's/\x1b\[[0-9;]*m//g' "$WLOG" | grep -E 'saved \(VICTORY_SAVE_AT_CLOSE\)' | tail -1)"
step "the warm's save: ${saved:-none}"
mesh="$(sed 's/\x1b\[[0-9;]*m//g' "$WLOG" | grep -cE 'host mesh pipeline shaders=\[mesh dd7a65a2d5c70fe4, pixel 737a5586bc79fabb\]')"
step "the warm's lines of the mesh pipeline (mesh dd7a65a2d5c70fe4, pixel 737a5586bc79fabb): $mesh"
step "the warm's library counts: $(sed 's/\x1b\[[0-9;]*m//g' "$WLOG" | grep -E 'host pipeline library counts' | tail -1 | grep -oE 'made=[0-9]+ loaded=[0-9]+ dropped_being_made=[0-9]+ started_early=[0-9]+ last_save_bytes=[0-9]+')"
echo "$saved" | grep -q 'saved=true' || { step "the warm's save is not logged as done: no repeat"; exit 8; }
[ "$mesh" -gt 0 ] || { step "the mesh pipeline was not met in the warm, so it is not booked: no repeat"; exit 9; }

# --- 3: the repeat -----------------------------------------------------------------------------
busy="$(MSYS_NO_PATHCONV=1 tasklist /FO CSV /NH | grep -iE '^"victory[^"]*\.exe"' | cut -d, -f1 | sort | uniq -c | tr '\n' ' ')"
[ -n "$busy" ] && { step "a title process runs ($busy): stop"; exit 1; }
for pair in "victory-$KEEP.exe:victory.exe" "victory-$KEEP.pdb:victory.pdb" "victory-warm-$KEEP.exe:victory-warm.exe" "victory-play-$KEEP.exe:victory-play.exe"; do
  src="${pair%%:*}"; dst="${pair#*:}"
  cp "$R/$src" "$R/$dst" || { step "staging $src failed: stop"; exit 1; }
  [ "$(digest "$R/$dst")" = "$(digest "$R/$src")" ] || { step "staged $dst differs from $src: stop"; exit 1; }
done
[ "$(digest "$R/victory.exe")" = "$RUN7" ] || { step "the staged victory.exe is not run 7's: stop"; exit 1; }
echo "$KEEP" > "$R/staged-commit.txt"
step "run 7's binary staged again ($RUN7)"
BENV="$(cygpath -w "$WT/tools/bench/combined/combined7b-env.txt")"
python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$BENV" > "$LOGS/plan.txt" 2>&1
step "plan with the repeat's set: $(grep -E 'to make|to put in' "$LOGS/plan.txt" | tr '\n' ' ')"
if ! plan_ok "$LOGS/plan.txt"; then
  step "the plan has work: a warm with VICTORY_WARM_TIMING=1"
  python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$BENV" warm > "$LOGS/warm-plan-driven.txt" 2>&1
  step "plan-driven warm exit $?"
  python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$BENV" > "$LOGS/plan-after-warm.txt" 2>&1
  step "plan again: $(grep -E 'to make|to put in' "$LOGS/plan-after-warm.txt" | tr '\n' ' ')"
  plan_ok "$LOGS/plan-after-warm.txt" || { step "the plan still has work: no run"; exit 4; }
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
[ "$(digest "$R/victory.exe")" = "$RUN7" ] || { step "the staged victory.exe changed during the wait: no run"; exit 1; }
step "quiet: nothing compiling or running; the repeat starts"
mkdir -p "$R/frames-combined7b" "$R/tl-combined7b"
echo "$(date -u +%FT%TZ) $COMMIT" > "$LOGS/run-started.txt"
NOTE="combined run 7, repeated (combined7b): run 7's binary cf37b7cb (fast/combined 7babb6c70) and set unchanged but for its output folders; after the warm combined7w (VICTORY_SAVE_AT_CLOSE) booked the mesh pipeline met in run 7's film; cache-place; after a 15 min rest and read probes (combined7b-chain/probe-*.tsv)"
python -I "$WT/tools/bench/combined/run3.py" run "$EXE" "$BENV" combined7b "$NOTE" > "$LOGS/bench.txt" 2>&1
step "bench exit $?"
step "written: frames $(du -sm "$R/frames-combined7b" | cut -f1) MB, timeline $(du -sm "$R/tl-combined7b" | cut -f1) MB"
