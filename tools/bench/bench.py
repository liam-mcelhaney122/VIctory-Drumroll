#!/usr/bin/env python3
"""Unattended benchmark harness for the runtime.

    python tools/bench/bench.py run --label baseline
    python tools/bench/bench.py run --label try1 --exe target/release/victory.exe --env VICTORY_FILL_WORKERS=4
    python tools/bench/bench.py summarize <run.log>
    python tools/bench/bench.py compare <result.json> <result.json> ...

`run` starts the title from the installed runtime folder (saves, caches and the game path are
taken from there), presses Enter/A once the start screen is up (the diagnostics build's
VICTORY_ENTER_ON_FILE switch), waits until the world is drawn, lets streaming settle, samples the
runtime's own per-frame lines plus the process's memory from outside, closes the title and writes
`result.json` and `summary.txt` next to the run log.

The saves and settings are copied before the run and put back after it, so every run starts from
the same save and the user's progress is never changed by a benchmark.

Only one title can run at a time (it needs most of the machine); the harness takes the launcher's
own lock and refuses to start while another `victory.exe` is alive.

Needs the `diagnostics` feature in the runtime (the default of Setup.cmd) and Windows.
Standard library only.
"""
from __future__ import annotations

import argparse
import ctypes
import ctypes.wintypes as wt
import datetime as dt
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import threading
import time
from pathlib import Path

ANSI = re.compile(r"\x1b\[[0-9;]*m")
STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?)Z\s+(\w+)\s+([\w:]+):\s?(.*)$")

# One pattern per runtime line we read; every group is a float unless named in INTS.
PATTERNS = {
    "driver_background": re.compile(
        r"driver background threads: (?P<driver_bg_threads>\d+) threads, (?P<driver_bg_ms>[\d.]+) ms CPU per frame"
    ),
    "frame": re.compile(
        r"^(?P<fps>[\d.]+) fps, (?P<frame_ms>[\d.]+) ms/frame \((?P<prepare_ms>[\d.]+) preparing: "
        r"copies (?P<copies_ms>[\d.]+) ms (?P<copies_mb>[\d.]+) MB, textures (?P<textures_ms>[\d.]+) ms "
        r"(?P<textures_mb>[\d.]+) MB; (?P<gpu_ms>[\d.]+) on the GPU; (?P<copy_back_ms>[\d.]+) copying back "
        r"(?P<copy_back_mb>[\d.]+) MB\), (?P<draws>\d+) draws/frame, dropped (?P<dropped>\d+) without a host "
        r"pipeline \((?P<pipelines_being_made>\d+) being made\)"
    ),
    "console_traps": re.compile(r"console instruction traps per frame: (?P<console_traps>[\d.]+)"),
    "frame_tail": re.compile(r"cpu (?P<cpu_pct>[\d.]+)% gpu (?P<gpu_pct>[\d.]+)% busy ram (?P<ram_mb>\d+) MB"),
    "frame_textures": re.compile(
        r"textures picked by index: (?P<tex_uploaded>\d+) uploaded so far \((?P<tex_uploaded_mb>\d+) MB\), "
        r"(?P<tex_waiting>\d+) waiting"
    ),
    "memory": re.compile(
        r"^memory: (?P<private_mb>\d+) MB private \((?P<resident_mb>\d+) MB of it in memory; the PC has "
        r"(?P<pc_free_mb>\d+) MB free and (?P<commit_left_mb>\d+) MB left to commit\); host copies of title "
        r"memory: (?P<host_copies>\d+) alive (?P<host_copies_mb>\d+) MB"
    ),
    "memory_host_textures": re.compile(r"host textures: (?P<host_textures>\d+) alive (?P<host_textures_mb>\d+) MB"),
    "video": re.compile(
        r"the card's own: budget (?P<vram_budget_mb>\d+) MB, in use (?P<vram_used_mb>\d+) MB.*?the PC's shared "
        r"with the card: budget (?P<shared_budget_mb>\d+) MB, in use (?P<shared_used_mb>\d+) MB"
    ),
    "account": re.compile(r"the process ran (?P<cpu_user_ms>\d+) ms user \+ (?P<cpu_kernel_ms>\d+) ms kernel on all threads"),
    "copies": re.compile(
        r"^copies per frame: (?P<submissions>[\d.]+) submissions; (?P<title_copies>\d+) title copies "
        r"(?P<title_copies_mb>[\d.]+) MB; (?P<refreshes>\d+) refreshes (?P<refreshes_mb>[\d.]+) MB.*?"
        r"(?P<page_faults>\d+) page faults; (?P<watches>\d+) watches (?P<watches_ms>[\d.]+) ms, "
        r"(?P<watched_mb>[\d.]+) MB checked"
    ),
    "recording": re.compile(
        r"^recording per frame \((?P<frames>\d+) frames\): (?P<list_calls>\d+) list calls "
        r"(?P<list_calls_ms>[\d.]+) ms"
    ),
    "recording_guards": re.compile(r"guards (?P<guards_ms>[\d.]+) ms"),
    "title_textures": re.compile(
        r"^memory of textures: (?P<title_tex_no_copy>\d+) title textures have no host copy yet "
        r"\((?P<title_tex_no_copy_mb>\d+) MB of title memory\)"
    ),
    "own_alloc": re.compile(r"our own allocations: (?P<own_alloc_mb>\d+) MB in (?P<own_alloc_blocks>\d+) blocks"),
    "host_lists": re.compile(r"^memory, what holds it: (?P<host_lists>\d+) host lists alive"),
    "lists_never_reset": re.compile(r"host lists never reset since they were made: (?P<lists_never_reset>\d+)"),
    "snapshots": re.compile(r"snapshot buffers kept: (?P<snapshots_kept>\d+) reserving (?P<snapshots_kept_mb>\d+) MB"),
    "relay": re.compile(
        r"that thread waited (?P<relay_wait_card_ms>[\d.]+) ms for the card with nothing to land and "
        r"(?P<relay_fetch_ms>[\d.]+) ms for fetches"
    ),
    # The fast line's lines (avatarmanz/VIctory-7900XTX): the relay's whole landing time, the landing's
    # parts, the thread that prepares submissions, the card's own stamps and the list translators.
    "relay_landing": re.compile(r"and was (?P<relay_landing_ms>[\d.]+) ms landing in all"),
    "landing": re.compile(
        r"^landing per frame \(VICTORY_LAND=\d+, (?P<land_threads>\d+) threads\): which pieces to fetch "
        r"(?P<land_find_ms>[\d.]+) ms.*?merging what was fetched (?P<land_merge_fetched_ms>[\d.]+) ms.*?"
        r"merging the others (?P<land_merge_others_ms>[\d.]+) ms"
    ),
    "landed": re.compile(
        r"^landed per frame: (?P<land_pieces>\d+) pieces, (?P<land_pieces_new>\d+) with a new byte; of their "
        r"\d+ pages of 4 KiB \d+ with a new byte \((?P<land_new_mb>[\d.]+) MB\)"
    ),
    "prepare_thread": re.compile(
        r"^submissions prepared by a thread of ours, per frame \(VICTORY_ASYNC_SUBMIT\): (?P<prep_submissions>[\d.]+) "
        r"in [\d.]+ presents.*?that thread worked (?P<prep_thread_ms>[\d.]+) ms; threads of the title waited "
        r"(?P<prep_wait_room_ms>[\d.]+) ms for room in the line, (?P<prep_wait_present_ms>[\d.]+) ms at presents"
    ),
    "card_stamps": re.compile(
        r"^the card's own stamps per frame: (?P<card_submissions>[\d.]+) submissions, working "
        r"(?P<card_working_ms>[\d.]+) ms, idle between them (?P<card_idle_between_ms>[\d.]+) ms"
    ),
    "thin": re.compile(
        r"^list calls translated by threads of ours per frame \(VICTORY_THIN\): (?P<thin_calls>\d+) in "
        r"(?P<thin_ms>[\d.]+) ms"
    ),
    "title_pages": re.compile(
        r"^title physical pages: (?P<title_pages_mb>\d+) MB allocated, (?P<title_pages_committed_mb>\d+) MB of "
        r"them committed .*?, (?P<title_pages_freed_mb>\d+) MB of those freed by the title and still held; "
        r"(?P<title_views>\d+) views show (?P<title_views_mb>\d+) MB"
    ),
    "map_title_heaps": re.compile(
        r"the title's heaps \(private, console addresses\) (?P<map_heaps_mb>\d+) MB \((?P<map_heaps_resident_mb>\d+) MB in memory\)"
    ),
    "map_title_views": re.compile(
        r"views of the title's pages \(mapped, console addresses\) (?P<map_views_mb>\d+) MB "
        r"\((?P<map_views_resident_mb>\d+) MB in memory\)"
    ),
    "map_title_pool": re.compile(
        r"the title's page pool \(mapped, 1 GB and more\) (?P<map_pool_mb>\d+) MB \((?P<map_pool_resident_mb>\d+) MB in memory\)"
    ),
    "host_pipelines": re.compile(
        r"^host pipelines: (?P<host_pipelines>\d+) alive .*?made since the start: (?P<pipelines_early>\d+) early "
        r"from the last runs' list \((?P<pipelines_early_used>\d+) of them asked for"
    ),
    "card_clock": re.compile(
        r"the card's clock per frame: nothing of ours queued (?P<card_idle_ms>[\d.]+) ms \(the card about "
        r"(?P<card_busy_pct>\d+)% busy"
    ),
}

