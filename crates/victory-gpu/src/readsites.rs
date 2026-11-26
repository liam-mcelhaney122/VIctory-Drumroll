//! Diagnostics: does anything of the title read these ranges of title memory,
//! and which instructions (`VICTORY_READ_SITES=<address>+<length>[,...]`;
//! builds with diagnostics; off unless set).
//!
//! The question it answers decides `VICTORY_CARD_ONLY` (`crate::cardonly`):
//! what shaders write in a range need not be fetched and landed if no CPU code
//! of the title ever reads it.
//!
//! How: for `VICTORY_READ_SITES_FRAMES` frames (40 unless given) from each of
//! the times `VICTORY_READ_SITES_AT` gives (seconds after the first present,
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
//! says how many pages the layer touched first). Other code of the runtime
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
//! Safety: guard flags are set and taken off under the guards' lock of
//! `crate::watch`, so no protection of the watch's is put back stale; the
//! watch reads a protection without the guard flag in the named ranges
//! ([`plain`]). When the frames are over every guard flag in the ranges is
//! taken off. A guard fault in the ranges outside the frames (a race with the
//! end) is taken and let go. What it cannot help: I/O of the kernel into a
//! guarded page (a file read straight into a named range would fail), and a
//! guard flag the title itself sets in a named range (taken as one of ours).
#![cfg(feature = "diagnostics")]

use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::OnceLock;

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_READONLY, PAGE_READWRITE, VirtualProtect, VirtualQuery,
};

const KERNEL_PAGE: usize = 4096;
/// `STATUS_GUARD_PAGE_VIOLATION`.
const GUARD_FAULT: i32 = 0x8000_0001_u32 as i32;
/// Notes kept per frame; more are counted as lost.
const MOST: usize = 1 << 16;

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
}

impl Range {
    fn new(start: usize, end: usize) -> Range {
        let (start, end) = (start / KERNEL_PAGE * KERNEL_PAGE, end.div_ceil(KERNEL_PAGE) * KERNEL_PAGE);
        let words = ((end - start) / KERNEL_PAGE).div_ceil(64);
        let bits = || (0..words).map(|_| AtomicU64::new(0)).collect::<Box<[_]>>();
        Range { start, end, title: bits(), again: bits() }
    }
}

/// What a window watches, and the notes of the frame.
pub(crate) struct Sites {
    ranges: Vec<Range>,
    /// Two banks of notes (the frame's, and the one being logged): each two
    /// words, the instruction's address and `kind | range << 2 | page << 8`
    /// (plus one, so that zero is no note yet). Every window's are the same
    /// two ([`banks`]).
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
            ranges: ranges.iter().take(64).map(|&(a, b)| Range::new(a, b)).collect(),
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
}

