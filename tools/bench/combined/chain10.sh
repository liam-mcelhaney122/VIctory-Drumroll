#!/usr/bin/env bash
# The combined10 chain (chain9.sh with its own log folder and the brief's known list) before the runs (chain8a.sh with its own log folder; a known failure that
# fails alone too is marked KNOWN-FAILS-ALONE in the log, so a report cannot pass it unnamed): the three crates' suites (victory-gpu with and without
# diagnostics), the xtask checks and the port line reader's go test through the machine queue (one
# slot each; go test as a whole-queue entry, since the queue runs only cargo otherwise), a failure
# run alone once, then the diagnostics build. No staging, no run (that is run10.sh, one whole-queue
# entry). Restartable: it starts again from the first suite. Writes the tested commit on success.
# Logs in $R/combined10-chain.
# Usage: bash tools/bench/combined/chain10.sh   (from the worktree of fast/combined10)
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/${CHAIN_DIR:-combined10-chain}"
mkdir -p "$LOGS"
step() { echo "[chain10] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
cd "$WT" || exit 1
COMMIT="$(git rev-parse --short=9 HEAD)"
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  step "tracked files changed in the worktree: stop"; exit 1
fi
step "commit $COMMIT"
SLOT="python -I $WT/tools/bench/cargo_slot.py"
# (The run 10 brief's list: the writers test that fails alone too, and five timing-dependent tests
# that pass alone. chain9's other five names are not on it: a failure of one is unexpected here.)
KNOWN="writers::tests::the_first_write_to_each_page_is_noted_with_its_callers list::tests::pooled_lists_are_reopened_handed_out_and_freed_when_idle timeline::report::tests::real_waits_are_recorded_with_who_ended_them watch::tests::a_block_just_written_rests watch::tests::a_refresh_leaves_open_what_the_kernel_is_writing texture::ahead::tests::a_placed_texture_is_filled_ahead_of_the_lists"
fatal=0
for which in victory-gpu:diagnostics victory-gpu:plain victory-loader:diagnostics victory-hle:diagnostics; do
  crate="${which%%:*}"; form="${which##*:}"
  FEAT=""; [ "$form" = diagnostics ] && FEAT="--features diagnostics"
  out="$LOGS/test-$crate-$form.txt"
  step "test $crate (diag, $form)"
  $SLOT test --profile diag -p "$crate" $FEAT > "$out" 2>&1
  code=$?
  step "test $crate $form exit $code: $(grep -E '^test result:' "$out" | tr '\n' ' ')"
  if [ $code -ne 0 ]; then
    failed="$(grep -E '^test .* \.\.\. FAILED$' "$out" | sed -E 's/^test (.*) \.\.\. FAILED$/\1/')"
    [ -z "$failed" ] && { step "test $crate $form failed without a failing test named (build?): stop"; fatal=1; continue; }
    for name in $failed; do
      case " $KNOWN " in
        *" $name "*) kind=known;;
        *) kind=unexpected;;
      esac
      alone="$LOGS/alone-$crate-$form-${name//:/_}.txt"
      step "$kind failure: $name; alone once"
      $SLOT test --profile diag -p "$crate" $FEAT -- --exact "$name" > "$alone" 2>&1
      acode=$?
      step "alone $name exit $acode: $(grep -E '^test result:' "$alone" | tr '\n' ' ')"
      # (An unexpected failure that fails alone too stops the chain before the build; one that
      # passes alone is recorded and the chain goes on, as for the known ones.)
      if [ "$kind" = unexpected ] && [ $acode -ne 0 ]; then fatal=1; fi
      if [ "$kind" = unexpected ] && [ $acode -eq 0 ]; then step "UNEXPECTED-PASSED-ALONE: $name (not in the known list; name it in the report)"; fi
      if [ "$kind" = known ] && [ $acode -ne 0 ]; then step "KNOWN-FAILS-ALONE: $name (passed by the known list; name it in the report)"; fi
    done
  fi
done
step "xtask repository checks"
$SLOT test -p xtask > "$LOGS/test-xtask.txt" 2>&1
step "xtask exit $?: $(grep -E '^test .* FAILED$' "$LOGS/test-xtask.txt" | tr '\n' ' ')"
# (Two failures are known: repository_passes_policy, documented_switches_are_read. Any other is named.)
other="$(grep -E '^test .* FAILED$' "$LOGS/test-xtask.txt" | grep -vE '^test (policy::tests::repository_passes_policy|switches::documented_switches_are_read) ' | tr '\n' ' ')"
[ -n "$other" ] && step "XTASK-UNEXPECTED: $other"
step "the queue script's tests"
python -I -m unittest discover -s "$WT/tools/bench" -p "test_cargo_slot.py" > "$LOGS/test-cargo-slot.txt" 2>&1
step "queue tests exit $?: $(grep -E '^(Ran|OK|FAILED)' "$LOGS/test-cargo-slot.txt" | tr '\n' ' ')"
step "go test of the port line's reader"
(cd "$WT/tools/bench/portline" && $SLOT --all -- go test ./...) > "$LOGS/test-portline-go.txt" 2>&1
gcode=$?
step "go test exit $gcode: $(grep -E '^(ok|FAIL|---)' "$LOGS/test-portline-go.txt" | tr '\n' ' ')"
[ $gcode -ne 0 ] && fatal=1
if [ $fatal -ne 0 ]; then step "unexpected test failures: no build"; exit 2; fi
step "build victory (diag, diagnostics)"
$SLOT build --profile diag -p victory --features diagnostics --bins > "$LOGS/build.txt" 2>&1
code=$?
step "build exit $code"
[ $code -ne 0 ] && { step "build failed"; exit 3; }
echo "$COMMIT" > "$LOGS/tested-commit.txt"
step "tested and built: $COMMIT"
