//! Diagnostics: does anything of the title read these ranges of title memory,
//! and which instructions (`VICTORY_READ_SITES=<address>+<length>[,...]`;
//! builds with diagnostics; off unless set).
//!
//! The question it answers decides `VICTORY_CARD_ONLY` (`crate::cardonly`):
//! what shaders write in a range need not be fetched and landed if no CPU code
//! of the title ever reads it.
//!
//! How: for `VICTORY_READ_SITES_FRAMES` frames (40 unless given; one count per
//! window by commas, `10,20,20`, a window past the list taking the last) from
//! each of the times `VICTORY_READ_SITES_AT` gives (seconds after the first present,
//! `150` unless given; several with commas), every committed 4 KiB page of the
//! named ranges that is read-only or read-write gets the guard flag
//! (`PAGE_GUARD`) at the end of each frame. The first access to a page faults
//! once (`STATUS_GUARD_PAGE_VIOLATION`, which says read, write or execute and
//! the address); the system takes the flag off the page as it reports it, so
//! the handler of `crate::watch` (the first in the process) only notes the
//! faulting instruction and the kind of access, and lets the instruction run
//! again: nothing is restored by hand, and an access after the first costs
//! nothing. At the end of the frame the notes are logged, per instruction:
//! how many pages it read or wrote first, as `<module file>+<offset>` (the
//! title's image is the `victory-image-....dll` the log line `image mapped
//! base=... preferred=0x140000000` names).
//!
//! The layer's own copies of title memory (`crate::safecopy`: refreshes,
//! compares, landings) are told apart by the faulting instruction: they are
//! counted as the layer's, not noted, and their pages are guarded again within
//! about a millisecond by a thread of this module, unless the title touched
//! the page since; a title access in that millisecond is missed (the line
//! says how many pages the layer touched first). The pages a landing wrote
//! are guarded again before the title is told that the card is done
//! ([`landed`]). Other code of the runtime
//! (the system calls it implements for the title, say) is noted like the
//! title's, under its own module's name. Reads through the kernel
//! (`ReadProcessMemory`) do not fault but fail on a guarded page, so the
//! diagnostic only arms with `VICTORY_SAFE_COPY` on (the default), where the
//! layer's reads do not go through the kernel.
//!
//! A range may be named by its length alone, `*+<length>`: every host copy
//! (title buffer, window, copy in the card's memory) of exactly that many
//! bytes, wherever it lies when a window begins: for a buffer the title
//! allocates at another address every run. What it stood for is logged at
//! each window.
//!
//! For working out what a reader reads, the window's end also says, per
//! instruction: in how many of the frames it came, on which threads, which
//! pages of each range it touched first (as offsets), and for its first
//! faults ([`PER_SITE`]) the address touched, the sixteen registers and the
//! return addresses above it (unwound from the fault's context).
//!
//! `written` in the list names every title buffer's copy that shaders were
//! ever declared to write (`crate::shadow::written_spans`), as it is when a
//! window begins: the readers of the many small copies the traffic line does
//! not name. It guards far more pages, and frames are slow while it does.
//!
//! Each window also says, for every named range, the title's `Map` calls
//! that handed out memory of it since the start ([`mapped`]): memory the
//! runtime made for a resource (committed, or placed in a heap of ours) is
//! known to the title's CPU through `Map` alone, so one that was never mapped
//! cannot be read by it at any address.
//!
//! Safety: guard flags are set and taken off under the guards' lock of
//! `crate::watch`, so no protection of the watch's is put back stale; the
//! watch reads a protection without the guard flag in the named ranges
//! ([`plain`]), and where a protection it sets takes the flag off (a block
//! made read-only, or opened to a write through another view of its pages)
//! the flag is put back at once, so the page stays watched for the rest of
//! the frame. When the frames are over every guard flag in the ranges is
//! taken off. A guard fault in the ranges outside the frames (a race with the
//! end) is taken and let go. What it cannot help: I/O of the kernel into a
//! guarded page (a file read straight into a named range would fail), and a
//! guard flag the title itself sets in a named range (taken as one of ours).
#![cfg(feature = "diagnostics")]

use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::OnceLock;

use windows_sys::Win32::System::Diagnostics::Debug::CONTEXT;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_READONLY, PAGE_READWRITE, VirtualProtect, VirtualQuery,
};

mod census;

const KERNEL_PAGE: usize = 4096;
/// `STATUS_GUARD_PAGE_VIOLATION`.
const GUARD_FAULT: i32 = 0x8000_0001_u32 as i32;
/// Notes kept per frame; more are counted as lost.
const MOST: usize = 1 << 16;
/// Ranges watched in a window (a note names its range in twelve bits).
const MOST_RANGES: usize = 4095;

/// A named range of title memory.
pub(crate) struct Range {
    start: usize,
    end: usize,
    /// Per page, a bit: touched by the title (not the layer's copies) since
    /// the frame's guards were set.
    title: Box<[AtomicU64]>,
    /// Per page, a bit: its guard was taken by the layer's copies, to be set
    /// again.
    again: Box<[AtomicU64]>,
    /// Per page, for the census (`census`): 0 the title's own bytes, else the
    /// slot of `census::WHOSE` of the landing that wrote it last. Kept over
    /// the window's frames.
    landed: Box<[std::sync::atomic::AtomicU8]>,
    /// Per page, a bit: read first by the title in a frame of the window.
    read_ever: Box<[AtomicU64]>,
}

impl Range {
    fn new(start: usize, end: usize) -> Range {
        let (start, end) = (start / KERNEL_PAGE * KERNEL_PAGE, end.div_ceil(KERNEL_PAGE) * KERNEL_PAGE);
        let words = ((end - start) / KERNEL_PAGE).div_ceil(64);
        let bits = || (0..words).map(|_| AtomicU64::new(0)).collect::<Box<[_]>>();
        let landed = (0..(end - start) / KERNEL_PAGE).map(|_| std::sync::atomic::AtomicU8::new(0)).collect();
        Range { start, end, title: bits(), again: bits(), landed, read_ever: bits() }
    }
}

/// What a window watches, and the notes of the frame.
pub(crate) struct Sites {
    ranges: Vec<Range>,
    /// Two banks of notes (the frame's, and the one being logged): each two
    /// words, the instruction's address and
    /// `kind | range << 2 | page << 14 | thread << 36` (plus one, so that zero
    /// is no note yet). Every window's are the same two ([`banks`]).
    notes: &'static [Box<[AtomicU64]>; 2],
    next: [AtomicUsize; 2],
    bank: AtomicUsize,
    /// Since the frame's guards were set: faults of the layer's copies, notes
    /// lost (more than [`MOST`]), faults while not armed.
    counts: [AtomicU64; 3],
    /// What earlier windows of the run watched: a guard fault there that
    /// comes late is taken too.
    ever: Vec<(usize, usize)>,
}

/// The notes' two banks, made once.
fn banks() -> &'static [Box<[AtomicU64]>; 2] {
    static BANKS: OnceLock<[Box<[AtomicU64]>; 2]> = OnceLock::new();
    BANKS.get_or_init(|| {
        let bank = || (0..2 * MOST).map(|_| AtomicU64::new(0)).collect::<Box<[_]>>();
        [bank(), bank()]
    })
}

impl Sites {
    pub(crate) fn new(ranges: &[(usize, usize)], ever: Vec<(usize, usize)>) -> Sites {
        Sites {
            ranges: ranges.iter().take(MOST_RANGES).map(|&(a, b)| Range::new(a, b)).collect(),
            notes: banks(),
            next: [AtomicUsize::new(0), AtomicUsize::new(0)],
            bank: AtomicUsize::new(0),
            counts: [const { AtomicU64::new(0) }; 3],
            ever,
        }
    }

    fn range_of(&self, at: usize) -> Option<(usize, &Range)> {
        self.ranges.iter().enumerate().find(|(_, r)| r.start <= at && at < r.end)
    }
}

/// What the window watches (none before the first). One is made for each
/// window and never freed: a fault may be looking at it.
static SITES: AtomicPtr<Sites> = AtomicPtr::new(std::ptr::null_mut());

/// Whether the guards are set for the frames asked for.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// What the switch names: ranges of title memory by address, and lengths
/// (`*+<length>`): every host copy of exactly that many bytes.
#[derive(Default, Debug, PartialEq)]
struct Named {
    fixed: Vec<(usize, usize)>,
    lengths: Vec<u64>,
    /// `written`: every host copy shaders were ever declared to write
    /// (`crate::shadow::written_spans`), as it is when a window begins.
    written: bool,
    /// `owned`: the owned graphics buffer past its pool (`crate::ownbuf`),
    /// memory shaders write that the title's memory no longer shows.
    owned: bool,
}

/// `<address>+<length>`, `*+<length>` and `written` items, with commas
/// between.
fn named(text: &str) -> Named {
    let items: Vec<&str> = text.split(',').map(str::trim).filter(|t| !t.is_empty()).collect();
    let written = items.iter().any(|t| t.eq_ignore_ascii_case("written"));
    let owned = items.iter().any(|t| t.eq_ignore_ascii_case("owned"));
    let (by_length, by_address): (Vec<&str>, Vec<&str>) = items
        .into_iter()
        .filter(|t| !t.eq_ignore_ascii_case("written") && !t.eq_ignore_ascii_case("owned"))
        .partition(|t| t.starts_with('*'));
    let mut lengths = Vec::new();
    for item in by_length {
        match item.strip_prefix("*+").and_then(crate::cardonly::number).filter(|&n| n > 0) {
            Some(n) if !lengths.contains(&n) => lengths.push(n),
            Some(_) => {}
            None => tracing::warn!(item, "read sites (VICTORY_READ_SITES): a length not understood (*+<length>, hex with 0x or decimal): left out"),
        }
    }
    Named { fixed: crate::cardonly::parse(&by_address.join(",")), lengths, written, owned }
}

