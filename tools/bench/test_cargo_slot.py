"""Checks of cargo_slot.py's `--all`: no two of them wait for each other, and one lets go of a part.

    python -m unittest discover -s tools/bench -p "test_*.py"

The locks are files in a folder of the test's own (never the machine's slots).
"""
from __future__ import annotations

import importlib.util
import pathlib
import tempfile
import threading
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parent

spec = importlib.util.spec_from_file_location("cargo_slot", HERE / "cargo_slot.py")
cargo_slot = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cargo_slot)


class TakeAll(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.was = cargo_slot.FOLDER
        cargo_slot.FOLDER = pathlib.Path(self.folder.name)

    def tearDown(self):
        cargo_slot.FOLDER = self.was
        self.folder.cleanup()

    def free(self, index) -> bool:
        handle = cargo_slot.try_lock(index)
        if handle:
            handle.close()
        return handle is not None

    def test_it_holds_every_slot_and_the_gate(self):
        held = cargo_slot.take_all(tick=0.01)
        self.assertEqual(len(held), cargo_slot.SLOTS + 1)
        self.assertFalse(any(self.free(i) for i in (*range(cargo_slot.SLOTS), "all")))
        for handle in held:
            handle.close()
        self.assertTrue(all(self.free(i) for i in (*range(cargo_slot.SLOTS), "all")))

    def test_a_second_one_takes_no_slot_while_the_first_has_the_gate(self):
        # The first is still collecting: it has the gate and slot 0; a build has slot 1.
        gate, first, build = cargo_slot.try_lock("all"), cargo_slot.try_lock(0), cargo_slot.try_lock(1)
        got = []
        second = threading.Thread(target=lambda: got.append(cargo_slot.take_all(tick=0.01)))
        second.start()
        time.sleep(0.2)
        # The build ends: its slot stays free, the second waits at the gate and holds nothing.
        build.close()
        time.sleep(0.2)
        self.assertTrue(self.free(1), "the one waiting at the gate took a slot")
        self.assertEqual(got, [])
        for handle in (first, gate):
            handle.close()
        second.join(5)
        self.assertEqual(len(got), 1)
        for handle in got[0]:
            handle.close()

    def test_it_lets_go_of_a_part_it_cannot_complete(self):
        # A copy of the script from before the gate holds slot 1 and waits for slot 0.
        other = cargo_slot.try_lock(1)
        let_go = threading.Event()
        got = []

        def pause():
            # Everything was let go: the other takes slot 0, runs, and ends.
            self.assertTrue(self.free(0))
            let_go.set()
            other.close()

        taker = threading.Thread(target=lambda: got.append(cargo_slot.take_all(patience=0.2, pause=pause, tick=0.01)))
        taker.start()
        self.assertTrue(let_go.wait(5), "a part was held for good")
        taker.join(5)
        self.assertEqual(len(got), 1)
        self.assertFalse(any(self.free(i) for i in range(cargo_slot.SLOTS)))
        for handle in got[0]:
            handle.close()


if __name__ == "__main__":
    unittest.main()
