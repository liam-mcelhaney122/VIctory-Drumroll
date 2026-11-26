//! Diagnostics: which code of the title writes the copies that change every
//! frame (`VICTORY_COPY_WRITERS=<frames>`, with `VICTORY_COPY_CHANGES`;
//! builds with diagnostics; off unless set).
//!
//! The copies that change every frame are few and large (`crate::copychanges`
//! says which), and under the write watch nothing says who writes them: the
//! kernel names pages, not instructions. So when a window of the copy changes
//! record ends, what was refreshed of the copies it found written in most
//! frames (those under the write watch, the most written first, up to
//! `VICTORY_COPY_WRITERS_MB`, 256 unless given) is sealed on purpose for the
//! frames asked for: at each present its 4 KiB pages are made read-only, and
//! the first write to each page in the frame faults into the handler of
//! `crate::watch`, which notes the instruction, the return addresses above it
//! (as the system unwinds them) and the copy, gives the page back and lets
//! the write happen. A page costs one fault a frame; the frames of the window
//! are slower by that, and nothing else changes: no write is held back, and
//! the write watch sees it as always.
//!
//! At the end every page is writable again and the sites are logged, the
//! busiest first: pages first written a frame, the instruction as
//! `<module file>+<offset>`, its callers, and which copies it wrote; and for
//! each copy its sites. `VICTORY_COPY_WRITERS=<frames>,<file>` writes all of
//! them to `<file>.<n>.tsv` too.
//!
//! View memory is guarded already (`crate::watch`), and its write faults are
//! noted in the same frames with their callers: the fault book
//! (`VICTORY_FAULT_BOOK`) names the instruction, which for a third of them
//! is the system's `memcpy`; the caller is who owns the buffer. Each is
//! logged with one address it wrote and the title buffer the card reads those
//! bytes in (the title writes through other views than its draws name).
//!
//! What it does not see: the second writer of a page in a frame; writes the
//! kernel makes for the title (the announced ones open the pages first,
//! `crate::seal::writing`); pages a seal holds (they are left to it).
#![cfg(feature = "diagnostics")]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, PAGE_READONLY, PAGE_READWRITE, VirtualProtect, VirtualQuery,
};

use crate::seal::Pages;

const KP: usize = 4096;
/// Return addresses kept above the instruction.
const CALLERS: usize = 6;

/// A range of a copy to find the writers of: its pages, and the copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) first: usize,
    pub(crate) last: usize,
    pub(crate) start: usize,
    pub(crate) len: usize,
}

/// The pages armed in this frame: set under the guards' lock ahead of the
/// protection, cleared by the fault that opens the page.
static ARMED: Pages = Pages::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);
static TARGETS: Mutex<Vec<Target>> = Mutex::new(Vec::new());
/// Frames left, frames done.
static LEFT: AtomicU64 = AtomicU64::new(0);
static DONE: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
struct Notes {
    /// By the instruction and its callers: pages first written, and one
    /// address written.
    chains: HashMap<[usize; CALLERS + 1], (u64, usize)>,
    /// By the instruction and the copy's start: pages first written.
    copies: HashMap<(usize, usize), u64>,
    /// Pages armed, pages that could not be, faults.
    counts: [u64; 3],
    /// Of the write faults on guarded view memory, by the instruction and its
    /// callers: how many, and some addresses written.
    guards: HashMap<[usize; CALLERS + 1], (u64, [usize; 4])>,
    /// Of both, by the instruction and its callers: those written while the
    /// thread was in a lock of its own that held the address
    /// (`crate::port_locks`, the lock census).
    locked: HashMap<[usize; CALLERS + 1], u64>,
}

static NOTES: Mutex<Option<Notes>> = Mutex::new(None);