# Which message prefix (after the module path) each pattern is searched in.
ANYWHERE = ("frame_tail", "frame_textures", "memory_host_textures", "video", "account",
            "recording_guards", "own_alloc", "relay", "card_clock", "map_title_heaps", "map_title_views",
            "map_title_pool", "lists_never_reset", "snapshots", "driver_background", "console_traps", "relay_landing")


def clean(line: str) -> str:
    return ANSI.sub("", line.rstrip("\r\n"))


def parse_time(text: str) -> float:
    # The runtime logs UTC with microseconds.
    if "." in text:
        head, frac = text.split(".")
        frac = (frac + "000000")[:6]
        text = f"{head}.{frac}"
        fmt = "%Y-%m-%dT%H:%M:%S.%f"
    else:
        fmt = "%Y-%m-%dT%H:%M:%S"
    return dt.datetime.strptime(text, fmt).replace(tzinfo=dt.timezone.utc).timestamp()


def parse_line(line: str):
    """Returns (unix time, {field: float}) for a line that carries numbers we track, else None."""
    m = STAMP.match(clean(line))
    if not m:
        return None
    when, _level, _module, message = m.groups()
    fields = {}
    for name, pattern in PATTERNS.items():
        hit = pattern.search(message) if name in ANYWHERE else pattern.match(message)
        if hit:
            fields.update({k: float(v) for k, v in hit.groupdict().items()})
    if not fields:
        return None
    return parse_time(when), fields


def read_log(path: Path):
    rows = []
    with open(path, "r", encoding="utf-8", errors="replace") as f:
        for line in f:
            row = parse_line(line)
            if row:
                rows.append(row)
    return rows


def stats(values):
    values = sorted(values)
    if not values:
        return None
    n = len(values)

    def pct(p):
        return values[min(n - 1, int(round(p * (n - 1))))]

    return {
        "n": n,
        "mean": round(statistics.fmean(values), 3),
        "median": round(pct(0.5), 3),
        "p95": round(pct(0.95), 3),
        "min": round(values[0], 3),
        "max": round(values[-1], 3),
    }


