//! `VICTORY_MEMORY_ANNOUNCED=check`: the answers of the `=1` form tested
//! against the kernel's, asking by asking.
//!
//! The memory stays watched. Every asking that touches announced memory
//! (`super::ANNOUNCED`) is answered as `=1` answers it, cut where `=1` cuts:
//! one wholly inside one region or inside regions side by side (a joined
//! asking over the directory and the arena after it) takes the announcements
//! made since; one that crosses into other memory is refused. For the same
//! range the kernel is asked, allocation by allocation (one asking over two
//! allocations the kernel refuses), and the two answers are compared page by
//! page:
//!
//! - a 4 KiB part the kernel found written that no announcement (and no
//!   landing) covers is a **miss**: counted by region and asker, with the
//!   frames since that region was asked before (the write lies in them), and
//!   the part is guarded (read-only, at most [`ARMED_MOST`] at once, [`ARMED_EVER`] in
//!   all) so that the next write to it names its writer ([`trap`]);
//! - a missed part announced later is **late** (by the frames between);
//! - an announced part the kernel did not find written, and found written
//!   only at a later asking with no announcement between, is **early**: `=1`
//!   sent it before the write the kernel saw (or a second write was not
//!   announced; the kernel cannot tell the two apart).
//!
//! The caller is answered with both answers joined, so the run itself goes
//! the way `=1` goes (joined askings answered, not refused and halved) with
//! nothing lost. Tables are bounded; they are said at the close request and at
//! the run's end ([`report`]).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::{KERNEL_PAGE, PAGE};
use crate::portline::Ranges;

/// Rows of the miss table, at most (the rest go to the last row).
const ROWS: usize = 32;
/// Parts guarded to catch their writer at once, and in all.
pub(super) const ARMED_MOST: usize = 16;
const ARMED_EVER: u64 = 64;
/// Writers named, at most.
const WRITERS: usize = 32;

/// A row of misses: region, asker, counts.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct MissRow {
    pub(super) region: u64,
    pub(super) caller: u8,
    pub(super) parts: u64,
    pub(super) pages: u64,
    pub(super) joined: u64,
    /// The most frames since the region was asked before (the write lies in them).
    pub(super) window: u64,
    pub(super) first_page: usize,
}

/// What the check keeps between askings.
pub(super) struct State {
    /// Per region (its start), the frame it was last asked in.
    asked: Mutex<BTreeMap<u64, u64>>,
    /// Missed parts not announced yet: page, (parts, frame of the asking).
    missed: Mutex<BTreeMap<usize, (u16, u64)>>,
    /// Parts `=1` answered that the kernel did not find: page, (parts, frame).
    extra: Mutex<BTreeMap<usize, (u16, u64)>>,
    pub(super) rows: Mutex<Vec<MissRow>>,
    /// Late parts by frames after the miss: 0, 1, 2, 3 or more.
    pub(super) late: [AtomicU64; 4],
    /// Early parts by frames after the answer: 0, 1, 2, 3 or more.
    pub(super) early: [AtomicU64; 4],
}

impl State {
    pub(super) const fn new() -> State {
        State {
            asked: Mutex::new(BTreeMap::new()),
            missed: Mutex::new(BTreeMap::new()),
            extra: Mutex::new(BTreeMap::new()),
            rows: Mutex::new(Vec::new()),
            late: [const { AtomicU64::new(0) }; 4],
            early: [const { AtomicU64::new(0) }; 4],
        }
    }
}

pub(super) static STATE: State = State::new();

/// What one checked asking found.
#[derive(Debug, Default)]
pub(super) struct Checked {
    /// What the caller is told (`None`: refused).
    pub(super) answer: Option<Vec<(usize, u16)>>,
    /// Whether `=1` would refuse it (crosses into other memory).
    pub(super) partial: bool,
    /// Whether it spans regions side by side.
    pub(super) joined: bool,
    pub(super) misses: Vec<(usize, u16)>,
    pub(super) extra: usize,
    pub(super) early: u64,
    pub(super) region: (u64, u64),
}

