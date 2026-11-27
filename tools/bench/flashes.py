#!/usr/bin/env python3
"""What flashes: screen tiles that jump and come back within one to three frames.

    python tools/bench/flashes.py <capture folder> [--out <folder>] [--top 40]
    python tools/bench/flashes.py <capture folder> --frames 1200-1210      (those frames as PNG files)
    python tools/bench/flashes.py <capture folder> --sheet 1000-2000:25    (a sheet of every 25th)

Reads `dense.vfr` (and `dense.json`) of a run with `VICTORY_CAPTURE=<folder>` and
`VICTORY_CAPTURE_DENSE=all`: every presented frame, small (crates/victory-gpu/src/capture.rs).

A frame is cut into tiles (12 small pixels a side by default: 48 of the 1920x1080 picture, a
lighting tile of the title at 1280x720). Per tile and frame: the mean brightness and two colour
differences. What is looked for:

- A **flash** of d frames (d = 1, 2, 3) at frame i: a tile whose frames i..i+d-1 all lie at least
  `--jump` away from the mean of frame i-1 and frame i+d, while those two agree with each other and
  each with its own neighbour (i-2, i+d+1): it jumped, came back, and was not moving before or
  after.
- A **flicker**: a tile that in three or more of six frames in a row stands apart from both its
  neighbours in time, which agree with each other (it goes there and back again and again, so no
  frame of it has quiet neighbours).
- **After a cut** of the film the same is asked forward only: tiles of the new shot's first d
  frames that differ from the frames after them, which then hold still (data of the old shot still
  in use, or a texture arriving: both look like this).

A cut is a jump of most of the screen that does not come back: its tiles do not agree before and
after, so it is no flash. A flash of the whole screen (it does come back) is a flash. A finding with
a cut inside its frames is marked "at a cut" (the frame before belongs to another shot), and one
whose tiles have flashing neighbours in the frame before or after is marked "moving" (a bright thing
crossing the tiles: each tile it passes jumps and comes back).

Every finding is listed with its frame, its second since the world's first frame, its place in the
1920x1080 picture, how far it jumped, how square it is (`grid`: how much more the change's edges lie
on the tile grid than off it; about 1 for a moving thing or a lamp of the scene, well above 1 for a
block of screen-space data) and the A/B phase it was shown under. Findings are counted per switch of
`VICTORY_AB`, on against off, without each phase's first `--settle` seconds: the plain ones (not at
a cut, not moving), of those the square ones (`grid` of `--square` or more: a lamp of the scene
lights the picture softly, a tile of screen-space data has edges), and all. The frames around each
of the `--top` strongest, and of the `--top` strongest square ones, are saved side by side: before,
the flash, after, and the change four times as strong.

- **A frame of another moment** (`out_of_place`): a run of 1 to 3 whole frames unlike the frame before and
  the frame after, which agree, while the run's picture is close to a frame up to 600 frames away: the
  old picture back for a frame or two after a change of the film, or the next one shown early. (Run
  `flash-ab-s-1`: the credits' old card came back after the new one.) It shows only where the film
  changes its picture, so it is counted per switch against the changes each side had.

What it does not see: anything smaller than about a third of a tile, a change that stays (a texture
that arrives: that is a step, not a flash), a flash while the tile's picture moves fast, and whether a
flash is the title's own (a lamp, a camera's flash): that is what the phases and the pictures are for.
Needs numpy.
"""
from __future__ import annotations

import argparse
import json
import math
import struct
import sys
import zlib
from dataclasses import dataclass, field
from pathlib import Path

import numpy as np

HEADER = struct.Struct("<4sIQQQIIIIIQ4x")
assert HEADER.size == 64
NO_AB = 0xFFFFFFFF
NO_WORLD = 0xFFFFFFFFFFFFFFFF
BACK, BROKEN = 1, 2
# A flicker: so many frames apart from both neighbours, of so many in a row.
FLICKER_OF, FLICKER_IN = 3, 6


@dataclass
class Frame:
    frame: int
    ms: int
    world_frame: int
    width: int
    height: int
    bits: int
    phase: int
    flags: int
    world_ms: int
    at: int  # where its pixels begin in the file


def frames_of(path: Path) -> list[Frame]:
    """The headers of the stream, in order. A record cut short at the end (the title was closed) is left out."""
    out = []
    size = path.stat().st_size
    with open(path, "rb") as f:
        at = 0
        while at + HEADER.size <= size:
            f.seek(at)
            magic, length, frame, ms, world_frame, w, h, bits, phase, flags, world_ms = HEADER.unpack(f.read(HEADER.size))
            if magic != b"VFR1" or length < HEADER.size or w == 0 or h == 0:
                raise SystemExit(f"{path}: no frame header at byte {at}")
            pixels = at + length
            if pixels + w * h * 3 > size:
                break
            out.append(Frame(frame, ms, world_frame, w, h, bits, phase, flags, world_ms, pixels))
            at = pixels + w * h * 3
    return out