/// The settings: frames, megabytes, the file.
fn settings() -> Option<&'static (u64, usize, Option<String>)> {
    static SETTINGS: OnceLock<Option<(u64, usize, Option<String>)>> = OnceLock::new();
    SETTINGS
        .get_or_init(|| {
            let value = std::env::var("VICTORY_COPY_WRITERS").ok().filter(|v| !v.is_empty() && v != "0")?;
            let (frames, file) = match value.split_once(',') {
                Some((frames, file)) => (frames, Some(file.to_owned())),
                None => (value.as_str(), None),
            };
            let frames = frames.trim().parse::<u64>().ok().filter(|f| *f > 0)?;
            let mb = std::env::var("VICTORY_COPY_WRITERS_MB").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(256);
            tracing::warn!(
                frames,
                mb,
                "copy writers (VICTORY_COPY_WRITERS): after each window of the copy changes record, the copies it found written in most frames are made read-only at every present for the frames asked for"
            );
            Some((frames, mb << 20, file))
        })
        .as_ref()
}

/// Whether the copy changes record is to hand over its hot copies.
pub(crate) fn wanted() -> bool {
    settings().is_some()
}

/// Whether pages are armed now.
pub(crate) fn active() -> bool {
    ACTIVE.load(Relaxed)
}

/// Of `hot` (what was refreshed of a copy as `(from, to)`, the copy's start
/// and length, the bytes written of it in the record's window), the most
/// written first up to `most` bytes: their pages, in order of address, none
/// twice.
pub(crate) fn choose(mut hot: Vec<(usize, usize, usize, usize, u64)>, most: usize) -> Vec<Target> {
    hot.sort_unstable_by_key(|h| std::cmp::Reverse(h.4));
    let mut taken = 0usize;
    let mut targets: Vec<Target> = Vec::new();
    for (from, to, start, len, _) in hot {
        let (first, last) = (from / KP, to.div_ceil(KP));
        if first >= last || last > Pages::LIMIT || taken + (last - first) * KP > most {
            continue;
        }
        taken += (last - first) * KP;
        targets.push(Target { first, last, start, len });
    }
    targets.sort_unstable_by_key(|t| (t.first, t.last));
    // Pages two of them hold go to the first.
    let mut reached = 0;
    for t in &mut targets {
        t.first = t.first.max(reached);
        reached = reached.max(t.last);
    }
    targets.retain(|t| t.first < t.last);
    targets
}

/// A window of the copy changes record ended: `hot` are its hot copies (see
/// [`choose`]).
pub(crate) fn begin(hot: Vec<(usize, usize, usize, usize, u64)>) {
    let Some(&(frames, most, _)) = settings() else {
        return;
    };
    if ACTIVE.load(Relaxed) {
        return;
    }
    let targets = choose(hot, most);
    if targets.is_empty() {
        tracing::info!("copy writers (VICTORY_COPY_WRITERS): no copy under the write watch was written in most frames of the window; the write faults on guarded memory are noted");
    }
    crate::watch::install();
    let bytes: usize = targets.iter().map(|t| (t.last - t.first) * KP).sum();
    tracing::info!(
        copies = targets.len(),
        mb = bytes >> 20,
        frames,
        "copy writers (VICTORY_COPY_WRITERS): these copies' pages are read-only from each present to their first write"
    );
    *TARGETS.lock().unwrap_or_else(|e| e.into_inner()) = targets;
    *NOTES.lock().unwrap_or_else(|e| e.into_inner()) = Some(Notes::default());
    DONE.store(0, Relaxed);
    LEFT.store(frames, Relaxed);
    ACTIVE.store(true, Relaxed);
    arm();
}

/// The region at `at`.
fn query(at: usize) -> Option<MEMORY_BASIC_INFORMATION> {
    // SAFETY: plain data the query fills in.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out pointer of the right size.
    (unsafe { VirtualQuery(at as *const _, &mut info, size_of_val(&info)) } != 0).then_some(info)
}

