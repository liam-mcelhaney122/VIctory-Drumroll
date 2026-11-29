//! What shaders write is landed only where the title's code reads it
//! (`VICTORY_LAND_READ_ONLY`, off by default; fixed for a run).
//!
//! Settings:
//! - unset, empty or `0`: nothing changes.
//! - `1`: what shaders are declared to write through a copy in the card's
//!   memory is not compared, fetched or landed where it lies in a title
//!   buffer object no code of the title is known to read
//!   (`crate::port_classes::unread_runs`: never locked by the title, nor any
//!   buffer made the same way, not classed read back or dynamic, no read of
//!   one seen by the read census), if the copy is the only host copy of that
//!   memory (`Shadow::alone_over`). The card's bytes there are then the only
//!   current ones, as for a card-only copy (`crate::cardonly`), but per title
//!   buffer, with no page closed and no 64 KiB block needed.
//! - `check`: everything is landed as before; each landing that `1` would
//!   leave out marks its pages for the read census (`crate::readsites`, whose
//!   ranges `VICTORY_READ_SITES` must name), and a title instruction that
//!   then reads or writes such a page first in a frame is counted and named:
//!   what it read would have been title memory's older bytes with `1`.
//! - `trip`: as `1`, and the pages of what is left out are marked so: a
//!   read census hit on one is counted and named as above, and at the
//!   frame's end the buffer's bytes are brought back from the card and it is
//!   never left out again. The read itself saw the older bytes: a tripwire,
//!   for a check run, not a cure.
//!
//! What leaving a landing out does to the rest, and why it stays correct:
//! - Title memory and the copy's processor side keep the bytes they held
//!   (the refreshes go on copying title memory into the processor side, as
//!   before); what was there when the range was first left out is kept here
//!   ([`Left::snapshot`], taken from the processor side, which is what the
//!   card held of it before shaders wrote).
//! - Nothing of the processor side goes up over those bytes
//!   ([`cut_sends`], in `card_take`): a refresh in copy mode marks whole
//!   ranges to go up, and title memory's older bytes would undo what shaders
//!   wrote. Before cutting, title memory there is compared with the
//!   snapshot: a difference is a write of the title's (or the kernel's for
//!   it, or a buffer copy of the title's): the bytes are brought back first
//!   ([`bring_back`]) and nothing is cut.
//! - Bringing back: the copy's bytes are read back from the card (behind
//!   what is on the queue), and title memory and the processor side get,
//!   dword by dword, the title's where title memory differs from the
//!   snapshot and the card's elsewhere; the title's dwords go up again. The
//!   range is never left out again in the run.
//! - What brings bytes back: the title's lock of the buffer (it is about to
//!   read or write it: `crate::port_classes::locked`); another host copy of
//!   the memory given to a list (`Shadow::refresh`); the title buffer
//!   released (`crate::shadow::unregister`); a title buffer copy done on the
//!   processor that reads it; a texture read from it; a second view of its
//!   pages mapped, or its mapping changed; a title write found as above.
//!   Not seen: a read by the title's processor with no lock (the class rule
//!   says there is none; `check` and `trip` are how that is checked).
//!
//! With `1` or `trip` the relay also tells the title's fences of the first
//! flights of a landing that land nothing (`Host::relay_land`) before it
//! lands the others: such a flight has nothing the title reads.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, OnceLock, RwLock, Weak};

use crate::port_classes::Unread;
use crate::shadow::Shadow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    On,
    Check,
    Trip,
}

pub(crate) fn mode_of(text: &str) -> Mode {
    match text.trim() {
        "1" => Mode::On,
        t if t.eq_ignore_ascii_case("check") => Mode::Check,
        t if t.eq_ignore_ascii_case("trip") => Mode::Trip,
        _ => Mode::Off,
    }
}

pub(crate) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = mode_of(&std::env::var("VICTORY_LAND_READ_ONLY").unwrap_or_default());
        if mode != Mode::Off {
            tracing::warn!(
                mode = ?mode,
                "VICTORY_LAND_READ_ONLY: what shaders write into title buffers no code of the title is known to read is {} (see crate::landread)",
                if mode == Mode::Check { "landed as before and marked for the read census" } else { "left on the card, not compared, fetched or landed" }
            );
        }
        mode
    })
}

/// Whether landings are left out (`1`, `trip`).
#[inline]
pub(crate) fn leaving() -> bool {
    matches!(mode(), Mode::On | Mode::Trip)
}

/// The most bytes of snapshots kept, all told, and for one range.
const MOST_HELD: usize = 64 << 20;
const MOST_ONE: usize = 16 << 20;

/// A range of title memory whose current bytes are the card's alone.
struct Left {
    end: usize,
    copy: Weak<Shadow>,
    id: u64,
    why: Unread,
    /// The processor side's bytes when it was first left out.
    snapshot: Vec<u8>,
}

/// By start; no two meet.
static LEFT: RwLock<BTreeMap<usize, Left>> = RwLock::new(BTreeMap::new());
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static HELD: AtomicUsize = AtomicUsize::new(0);
/// Ranges brought back once: never left out again.
static NEVER: RwLock<Vec<(usize, usize)>> = RwLock::new(Vec::new());
static NEVER_ANY: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Inside this module's own reads and writes of title memory.
    static HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Counters since the last line.
mod stat {
    /// Bytes left out by why (card-only, written once, unknown).
    pub(super) const LEFT: usize = 0;
    /// Bytes not left out: not the only copy; no room for the snapshot;
    /// brought back before.
    pub(super) const NOT_ALONE: usize = 3;
    pub(super) const NO_ROOM: usize = 4;
    pub(super) const NEVER: usize = 5;
    /// Bring-backs by cause ([`super::Why`], seven); bytes, microseconds,
    /// fetches that failed.
    pub(super) const BACK: usize = 6;
    pub(super) const BACK_BYTES: usize = 13;
    pub(super) const BACK_US: usize = 14;
    pub(super) const BACK_FAILED: usize = 15;
    /// Bytes of sends cut.
    pub(super) const CUT: usize = 16;
    /// Bytes landed into buffers no code of the title is known to read.
    pub(super) const LANDED_UNREAD: usize = 17;
    /// Fences told before the landing of their batch.
    pub(super) const EARLY: usize = 18;
    /// Census hits on marked pages: reads, writes.
    pub(super) const HIT_READ: usize = 19;
    pub(super) const HIT_WRITE: usize = 20;
    /// Title copies (`memcpy`, `memmove` through the layer's wrapper) whose
    /// source met what is left (or, `check`, would be): count, bytes.
    pub(super) const COPIES: usize = 21;
    pub(super) const COPY_BYTES: usize = 22;
    pub(super) const COUNT: usize = 23;
}