class Stream:
    def __init__(self, folder: Path):
        self.folder = folder
        self.path = folder / "dense.vfr" if folder.is_dir() else folder
        self.frames = frames_of(self.path)
        about = self.path.with_name("dense.json")
        self.about = json.loads(about.read_text(encoding="utf-8")) if about.is_file() else {}
        self.switches: list[str] = list(self.about.get("ab_switches", []))
        self.div = int(self.about.get("div", 4))
        self.data = np.memmap(self.path, dtype=np.uint8, mode="r") if self.frames else None

    def picture(self, i: int) -> np.ndarray:
        """Frame number i of the stream as [height, width, 3] bytes."""
        f = self.frames[i]
        return np.asarray(self.data[f.at:f.at + f.width * f.height * 3]).reshape(f.height, f.width, 3)

    def close(self):
        if self.data is not None:
            mapped, self.data = self.data, None
            mapped._mmap.close()


def tile_features(picture: np.ndarray, tile: int) -> np.ndarray:
    """[tiles down, tiles across, 3]: the mean brightness and two colour differences of each tile.

    A tile cut by the right or the bottom edge is the mean of what there is of it."""
    h, w, _ = picture.shape
    rows = np.arange(0, h, tile)
    cols = np.arange(0, w, tile)
    sums = np.add.reduceat(np.add.reduceat(picture.astype(np.uint32), rows, axis=0), cols, axis=1).astype(np.float32)
    counts = (np.diff(np.append(rows, h))[:, None] * np.diff(np.append(cols, w))[None, :]).astype(np.float32)
    rgb = sums / counts[:, :, None]
    y = 0.299 * rgb[:, :, 0] + 0.587 * rgb[:, :, 1] + 0.114 * rgb[:, :, 2]
    return np.stack([y, 0.564 * (rgb[:, :, 2] - y), 0.713 * (rgb[:, :, 0] - y)], axis=2)


def dist(a: np.ndarray, b: np.ndarray) -> np.ndarray:
    """How far two tiles' features lie apart: the largest of the three differences."""
    return np.abs(a - b).max(axis=-1)


@dataclass
class Event:
    kind: str            # "flash", "flicker" or "after cut"
    i: int               # index in the stream of its first frame
    d: int               # frames it lasts
    tiles: np.ndarray    # [n, 2] (row, column)
    jumps: np.ndarray    # [n] how far each tile lay from where it came back to
    brighter: float      # mean change of brightness of its tiles (negative: darker)
    colour: float        # mean change of the colour differences
    share: float         # of all tiles
    at_cut: bool = False
    moving: bool = False
    grid: float = 0.0
    cluster: int = -1
    info: dict = field(default_factory=dict)

    @property
    def n(self) -> int:
        return len(self.tiles)

    @property
    def jump(self) -> float:
        return float(self.jumps.mean())

    @property
    def score(self) -> float:
        return self.jump * math.sqrt(self.n)

    @property
    def plain(self) -> bool:
        """Neither at a cut nor a thing moving across."""
        return self.kind != "after cut" and not self.at_cut and not self.moving

    @property
    def name(self) -> str:
        return self.kind + (" at a cut" if self.at_cut and self.kind != "after cut" else "") + (", moving" if self.moving else "")


def cuts_of(feat: np.ndarray, frames: np.ndarray, cut_jump: float, cut_share: float) -> np.ndarray:
    """Per frame i: whether most of the screen jumps from frame i-1 to it (a cut, or a flash of all of it)."""
    n = len(feat)
    out = np.zeros(n, dtype=bool)
    if n > 1:
        moved = (dist(feat[1:], feat[:-1]) >= cut_jump).reshape(n - 1, -1).mean(axis=1)
        out[1:] = (moved >= cut_share) & (np.diff(frames) == 1)
    return out