/// Makes the targets' pages read-only: those that are committed private
/// read-write memory now, that no seal holds, and that the kernel does not
/// write for the title.
fn arm() {
    let targets = TARGETS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let (mut armed, mut not) = (0u64, 0u64);
    for t in &targets {
        let pages = (t.last - t.first) as u64;
        if crate::seal::any_sealed(t.first, t.last) {
            not += pages;
            continue;
        }
        let done = crate::watch::sealing(t.first * KP, t.last * KP, || {
            let (mut at, end) = (t.first * KP, t.last * KP);
            let mut set = 0;
            while at < end {
                let Some(info) = query(at) else {
                    break;
                };
                let to = (info.BaseAddress as usize).saturating_add(info.RegionSize).min(end).max(at + KP);
                if info.State == MEM_COMMIT && info.Type == MEM_PRIVATE && info.Protect == PAGE_READWRITE {
                    // Ahead of the protection: the fault finds the bits.
                    ARMED.set(at / KP, to / KP);
                    let mut old = 0;
                    // SAFETY: committed private memory of the title's; only
                    // its protection changes, and a write to it faults into
                    // the handler of `crate::watch`, which finds the bits.
                    if unsafe { VirtualProtect(at as *const _, to - at, PAGE_READONLY, &mut old) } != 0 {
                        set += (to - at) / KP;
                    } else {
                        ARMED.clear(at / KP, to / KP);
                    }
                }
                at = to;
            }
            armed += set as u64;
            true
        });
        if !done {
            not += pages;
        }
    }
    if let Some(notes) = NOTES.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        notes.counts[0] += armed;
        notes.counts[1] += not;
    }
}

/// Gives every armed page of `[first, last)` back, and clears its bit.
fn disarm(first: usize, last: usize) {
    let mut page = first;
    while page < last {
        if !ARMED.get(page) {
            page += 1;
            continue;
        }
        let mut end = page + 1;
        while end < last && ARMED.get(end) {
            end += 1;
        }
        let mut old = 0;
        // SAFETY: pages this module made read-only; only their protection
        // changes. (What is not one region any more: page by page.)
        if unsafe { VirtualProtect((page * KP) as *const _, (end - page) * KP, PAGE_READWRITE, &mut old) } == 0 {
            for one in page..end {
                if query(one * KP).is_some_and(|info| info.State == MEM_COMMIT && info.Protect == PAGE_READONLY) {
                    // SAFETY: as above.
                    unsafe { VirtualProtect((one * KP) as *const _, KP, PAGE_READWRITE, &mut old) };
                }
            }
        }
        // (After the pages are writable: see `fault`.)
        ARMED.clear(page, end);
        page = end;
    }
}

/// From the exception handler of `crate::watch`, for a write that faulted at
/// `at`: whether the page was armed. It is given back, the write is noted,
/// and the caller lets the instruction run again.
pub(crate) fn fault(at: usize, instruction: usize) -> bool {
    let page = at / KP;
    if !ARMED.get(page) {
        return false;
    }
    // The page is given back first and its bit taken after: several threads
    // fault on one page at once (the title fills a table from its job
    // threads), and one that finds the bit gone must find the page writable.
    // With the bit taken first, the second thread found neither and its
    // fault was nobody's (run writes-changes-1 ended so).
    let mut old = 0;
    // SAFETY: a page this module made read-only.
    unsafe { VirtualProtect((page * KP) as *const _, KP, PAGE_READWRITE, &mut old) };
    // Noted by the one that takes the bit.
    if !ARMED.take(page) {
        return true;
    }
    let chain = chain_of(instruction);
    let locked = crate::port_locks::under_lock(at);
    let copy = {
        let targets = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
        let i = targets.partition_point(|t| t.last <= page);
        targets.get(i).filter(|t| t.first <= page).map_or(0, |t| t.start)
    };
    if let Some(notes) = NOTES.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        notes.counts[2] += 1;
        let e = notes.chains.entry(chain).or_insert((0, at));
        e.0 += 1;
        if locked {
            *notes.locked.entry(chain).or_default() += 1;
        }
        *notes.copies.entry((instruction, copy)).or_default() += 1;
    }
    true
}

