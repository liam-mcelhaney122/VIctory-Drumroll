"""Checks that bench.py still reads the runtime's lines, without a run.

    python -m unittest discover -s tools/bench -p "test_*.py"

Two checks: `sample_lines.txt` (lines as the runtime prints them, one per pattern, taken from the
format strings in the source) parse into the fields the harness reports; and every pattern that
should match finds a line among the format strings of the source as it is now (numbers put in for
the placeholders), so a changed format string fails here instead of in an hour-long run.
"""
from __future__ import annotations

import importlib.util
import pathlib
import re
import unittest

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent

spec = importlib.util.spec_from_file_location("bench", HERE / "bench.py")
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)

# Patterns of lines this tree does not print (our earlier line's own diagnostics, not ported):
# the frame line's busy and RAM tail, console instruction traps, title physical pages, host pipelines.
NOT_PRINTED = {"frame_tail", "console_traps", "title_pages", "host_pipelines", "driver_background"}
# Built from the kinds of the memory map at run time (`VICTORY_MEMORY_MAP`), not from one format string.
FROM_PARTS = {"map_title_heaps", "map_title_views", "map_title_pool"}

BS = chr(92)
LITERAL = re.compile(
    r'(?:tracing::(?:info|warn|debug)!|format!)\(\s*(?:[a-z_]+\s*=[^,]+,\s*)*"((?:[^"\\]|\\.)*)"', re.S
)


def unescape(text: str) -> str:
    text = re.sub(r"\\\r?\n\s*", "", text)
    return text.replace(BS + '"', '"').replace(BS + "n", " ").replace(BS + BS, BS)


def fill(text: str) -> str:
    """Numbers for the placeholders: `{:.0}` and plain ones print whole numbers, `{:.1}` decimals."""

    def number(m: re.Match) -> str:
        spec = m.group(1) or ""
        return "12.5" if "." in spec and ".0" not in spec else "12"

    text = text.replace("{{", "\0").replace("}}", "\1")
    text = re.sub(r"\{[^{}:]*(:[^{}]*)?\}", number, text)
    return text.replace("\0", "{").replace("\1", "}")


def source_lines() -> list[str]:
    lines = []
    for path in (ROOT / "crates").rglob("*.rs"):
        text = path.read_text(encoding="utf-8", errors="replace")
        lines += [fill(unescape(m.group(1))) for m in LITERAL.finditer(text)]
    return lines


def matches(name: str, message: str) -> bool:
    pattern = bench.PATTERNS[name]
    return bool(pattern.search(message) if name in bench.ANYWHERE else pattern.match(message))


class SampleLines(unittest.TestCase):
    def test_each_sample_line_gives_its_fields(self):
        samples = (HERE / "sample_lines.txt").read_text(encoding="utf-8").splitlines()
        seen = set()
        for line in samples:
            if not line.strip() or line.startswith("#"):
                continue
            row = bench.parse_line(line)
            self.assertIsNotNone(row, line)
            seen.update(row[1])
        for key in ("frame_ms", "draws", "private_mb", "resident_mb", "list_calls_ms", "cpu_user_ms",
                    "card_busy_pct", "relay_wait_card_ms", "relay_landing_ms", "prep_thread_ms",
                    "card_working_ms", "thin_ms", "land_new_mb", "own_alloc_mb", "map_heaps_mb"):
            self.assertIn(key, seen)


class SourceFormats(unittest.TestCase):
    def test_every_pattern_finds_its_line_in_the_source(self):
        lines = source_lines()
        self.assertGreater(len(lines), 100)
        missing = [
            name
            for name in bench.PATTERNS
            if name not in NOT_PRINTED | FROM_PARTS and not any(matches(name, line) for line in lines)
        ]
        self.assertEqual(missing, [], "patterns no format string of the source matches any more")

    def test_the_memory_map_kinds_are_still_named_so(self):
        text = (ROOT / "crates/victory-gpu/src/copystat.rs").read_text(encoding="utf-8")
        for kind in ("the title's heaps (private, console addresses)",
                     "views of the title's pages (mapped, console addresses)",
                     "the title's page pool (mapped, 1 GB and more)"):
            self.assertIn(kind, text)
        self.assertIn("{} {} MB ({} MB in memory)", text)


if __name__ == "__main__":
    unittest.main()