/// `ranges` with the whole pages of `more` (start, bytes) that none of them
/// holds, in address order, what touches or overlaps as one.
fn with_pages_of(ranges: &mut Vec<(usize, usize)>, more: &[(u64, u64)]) {
    let page = |at: usize| at / KERNEL_PAGE * KERNEL_PAGE;
    let mut pages: Vec<(usize, usize)> = more.iter().map(|&(a, n)| (page(a as usize), ((a + n) as usize).div_ceil(KERNEL_PAGE) * KERNEL_PAGE)).collect();
    pages.sort_unstable();
    let mut joined: Vec<(usize, usize)> = Vec::new();
    for (a, b) in pages {
        match joined.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => joined.push((a, b)),
        }
    }
    for (a, b) in joined {
        // What a range named before holds of it is left to that range.
        let mut held: Vec<(usize, usize)> =
            ranges.iter().map(|r| (page(r.0), r.1.div_ceil(KERNEL_PAGE) * KERNEL_PAGE)).filter(|r| r.0 < b && a < r.1).collect();
        held.sort_unstable();
        ranges.extend(crate::cardonly::outside_of(&held, a, b));
    }
}

/// The ranges `named` stands for when the host copies there are lie at
/// `spans` (start, bytes): those named by address, then each copy of a named
/// length that no range before it holds already.
fn resolved(named: &Named, spans: &[(u64, u64)]) -> Vec<(usize, usize)> {
    let mut out = named.fixed.clone();
    let mut found: Vec<(usize, usize)> =
        spans.iter().filter(|s| named.lengths.contains(&s.1)).map(|&(a, n)| (a as usize, (a + n) as usize)).collect();
    found.sort_unstable();
    found.dedup();
    for (a, b) in found {
        if !out.iter().any(|r| r.0 <= a && b <= r.1) {
            out.push((a, b));
        }
    }
    out
}

/// Of 64 KiB pages shown at a second address (`shown`: that address, and the
/// page's address in a named range), the runs that lie in none of `ranges`:
/// where each starts, its bytes, and the named address its first page shows.
fn other_views(ranges: &[(usize, usize)], mut shown: Vec<(usize, usize)>) -> Vec<(usize, usize, usize)> {
    const VIEW_PAGE: usize = 64 << 10;
    shown.sort_unstable();
    shown.dedup_by_key(|s| s.0);
    let mut out: Vec<(usize, usize, usize)> = Vec::new();
    for (other, page) in shown {
        if ranges.iter().any(|r| r.0 <= other && other < r.1) {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.0 + last.1 == other && last.2 + last.1 == page => last.1 += VIEW_PAGE,
            _ => out.push((other, VIEW_PAGE, page)),
        }
    }
    out
}

/// The settings: the times, the frames, what is named.
fn settings() -> Option<&'static (Vec<u64>, Vec<u64>, Named)> {
    static SETTINGS: OnceLock<Option<(Vec<u64>, Vec<u64>, Named)>> = OnceLock::new();
    SETTINGS
        .get_or_init(|| {
            let named = named(&std::env::var("VICTORY_READ_SITES").ok()?);
            if named == Named::default() {
                return None;
            }
            let times = std::env::var("VICTORY_READ_SITES_AT").unwrap_or_else(|_| "150".into());
            let times: Vec<u64> = times.split(',').filter_map(|t| t.trim().parse().ok()).collect();
            let frames = frames_of(std::env::var("VICTORY_READ_SITES_FRAMES").ok().as_deref());
            let said: Vec<String> = named.fixed.iter().map(|&(a, b)| format!("{a:#x}+{:#x}", b - a)).collect();
            let lengths: Vec<String> = named.lengths.iter().map(|n| format!("*+{n:#x}")).collect();
            tracing::warn!(
                ranges = ?said,
                by_length = ?lengths,
                at = ?times,
                frames = ?frames,
                "read sites (VICTORY_READ_SITES): these ranges of title memory get guard pages for the frames asked for"
            );
            if census::on() {
                tracing::warn!(
                    world = std::env::var("VICTORY_READ_SITES_WORLD").is_ok_and(|v| v.trim() == "1"),
                    "read census (VICTORY_READ_SITES_CENSUS): the title's first reads of a page a frame in those ranges are counted by instruction and caller, and by whose bytes the page held"
                );
            }
            Some((times, frames, named))
        })
        .as_ref()
}

/// `VICTORY_READ_SITES_FRAMES`: frames per window, one number for every
/// window or one per window by commas (`10,20,20`; a window past the list
/// takes the last); 40 unless given; at least 1 each. Pure.
fn frames_of(text: Option<&str>) -> Vec<u64> {
    let frames: Vec<u64> = text.unwrap_or("").split(',').filter_map(|f| f.trim().parse::<u64>().ok()).map(|f| f.max(1)).collect();
    if frames.is_empty() { vec![40] } else { frames }
}

/// The frames of window number `window` (from 0) by [`frames_of`]'s list. Pure.
fn frames_for(frames: &[u64], window: usize) -> u64 {
    frames.get(window).or(frames.last()).copied().unwrap_or(40)
}

fn sites() -> Option<&'static Sites> {
    // SAFETY: null, or a `Sites` that [`watch`] leaked.
    unsafe { SITES.load(Acquire).as_ref() }
}

/// `sites` is what faults look at from now on (set while no guard of an
/// earlier one is on).
fn watch(sites: Sites) -> &'static Sites {
    let sites: &'static Sites = Box::leak(Box::new(sites));
    SITES.store(std::ptr::from_ref(sites).cast_mut(), Release);
    sites
}

/// What the title's `Map` handed out, since the start, by address: the bytes,
/// whose memory it is, how often, and the return addresses above the first
/// call. Memory the runtime made for a resource is known to the title's CPU
/// through `Map` alone (its other name for it is the GPU address).
struct Mapped {
    bytes: u64,
    backing: &'static str,
    calls: u64,
    above: [usize; 6],
}
static MAPS: std::sync::Mutex<Option<std::collections::HashMap<usize, Mapped>>> = std::sync::Mutex::new(None);
/// Different addresses kept in [`MAPS`].
const MOST_MAPS: usize = 1 << 16;

/// The title's `Map` of a resource handed out `data` (`bytes` of it, memory
/// that is `backing`). Kept only with the switch set.
pub(crate) fn mapped(data: usize, bytes: u64, backing: &'static str) {
    if settings().is_none() {
        return;
    }
    let mut maps = MAPS.lock().unwrap_or_else(|e| e.into_inner());
    let maps = maps.get_or_insert_with(Default::default);
    if let Some(known) = maps.get_mut(&data) {
        known.calls += 1;
        known.bytes = known.bytes.max(bytes);
        return;
    }
    if maps.len() >= MOST_MAPS {
        return;
    }
    let mut frames = [std::ptr::null_mut(); 6];
    // SAFETY: fills at most `frames.len()` return addresses; skips this
    // function and the method.
    unsafe { windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace(2, frames.len() as u32, frames.as_mut_ptr(), std::ptr::null_mut()) };
    maps.insert(data, Mapped { bytes, backing, calls: 1, above: frames.map(|f| f as usize) });
}

/// For the log: the `Map` calls that handed out memory meeting `[from, to)`.
fn maps_said(from: usize, to: usize) -> String {
    let maps = MAPS.lock().unwrap_or_else(|e| e.into_inner());
    let mut met: Vec<(&usize, &Mapped)> =
        maps.iter().flatten().filter(|(at, m)| **at < to && from < at.saturating_add(m.bytes.max(1) as usize)).collect();
    met.sort_by_key(|(at, _)| **at);
    if met.is_empty() {
        return "never mapped by the title".into();
    }
    let said: Vec<String> = met
        .iter()
        .take(6)
        .map(|(at, m)| {
            let above: Vec<String> = m.above.iter().take_while(|&&a| a != 0).map(|&a| name_of(a)).collect();
            format!("{:#x}+{:#x} ({}) mapped {} times, first from {}", **at, m.bytes, m.backing, m.calls, above.join(" < "))
        })
        .collect();
    format!("{}{}", said.join("; "), if met.len() > 6 { format!("; and {} more", met.len() - 6) } else { String::new() })
}

/// Of pages, each shown at so many addresses: how many are shown at none (no
/// view), one, two to `crate::watch::MANY_VIEWS`, more.
fn views_counted(shown: impl Iterator<Item = usize>) -> [usize; 4] {
    let mut out = [0; 4];
    for n in shown {
        out[match n {
            0 => 0,
            1 => 1,
            n if n <= crate::watch::MANY_VIEWS => 2,
            _ => 3,
        }] += 1;
    }
    out
}

