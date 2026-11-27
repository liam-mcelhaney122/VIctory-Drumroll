"""Checks of the replay helpers: replaybatch.py's commands, passes.py's classes, and the
hand-written shaders' build script.

    python -m unittest discover -s tools/bench -p "test_*.py"
"""
from __future__ import annotations

import importlib.util
import pathlib
import unittest

HERE = pathlib.Path(__file__).resolve().parent


def load(name: str, path: pathlib.Path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


replaybatch = load("replaybatch", HERE / "replaybatch.py")
passes = load("passes", HERE / "passes.py")
build = load("handwritten_build", HERE / "handwritten" / "build.py")


class Batch(unittest.TestCase):
    def test_commands_are_split_at_the_dashes(self):
        words = ["a=--loops", "8", "--", "--", "b=ENV:X=1", "--compare", "--", "py:c=tool.py", "x"]
        groups = replaybatch.groups_of(words)
        self.assertEqual(groups, [["a=--loops", "8"], ["b=ENV:X=1", "--compare"], ["py:c=tool.py", "x"]])
        name, command, env = replaybatch.command_of(groups[0], "v.exe", "cap", {"K": "1"})
        self.assertEqual((name, command, env), ("a", ["v.exe", "replay", "cap", "--loops", "8"], {"K": "1"}))
        name, command, env = replaybatch.command_of(groups[1], "v.exe", "cap", {})
        self.assertEqual((name, command, env), ("b", ["v.exe", "replay", "cap", "--compare"], {"X": "1"}))
        name, command, _ = replaybatch.command_of(groups[2], "v.exe", "cap", {})
        self.assertEqual((name, command[1:]), ("c", ["tool.py", "x"]))

    def test_a_name_alone_is_a_plain_replay(self):
        self.assertEqual(replaybatch.command_of(["plain"], "v.exe", "cap", {})[1], ["v.exe", "replay", "cap"])


class Classes(unittest.TestCase):
    def setUp(self):
        self.render = passes.family(1280, 720)
        self.output = passes.family(1920, 1080)

    def klass(self, what, threads=None, viewport=None):
        return passes.classify("", what, threads, viewport, self.render, self.output)

    def test_sizes_are_halved_rounding_up(self):
        self.assertEqual(self.render[:4], [(1280, 720), (640, 360), (320, 180), (160, 90)])
        self.assertEqual(passes.family(1920, 1080)[3:5], [(240, 135), (120, 68)])

    def test_dispatches_by_the_area_their_groups_cover(self):
        self.assertEqual(self.klass("Dispatch { groups: [160, 90, 1] }", (8, 8, 1)), "render/0")
        self.assertEqual(self.klass("Dispatch { groups: [240, 135, 1] }", (8, 8, 1)), "output/0")
        # 540 rows in groups of 8: 68 groups, 544 rows.
        self.assertEqual(self.klass("Dispatch { groups: [120, 68, 1] }", (8, 8, 1)), "output/1")
        self.assertEqual(self.klass("Dispatch { groups: [80, 45, 1] }", (8, 8, 1)), "render/1")
        self.assertEqual(self.klass("Dispatch { groups: [32, 32, 6] }", (8, 8, 1)), "neither")
        # One dimension: by the number of threads.
        self.assertEqual(self.klass("Dispatch { groups: [14400, 1, 1] }", (64, 1, 1)), "render/0")
        self.assertEqual(self.klass("Dispatch { groups: [7, 1, 1] }", (64, 1, 1)), "neither")
        self.assertEqual(self.klass("Dispatch { groups: [0, 1, 1] }", (64, 1, 1)), "nothing")
        self.assertEqual(self.klass("Dispatch { groups: [4, 1, 1] }"), "unknown")

    def test_draws_by_their_viewport(self):
        draw = "DispatchMesh { groups: [12, 1, 1] }"
        self.assertEqual(self.klass(draw, viewport=(1280.0, 720.0)), "render/0")
        self.assertEqual(self.klass(draw, viewport=(1920.0, 1080.0)), "output/0")
        self.assertEqual(self.klass(draw, viewport=(2048.0, 2048.0)), "neither")
        self.assertEqual(self.klass(draw), "unknown")
        self.assertEqual(self.klass("DispatchMesh { groups: [0, 1, 1] }", viewport=(1280.0, 720.0)), "nothing")
        self.assertEqual(
            self.klass("Draw { vertices: 3, instances: 0, first: 0, first_instance: 0 }", viewport=(1280.0, 720.0)),
            "nothing")
        self.assertEqual(self.klass("Indirect { signature: 5, most: 1, args: 9, at: 0, count: 0, count_at: 0 }"),
                         "unknown")

    def test_viewports_are_followed_through_a_listing(self):
        listing = [
            "buffer 2 65536 bytes",
            "list 7 of submission 3",
            "0 Pipeline 12 [mesh 0123456789abcdef]",
            "1 Viewports { all: [[0.0, 0.0, 1280.0, 720.0, 0.0, 1.0]] }",
            "2 DispatchMesh { groups: [1, 1, 1] }",
            "list 8 of submission 3",
            "0 DispatchMesh { groups: [1, 1, 1] }",
        ]
        ports = passes.viewports(listing)
        self.assertEqual(ports.get((7, 2)), (1280.0, 720.0))
        # A list starts without a viewport.
        self.assertNotIn((8, 0), ports)
        self.assertNotIn((7, 0), ports)

    def test_threads_of_a_census(self):
        rows = [{"hash": "aa", "threads": "8x8x1"}, {"hash": "bb", "threads": "-"}]
        self.assertEqual(passes.census_threads(rows), {"aa": (8, 8, 1)})


class Handwritten(unittest.TestCase):
    def test_every_source_names_its_target_and_its_hash(self):
        sources = sorted((HERE / "handwritten").glob("*.hlsl"))
        self.assertTrue(sources)
        for source in sources:
            text = source.read_text(encoding="utf-8")
            self.assertRegex(source.stem, r"^[0-9a-f]{16}$")
            self.assertIn(source.stem, text.splitlines()[0])
            self.assertEqual(build.target_of(text), "cs_6_6")
        self.assertEqual(build.target_of("// nothing"), "cs_6_6")
        self.assertEqual(build.target_of("// a\n// target: ps_6_6\n"), "ps_6_6")


if __name__ == "__main__":
    unittest.main()
