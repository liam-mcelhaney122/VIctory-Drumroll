"""Step 11a's own lines from its run.log (streamed, one pass). Exit 0 when both start lines are there
(mode=Decide check_every=64) and moves_missed and outside_in_flight are 0 by line and by warning; with
checks9.py's places and fill checks this decides whether 10u and 10u2 run. It ends nothing.

    python -I check11.py <run.log>

Read in the code of fast/combined10 (fast/tablemoves 67dc9df5d merged):
- start lines: "table moves (VICTORY_TABLE_MOVES): ..." with the fields mode=Decide check_every=64
  (tablemoves.rs `mode`), "outside reuse (VICTORY_OUTSIDE_REUSE=check): ..." (`reuse_on`);
- warnings (each the first 16 only): "VICTORY_TABLE_MOVES_CHECK: a slot bound by the per-copy rule
  holds another resource ..." (moves_missed) and "VICTORY_OUTSIDE_REUSE: an outside table's slot
  was rewritten ..." (outside_in_flight);
- the per-second line "table moves per frame (VICTORY_TABLE_MOVES ...)": its "naming another copy
  than a making now" and "under a list not run" summed over the lines (per-frame values each second:
  a sum of seconds' figures, above 0 if any second had one)."""
import re
import sys

ESC = re.compile(r"\x1b\[[0-9;]*m")
LINE = re.compile(r"naming another copy than a making now ([\d.]+); outside reuse \(VICTORY_OUTSIDE_REUSE [^)]*\): writes checked ([\d.]+), under a list not run ([\d.]+)")
start_moves = start_reuse = None
missed_warn = flight_warn = 0
lines = 0
missed = flight = checked = 0.0
with open(sys.argv[1], encoding="utf-8", errors="replace") as log:
    for raw in log:
        if "VICTORY_TABLE_MOVES" not in raw and "VICTORY_OUTSIDE_REUSE" not in raw:
            continue
        line = ESC.sub("", raw).rstrip("\n")
        if "table moves (VICTORY_TABLE_MOVES):" in line and start_moves is None:
            start_moves = line
        elif "outside reuse (VICTORY_OUTSIDE_REUSE=check):" in line and start_reuse is None:
            start_reuse = line
        elif "VICTORY_TABLE_MOVES_CHECK: a slot bound by the per-copy rule" in line:
            missed_warn += 1
        elif "VICTORY_OUTSIDE_REUSE: an outside table's slot was rewritten" in line:
            flight_warn += 1
        elif "table moves per frame" in line and (m := LINE.search(line)) is not None:
            lines += 1
            missed += float(m.group(1))
            checked += float(m.group(2))
            flight += float(m.group(3))
print(f"start line, table moves: {start_moves[start_moves.index('table moves'):][:400] if start_moves else 'NONE'}")
print(f"start line, outside reuse: {start_reuse[start_reuse.index('outside reuse'):][:400] if start_reuse else 'NONE'}")
print(f"mode=Decide check_every=64 in the start line: {bool(start_moves and 'mode=Decide' in start_moves and 'check_every=64' in start_moves)}")
print(f"table moves lines {lines}; summed per-frame figures: naming another copy {missed:.2f}, outside writes checked {checked:.1f}, under a list not run {flight:.2f}")
print(f"warnings (the first 16 of each kind): a slot naming another copy {missed_warn}, an outside slot rewritten under a list {flight_warn}")
# Exit 0 only if both start lines are there in the asked form, lines were read, and every figure that
# must be 0 is 0.
ok = bool(start_moves and "mode=Decide" in start_moves and "check_every=64" in start_moves and start_reuse and lines)
ok = ok and missed == 0 and flight == 0 and missed_warn == 0 and flight_warn == 0
sys.exit(0 if ok else 1)