def find(feat: np.ndarray, frames: np.ndarray, jump=6.0, back=2.0, steady=2.5, ratio=1 / 3, longest=3,
         cut_jump=10.0, cut_share=0.5) -> list[Event]:
    """The findings in `feat` ([frames, down, across, 3]) whose frames carry the numbers `frames`."""
    n = len(feat)
    if n == 0:
        return []
    total = feat.shape[1] * feat.shape[2]
    cut = cuts_of(feat, frames, cut_jump, cut_share)

    def made(kind, i, d, hit, far, change):
        tiles = np.argwhere(hit)
        return Event(kind, int(i), int(d), tiles, far[hit], float(change[hit][:, 0].mean()),
                     float(np.abs(change[hit][:, 1:]).max(axis=1).mean()), len(tiles) / total)

    # Flashes: frames i-2 .. i+d+1 must follow each other.
    flashes: list[Event] = []
    for d in range(1, longest + 1):
        for i in range(2, n - d - 1):
            if frames[i + d + 1] - frames[i - 2] != d + 3:
                continue
            before, after = feat[i - 1], feat[i + d]
            base = (before + after) / 2
            far = np.min([dist(feat[i + k], base) for k in range(d)], axis=0)
            hit = far >= jump
            if not hit.any():
                continue
            loose = ratio * far
            hit &= dist(before, after) <= np.maximum(back, loose)
            hit &= dist(feat[i - 2], before) <= np.maximum(steady, loose)
            hit &= dist(after, feat[i + d + 1]) <= np.maximum(steady, loose)
            if hit.any():
                flashes.append(made("flash", i, d, hit, far, np.mean([feat[i + k] - base for k in range(d)], axis=0)))
    # A flash of most of the screen comes back: the jumps into and out of it are no cuts.
    for e in flashes:
        if e.share >= cut_share:
            cut[e.i] = cut[e.i + e.d] = False
    events: list[Event] = []
    for e in flashes:
        # The first frames of a new shot against the old shot's last frame: asked forward only, below.
        if cut[e.i] and e.share < cut_share:
            continue
        e.at_cut = bool(cut[max(0, e.i - 1):e.i + e.d + 2].any())
        events.append(e)

    # Flickers: per frame, tiles apart from both neighbours, which agree; three or more of six frames in a row.
    blip = np.zeros(feat.shape[:3], dtype=bool)
    apart = np.zeros(feat.shape[:3], dtype=np.float32)
    for i in range(1, n - 1):
        if frames[i + 1] - frames[i - 1] != 2 or cut[i] or cut[i + 1]:
            continue
        far = np.minimum(dist(feat[i], feat[i - 1]), dist(feat[i], feat[i + 1]))
        blip[i] = (far >= jump) & (dist(feat[i - 1], feat[i + 1]) <= np.maximum(back, ratio * far))
        apart[i] = far
    taken = np.zeros(feat.shape[:3], dtype=bool)   # blips that already belong to a flicker
    for i in range(1, n - 1):
        window = blip[i:i + FLICKER_IN]
        starts = blip[i] & ~taken[i] & (window.sum(axis=0) >= FLICKER_OF)
        if not starts.any():
            continue
        # Each tile's flicker runs on while another blip follows within the window.
        last = np.full(starts.shape, i)
        k = i + 1
        while k < n and ((k - last <= FLICKER_IN - 1) & starts).any():
            more = starts & blip[k] & (k - last <= FLICKER_IN - 1)
            last[more] = k
            k += 1
        for span in np.unique(last[starts]):
            hit = starts & (last == span)
            where = blip[i:span + 1] & hit[None]
            taken[i:span + 1] |= where
            far = (apart[i:span + 1] * where).sum(axis=0) / np.maximum(where.sum(axis=0), 1)
            base = (feat[i - 1] + feat[i + 1]) / 2
            events.append(made("flicker", i, span - i + 1, hit, far, feat[i] - base))

    # After a cut at frame c (c-1 -> c): the new shot's first d frames against the frames after them.
    seen: dict[int, set] = {}
    for c in np.flatnonzero(cut):
        for d in range(1, longest + 1):
            if c + d + 1 >= n or frames[c + d + 1] - frames[c] != d + 1 or cut[c + 1:c + d + 2].any():
                continue
            after = feat[c + d]
            far = np.min([dist(feat[c + k], after) for k in range(d)], axis=0)
            hit = far >= jump
            hit &= dist(after, feat[c + d + 1]) <= np.maximum(steady, ratio * far)
            # Most of the new shot changing after its first frames is the film (a fade, the exposure), not a tile.
            if not hit.any() or hit.mean() >= cut_share:
                continue
            # Tiles the shorter one has are not the longer one's too.
            mine = seen.setdefault(int(c), set())
            for r, col in np.argwhere(hit):
                if (r, col) in mine:
                    hit[r, col] = False
                else:
                    mine.add((r, col))
            if hit.any():
                e = made("after cut", c, d, hit, far, np.mean([feat[c + k] - after for k in range(d)], axis=0))
                e.at_cut = True
                events.append(e)

    # Moving: a flash most of whose tiles have a flashing neighbour (not of its own) in the frame before or after.
    lit: dict[int, set] = {}
    for e in events:
        if e.kind == "flash" and e.share < cut_share:
            for k in range(e.i, e.i + e.d):
                lit.setdefault(k, set()).update(map(tuple, e.tiles))
    for e in events:
        if e.kind != "flash" or e.share >= cut_share:
            continue
        own = set(map(tuple, e.tiles))
        around = (lit.get(e.i - 1, set()) | lit.get(e.i + e.d, set())) - own
        beside = sum(1 for r, c in own if any((r + dr, c + dc) in around for dr in (-1, 0, 1) for dc in (-1, 0, 1)))
        e.moving = beside * 2 >= len(own)
    events.sort(key=lambda e: (e.i, e.d, e.kind))
    return events


