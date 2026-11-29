#!/usr/bin/env bash
# combined8: stage target/diag's binaries in rootlayout-exe (the staged ones kept as renamed
# copies, each checked by sha256 before anything is overwritten), then the plan with the run's set.
# Run inside run8.sh (every slot held). Writes $R/combined8-chain/plan.txt; exit 4 if the plan
# has work.
#
# Restartable: the staged victory.exe must be run 7c's (the brief's sha256) or one this chain
# staged itself before (each staging appends its digest to $LOGS/staged-digests.txt), so a second
# try after an interruption finds its own first staging and goes on.
# Usage: bash stage8.sh <commit>
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined8-chain"
step() { echo "[stage8] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
digest() { sha256sum < "$1" | cut -d' ' -f1; }
EXPECT="cf5b3b2c3729206c43594bc3b3dcb8c8b0f5a0f80c0ba69a3f79a62297cf0cd3"  # run 7c's (36113bba8)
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
if [ "$have" != "$EXPECT" ] && [ $ours -eq 0 ]; then
  step "the staged victory.exe is $have: neither run 7c's $EXPECT nor one this chain staged: stop"; exit 1
fi
if [ $ours -eq 0 ]; then
  # Run 7c's binaries: kept under their commit's name before anything is overwritten.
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
digest "$R/victory.exe" >> "$LOGS/staged-digests.txt"
echo "$COMMIT" > "$R/staged-commit.txt"
step "staged $COMMIT: victory.exe sha256 $(digest "$R/victory.exe")"
# (A diagnostics build: the driver line's text is in it.)
grep -qa 'driver background threads: ' "$R/victory.exe" && step "the staged binary holds the driver line's text (diagnostics)" || step "WARNING: no driver line text in the staged binary (not a diagnostics build?)"
EXE="$(cygpath -w "$R")\\victory.exe"
ENVF="$(cygpath -w "$WT/tools/bench/combined/combined8-env.txt")"
python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENVF" > "$LOGS/plan.txt" 2>&1
step "plan exit $?: $(grep -E 'to make|to put in' "$LOGS/plan.txt" | tr '\n' ' ')"
if grep -qE '; 0 to make, ' "$LOGS/plan.txt" && grep -qE '^0 to put in the pipeline library' "$LOGS/plan.txt"; then
  step "plan: nothing to make, nothing to put in the library"
else
  step "plan: work to do (see plan.txt)"; exit 4
fi