/// A window begins: what the switch names is looked up among the host copies
/// there are now, and said.
fn begin(named: &Named) -> &'static Sites {
    let mut spans: Vec<(u64, u64)> = crate::shadow::spans().into_iter().map(|(start, bytes, _)| (start, bytes)).collect();
    spans.extend(crate::shadow::carded_copies().iter().map(|copy| copy.span()));
    let mut ranges = resolved(named, &spans);
    if named.owned
        && let Some(past) = crate::ownbuf::past_pool()
    {
        tracing::info!("read sites (VICTORY_READ_SITES): the owned buffer past its pool, {:#x}+{:#x} (`owned`)", past.0, past.1 - past.0);
        ranges.push(past);
    }
    let by_length: Vec<String> = ranges[named.fixed.len().min(ranges.len())..].iter().map(|&(a, b)| format!("{a:#x}+{:#x}", b - a)).collect();
    if !named.lengths.is_empty() {
        tracing::info!(
            copies = ?by_length,
            "read sites (VICTORY_READ_SITES): the host copies of the named lengths now (none: no copy of that length exists)"
        );
    }
    let asked = ranges.len();
    // What the Map calls and the views are told of: what was named, and of
    // the copies shaders wrote those of 64 KiB and more (the ones that could
    // be kept on the card alone).
    let mut told: Vec<(usize, usize)> = ranges.clone();
    if named.written {
        let written = crate::shadow::written_spans();
        with_pages_of(&mut ranges, &written);
        told.extend(written.iter().filter(|w| w.1 >= 64 << 10).map(|&(a, n)| (a as usize, (a + n) as usize)));
        told.sort_unstable();
        told.dedup();
        let said: Vec<String> = written.iter().map(|&(a, n)| format!("{a:#x}+{n:#x}")).collect();
        tracing::info!(
            copies = written.len(),
            mb = format_args!("{:.1}", written.iter().map(|w| w.1).sum::<u64>() as f64 / 1e6),
            ranges = ranges.len() - asked,
            "read sites (VICTORY_READ_SITES): every title buffer's copy shaders were ever declared to write, now (`written`): {}",
            said.join(" ")
        );
    }
    for &(a, b) in &told {
        tracing::info!("read sites (VICTORY_READ_SITES), the title's Map calls since the start for {a:#x}+{:#x}: {}", b - a, maps_said(a, b));
        // How far the guards reach: a page shown at more addresses than
        // `shown_elsewhere` tells is guarded at the named one only.
        const VIEW_PAGE: usize = 64 << 10;
        let shown = views_counted((a / VIEW_PAGE * VIEW_PAGE..b).step_by(VIEW_PAGE).map(|page| crate::inplace::pages_of(page).len()));
        tracing::info!(
            "read sites (VICTORY_READ_SITES), the 64 KiB pages of {a:#x}+{:#x}: {} no view of a section (memory of its own), {} shown at this address only, {} shown at 2 to {} addresses (guarded at each), {} shown at more (guarded at this one only)",
            b - a,
            shown[0],
            shown[1],
            shown[2],
            crate::watch::MANY_VIEWS,
            shown[3]
        );
    }
    // The title may show the same pages at other addresses too (a second
    // view of the section): what it reads or writes there touches no page
    // of the named address, so those are watched as ranges of their own.
    let shown: Vec<(usize, usize)> = ranges
        .iter()
        .flat_map(|&(a, b)| crate::inplace::shown_elsewhere(a, b))
        .flat_map(|(page, others)| others.into_iter().map(move |other| (other, page)))
        .collect();
    let others = other_views(&ranges, shown);
    if !others.is_empty() {
        let said: Vec<String> = others.iter().map(|&(at, len, named)| format!("{at:#x}+{len:#x} shows {named:#x}")).collect();
        tracing::info!(
            views = ?said,
            "read sites (VICTORY_READ_SITES): pages of the named ranges are shown at other addresses too; those are guarded as ranges of their own"
        );
        ranges.extend(others.iter().map(|&(at, len, _)| (at, at + len)));
    }
    if ranges.len() > MOST_RANGES {
        tracing::warn!(ranges = ranges.len(), "read sites (VICTORY_READ_SITES): more ranges than a window watches ({MOST_RANGES}); the last are left out");
    }
    let mut ever = Vec::new();
    if let Some(before) = sites() {
        ever.extend(before.ever.iter().copied());
        ever.extend(before.ranges.iter().map(|r| (r.start, r.end)));
        ever.dedup();
    }
    watch(Sites::new(&ranges, ever))
}

/// From the exception handler of `crate::watch`, first: whether the exception
/// is a guard fault in a named range, taken here (the caller goes on with
/// the instruction). Takes no lock and allocates nothing.
pub(crate) fn fault(code: i32, parameters: u32, information: &[usize], instruction: usize, context: *const CONTEXT) -> bool {
    if code != GUARD_FAULT || parameters < 2 {
        return false;
    }
    let Some(sites) = sites() else {
        return false;
    };
    let at = information[1];
    let Some((index, range)) = sites.range_of(at) else {
        // A guard of an earlier window, met late.
        if sites.ever.iter().any(|r| r.0 <= at && at < r.1) {
            sites.counts[2].fetch_add(1, Relaxed);
            return true;
        }
        return false;
    };
    if !ACTIVE.load(Acquire) {
        sites.counts[2].fetch_add(1, Relaxed);
        return true;
    }
    let page = (at - range.start) / KERNEL_PAGE;
    let (word, bit) = (page / 64, 1u64 << (page % 64));
    if crate::safecopy::failing_exit(instruction).is_some() {
        if sites.counts[0].fetch_add(1, Relaxed) % ASKED_EVERY == 0 {
            asked_by(index, information[0], context);
        }
        if range.title[word].load(Relaxed) & bit == 0 {
            range.again[word].fetch_or(bit, Release);
        }
        return true;
    }
    if range.title[word].fetch_or(bit, AcqRel) & bit != 0 {
        return true;
    }
    // 0 read, 1 write, 8 execute.
    let kind = match information[0] {
        0 => 0u64,
        1 => 1,
        _ => 2,
    };
    // (`VICTORY_BUFFER_MAP`: the page's first touch of the frame, for its block.)
    crate::bufmap::touched(instruction, at, kind as u8);
    // A page whose landing `VICTORY_LAND_READ_ONLY` leaves out, or would
    // (`crate::landread`): named.
    if kind < 2 && range.landed[page].load(Relaxed) & LEFT_MARK != 0 {
        // SAFETY: the handler's context of the faulting thread.
        let rsp = if context.is_null() { 0 } else { unsafe { (*context).Rsp as usize } };
        crate::landread::hit(at, instruction, kind == 1, rsp);
    }
    // The census: whose bytes the title reads, and who reads them.
    if census::on() {
        let began = std::time::Instant::now();
        match kind {
            0 => {
                range.read_ever[word].fetch_or(bit, Relaxed);
                census::read(instruction, usize::from(range.landed[page].load(Relaxed) & !LEFT_MARK), began);
            }
            1 => range.landed[page].store(0, Relaxed),
            _ => {}
        }
    }
    // SAFETY: a plain call.
    let thread = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    tell(instruction, at, kind, thread, context);
    // A read of a title buffer by the title's processor (`crate::cardua`'s census).
    if kind == 0 {
        crate::port_classes::processor_read(at);
    }
    let bank = sites.bank.load(Acquire) & 1;
    let i = sites.next[bank].fetch_add(1, Relaxed);
    if i >= MOST {
        sites.counts[1].fetch_add(1, Relaxed);
        return true;
    }
    let notes = &sites.notes[bank];
    notes[2 * i].store(instruction as u64, Relaxed);
    notes[2 * i + 1].store(note_of(kind, index, page, thread) + 1, Release);
    true
}

/// A note's second word (before the one added): the kind in two bits, the
/// range in twelve, the page in twenty-two, the thread in twenty-seven.
fn note_of(kind: u64, range: usize, page: usize, thread: u32) -> u64 {
    kind | (range as u64 & 0xfff) << 2 | (page as u64 & 0x3f_ffff) << 14 | u64::from(thread & 0x7ff_ffff) << 36
}

/// The kind, range, page and thread of [`note_of`].
fn of_note(note: u64) -> (u8, usize, u32, u32) {
    ((note & 3) as u8, ((note >> 2) & 0xfff) as usize, ((note >> 14) & 0x3f_ffff) as u32, (note >> 36) as u32)
}

/// Faults told in full, a window: the first of each instruction, [`PER_SITE`]
/// in all and not more than [`PER_SITE_FRAME`] of one frame.
const DETAILS: usize = 160;
const PER_SITE: usize = 4;
const PER_SITE_FRAME: usize = 2;
/// Return addresses kept above a fault.
const ABOVE: usize = 8;
/// A detail's words: the instruction (written last: zero is none yet), the
/// address touched, `kind | thread << 8 | frame of the window << 40`, the
/// sixteen registers as the context holds them (rax, rcx, rdx, rbx, rsp, rbp,
/// rsi, rdi, r8 to r15), the return addresses.
const DETAIL_WORDS: usize = 3 + 16 + ABOVE;
static DETAIL: [[AtomicU64; DETAIL_WORDS]; DETAILS] = [const { [const { AtomicU64::new(0) }; DETAIL_WORDS] }; DETAILS];
static DETAIL_NEXT: AtomicUsize = AtomicUsize::new(0);

/// The frame of the window (from 0).
static WINDOW_FRAME: AtomicU64 = AtomicU64::new(0);

/// Keeps a fault in full, if its instruction has not had its share. From the
/// exception handler: no lock, nothing allocated.
fn tell(instruction: usize, at: usize, kind: u64, thread: u32, context: *const CONTEXT) {
    let have = DETAIL_NEXT.load(Relaxed).min(DETAILS);
    if have == DETAILS || context.is_null() {
        return;
    }
    let frame = WINDOW_FRAME.load(Relaxed) & 0xff_ffff;
    let (mut all, mut now) = (0, 0);
    for detail in &DETAIL[..have] {
        if detail[0].load(Relaxed) == instruction as u64 {
            all += 1;
            now += usize::from(detail[2].load(Relaxed) >> 40 == frame);
        }
    }
    if all >= PER_SITE || now >= PER_SITE_FRAME {
        return;
    }
    let i = DETAIL_NEXT.fetch_add(1, Relaxed);
    if i >= DETAILS {
        return;
    }
    let detail = &DETAIL[i];
    // SAFETY: the context the system passes to the handler.
    let context = unsafe { &*context };
    let registers = [
        context.Rax,
        context.Rcx,
        context.Rdx,
        context.Rbx,
        context.Rsp,
        context.Rbp,
        context.Rsi,
        context.Rdi,
        context.R8,
        context.R9,
        context.R10,
        context.R11,
        context.R12,
        context.R13,
        context.R14,
        context.R15,
    ];
    detail[1].store(at as u64, Relaxed);
    detail[2].store(kind | u64::from(thread) << 8 | frame << 40, Relaxed);
    for (word, value) in detail[3..].iter().zip(registers) {
        word.store(value, Relaxed);
    }
    let mut above = [0u64; ABOVE];
    // SAFETY: the context of a thread stopped at a fault, and its own stack.
    unsafe { unwind(context, &mut above) };
    for (word, value) in detail[19..].iter().zip(above) {
        word.store(value, Relaxed);
    }
    detail[0].store(instruction as u64, Release);
}