def grid_score(change: np.ndarray, tile: int, box: tuple[int, int, int, int]) -> float:
    """How much more the edges of `change` (a picture of differences) lie on the tile grid than off it, in `box`
    (left, top, right, bottom in small pixels, a tile wider than the flash on every side): the mean step across grid
    lines over the mean step elsewhere, the larger of across and down. 1: no grid in it."""
    left, top, right, bottom = box
    part = change[top:bottom, left:right].astype(np.float32)
    best = 0.0
    for axis in (0, 1):
        if part.shape[axis] < tile + 2 or part.shape[1 - axis] < 2:
            continue
        steps = np.abs(np.diff(part, axis=axis)).mean(axis=1 - axis)
        first = top if axis == 0 else left
        # The step between pixel p and p+1 crosses a grid line when p+1 is a multiple of the tile.
        on = (np.arange(first + 1, first + 1 + len(steps)) % tile) == 0
        if on.any() and (~on).any():
            best = max(best, float(steps[on].mean() / max(float(steps[~on].mean()), 1e-3)))
    return best


def luma(picture: np.ndarray) -> np.ndarray:
    p = picture.astype(np.float32)
    return 0.299 * p[:, :, 0] + 0.587 * p[:, :, 1] + 0.114 * p[:, :, 2]


def box_of(e: Event, tile: int, width: int, height: int, margin: int = 1) -> tuple[int, int, int, int]:
    top, left = e.tiles.min(axis=0)
    bottom, right = e.tiles.max(axis=0) + 1
    return (int(max(0, (left - margin) * tile)), int(max(0, (top - margin) * tile)),
            int(min(width, (right + margin) * tile)), int(min(height, (bottom + margin) * tile)))


def write_png(path: Path, rgb: np.ndarray):
    h, w, _ = rgb.shape

    def chunk(kind: bytes, data: bytes) -> bytes:
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

    raw = np.concatenate([np.zeros((h, 1), dtype=np.uint8), rgb.reshape(h, w * 3)], axis=1).tobytes()
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                     + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b""))


def outline(picture: np.ndarray, box: tuple[int, int, int, int], colour=(255, 0, 255)) -> np.ndarray:
    out = picture.copy()
    left, top, right, bottom = box
    right, bottom = min(right, out.shape[1]) - 1, min(bottom, out.shape[0]) - 1
    out[top, left:right + 1] = colour
    out[bottom, left:right + 1] = colour
    out[top:bottom + 1, left] = colour
    out[top:bottom + 1, right] = colour
    return out


def strip(stream: Stream, e: Event, tile: int) -> tuple[np.ndarray, np.ndarray]:
    """The pictures around a finding side by side (before, its frames, after, the change four times as strong
    with the finding's box), and the change itself (brightness of its first frame less what it came back to)."""
    first = e.i
    last = e.i + min(e.d, 4) - 1
    shown = ([] if e.kind == "after cut" else [first - 1]) + list(range(first, last + 1)) + [last + 1]
    shown = [k for k in shown if 0 <= k < len(stream.frames)]
    pictures = [stream.picture(k) for k in shown]
    flash = stream.picture(first).astype(np.float32)
    if e.kind == "after cut":
        base = stream.picture(min(first + e.d, len(stream.frames) - 1)).astype(np.float32)
    elif e.kind == "flicker":
        base = (stream.picture(first - 1).astype(np.float32) + stream.picture(first + 1).astype(np.float32)) / 2
    else:
        base = (stream.picture(first - 1).astype(np.float32) + stream.picture(first + e.d).astype(np.float32)) / 2
    change = flash - base
    f = stream.frames[first]
    box = box_of(e, tile, f.width, f.height)
    loud = np.clip(128 + 4 * change, 0, 255).astype(np.uint8)
    gap = np.full((f.height, 4, 3), 40, dtype=np.uint8)
    parts = []
    for p in pictures:
        parts += [p, gap]
    parts.append(outline(loud, box))
    return np.concatenate(parts, axis=1), luma(flash) - luma(base)


def bits_text(bits: int, switches: list[str]) -> str:
    if bits == NO_AB:
        return "-"
    on = [s.replace("VICTORY_", "") for n, s in enumerate(switches) if bits >> n & 1]
    return " | ".join(on) if on else "(all off)"


def picture_apart(a: np.ndarray, b: np.ndarray) -> float:
    """How far two frames' tile features lie apart, over the whole picture: the mean of the differences."""
    return float(np.abs(a - b).mean())


@dataclass
class Moment:
    """A run of `d` frames from stream index `i` that shows a picture of another moment: unlike the frame before
    and the frame after (which agree), and close to a frame `other` stream indexes away."""
    i: int
    d: int
    apart: float
    other: int
    near: float


def changes_of(feat: np.ndarray, step: float = 6.0, still: float = 3.0, stays: int = 4) -> list[int]:
    """Stream indexes where the film changes its picture and keeps the new one (a cut, a card that follows another):
    a step of `step` or more over the whole picture, after two frames that agree, and still as far `stays` frames
    later. A change and the frames out of place right after it count once."""
    out: list[int] = []
    for i in range(2, len(feat) - stays):
        if (picture_apart(feat[i], feat[i - 1]) >= step and picture_apart(feat[i - 1], feat[i - 2]) < still
                and picture_apart(feat[i + stays], feat[i - 1]) >= step and not (out and i - out[-1] <= 2 * stays)):
            out.append(i)
    return out