def summarize_rows(rows, start=None, end=None, min_draws=0):
    """Statistics of every tracked field over the rows inside [start, end].

    `min_draws` drops frame lines of menus and loading screens when no window is given."""
    series: dict[str, list[float]] = {}
    in_world = start is not None
    for when, fields in rows:
        if start is not None and when < start:
            continue
        if end is not None and when > end:
            continue
        if "draws" in fields and start is None:
            in_world = fields["draws"] >= min_draws
        if not in_world:
            continue
        for key, value in fields.items():
            series.setdefault(key, []).append(value)
    if "list_calls_ms" in series and "list_calls" in series and len(series["list_calls_ms"]) == len(series["list_calls"]):
        series["list_call_us"] = [
            1000.0 * ms / calls for ms, calls in zip(series["list_calls_ms"], series["list_calls"]) if calls >= 500]
    if "frame_ms" in series and "draws" in series and len(series["frame_ms"]) == len(series["draws"]):
        series["frame_ms_per_1000_draws"] = [
            1000.0 * ms / max(1.0, d) for ms, d in zip(series["frame_ms"], series["draws"]) if d >= 200]
    out = {key: stats(vals) for key, vals in sorted(series.items())}
    if "frame_ms" in series:
        mean_ms = statistics.fmean(series["frame_ms"])
        out["_headline"] = {
            "frame_lines": len(series["frame_ms"]),
            "mean_frame_ms": round(mean_ms, 2),
            "fps_from_mean_frame_ms": round(1000.0 / mean_ms, 3) if mean_ms else None,
        }
    return out


HEADLINE = [
    ("frame_ms", "ms per frame"),
    ("fps", "fps (runtime's own line)"),
    ("prepare_ms", "  preparing"),
    ("copies_ms", "    copies to the card, ms"),
    ("copies_mb", "    copies to the card, MB"),
    ("textures_ms", "    textures, ms"),
    ("gpu_ms", "  on the GPU, ms"),
    ("copy_back_ms", "  copying back, ms"),
    ("copy_back_mb", "  copying back, MB"),
    ("frame_ms_per_1000_draws", "ms per frame per 1000 draws"),
    ("draws", "draws per frame"),
    ("dropped", "draws dropped (no host pipeline)"),
    ("cpu_user_ms", "CPU user ms per frame, all threads"),
    ("cpu_kernel_ms", "CPU kernel ms per frame, all threads"),
    ("driver_bg_ms", "driver background threads CPU ms per frame"),
    ("list_calls_ms", "list calls ms per frame, all threads"),
    ("thin_ms", "list calls translated by our threads, ms per frame"),
    ("prep_thread_ms", "preparing thread's work, ms per frame"),
    ("prep_wait_room_ms", "  title waited for room in its line, ms"),
    ("prep_wait_present_ms", "  title waited at presents, ms"),
    ("card_working_ms", "card working (its own stamps), ms per frame"),
    ("card_idle_between_ms", "card idle between submissions, ms per frame"),
    ("relay_landing_ms", "landing in all (relay thread), ms per frame"),
    ("land_new_mb", "  landed pages with a new byte, MB per frame"),
    ("list_call_us", "microseconds per list call"),
    ("console_traps", "console instruction traps per frame"),
    ("watches_ms", "write-watch ms per frame"),
    ("watched_mb", "MB of refresh ranges checked per frame (not the kernel walk: see port conditions watch_kib_walked)"),
    ("page_faults", "page faults per frame"),
    ("guards_ms", "guards ms per frame"),
    ("relay_wait_card_ms", "copy-back thread waiting for the card, ms"),
    ("relay_fetch_ms", "copy-back thread fetching pieces, ms"),
    ("card_busy_pct", "card busy % (runtime's count)"),
    ("gpu_pct", "GPU busy % (system)"),
    ("cpu_pct", "CPU busy % (system)"),
    ("private_mb", "RAM: private (commit) MB"),
    ("resident_mb", "RAM: resident (working set) MB"),
    ("commit_left_mb", "RAM: left to commit on the PC, MB"),
    ("host_copies_mb", "RAM: host copies of title memory, MB"),
    ("own_alloc_mb", "RAM: runtime's own allocations, MB"),
    ("host_pipelines", "host pipeline objects alive (driver code)"),
    ("pipelines_early", "host pipelines made early"),
    ("pipelines_early_used", "  of them asked for by this run"),
    ("host_lists", "RAM: host command lists alive"),
    ("lists_never_reset", "RAM: host lists never reset"),
    ("snapshots_kept_mb", "RAM: snapshot buffers kept, MB"),
    ("title_tex_no_copy_mb", "RAM: title textures with no host copy, MB"),
    ("title_pages_committed_mb", "RAM: title physical pages committed (charge), MB"),
    ("title_pages_freed_mb", "RAM: of them freed by the title, still held, MB"),
    ("map_heaps_mb", "RAM: title heaps committed (map), MB"),
    ("map_heaps_resident_mb", "RAM: title heaps resident (map), MB"),
    ("map_views_mb", "RAM: title page views committed (map), MB"),
    ("map_views_resident_mb", "RAM: title page views resident (map), MB"),
    ("map_pool_mb", "RAM: title page pool committed (map), MB"),
    ("map_pool_resident_mb", "RAM: title page pool resident (map), MB"),
    ("vram_used_mb", "VRAM: card memory in use, MB"),
    ("vram_budget_mb", "VRAM: card budget, MB"),
    ("shared_used_mb", "VRAM: spilled into shared system memory, MB"),
    ("host_textures_mb", "VRAM: host textures alive, MB"),
    ("tex_waiting", "texture queue slots (not textures missing)"),
    ("ext_private_mb", "outside view: private bytes MB"),
    ("ext_working_set_mb", "outside view: working set MB"),
    ("ext_sys_commit_mb", "outside view: system commit MB"),
    ("ext_nvidia_used_mb", "outside view: nvidia-smi memory used MB"),
]


