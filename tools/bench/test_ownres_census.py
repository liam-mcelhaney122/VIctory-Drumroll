"""Tests of tools/bench/ownres_census.py.

    python -m unittest discover -s tools/bench -p "test_ownres_census.py"
"""
import struct
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import ownres_census as oc  # noqa: E402


def rec(what, a=0, b=0, c=0):
    return (what, a, b, c)


class Join(unittest.TestCase):
    def test_causes_by_what_happened_since_the_taking(self):
        cpu = 0x12345  # a processor-side block of the tiled heap
        card = cpu + oc.TWIN
        records = [
            rec(oc.TAKEN, card, card + 1),
            rec(oc.FAULT, cpu),
            rec(oc.SITE, 0x7FF000001234, cpu),
            rec(oc.DIFFERED, card, 100, 0xFF | 0x100 | 7 << 16),
            rec(oc.TAKEN, card, card + 1),
            rec(oc.DIFFERED, card, 50, 0xFF),
            rec(oc.FRAME),
            rec(oc.OURS, card, card + 1),
            rec(oc.DIFFERED, card, 30, 0xFF),
            rec(oc.TAKEN, card, card + 1),
            rec(oc.REMAPPED, cpu, cpu, 1),
            rec(oc.DIFFERED, card, 20, 0xFF),
            rec(oc.TAKEN, card, card + 1),
            rec(oc.DONE, cpu, cpu, 0),
            rec(oc.DIFFERED, card, 10, 0xFF),
            rec(oc.FRAME),
        ]
        frames, by, sites = oc.join(records)
        self.assertEqual(frames, 2)
        self.assertEqual(by[("title", 7, True)], 100)
        self.assertEqual(by[("unrecorded", 0, False)], 50)
        self.assertEqual(by[("ours", 0, False)], 30)
        self.assertEqual(by[("remap", 0, False)], 20)
        self.assertEqual(by[("told", 0, False)], 10)
        self.assertEqual(dict(sites), {0x7FF000001234: 100})

    def test_blocks_outside_the_heap_are_their_own(self):
        self.assertEqual(oc.one(0x9000), 0x9000)
        self.assertEqual(oc.one(0x10000), 0x50000)
        self.assertEqual(oc.one(0x90000), 0x90000)

    def test_books_read_back(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "b.0.bin"
            path.write_bytes(b"".join(struct.pack("<qQQQII", 1, a, b, c, 7, w) for w, a, b, c in [(0, 1, 0, 0), (12, 5, 64, 0xFF)]))
            self.assertEqual(list(oc.read(path)), [(0, 1, 0, 0), (12, 5, 64, 0xFF)])


if __name__ == "__main__":
    unittest.main()