def out_of_place(feat: np.ndarray, frames: np.ndarray, step: float = 6.0, longest: int = 3, reach: int = 600,
                 ratio: float = 0.25) -> list[Moment]:
    """Runs of 1 to `longest` frames that show a picture of another moment: each lies `step` or more from the frame
    before and the frame after, which agree with each other (within a third of that), and the run's first frame lies
    within `ratio` of that from some frame up to `reach` frames away. A frame of another moment, not a flash of
    light: the old picture coming back after a change of the film, or the next one shown early. Frames that are
    missing in between are not bridged."""
    found: list[Moment] = []
    taken = np.zeros(len(feat), dtype=bool)
    for d in range(1, longest + 1):
        for i in range(1, len(feat) - d):
            if taken[i:i + d].any() or frames[i + d] - frames[i - 1] != d + 1:
                continue
            before, after = feat[i - 1], feat[i + d]
            apart = min(min(picture_apart(feat[k], before), picture_apart(feat[k], after)) for k in range(i, i + d))
            if apart < step or picture_apart(before, after) > apart / 3:
                continue
            lo, hi = max(0, i - reach), min(len(feat), i + d + reach)
            candidates = [j for j in range(lo, hi) if not i - 1 <= j <= i + d]
            if not candidates:
                continue
            near, j = min((picture_apart(feat[i], feat[j]), j) for j in candidates)
            if near > ratio * apart:
                continue
            taken[i:i + d] = True
            found.append(Moment(i, d, apart, j - i, near))
    found.sort(key=lambda m: m.i)
    return found


def moments_report(stream: Stream, feat: np.ndarray, counts: np.ndarray, near: int, lines=print) -> dict:
    """The frames of another moment, and per switch: how many of the film's changes (the only place they show) fell in
    its on-phases and how many of the moments, with the binomial chance of so many on if the switch had nothing to do
    with them."""
    frames = stream.frames
    numbers = np.array([f.frame for f in frames], dtype=np.int64)
    moments = out_of_place(feat, numbers)
    changes = changes_of(feat)
    # One event: moments within `near` frames of each other (a change, the old picture back, the new again).
    events: list[list[Moment]] = []
    for m in moments:
        if events and m.i - events[-1][-1].i <= near:
            events[-1].append(m)
        else:
            events.append([m])
    lines("")
    lines(f"frames of another moment (out of place): {len(moments)} runs in {len(events)} events; {len(changes)} changes of the film")
    for m in moments:
        f = frames[m.i]
        mark = "" if counts[m.i] else "  [phase settling or after a broken stretch]"
        lines(f"  frame {f.frame:>6} ({seconds_of(f):7.2f} s) x{m.d}: {m.apart:5.1f} from both neighbours, {m.near:4.1f} from frame "
              f"{frames[m.i + m.other].frame} ({m.other:+d}); phase {'' if f.bits == NO_AB else f.phase}  {bits_text(f.bits, stream.switches)}{mark}")
    result = {"moments": [{"frame": frames[m.i].frame, "frames": m.d, "apart": round(m.apart, 1), "other": frames[m.i + m.other].frame,
                           "near": round(m.near, 2), "bits": None if frames[m.i].bits == NO_AB else frames[m.i].bits,
                           "counts": bool(counts[m.i])} for m in moments],
              "changes": [frames[i].frame for i in changes]}
    if stream.switches and frames and frames[0].bits != NO_AB:
        counted_changes = [i for i in changes if counts[i]]
        counted_events = [e[0].i for e in events if counts[e[0].i]]
        lines("")
        lines(f"{'switch':45} | changes: {'on':>4} {'off':>4} | events: {'on':>4} {'off':>4} | {'per change on':>13} {'off':>5} | chance")
        table = []
        for n, switch in enumerate(stream.switches):
            c_on = sum(1 for i in counted_changes if frames[i].bits >> n & 1)
            c_off = len(counted_changes) - c_on
            e_on = sum(1 for i in counted_events if frames[i].bits >> n & 1)
            e_off = len(counted_events) - e_on
            share = c_on / max(1, c_on + c_off)
            chance = binomial_tail(e_on, e_on + e_off, share) if e_on + e_off else 1.0
            lines(f"{switch.replace('VICTORY_', '')[:45]:45} |          {c_on:>4} {c_off:>4} |         {e_on:>4} {e_off:>4} | "
                  f"{e_on / max(1, c_on):>13.2f} {e_off / max(1, c_off):>5.2f} | {chance:.4f}")
            table.append({"switch": switch, "changes_on": c_on, "changes_off": c_off, "events_on": e_on, "events_off": e_off,
                          "chance": round(chance, 5)})
        by: dict[int, list[int]] = {}
        for i in counted_changes:
            by.setdefault(frames[i].bits, [0, 0])[0] += 1
        for i in counted_events:
            by.setdefault(frames[i].bits, [0, 0])[1] += 1
        lines("by set of switches on: changes, events")
        for b, (c, e) in sorted(by.items()):
            lines(f"  {b:>3} {c:>4} {e:>4}  {bits_text(b, stream.switches)}")
        lines("(chance: of so many events or more falling in the switch's on-phases if the switch had nothing to do with them, "
              "given the changes each side had)")
        result["switches"] = table
    return result


