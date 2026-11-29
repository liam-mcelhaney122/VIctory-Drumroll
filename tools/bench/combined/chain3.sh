#!/usr/bin/env bash
# The combined3 chain, part 1: the suites and the build through the machine queue, then part 2
# (run3.sh: stage, plan, quiet drive, the run) holding every slot. Logs in $R/combined3-chain.
# Usage: bash tools/bench/combined/chain3.sh   (from the worktree of fast/combined)
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined3-chain"
mkdir -p "$LOGS"
step() { echo "[chain] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
cd "$WT" || exit 1
COMMIT="$(git rev-parse --short=9 HEAD)"
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  step "tracked files changed in the worktree: stop"; exit 1
fi
step "commit $COMMIT"
SLOT="python -I tools/bench/cargo_slot.py"
KNOWN="writers::tests::the_first_write_to_each_page_is_noted_with_its_callers list::tests::pooled_lists_are_reopened_handed_out_and_freed_when_idle"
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
          step "alone $name exit $?: $(grep -E '^test result:' "$LOGS/alone-$crate-${name//:/_}.txt" | tr '\n' ' ')";;
        *) step "unexpected failure: $name"; fatal=1;;
      esac
    done
  fi
done
step "xtask repository checks"
$SLOT test -p xtask > "$LOGS/test-xtask.txt" 2>&1
step "xtask exit $?: $(grep -E '^test .* FAILED$' "$LOGS/test-xtask.txt" | tr '\n' ' ')"
if [ $fatal -ne 0 ]; then step "unexpected test failures: no build, no run"; exit 2; fi
step "build victory (diag, diagnostics)"
$SLOT build --profile diag -p victory --features diagnostics --bins > "$LOGS/build.txt" 2>&1
code=$?
BUILT="$(date +%s)"
step "build exit $code"
[ $code -ne 0 ] && { step "build failed: no run"; exit 3; }
step "part 2 under every slot"
$SLOT --all -- bash "$WT/tools/bench/combined/run3.sh" "$COMMIT" "$BUILT"
step "part 2 exit $?"