/// The faulting `instruction` and the return addresses above it, from inside
/// the exception handler: the system unwinds through its own dispatch to the
/// instruction as it stood.
fn chain_of(instruction: usize) -> [usize; CALLERS + 1] {
    let mut frames = [0usize; 32];
    // SAFETY: room for that many return addresses.
    let n = unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace(0, frames.len() as u32, frames.as_mut_ptr().cast(), std::ptr::null_mut())
    } as usize;
    let mut chain = [0usize; CALLERS + 1];
    chain[0] = instruction;
    if let Some(i) = frames[..n].iter().position(|&f| f == instruction) {
        for (to, from) in chain[1..].iter_mut().zip(&frames[i + 1..n]) {
            *to = *from;
        }
    }
    chain
}

/// From the exception handler of `crate::watch`: a write of the title's at
/// `at` opened a guarded block of view memory. Noted while a window is on.
pub(crate) fn guarded(at: usize, instruction: usize) {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    let chain = chain_of(instruction);
    let locked = crate::port_locks::under_lock(at);
    if let Some(notes) = NOTES.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        if locked {
            *notes.locked.entry(chain).or_default() += 1;
        }
        let e = notes.guards.entry(chain).or_insert((0, [0; 4]));
        if let Some(place) = e.1.get_mut(e.0 as usize) {
            *place = at;
        }
        e.0 += 1;
    }
}

/// A write into `[at, at + len)` that does not fault into the handler is
/// about to come (`crate::seal::writing`), or the memory goes: its armed
/// pages are given back.
pub(crate) fn opening(at: usize, len: usize) {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    let (first, last) = (at / KP, at.saturating_add(len).div_ceil(KP).min(Pages::LIMIT));
    if first < last && ARMED.any(first, last) {
        // (A range of a file read can be all there is: only the targets'.)
        let targets = TARGETS.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for t in targets.iter().filter(|t| t.first < last && first < t.last) {
            disarm(t.first.max(first), t.last.min(last));
        }
    }
}

/// A present ended (`crate::queue`).
pub(crate) fn frame() {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    DONE.fetch_add(1, Relaxed);
    if LEFT.fetch_sub(1, Relaxed) > 1 {
        arm();
        return;
    }
    ACTIVE.store(false, Relaxed);
    let targets = std::mem::take(&mut *TARGETS.lock().unwrap_or_else(|e| e.into_inner()));
    for t in &targets {
        disarm(t.first, t.last);
    }
    let Some(notes) = NOTES.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    static MADE: AtomicU64 = AtomicU64::new(0);
    say(&notes, &targets, DONE.load(Relaxed), MADE.fetch_add(1, Relaxed));
}