/// Of the layer's own copies that met a guard, one in this many is looked at
/// for who asked for it ([`asked_by`]).
const ASKED_EVERY: u64 = 4;
/// Who asked for the layer's own copies that met a guard, a window: slots of
/// a key (0: free), `range << 2 | kind`, the three return addresses above the
/// copy, and how many.
const ASKERS: usize = 256;
static ASKER: [[AtomicU64; 6]; ASKERS] = [const { [const { AtomicU64::new(0) }; 6] }; ASKERS];

/// Counts a copy of the layer's that met a guard of range `index` by the code
/// that asked for it. From the exception handler: no lock, nothing allocated.
fn asked_by(index: usize, access: usize, context: *const CONTEXT) {
    if context.is_null() {
        return;
    }
    let mut above = [0u64; 3];
    // SAFETY: the context the system passes to the handler, of this thread;
    // the copy is a leaf that leaves the stack alone (`crate::safecopy`).
    unsafe { unwind(&*context, &mut above) };
    let what = (index as u64) << 2 | u64::from(access == 1);
    let key = (what ^ above[0].rotate_left(17) ^ above[1].rotate_left(34) ^ above[2].rotate_left(51)).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    for probe in 0..16 {
        let slot = &ASKER[(key as usize).wrapping_add(probe) % ASKERS];
        match slot[0].compare_exchange(0, key, AcqRel, Acquire) {
            Ok(_) => {
                slot[1].store(what, Relaxed);
                for (word, value) in slot[2..5].iter().zip(above) {
                    word.store(value, Relaxed);
                }
            }
            Err(held) if held != key => continue,
            Err(_) => {}
        }
        slot[5].fetch_add(1, Relaxed);
        return;
    }
}

/// Takes [`ASKER`], for the log: most first.
fn askers_said(sites: &Sites) -> Vec<String> {
    let mut all: Vec<[u64; 5]> = Vec::new();
    for slot in &ASKER {
        if slot[0].swap(0, AcqRel) != 0 {
            all.push([slot[5].swap(0, Relaxed), slot[1].load(Relaxed), slot[2].load(Relaxed), slot[3].load(Relaxed), slot[4].load(Relaxed)]);
        }
    }
    all.sort_by_key(|a| std::cmp::Reverse(a[0]));
    all.iter()
        .take(40)
        .map(|&[count, what, a, b, c]| {
            let range = sites.ranges.get((what >> 2) as usize).map_or(0, |r| r.start);
            let above: Vec<String> = [a, b, c].iter().take_while(|&&at| at != 0).map(|&at| name_of(at as usize)).collect();
            format!("{} pages of {range:#x} {}: {}", count * ASKED_EVERY, if what & 1 == 1 { "written" } else { "read" }, above.join(" < "))
        })
        .collect()
}

/// The return addresses above the instruction `context` stopped at, as far as
/// they can be unwound safely (zeros after them): each step reads only the
/// thread's own stack. It stops at a frame whose stack pointer or frame
/// register leaves the stack, and at code without unwind data that is not the
/// first frame (a leaf's return address is at the top of the stack; anything
/// else without data is not to be guessed at).
///
/// # Safety
/// `context` is that of the calling thread, stopped (in its exception handler).
unsafe fn unwind(context: &CONTEXT, out: &mut [u64]) {
    use windows_sys::Win32::System::Diagnostics::Debug::{RtlLookupFunctionEntry, RtlVirtualUnwind, UNW_FLAG_NHANDLER};
    let (mut low, mut high) = (0usize, 0usize);
    // SAFETY: valid out pointers.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadStackLimits(&mut low, &mut high) };
    let on_stack = |at: u64| low as u64 <= at && at.saturating_add(8) <= high as u64 && at % 8 == 0;
    let mut c = *context;
    for (n, out) in out.iter_mut().enumerate() {
        if !on_stack(c.Rsp) {
            return;
        }
        let mut base = 0u64;
        // SAFETY: a lookup in the loaded modules' function tables.
        let entry = unsafe { RtlLookupFunctionEntry(c.Rip, &mut base, std::ptr::null_mut()) };
        if entry.is_null() {
            if n != 0 {
                return;
            }
            // SAFETY: on the thread's stack (checked above).
            c.Rip = unsafe { *(c.Rsp as *const u64) };
            c.Rsp += 8;
        } else {
            // The unwind data's fourth byte names a frame register (low four
            // bits; 0: none) that the unwind reads the stack through.
            // SAFETY: the entry and its unwind data lie in a loaded module.
            let frame_register = unsafe { *((base + u64::from((*entry).Anonymous.UnwindData) + 3) as *const u8) } & 15;
            if frame_register != 0 {
                // SAFETY: the sixteen registers lie in the context in the
                // processor's order, from `Rax`.
                let value = unsafe { *(&raw const c.Rax).add(frame_register as usize) };
                if !on_stack(value & !7) {
                    return;
                }
            }
            let (mut data, mut frame) = (std::ptr::null_mut(), 0u64);
            // SAFETY: a copy of the context, the entry found for its
            // instruction; the stack it reads through was checked.
            unsafe { RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, c.Rip, entry, &mut c, &mut data, &mut frame, std::ptr::null_mut()) };
        }
        if c.Rip == 0 {
            return;
        }
        *out = c.Rip;
    }
}

/// The protection `old` as `crate::watch` is to read it at `[at, at + len)`:
/// without the guard flag of this diagnostic in the named ranges.
///
/// The watch asks this right after it has set a protection of its own on
/// `[at, at + len)` (whole blocks, under the guards' lock: `old` is what was
/// there before), or of one byte it only looked at. Its own protection has no
/// guard flag, so it took ours off those pages: while a window is on it is
/// put back at once (the next access faults once more for us, then meets the
/// watch's protection as it would have), and counted ([`PUT_BACK`]).
pub(crate) fn plain(old: u32, at: usize, len: usize) -> u32 {
    let Some(sites) = sites() else {
        return old;
    };
    let end = at.saturating_add(len.max(1));
    let mut met = sites.ranges.iter().filter(|r| r.start < end && at < r.end).peekable();
    if met.peek().is_none() {
        return old;
    }
    if old & PAGE_GUARD != 0 && len >= KERNEL_PAGE && ACTIVE.load(Acquire) {
        for r in met {
            let (set, _) = arm(at.max(r.start) / KERNEL_PAGE * KERNEL_PAGE, end.min(r.end));
            PUT_BACK.fetch_add(set, Relaxed);
        }
    }
    old & !PAGE_GUARD
}

/// Since the window began: pages whose guard flag a protection of the
/// watch's took off and [`plain`] put back.
static PUT_BACK: AtomicU64 = AtomicU64::new(0);

/// Sets the guard flag on the committed read-only or read-write pages of
/// `[from, to)` (page-aligned) that do not have it; the caller holds the
/// guards' lock. Pages set, and pages that could not be.
fn arm(from: usize, to: usize) -> (u64, u64) {
    let (mut set, mut not) = (0u64, 0u64);
    for (a, b) in outside_kernel(from, to) {
        let (s, n) = arm_plain(a, b);
        set += s;
        not += n;
    }
    (set, not)
}

/// [`arm`] of a range the kernel does not write now.
fn arm_plain(from: usize, to: usize) -> (u64, u64) {
    let (mut set, mut not) = (0u64, 0u64);
    let mut at = from;
    while at < to {
        // SAFETY: plain data the query fills in.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a valid out pointer of the right size.
        if unsafe { VirtualQuery(at as *const _, &mut info, size_of_val(&info)) } == 0 {
            not += ((to - at) / KERNEL_PAGE) as u64;
            break;
        }
        let end = (info.BaseAddress as usize).saturating_add(info.RegionSize).min(to).max(at + KERNEL_PAGE);
        let pages = ((end - at) / KERNEL_PAGE) as u64;
        if info.State == MEM_COMMIT && info.Protect & PAGE_GUARD == 0 && matches!(info.Protect, PAGE_READONLY | PAGE_READWRITE) {
            let mut old = 0;
            // SAFETY: committed title memory of one region; only the guard
            // flag is added to the protection it has (under the guards' lock
            // nothing of ours changes it meanwhile).
            if unsafe { VirtualProtect(at as *const _, end - at, info.Protect | PAGE_GUARD, &mut old) } != 0 {
                set += pages;
            } else {
                not += pages;
            }
        } else if info.Protect & PAGE_GUARD == 0 {
            not += pages;
        }
        at = end;
    }
    (set, not)
}

/// Takes the guard flag off every page of `[from, to)` that has it; the
/// caller holds the guards' lock.
fn disarm(from: usize, to: usize) {
    let mut at = from;
    while at < to {
        // SAFETY: as in [`arm`].
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a valid out pointer of the right size.
        if unsafe { VirtualQuery(at as *const _, &mut info, size_of_val(&info)) } == 0 {
            break;
        }
        let end = (info.BaseAddress as usize).saturating_add(info.RegionSize).min(to).max(at + KERNEL_PAGE);
        if info.State == MEM_COMMIT && info.Protect & PAGE_GUARD != 0 {
            let mut old = 0;
            // SAFETY: as in [`arm`]: the flag of ours comes off.
            unsafe { VirtualProtect(at as *const _, end - at, info.Protect & !PAGE_GUARD, &mut old) };
        }
        at = end;
    }
}

