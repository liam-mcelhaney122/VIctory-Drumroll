"""Checks of cargo_slot.py's `--all`: no two of them wait for each other, one lets go of a part, and a
waiting one goes before builds (its marker).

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

    def test_a_benchmark_run_goes_before_a_build_that_asked_first(self):
        # Both slots are busy; a build asks, then a benchmark run.
        busy = [cargo_slot.try_lock(0), cargo_slot.try_lock(1)]
        builds, runs = [], []
        build = threading.Thread(target=lambda: builds.append(cargo_slot.take(1, tick=0.01)))
        build.start()
        time.sleep(0.2)
        run = threading.Thread(target=lambda: runs.append(cargo_slot.take_all(tick=0.01)))
        run.start()
        time.sleep(0.2)
        # The run has its marker and the gate; a slot that comes free is the run's, not the build's.
        self.assertFalse(self.free("all"), "the waiting benchmark run did not take the gate")
        self.assertEqual(len(list(cargo_slot.FOLDER.glob("all-waiting-*.marker"))), 1)
        busy[0].close()
        time.sleep(0.2)
        self.assertEqual(builds, [], "the build that asked first took the slot the benchmark run waits for")
        busy[1].close()
        run.join(5)
        self.assertEqual(len(runs), 1)
        self.assertEqual(list(cargo_slot.FOLDER.glob("all-waiting-*.marker")), [], "the marker outlived the wait")
        self.assertEqual(builds, [])
        for handle in runs[0]:
            handle.close()
        build.join(5)
        self.assertEqual(len(builds), 1)
        for handle in builds[0]:
            handle.close()

    def test_a_marker_keeps_builds_off_free_slots_while_its_process_lives(self):
        # A live process's marker (this one's), no gate taken, every slot free.
        marker = cargo_slot.Marker()
        builds = []
        build = threading.Thread(target=lambda: builds.append(cargo_slot.take(1, tick=0.01)))
        build.start()
        time.sleep(0.2)
        self.assertEqual(builds, [], "a build took a slot past a live marker")
        marker.done()
        build.join(5)
        self.assertEqual(len(builds), 1)
        for handle in builds[0]:
            handle.close()

    def test_a_marker_whose_process_is_gone_is_removed(self):
        import os
        import subprocess
        import sys
        ended = subprocess.Popen([sys.executable, "-c", "pass"])
        ended.wait()
        gone = cargo_slot.FOLDER / f"all-waiting-{ended.pid}-1.marker"
        gone.write_text(f"{ended.pid} 1\n", encoding="ascii")
        # This process's id with another creation time: the id names another process now.
        reused = cargo_slot.FOLDER / "all-waiting-reused-2.marker"
        reused.write_text(f"{os.getpid()} 2\n", encoding="ascii")
        junk = cargo_slot.FOLDER / "all-waiting-junk-3.marker"
        junk.write_text("not a marker\n", encoding="ascii")
        held = cargo_slot.take(1, tick=0.01)
        self.assertEqual(len(held), 1)
        self.assertFalse(gone.exists() or reused.exists() or junk.exists(), "a marker of nobody was left")
        for handle in held:
            handle.close()

    def test_a_build_that_asked_later_waits_for_a_benchmark_run(self):
        # A build holds slot 0; a benchmark run asks (it takes the gate and slot 1), then a build.
        first = cargo_slot.try_lock(0)
        runs, builds = [], []
        run = threading.Thread(target=lambda: runs.append(cargo_slot.take_all(tick=0.01)))
        run.start()
        time.sleep(0.2)
        build = threading.Thread(target=lambda: builds.append(cargo_slot.take(1, tick=0.01)))
        build.start()
        time.sleep(0.2)
        first.close()
        run.join(5)
        self.assertEqual(len(runs), 1, "the benchmark run did not get the slot a build let go")
        self.assertEqual(builds, [], "a build that asked later went ahead of the benchmark run")
        for handle in runs[0]:
            handle.close()
        build.join(5)
        self.assertEqual(len(builds), 1)
        for handle in builds[0]:
            handle.close()

    def test_a_ticket_whose_owner_is_gone_holds_nobody_up(self):
        # A benchmark run asked and was killed while it waited: its ticket is left, unlocked.
        gone = cargo_slot.Ticket("all")
        gone.handle.close()
        gone.handle = None
        self.assertTrue(gone.path.exists())
        held = cargo_slot.take(1, tick=0.01)
        self.assertEqual(len(held), 1)
        self.assertFalse(gone.path.exists(), "the ticket nobody holds was left in the line")
        for handle in held:
            handle.close()


if __name__ == "__main__":
    unittest.main()