static STATS: [AtomicU64; stat::COUNT] = [const { AtomicU64::new(0) }; stat::COUNT];

fn count(i: usize, n: u64) {
    STATS[i].fetch_add(n, Relaxed);
}

/// What brought bytes back.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Why {
    TitleWrote = 0,
    Locked = 1,
    OtherCopy = 2,
    Released = 3,
    Touched = 4,
    Tripped = 5,
    TitleCopy = 6,
}

const WHY: [&str; 7] = [
    "a title write found",
    "the title's lock",
    "another host copy given to a list",
    "the buffer released",
    "a reader of the layer's",
    "a tripwire hit",
    "a title memcpy from it",
];

/// The lowest and highest address of what is left (or, `check`, would be):
/// a first look for the title's copies ([`title_copies`]). They only grow.
static LOW: AtomicUsize = AtomicUsize::new(usize::MAX);
static HIGH: AtomicUsize = AtomicUsize::new(0);

fn bounds(at: usize, end: usize) {
    LOW.fetch_min(at, Relaxed);
    HIGH.fetch_max(end, Relaxed);
}

/// With `check`: the runs a landing would have left out, by start (joined
/// where they touch), at most [`MOST_WOULD`]: what the title's copies are
/// held against.
static WOULD: RwLock<BTreeMap<usize, usize>> = RwLock::new(BTreeMap::new());
const MOST_WOULD: usize = 1 << 16;

// ---------------------------------------------------------------------------
// Pure parts.

/// `runs` (sorted, apart) less what `cut` (sorted, apart) holds.
pub(crate) fn less(runs: &[(usize, usize)], cut: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for &(a, b) in runs {
        let mut at = a;
        for &(c, d) in cut.iter().filter(|r| r.0 < b && r.1 > a) {
            if c > at {
                out.push((at, c));
            }
            at = at.max(d);
        }
        if at < b {
            out.push((at, b));
        }
    }
    out
}

/// Dword by dword (bytes at the end): the title's where `title` differs from
/// `snapshot`, else the card's. All three of one length.
pub(crate) fn merge_back(title: &[u8], snapshot: &[u8], card: &[u8]) -> Vec<u8> {
    assert!(title.len() == snapshot.len() && title.len() == card.len());
    let mut out = card.to_vec();
    let mut at = 0;
    while at < title.len() {
        let n = 4.min(title.len() - at);
        if title[at..at + n] != snapshot[at..at + n] {
            out[at..at + n].copy_from_slice(&title[at..at + n]);
        }
        at += n;
    }
    out
}

/// The runs (offsets from 0) where `title` differs from `snapshot`, whole
/// dwords.
pub(crate) fn written_runs(title: &[u8], snapshot: &[u8]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while at < title.len() {
        let n = 4.min(title.len() - at);
        if title[at..at + n] != snapshot[at..at + n] {
            match out.last_mut() {
                Some(last) if last.1 == at => last.1 = at + n,
                _ => out.push((at, at + n)),
            }
        }
        at += n;
    }
    out
}

/// Of the unread runs, cut to `[from, to)`, those not in `never`.
pub(crate) fn wanted(runs: &[(usize, usize, Unread)], from: usize, to: usize, never: &[(usize, usize)]) -> (Vec<(usize, usize, Unread)>, u64) {
    let mut out = Vec::new();
    let mut refused = 0u64;
    for &(a, b, why) in runs {
        let (a, b) = (a.max(from), b.min(to));
        if a >= b {
            continue;
        }
        for (x, y) in less(&[(a, b)], never) {
            out.push((x, y, why));
        }
        refused += ((b - a) - less(&[(a, b)], never).iter().map(|r| r.1 - r.0).sum::<usize>()) as u64;
    }
    (out, refused)
}

// ---------------------------------------------------------------------------
// The left ranges.

/// The left ranges of copy `id` that meet `[from, to)`: (start, end).
fn of_copy(id: u64, from: usize, to: usize) -> Vec<(usize, usize)> {
    let left = LEFT.read().unwrap_or_else(|e| e.into_inner());
    meeting(&left, from, to).filter(|(_, l)| l.id == id).map(|(&a, l)| (a, l.end)).collect()
}

fn meeting(left: &BTreeMap<usize, Left>, from: usize, to: usize) -> impl Iterator<Item = (&usize, &Left)> {
    let first = left.range(..=from).next_back().map_or(from, |(&a, _)| a);
    left.range(first..to).filter(move |(_, l)| l.end > from)
}

/// The declared shader writes `[from, to)` of `copy` (title addresses) to
/// compare and fetch: without what stays on the card.
pub(crate) fn to_fetch(copy: &Arc<Shadow>, from: usize, to: usize) -> Vec<(usize, usize)> {
    if !leaving() || from >= to || !copy.carded() {
        return vec![(from, to)];
    }
    let (start, len) = copy.span();
    let (from, to) = (from.max(start as usize), to.min((start + len) as usize));
    if from >= to {
        return Vec::new();
    }
    let unread = crate::port_classes::unread_runs(from, to);
    let already = of_copy(copy.id(), from, to);
    if unread.is_empty() && already.is_empty() {
        return vec![(from, to)];
    }
    let never = if NEVER_ANY.load(Relaxed) { NEVER.read().unwrap_or_else(|e| e.into_inner()).clone() } else { Vec::new() };
    let (wanted, refused) = wanted(&unread, from, to, &never);
    count(stat::NEVER, refused);
    let mut new: Vec<(usize, usize, Unread)> = Vec::new();
    for (a, b, why) in wanted {
        for (a, b) in less(&[(a, b)], &already) {
            if let Err(_why) = copy.alone_over(a, b) {
                count(stat::NOT_ALONE, (b - a) as u64);
                continue;
            }
            if b - a > MOST_ONE || HELD.load(Relaxed) + (b - a) > MOST_HELD {
                count(stat::NO_ROOM, (b - a) as u64);
                continue;
            }
            new.push((a, b, why));
        }
    }
    let mut left_now = already;
    if !new.is_empty() {
        let mut left = LEFT.write().unwrap_or_else(|e| e.into_inner());
        for &(a, b, why) in &new {
            if meeting(&left, a, b).next().is_some() {
                // (Another copy's meanwhile: not this one's.)
                continue;
            }
            let snapshot = copy.side(a - start as usize, b - a);
            if snapshot.len() != b - a {
                continue;
            }
            HELD.fetch_add(b - a, Relaxed);
            left.insert(a, Left { end: b, copy: Arc::downgrade(copy), id: copy.id(), why, snapshot });
            bounds(a, b);
            ACTIVE.fetch_add(1, Relaxed);
            count(stat::LEFT + why as usize, (b - a) as u64);
            left_now.push((a, b));
            #[cfg(feature = "diagnostics")]
            if mode() == Mode::Trip {
                crate::readsites::left_out(a, b - a);
            }
        }
    }
    left_now.sort_unstable();
    let kept = less(&[(from, to)], &left_now);
    let left: usize = (to - from) - kept.iter().map(|r| r.1 - r.0).sum::<usize>();
    crate::portline::add(crate::portline::Fig::LeftOnCard, left as u64);
    kept
}