/// Since the window began: pages guarded, pages that could not be.
static ARMED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Guards every page of every range afresh (a new frame), with the bits of
/// the frame before cleared.
fn arm_all(sites: &Sites) {
    for r in &sites.ranges {
        r.title.iter().chain(r.again.iter()).for_each(|w| w.store(0, Relaxed));
    }
    crate::watch::with_guards_held(|| {
        for r in &sites.ranges {
            let (set, not) = arm(r.start, r.end);
            ARMED[0].fetch_add(set, Relaxed);
            ARMED[1].fetch_add(not, Relaxed);
        }
    });
}

/// Whether a new frame guards again only the pages the title touched in the
/// frame before (`VICTORY_READ_SITES_REARM=touched`), with every page every
/// [`FULL_EVERY`] frames; unset: every page every frame, as before.
///
/// Why: in run `combined3` setting the guards again over the 1,277 MB heap
/// took 8.46 ms a frame. A page keeps its guard flag until it is touched (the
/// system takes it off at the fault), so the pages to guard again are the
/// touched ones; the full pass every few frames catches pages whose flag went
/// another way (a protection of the watch's that [`plain`] did not see, a
/// kernel write's opening).
fn rearm_touched() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_READ_SITES_REARM").is_ok_and(|v| v.trim() == "touched"))
}

/// Frames between two full passes with [`rearm_touched`].
const FULL_EVERY: u64 = 8;

/// The pages of `bits` set, as runs of page numbers `[first, last)`. Pure.
fn runs_of(bits: &[u64]) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (w, &word) in bits.iter().enumerate() {
        let mut left = word;
        while left != 0 {
            let page = w * 64 + left.trailing_zeros() as usize;
            left &= left - 1;
            match runs.last_mut() {
                Some(last) if last.1 == page => last.1 = page + 1,
                _ => runs.push((page, page + 1)),
            }
        }
    }
    runs
}

/// [`arm_all`] for the pages the title touched since the last arming only
/// (their bits are cleared, as `arm_all` clears every bit).
fn arm_touched(sites: &Sites) {
    let mut all: Vec<(usize, usize)> = Vec::new();
    for r in &sites.ranges {
        let bits: Vec<u64> = r.title.iter().map(|w| w.swap(0, AcqRel)).collect();
        r.again.iter().for_each(|w| w.store(0, Relaxed));
        all.extend(runs_of(&bits).into_iter().map(|(a, b)| (r.start + a * KERNEL_PAGE, r.start + b * KERNEL_PAGE)));
    }
    crate::watch::with_guards_held(|| {
        for &(a, b) in &all {
            let (set, not) = arm(a, b);
            ARMED[0].fetch_add(set, Relaxed);
            ARMED[1].fetch_add(not, Relaxed);
        }
    });
}

/// Guards again the pages the layer's copies took the guard of, unless the
/// title touched them since. How many.
fn arm_again(sites: &Sites) -> u64 {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for r in &sites.ranges {
        for (w, word) in r.again.iter().enumerate() {
            let bits = word.swap(0, Acquire) & !r.title[w].load(Acquire);
            let mut left = bits;
            while left != 0 {
                let page = w * 64 + left.trailing_zeros() as usize;
                left &= left - 1;
                let at = r.start + page * KERNEL_PAGE;
                match runs.last_mut() {
                    Some(last) if last.1 == at => last.1 = at + KERNEL_PAGE,
                    _ => runs.push((at, at + KERNEL_PAGE)),
                }
            }
        }
    }
    if runs.is_empty() || !ACTIVE.load(Acquire) {
        return 0;
    }
    crate::watch::with_guards_held(|| {
        // (Under the lock: the window may have ended meanwhile.)
        if !ACTIVE.load(Acquire) {
            return 0;
        }
        runs.iter().map(|&(a, b)| arm(a, b).0).sum()
    })
}

/// What a frame's notes say.
#[derive(Default, Debug)]
pub(crate) struct Seen {
    /// Per instruction and kind (0 read, 1 write, 2 execute): pages, and of
    /// which range each (indexes).
    pub(crate) sites: std::collections::BTreeMap<(usize, u8), (u64, Vec<u16>)>,
    /// Per range: pages read first, written first by the title.
    pub(crate) per_range: Vec<[u64; 2]>,
    /// Faults of the layer's copies, notes lost, faults while not armed.
    pub(crate) counts: [u64; 3],
    /// Per instruction and kind: the threads it ran on, and the pages it
    /// touched first (range, page of the range).
    pub(crate) touched: std::collections::BTreeMap<(usize, u8), (Vec<u32>, Vec<(u16, u32)>)>,
}

/// Takes the notes of the frame (the bank flips first: a fault meanwhile goes
/// to the next frame's).
fn take(sites: &Sites) -> Seen {
    let bank = sites.bank.fetch_add(1, AcqRel) & 1;
    let n = sites.next[bank].swap(0, AcqRel).min(MOST);
    let mut seen = Seen { per_range: vec![[0; 2]; sites.ranges.len()], ..Default::default() };
    let notes = &sites.notes[bank];
    for i in 0..n {
        let meta = notes[2 * i + 1].swap(0, Acquire);
        if meta == 0 {
            continue;
        }
        let instruction = notes[2 * i].load(Relaxed) as usize;
        let (kind, index, page, thread) = of_note(meta - 1);
        let entry = seen.sites.entry((instruction, kind)).or_default();
        entry.0 += 1;
        if !entry.1.contains(&(index as u16)) {
            entry.1.push(index as u16);
        }
        let touched = seen.touched.entry((instruction, kind)).or_default();
        if !touched.0.contains(&thread) {
            touched.0.push(thread);
        }
        touched.1.push((index as u16, page));
        if let Some(per) = seen.per_range.get_mut(index)
            && kind < 2
        {
            per[kind as usize] += 1;
        }
    }
    for (i, c) in sites.counts.iter().enumerate() {
        seen.counts[i] = c.swap(0, Relaxed);
    }
    seen
}

/// `<module file>+<offset>` of an instruction (`?` if no module holds it).
fn name_of(at: usize) -> String {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
        GetModuleHandleExW,
    };
    let mut module = std::ptr::null_mut();
    // SAFETY: looks up the module holding the address, without a reference.
    let found = unsafe {
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, at as *const u16, &mut module)
    };
    if found == 0 {
        return format!("{at:#x} (no module)");
    }
    let mut path = [0u16; 512];
    // SAFETY: a module handle just found and a buffer of its length.
    let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
    let path = String::from_utf16_lossy(&path[..n]);
    let file = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_owned();
    format!("{file}+{:#x}", at - module as usize)
}

/// For the log: a frame's notes.
fn say(sites: &Sites, frame: u64, seen: &Seen, again: u64) {
    const KINDS: [&str; 3] = ["read", "wrote", "executed"];
    // (Hundreds of ranges with `written`: those with nothing are counted.)
    let quiet = seen.per_range.iter().filter(|per| per[0] + per[1] == 0).count();
    let mut ranges: Vec<String> = sites
        .ranges
        .iter()
        .zip(&seen.per_range)
        .filter(|(_, per)| per[0] + per[1] != 0 || sites.ranges.len() <= 16)
        .map(|(r, per)| format!("{:#x}+{:#x}: {} pages read first by the title, {} written first", r.start, r.end - r.start, per[0], per[1]))
        .collect();
    if sites.ranges.len() > 16 {
        ranges.push(format!("{quiet} of the {} ranges: nothing of the title's", sites.ranges.len()));
    }
    let mut sites_said: Vec<(&(usize, u8), &(u64, Vec<u16>))> = seen.sites.iter().collect();
    sites_said.sort_by_key(|(_, v)| std::cmp::Reverse(v.0));
    let instructions: Vec<String> = sites_said
        .iter()
        .take(24)
        .map(|((at, kind), (pages, of))| {
            let of: Vec<String> = of.iter().filter_map(|&i| sites.ranges.get(i as usize)).map(|r| format!("{:#x}", r.start)).collect();
            format!("{} {} {pages} pages (of {})", name_of(*at), KINDS[*kind as usize], of.join(" "))
        })
        .collect();
    let reads: u64 = seen.per_range.iter().map(|p| p[0]).sum();
    tracing::info!(
        frame,
        "read sites (VICTORY_READ_SITES) in a frame: {reads} pages read first by code that is not the layer's copies; {}; the layer's copies touched \
         {} pages first ({again} guarded again after them); {} notes lost; {} guard faults after the window; instructions: {}",
        ranges.join("; "),
        seen.counts[0],
        seen.counts[1],
        seen.counts[2],
        if instructions.is_empty() { "none".to_owned() } else { instructions.join("; ") }
    );
}

/// Over a window: pages read first, instructions that read.
static WINDOW: std::sync::Mutex<(u64, u64, std::collections::BTreeMap<(usize, u8), u64>)> = std::sync::Mutex::new((0, 0, std::collections::BTreeMap::new()));

/// Over a window, per instruction and kind: the frames it came in, its
/// threads, the pages it touched first (range, page; [`MOST_PAGES`] at most).
type Where = std::collections::BTreeMap<(usize, u8), (u64, Vec<u32>, std::collections::BTreeSet<(u16, u32)>)>;
static WHERE: std::sync::Mutex<Where> = std::sync::Mutex::new(std::collections::BTreeMap::new());
const MOST_PAGES: usize = 1 << 14;

/// Adds a frame's notes to [`WHERE`].
fn add_where(all: &mut Where, seen: &Seen) {
    for (key, (threads, pages)) in &seen.touched {
        let entry = all.entry(*key).or_default();
        entry.0 += 1;
        for thread in threads {
            if !entry.1.contains(thread) {
                entry.1.push(*thread);
            }
        }
        for page in pages {
            if entry.2.len() < MOST_PAGES {
                entry.2.insert(*page);
            }
        }
    }
}

