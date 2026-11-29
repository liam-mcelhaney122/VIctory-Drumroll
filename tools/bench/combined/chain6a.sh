#!/usr/bin/env bash
# The combined6 chain before the run: the three crates' suites and the xtask checks through the
# machine queue (one slot each), a known flaky failure run alone once, then the diagnostics build.
# No staging, no run (that is run6.sh, one whole-queue entry). Writes the tested commit on success.
# Logs in $R/combined6-chain.
# Usage: bash tools/bench/combined/chain6a.sh   (from the worktree of fast/combined)
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined6-chain"
mkdir -p "$LOGS"
step() { echo "[chain6a] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
cd "$WT" || exit 1
COMMIT="$(git rev-parse --short=9 HEAD)"
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  step "tracked files changed in the worktree: stop"; exit 1
fi
step "commit $COMMIT"
SLOT="python -I tools/bench/cargo_slot.py"
KNOWN="writers::tests::the_first_write_to_each_page_is_noted_with_its_callers list::tests::pooled_lists_are_reopened_handed_out_and_freed_when_idle timeline::report::tests::real_waits_are_recorded_with_who_ended_them watch::tests::kernel_reads_into_guarded_blocks_after_opening watch::tests::what_is_put_in_beside_the_guards_is_told_at_every_view"
fatal=0
for crate in victory-gpu victory-loader victory-hle; do
  step "test $crate (diag, diagnostics)"
  $SLOT test --profile diag -p "$crate" --features diagnostics > "$LOGS/test-$crate.txt" 2>&1
  code=$?
  step "test $crate exit $code: $(grep -E '^test result:' "$LOGS/test-$crate.txt" | tr '\n' ' ')"
  if [ $code -ne 0 ]; then
    failed="$(grep -E '^test .* \.\.\. FAILED$' "$LOGS/test-$crate.txt" | sed -E 's/^test (.*) \.\.\. FAILED$/\1/')"
    [ -z "$failed" ] && { step "test $crate failed without a failing test named (build?): stop"; fatal=1; continue; }
    for name in $failed; do
      case " $KNOWN " in
        *" $name "*) kind=known;;
        *) kind=unexpected;;
      esac
      step "$kind failure: $name; alone once"
      $SLOT test --profile diag -p "$crate" --features diagnostics -- --exact "$name" > "$LOGS/alone-$crate-${name//:/_}.txt" 2>&1
      acode=$?
      step "alone $name exit $acode: $(grep -E '^test result:' "$LOGS/alone-$crate-${name//:/_}.txt" | tr '\n' ' ')"
      # (An unexpected failure that fails alone too stops the chain before the build; one that
      # passes alone is recorded and the chain goes on, as for the known ones.)
      if [ "$kind" = unexpected ] && [ $acode -ne 0 ]; then fatal=1; fi
    done
  fi
done
step "xtask repository checks"
$SLOT test -p xtask > "$LOGS/test-xtask.txt" 2>&1
step "xtask exit $?: $(grep -E '^test .* FAILED$' "$LOGS/test-xtask.txt" | tr '\n' ' ')"
if [ $fatal -ne 0 ]; then step "unexpected test failures: no build"; exit 2; fi
step "build victory (diag, diagnostics)"
$SLOT build --profile diag -p victory --features diagnostics --bins > "$LOGS/build.txt" 2>&1
code=$?
step "build exit $code"
[ $code -ne 0 ] && { step "build failed"; exit 3; }
echo "$COMMIT" > "$LOGS/tested-commit.txt"
step "tested and built: $COMMIT"
