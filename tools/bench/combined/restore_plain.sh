#!/usr/bin/env bash
# combined-plain1: put the staged diagnostics binaries of a75f40287 back in rootlayout-exe from
# their keep-copies, each checked by sha256 (victory.exe against the brief's digest), and
# staged-commit.txt back to a75f40287. Refuses while a title process runs.
# Usage: bash restore_plain.sh
set -u
R="$LOCALAPPDATA/DexNom Runtime/bench/rootlayout-exe"
LOGS="$R/combined-plain1-chain"
mkdir -p "$LOGS"
step() { echo "[restore_plain] $(date -u +%FT%TZ) $*" | tee -a "$LOGS/chain.txt"; }
digest() { sha256sum < "$1" | cut -d' ' -f1; }
EXPECT=beeb71a0952e9571ecb239855ab4e762e8a3820d4a3f97ad6bb03e3d243427d8
OLD=a75f40287
busy="$(MSYS_NO_PATHCONV=1 tasklist /FO CSV /NH | grep -iE '^"victory[^"]*\.exe"' | cut -d, -f1 | sort | uniq -c | tr '\n' ' ')"
[ -n "$busy" ] && { step "a title process runs ($busy): not restored"; exit 1; }
[ "$(digest "$R/victory-$OLD.exe")" = "$EXPECT" ] || { step "keep-copy victory-$OLD.exe is not $EXPECT: not restored"; exit 1; }
bad=0
for pair in "victory-$OLD.exe:victory.exe" "victory-$OLD.pdb:victory.pdb" "victory-warm-$OLD.exe:victory-warm.exe" "victory-play-$OLD.exe:victory-play.exe"; do
  src="${pair%%:*}"; dst="${pair#*:}"
  want="$(digest "$R/$src")"
  cp -p "$R/$src" "$R/$dst" || { step "putting $src back as $dst failed"; bad=1; continue; }
  if [ "$(digest "$R/$dst")" = "$want" ]; then step "put back $dst ($want)"; else step "$dst differs from $src after the copy"; bad=1; fi
done
[ "$(digest "$R/victory.exe")" = "$EXPECT" ] || { step "victory.exe is not $EXPECT after the restore"; bad=1; }
[ $bad -eq 0 ] && echo "$OLD" > "$R/staged-commit.txt" && step "restored: diagnostics build $OLD staged again"
exit $bad