/// Pages (range, page) as runs of byte offsets in their ranges, the first
/// `most` of them: `<range start>+<from>..<to>`.
fn runs_said(sites: &Sites, pages: &std::collections::BTreeSet<(u16, u32)>, most: usize) -> String {
    let mut runs: Vec<(u16, u32, u32)> = Vec::new();
    for &(range, page) in pages {
        match runs.last_mut() {
            Some(last) if last.0 == range && last.2 == page => last.2 = page + 1,
            _ => runs.push((range, page, page + 1)),
        }
    }
    let mut said: Vec<String> = runs
        .iter()
        .take(most)
        .map(|&(range, from, to)| {
            let start = sites.ranges.get(range as usize).map_or(0, |r| r.start);
            format!("{start:#x}+{:#x}..{:#x}", from as usize * KERNEL_PAGE, to as usize * KERNEL_PAGE)
        })
        .collect();
    if runs.len() > most {
        said.push(format!("and {} more runs", runs.len() - most));
    }
    said.join(" ")
}

/// A thread's description (`?` if it has none or is gone).
fn thread_name(id: u32) -> String {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::System::Threading::{GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION};
    // SAFETY: a thread of this process, closed below.
    let thread = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, id) };
    if thread.is_null() {
        return "?".into();
    }
    let mut text: *mut u16 = std::ptr::null_mut();
    let mut name = String::from("?");
    // SAFETY: on success `text` is a NUL-terminated string we free.
    if unsafe { GetThreadDescription(thread, &mut text) } >= 0 && !text.is_null() {
        // SAFETY: NUL terminated, as the call returns it; allocated for us.
        unsafe {
            let len = (0..).take_while(|&i| *text.add(i) != 0).count();
            if len != 0 {
                name = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
            }
            LocalFree(text.cast());
        }
    }
    // SAFETY: opened above.
    unsafe { CloseHandle(thread) };
    name
}

/// Takes the window's faults told in full ([`tell`]), for the log.
fn details_said(sites: &Sites) -> Vec<String> {
    const REGISTERS: [&str; 16] = ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"];
    const KINDS: [&str; 3] = ["read", "wrote", "executed"];
    let n = DETAIL_NEXT.swap(0, AcqRel).min(DETAILS);
    let mut said = Vec::new();
    for detail in &DETAIL[..n] {
        let instruction = detail[0].swap(0, Acquire) as usize;
        if instruction == 0 {
            continue;
        }
        let word = |i: usize| detail[i].load(Relaxed);
        let (at, meta) = (word(1) as usize, word(2));
        let (kind, thread, frame) = ((meta & 3) as usize, (meta >> 8) as u32, meta >> 40);
        let place = match sites.range_of(at) {
            Some((_, r)) => format!("{at:#x} = {:#x}+{:#x}", r.start, at - r.start),
            None => format!("{at:#x}"),
        };
        let registers: Vec<String> = REGISTERS.iter().enumerate().map(|(i, name)| format!("{name}={:#x}", word(3 + i))).collect();
        let above: Vec<String> = (0..ABOVE).map(|i| word(19 + i) as usize).take_while(|&a| a != 0).map(name_of).collect();
        said.push(format!(
            "{} {} {place} in frame {frame} of the window, thread {thread} ({}); {}; above it: {}",
            name_of(instruction),
            KINDS[kind.min(2)],
            thread_name(thread),
            registers.join(" "),
            if above.is_empty() { "not unwound".to_owned() } else { above.join(" < ") }
        ));
    }
    said
}

/// Guards set again after the layer's copies, since the last frame.
static AGAIN: AtomicU64 = AtomicU64::new(0);

/// A present ended (`crate::queue`).
pub(crate) fn frame() {
    static BEGAN: OnceLock<std::time::Instant> = OnceLock::new();
    static LEFT: AtomicU64 = AtomicU64::new(0);
    static MADE: AtomicUsize = AtomicUsize::new(0);
    let began = *BEGAN.get_or_init(std::time::Instant::now);
    // (`VICTORY_READ_SITES_WORLD=1`: the times are seconds of the film, from
    // the world's first frame, as the fault book's; none before it.)
    static WORLD: OnceLock<bool> = OnceLock::new();
    let world = *WORLD.get_or_init(|| std::env::var("VICTORY_READ_SITES_WORLD").is_ok_and(|v| v.trim() == "1"));
    let clock = if world { crate::capture::world_began().map(|at| at.elapsed().as_secs()) } else { Some(began.elapsed().as_secs()) };
    let Some((times, frames, named)) = settings() else {
        return;
    };
    if ACTIVE.load(Acquire) {
        let Some(sites) = sites() else {
            return;
        };
        let seen = take(sites);
        say(sites, crate::frame::current(), &seen, AGAIN.swap(0, Relaxed));
        {
            let mut w = WINDOW.lock().unwrap_or_else(|e| e.into_inner());
            w.0 += 1;
            w.1 += seen.per_range.iter().map(|p| p[0]).sum::<u64>();
            for (key, (pages, _)) in &seen.sites {
                *w.2.entry(*key).or_default() += pages;
            }
        }
        add_where(&mut WHERE.lock().unwrap_or_else(|e| e.into_inner()), &seen);
        WINDOW_FRAME.fetch_add(1, Relaxed);
        if LEFT.fetch_sub(1, Relaxed) > 1 {
            let arming = std::time::Instant::now();
            if rearm_touched() && !WINDOW_FRAME.load(Relaxed).is_multiple_of(FULL_EVERY) {
                arm_touched(sites);
            } else {
                arm_all(sites);
            }
            census::ARMING[0].fetch_add(arming.elapsed().as_nanos() as u64, Relaxed);
            census::ARMING[1].fetch_add(1, Relaxed);
            return;
        }
        end(sites);
        return;
    }
    if let Some(now) = clock
        && times.get(MADE.load(Relaxed)).is_some_and(|&t| now >= t)
    {
        let window = MADE.fetch_add(1, Relaxed);
        let frames = frames_for(frames, window);
        if !crate::safecopy::on() {
            tracing::warn!("read sites (VICTORY_READ_SITES): not armed, VICTORY_SAFE_COPY=0 (the layer's reads would fail on guarded pages)");
            return;
        }
        crate::watch::install();
        rearming();
        let sites = begin(named);
        WINDOW_FRAME.store(0, Relaxed);
        LEFT.store(frames, Relaxed);
        ARMED.iter().for_each(|a| a.store(0, Relaxed));
        PUT_BACK.store(0, Relaxed);
        ACTIVE.store(true, Release);
        arm_all(sites);
        tracing::info!(
            frames,
            pages = ARMED[0].load(Relaxed),
            not_armed = ARMED[1].load(Relaxed),
            "read sites (VICTORY_READ_SITES): the named ranges are guarded (pages not committed, or not read-only or read-write, are not)"
        );
    }
}

/// The relay has put what shaders wrote into title memory and is about to
/// tell the title (`Host::relay_land`): the pages its landings took the guard
/// of are guarded again first, so that a reader that waits for the card and
/// then reads is not missed.
pub(crate) fn landed() {
    if !ACTIVE.load(Acquire) {
        return;
    }
    if let Some(sites) = sites() {
        AGAIN.fetch_add(arm_again(sites), Relaxed);
    }
}

/// What shaders wrote is about to go into title memory at `[at, at + len)`
/// (`crate::watch::landing`): for the census, the pages it lies in hold the
/// card's bytes from now on, by the class of the title buffer there.
pub(crate) fn landing(at: usize, len: usize) {
    if !ACTIVE.load(Acquire) || len == 0 {
        return;
    }
    // (Only the pages of what `crate::landread` would leave out are marked.)
    let left = crate::landread::would_leave(at, len);
    if !census::on() && left.is_empty() {
        return;
    }
    let Some(sites) = sites() else {
        return;
    };
    let whose = census::whose(Some(crate::port_classes::class_at(at as u64))) as u8;
    let end = at.saturating_add(len);
    for r in sites.ranges.iter().filter(|r| r.start < end && at < r.end) {
        let (first, last) = ((at.max(r.start) - r.start) / KERNEL_PAGE, (end.min(r.end) - r.start).div_ceil(KERNEL_PAGE));
        // (A page `crate::landread` marked stays marked.)
        r.landed[first..last.min(r.landed.len())].iter().for_each(|p| p.store(whose | (p.load(Relaxed) & LEFT_MARK), Relaxed));
    }
    for (a, b) in left {
        left_mark(sites, a, b - a);
    }
}

/// The mark on a page's [`landing`] byte: `crate::landread` leaves (or
/// would leave) a landing there out.
const LEFT_MARK: u8 = 0x80;

/// `crate::landread` (`trip`) leaves what shaders wrote to `[at, at + len)`
/// on the card: its pages are marked for the fault handler.
pub(crate) fn left_out(at: usize, len: usize) {
    if !ACTIVE.load(Acquire) || len == 0 {
        return;
    }
    if let Some(sites) = sites() {
        left_mark(sites, at, len);
    }
}

/// Marks the pages of `[at, at + len)` with [`LEFT_MARK`].
fn left_mark(sites: &Sites, at: usize, len: usize) {
    let end = at.saturating_add(len);
    for r in sites.ranges.iter().filter(|r| r.start < end && at < r.end) {
        let (first, last) = ((at.max(r.start) - r.start) / KERNEL_PAGE, (end.min(r.end) - r.start).div_ceil(KERNEL_PAGE));
        r.landed[first..last.min(r.landed.len())].iter().for_each(|p| {
            p.fetch_or(LEFT_MARK, Relaxed);
        });
    }
}

/// File reads the kernel makes into title memory now (start, end): no guard
/// is set over them ([`arm`]), since the kernel's write would fail on it.
static KERNEL: std::sync::Mutex<Vec<(usize, usize)>> = std::sync::Mutex::new(Vec::new());