/// The offsets `runs` of `copy` that are to go up (`card_take`, under the
/// copy's `dirty` lock): without what stays on the card. A left range where
/// title memory holds a write since is brought back first and goes up.
pub(crate) fn cut_sends(copy: &Shadow, runs: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    if ACTIVE.load(Relaxed) == 0 || runs.is_empty() {
        return runs;
    }
    let start = copy.span().0 as usize;
    let (lo, hi) = (runs.iter().map(|r| r.0).min().unwrap_or(0), runs.iter().map(|r| r.1).max().unwrap_or(0));
    let left = of_copy(copy.id(), start + lo, start + hi);
    if left.is_empty() {
        return runs;
    }
    let mut cut = Vec::new();
    for (a, b) in left {
        if title_wrote(a) {
            bring_back(a, Why::TitleWrote, Some(copy), false);
        } else {
            cut.push((a - start, b - start));
        }
    }
    let out = less(&runs, &cut);
    let before: usize = runs.iter().map(|r| r.1 - r.0).sum();
    count(stat::CUT, (before - out.iter().map(|r| r.1 - r.0).sum::<usize>()) as u64);
    out
}

/// Whether title memory of the left range at `at` differs from its snapshot.
fn title_wrote(at: usize) -> bool {
    let (end, snapshot) = {
        let left = LEFT.read().unwrap_or_else(|e| e.into_inner());
        let Some(l) = left.get(&at) else {
            return false;
        };
        (l.end, l.snapshot.clone())
    };
    let mut title = vec![0u8; end - at];
    HERE.set(true);
    let read = crate::host::read_into(at as *const u8, &mut title);
    HERE.set(false);
    read && title != snapshot
}

/// Brings the left range at `at` back: card bytes into title memory and the
/// processor side, the title's own dwords kept and sent up again (unless the
/// caller sends the range itself: `card_take`, `resend` false). `held`: the
/// copy if the caller has it.
fn bring_back(at: usize, why: Why, held: Option<&Shadow>, resend: bool) {
    let Some(l) = LEFT.write().unwrap_or_else(|e| e.into_inner()).remove(&at) else {
        return;
    };
    ACTIVE.fetch_sub(1, Relaxed);
    HELD.fetch_sub(l.snapshot.len(), Relaxed);
    {
        let mut never = NEVER.write().unwrap_or_else(|e| e.into_inner());
        never.push((at, l.end));
        never.sort_unstable();
        NEVER_ANY.store(true, Relaxed);
    }
    let began = std::time::Instant::now();
    count(stat::BACK + why as usize, 1);
    let strong = l.copy.upgrade();
    let Some(copy) = held.or(strong.as_deref()) else {
        return;
    };
    let start = copy.span().0 as usize;
    let len = l.end - at;
    let card = card_bytes(copy, at - start, len);
    HERE.set(true);
    let mut title = vec![0u8; len];
    let read = crate::host::read_into(at as *const u8, &mut title);
    match card {
        Some(card) if read && card.len() == len => {
            let merged = merge_back(&title, &l.snapshot, &card);
            copy.put_side(at - start, &merged);
            crate::shadow::land_title(at, &title, &merged);
            if resend {
                for (a, b) in written_runs(&title, &l.snapshot) {
                    copy.resend(at - start + a, at - start + b);
                }
            }
            count(stat::BACK_BYTES, len as u64);
            crate::portline::add(crate::portline::Fig::BroughtBack, len as u64);
        }
        _ => {
            count(stat::BACK_FAILED, 1);
            tracing::warn!(
                at = format_args!("{at:#x}+{len:#x}"),
                why = WHY[why as usize],
                class = ?l.why,
                "VICTORY_LAND_READ_ONLY: bytes left on the card could not be brought back: title memory keeps its older bytes there"
            );
        }
    }
    HERE.set(false);
    count(stat::BACK_US, began.elapsed().as_micros() as u64);
}

fn card_bytes(copy: &Shadow, at: usize, n: usize) -> Option<Vec<u8>> {
    #[cfg(test)]
    if let Some(card) = tests::card_of(copy.id()) {
        return card(at, n);
    }
    crate::host::host()?.card_only_fetch(&copy.buffer, at as u64, n as u64)
}

/// Brings back every left range that meets `[at, at + len)` but for `but`'s.
fn bring_back_over(at: usize, len: usize, why: Why, but: Option<u64>) {
    if ACTIVE.load(Relaxed) == 0 || len == 0 || HERE.get() {
        return;
    }
    let found: Vec<usize> = {
        let left = LEFT.read().unwrap_or_else(|e| e.into_inner());
        meeting(&left, at, at.saturating_add(len)).filter(|(_, l)| Some(l.id) != but).map(|(&a, _)| a).collect()
    };
    for a in found {
        bring_back(a, why, None, true);
    }
}

/// The layer is about to read title memory `[at, at + len)` for something
/// else than the copy that holds it (a title buffer copy done on the
/// processor, a texture read, a mapping changed).
pub(crate) fn touch(at: usize, len: usize) {
    bring_back_over(at, len, Why::Touched, None);
}

/// The title's `memcpy` or `memmove` (through the layer's wrapper,
/// `crate::port_descriptors::copied`) is about to read `[from, from + n)`:
/// what is left there comes back first and its way of making counts as read
/// from now on (`1`, `trip`); with `check`, a copy from what `1` would leave
/// is counted and named. One load of each bound when it meets nothing.
#[inline]
pub(crate) fn title_copies(from: usize, n: usize) {
    // The census and the check book every title copy out of a buffer with
    // unordered access (`port_classes::title_copied`), landed or not: the
    // makers' table and this module's rule then call a way unread only if
    // nothing copies out of it either. Not with `1`, whose copies are served
    // below (the cost of a look at the table for every copy is not measured).
    if booking() && n != 0 {
        crate::port_classes::title_copied(from, n);
    }
    if n == 0 || from >= HIGH.load(Relaxed) || from.saturating_add(n) <= LOW.load(Relaxed) || HERE.get() {
        return;
    }
    title_copies_slow(from, n);
}