/// `<address>+<length>` and `*+<length>` items, with commas between.
fn named(text: &str) -> Named {
    let (by_length, by_address): (Vec<&str>, Vec<&str>) = text.split(',').map(str::trim).filter(|t| !t.is_empty()).partition(|t| t.starts_with('*'));
    let mut lengths = Vec::new();
    for item in by_length {
        match item.strip_prefix("*+").and_then(crate::cardonly::number).filter(|&n| n > 0) {
            Some(n) if !lengths.contains(&n) => lengths.push(n),
            Some(_) => {}
            None => tracing::warn!(item, "read sites (VICTORY_READ_SITES): a length not understood (*+<length>, hex with 0x or decimal): left out"),
        }
    }
    Named { fixed: crate::cardonly::parse(&by_address.join(",")), lengths }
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

/// The settings: the times, the frames, what is named.
fn settings() -> Option<&'static (Vec<u64>, u64, Named)> {
    static SETTINGS: OnceLock<Option<(Vec<u64>, u64, Named)>> = OnceLock::new();
    SETTINGS
        .get_or_init(|| {
            let named = named(&std::env::var("VICTORY_READ_SITES").ok()?);
            if named == Named::default() {
                return None;
            }
            let times = std::env::var("VICTORY_READ_SITES_AT").unwrap_or_else(|_| "150".into());
            let times: Vec<u64> = times.split(',').filter_map(|t| t.trim().parse().ok()).collect();
            let frames = std::env::var("VICTORY_READ_SITES_FRAMES").ok().and_then(|f| f.trim().parse().ok()).unwrap_or(40u64).max(1);
            let said: Vec<String> = named.fixed.iter().map(|&(a, b)| format!("{a:#x}+{:#x}", b - a)).collect();
            let lengths: Vec<String> = named.lengths.iter().map(|n| format!("*+{n:#x}")).collect();
            tracing::warn!(
                ranges = ?said,
                by_length = ?lengths,
                at = ?times,
                frames,
                "read sites (VICTORY_READ_SITES): these ranges of title memory get guard pages for the frames asked for"
            );
            Some((times, frames, named))
        })
        .as_ref()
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

/// A window begins: what the switch names is looked up among the host copies
/// there are now, and said.
fn begin(named: &Named) -> &'static Sites {
    let mut spans: Vec<(u64, u64)> = crate::shadow::spans().into_iter().map(|(start, bytes, _)| (start, bytes)).collect();
    spans.extend(crate::shadow::carded_copies().iter().map(|copy| copy.span()));
    let ranges = resolved(named, &spans);
    let by_length: Vec<String> = ranges[named.fixed.len().min(ranges.len())..].iter().map(|&(a, b)| format!("{a:#x}+{:#x}", b - a)).collect();
    if !named.lengths.is_empty() {
        tracing::info!(
            copies = ?by_length,
            "read sites (VICTORY_READ_SITES): the host copies of the named lengths now (none: no copy of that length exists)"
        );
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
pub(crate) fn fault(code: i32, parameters: u32, information: &[usize], instruction: usize) -> bool {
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
        sites.counts[0].fetch_add(1, Relaxed);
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
    let bank = sites.bank.load(Acquire) & 1;
    let i = sites.next[bank].fetch_add(1, Relaxed);
    if i >= MOST {
        sites.counts[1].fetch_add(1, Relaxed);
        return true;
    }
    let notes = &sites.notes[bank];
    notes[2 * i].store(instruction as u64, Relaxed);
    notes[2 * i + 1].store((kind | (index as u64) << 2 | (page as u64) << 8) + 1, Release);
    true
}

/// The protection `old` as `crate::watch` is to read it at `[at, at + len)`:
/// without the guard flag of this diagnostic in the named ranges.
pub(crate) fn plain(old: u32, at: usize, len: usize) -> u32 {
    match sites() {
        Some(sites) if sites.ranges.iter().any(|r| r.start < at.saturating_add(len.max(1)) && at < r.end) => old & !PAGE_GUARD,
        _ => old,
    }
}

/// Sets the guard flag on the committed read-only or read-write pages of
/// `[from, to)` (page-aligned) that do not have it; the caller holds the
/// guards' lock. Pages set, and pages that could not be.
fn arm(from: usize, to: usize) -> (u64, u64) {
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
    pub(crate) sites: std::collections::BTreeMap<(usize, u8), (u64, Vec<u8>)>,
    /// Per range: pages read first, written first by the title.
    pub(crate) per_range: Vec<[u64; 2]>,
    /// Faults of the layer's copies, notes lost, faults while not armed.
    pub(crate) counts: [u64; 3],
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
        let meta = meta - 1;
        let instruction = notes[2 * i].load(Relaxed) as usize;
        let (kind, index) = ((meta & 3) as u8, ((meta >> 2) & 63) as usize);
        let entry = seen.sites.entry((instruction, kind)).or_default();
        entry.0 += 1;
        if !entry.1.contains(&(index as u8)) {
            entry.1.push(index as u8);
        }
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
    let ranges: Vec<String> = sites
        .ranges
        .iter()
        .zip(&seen.per_range)
        .map(|(r, per)| format!("{:#x}+{:#x}: {} pages read first by the title, {} written first", r.start, r.end - r.start, per[0], per[1]))
        .collect();
    let mut sites_said: Vec<(&(usize, u8), &(u64, Vec<u8>))> = seen.sites.iter().collect();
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

/// Guards set again after the layer's copies, since the last frame.
static AGAIN: AtomicU64 = AtomicU64::new(0);

/// A present ended (`crate::queue`).
pub(crate) fn frame() {
    static BEGAN: OnceLock<std::time::Instant> = OnceLock::new();
    static LEFT: AtomicU64 = AtomicU64::new(0);
    static MADE: AtomicUsize = AtomicUsize::new(0);
    let began = *BEGAN.get_or_init(std::time::Instant::now);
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
        if LEFT.fetch_sub(1, Relaxed) > 1 {
            arm_all(sites);
            return;
        }
        end(sites);
        return;
    }
    if times.get(MADE.load(Relaxed)).is_some_and(|&t| began.elapsed().as_secs() >= t) {
        MADE.fetch_add(1, Relaxed);
        if !crate::safecopy::on() {
            tracing::warn!("read sites (VICTORY_READ_SITES): not armed, VICTORY_SAFE_COPY=0 (the layer's reads would fail on guarded pages)");
            return;
        }
        crate::watch::install();
        rearming();
        let sites = begin(named);
        LEFT.store(*frames, Relaxed);
        ARMED.iter().for_each(|a| a.store(0, Relaxed));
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
        "read sites (VICTORY_READ_SITES) over the window: {reads} pages read first by code that is not the layer's copies; guards taken off; instructions \
         (pages first touched, summed): {}",
        if said.is_empty() { "none".to_owned() } else { said.join("; ") }
    );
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
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, VirtualAlloc, VirtualFree};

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
        // SAFETY: (the whole test) memory of the test's own, released at the end.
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

        let seen = take(sites);
        assert_eq!(seen.per_range, [[2, 1]], "pages 0 and 5 read first, page 2 written first");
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
        assert_eq!(read_at(from + 2 * P + 1), 7);
        assert_eq!(take(sites).per_range, [[1, 0]]);

        end(sites);
        assert!((0..6).all(|p| !guarded(from + p * P)), "every guard flag off at the end");
        // A later window watches other memory: a guard of this one met late
        // is still taken.
        let later = watch(Sites::new(&[(base, base + P)], vec![(from, to)]));
        let information = [0usize, from + 3 * P];
        assert!(fault(GUARD_FAULT, 2, &information, read_at as *const () as usize));
        assert!(!fault(GUARD_FAULT, 2, &[0, base + 7 * P], read_at as *const () as usize));
        assert_eq!(later.counts[2].swap(0, Relaxed), 1);
        let sites = watch(Sites::new(&[(from, to)], Vec::new()));
        assert_eq!(read_at(from + 3 * P), 0);
        write_at(from + P, 1);
        assert_eq!(take(sites).per_range, [[0, 0]]);
        assert_eq!(old, PAGE_READWRITE);
        // SAFETY: the test's own memory.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }

    /// Ranges are named by address or by length; a length stands for every
    /// host copy of exactly that many bytes, once each, unless a range named
    /// by address holds it already.
    #[test]
    fn ranges_named_by_length_are_the_copies_of_that_length() {
        let n = named("0x1000+0x2000, *+0x1412200,*+4096,*+0x1412200,*nonsense,*+0");
        assert_eq!(n, Named { fixed: vec![(0x1000, 0x3000)], lengths: vec![0x141_2200, 4096] });
        assert_eq!(named(""), Named::default());
        let spans = [(0x2_34b3_9600_00, 0x141_2200), (0x9_0000_0000, 0x141_2201), (0x2000, 4096), (0x7000, 4096), (0x7000, 4096), (0x9000, 8192)];
        assert_eq!(resolved(&n, &spans), [(0x1000, 0x3000), (0x7000, 0x8000), (0x2_34b3_9600_00, 0x2_34b3_9600_00 + 0x141_2200)]);
        assert!(resolved(&named("*+5"), &spans).is_empty());
    }
}