fn bucket(frames: u64) -> usize {
    frames.min(3) as usize
}

pub(super) fn parts_in(m: &[(usize, u16)]) -> u64 {
    m.iter().map(|p| u64::from(p.1.count_ones())).sum()
}

/// The kernel's answer for pages `[first, last)`, asked allocation by
/// allocation as `ranges` lay them out: `None` if one piece is refused.
fn kernel_by_region(ranges: &Ranges, first: usize, last: usize) -> Option<Vec<(usize, u16)>> {
    let mut out = Vec::new();
    let mut at = first;
    while at < last {
        let ((_, e), _) = ranges.overlap((at * PAGE) as u64, (at * PAGE + 1) as u64)?;
        let to = last.min((e as usize).div_ceil(PAGE));
        out.extend(super::kernel_walk(at, to)?);
        at = to;
    }
    Some(out)
}

/// The check of one asking of pages `[first, last)` by `caller` in `frame`
/// (state, announcements and landings passed in: the tests give their own).
pub(super) fn check(
    ranges: &Ranges,
    parts: &Mutex<BTreeMap<usize, u16>>,
    landed: &Mutex<BTreeMap<usize, u16>>,
    state: &State,
    first: usize,
    last: usize,
    caller: u8,
    frame: u64,
) -> Checked {
    let (start, end) = ((first * PAGE) as u64, (last * PAGE) as u64);
    let Some((region, whole)) = ranges.overlap(start, end) else {
        return Checked { answer: super::kernel_walk(first, last), ..Checked::default() };
    };
    let covered = whole || ranges.covers(start, end);
    if !covered {
        // `=1` refuses it; the kernel is asked as without the switch.
        return Checked { answer: super::kernel_walk(first, last), partial: true, region, ..Checked::default() };
    }
    // `=1`'s answer.
    let one = super::take_between(parts, first, last);
    let lands = super::take_between(landed, first, last);
    let Some(kernel) = kernel_by_region(ranges, first, last) else {
        // (Not expected: our own allocations. The announcements go back.)
        let mut p = parts.lock().unwrap_or_else(|e| e.into_inner());
        for (page, bits) in one {
            *p.entry(page).or_insert(0) |= bits;
        }
        return Checked { answer: None, joined: !whole, region, ..Checked::default() };
    };
    let (found_unannounced, extra) = super::announced_compare(&kernel, &one, &lands);
    // Early: announced and answered before, found written only now, with
    // no announcement in this answer (not a miss: `=1` sent the page then).
    let mut early = 0u64;
    let mut early_parts: BTreeMap<usize, u16> = BTreeMap::new();
    {
        let told: BTreeMap<usize, u16> = one.iter().copied().collect();
        let mut x = state.extra.lock().unwrap_or_else(|e| e.into_inner());
        for &(page, bits) in &kernel {
            if let Some(&(was, at)) = x.get(&page) {
                let now = was & bits & !told.get(&page).copied().unwrap_or(0);
                if now != 0 {
                    early += u64::from(now.count_ones());
                    state.early[bucket(frame.saturating_sub(at))].fetch_add(u64::from(now.count_ones()), Relaxed);
                    early_parts.insert(page, now);
                    let left = was & !now;
                    if left == 0 {
                        x.remove(&page);
                    } else {
                        x.insert(page, (left, at));
                    }
                }
            }
        }
        let found: BTreeMap<usize, u16> = kernel.iter().copied().collect();
        for &(page, bits) in &one {
            let not_found = bits & !found.get(&page).copied().unwrap_or(0);
            if not_found != 0 {
                let e = x.entry(page).or_insert((0, frame));
                *e = (e.0 | not_found, frame);
            }
        }
    }
    let misses: Vec<(usize, u16)> = found_unannounced
        .into_iter()
        .filter_map(|(page, bits)| {
            let left = bits & !early_parts.get(&page).copied().unwrap_or(0);
            (left != 0).then_some((page, left))
        })
        .collect();
    // Per region the asking covers, the frames since it was asked before
    // (a write it finds lies in them).
    let mut windows: Vec<(u64, u64)> = Vec::new();
    {
        let mut a = state.asked.lock().unwrap_or_else(|e| e.into_inner());
        let mut at = start;
        while at < end {
            let Some(((s, e), _)) = ranges.overlap(at, at + 1) else { break };
            let before = a.insert(s, frame).unwrap_or(frame);
            windows.push((s, frame.saturating_sub(before)));
            at = e;
        }
    }
    if !misses.is_empty() {
        let mut m = state.missed.lock().unwrap_or_else(|e| e.into_inner());
        for &(page, bits) in &misses {
            let e = m.entry(page).or_insert((0, frame));
            *e = (e.0 | bits, frame);
        }
        drop(m);
        let mut rows = state.rows.lock().unwrap_or_else(|e| e.into_inner());
        for &(page, bits) in &misses {
            // The region that holds the page, and its window.
            let held = ranges.overlap((page * PAGE) as u64, (page * PAGE + 1) as u64).map_or(region, |r| r.0);
            let window = windows.iter().find(|w| w.0 == held.0).map_or(0, |w| w.1);
            let i = match rows.iter().position(|r| r.region == held.0 && r.caller == caller) {
                Some(i) => i,
                None if rows.len() < ROWS => {
                    rows.push(MissRow { region: held.0, caller, first_page: page, ..MissRow::default() });
                    rows.len() - 1
                }
                // (Full: the last row takes the rest.)
                None => ROWS - 1,
            };
            let r = &mut rows[i];
            r.parts += u64::from(bits.count_ones());
            r.pages += 1;
            r.joined += u64::from(!whole);
            r.window = r.window.max(window);
        }
    }
    let answer = Some(super::merge_parts(&kernel, &one));
    Checked { answer, partial: false, joined: !whole, misses, extra, early, region }
}