/// Whether every title copy is booked ([`title_copies`]): `check`, `trip`, or
/// the card-UA census.
fn booking() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| matches!(mode(), Mode::Check | Mode::Trip) || crate::cardua::census())
}

#[cold]
fn title_copies_slow(from: usize, n: usize) {
    let end = from.saturating_add(n);
    match mode() {
        Mode::Off => {}
        Mode::Check => {
            let meets = {
                let would = WOULD.read().unwrap_or_else(|e| e.into_inner());
                let first = would.range(..=from).next_back().map_or(from, |(&a, _)| a);
                would.range(first..end).any(|(_, &b)| b > from)
            };
            if meets {
                // (By the table as it is now: the bytes may have changed hands.)
                let unread = crate::port_classes::unread_runs(from, end);
                if !unread.is_empty() {
                    count(stat::COPIES, 1);
                    count(stat::COPY_BYTES, unread.iter().map(|r| (r.1 - r.0) as u64).sum());
                    copy_noted(unread[0].0);
                    crate::port_classes::title_read(from, n);
                }
            }
        }
        Mode::On | Mode::Trip => {
            let meets = {
                let left = LEFT.read().unwrap_or_else(|e| e.into_inner());
                meeting(&left, from, end).next().is_some()
            };
            if meets {
                count(stat::COPIES, 1);
                count(stat::COPY_BYTES, n as u64);
                crate::port_classes::title_read(from, n);
                bring_back_over(from, n, Why::TitleCopy, None);
            }
        }
    }
}

/// The buffers title copies read that `1` would leave: a few, by way, for
/// the report.
static COPIED: std::sync::Mutex<BTreeMap<String, u64>> = std::sync::Mutex::new(BTreeMap::new());

fn copy_noted(at: usize) {
    let buffer = crate::port_classes::way_at_processor(at)
        .map_or_else(|| "no buffer object".to_owned(), |(way, class, start, len)| format!("{class} {start:#x}+{len:#x} made {way}"));
    note(&mut COPIED.lock().unwrap_or_else(|e| e.into_inner()), buffer);
}

/// With `check`: a landing would have left `runs` out (`crate::readsites`'s
/// marks); kept for the title's copies.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
fn would_note(runs: &[(usize, usize)]) {
    if runs.is_empty() {
        return;
    }
    let mut would = WOULD.write().unwrap_or_else(|e| e.into_inner());
    for &(a, b) in runs {
        if would.len() >= MOST_WOULD {
            break;
        }
        let end = would.get(&a).copied().unwrap_or(a).max(b);
        would.insert(a, end);
        bounds(a, end);
    }
}

/// The title locked `[at, at + len)` (its own lock, as it returns).
pub(crate) fn locked(at: usize, len: usize) {
    bring_back_over(at, len, Why::Locked, None);
}

/// Host copy `copy` is given to a list for `[at, at + len)`.
pub(crate) fn asked(copy: &Shadow, at: usize, len: usize) {
    bring_back_over(at, len, Why::OtherCopy, Some(copy.id()));
}

/// The title released the buffer whose copy is `copy`.
pub(crate) fn released(copy: &Shadow) {
    if ACTIVE.load(Relaxed) == 0 {
        return;
    }
    let (start, len) = copy.span();
    let found = of_copy(copy.id(), start as usize, (start + len) as usize);
    for (a, _) in found {
        bring_back(a, Why::Released, Some(copy), true);
    }
}

// ---------------------------------------------------------------------------
// Check and trip: the read census's hits.

/// One census hit on a marked page, kept for the report ([`drain`]): written
/// by the fault handler, field by field, `ready` last.
struct Hit {
    ready: AtomicBool,
    at: AtomicUsize,
    instruction: AtomicUsize,
    write: AtomicBool,
    /// The instruction's first bytes (as many of 16 as its page holds).
    bytes: [AtomicU64; 2],
    /// The word at the faulting thread's stack pointer: for a leaf copy
    /// routine (the C runtime's `memcpy`), the place it returns to.
    top: AtomicUsize,
}

const RING: usize = 256;
static HITS: [Hit; RING] = [const {
    Hit {
        ready: AtomicBool::new(false),
        at: AtomicUsize::new(0),
        instruction: AtomicUsize::new(0),
        write: AtomicBool::new(false),
        bytes: [const { AtomicU64::new(0) }; 2],
        top: AtomicUsize::new(0),
    }
}; RING];
static HIT_NEXT: AtomicUsize = AtomicUsize::new(0);
/// Hits the ring had no room for since the last report.
static HIT_LOST: AtomicU64 = AtomicU64::new(0);
/// The addresses hit, for the frame's end (trip): a few.
static HIT_PAGES: [AtomicUsize; 64] = [const { AtomicUsize::new(0) }; 64];
static HIT_PAGES_NEXT: AtomicUsize = AtomicUsize::new(0);

/// Of a landing of `[at, at + len)`, the runs `1` would leave out (by class:
/// whether its copy would be the only one is not asked here); none unless
/// `check`.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn would_leave(at: usize, len: usize) -> Vec<(usize, usize)> {
    if mode() != Mode::Check {
        return Vec::new();
    }
    let runs: Vec<(usize, usize)> = crate::port_classes::unread_runs(at, at.saturating_add(len)).into_iter().map(|r| (r.0, r.1)).collect();
    would_note(&runs);
    runs
}

