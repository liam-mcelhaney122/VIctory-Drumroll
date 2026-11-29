#!/usr/bin/env bash
# combined10: stage target/diag's binaries in rootlayout-exe (the staged ones, run 9's, kept as
# renamed copies under their commit's name, each checked by sha256 before anything is overwritten),
# then the plan with each of the six step sets. Run inside run10.sh (every slot held). Writes
# $LOGS/plan-<set>.txt; exit 4 if a plan has work.
#
# What is staged now must be run 9's: its digest the last one run 9's chain staged
# (combined9-chain/staged-digests.txt) and staged-commit.txt the commit run 9 noted when its run
# started (combined9-chain/run-started-combined9.txt). Restartable: a binary this chain staged
# before (its digest in $LOGS/staged-digests.txt) is accepted too.
# Usage: bash stage10.sh <commit>
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined10-chain"
L9="$R/combined9-chain"
mkdir -p "$LOGS"
step() { echo "[stage10] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
# (Read through stdin: for $LOCALAPPDATA paths Git Bash's sha256sum prints a backslash before the digest.)
digest() { sha256sum < "$1" | cut -d' ' -f1; }
COMMIT="$1"
cd "$WT" || exit 1
[ "$(git rev-parse --short=9 HEAD)" = "$COMMIT" ] || { step "HEAD is not $COMMIT: stop"; exit 1; }
busy="$(MSYS_NO_PATHCONV=1 tasklist /FO CSV /NH | grep -iE '^"victory[^"]*\.exe"' | cut -d, -f1 | sort | uniq -c | tr '\n' ' ')"
[ -n "$busy" ] && { step "a title process runs ($busy): no staging"; exit 1; }
OLD="$(tr -d ' \r\n' < "$R/staged-commit.txt")"
have="$(digest "$R/victory.exe")"
[ -n "$have" ] || { step "no digest of the staged victory.exe: stop"; exit 1; }
ours=0
[ -f "$LOGS/staged-digests.txt" ] && grep -qx "$have" "$LOGS/staged-digests.txt" && ours=1
step "staged now: $OLD ($have, staged by this chain before: $ours); to stage: $COMMIT"
if [ $ours -eq 0 ]; then
  EXPECT="$(tail -1 "$L9/staged-digests.txt" 2>/dev/null | tr -d ' \r\n')"
  EXPECT_COMMIT="$(cut -d' ' -f2 "$L9/run-started-combined9.txt" 2>/dev/null | tr -d ' \r\n')"
  [ -n "$EXPECT" ] && [ -n "$EXPECT_COMMIT" ] || { step "run 9's staged digest or commit not found in $L9: stop"; exit 1; }
  [ "$have" = "$EXPECT" ] || { step "the staged victory.exe is $have, not run 9's $EXPECT nor one this chain staged: stop"; exit 1; }
  [ "$OLD" = "$EXPECT_COMMIT" ] || { step "staged-commit.txt says $OLD, run 9 started with $EXPECT_COMMIT: stop"; exit 1; }
  # Run 9's binaries: kept under their commit's name before anything is overwritten.
  for pair in "victory.exe:victory-$OLD.exe" "victory.pdb:victory-$OLD.pdb" "victory-warm.exe:victory-warm-$OLD.exe" "victory-play.exe:victory-play-$OLD.exe"; do
    src="${pair%%:*}"; dst="${pair#*:}"
    [ -f "$R/$src" ] || { step "no $src staged: stop"; exit 1; }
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
  [ "$(digest "$R/victory-$OLD.exe")" = "$EXPECT" ] || { step "the kept victory-$OLD.exe is not run 9's: stop"; exit 1; }
fi
for f in victory.exe victory.pdb victory-warm.exe victory-play.exe; do
  [ -f "$WT/target/diag/$f" ] || { step "no target/diag/$f: stop"; exit 1; }
  cp "$WT/target/diag/$f" "$R/$f" || { step "staging $f failed: stop"; exit 1; }
  [ "$(digest "$R/$f")" = "$(digest "$WT/target/diag/$f")" ] || { step "staged $f differs from the build: stop"; exit 1; }
done
digest "$R/victory.exe" >> "$LOGS/staged-digests.txt"
echo "$COMMIT" > "$R/staged-commit.txt"
step "staged $COMMIT: victory.exe sha256 $(digest "$R/victory.exe")"
grep -qa 'driver background threads: ' "$R/victory.exe" && step "the staged binary holds the driver line's text (diagnostics)" || { step "no driver line text in the staged binary (not a diagnostics build?): stop"; exit 1; }
EXE="$(cygpath -w "$R")\\victory.exe"
work=0
for set in combined10a combined10b combined10c combined10d combined10e combined10f combined11a combined12a combined10t combined10u combined10t2 combined10u2; do
  ENVF="$(cygpath -w "$WT/tools/bench/combined/$set-env.txt")"
  python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENVF" > "$LOGS/plan-$set.txt" 2>&1
  step "plan $set exit $?: $(grep -E 'to make|to put in' "$LOGS/plan-$set.txt" | tr '\n' ' ')"
  if grep -qE '; 0 to make, ' "$LOGS/plan-$set.txt" && grep -qE '^0 to put in the pipeline library' "$LOGS/plan-$set.txt"; then
    step "plan $set: nothing to make, nothing to put in the library"
  else
    step "plan $set: work to do (see plan-$set.txt)"; work=1
  fi
done
[ $work -eq 0 ] || exit 4