/// An announcement of `[at, at + len)`: missed parts it covers are late.
pub(super) fn announced(state: &State, at: usize, len: usize, frame: u64) -> u64 {
    let mut m = state.missed.lock().unwrap_or_else(|e| e.into_inner());
    if m.is_empty() {
        return 0;
    }
    let mut late = 0;
    for (page, bits) in super::parts_of(at, len) {
        if let Some(&(was, when)) = m.get(&page) {
            let now = was & bits;
            if now != 0 {
                late += u64::from(now.count_ones());
                state.late[bucket(frame.saturating_sub(when))].fetch_add(u64::from(now.count_ones()), Relaxed);
                if was & !now == 0 {
                    m.remove(&page);
                } else {
                    m.insert(page, (was & !now, when));
                }
            }
        }
    }
    late
}

// ---------------------------------------------------------------------------
// The first writer of a missed part.

/// A guarded part: its address, the protection before, the frame, the asker.
struct Armed {
    at: usize,
    old: u32,
}

static ARMED: Mutex<Vec<Armed>> = Mutex::new(Vec::new());
static ARMED_SO_FAR: AtomicU64 = AtomicU64::new(0);
/// Whether any part is guarded now (one load on every write fault).
static ANY_ARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A writer caught: the instruction, return addresses, the part, how often.
#[derive(Clone, Debug)]
pub(super) struct Writer {
    pub(super) instruction: usize,
    pub(super) stack: [usize; 12],
    pub(super) at: usize,
    pub(super) times: u64,
}

pub(super) static CAUGHT: Mutex<Vec<Writer>> = Mutex::new(Vec::new());

