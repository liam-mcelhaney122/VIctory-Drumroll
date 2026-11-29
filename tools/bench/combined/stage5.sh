#!/usr/bin/env bash
# combined5: stage target/diag's binaries in rootlayout-exe (the staged ones kept as renamed
# copies, each checked by sha256 before anything is overwritten; the staged victory.exe must be the
# one the brief names), then the plan with the run's set. Run inside run5.sh (every slot held).
# Writes $R/combined5-chain/plan.txt; exit 4 if the plan has work.
# Usage: bash stage5.sh <commit>
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined5-chain"
step() { echo "[stage5] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
digest() { sha256sum < "$1" | cut -d' ' -f1; }
# (the staged binary the brief names; a later try names the one this chain staged before)
EXPECT="${STAGED_EXPECT:-e2ff691090b428071868ca63be5a105fdb05ead6629e88580ec77a4693194f45}"
COMMIT="$1"
cd "$WT" || exit 1
[ "$(git rev-parse --short=9 HEAD)" = "$COMMIT" ] || { step "HEAD is not $COMMIT: stop"; exit 1; }
busy="$(MSYS_NO_PATHCONV=1 tasklist /FO CSV /NH | grep -iE '^"victory[^"]*\.exe"' | cut -d, -f1 | sort | uniq -c | tr '\n' ' ')"
[ -n "$busy" ] && { step "a title process runs ($busy): no staging"; exit 1; }
OLD="$(tr -d ' \r\n' < "$R/staged-commit.txt")"
step "staged now: $OLD; to stage: $COMMIT"
if [ "$OLD" != "$COMMIT" ]; then
  have="$(digest "$R/victory.exe")"
  [ "$have" = "$EXPECT" ] || { step "the staged victory.exe is $have, not $EXPECT: stop"; exit 1; }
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
fi
for f in victory.exe victory.pdb victory-warm.exe victory-play.exe; do
  [ -f "$WT/target/diag/$f" ] || { step "no target/diag/$f: stop"; exit 1; }
  cp "$WT/target/diag/$f" "$R/$f" || { step "staging $f failed: stop"; exit 1; }
  [ "$(digest "$R/$f")" = "$(digest "$WT/target/diag/$f")" ] || { step "staged $f differs from the build: stop"; exit 1; }
done
echo "$COMMIT" > "$R/staged-commit.txt"
step "staged $COMMIT: victory.exe sha256 $(digest "$R/victory.exe")"
EXE="$(cygpath -w "$R")\\victory.exe"
ENVF="$(cygpath -w "$WT/tools/bench/combined/combined5-env.txt")"
python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENVF" > "$LOGS/plan.txt" 2>&1
step "plan exit $?: $(grep -E 'to make|to put in' "$LOGS/plan.txt" | tr '\n' ' ')"
if grep -qE '; 0 to make, ' "$LOGS/plan.txt" && grep -qE '^0 to put in the pipeline library' "$LOGS/plan.txt"; then
  step "plan: nothing to make, nothing to put in the library"
else
  step "plan: work to do (see plan.txt)"; exit 4
fi