def render(summary: dict, title: str) -> str:
    lines = [title, "", f"{'metric':46} {'mean':>10} {'median':>10} {'p95':>10} {'min':>10} {'max':>10} {'n':>4}"]
    for key, label in HEADLINE:
        s = summary.get(key)
        if not s:
            continue
        lines.append(
            f"{label:46} {s['mean']:>10.1f} {s['median']:>10.1f} {s['p95']:>10.1f} {s['min']:>10.1f} {s['max']:>10.1f} {s['n']:>4}"
        )
    head = summary.get("_headline")
    if head:
        lines += ["", f"headline: {head['mean_frame_ms']} ms/frame = {head['fps_from_mean_frame_ms']} fps "
                      f"over {head['frame_lines']} frame lines"]
    return "\n".join(lines)


# ---------------------------------------------------------------------------------------------
# Windows plumbing (process memory, system commit, the launcher lock, closing the title's window)
# ---------------------------------------------------------------------------------------------

if os.name == "nt":
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    psapi = ctypes.WinDLL("psapi", use_last_error=True)
    user32 = ctypes.WinDLL("user32", use_last_error=True)

    class PROCESS_MEMORY_COUNTERS_EX(ctypes.Structure):
        _fields_ = [
            ("cb", wt.DWORD), ("PageFaultCount", wt.DWORD),
            ("PeakWorkingSetSize", ctypes.c_size_t), ("WorkingSetSize", ctypes.c_size_t),
            ("QuotaPeakPagedPoolUsage", ctypes.c_size_t), ("QuotaPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t), ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
            ("PagefileUsage", ctypes.c_size_t), ("PeakPagefileUsage", ctypes.c_size_t),
            ("PrivateUsage", ctypes.c_size_t),
        ]

    class PERFORMANCE_INFORMATION(ctypes.Structure):
        _fields_ = [
            ("cb", wt.DWORD), ("CommitTotal", ctypes.c_size_t), ("CommitLimit", ctypes.c_size_t),
            ("CommitPeak", ctypes.c_size_t), ("PhysicalTotal", ctypes.c_size_t),
            ("PhysicalAvailable", ctypes.c_size_t), ("SystemCache", ctypes.c_size_t),
            ("KernelTotal", ctypes.c_size_t), ("KernelPaged", ctypes.c_size_t),
            ("KernelNonpaged", ctypes.c_size_t), ("PageSize", ctypes.c_size_t),
            ("HandleCount", wt.DWORD), ("ProcessCount", wt.DWORD), ("ThreadCount", wt.DWORD),
        ]

    kernel32.OpenProcess.restype = wt.HANDLE
    kernel32.OpenProcess.argtypes = [wt.DWORD, wt.BOOL, wt.DWORD]
    kernel32.CreateFileW.restype = wt.HANDLE
    kernel32.CreateFileW.argtypes = [wt.LPCWSTR, wt.DWORD, wt.DWORD, ctypes.c_void_p, wt.DWORD, wt.DWORD, wt.HANDLE]
    kernel32.CloseHandle.argtypes = [wt.HANDLE]
    psapi.GetProcessMemoryInfo.argtypes = [wt.HANDLE, ctypes.c_void_p, wt.DWORD]
    psapi.GetPerformanceInfo.argtypes = [ctypes.c_void_p, wt.DWORD]


def process_memory(pid: int):
    PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
    handle = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
    if not handle:
        return None
    try:
        counters = PROCESS_MEMORY_COUNTERS_EX()
        counters.cb = ctypes.sizeof(counters)
        if not psapi.GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb):
            return None
        return {
            "ext_private_mb": counters.PrivateUsage / 2**20,
            "ext_working_set_mb": counters.WorkingSetSize / 2**20,
            "ext_peak_working_set_mb": counters.PeakWorkingSetSize / 2**20,
            "ext_peak_pagefile_mb": counters.PeakPagefileUsage / 2**20,
        }
    finally:
        kernel32.CloseHandle(handle)


def system_memory():
    info = PERFORMANCE_INFORMATION()
    info.cb = ctypes.sizeof(info)
    if not psapi.GetPerformanceInfo(ctypes.byref(info), info.cb):
        return {}
    page = info.PageSize
    return {
        "ext_sys_commit_mb": info.CommitTotal * page / 2**20,
        "ext_sys_commit_limit_mb": info.CommitLimit * page / 2**20,
        "ext_sys_available_mb": info.PhysicalAvailable * page / 2**20,
    }


def nvidia_used_mb():
    try:
        out = subprocess.run(
            ["nvidia-smi", "--query-gpu=memory.used,utilization.gpu", "--format=csv,noheader,nounits"],
            capture_output=True, text=True, timeout=5, creationflags=0x08000000,
        ).stdout.strip().splitlines()[0]
        used, util = (float(x) for x in out.split(","))
        return {"ext_nvidia_used_mb": used, "ext_nvidia_util_pct": util}
    except Exception:
        return {}


def victory_pids():
    out = subprocess.run(["tasklist", "/FI", "IMAGENAME eq victory.exe", "/FO", "CSV", "/NH"],
                         capture_output=True, text=True, creationflags=0x08000000).stdout
    pids = []
    for line in out.splitlines():
        parts = [p.strip('"') for p in line.split('","')]
        if len(parts) > 1 and parts[0].lower().startswith("victory.exe"):
            pids.append(int(parts[1]))
    return pids


def hold_launcher_lock(path: Path):
    """The launcher's own exclusion: `state/launcher.lock` opened with no sharing."""
    GENERIC_WRITE, OPEN_ALWAYS = 0x40000000, 4
    handle = kernel32.CreateFileW(str(path), GENERIC_WRITE, 0, None, OPEN_ALWAYS, 0x80, None)
    if handle in (None, wt.HANDLE(-1).value):
        raise SystemExit(f"cannot take {path}: another runtime session (or Setup) holds it")
    return handle