/// Guards the 4 KiB parts of `misses` read-only (bounded), unless a seal
/// holds one: its fault is the seal's.
pub(super) fn arm(misses: &[(usize, u16)]) {
    use windows_sys::Win32::System::Memory::{PAGE_READONLY, VirtualProtect};
    let mut armed = ARMED.lock().unwrap_or_else(|e| e.into_inner());
    for &(page, bits) in misses {
        for k in 0..(PAGE / KERNEL_PAGE) {
            if bits >> k & 1 == 0 {
                continue;
            }
            let at = page * PAGE + k * KERNEL_PAGE;
            if armed.len() >= ARMED_MOST || ARMED_SO_FAR.load(Relaxed) >= ARMED_EVER {
                return;
            }
            if armed.iter().any(|a| a.at == at) || crate::seal::any_sealed(at / KERNEL_PAGE, at / KERNEL_PAGE + 1) {
                continue;
            }
            let mut old = 0;
            // SAFETY: a committed page of memory of ours (announced memory);
            // only its protection changes, and a write to it faults into
            // `trap`, which gives it back.
            if unsafe { VirtualProtect(at as *const _, KERNEL_PAGE, PAGE_READONLY, &mut old) } != 0 {
                armed.push(Armed { at, old });
                ARMED_SO_FAR.fetch_add(1, Relaxed);
                ANY_ARMED.store(true, Relaxed);
            }
        }
    }
}

/// A write fault at `at` by `instruction`: a guarded part's is noted with
/// its stack, the part given back its protection (read-only again if a seal
/// took it since: its write faults once more, into the seal), and the write
/// goes on. Whether it was one.
pub(super) fn trap(at: usize, instruction: usize) -> bool {
    use windows_sys::Win32::System::Memory::{PAGE_READONLY, VirtualProtect};
    if !ANY_ARMED.load(Relaxed) {
        return false;
    }
    let part = at / KERNEL_PAGE * KERNEL_PAGE;
    let mut armed = ARMED.lock().unwrap_or_else(|e| e.into_inner());
    let Some(i) = armed.iter().position(|a| a.at == part) else {
        return false;
    };
    let a = armed.swap_remove(i);
    ANY_ARMED.store(!armed.is_empty(), Relaxed);
    drop(armed);
    let mut stack = [0usize; 12];
    // SAFETY: room for as many return addresses as asked for.
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace(1, stack.len() as u32, stack.as_mut_ptr().cast(), std::ptr::null_mut())
    };
    let mut old = 0;
    let back = if crate::seal::any_sealed(part / KERNEL_PAGE, part / KERNEL_PAGE + 1) { PAGE_READONLY } else { a.old };
    // SAFETY: as in `arm`.
    unsafe { VirtualProtect(part as *const _, KERNEL_PAGE, back, &mut old) };
    crate::portline::add(crate::portline::Fig::AnnouncedWritersCaught, 1);
    let mut caught = CAUGHT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = caught.iter().position(|w| w.instruction == instruction) {
        caught[i].times += 1;
    } else if caught.len() < WRITERS {
        caught.push(Writer { instruction, stack, at, times: 1 });
    }
    true
}

/// `module+offset` (the title's image as `title+`), for logs.
fn name(at: usize) -> String {
    if at == 0 {
        return "0".to_owned();
    }
    if let Some(offset) = crate::callers::in_title(at) {
        return format!("title+{offset:#x}");
    }
    let (base, end) = crate::callers::own();
    if base <= at && at < end {
        return format!("victory+{:#x}", at - base);
    }
    format!("{at:#x}")
}