/// The kernel is about to write `[at, at + len)` for the title
/// (`crate::watch::kernel_writing`, which holds the guards' lock): the guard
/// flags of the named ranges there come off, and none is set until
/// [`kernel_wrote`]. Before, such a read into a guarded page failed (the
/// kernel does not fault into the handler), and the title took the short
/// read for what the file holds.
pub(crate) fn kernel_writing(at: usize, len: usize) {
    if len == 0 {
        return;
    }
    let end = at.saturating_add(len);
    KERNEL.lock().unwrap_or_else(|e| e.into_inner()).push((at, end));
    if !ACTIVE.load(Acquire) {
        return;
    }
    if let Some(sites) = sites() {
        for r in sites.ranges.iter().filter(|r| r.start < end && at < r.end) {
            disarm(at.max(r.start) / KERNEL_PAGE * KERNEL_PAGE, end.min(r.end).div_ceil(KERNEL_PAGE) * KERNEL_PAGE);
        }
    }
}

/// The kernel's write of [`kernel_writing`] is over.
pub(crate) fn kernel_wrote(at: usize, len: usize) {
    if len == 0 {
        return;
    }
    let mut kernel = KERNEL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = kernel.iter().position(|&r| r == (at, at.saturating_add(len))) {
        kernel.swap_remove(i);
    }
}

/// `[from, to)` less the kernel's writes under way, in pieces.
fn outside_kernel(from: usize, to: usize) -> Vec<(usize, usize)> {
    let mut busy: Vec<(usize, usize)> = KERNEL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|r| r.0 < to && from < r.1)
        .map(|&(a, b)| (a / KERNEL_PAGE * KERNEL_PAGE, b.div_ceil(KERNEL_PAGE) * KERNEL_PAGE))
        .collect();
    pieces_outside(from, to, &mut busy)
}

/// `[from, to)` less `busy`. Pure.
fn pieces_outside(from: usize, to: usize, busy: &mut [(usize, usize)]) -> Vec<(usize, usize)> {
    busy.sort_unstable();
    let mut out = Vec::new();
    let mut at = from;
    for &(a, b) in busy.iter() {
        if b <= at || a >= to {
            continue;
        }
        if a > at {
            out.push((at, a));
        }
        at = at.max(b);
    }
    if at < to {
        out.push((at, to));
    }
    out
}

/// The window is over: every guard flag off, and the window's sum logged.
fn end(sites: &Sites) {
    ACTIVE.store(false, Release);
    crate::watch::with_guards_held(|| {
        for r in &sites.ranges {
            disarm(r.start, r.end);
        }
    });
    let (frames, reads, all) = std::mem::take(&mut *WINDOW.lock().unwrap_or_else(|e| e.into_inner()));
    let mut all: Vec<_> = all.into_iter().collect();
    all.sort_by_key(|(_, pages)| std::cmp::Reverse(*pages));
    let said: Vec<String> = all.iter().take(32).map(|((at, kind), pages)| format!("{} {} {pages}", name_of(*at), ["read", "wrote", "executed"][*kind as usize])).collect();
    tracing::info!(
        frames,
        guarded_per_frame = ARMED[0].load(Relaxed) / frames.max(1),
        not_guarded_per_frame = ARMED[1].load(Relaxed) / frames.max(1),
        put_back_after_the_watch_per_frame = PUT_BACK.swap(0, Relaxed) / frames.max(1),
        "read sites (VICTORY_READ_SITES) over the window: {reads} pages read first by code that is not the layer's copies; guards taken off; instructions \
         (pages first touched, summed): {}",
        if said.is_empty() { "none".to_owned() } else { said.join("; ") }
    );
    // What each instruction touched, and its first faults in full.
    let all_where = std::mem::take(&mut *WHERE.lock().unwrap_or_else(|e| e.into_inner()));
    // (All of them, and every run of pages: what is read out of the log
    // to tell which copy each touch was in.)
    for ((at, kind), _) in all.iter().take(2048) {
        let Some((came, threads, pages)) = all_where.get(&(*at, *kind)) else {
            continue;
        };
        let threads: Vec<String> = threads.iter().map(|&id| format!("{id} ({})", thread_name(id))).collect();
        tracing::info!(
            "read sites (VICTORY_READ_SITES), where: {} {} in {came} of {frames} frames, {} different pages, on threads {}: {}",
            name_of(*at),
            ["read", "wrote", "executed"][*kind as usize],
            pages.len(),
            threads.join(", "),
            runs_said(sites, pages, usize::MAX)
        );
    }
    for detail in details_said(sites) {
        tracing::info!("read sites (VICTORY_READ_SITES), a fault in full: {detail}");
    }
    if census::on() {
        let distinct: u64 = sites.ranges.iter().flat_map(|r| r.read_ever.iter()).map(|w| u64::from(w.swap(0, Relaxed).count_ones())).sum();
        for line in census::said(frames, distinct, name_of) {
            tracing::info!("{line}");
        }
    }
    for asker in askers_said(sites) {
        tracing::info!("read sites (VICTORY_READ_SITES), the layer's own copies that touched a page first, by who asked (one in {ASKED_EVERY} looked at): {asker}");
    }
}