/// From the read census's fault handler: the title's `instruction` read
/// (`write`: wrote) `at` first in its page in a frame, and the page is
/// marked; `rsp` the thread's stack pointer then. No lock, no allocation;
/// reads only the instruction's own page and the stack's word.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn hit(at: usize, instruction: usize, write: bool, rsp: usize) {
    count(if write { stat::HIT_WRITE } else { stat::HIT_READ }, 1);
    let i = HIT_NEXT.fetch_add(1, Relaxed) % RING;
    let h = &HITS[i];
    if h.ready.load(Acquire) {
        HIT_LOST.fetch_add(1, Relaxed);
    } else {
        let mut bytes = [0u8; 16];
        let n = 16.min(4096 - instruction % 4096);
        // SAFETY: the instruction's own page, which it was fetched from.
        unsafe { std::ptr::copy_nonoverlapping(instruction as *const u8, bytes.as_mut_ptr(), n) };
        let top = if rsp != 0 && rsp.is_multiple_of(8) {
            // SAFETY: the faulting thread's stack, at its stack pointer.
            unsafe { (rsp as *const usize).read() }
        } else {
            0
        };
        let word = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap_or_default());
        h.at.store(at, Relaxed);
        h.instruction.store(instruction, Relaxed);
        h.write.store(write, Relaxed);
        h.bytes[0].store(word(&bytes[..8]), Relaxed);
        h.bytes[1].store(word(&bytes[8..]), Relaxed);
        h.top.store(top, Relaxed);
        h.ready.store(true, Release);
    }
    let p = HIT_PAGES_NEXT.fetch_add(1, Relaxed);
    if p < HIT_PAGES.len() {
        HIT_PAGES[p].store(at, Relaxed);
    }
}

/// What an instruction does with its memory operand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Access {
    Load,
    Store,
    /// Reads and writes it (read-modify-write, or a string move: the source
    /// is read, the destination written).
    Both,
    /// No memory operand by its encoding (the fault was elsewhere).
    NoMemory,
    /// Not one this decoder knows.
    Unknown,
}

/// The access of the x86-64 instruction that begins `code`, by its
/// encoding: the common moves, string moves, ALU forms, SSE/AVX moves (VEX).
/// EVEX and the rarer forms are [`Access::Unknown`].
pub(crate) fn access_of(code: &[u8]) -> Access {
    let mut i = 0;
    let mut f3 = false;
    while let Some(&b) = code.get(i) {
        match b {
            0xf3 => f3 = true,
            0x66 | 0xf2 | 0x67 | 0x2e | 0x36 | 0x3e | 0x26 | 0x64 | 0x65 | 0xf0 => {}
            _ => break,
        }
        i += 1;
    }
    if code.get(i).is_some_and(|b| b & 0xf0 == 0x40) {
        i += 1;
    }
    let Some(&op) = code.get(i) else {
        return Access::Unknown;
    };
    let reg = |at: usize| code.get(at).map(|m| (m >> 3) & 7);
    let with = |at: usize, access: Access| match code.get(at) {
        Some(m) if m >> 6 != 3 => access,
        Some(_) => Access::NoMemory,
        None => Access::Unknown,
    };
    match op {
        0xa4 | 0xa5 => Access::Both,
        0xaa | 0xab => Access::Store,
        0xa6 | 0xa7 | 0xac..=0xaf => Access::Load,
        0x88 | 0x89 | 0xc6 | 0xc7 => with(i + 1, Access::Store),
        0x8a | 0x8b | 0x84 | 0x85 => with(i + 1, Access::Load),
        0x86 | 0x87 | 0xc0 | 0xc1 | 0xd0..=0xd3 => with(i + 1, Access::Both),
        0x00..=0x3f if op & 7 <= 3 && op != 0x0f => {
            // add, or, adc, sbb, and, sub, xor, cmp: with the register as the
            // destination (bit 1) a load, else read-modify-write; cmp reads.
            let cmp = op & 0xf8 == 0x38;
            with(i + 1, if op & 2 != 0 || cmp { Access::Load } else { Access::Both })
        }
        0x80 | 0x81 | 0x83 => with(i + 1, if reg(i + 1) == Some(7) { Access::Load } else { Access::Both }),
        0xf6 | 0xf7 => with(i + 1, if matches!(reg(i + 1), Some(2 | 3)) { Access::Both } else { Access::Load }),
        0xfe | 0xff => with(i + 1, if matches!(reg(i + 1), Some(0 | 1)) { Access::Both } else { Access::Load }),
        0x0f => match code.get(i + 1) {
            Some(&op2) => map1(op2, f3, |a| with(i + 2, a)),
            None => Access::Unknown,
        },
        0xc5 => match (code.get(i + 1), code.get(i + 2)) {
            // Two-byte VEX: R vvvv L pp, then an opcode of map 0F.
            (Some(&v), Some(&op2)) => map1(op2, v & 3 == 2, |a| with(i + 3, a)),
            _ => Access::Unknown,
        },
        0xc4 => match (code.get(i + 1), code.get(i + 2), code.get(i + 3)) {
            // Three-byte VEX: RXB m-mmmm, W vvvv L pp, the opcode.
            (Some(&m), Some(&v), Some(&op2)) => match m & 0x1f {
                1 => map1(op2, v & 3 == 2, |a| with(i + 4, a)),
                2 => with(i + 4, if matches!(op2, 0x2e | 0x2f | 0x8e) { Access::Store } else { Access::Load }),
                3 => with(i + 4, if matches!(op2, 0x14..=0x17 | 0x19 | 0x1d | 0x39) { Access::Store } else { Access::Load }),
                _ => Access::Unknown,
            },
            _ => Access::Unknown,
        },
        _ => Access::Unknown,
    }
}

/// [`access_of`] for an opcode of map 0F (`f3`: that prefix, or VEX's pp 2).
fn map1(op: u8, f3: bool, with: impl Fn(Access) -> Access) -> Access {
    match op {
        0x11 | 0x13 | 0x17 | 0x29 | 0x2b | 0x7f | 0xe7 | 0xc3 | 0xd6 => with(Access::Store),
        0x7e if f3 => with(Access::Load),
        0x7e => with(Access::Store),
        0xb0 | 0xb1 | 0xc0 | 0xc1 => with(Access::Both),
        0x10 | 0x12 | 0x14 | 0x15 | 0x16 | 0x28 | 0x2a | 0x2c..=0x2f | 0x40..=0x4f | 0x51..=0x6f | 0xaf | 0xb6 | 0xb7 | 0xbe | 0xbf => {
            with(Access::Load)
        }
        _ => Access::Unknown,
    }
}

/// What the report keeps of a site.
#[derive(Default)]
struct Site {
    loads: u64,
    stores: u64,
    access: Option<Access>,
    /// Hits whose byte lay inside a buffer the rule finds unread, and of
    /// them loads; hits outside one (the 4 KiB page is shared with another
    /// buffer, or memory with no object).
    inside: u64,
    inside_loads: u64,
    outside: u64,
    /// The buffers hit (class, card address, way of making), a few, counted.
    buffers: BTreeMap<String, u64>,
    /// The words at the stack pointer seen (named), a few.
    tops: BTreeMap<String, u64>,
}

