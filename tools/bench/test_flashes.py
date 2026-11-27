"""Checks of flashes.py on pictures made here, without a run.

    python -m unittest discover -s tools/bench -p "test_flashes.py"

A film of a slowly moving picture with a cut in it, into which are put: tiles that flash for one,
two and three frames, a tile that changes and stays (a texture that arrives), a tile that is stale
for the first frame after the cut, a tile that flickers, a bright thing that moves across, and a
flash of the whole screen. The tool has to find the flashes at their frames and places, name the
other things what they are, read the
stream as the runtime writes it (crates/victory-gpu/src/capture.rs, `dense_header`), and count the
flashes per A/B switch without each phase's first seconds.
"""
from __future__ import annotations

import importlib.util
import pathlib
import struct
import sys
import tempfile
import unittest

import numpy as np

HERE = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("flashes", HERE / "flashes.py")
flashes = importlib.util.module_from_spec(spec)
sys.modules["flashes"] = flashes
spec.loader.exec_module(flashes)

W, H, TILE = 480, 270, 12


def shot(n: int, seed: int) -> np.ndarray:
    """Frame n of a shot: soft blotches that drift a pixel every second frame, with a little noise."""
    rng = np.random.default_rng(seed)
    coarse = rng.integers(30, 160, size=(H // 30 + 2, W // 30 + 3, 3)).astype(np.float32)
    big = np.kron(coarse, np.ones((30, 30, 1), dtype=np.float32))
    # Smoothed, so that a drift of a pixel moves a tile's mean by little.
    for axis in (0, 1):
        big = (big + np.roll(big, 7, axis=axis) + np.roll(big, 14, axis=axis) + np.roll(big, 21, axis=axis)) / 4
    picture = np.roll(big, -(n // 2), axis=1)[:H, :W]
    noise = np.random.default_rng(seed * 1000 + n).normal(0, 2.0, size=picture.shape)
    return np.clip(picture + noise, 0, 255).astype(np.uint8)


def tile_box(row: int, col: int, rows: int = 1, cols: int = 1):
    return slice(row * TILE, (row + rows) * TILE), slice(col * TILE, (col + cols) * TILE)


def film():
    """60 frames: a cut at frame 30; what is put in, by frame."""
    frames = [shot(n, 1) if n < 30 else shot(n, 2) for n in range(60)]
    put = {}
    # One frame, two tiles, brighter.
    frames[8][tile_box(5, 10, 1, 2)] = np.clip(frames[8][tile_box(5, 10, 1, 2)].astype(int) + 40, 0, 255)
    put[(8, 1)] = {(5, 10), (5, 11)}
    # Two frames, one tile, black.
    for n in (14, 15):
        frames[n][tile_box(12, 30)] = 0
    put[(14, 2)] = {(12, 30)}
    # Three frames, a block of four tiles, green.
    for n in (20, 21, 22):
        frames[n][tile_box(2, 3, 2, 2)] = (0, 200, 0)
    put[(20, 3)] = {(2, 3), (2, 4), (3, 3), (3, 4)}
    # A tile that changes at frame 40 and stays: a step, not a flash.
    for n in range(40, 60):
        frames[n][tile_box(8, 8)] = 250
    # A tile stale for the first frame after the cut.
    frames[30][tile_box(15, 20)] = 255
    # A tile that is white every other frame from 33 to 39: a flicker.
    for n in (33, 35, 37, 39):
        frames[n][tile_box(18, 5)] = 255
    # A bright thing six pixels wide moving 9 pixels a frame along row 20, frames 44-56.
    for n in range(44, 57):
        x = 100 + (n - 44) * 9
        frames[n][20 * TILE:21 * TILE, x:x + 6] = 255
    # The whole screen white for one frame.
    frames[50][:] = 255
    return frames, put


def write_stream(folder: pathlib.Path, frames, numbers=None, bits=None, phases=None, flags=None, ms_per_frame=50, switches=()):
    numbers = numbers or list(range(1000, 1000 + len(frames)))
    with open(folder / "dense.vfr", "wb") as f:
        for k, picture in enumerate(frames):
            f.write(flashes.HEADER.pack(b"VFR1", 64, numbers[k], 60_000 + k * ms_per_frame, 1000, W, H,
                                        bits[k] if bits else flashes.NO_AB, phases[k] if phases else flashes.NO_AB,
                                        flags[k] if flags else 0, 60_000))
            f.write(picture.tobytes())
    names = ", ".join(f'"{s}"' for s in switches)
    (folder / "dense.json").write_text(f'{{"format": "VFR1", "div": 4, "ab_seconds": 8, "ab_switches": [{names}]}}', encoding="utf-8")


class Flashes(unittest.TestCase):
    def test_the_header_is_the_runtimes(self):
        # The bytes `capture::tests::a_frame_is_made_small_and_its_header_says_what_it_was_shown_under` checks.
        raw = (b"VFR1" + struct.pack("<I", 64) + struct.pack("<QQQ", 0x1_0000_0002, 123_456, 1000)
               + struct.pack("<IIIII", 480, 270, 0b101, 7, 3) + struct.pack("<Q", 60_000) + b"\0" * 4)
        self.assertEqual(len(raw), 64)
        self.assertEqual(flashes.HEADER.unpack(raw), (b"VFR1", 64, 0x1_0000_0002, 123_456, 1000, 480, 270, 0b101, 7, 3, 60_000))

    def test_flashes_are_found_where_they_were_put_and_nothing_else(self):
        frames, put = film()
        feat = np.stack([flashes.tile_features(p, TILE) for p in frames])
        events = flashes.find(feat, np.arange(1000, 1060))
        tiles = lambda e: {(int(r), int(c)) for r, c in e.tiles}
        found = {(e.i, e.d): tiles(e) for e in events if e.kind == "flash" and e.plain and e.share < 0.5}
        self.assertEqual(found, put)
        # The white frame: a flash of all of the screen, one frame, and no cut.
        whole = [e for e in events if e.kind == "flash" and e.share >= 0.5]
        self.assertEqual([(e.i, e.d, e.at_cut) for e in whole], [(50, 1, False)])
        self.assertGreater(whole[0].share, 0.95)
        # The stale tile after the cut, and only it, and not as a flash too.
        after = [(e.i, e.d, tiles(e)) for e in events if e.kind == "after cut"]
        self.assertEqual(after, [(30, 1, {(15, 20)})])
        self.assertFalse([e for e in events if e.kind == "flash" and e.at_cut and e.share < 0.5 and e.i < 40])
        # The flicker: one finding over its seven frames.
        self.assertEqual([(e.i, e.d, tiles(e)) for e in events if e.kind == "flicker"], [(33, 7, {(18, 5)})])
        # The thing moving across row 20: every finding of it is called moving (or lies at the white frame).
        crossing = [e for e in events if e.kind == "flash" and e.share < 0.5 and not e.plain]
        self.assertGreaterEqual(len(crossing), 6)
        self.assertTrue(all(tiles(e) <= {(20, c) for c in range(8, 19)} for e in crossing))
        self.assertTrue(all(e.moving or e.at_cut or abs(e.i - 50) <= 3 for e in crossing))
        # The tile that changed and stayed is nobody's.
        self.assertFalse([e for e in events if (8, 8) in tiles(e) and e.share < 0.5])
        # Which way and what colour.
        by = {(e.i, e.d): e for e in events}
        self.assertGreater(by[(8, 1)].brighter, 30)
        self.assertLess(by[(14, 2)].brighter, -30)
        self.assertGreater(by[(20, 3)].colour, 30)
        self.assertLess(by[(8, 1)].colour, 5)

    def test_missing_frames_are_not_bridged(self):
        frames, _ = film()
        feat = np.stack([flashes.tile_features(p, TILE) for p in frames])
        numbers = np.arange(1000, 1060)
        # Frame 9 was left out by the capture: frame 8 has no neighbour after it.
        keep = [n for n in range(60) if n != 9]
        events = flashes.find(feat[keep], numbers[keep])
        self.assertFalse([e for e in events if e.kind == "flash" and numbers[keep][e.i] in (1007, 1008, 1010)])
        self.assertTrue([e for e in events if e.kind == "flash" and numbers[keep][e.i] == 1014])

    def test_a_block_of_tiles_is_square_and_a_soft_change_is_not(self):
        # A change that fills two tiles exactly: its edges lie on the grid.
        change = np.zeros((H, W), dtype=np.float32)
        change[tile_box(5, 10, 1, 2)] = 40
        box = (9 * TILE, 4 * TILE, 13 * TILE, 7 * TILE)
        self.assertGreater(flashes.grid_score(change, TILE, box), 5)
        # A soft blob over the same place: no grid in it.
        yy, xx = np.mgrid[0:H, 0:W]
        blob = 40 * np.exp(-(((yy - 5.3 * TILE) / 15.0) ** 2 + ((xx - 10.6 * TILE) / 20.0) ** 2))
        self.assertLess(flashes.grid_score(blob.astype(np.float32), TILE, box), 1.6)

    def test_the_stream_is_read_and_flashes_are_counted_by_switch(self):
        # 320 frames, phases of 40 frames (2 s at 50 ms), two switches counted through; a flash in every phase
        # in which switch A is on, at its 35th frame, and one in the first half second of a phase without it.
        base = [shot(n, 3) for n in range(320)]
        bits, phases, flags = [], [], []
        for n in range(320):
            phase = n // 40
            bits.append(phase % 4)
            phases.append(phase)
            flags.append(0)
            if phase % 2 == 1 and n % 40 == 34:
                base[n][tile_box(6, 6 + phase)] = 255
        base[82][tile_box(3, 3)] = 255     # phase 2 (A off), 0.1 s after it began: left out as settling
        # The last second is broken on purpose, with a flash in it.
        for n in range(300, 320):
            flags[n] = flashes.BROKEN
        base[310][tile_box(10, 10, 2, 2)] = 0
        with tempfile.TemporaryDirectory() as folder:
            folder = pathlib.Path(folder)
            write_stream(folder, base, bits=bits, phases=phases, flags=flags, switches=("VICTORY_A", "VICTORY_B"))
            # A record cut short at the end (the title was closed while it was written) is left out.
            with open(folder / "dense.vfr", "ab") as f:
                f.write(flashes.HEADER.pack(b"VFR1", 64, 1320, 76_000, 1000, W, H, 0, 8, 0, 60_000) + bytes(1000))
            stream = flashes.Stream(folder)
            self.assertEqual((len(stream.frames), stream.switches, stream.div), (320, ["VICTORY_A", "VICTORY_B"], 4))
            self.assertEqual((stream.frames[5].frame, stream.frames[5].ms, stream.frames[45].bits, stream.frames[45].phase), (1005, 60_250, 1, 1))
            self.assertTrue((stream.picture(310)[tile_box(10, 10, 2, 2)] == 0).all())
            _, events, counts = flashes.analyse(stream, TILE, settle=0.5, near=20)
            said = []
            result = flashes.report(stream, events, counts, TILE, folder / "out", top=20, near=20, min_tiles=1, lines=said.append)
            by_frame = {v["frame"]: v for v in result["events"]}
            # Those of switch A, the one while settling, and the two in the broken stretch.
            self.assertEqual(sorted(by_frame), [1074, 1082, 1154, 1234, 1310, 1314])
            self.assertEqual([by_frame[n]["counts"] for n in sorted(by_frame)], [True, False, True, True, False, False])
            self.assertTrue(by_frame[1310]["broken"] and by_frame[1314]["broken"])
            self.assertEqual(by_frame[1074]["on"], "A")
            self.assertEqual(by_frame[1154]["on"], "A | B")
            self.assertEqual(by_frame[1074]["box"], [7 * 48, 6 * 48, 8 * 48, 7 * 48])
            self.assertGreater(by_frame[1074]["grid"], 3)
            a, b = result["switches"]
            # Phase 0 counts whole (nothing was switched before it); the others without their first 10 frames;
            # phase 7 (A and B on) ends in the broken stretch: 10 of its frames count.
            self.assertEqual((a["frames_on"], a["frames_off"]), (30 + 30 + 30 + 10, 40 + 30 + 30 + 30))
            self.assertEqual((a["plain"]["on"], a["plain"]["off"]), (3, 0))
            self.assertLess(a["plain"]["chance"], 0.13)
            self.assertEqual((b["plain"]["on"], b["plain"]["off"]), (1, 2))
            self.assertEqual(a["all"], a["plain"])
            # Every one of them is a block of whole tiles: square.
            self.assertEqual(a["square"], a["plain"])
            self.assertTrue(all(v["square"] for v in result["events"]))
            self.assertEqual(result["broken"], {"stretches": 1, "found": 1})
            self.assertTrue((folder / "out" / by_frame[1074]["picture"]).is_file())
            self.assertTrue((folder / "out" / "flashes.json").is_file())
            self.assertTrue(any("broken on purpose" in line for line in said))
            stream.close()

    def test_a_picture_of_another_moment_is_found_at_a_change_and_counted_against_the_changes(self):
        # Six cards of 40 frames, each drifting. After the change at 80 the old card comes back for two frames (as at
        # the credits of run flash-ab-s-1); at 155 the next card shows one frame early; the changes at 40, 120 and 200
        # are clean. A white frame at 190 (a flash of light: no other moment looks like it), and card 5 fades in.
        def card(k: int, n: int) -> np.ndarray:
            return shot(n, 100 + k)
        frames = []
        for n in range(240):
            k = n // 40
            picture = card(k, n)
            if n in (81, 82):
                picture = card(1, n)
            if n == 155:
                picture = card(4, n)
            if n == 190:
                picture = np.full_like(picture, 250)
            if 200 <= n < 210:
                picture = (picture.astype(np.float32) * (n - 199) / 10).astype(np.uint8)
            frames.append(picture)
        feat = np.stack([flashes.tile_features(p, TILE) for p in frames])
        numbers = np.arange(1000, 1240)
        moments = flashes.out_of_place(feat, numbers)
        self.assertEqual([(m.i, m.d) for m in moments], [(80, 1), (81, 2), (155, 1)])
        self.assertTrue(all(m.near < 0.25 * m.apart for m in moments))
        # The new card at 80 is like the new card after the old came back; the old at 81 like the old before 80.
        self.assertGreater(moments[0].other, 2)
        self.assertLess(moments[1].other, 0)
        self.assertGreater(moments[2].other, 4)
        # The changes: one each, the old card coming back not counted again, the early frame and the white one not at
        # all, and the fade (it begins in black: a change) once.
        self.assertEqual(flashes.changes_of(feat), [40, 80, 120, 160, 200])
        # A frame missing between is not bridged.
        gap = numbers.copy()
        gap[156:] += 1
        self.assertEqual([(m.i, m.d) for m in flashes.out_of_place(feat, gap)], [(80, 1), (81, 2)])
        # Counted per switch against the changes each side had: on in frames 60-99 and 140-179.
        with tempfile.TemporaryDirectory() as folder:
            folder = pathlib.Path(folder)
            bits = [1 if 60 <= n < 100 or 140 <= n < 180 else 0 for n in range(240)]
            write_stream(folder, frames, bits=bits, phases=[n // 40 for n in range(240)], switches=["VICTORY_X"])
            stream = flashes.Stream(folder)
            try:
                lines = []
                result = flashes.moments_report(stream, feat, np.ones(240, dtype=bool), near=20, lines=lines.append)
            finally:
                stream.close()
        row = result["switches"][0]
        self.assertEqual((row["changes_on"], row["changes_off"], row["events_on"], row["events_off"]), (2, 3, 2, 0))
        self.assertAlmostEqual(row["chance"], 0.16, places=4)
        self.assertEqual(result["changes"], [1040, 1080, 1120, 1160, 1200])
        self.assertEqual([m["frame"] for m in result["moments"]], [1080, 1081, 1155])

    def test_chances_are_binomial_tails(self):
        self.assertAlmostEqual(flashes.binomial_tail(3, 3, 0.5), 0.125)
        self.assertAlmostEqual(flashes.binomial_tail(0, 5, 0.3), 1.0)
        self.assertAlmostEqual(flashes.binomial_tail(2, 3, 0.5), 0.5)


if __name__ == "__main__":
    unittest.main()