def binomial_tail(k: int, n: int, p: float) -> float:
    """The chance of k or more of n falling where each falls with chance p."""
    return sum(math.comb(n, j) * p ** j * (1 - p) ** (n - j) for j in range(k, n + 1))


def analyse(stream: Stream, tile: int, settle: float, near: int, **thresholds):
    """Features of every frame, the findings, and for each frame whether it counts for the A/B (its phase's first
    `settle` seconds over, not broken on purpose, not within `near` frames after such a frame)."""
    frames = stream.frames
    feat = np.stack([tile_features(stream.picture(i), tile) for i in range(len(frames))]) if frames else np.zeros((0, 1, 1, 3))
    numbers = np.array([f.frame for f in frames], dtype=np.int64)
    events = find(feat, numbers, **thresholds)
    began: dict[int, int] = {}
    for f in frames:
        began.setdefault(f.phase, f.ms)
    first_phase = frames[0].phase if frames else 0
    counts = np.ones(len(frames), dtype=bool)
    since_broken = 10 ** 9
    for i, f in enumerate(frames):
        since_broken = 0 if f.flags & BROKEN else since_broken + 1
        settled = f.bits == NO_AB or f.phase == first_phase or f.ms - began[f.phase] >= settle * 1000
        counts[i] = settled and since_broken > near
    return feat, events, counts


def clusters_of(events: list[Event], frames: list[Frame], near: int) -> int:
    """Numbers the findings' clusters (findings whose first frames lie within `near` frames of each other, in one
    A/B phase); how many."""
    last, number = None, -1
    for e in sorted(events, key=lambda e: e.i):
        f = frames[e.i]
        if last is None or f.frame - last[0] > near or f.phase != last[1]:
            number += 1
        e.cluster = number
        last = (f.frame, f.phase)
    return number + 1


def seconds_of(f: Frame) -> float:
    return (f.ms - f.world_ms) / 1000 if f.world_ms != NO_WORLD else f.ms / 1000