/// The thread that guards again what the layer's copies took, every
/// millisecond while a window is on (started once).
fn rearming() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("victory read sites".into()).spawn(|| {
            loop {
                std::thread::sleep(std::time::Duration::from_millis(1));
                if !ACTIVE.load(Acquire) {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    continue;
                }
                if let Some(sites) = sites() {
                    AGAIN.fetch_add(arm_again(sites), Relaxed);
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, VirtualAlloc};

    /// The touched pages come out as runs, across words, none twice.
    #[test]
    fn touched_pages_come_out_as_runs() {
        assert!(runs_of(&[0, 0]).is_empty());
        assert_eq!(runs_of(&[0b1110_0001]), [(0, 1), (5, 8)]);
        assert_eq!(runs_of(&[1 << 63, 1]), [(63, 65)]);
        assert_eq!(runs_of(&[0, 1 << 2]), [(66, 67)]);
    }

    /// No guard is set over the kernel's writes: a range less those, in
    /// pieces, whatever their order and overlap.
    #[test]
    fn frames_are_one_count_or_one_per_window() {
        assert_eq!(frames_of(None), [40]);
        assert_eq!(frames_of(Some("20")), [20]);
        assert_eq!(frames_of(Some("10,20,20")), [10, 20, 20]);
        assert_eq!(frames_of(Some("0, x ,5")), [1, 5]);
        assert_eq!(frames_of(Some("")), [40]);
        let f = frames_of(Some("10,20"));
        assert_eq!((frames_for(&f, 0), frames_for(&f, 1), frames_for(&f, 4)), (10, 20, 20));
        assert_eq!(frames_for(&[], 0), 40);
    }

    #[test]
    fn guards_leave_out_the_kernels_writes() {
        assert_eq!(pieces_outside(0, 100, &mut []), [(0, 100)]);
        assert_eq!(pieces_outside(0, 100, &mut [(60, 70), (10, 20)]), [(0, 10), (20, 60), (70, 100)]);
        assert_eq!(pieces_outside(0, 100, &mut [(10, 50), (40, 120)]), [(0, 10)]);
        assert_eq!(pieces_outside(10, 20, &mut [(0, 10), (20, 30)]), [(10, 20)]);
        assert!(pieces_outside(10, 20, &mut [(0, 30)]).is_empty());
    }

    fn guarded(at: usize) -> bool {
        // SAFETY: plain data the query fills in.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a valid out pointer of the right size.
        assert_ne!(unsafe { VirtualQuery(at as *const _, &mut info, size_of_val(&info)) }, 0);
        info.Protect & PAGE_GUARD != 0
    }

    #[inline(never)]
    fn read_at(at: usize) -> u8 {
        // SAFETY: committed memory of the test's.
        unsafe { std::ptr::read_volatile(at as *const u8) }
    }

    #[inline(never)]
    fn write_at(at: usize, v: u8) {
        // SAFETY: committed memory of the test's.
        unsafe { std::ptr::write_volatile(at as *mut u8, v) }
    }

    /// Guarded pages: the first read and the first write of a page by code
    /// that is not the layer's copies are noted once each, with their
    /// instruction; a copy of the layer's is counted as such and its page is
    /// guarded again; a second touch of a page is not noted; at the end every
    /// guard flag is off and nothing faults.
    #[test]
    fn first_touches_are_noted_by_instruction_and_kind() {
        const P: usize = KERNEL_PAGE;
        crate::watch::install();
        // SAFETY: (the whole test) memory of the test's own, never released:
        // the range named stays named after the test (`SITES` keeps the last
        // ranges watched),
        // and a guard fault there is taken as this diagnostic's for good;
        // memory of another test's at the address would lose its guard faults.
        let base = unsafe { VirtualAlloc(std::ptr::null(), 8 * P, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        // A page outside the range, read-only, and a range of six.
        let (from, to) = (base + P, base + 7 * P);
        assert!(sites().is_none(), "only this test names ranges");
        let sites = watch(Sites::new(&[(from, to)], Vec::new()));
        let mut old = 0;
        // SAFETY: the test's page.
        unsafe { VirtualProtect((from + 5 * P) as *const _, P, PAGE_READONLY, &mut old) };
        ACTIVE.store(true, Release);
        arm_all(sites);
        assert!((0..6).all(|p| guarded(from + p * P)), "every page of the range guarded");
        assert!(!guarded(base) && !guarded(base + 7 * P), "nothing beside it");
        assert_eq!(plain(PAGE_READWRITE | PAGE_GUARD, from + 3, 1), PAGE_READWRITE);
        assert_eq!(plain(PAGE_READWRITE | PAGE_GUARD, base, 8), PAGE_READWRITE | PAGE_GUARD);

        assert_eq!(read_at(from + 10), 0);
        assert_eq!(read_at(from + 20), 0);
        write_at(from + 2 * P + 1, 7);
        assert_eq!(read_at(from + 2 * P + 1), 7);
        assert_eq!(read_at(from + 5 * P), 0);
        // The layer's copy of page 4: counted, not noted, guarded again.
        let mut into = [0u8; 64];
        // SAFETY: our buffer and the test's committed page.
        assert!(unsafe { crate::safecopy::copy(into.as_mut_ptr(), (from + 4 * P) as *const u8, 64) });
        assert!(!guarded(from + 4 * P));
        assert_eq!(arm_again(sites), 1);
        assert!(guarded(from + 4 * P));
        // (The first of the layer's copies is looked at for who asked.)
        let askers = askers_said(sites);
        assert_eq!(askers.len(), 1, "{askers:?}");
        assert!(askers[0].starts_with(&format!("{ASKED_EVERY} pages of {from:#x} read: ")) && askers[0].contains('+'), "{}", askers[0]);

        let seen = take(sites);
        assert_eq!(seen.per_range, [[2, 1]], "pages 0 and 5 read first, page 2 written first");
        // Where: this thread, and the pages by kind.
        // SAFETY: a plain call.
        let me = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
        let mut pages: Vec<(u8, Vec<(u16, u32)>)> = seen.touched.iter().map(|((_, kind), (threads, pages))| {
            assert_eq!(threads, &[me]);
            (*kind, pages.clone())
        }).collect();
        pages.sort();
        assert_eq!(pages.iter().filter(|p| p.0 == 0).flat_map(|p| p.1.clone()).collect::<std::collections::BTreeSet<_>>(), [(0, 0), (0, 5)].into());
        assert_eq!(pages.iter().filter(|p| p.0 == 1).flat_map(|p| p.1.clone()).collect::<Vec<_>>(), [(0, 2)]);
        let mut all = Where::new();
        add_where(&mut all, &seen);
        let read: std::collections::BTreeSet<(u16, u32)> = all.iter().filter(|(k, _)| k.1 == 0).flat_map(|(_, v)| v.2.iter().copied()).collect();
        assert_eq!(runs_said(sites, &read, 8), format!("{from:#x}+0x0..0x1000 {from:#x}+0x5000..0x6000"));
        assert_eq!(runs_said(sites, &read, 1), format!("{from:#x}+0x0..0x1000 and 1 more runs"));
        // The first faults in full: the address, this thread, and return
        // addresses above the reading instruction, in this test's module.
        let told = details_said(sites);
        assert_eq!(told.len(), 3, "{told:?}");
        assert!(told[0].contains(&format!("read {:#x} = {from:#x}+0xa in frame 0", from + 10)), "{}", told[0]);
        assert!(told.iter().all(|t| t.contains(&format!("thread {me} ("))));
        assert!(told.iter().any(|t| t.contains(" wrote ")));
        let above = told[0].split("above it: ").nth(1).unwrap();
        assert!(above.contains('+') && !above.contains("not unwound"), "{above}");
        assert!(details_said(sites).is_empty(), "taken");
        assert_eq!(seen.counts[0], 1, "one fault of the layer's copies");
        let kinds: Vec<(u8, u64)> = seen.sites.iter().map(|((_, kind), (pages, _))| (*kind, *pages)).collect();
        assert_eq!(kinds.iter().filter(|k| k.0 == 0).map(|k| k.1).sum::<u64>(), 2);
        assert_eq!(kinds.iter().filter(|k| k.0 == 1).map(|k| k.1).sum::<u64>(), 1);
        // The instructions lie in this test's own code.
        let here = read_at as *const () as usize;
        assert!(seen.sites.keys().all(|(at, _)| at.abs_diff(here) < 64 << 20));
        assert!(name_of(here).contains('+'));

        // A new frame: guarded afresh, the bits of the last one gone.
        arm_all(sites);
        assert!(guarded(from) && guarded(from + 2 * P));
        // The watch sets a protection of its own on two pages (which takes
        // the flag off) and asks what was there: the flag is back, and it
        // is told the protection without it. A look at one byte changes
        // nothing.
        let mut was = 0;
        // SAFETY: the test's pages.
        unsafe { VirtualProtect((from + 3 * P) as *const _, 2 * P, PAGE_READONLY, &mut was) };
        assert!(!guarded(from + 3 * P) && !guarded(from + 4 * P));
        assert_eq!(crate::watch::with_guards_held(|| plain(was, from + 3 * P, 2 * P)), PAGE_READWRITE);
        assert!(guarded(from + 3 * P) && guarded(from + 4 * P));
        assert_eq!(PUT_BACK.swap(0, Relaxed), 2);
        assert_eq!(plain(PAGE_READWRITE | PAGE_GUARD, from + 3 * P, 1), PAGE_READWRITE);
        assert_eq!(PUT_BACK.load(Relaxed), 0);
        // SAFETY: the test's pages, as they were (guarded again below).
        unsafe { VirtualProtect((from + 3 * P) as *const _, 2 * P, PAGE_READWRITE, &mut was) };
        arm_all(sites);
        assert_eq!(read_at(from + 2 * P + 1), 7);
        assert_eq!(take(sites).per_range, [[1, 0]]);

        end(sites);
        assert!((0..6).all(|p| !guarded(from + p * P)), "every guard flag off at the end");
        // A later window watches other memory: a guard of this one met late
        // is still taken.
        let later = watch(Sites::new(&[(base, base + P)], vec![(from, to)]));
        let information = [0usize, from + 3 * P];
        assert!(fault(GUARD_FAULT, 2, &information, read_at as *const () as usize, std::ptr::null()));
        assert!(!fault(GUARD_FAULT, 2, &[0, base + 7 * P], read_at as *const () as usize, std::ptr::null()));
        assert_eq!(later.counts[2].swap(0, Relaxed), 1);
        let sites = watch(Sites::new(&[(from, to)], Vec::new()));
        assert_eq!(read_at(from + 3 * P), 0);
        write_at(from + P, 1);
        assert_eq!(take(sites).per_range, [[0, 0]]);
        assert_eq!(old, PAGE_READWRITE);
    }

    /// Ranges are named by address or by length; a length stands for every
    /// host copy of exactly that many bytes, once each, unless a range named
    /// by address holds it already.
    #[test]
    fn ranges_named_by_length_are_the_copies_of_that_length() {
        let n = named("0x1000+0x2000, *+0x1412200,*+4096,*+0x1412200,*nonsense,*+0");
        assert_eq!(n, Named { fixed: vec![(0x1000, 0x3000)], lengths: vec![0x141_2200, 4096], written: false, owned: false });
        assert_eq!(named("Written, 0x1000+0x2000"), Named { fixed: vec![(0x1000, 0x3000)], lengths: Vec::new(), written: true, owned: false });
        assert!(named("owned").owned);
        // The pages of what shaders wrote, without what is named already.
        let mut ranges = vec![(0x1000, 0x3000), (0x9000, 0xa800)];
        with_pages_of(&mut ranges, &[(0x2800, 0x1900), (0x4100, 0x10), (0x4ff0, 0x20), (0x8000, 0x4000), (0x2_0000, 1)]);
        assert_eq!(ranges, [(0x1000, 0x3000), (0x9000, 0xa800), (0x3000, 0x6000), (0x8000, 0x9000), (0xb000, 0xc000), (0x2_0000, 0x2_1000)]);
        assert_eq!(named(""), Named::default());
        let spans = [(0x2_34b3_9600_00, 0x141_2200), (0x9_0000_0000, 0x141_2201), (0x2000, 4096), (0x7000, 4096), (0x7000, 4096), (0x9000, 8192)];
        assert_eq!(resolved(&n, &spans), [(0x1000, 0x3000), (0x7000, 0x8000), (0x2_34b3_9600_00, 0x2_34b3_9600_00 + 0x141_2200)]);
        assert!(resolved(&named("*+5"), &spans).is_empty());
    }

    /// Pages shown at a second address become ranges of their own, joined
    /// while both addresses run on together; none for an address that is
    /// named itself.
    #[test]
    fn second_views_of_named_pages_are_ranges_of_their_own() {
        const K: usize = 64 << 10;
        let ranges = [(0x10_0000, 0x14_0000)];
        let shown = vec![(0x90_0000 + K, 0x10_0000 + K), (0x90_0000, 0x10_0000), (0x90_0000 + 2 * K, 0x10_0000 + 3 * K), (0x10_0000 + K, 0x10_0000), (0x90_0000, 0x10_0000)];
        assert_eq!(other_views(&ranges, shown), [(0x90_0000, 2 * K, 0x10_0000), (0x90_0000 + 2 * K, K, 0x10_0000 + 3 * K)]);
        assert!(other_views(&ranges, Vec::new()).is_empty());
    }

    #[test]
    fn pages_are_counted_by_how_many_addresses_show_them() {
        assert_eq!(views_counted([0, 1, 1, 2, 64, 65, 900, 0].into_iter()), [2, 2, 2, 2]);
    }

    /// What `Map` handed out is told for the ranges it meets, with how often.
    #[test]
    fn map_calls_are_told_for_the_ranges_they_meet() {
        let mut maps = std::collections::HashMap::new();
        maps.insert(0x5000usize, Mapped { bytes: 0x2000, backing: "committed", calls: 3, above: [0; 6] });
        *MAPS.lock().unwrap() = Some(maps);
        assert_eq!(maps_said(0x6000, 0x8000), "0x5000+0x2000 (committed) mapped 3 times, first from ");
        assert_eq!(maps_said(0x7000, 0x8000), "never mapped by the title");
        assert_eq!(maps_said(0x1000, 0x5000), "never mapped by the title");
        *MAPS.lock().unwrap() = None;
    }

    #[test]
    fn a_note_holds_kind_range_page_and_thread() {
        for (kind, range, page, thread) in [(0u64, 0usize, 0usize, 4u32), (1, 4094, 0x3f_ffff, 0x7ff_fffc), (2, 10, 12_800, 23_456)] {
            let note = note_of(kind, range, page, thread);
            assert!(note.checked_add(1).is_some());
            assert_eq!(of_note(note), (kind as u8, range, page as u32, thread));
        }
    }
}