def close_windows_of(pid: int) -> int:
    WM_CLOSE = 0x0010
    found = []

    @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def each(hwnd, _):
        owner = wt.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid and user32.IsWindowVisible(hwnd):
            found.append(hwnd)
        return True

    user32.EnumWindows(each, 0)
    for hwnd in found:
        user32.PostMessageW(hwnd, WM_CLOSE, 0, 0)
    return len(found)


def windows_of(pid: int):
    found = []

    @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def each(hwnd, _):
        owner = wt.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid and user32.IsWindowVisible(hwnd):
            found.append(hwnd)
        return True

    user32.EnumWindows(each, 0)
    return found


def write_png(path: Path, width: int, height: int, rgb: bytes):
    import struct
    import zlib

    def chunk(kind: bytes, data: bytes) -> bytes:
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

    stride = width * 3
    raw = b"".join(b"\x00" + rgb[y * stride:(y + 1) * stride] for y in range(height))
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
                     + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b""))


def shot(pid: int, path: Path, seconds: float = 5.0) -> bool:
    """A picture of the title's window as the compositor has it, whatever lies over it on the desktop.

    In a thread of its own: False if it did not come in time (a window that does not answer) or failed."""
    done = []

    def work():
        try:
            done.append(screenshot(pid, path, window=True))
        except Exception as error:  # a picture is a convenience
            done.append(error)

    thread = threading.Thread(target=work, daemon=True)
    thread.start()
    thread.join(seconds)
    return bool(done) and done[0] is not None and not isinstance(done[0], Exception)


