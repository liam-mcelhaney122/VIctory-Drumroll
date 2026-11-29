"""Writes the switch set of the plain run (combined-plain1): run 5's (combined5-env.txt) without
its instruments. Prints each line dropped with its reason; every other line is kept as it was.
Usage: python -I make_env_plain.py <combined5-env.txt> <out env file>

Read in the source of fast/combined 095b5af04 (re_notes/combined.md section 10 has the list with
the kept lines' reasons). A plain build has no `capture`, `readsites`, `copystat`, `ab`, `book`
modules (victory-gpu/src/lib.rs, diagnostics only), so those switches would be ignored anyway.
"""
import sys
from pathlib import Path

DROP = {
    "VICTORY_AB": "in-run alternation (ab.rs, diagnostics only); it left VICTORY_BIND_SAME on in odd phases, now off throughout (unset: default off)",
    "VICTORY_TIMELINE": "timeline recorder of 8-frame windows (timeline.rs)",
    "VICTORY_READ_SITES": "read census (readsites.rs, diagnostics only)",
    "VICTORY_READ_SITES_CENSUS": "read census (readsites/census.rs, diagnostics only)",
    "VICTORY_READ_SITES_WORLD": "read census (readsites.rs, diagnostics only)",
    "VICTORY_READ_SITES_AT": "read census seconds (readsites.rs, cardua.rs's census)",
    "VICTORY_READ_SITES_FRAMES": "read census frames (readsites.rs, diagnostics only)",
    "VICTORY_BIND_SPLIT": "times and counts the bind's parts (bindsplit.rs: 'Whether the parts are timed and counted')",
    "VICTORY_BIND_SAME_CHECK": "compares the bind shortcut's result every 64th time (bindsplit.rs); the shortcut itself is off",
    "VICTORY_INDIRECT_COSTS": "times the indirect stages and counts calls (indirectcall.rs: 'Whether the stages are timed and the calls counted')",
    "VICTORY_TEXWAIT": "texture queue line a second (texwait.rs: 'Whether the line is written')",
    "VICTORY_STREAM_LAG": "streaming lag line a second (dstorage_lag.rs)",
    "VICTORY_DSTORAGE_LINE": "the read requests' line once a second at info level (dstorage.rs: without it the line is every 5 s at debug level, which a plain build does not write)",
    "VICTORY_CARD_COPIES_CHECK": "checks the card's copies against the processor's (card_steps.rs, read under cfg(feature = \"diagnostics\") only: ignored by a plain build)",
    "VICTORY_CAPTURE": "frame capture folder (capture.rs, diagnostics only: a plain build cannot capture)",
    "VICTORY_CAPTURE_WORLD": "frame capture (capture.rs, diagnostics only)",
    "VICTORY_CAPTURE_FULL": "frame capture seconds (capture.rs, diagnostics only)",
    "VICTORY_CAPTURE_ASIDE": "frame capture read-back sent ahead (capture.rs and a diagnostics-only block of host.rs)",
}

source, out = Path(sys.argv[1]), Path(sys.argv[2])
kept = []
for line in source.read_text(encoding="utf-8").splitlines():
    key, _, value = line.partition("=")
    if not key:
        continue
    if key in DROP:
        print(f"- {key}={value}: {DROP.pop(key)}")
    else:
        assert not key.startswith(("VICTORY_WARM_", "VICTORY_FAULT_BOOK", "VICTORY_CHAIN", "VICTORY_CAPTURE")), key
        kept.append((key, value))
assert not DROP, f"not in the source: {sorted(DROP)}"
out.write_text("".join(f"{k}={v}\n" for k, v in kept), encoding="utf-8", newline="\n")
print(f"{len(kept)} switches kept, written to {out}")