static SITES: std::sync::Mutex<BTreeMap<usize, Site>> = std::sync::Mutex::new(BTreeMap::new());
/// Since the start: hits; loads inside unread buffers (what must be 0 for
/// `1`); stores inside; hits outside.
static TOTALS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// A few of a site's things, counted.
fn note(map: &mut BTreeMap<String, u64>, key: String) {
    let n = map.len();
    match map.get_mut(&key) {
        Some(c) => *c += 1,
        None if n < 4 => {
            map.insert(key, 1);
        }
        None => {}
    }
}

/// Takes the ring's hits into [`SITES`], each judged by the byte it touched
/// (now, by the table as it is now). Whether there were any.
fn drain() -> bool {
    let mut any = false;
    let mut sites = SITES.lock().unwrap_or_else(|e| e.into_inner());
    for h in &HITS {
        if !h.ready.load(Acquire) {
            continue;
        }
        let (at, instruction, write, top) = (h.at.load(Relaxed), h.instruction.load(Relaxed), h.write.load(Relaxed), h.top.load(Relaxed));
        let mut bytes = [0u8; 16];
        bytes[..8].copy_from_slice(&h.bytes[0].load(Relaxed).to_le_bytes());
        bytes[8..].copy_from_slice(&h.bytes[1].load(Relaxed).to_le_bytes());
        h.ready.store(false, Release);
        any = true;
        let inside = !crate::port_classes::unread_runs(at, at + 1).is_empty();
        let buffer = crate::port_classes::way_at_processor(at)
            .map_or_else(|| "no buffer object".to_owned(), |(way, class, start, len)| format!("{class} {start:#x}+{len:#x} made {way}"));
        let site = sites.entry(instruction).or_default();
        site.access.get_or_insert_with(|| access_of(&bytes));
        if write {
            site.stores += 1;
        } else {
            site.loads += 1;
        }
        TOTALS[0].fetch_add(1, Relaxed);
        if inside {
            site.inside += 1;
            if write {
                TOTALS[2].fetch_add(1, Relaxed);
            } else {
                site.inside_loads += 1;
                TOTALS[1].fetch_add(1, Relaxed);
            }
        } else {
            site.outside += 1;
            TOTALS[3].fetch_add(1, Relaxed);
        }
        note(&mut site.buffers, buffer);
        if top != 0 && crate::callers::in_title(instruction).is_none() {
            note(&mut site.tops, crate::cardonly::name_of(top));
        }
    }
    any
}

/// The report's lines: the totals, and one line per site when new hits came.
fn report() {
    let changed = drain();
    let t: Vec<u64> = TOTALS.iter().map(|t| t.load(Relaxed)).collect();
    if t[0] == 0 && COPIED.lock().unwrap_or_else(|e| e.into_inner()).is_empty() && crate::port_classes::copied_unseen(1).is_empty() {
        return;
    }
    tracing::info!(
        hits = t[0],
        loads_inside_unread = t[1],
        stores_inside_unread = t[2],
        outside_unread = t[3],
        lost = HIT_LOST.swap(0, Relaxed),
        "landed only where read (VICTORY_LAND_READ_ONLY): census hits on marked pages since the start; for =1 to be safe, loads inside buffers the rule finds unread must be 0 (outside one: a page shared with another buffer; a store is not a read)"
    );
    let copied = COPIED.lock().unwrap_or_else(|e| e.into_inner());
    if !copied.is_empty() {
        tracing::info!(
            buffers = %copied.iter().map(|(k, v)| format!("{k} x{v}")).collect::<Vec<_>>().join("; "),
            "landed only where read (VICTORY_LAND_READ_ONLY): buffers title copies (memcpy, memmove) read that =1 would leave on the card, since the start (a few)"
        );
    }
    drop(copied);
    let unseen = crate::port_classes::copied_unseen(8);
    if !unseen.is_empty() {
        tracing::info!(
            ways = %unseen.iter().map(|(w, c)| format!("{w} x{c}")).collect::<Vec<_>>().join("; "),
            "landed only where read (VICTORY_LAND_READ_ONLY): ways with unordered access the title copies out of (memcpy, memmove) that the read census never saw read, since the start (a few): read for the rule and the makers' table"
        );
    }
    if !changed {
        return;
    }
    let sites = SITES.lock().unwrap_or_else(|e| e.into_inner());
    let join = |m: &BTreeMap<String, u64>| m.iter().map(|(k, v)| format!("{k} x{v}")).collect::<Vec<_>>().join("; ");
    for (&instruction, s) in sites.iter() {
        tracing::info!(
            site = %crate::cardonly::name_of(instruction),
            access = ?s.access.unwrap_or(Access::Unknown),
            loads = s.loads,
            stores = s.stores,
            inside_unread = s.inside,
            inside_unread_loads = s.inside_loads,
            outside_unread = s.outside,
            buffers = %join(&s.buffers),
            returns_to = %join(&s.tops),
            "landed only where read (VICTORY_LAND_READ_ONLY): a site of census hits on marked pages since the start (access: by the instruction's encoding; loads and stores: by the fault; returns_to: the word at the stack pointer, for a routine outside the title)"
        );
    }
}

/// A frame ended: in `trip`, what was hit is brought back; copies gone are
/// forgotten.
pub(crate) fn frame() {
    if mode() == Mode::Off {
        return;
    }
    let n = HIT_PAGES_NEXT.swap(0, Relaxed).min(HIT_PAGES.len());
    if mode() == Mode::Trip {
        // (The byte hit: a range that only shares its page is not brought back.)
        for page in HIT_PAGES.iter().take(n) {
            bring_back_over(page.swap(0, Relaxed), 1, Why::Tripped, None);
        }
    }
    if ACTIVE.load(Relaxed) != 0 {
        let mut left = LEFT.write().unwrap_or_else(|e| e.into_inner());
        let before = left.len();
        left.retain(|_, l| {
            let alive = l.copy.strong_count() > 0;
            if !alive {
                HELD.fetch_sub(l.snapshot.len(), Relaxed);
            }
            alive
        });
        ACTIVE.fetch_sub(before - left.len(), Relaxed);
    }
}

// ---------------------------------------------------------------------------
// The relay and the counters.