def screenshot(pid: int, path: Path, max_width: int = 1280, window: bool = False):
    """What the title's window shows on the desktop right now, scaled down, as a PNG.

    Read back from the screen, so the window has to be visible (an unattended machine); with
    `window` asked of the compositor instead (PrintWindow, the client area as it is rendered), which
    another window lying over it does not change. The screen is the fallback if that fails.
    Returns the mean brightness (0-255) so a black screen can be told without opening the file."""
    gdi32 = ctypes.WinDLL("gdi32", use_last_error=True)
    for name, res, argt in (
        ("GetDC", wt.HDC, [wt.HWND]), ("ReleaseDC", ctypes.c_int, [wt.HWND, wt.HDC]),
    ):
        getattr(user32, name).restype, getattr(user32, name).argtypes = res, argt
    gdi32.CreateCompatibleDC.restype, gdi32.CreateCompatibleDC.argtypes = wt.HDC, [wt.HDC]
    gdi32.CreateCompatibleBitmap.restype, gdi32.CreateCompatibleBitmap.argtypes = wt.HBITMAP, [wt.HDC, ctypes.c_int, ctypes.c_int]
    gdi32.SelectObject.restype, gdi32.SelectObject.argtypes = wt.HGDIOBJ, [wt.HDC, wt.HGDIOBJ]
    gdi32.BitBlt.argtypes = [wt.HDC, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, wt.HDC, ctypes.c_int, ctypes.c_int, wt.DWORD]
    gdi32.GetDIBits.argtypes = [wt.HDC, wt.HBITMAP, wt.UINT, wt.UINT, ctypes.c_void_p, ctypes.c_void_p, wt.UINT]
    gdi32.DeleteObject.argtypes = [wt.HGDIOBJ]
    gdi32.DeleteDC.argtypes = [wt.HDC]

    best, area = None, 0
    for hwnd in windows_of(pid):
        rect = wt.RECT()
        user32.GetClientRect(hwnd, ctypes.byref(rect))
        if rect.right * rect.bottom > area:
            best, area = hwnd, rect.right * rect.bottom
    if not best:
        return None
    rect = wt.RECT()
    user32.GetClientRect(best, ctypes.byref(rect))
    origin = wt.POINT(0, 0)
    user32.ClientToScreen(best, ctypes.byref(origin))
    width, height = rect.right, rect.bottom
    if width <= 0 or height <= 0:
        return None
    screen = user32.GetDC(None)
    memory = gdi32.CreateCompatibleDC(screen)
    bitmap = gdi32.CreateCompatibleBitmap(screen, width, height)
    old = gdi32.SelectObject(memory, bitmap)
    SRCCOPY, CAPTUREBLT = 0x00CC0020, 0x40000000
    printed = False
    if window:
        user32.PrintWindow.restype, user32.PrintWindow.argtypes = wt.BOOL, [wt.HWND, wt.HDC, wt.UINT]
        printed = bool(user32.PrintWindow(best, memory, 3))  # the client area, with what the card rendered
    if not printed:
        gdi32.BitBlt(memory, 0, 0, width, height, screen, origin.x, origin.y, SRCCOPY | CAPTUREBLT)
    gdi32.SelectObject(memory, old)

    class BITMAPINFOHEADER(ctypes.Structure):
        _fields_ = [("biSize", wt.DWORD), ("biWidth", wt.LONG), ("biHeight", wt.LONG), ("biPlanes", wt.WORD),
                    ("biBitCount", wt.WORD), ("biCompression", wt.DWORD), ("biSizeImage", wt.DWORD),
                    ("biXPelsPerMeter", wt.LONG), ("biYPelsPerMeter", wt.LONG), ("biClrUsed", wt.DWORD),
                    ("biClrImportant", wt.DWORD)]

    header = BITMAPINFOHEADER()
    header.biSize, header.biWidth, header.biHeight = ctypes.sizeof(header), width, -height
    header.biPlanes, header.biBitCount = 1, 32
    pixels = ctypes.create_string_buffer(width * height * 4)
    gdi32.GetDIBits(memory, bitmap, 0, height, pixels, ctypes.byref(header), 0)
    gdi32.DeleteObject(bitmap)
    gdi32.DeleteDC(memory)
    user32.ReleaseDC(None, screen)

    step = max(1, -(-width // max_width))
    data = pixels.raw
    out_w, out_h = len(range(0, width, step)), len(range(0, height, step))
    rgb = bytearray(out_w * out_h * 3)
    at = 0
    total = 0
    for y in range(0, height, step):
        row = data[y * width * 4:(y + 1) * width * 4]
        for x in range(0, width, step):
            b, g, r = row[x * 4], row[x * 4 + 1], row[x * 4 + 2]
            rgb[at], rgb[at + 1], rgb[at + 2] = r, g, b
            total += r + g + b
            at += 3
    write_png(path, out_w, out_h, bytes(rgb))
    return round(total / max(1, len(rgb)), 1)


def bring_to_front(pid: int) -> bool:
    """Makes the title's largest window the foreground window; returns whether it now is.

    Windows refuses SetForegroundWindow from a background process unless input was just
    received, so an Alt key is tapped around the call."""
    best, area = None, 0
    for hwnd in windows_of(pid):
        rect = wt.RECT()
        user32.GetClientRect(hwnd, ctypes.byref(rect))
        if rect.right * rect.bottom > area:
            best, area = hwnd, rect.right * rect.bottom
    if not best:
        return False
    VK_MENU, KEYUP = 0x12, 0x0002
    user32.keybd_event(VK_MENU, 0, 0, 0)
    user32.SetForegroundWindow(best)
    user32.keybd_event(VK_MENU, 0, KEYUP, 0)
    time.sleep(0.2)
    return is_foreground(pid)


def is_foreground(pid: int) -> bool:
    owner = wt.DWORD()
    user32.GetWindowThreadProcessId(user32.GetForegroundWindow(), ctypes.byref(owner))
    return owner.value == pid


def copy_tree(src: Path, dst: Path):
    if dst.exists():
        shutil.rmtree(dst)
    if src.exists():
        shutil.copytree(src, dst)


# ---------------------------------------------------------------------------------------------
# run
# ---------------------------------------------------------------------------------------------

def run(args) -> int:
    install = Path(args.runtime_dir).resolve()
    exe = Path(args.exe).resolve() if args.exe else install / "victory.exe"
    game = Path(args.game) if args.game else Path((install / "game-path.txt").read_text(encoding="utf-8").strip())
    state, cache = install / "state", install / "cache"
    for needed in (exe, game, state, cache):
        if not needed.exists():
            raise SystemExit(f"missing: {needed}")
    if victory_pids():
        raise SystemExit("a victory.exe is already running; close it first")

    stamp = dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    out = Path(args.out_root or (install / "bench")) / f"{stamp}-{args.label}"
    out.mkdir(parents=True, exist_ok=False)
    log_path = out / "run.log"
    signal_path = out / "enter.signal"

    env = dict(os.environ)
    env.update({
        "VICTORY_DATA_DIR": str(state),
        "VICTORY_CACHE_DIR": str(cache),
        "VICTORY_ENTER_ON_FILE": str(signal_path),
    })
    env.setdefault("VICTORY_DEBUG_HUD", "1")  # as the launcher sets it
    extra_env = {}
    # The launcher's own settings file, read the way the launcher reads it; --env wins over it.
    settings_file = None if args.no_settings else Path(args.settings) if args.settings else install / "launch-settings.txt"
    if settings_file and settings_file.is_file():
        for line in settings_file.read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            key, _, value = line.partition("=")
            key, value = key.strip(), value.strip()
            if re.fullmatch(r"VICTORY_[A-Z0-9_]+", key) and key not in ("VICTORY_DATA_DIR", "VICTORY_CACHE_DIR"):
                extra_env[key] = value
                env[key] = value
    for pair in args.env or []:
        key, _, value = pair.partition("=")
        extra_env[key] = value
        if value == "":
            env.pop(key, None)
        else:
            env[key] = value
    # A run saves its pipeline library where it loaded it from. A binary that is not the
    # installed one must not do that to the installed cache (2026-11-28: a staged binary's run
    # replaced the installed library), so it has to name a warmed cache of its own.
    run_cache = env.get("VICTORY_CACHE_DIR")
    if exe != (install / "victory.exe").resolve() and (not run_cache or Path(run_cache).resolve() == cache.resolve()):
        out.rmdir()
        raise SystemExit(
            "this run of a staged binary would load and save the installed cache: "
            "give it a warmed cache of its own with --env VICTORY_CACHE_DIR=<folder>"
        )

    lock = hold_launcher_lock(state / "launcher.lock")
    title_dirs = [d for d in state.iterdir() if d.is_dir()]
    kept = out / "state-before"
    if not args.keep_saves:
        for d in title_dirs:
            for part in ("saves", "storage"):
                copy_tree(d / part, kept / d.name / part)

    command = [str(exe), "run", str(game), "--execute", "--console", args.console, "--unimplemented", "trap"]
    meta = {
        "label": args.label, "started": stamp, "exe": str(exe), "exe_bytes": exe.stat().st_size,
        "exe_mtime": dt.datetime.fromtimestamp(exe.stat().st_mtime).isoformat(timespec="seconds"),
        "console": args.console, "env": extra_env, "command": command[1:],
        "settle_s": args.settle, "sample_s": args.sample, "note": args.note,
    }
    print(f"[bench] {args.label}: {exe}")
    print(f"[bench] log {log_path}")

    samples = []          # (unix time, {ext_*: MB})
    phase = {"name": "boot", "since": time.time()}
    t0 = time.time()
    with open(log_path, "wb") as log_file:
        log_file.write(f"Runtime {exe}\nGame {game}\n".encode())
        log_file.flush()
        process = subprocess.Popen(command, cwd=str(install), env=env, stdin=subprocess.DEVNULL,
                                   stdout=log_file, stderr=subprocess.STDOUT, creationflags=0x08000000)
    stop_sampling = threading.Event()
    next_shot = 0.0

    def sampler():
        while not stop_sampling.wait(2.0):
            mem = process_memory(process.pid)
            if mem is None:
                continue
            mem.update(system_memory())
            samples.append((time.time(), mem))

    threading.Thread(target=sampler, daemon=True).start()

    rows = []
    presses = 0
    last_press = 0.0
    edge_gpu = []          # nvidia-smi at the start and end of the sample
    stack_job = None
    in_world_at = sample_from = sample_to = None
    pressed_at = None
    outcome = "ok"
    last_frame = None
    offset = 0
    try:
        while True:
            time.sleep(1.0)
            now = time.time()
            if process.poll() is not None:
                outcome = f"the title exited early with code {process.returncode} in phase {phase['name']}"
                break
            with open(log_path, "r", encoding="utf-8", errors="replace") as f:
                f.seek(offset)
                chunk = f.read()
                offset = f.tell()
            for line in chunk.splitlines():
                row = parse_line(line)
                if not row:
                    continue
                rows.append(row)
                if "draws" in row[1]:
                    last_frame = row
            elapsed = now - t0
            if args.shots and phase["name"] in ("settling", "sampling") and now >= next_shot:
                next_shot = now + args.shots
                if not shot(process.pid, out / f"shot-{int(elapsed):03d}.png"):
                    print("[bench] a picture of the window did not come: no more are taken")
                    args.shots = 0.0
            if pressed_at is None:
                # The start screen draws a dozen things at the display's rate; earlier screens fewer.
                menu_ready = (last_frame is not None and last_frame[1]["fps"] >= 20
                              and args.menu_draws <= last_frame[1]["draws"] < args.inworld_draws
                              and elapsed >= args.enter_after)
                if menu_ready or elapsed >= args.enter_after + 45:
                    if not args.background:
                        meta["foreground_at_press"] = bring_to_front(process.pid)
                    signal_path.write_text("go", encoding="utf-8")
                    pressed_at = last_press = now
                    presses = 1
                    phase = {"name": "loading", "since": now}
                    print(f"[bench] +{elapsed:5.0f}s pressed Enter/A")
            elif in_world_at is None:
                if last_frame is not None and last_frame[0] >= pressed_at and last_frame[1]["draws"] >= args.inworld_draws:
                    in_world_at = now
                    sample_from = now + args.settle
                    sample_to = sample_from + args.sample
                    phase = {"name": "settling", "since": now}
                    if not args.background and not is_foreground(process.pid):
                        bring_to_front(process.pid)
                    print(f"[bench] +{elapsed:5.0f}s in the world ({last_frame[1]['draws']:.0f} draws/frame); "
                          f"settling {args.settle}s")
                elif (presses < 6 and now - last_press > 25 and last_frame is not None
                      and last_frame[0] >= last_press + 10 and last_frame[1]["draws"] >= args.menu_draws
                      and last_frame[1].get("cpu_pct", 100.0) < 8.0):
                    # Still the idle start screen: the press was not taken (a diagnostics build that
                    # re-arms when the file goes away presses again; older builds ignore this).
                    signal_path.unlink(missing_ok=True)
                    time.sleep(0.6)
                    signal_path.write_text("go", encoding="utf-8")
                    presses += 1
                    last_press = time.time()
                    print(f"[bench] +{elapsed:5.0f}s start screen still idle: pressed Enter/A again ({presses})")
                elif now - pressed_at > args.load_timeout:
                    outcome = f"the world was not reached {args.load_timeout}s after the press"
                    break
            elif phase["name"] == "settling" and now >= sample_from:
                phase = {"name": "sampling", "since": now}
                meta["foreground_at_sample"] = is_foreground(process.pid)
                edge_gpu.append(nvidia_used_mb())
                print(f"[bench] +{elapsed:5.0f}s sampling {args.sample}s (foreground: {meta['foreground_at_sample']})")
                if args.stacks:
                    stack_log = open(out / "stacks.stdout.txt", "w", encoding="utf-8")
                    stack_job = subprocess.Popen(
                        [sys.executable, str(Path(__file__).with_name("stacks.py")), "--pid", str(process.pid),
                         "--samples", str(args.stacks), "--interval", "2.5", "--symbols", str(exe.parent),
                         "--out", str(out / "stacks")],
                        stdout=stack_log, stderr=subprocess.STDOUT, creationflags=0x08000000)
                if args.on_sample:
                    hook = args.on_sample.replace("{pid}", str(process.pid)).replace("{out}", str(out))
                    print(f"[bench] hook: {hook}")
                    subprocess.Popen(hook, shell=True, cwd=str(out))
            elif phase["name"] == "sampling" and now >= sample_to:
                edge_gpu.append(nvidia_used_mb())
                if stack_job is not None:
                    try:
                        stack_job.wait(timeout=180)
                    except subprocess.TimeoutExpired:
                        stack_job.kill()
                try:
                    brightness = screenshot(process.pid, out / "world.png")
                    shot(process.pid, out / "world-window.png")
                    meta["screenshot_mean_brightness"] = brightness
                    print(f"[bench] screenshot world.png, mean brightness {brightness}")
                except Exception as error:  # a picture is a convenience, never a failed run
                    print(f"[bench] no screenshot: {error}")
                break
            if elapsed > args.timeout:
                outcome = f"timeout after {args.timeout}s in phase {phase['name']}"
                break
    finally:
        stop_sampling.set()
        if process.poll() is None:
            closed = close_windows_of(process.pid)
            # When the close was posted (UTC), for readers that cut the film there.
            meta["close_posted_utc"] = dt.datetime.now(dt.timezone.utc).isoformat()
            print(f"[bench] close posted to {closed} window(s) at {meta['close_posted_utc']}")
            try:
                process.wait(timeout=45 if closed else 1)
            except subprocess.TimeoutExpired:
                pass
        if process.poll() is None:
            process.kill()
            process.wait(timeout=30)
        for pid in victory_pids():
            subprocess.run(["taskkill", "/F", "/PID", str(pid)], capture_output=True, creationflags=0x08000000)
        time.sleep(1.0)
        if not args.keep_saves:
            for d in title_dirs:
                for part in ("saves", "storage"):
                    if (kept / d.name / part).exists():
                        copy_tree(kept / d.name / part, d / part)
        kernel32.CloseHandle(lock)

    rows = read_log(log_path)
    to_utc = lambda t: t  # log stamps are UTC unix times already
    summary = {}
    if sample_from is not None:
        summary = summarize_rows(rows, to_utc(sample_from), to_utc(sample_to))
        ext: dict[str, list[float]] = {}
        for when, mem in samples:
            if sample_from <= when <= sample_to:
                for key, value in mem.items():
                    ext.setdefault(key, []).append(value)
        for reading in edge_gpu:
            for key, value in reading.items():
                ext.setdefault(key, []).append(value)
        summary.update({key: stats(vals) for key, vals in ext.items()})
    peak = {}
    for _when, mem in samples:
        for key, value in mem.items():
            peak[key] = max(peak.get(key, 0.0), value)
    result = {
        "meta": meta, "outcome": outcome, "exit_code": process.returncode,
        "presses": presses,
        "seconds": {
            "to_press": round(pressed_at - t0, 1) if pressed_at else None,
            "press_to_world": round(in_world_at - pressed_at, 1) if in_world_at else None,
            "total": round(time.time() - t0, 1),
        },
        "whole_run_peaks_mb": {k: round(v) for k, v in sorted(peak.items())},
        "sample": summary,
    }
    (out / "result.json").write_text(json.dumps(result, indent=1), encoding="utf-8")
    text = render(summary, f"{args.label}  ({outcome})  exe {exe}  env {extra_env}  console {args.console}")
    text += f"\n\nwhole-run peaks (MB): {result['whole_run_peaks_mb']}\nseconds: {result['seconds']}\n"
    (out / "summary.txt").write_text(text, encoding="utf-8")
    print(text)
    print(f"[bench] result {out / 'result.json'}")
    return 0 if outcome == "ok" else 2


def summarize(args) -> int:
    rows = read_log(Path(args.log))
    summary = summarize_rows(rows, min_draws=args.inworld_draws)
    print(render(summary, f"{args.log} (frame lines with at least {args.inworld_draws} draws)"))
    if args.json:
        Path(args.json).write_text(json.dumps(summary, indent=1), encoding="utf-8")
    return 0


def compare(args) -> int:
    results = [json.loads(Path(p).read_text(encoding="utf-8")) for p in args.results]
    names = [r["meta"]["label"] for r in results]
    width = max(12, *(len(n) + 2 for n in names))
    print(f"{'metric (mean over the sample)':46}" + "".join(f"{n:>{width}}" for n in names))
    for key, label in HEADLINE:
        cells = []
        for r in results:
            s = r["sample"].get(key)
            cells.append(f"{s['mean']:>{width}.1f}" if s else f"{'-':>{width}}")
        if any(c.strip() != "-" for c in cells):
            print(f"{label:46}" + "".join(cells))
    print(f"{'outcome':46}" + "".join(f"{r['outcome'][:width - 2]:>{width}}" for r in results))
    return 0


def main() -> int:
    if os.name == "nt":
        user32.SetProcessDPIAware()  # window rectangles in real pixels for the screenshot
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    default_install = Path(os.environ.get("LOCALAPPDATA", ".")) / "DexNom Runtime"

    r = sub.add_parser("run", help="start the title, measure in the world, close it")
    r.add_argument("--label", required=True)
    r.add_argument("--runtime-dir", default=str(default_install), help="installed runtime folder (state, cache, game-path.txt)")
    r.add_argument("--exe", help="victory.exe to test (default: the installed one)")
    r.add_argument("--game", help="title executable (default: game-path.txt)")
    r.add_argument("--console", default="series-x", choices=["series-x", "series-s"])
    r.add_argument("--env", action="append", metavar="KEY=VALUE", help="extra environment; KEY= removes it")
    r.add_argument("--enter-after", type=float, default=14.0, help="earliest second to press Enter/A")
    r.add_argument("--inworld-draws", type=int, default=1000, help="draws/frame that mean the world is drawn")
    r.add_argument("--menu-draws", type=int, default=8, help="draws/frame the start screen has at least")
    r.add_argument("--settle", type=float, default=45.0, help="seconds to let streaming settle before sampling")
    r.add_argument("--sample", type=float, default=60.0, help="seconds sampled")
    r.add_argument("--load-timeout", type=float, default=420.0)
    r.add_argument("--timeout", type=float, default=900.0)
    r.add_argument("--keep-saves", action="store_true", help="do not put saves and settings back after the run")
    r.add_argument("--out-root", help="where run folders go (default: <runtime-dir>/bench)")
    r.add_argument("--on-sample", help="shell command started when sampling begins; {pid} and {out} are replaced")
    r.add_argument("--stacks", type=int, default=0, metavar="N",
                   help="take N stack samples of every thread during the sample (perturbs frame times)")
    r.add_argument("--background", action="store_true", help="do not bring the title's window to the front")
    r.add_argument("--shots", type=float, default=0.0, metavar="SECONDS",
                   help="a picture of the title's window (shot-<second>.png, whatever lies over it) every so many seconds in the world")
    r.add_argument("--settings", help="settings file to apply (default: <runtime-dir>/launch-settings.txt if present)")
    r.add_argument("--no-settings", action="store_true", help="ignore the install's launch-settings.txt")
    r.add_argument("--note", default="")
    r.set_defaults(func=run)

    s = sub.add_parser("summarize", help="statistics of an existing run log")
    s.add_argument("log")
    s.add_argument("--inworld-draws", type=int, default=1000)
    s.add_argument("--json")
    s.set_defaults(func=summarize)

    c = sub.add_parser("compare", help="side-by-side means of several result.json files")
    c.add_argument("results", nargs="+")
    c.set_defaults(func=compare)

    args = parser.parse_args()
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