def report(stream: Stream, events: list[Event], counts: np.ndarray, tile: int, out: Path | None, top: int, near: int,
           min_tiles: int, lines=print, square: float = 2.5):
    frames = stream.frames
    if not frames:
        lines("no frame in the stream")
        return {}
    scale = stream.div
    gaps = sum(1 for a, b in zip(frames, frames[1:]) if b.frame != a.frame + 1)
    lines(f"{stream.path}: {len(frames)} frames of {frames[0].width}x{frames[0].height}, frames {frames[0].frame}-{frames[-1].frame} "
          f"({seconds_of(frames[0]):.1f}-{seconds_of(frames[-1]):.1f} s of the world), {gaps} places where frames are missing, "
          f"tiles of {tile} ({tile * scale} of the full picture)")
    broken = [i for i, f in enumerate(frames) if f.flags & BROKEN]
    events = [e for e in events if e.n >= min_tiles]
    for e in events:
        f = frames[e.i]
        box = box_of(e, tile, f.width, f.height, margin=0)
        last = min(e.i + e.d, len(frames))
        e.info = {
            "frame": f.frame, "second": round(seconds_of(f), 2), "frames": e.d, "kind": e.name,
            "tiles": e.n, "jump": round(e.jump, 1), "largest": round(float(e.jumps.max()), 1), "brighter": round(e.brighter, 1),
            "colour": round(e.colour, 1), "share": round(e.share, 3), "box": [v * scale for v in box],
            "phase": f.phase if f.bits != NO_AB else None, "bits": f.bits if f.bits != NO_AB else None,
            "on": bits_text(f.bits, stream.switches), "counts": bool(counts[e.i:last].all()),
            "broken": bool(any(frames[k].flags & BROKEN for k in range(e.i, last))), "plain": e.plain, "score": round(e.score, 1),
        }
    if out is not None:
        out.mkdir(parents=True, exist_ok=True)
    pictures = {}
    for e in events:
        picture, change = strip(stream, e, tile)
        f = frames[e.i]
        e.grid = grid_score(change, tile, box_of(e, tile, f.width, f.height))
        e.info["grid"] = round(e.grid, 2)
        e.info["square"] = bool(e.grid >= square)
        pictures[id(e)] = picture if len(events) <= 4 * top else None
    strongest = sorted(events, key=lambda e: -e.score)[:top]
    for e in sorted((e for e in events if e.grid >= square), key=lambda e: -e.score)[:top]:
        if not any(e is s for s in strongest):
            strongest.append(e)
    for e in strongest:
        if out is not None:
            f = frames[e.i]
            name = f"flash-{f.frame:06d}-{e.d}{ {'after cut': 'c', 'flicker': 'f'}.get(e.kind, '') }.png"
            picture = pictures[id(e)]
            write_png(out / name, picture if picture is not None else strip(stream, e, tile)[0])
            e.info["picture"] = name
    del pictures
    clusters_of(events, frames, near)
    lines("")
    lines(f"{'frame':>7} {'s':>7} {'n':>2} {'kind':24} {'tiles':>5} {'jump':>5} {'max':>5} {'light':>6} {'col':>5} {'grid':>5}  "
          f"{'box in the full picture':24} {'phase':>5}  switches on")
    for e in sorted(strongest, key=lambda e: e.i):
        v = e.info
        box = "{},{}-{},{}".format(*v["box"])
        mark = "" if v["counts"] else ("  [broken on purpose]" if v["broken"] else "  [phase settling or after a broken stretch]")
        lines(f"{v['frame']:>7} {v['second']:>7.2f} {v['frames']:>2} {v['kind']:24} {v['tiles']:>5} {v['jump']:>5.1f} {v['largest']:>5.1f} "
              f"{v['brighter']:>+6.1f} {v['colour']:>5.1f} {v.get('grid', 0):>5.2f}  {box:24} {'' if v['phase'] is None else v['phase']:>5}  {v['on']}{mark}")
    if len(events) > len(strongest):
        lines(f"(and {len(events) - len(strongest)} weaker ones: flashes.json has all)")

    # What was broken on purpose: was it found?
    result = {"frames": len(frames), "events": [e.info for e in events]}
    if broken:
        stretches = []
        for i in broken:
            if stretches and i - stretches[-1][1] <= 1:
                stretches[-1][1] = i
            else:
                stretches.append([i, i])
        quiet = [e for e in events if e.info["counts"]]
        rate = 1000 * len(quiet) / max(1, int(counts.sum()))
        lines("")
        lines(f"broken on purpose ({len(broken)} frames in {len(stretches)} stretches; elsewhere {rate:.1f} findings per 1000 frames):")
        found_all = []
        for a, b in stretches:
            # A flash may show up to `near` frames after the stretch (what was written wrongly is read later).
            hits = [e for e in events if a - 1 <= e.i <= b + near]
            found_all.append(bool(hits))
            best = max(hits, key=lambda e: e.score, default=None)
            span = b + near - a + 2
            lines(f"  frames {frames[a].frame}-{frames[b].frame} ({seconds_of(frames[a]):.2f}-{seconds_of(frames[b]):.2f} s): "
                  + (f"{len(hits)} findings in {span} frames ({1000 * len(hits) / span:.0f} per 1000), the strongest at frame "
                     f"{best.info['frame']}: {best.n} tiles, jump {best.jump:.1f}" if best else "nothing found"))
        result["broken"] = {"stretches": len(stretches), "found": sum(found_all)}

    # Per switch, on against off: clusters of findings in frames that count.
    counted = [e for e in events if e.info["counts"]]
    plain = [e for e in counted if e.plain]
    squares = [e for e in plain if e.grid >= square]
    lines("")
    lines(f"in the {int(counts.sum())} frames that count (of {len(frames)}): {len(plain)} plain findings (flashes and flickers, not at a cut, "
          f"not moving) in {len({e.cluster for e in plain})} clusters, {len(squares)} of them square (grid {square} or more) in "
          f"{len({e.cluster for e in squares})} clusters; {len(counted)} findings of every kind in {len({e.cluster for e in counted})} clusters")
    if stream.switches and frames[0].bits != NO_AB:
        bits = np.array([f.bits for f in frames], dtype=np.int64)
        table = []
        lines("")
        lines(f"{'switch':28} {'frames on':>9} {'off':>7} | plain: {'on':>4} {'off':>4} {'/1000 on':>8} {'off':>6} {'chance':>6} | "
              f"square: {'on':>4} {'off':>4} {'/1000 on':>8} {'off':>6} {'chance':>6} | every kind: {'on':>4} {'off':>4} {'chance':>6}")
        for n, switch in enumerate(stream.switches):
            on = (bits >> n & 1).astype(bool)
            frames_on, frames_off = int((counts & on).sum()), int((counts & ~on).sum())
            row = {"switch": switch, "frames_on": frames_on, "frames_off": frames_off}
            cells = []
            for name, group in (("plain", plain), ("square", squares), ("all", counted)):
                where: dict[int, bool] = {}
                for e in group:
                    where.setdefault(e.cluster, bool(frames[e.i].bits >> n & 1))
                k_on = sum(where.values())
                k_off = len(where) - k_on
                share = frames_on / max(1, frames_on + frames_off)
                chance = binomial_tail(k_on, k_on + k_off, share) if k_on + k_off else 1.0
                row[name] = {"on": k_on, "off": k_off, "chance": round(chance, 4)}
                rates = "" if name == "all" else f" {1000 * k_on / max(1, frames_on):>8.2f} {1000 * k_off / max(1, frames_off):>6.2f}"
                cells.append(f"{k_on:>4} {k_off:>4}{rates} {chance:>6.3f}")
            lines(f"{switch.replace('VICTORY_', '')[:28]:28} {frames_on:>9} {frames_off:>7} |        {cells[0]} |         {cells[1]} |             {cells[2]}")
            table.append(row)
        lines("(counted are clusters; chance: of so many or more of them falling in the switch's on-phases if the switch had nothing to do with them)")
        result["switches"] = table
        by_bits: dict[int, list[int]] = {}
        for i, f in enumerate(frames):
            if counts[i]:
                by_bits.setdefault(f.bits, [0, 0, 0, 0])[0] += 1
        seen: set[tuple[int, int, int]] = set()
        for e in counted:
            b = frames[e.i].bits
            by_bits.setdefault(b, [0, 0, 0, 0])
            for column, wanted in ((1, e.plain), (2, e.plain and e.grid >= square), (3, True)):
                if wanted and (b, e.cluster, column) not in seen:
                    seen.add((b, e.cluster, column))
                    by_bits[b][column] += 1
        lines("")
        lines("by set of switches on: frames that count, clusters of plain findings, of square ones, of every kind")
        for b, (n_frames, n_plain, n_square, n_all) in sorted(by_bits.items()):
            lines(f"  {b:>3} {n_frames:>6} {n_plain:>4} {n_square:>4} {n_all:>4}  {bits_text(b, stream.switches)}")
        result["by_bits"] = {str(b): v for b, v in sorted(by_bits.items())}
    if out is not None:
        (out / "flashes.json").write_text(json.dumps(result, indent=1), encoding="utf-8")
        lines("")
        lines(f"pictures and flashes.json in {out}")
    return result