/// A landing put bytes into title memory at `title`, its `parts` (offsets
/// from and to) of which `put` bytes changed: counted where no code of the
/// title is known to read them.
pub(crate) fn landed(title: usize, parts: &[(usize, usize)], put: u64) {
    // (Counted with the switch off too: the port's line says it either way.)
    if put == 0 {
        return;
    }
    let Some(end) = parts.last().map(|p| p.1) else {
        return;
    };
    // A flight declared before a range was left lands it still: that is not
    // a write of the title's, and the snapshot takes it.
    if ACTIVE.load(Relaxed) != 0 {
        snapshots_take(title, title + end);
    }
    let unread = crate::port_classes::unread_runs(title, title + end);
    if unread.is_empty() {
        return;
    }
    let runs: Vec<(usize, usize)> = parts.iter().map(|&(a, b)| (title + a, title + b)).collect();
    let read: Vec<(usize, usize)> = less(&runs, &unread.iter().map(|r| (r.0, r.1)).collect::<Vec<_>>());
    let all: usize = runs.iter().map(|r| r.1 - r.0).sum();
    let unread = (all - read.iter().map(|r| r.1 - r.0).sum::<usize>()) as u64;
    count(stat::LANDED_UNREAD, unread);
    crate::portline::add(crate::portline::Fig::LandedUnread, unread);
}

/// The left ranges that meet `[from, to)` take the processor side's bytes
/// there into their snapshots (a landing of ours just put them in, into
/// title memory and the processor side alike).
fn snapshots_take(from: usize, to: usize) {
    let found: Vec<(usize, usize, Weak<Shadow>)> = {
        let left = LEFT.read().unwrap_or_else(|e| e.into_inner());
        meeting(&left, from, to).map(|(&a, l)| (a, l.end, l.copy.clone())).collect()
    };
    for (a, end, copy) in found {
        let Some(copy) = copy.upgrade() else {
            continue;
        };
        let (x, y) = (from.max(a), to.min(end));
        let side = copy.side(x - copy.span().0 as usize, y - x);
        let mut left = LEFT.write().unwrap_or_else(|e| e.into_inner());
        if let Some(l) = left.get_mut(&a)
            && l.end == end
            && side.len() == y - x
        {
            l.snapshot[x - a..y - a].copy_from_slice(&side);
        }
    }
}

/// Whether the relay tells the fences of flights that land nothing before
/// the rest of their landing.
pub(crate) fn early_fences() -> bool {
    leaving()
}

pub(crate) fn told_early(n: u64) {
    count(stat::EARLY, n);
}

