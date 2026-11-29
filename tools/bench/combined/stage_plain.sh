#!/usr/bin/env bash
# combined-plain1: stage target/diag's PLAIN binaries (built without the diagnostics feature) in
# rootlayout-exe, the staged diagnostics ones kept as renamed copies, each checked by sha256 before
# anything is overwritten; then the plan with the plain set. Run inside run_plain.sh (every slot held).
# Exit 4 if the plan has work (no warm: the brief says stop), 5 if the build is not a plain one.
# Usage: bash stage_plain.sh <commit>
set -u
WT="$(cd "$(dirname "$0")/../../.." && pwd)"
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined-plain1-chain"
step() { echo "[stage_plain] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
digest() { sha256sum < "$1" | cut -d' ' -f1; }
EXPECT=beeb71a0952e9571ecb239855ab4e762e8a3820d4a3f97ad6bb03e3d243427d8
OLD=a75f40287
COMMIT="$1"
cd "$WT" || exit 1
[ "$(git rev-parse --short=9 HEAD)" = "$COMMIT" ] || { step "HEAD is not $COMMIT: stop"; exit 1; }
busy="$(MSYS_NO_PATHCONV=1 tasklist /FO CSV /NH | grep -iE '^"victory[^"]*\.exe"' | cut -d, -f1 | sort | uniq -c | tr '\n' ' ')"
[ -n "$busy" ] && { step "a title process runs ($busy): no staging"; exit 1; }
# A plain build has no copystat module: its driver line's text is not in the binary.
if grep -qa 'driver background threads: ' "$WT/target/diag/victory.exe"; then
  step "target/diag/victory.exe has the diagnostics feature (driver line text found): stop"; exit 5
fi
have="$(tr -d ' \r\n' < "$R/staged-commit.txt")"
[ "$have" = "$OLD" ] || { step "staged-commit.txt says $have, not $OLD: stop"; exit 1; }
[ "$(digest "$R/victory.exe")" = "$EXPECT" ] || { step "the staged victory.exe is not $EXPECT: stop"; exit 1; }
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
for f in victory.exe victory.pdb victory-warm.exe victory-play.exe; do
  [ -f "$WT/target/diag/$f" ] || { step "no target/diag/$f: stop"; exit 1; }
  cp "$WT/target/diag/$f" "$R/$f" || { step "staging $f failed: stop"; exit 1; }
  [ "$(digest "$R/$f")" = "$(digest "$WT/target/diag/$f")" ] || { step "staged $f differs from the build: stop"; exit 1; }
done
echo "$COMMIT-plain" > "$R/staged-commit.txt"
step "staged $COMMIT plain: victory.exe sha256 $(digest "$R/victory.exe")"
EXE="$(cygpath -w "$R")\\victory.exe"
ENVF="$(cygpath -w "$WT/tools/bench/combined/combined-plain1-env.txt")"
python -I "$WT/tools/bench/combined/run3.py" plan "$EXE" "$ENVF" > "$LOGS/plan.txt" 2>&1
step "plan exit $?: $(grep -E 'to make|to put in' "$LOGS/plan.txt" | tr '\n' ' ')"
if grep -qE '; 0 to make, ' "$LOGS/plan.txt" && grep -qE '^0 to put in the pipeline library' "$LOGS/plan.txt"; then
  step "plan: nothing to make, nothing to put in the library"
else
  step "plan: work to do (see plan.txt): no warm, stop"; exit 4
fi
