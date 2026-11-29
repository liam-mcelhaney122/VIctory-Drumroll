#!/usr/bin/env bash
# The suites of fast/drawbind as the combined chain runs them (profile diag, diagnostics), the
# known flaky tests alone once, then the build of victory. Each cargo step through the machine
# queue. Logs into $1.
set -u
LOGS="$1"
mkdir -p "$LOGS"
cd "$(dirname "$0")/../../.."
SLOT="python -I tools/bench/cargo_slot.py"
KNOWN="writers::tests::the_first_write_to_each_page_is_noted_with_its_callers list::tests::pooled_lists_are_reopened_handed_out_and_freed_when_idle timeline::report::tests::real_waits_are_recorded_with_who_ended_them"
step() { echo "[suites] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/suites.txt"; }
step "commit $(git rev-parse --short HEAD)"
for crate in victory-gpu victory-loader victory-hle; do
  $SLOT test --profile diag -p "$crate" --features diagnostics > "$LOGS/test-$crate.txt" 2>&1
  code=$?
  step "test $crate exit $code: $(grep -E '^test result:' "$LOGS/test-$crate.txt" | tr '\n' ' ')"
  for name in $(grep -E '^test .* \.\.\. FAILED$' "$LOGS/test-$crate.txt" | sed -E 's/^test (.*) \.\.\. FAILED$/\1/'); do
    case " $KNOWN " in
      *" $name "*) kind=known;;
      *) kind=UNEXPECTED;;
    esac
    $SLOT test --profile diag -p "$crate" --features diagnostics -- --exact "$name" > "$LOGS/alone-${name//:/_}.txt" 2>&1
    step "$kind failure $name; alone: exit $? $(grep -E '^test result:' "$LOGS/alone-${name//:/_}.txt" | tr '\n' ' ')"
  done
done
$SLOT test -p xtask > "$LOGS/test-xtask.txt" 2>&1
step "xtask exit $?: $(grep -E '^test result:' "$LOGS/test-xtask.txt" | tr '\n' ' ')"
$SLOT build --profile diag -p victory --features diagnostics --bins > "$LOGS/build.txt" 2>&1
step "build exit $?"
