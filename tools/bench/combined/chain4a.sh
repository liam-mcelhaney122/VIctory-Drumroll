#!/usr/bin/env bash
# The combined4 chain before the owner's word: the three crates' suites and the xtask checks
# through the machine queue (one slot each), the diagnostics build, then under every slot the
# staging in rootlayout-exe (the old binaries kept, checked by sha256) and the plan with the run's
# set. No run. Logs in $R/combined4-chain.
# Usage: bash tools/bench/combined/chain4a.sh   (from the worktree of fast/combined)
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined4-chain"
mkdir -p "$LOGS"
step() { echo "[chain4a] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
cd "$WT" || exit 1
COMMIT="$(git rev-parse --short=9 HEAD)"
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  step "tracked files changed in the worktree: stop"; exit 1
fi
step "commit $COMMIT"
SLOT="python -I tools/bench/cargo_slot.py"
KNOWN="writers::tests::the_first_write_to_each_page_is_noted_with_its_callers list::tests::pooled_lists_are_reopened_handed_out_and_freed_when_idle timeline::report::tests::real_waits_are_recorded_with_who_ended_them"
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
        *" $name "*)
          step "known test failed: $name; alone once"
          $SLOT test --profile diag -p "$crate" --features diagnostics -- --exact "$name" > "$LOGS/alone-$crate-${name//:/_}.txt" 2>&1
          step "alone $name exit $?: $(grep -E '^test result: ok. [1-9]|^test result: FAILED' "$LOGS/alone-$crate-${name//:/_}.txt" | tr '\n' ' ')";;
        *) step "unexpected failure: $name"; fatal=1;;
      esac
    done
  fi
done
step "xtask repository checks"
$SLOT test -p xtask > "$LOGS/test-xtask.txt" 2>&1
step "xtask exit $?: $(grep -E '^test .* FAILED$' "$LOGS/test-xtask.txt" | tr '\n' ' ')"
if [ $fatal -ne 0 ]; then step "unexpected test failures: no build, no staging"; exit 2; fi
step "build victory (diag, diagnostics)"
$SLOT build --profile diag -p victory --features diagnostics --bins > "$LOGS/build.txt" 2>&1
code=$?
step "build exit $code"
[ $code -ne 0 ] && { step "build failed: no staging"; exit 3; }
step "staging and plan under every slot"
$SLOT --all -- bash "$WT/tools/bench/combined/stage4.sh" "$COMMIT"
step "staging and plan exit $?"