/// The window's sites, logged (and written).
fn say(notes: &Notes, targets: &[Target], frames: u64, n: u64) {
    let f = frames.max(1) as f64;
    let name = crate::seal::name_of;
    let copy_of = |start: usize| targets.iter().find(|t| t.start == start).map_or_else(|| format!("{start:#x}"), |t| format!("{:#x}+{:#x}", t.start, t.len));
    tracing::info!(
        "copy writers (VICTORY_COPY_WRITERS) over {frames} frames: {:.0} pages a frame read-only at the present ({:.0} could not be), {:.0} first \
         writes a frame at {} instructions (by their callers: {})",
        notes.counts[0] as f64 / f,
        notes.counts[1] as f64 / f,
        notes.counts[2] as f64 / f,
        notes.copies.keys().map(|k| k.0).collect::<std::collections::HashSet<_>>().len(),
        notes.chains.len(),
    );
    // By instruction: pages, and the copies.
    let mut by_site: HashMap<usize, (u64, Vec<(usize, u64)>)> = HashMap::new();
    for (&(site, copy), &pages) in &notes.copies {
        let e = by_site.entry(site).or_default();
        e.0 += pages;
        e.1.push((copy, pages));
    }
    let mut sites: Vec<(usize, (u64, Vec<(usize, u64)>))> = by_site.into_iter().collect();
    sites.sort_unstable_by_key(|(_, (pages, _))| std::cmp::Reverse(*pages));
    for (site, (pages, copies)) in sites.iter_mut().take(40) {
        copies.sort_unstable_by_key(|c| std::cmp::Reverse(c.1));
        let of: Vec<String> = copies.iter().take(4).map(|&(copy, pages)| format!("{} {:.1}", copy_of(copy), pages as f64 / f)).collect();
        // Its busiest callers.
        let mut chains: Vec<(&[usize; CALLERS + 1], &(u64, usize))> = notes.chains.iter().filter(|(chain, _)| chain[0] == *site).collect();
        chains.sort_unstable_by_key(|(_, (pages, _))| std::cmp::Reverse(*pages));
        let callers: Vec<String> = chains
            .iter()
            .take(3)
            .map(|(chain, (pages, at))| {
                let above: Vec<String> = chain[1..].iter().take_while(|&&a| a != 0).map(|&a| name(a)).collect();
                format!(
                    "{:.1} a frame ({:.1} of them under a lock of the thread's; one wrote {at:#x}) from {}",
                    *pages as f64 / f,
                    notes.locked.get(*chain).copied().unwrap_or(0) as f64 / f,
                    if above.is_empty() { "?".to_owned() } else { above.join(" < ") }
                )
            })
            .collect();
        tracing::info!(
            "copy writers: {:.1} pages a frame first written by {}; copies: {}; callers: {}",
            *pages as f64 / f,
            name(*site),
            of.join(", "),
            callers.join(" | ")
        );
    }
    // By copy: its sites.
    let mut by_copy: HashMap<usize, Vec<(usize, u64)>> = HashMap::new();
    for (&(site, copy), &pages) in &notes.copies {
        by_copy.entry(copy).or_default().push((site, pages));
    }
    let mut copies: Vec<(usize, Vec<(usize, u64)>)> = by_copy.into_iter().collect();
    copies.sort_unstable_by_key(|(_, sites)| std::cmp::Reverse(sites.iter().map(|s| s.1).sum::<u64>()));
    for (copy, sites) in copies.iter_mut().take(24) {
        sites.sort_unstable_by_key(|s| std::cmp::Reverse(s.1));
        let all: u64 = sites.iter().map(|s| s.1).sum();
        let of: Vec<String> = sites.iter().take(6).map(|&(site, pages)| format!("{} {:.1}", name(site), pages as f64 / f)).collect();
        tracing::info!("copy writers: copy {}: {:.1} pages a frame first written, at {} instructions: {}", copy_of(*copy), all as f64 / f, sites.len(), of.join(", "));
    }
    // Guarded view memory: the faults, by instruction and callers.
    let mut guards: Vec<(&[usize; CALLERS + 1], &(u64, [usize; 4]))> = notes.guards.iter().collect();
    guards.sort_unstable_by_key(|(_, (faults, _))| std::cmp::Reverse(*faults));
    let all: u64 = guards.iter().map(|g| g.1.0).sum();
    tracing::info!("copy writers: write faults on guarded view memory in those frames: {:.1} a frame at {} instructions and callers", all as f64 / f, guards.len());
    // What the card reads the bytes written at `at` in: the title buffers that
    // hold the address, at whichever view of its page.
    let read_in = |at: usize| -> String {
        const K64: usize = 64 << 10;
        let mut views = crate::inplace::pages_of(at & !(K64 - 1));
        if views.is_empty() {
            views.push(at & !(K64 - 1));
        }
        let mut found: Vec<String> = views
            .iter()
            .filter_map(|&view| {
                let address = (view + at % K64) as u64;
                crate::shadow::extent(address).map(|(start, len)| format!("{start:#x}+{len:#x} at +{:#x}", address - start))
            })
            .collect();
        found.dedup();
        if found.is_empty() { format!("no title buffer; views {views:x?}") } else { found.join(", ") }
    };
    let guard_line = |chain: &[usize; CALLERS + 1], faults: u64, wrote: &[usize; 4]| {
        let above: Vec<String> = chain[1..].iter().take_while(|&&a| a != 0).map(|&a| name(a)).collect();
        let places: Vec<String> = wrote.iter().filter(|&&at| at != 0).take(2).map(|&at| format!("{at:#x} ({})", read_in(at))).collect();
        format!(
            "{:.2} a frame ({:.2} of them under a lock of the thread's) by {} from {}; wrote {}",
            faults as f64 / f,
            notes.locked.get(chain).copied().unwrap_or(0) as f64 / f,
            name(chain[0]),
            if above.is_empty() { "?".to_owned() } else { above.join(" < ") },
            places.join("; ")
        )
    };
    for (chain, (faults, wrote)) in guards.iter().take(48) {
        tracing::info!("copy writers: guarded: {}", guard_line(chain, *faults, wrote));
    }
    if let Some((_, _, Some(file))) = settings() {
        use std::fmt::Write;
        let mut out = String::from("pages\tunder_lock\tsite\tone_address\tcallers\n");
        let mut chains: Vec<(&[usize; CALLERS + 1], &(u64, usize))> = notes.chains.iter().collect();
        chains.sort_unstable_by_key(|(_, (pages, _))| std::cmp::Reverse(*pages));
        for (chain, (pages, at)) in chains {
            let above: Vec<String> = chain[1..].iter().take_while(|&&a| a != 0).map(|&a| name(a)).collect();
            let _ = writeln!(out, "{pages}\t{}\t{}\t{at:#x}\t{}", notes.locked.get(chain).copied().unwrap_or(0), name(chain[0]), above.join(" < "));
        }
        out.push_str("\npages\tsite\tcopy\n");
        let mut rows: Vec<(&(usize, usize), &u64)> = notes.copies.iter().collect();
        rows.sort_unstable_by_key(|(_, pages)| std::cmp::Reverse(**pages));
        for ((site, copy), pages) in rows {
            let _ = writeln!(out, "{pages}\t{}\t{}", name(*site), copy_of(*copy));
        }
        out.push_str("\nguarded view memory: faults over the window, the line\n");
        for (chain, (faults, wrote)) in &guards {
            let _ = writeln!(out, "{faults}\t{}", guard_line(chain, *faults, wrote));
        }
        let file = format!("{file}.{n}.tsv");
        match std::fs::write(&file, out) {
            Ok(()) => tracing::info!(file, frames, "copy writers: every site written (pages are sums over the window's frames)"),
            Err(e) => tracing::warn!(file, %e, "copy writers: the sites were not written"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, VirtualAlloc, VirtualFree};

    #[test]
    fn the_most_written_copies_are_chosen_up_to_the_megabytes_and_no_page_twice() {
        let hot = vec![
            // (from, to, start, len, written)
            (10 * KP + 5, 14 * KP, 10 * KP, 8 * KP, 500),
            (13 * KP, 20 * KP, 13 * KP, 7 * KP, 900),
            (40 * KP, 300 * KP, 40 * KP, 260 * KP, 700),
            (30 * KP, 31 * KP, 30 * KP, KP, 1),
        ];
        // Room for the two most written but one, which is too long.
        let targets = choose(hot.clone(), 12 * KP);
        assert_eq!(
            targets,
            [Target { first: 10, last: 14, start: 10 * KP, len: 8 * KP }, Target { first: 14, last: 20, start: 13 * KP, len: 7 * KP }, Target {
                first: 30,
                last: 31,
                start: 30 * KP,
                len: KP
            }]
        );
        assert_eq!(choose(hot, 7 * KP).len(), 1);
    }

    #[inline(never)]
    fn write_at(at: usize, v: u8) {
        // SAFETY: committed memory of the test's.
        unsafe { std::ptr::write_volatile(at as *mut u8, v) }
    }

    /// Several threads write one armed page at the same moment: all of them
    /// go on, and the page is noted once (run writes-changes-1 ended at the
    /// second thread's fault).
    #[test]
    fn threads_that_write_one_armed_page_at_once_all_go_on() {
        crate::watch::install();
        // SAFETY: (all of the test) its own memory.
        let at = unsafe { VirtualAlloc(std::ptr::null(), 4 * KP, MEM_RESERVE | MEM_COMMIT | 0x20_0000, PAGE_READWRITE) } as usize;
        assert_ne!(at, 0);
        let p = at / KP;
        for round in 0..300usize {
            ARMED.set(p + 1, p + 2);
            let mut old = 0;
            // SAFETY: as above.
            assert_ne!(unsafe { VirtualProtect((at + KP) as *const _, KP, PAGE_READONLY, &mut old) }, 0);
            let together = std::sync::Arc::new(std::sync::Barrier::new(6));
            let threads: Vec<_> = (0..6usize)
                .map(|t| {
                    let together = together.clone();
                    std::thread::spawn(move || {
                        together.wait();
                        write_at(at + KP + 64 * t + round, t as u8 + 1);
                    })
                })
                .collect();
            for thread in threads {
                thread.join().unwrap();
            }
            assert!(!ARMED.get(p + 1));
            assert_eq!(query(at + KP).unwrap().Protect, PAGE_READWRITE);
        }
        // SAFETY: as above.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }

    /// Armed pages fault at their first write, once each: the instruction is
    /// noted with its callers and the copy, the write happens, and at the end
    /// every page is writable again.
    #[test]
    fn the_first_write_to_each_page_is_noted_with_its_callers() {
        crate::watch::install();
        // SAFETY: (all of the test) its own memory.
        let at = unsafe { VirtualAlloc(std::ptr::null(), 8 * KP, MEM_RESERVE | MEM_COMMIT | 0x20_0000, PAGE_READWRITE) } as usize;
        assert_ne!(at, 0);
        let p = at / KP;
        let protection = |page: usize| query(page * KP).unwrap().Protect;
        *TARGETS.lock().unwrap() = vec![Target { first: p + 1, last: p + 4, start: at + KP, len: 3 * KP }, Target { first: p + 5, last: p + 7, start: at + 5 * KP, len: 2 * KP }];
        *NOTES.lock().unwrap() = Some(Notes::default());
        ACTIVE.store(true, Relaxed);
        arm();
        assert!((1..4).chain(5..7).all(|k| protection(p + k) == PAGE_READONLY));
        assert!([0, 4, 7].iter().all(|&k| protection(p + k) == PAGE_READWRITE));
        write_at(at + KP + 9, 1);
        write_at(at + KP + 10, 2);
        write_at(at + 6 * KP, 3);
        write_at(at, 4);
        // SAFETY: as above.
        assert_eq!(unsafe { ((at + KP + 9) as *const u8).read() }, 1);
        assert_eq!(protection(p + 1), PAGE_READWRITE);
        assert_eq!(protection(p + 2), PAGE_READONLY);
        // An announced write opens what it covers without a note.
        opening(at + 2 * KP + 5, 10);
        assert_eq!(protection(p + 2), PAGE_READWRITE);
        {
            let notes = NOTES.lock().unwrap();
            let notes = notes.as_ref().unwrap();
            assert_eq!(notes.counts, [5, 0, 2]);
            let here = write_at as *const () as usize;
            assert!(notes.chains.keys().all(|chain| chain[0].abs_diff(here) < 4096), "the instruction is in `write_at`");
            // Its caller is this test.
            assert!(notes.chains.keys().all(|chain| chain[1] != 0), "callers are found: {:x?}", notes.chains.keys().collect::<Vec<_>>());
            let mut copies: Vec<(usize, u64)> = notes.copies.iter().map(|(k, v)| (k.1, *v)).collect();
            copies.sort_unstable();
            assert_eq!(copies, [(at + KP, 1), (at + 5 * KP, 1)]);
        }
        // The next frame: armed again, and at the end nothing is.
        arm();
        assert_eq!(protection(p + 1), PAGE_READONLY);
        LEFT.store(1, Relaxed);
        frame();
        assert!((0..8).all(|k| protection(p + k) == PAGE_READWRITE));
        assert!(!ARMED.any(p, p + 8));
        write_at(at + KP, 5);
        // SAFETY: as above.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }
}