/// For the frame-rate line.
pub(crate) fn log(frames: f64) {
    if mode() == Mode::Off {
        return;
    }
    let s: Vec<f64> = STATS.iter().map(|s| s.swap(0, Relaxed) as f64 / frames).collect();
    let kb = |v: f64| v / 1024.0;
    tracing::info!(
        "landed only where read (VICTORY_LAND_READ_ONLY={:?}) per frame: bytes landed into buffers no title code is known to read {:.1} KB; \
         left on the card {:.1} KB card-only, {:.1} KB written once, {:.1} KB unknown (now {} ranges, {:.1} MB of snapshots); not left out: \
         {:.1} KB not the only copy, {:.1} KB no room, {:.1} KB brought back before; sends cut {:.1} KB; brought back {:.2} times ({:.2} a title \
         write, {:.2} the title's lock, {:.2} another copy, {:.2} released, {:.2} a reader of ours, {:.2} a tripwire, {:.2} a title memcpy), {:.1} KB, {:.2} ms, \
         {:.2} failed; fences told before their batch's landing {:.1}; census hits on marked pages {:.2} reads, {:.2} writes (the sites: the lines \
         after this one)",
        mode(),
        kb(s[stat::LANDED_UNREAD]),
        kb(s[stat::LEFT]),
        kb(s[stat::LEFT + 1]),
        kb(s[stat::LEFT + 2]),
        ACTIVE.load(Relaxed),
        HELD.load(Relaxed) as f64 / (1 << 20) as f64,
        kb(s[stat::NOT_ALONE]),
        kb(s[stat::NO_ROOM]),
        kb(s[stat::NEVER]),
        kb(s[stat::CUT]),
        (0..7).map(|i| s[stat::BACK + i]).sum::<f64>(),
        s[stat::BACK],
        s[stat::BACK + 1],
        s[stat::BACK + 2],
        s[stat::BACK + 3],
        s[stat::BACK + 4],
        s[stat::BACK + 5],
        s[stat::BACK + 6],
        kb(s[stat::BACK_BYTES]),
        s[stat::BACK_US] / 1000.0,
        s[stat::BACK_FAILED],
        s[stat::EARLY],
        s[stat::HIT_READ],
        s[stat::HIT_WRITE],
    );
    if s[stat::COPIES] > 0.0 {
        tracing::info!(
            "landed only where read (VICTORY_LAND_READ_ONLY={:?}) per frame: title copies (memcpy, memmove) whose source met bytes {} {:.2}, {:.1} KB",
            mode(),
            if mode() == Mode::Check { "=1 would leave on the card" } else { "left on the card (brought back first)" },
            s[stat::COPIES],
            kb(s[stat::COPY_BYTES]),
        );
    }
    report();
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    type Card = Arc<dyn Fn(usize, usize) -> Option<Vec<u8>> + Send + Sync>;
    static CARDS: std::sync::Mutex<Vec<(u64, Card)>> = std::sync::Mutex::new(Vec::new());

    pub(crate) fn card_of(id: u64) -> Option<Card> {
        CARDS.lock().unwrap().iter().find(|c| c.0 == id).map(|c| c.1.clone())
    }

    #[test]
    fn the_switch_reads_its_settings() {
        assert_eq!(mode_of(""), Mode::Off);
        assert_eq!(mode_of("0"), Mode::Off);
        assert_eq!(mode_of("1"), Mode::On);
        assert_eq!(mode_of(" check "), Mode::Check);
        assert_eq!(mode_of("TRIP"), Mode::Trip);
        assert_eq!(mode_of("yes"), Mode::Off);
    }

    #[test]
    fn runs_less_cuts() {
        assert_eq!(less(&[(0, 100)], &[(10, 20), (50, 120)]), [(0, 10), (20, 50)]);
        assert_eq!(less(&[(0, 10), (20, 30)], &[]), [(0, 10), (20, 30)]);
        assert_eq!(less(&[(0, 10)], &[(0, 10)]), []);
        assert_eq!(less(&[(5, 15), (30, 40)], &[(0, 6), (14, 31)]), [(6, 14), (31, 40)]);
    }

    /// Brought back: the title's dwords where it wrote since the range was
    /// left, the card's everywhere else; a tail shorter than a dword too.
    #[test]
    fn bringing_back_keeps_the_titles_writes_and_takes_the_cards_bytes() {
        let snapshot = [1u8, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4];
        let mut title = snapshot;
        title[5] = 9; // the title wrote into the second dword
        title[13] = 7; // and the tail
        let card = [5u8, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8];
        let merged = merge_back(&title, &snapshot, &card);
        assert_eq!(merged, [5, 5, 5, 5, 2, 9, 2, 2, 7, 7, 7, 7, 4, 7]);
        assert_eq!(written_runs(&title, &snapshot), [(4, 8), (12, 14)]);
        assert_eq!(written_runs(&snapshot, &snapshot), []);
    }

    #[test]
    fn wanted_is_cut_to_the_range_and_leaves_out_what_came_back() {
        let runs = [(0x1000, 0x2000, Unread::Unknown), (0x3000, 0x4000, Unread::CardOnly)];
        let (w, refused) = wanted(&runs, 0x1800, 0x3800, &[(0x3100, 0x3200)]);
        assert_eq!(w, [(0x1800, 0x2000, Unread::Unknown), (0x3000, 0x3100, Unread::CardOnly), (0x3200, 0x3800, Unread::CardOnly)]);
        assert_eq!(refused, 0x100);
    }

    /// The decoder tells loads from stores from read-modify-writes.
    #[test]
    fn the_access_of_an_instruction_is_read_from_its_encoding() {
        use Access::*;
        let cases: &[(&[u8], Access)] = &[
            (&[0x48, 0x89, 0x07], Store),             // mov [rdi], rax
            (&[0x8b, 0x07], Load),                    // mov eax, [rdi]
            (&[0x48, 0x8b, 0xc1], NoMemory),          // mov rax, rcx
            (&[0xf3, 0xa4], Both),                    // rep movsb
            (&[0xf3, 0x48, 0xab], Store),             // rep stosq
            (&[0x01, 0x07], Both),                    // add [rdi], eax
            (&[0x03, 0x07], Load),                    // add eax, [rdi]
            (&[0x39, 0x07], Load),                    // cmp [rdi], eax
            (&[0x83, 0x07, 0x01], Both),              // add dword [rdi], 1
            (&[0x83, 0x3f, 0x00], Load),              // cmp dword [rdi], 0
            (&[0xc7, 0x07, 1, 0, 0, 0], Store),       // mov dword [rdi], 1
            (&[0x0f, 0x11, 0x07], Store),             // movups [rdi], xmm0
            (&[0x0f, 0x10, 0x07], Load),              // movups xmm0, [rdi]
            (&[0x66, 0x0f, 0x7f, 0x07], Store),       // movdqa [rdi], xmm0
            (&[0xf3, 0x0f, 0x7e, 0x07], Load),        // movq xmm0, [rdi]
            (&[0x66, 0x0f, 0x7e, 0x07], Store),       // movd [rdi], xmm0
            (&[0xc5, 0xf8, 0x11, 0x07], Store),       // vmovups [rdi], xmm0
            (&[0xc5, 0xfc, 0x10, 0x07], Load),        // vmovups ymm0, [rdi]
            (&[0xc5, 0xfe, 0x7f, 0x07], Store),       // vmovdqu [rdi], ymm0
            (&[0xc5, 0xfe, 0x6f, 0x07], Load),        // vmovdqu ymm0, [rdi]
            (&[0xc4, 0xc1, 0x7c, 0x11, 0x07], Store), // vmovups [r15], ymm0
            (&[0xf0, 0x0f, 0xc1, 0x07], Both),        // lock xadd [rdi], eax
            (&[0x62, 0xf1, 0x7c, 0x48, 0x11, 0x07], Unknown),
            (&[], Unknown),
        ];
        for (code, want) in cases {
            assert_eq!(access_of(code), *want, "{code:02x?}");
        }
    }

    /// Off by default: nothing is cut, nothing is counted.
    #[test]
    fn off_by_default() {
        if std::env::var_os("VICTORY_LAND_READ_ONLY").is_none() {
            assert!(!leaving() && !early_fences());
            assert!(would_leave(0x1000, 0x10).is_empty());
        }
    }

    /// A left range: sends over it are cut while title memory holds what it
    /// held; a write of the title's there brings the card's bytes back
    /// first, the title's dword kept, and then nothing is cut.
    #[test]
    fn a_left_range_is_cut_from_sends_until_the_title_writes_it() {
        let len = 0x40usize;
        let title: &'static mut [u8] = Box::leak(vec![0u8; len].into_boxed_slice());
        let side: &'static mut [u8] = Box::leak(vec![0u8; len].into_boxed_slice());
        let at = title.as_ptr() as usize;
        let copy = Shadow::unbacked(at as u64, side.as_mut_ptr(), len as u64, true);
        let card: Vec<u8> = (0..len as u8).collect();
        CARDS.lock().unwrap().push((copy.id(), Arc::new(move |a, n| Some(card[a..a + n].to_vec()))));
        {
            let mut left = LEFT.write().unwrap();
            left.insert(at, Left { end: at + len, copy: Arc::downgrade(&copy), id: copy.id(), why: Unread::Unknown, snapshot: vec![0; len] });
            ACTIVE.fetch_add(1, Relaxed);
        }
        assert_eq!(cut_sends(&copy, vec![(0, len), (len, len + 8)]), [(len, len + 8)], "the left bytes do not go up");
        // A flight declared before it was left lands dword 4 into title
        // memory and the processor side: not a write of the title's.
        title[16] = 0x10;
        side[16] = 0x10;
        snapshots_take(at + 16, at + 20);
        assert_eq!(cut_sends(&copy, vec![(0, len)]), [], "still left");
        title[16] = 0;
        side[16] = 0;
        snapshots_take(at + 16, at + 20);
        // The title writes dword 2.
        title[8] = 0xee;
        assert_eq!(cut_sends(&copy, vec![(0, len)]), [(0, len)], "brought back, it goes up whole");
        assert!(of_copy(copy.id(), at, at + len).is_empty());
        let mut want: Vec<u8> = (0..len as u8).collect();
        want[8..12].copy_from_slice(&[0xee, 0, 0, 0]);
        assert_eq!(&title[..], &want[..], "title memory: the card's bytes and the title's dword");
        assert_eq!(&side[..], &want[..], "the processor side the same");
        assert!(NEVER.read().unwrap().iter().any(|&(a, b)| a == at && b == at + len), "never left out again");
    }
}