def by_number(stream: Stream) -> dict[int, int]:
    return {f.frame: i for i, f in enumerate(stream.frames)}


def save_frames(stream: Stream, text: str, out: Path):
    first, _, last = text.partition("-")
    index = by_number(stream)
    out.mkdir(parents=True, exist_ok=True)
    for number in range(int(first), int(last or first) + 1):
        if number in index:
            write_png(out / f"frame-{number:06d}.png", stream.picture(index[number]))
            print(out / f"frame-{number:06d}.png")


def save_sheet(stream: Stream, text: str, out: Path, across: int = 6):
    span, _, step = text.partition(":")
    first, _, last = span.partition("-")
    index = by_number(stream)
    picked = [index[n] for n in range(int(first), int(last) + 1, int(step or 1)) if n in index]
    if not picked:
        raise SystemExit("none of those frames is in the stream")
    small = [stream.picture(i)[::2, ::2] for i in picked]
    h, w, _ = small[0].shape
    rows = -(-len(small) // across)
    sheet = np.zeros((rows * h, across * w, 3), dtype=np.uint8)
    for n, p in enumerate(small):
        sheet[n // across * h:n // across * h + h, n % across * w:n % across * w + w] = p[:h, :w]
    out.mkdir(parents=True, exist_ok=True)
    name = out / f"sheet-{first}-{last}-{step or 1}.png"
    write_png(name, sheet)
    print(name, "frames", [stream.frames[i].frame for i in picked])


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("folder", help="the capture folder (with dense.vfr), or the stream itself")
    parser.add_argument("--out", help="where pictures and flashes.json go (default: <folder>/flashes)")
    parser.add_argument("--tile", type=int, default=12, help="small pixels a side of a tile (12: 48 of 1920x1080)")
    parser.add_argument("--jump", type=float, default=6.0, help="how far a tile's mean has to jump (of 255)")
    parser.add_argument("--back", type=float, default=2.0, help="how near before and after have to be")
    parser.add_argument("--steady", type=float, default=2.5, help="how still the frames before and after have to be")
    parser.add_argument("--longest", type=int, default=3, help="frames a flash lasts at most")
    parser.add_argument("--min-tiles", type=int, default=1, help="tiles a finding has at least")
    parser.add_argument("--settle", type=float, default=1.5, help="seconds of each A/B phase left out at its beginning")
    parser.add_argument("--near", type=int, default=20, help="frames within which findings are one cluster")
    parser.add_argument("--top", type=int, default=40, help="how many of the strongest are listed and saved")
    parser.add_argument("--square", type=float, default=2.5, help="the grid figure from which a finding counts as square")
    parser.add_argument("--frames", metavar="FROM-TO", help="save those frames as PNG files and stop")
    parser.add_argument("--sheet", metavar="FROM-TO:STEP", help="save a sheet of those frames at half size and stop")
    args = parser.parse_args()
    stream = Stream(Path(args.folder))
    out = Path(args.out) if args.out else stream.path.parent / "flashes"
    if args.frames:
        save_frames(stream, args.frames, out)
        return 0
    if args.sheet:
        save_sheet(stream, args.sheet, out)
        return 0
    feat, events, counts = analyse(stream, args.tile, args.settle, args.near, jump=args.jump, back=args.back, steady=args.steady,
                                   longest=args.longest)
    result = report(stream, events, counts, args.tile, out, args.top, args.near, args.min_tiles, square=args.square)
    if stream.frames:
        result["out_of_place"] = moments_report(stream, feat, counts, args.near)
        (out / "flashes.json").write_text(json.dumps(result, indent=1), encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