/// The tables, said (at the close request and the run's end).
pub(super) fn report(when: &str) {
    let rows = STATE.rows.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let late: Vec<u64> = STATE.late.iter().map(|a| a.load(Relaxed)).collect();
    let early: Vec<u64> = STATE.early.iter().map(|a| a.load(Relaxed)).collect();
    let names = crate::askcensus::CALLER_NAMES;
    let rows_text: Vec<String> = rows
        .iter()
        .map(|r| {
            format!(
                "{:#x} by {}: {} parts in {} pages ({} in joined askings), written within {} frames, first page {:#x}",
                r.region,
                names.get(usize::from(r.caller)).copied().unwrap_or("?"),
                r.parts,
                r.pages,
                r.joined,
                r.window,
                r.first_page * PAGE
            )
        })
        .collect();
    let caught = CAUGHT.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let writers: Vec<String> = caught
        .iter()
        .map(|w| {
            let stack: Vec<String> = w.stack.iter().take_while(|&&f| f != 0).map(|&f| name(f)).collect();
            format!("{} at {:#x} x{} (stack {})", name(w.instruction), w.at, w.times, stack.join(" < "))
        })
        .collect();
    tracing::info!(
        "announced memory, the check of =1's answers ({when}): misses by region and asker: {}; late parts by frames after the miss 0/1/2/3+: {:?}; early parts by frames after the answer 0/1/2/3+: {:?}; writers caught at guarded missed parts: {}",
        if rows_text.is_empty() { "none".to_owned() } else { rows_text.join("; ") },
        late,
        early,
        if writers.is_empty() { "none".to_owned() } else { writers.join("; ") }
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
    };
    const MEM_WRITE_WATCH: u32 = 0x20_0000;

    /// Two watched allocations side by side (the directory and the arena
    /// after it), `len` bytes each, or none if the address after the first
    /// was taken meanwhile.
    fn side_by_side(len: usize) -> Option<(usize, usize)> {
        for _ in 0..64 {
            // A span of both, reserved and let go, then both at its start
            // (another thread may take it in between: tried again).
            // SAFETY: fresh address space of the test's.
            let span = unsafe { VirtualAlloc(std::ptr::null(), 2 * len, MEM_RESERVE, PAGE_READWRITE) } as usize;
            assert_ne!(span, 0);
            // SAFETY: ours.
            unsafe { VirtualFree(span as *mut _, 0, MEM_RELEASE) };
            // SAFETY: fresh memory at an address just free.
            let a = unsafe { VirtualAlloc(span as *const _, len, MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE) } as usize;
            // SAFETY: as above, at the address after it.
            let b = unsafe { VirtualAlloc((span + len) as *const _, len, MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE) } as usize;
            if a == span && b == span + len {
                return Some((a, b));
            }
            // SAFETY: ours, where made.
            unsafe {
                if a != 0 {
                    VirtualFree(a as *mut _, 0, MEM_RELEASE);
                }
                if b != 0 {
                    VirtualFree(b as *mut _, 0, MEM_RELEASE);
                }
            }
        }
        None
    }

    #[test]
    fn an_unannounced_write_under_a_joined_asking_is_a_miss_named_by_region_and_asker() {
        let len = 1 << 20;
        let (a, b) = side_by_side(len).expect("two allocations side by side");
        let ranges = Ranges::new();
        assert!(ranges.insert(a as u64, (a + len) as u64) && ranges.insert(b as u64, (b + len) as u64));
        let parts = Mutex::new(BTreeMap::new());
        let landed = Mutex::new(BTreeMap::new());
        let state = State::new();
        let (first, last) = (a / PAGE, (b + len) / PAGE);
        // Nothing written yet: both answers empty, no miss.
        let c = check(&ranges, &parts, &landed, &state, first, last, 1, 10);
        assert!(c.joined && !c.partial && c.misses.is_empty(), "{c:?}");
        assert_eq!(c.answer, Some(Vec::new()));
        // An announced write in the first, an unannounced one in the second.
        // SAFETY: the test's own memory.
        unsafe {
            ((a + 3 * KERNEL_PAGE) as *mut u8).write_volatile(1);
            ((b + PAGE + 5 * KERNEL_PAGE + 9) as *mut u8).write_volatile(2);
        }
        super::super::mark(&parts, a + 3 * KERNEL_PAGE, 1);
        let c = check(&ranges, &parts, &landed, &state, first, last, 1, 12);
        assert!(c.joined);
        assert_eq!(c.misses, [((b + PAGE) / PAGE, 1 << 5)], "the second region's write is the miss");
        // The caller is told both.
        assert_eq!(c.answer, Some(vec![(a / PAGE, 1 << 3), ((b + PAGE) / PAGE, 1 << 5)]));
        let rows = state.rows.lock().unwrap().clone();
        assert_eq!(rows.len(), 1);
        // (The second region was asked at frame 10, as part of the joined asking.)
        assert_eq!((rows[0].region, rows[0].caller, rows[0].parts, rows[0].joined, rows[0].window), (b as u64, 1, 1, 1, 2));
        // Announced two frames later: late by two.
        assert_eq!(announced(&state, b + PAGE + 5 * KERNEL_PAGE, 4, 14), 1);
        assert_eq!(state.late[2].load(Relaxed), 1);
        assert_eq!(announced(&state, b + PAGE + 5 * KERNEL_PAGE, 4, 15), 0, "once");
        // A range crossing into memory not announced: =1 refuses it.
        let ranges_a = Ranges::new();
        assert!(ranges_a.insert(a as u64, (a + len) as u64));
        let c = check(&ranges_a, &parts, &landed, &state, first, last, 1, 16);
        assert!(c.partial && c.answer.is_none(), "the kernel refuses a range over two allocations too");
        // SAFETY: ours, nothing else names them.
        unsafe {
            VirtualFree(a as *mut _, 0, MEM_RELEASE);
            VirtualFree(b as *mut _, 0, MEM_RELEASE);
        }
    }

    #[test]
    fn an_announcement_the_kernel_sees_written_only_later_is_early() {
        let len = 1 << 20;
        // SAFETY: fresh memory of the test's.
        let a = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE) } as usize;
        let ranges = Ranges::new();
        assert!(ranges.insert(a as u64, (a + len) as u64));
        let (parts, landed, state) = (Mutex::new(BTreeMap::new()), Mutex::new(BTreeMap::new()), State::new());
        let (first, last) = (a / PAGE, (a + len) / PAGE);
        // Announced, not (yet) written.
        super::super::mark(&parts, a + KERNEL_PAGE, 1);
        let c = check(&ranges, &parts, &landed, &state, first, last, 2, 20);
        assert_eq!((c.extra, c.early, c.misses.len()), (1, 0, 0));
        // Written now, announced no more: the kernel finds it at the next asking.
        // SAFETY: the test's own memory.
        unsafe { ((a + KERNEL_PAGE) as *mut u8).write_volatile(7) };
        let c = check(&ranges, &parts, &landed, &state, first, last, 2, 21);
        assert_eq!((c.early, c.misses.len()), (1, 0));
        assert_eq!(state.early[1].load(Relaxed), 1);
        // SAFETY: ours.
        unsafe { VirtualFree(a as *mut _, 0, MEM_RELEASE) };
    }

    #[test]
    fn a_write_to_a_guarded_missed_part_names_its_writer_and_goes_on() {
        super::super::install();
        let len = 1 << 20;
        // SAFETY: fresh memory of the test's.
        let a = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        arm(&[(a / PAGE, 1 << 2)]);
        let target = a + 2 * KERNEL_PAGE + 40;
        // SAFETY: the test's own memory; the write faults once and goes on.
        unsafe { (target as *mut u8).write_volatile(5) };
        // SAFETY: as above.
        assert_eq!(unsafe { (target as *const u8).read_volatile() }, 5);
        let caught = CAUGHT.lock().unwrap().clone();
        assert!(caught.iter().any(|w| w.at == target && w.times == 1), "{caught:?}");
        // Given back: a second write does not fault.
        // SAFETY: as above.
        unsafe { (target as *mut u8).write_volatile(6) };
        assert!(CAUGHT.lock().unwrap().iter().any(|w| w.at == target && w.times == 1));
        // SAFETY: ours.
        unsafe { VirtualFree(a as *mut _, 0, MEM_RELEASE) };
    }
}
