#!/usr/bin/env bash
# The combined3 chain, part 2 (holding every slot of the machine queue). Since fast/submitpath
# 494658d4d was merged after part 1 had built: the suites and the build again here (cargo
# directly: every slot is held), then stage the binary in rootlayout-exe with the old one kept
# (checked by sha256), the plan (a timed warm only if the plan has work), a quiet machine at
# least ten minutes after the build, the run.
# Usage: bash run3.sh <ignored> <ignored>
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined3-chain"
step() { echo "[run3] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
digest() { sha256sum < "$1" | cut -d' ' -f1; }
cd "$WT" || exit 1
COMMIT="$(git rev-parse --short=9 HEAD)"
step "part 2 begins at $COMMIT: suites and build again"
export CARGO_BUILD_JOBS=6
KNOWN="writers::tests::the_first_write_to_each_page_is_noted_with_its_callers list::tests::pooled_lists_are_reopened_handed_out_and_freed_when_idle timeline::report::tests::real_waits"
fatal=0
for crate in victory-gpu victory-loader victory-hle; do
  cargo test --profile diag -p "$crate" --features diagnostics > "$LOGS/test2-$crate.txt" 2>&1
  code=$?
  step "test $crate exit $code: $(grep -E '^test result:' "$LOGS/test2-$crate.txt" | tr '\n' ' ')"
  if [ $code -ne 0 ]; then
    failed="$(grep -E '^test .* \.\.\. FAILED$' "$LOGS/test2-$crate.txt" | sed -E 's/^test (.*) \.\.\. FAILED$/\1/')"
    [ -z "$failed" ] && { step "test $crate failed without a failing test named: stop"; fatal=1; continue; }
    for name in $failed; do
      known=0
      for k in $KNOWN; do case "$name" in "$k"*) known=1;; esac; done
      if [ $known -eq 1 ]; then
        cargo test --profile diag -p "$crate" --features diagnostics -- --exact "$name" > "$LOGS/alone2-${name//:/_}.txt" 2>&1
        step "known failure $name; alone exit $?: $(grep -E '^test result: ok. [1-9]|^test result: FAILED' "$LOGS/alone2-${name//:/_}.txt" | tr '\n' ' ')"
      else
        step "unexpected failure: $name"; fatal=1
      fi
    done
  fi
done
[ $fatal -ne 0 ] && { step "unexpected test failures: no build, no run"; exit 2; }
cargo build --profile diag -p victory --features diagnostics --bins > "$LOGS/build2.txt" 2>&1
code=$?
BUILT="$(date +%s)"
step "build $COMMIT exit $code"
[ $code -ne 0 ] && { step "build failed: no run"; exit 3; }
WR="$(cygpath -w "$R")"
OLD="$(tr -d ' \r\n' < "$R/staged-commit.txt")"
step "staged now: $OLD; to stage: $COMMIT"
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
NOTE="combined run 3: fast/combined $COMMIT (d0484f74c + fast/heaplocks c29404355 + fast/listexec 48a3ebc09 + fast/submitpath 494658d4d + fast/warmer b089d70c0); combined2's recorded set without the fault books and the dense capture, full size at 27 seconds, VICTORY_INDIRECT_COSTS=1, VICTORY_CAPTURE_ASIDE=1, VICTORY_AB=8,VICTORY_HEAP_NOTES,VICTORY_INDIRECT_REPEAT (four combinations), timeline 196+204+212+220 x 8 frames, read census of 0x948a00000+0x4fd00000 at world 236 s for 20 frames; cache-place"
python -I "$WT/tools/bench/combined/run3.py" run "$EXE" "$ENVF" combined3 "$NOTE" > "$LOGS/bench.txt" 2>&1
step "bench exit $?"
step "written: frames $(du -sm "$R/frames-combined3" | cut -f1) MB, timeline $(du -sm "$R/tl-combined3" | cut -f1) MB"
