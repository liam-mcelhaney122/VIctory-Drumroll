//! Title buffers whose copy on the card is the only current one
//! (`VICTORY_CARD_ONLY`, off by default), and the tripwire that keeps that
//! safe: the title memory of such a copy is made inaccessible, and the first
//! access to it, by anyone, brings the card's bytes back first.
//!
//! Settings:
//! - unset, empty or `0`: nothing changes.
//! - `auto`: a copy in the card's memory (`crate::shadow::cards`) becomes
//!   card-only once, for `VICTORY_CARD_ONLY_AFTER` frames in a row (30),
//!   shaders were declared to write it and nothing of the title's was sent
//!   up to it ([`frame`]); never a copy that was demoted before in the run,
//!   a window, a copy in place, or one whose title memory another host copy
//!   also holds (a second title buffer's copy, a window, a copy of a single
//!   view, a texture: `Shadow::card_only_fits`), nor memory shown at a second
//!   address.
//! - `<address>+<length>[,...]` (hex with `0x` or decimal, as the traffic
//!   line prints them): a copy in the card's memory whose title memory meets
//!   a named range becomes card-only in the first frame shaders are declared
//!   to write it, with the same exclusions. Whole copies only: a named range
//!   that covers part of a copy makes all of the copy card-only.
//!
//! What card-only means, for the copy's title memory in whole 64 KiB blocks
//! (its "interior"; the head and tail of a copy that does not start or end on
//! one are ordinary memory): what shaders are declared to write there is not
//! compared, fetched or landed (`Host::card_before`), nothing of the CPU's
//! side goes up over it (`card_take`), and the copy's own refreshes and the
//! title's bytes put in under shader writes leave it out (`Shadow::update`,
//! `Shadow::merge_under_writes`): the layer neither reads nor writes it
//! through the title's addresses. So its pages are made `PAGE_NOACCESS` once,
//! when the copy becomes card-only, and cost nothing per frame.
//!
//! The tripwire. Whatever then touches those pages is served first, and the
//! copy is demoted for the rest of the run ([`demote`]):
//! - an instruction of the title's (or any code's) faults: the handler of
//!   `crate::watch` gives it to [`fault`] first; the faulting thread waits
//!   while the copy's current bytes are read back from the card and put into
//!   title memory and the CPU's side, the pages are made read-write again,
//!   and the instruction runs again (a write then lands on the card's bytes:
//!   it is not lost). Logged once, with the instruction as `<module>+<offset>`
//!   (the title's image is `victory-image-....dll`) and read or write.
//! - the layer's own copies of title memory (`crate::safecopy`, the kernel's
//!   reads and writes in `crate::host`) ask [`touch`] first, which demotes
//!   any card-only copy they meet before they go on (one atomic load when
//!   none is card-only).
//! - the runtime's kernel calls on the title's behalf, which do not fault but
//!   fail: file and DirectStorage reads into title memory
//!   (`crate::watch::writing`, `kernel_writing`, `title_memory_written`: the
//!   written bytes are left to the kernel, [`kernel_write`]), unmapping,
//!   splitting and freeing title memory, mapping a second view of the same
//!   pages, opening it in place, and the title's own `VirtualProtect`
//!   (`title_memory_protecting`) ask [`touch`].
//! - a title buffer released (`crate::shadow::unregister`): demoted with its
//!   bytes, then let go.
//!
//! The demotion is done by a thread of this module (a fault may come from a
//! thread that holds what the fetch needs): it waits up to 50 ms for the
//! submission lock (so no submission is half sent meanwhile; without it the
//! fetch goes behind whatever is on the queue then), copies the interior on
//! the host queue into memory the CPU reads, behind everything sent before,
//! and waits for it (`crate::host::fetch_buffer`), then makes each 64 KiB
//! block read-write and writes it, block by block, so that a thread that
//! touches a block not yet written still faults and waits. A thread waits
//! ten seconds at most; then the pages are opened with what title memory
//! held (stale bytes, logged as such).
//!
//! What it does not see: a second view of the same physical pages that the
//! runtime does not tell of, and the title's `VirtualQuery` of the pages
//! (they read as `PAGE_NOACCESS`).

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};

use crate::shadow::Shadow;

/// The unit the interior is cut on: the watch's block (`crate::watch::PAGE`).
pub(crate) const BLOCK: usize = 64 << 10;

/// What `VICTORY_CARD_ONLY` asks.
pub(crate) enum Mode {
    Off,
    Named(Vec<(usize, usize)>),
    Auto,
}

pub(crate) fn mode() -> &'static Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    MODE.get_or_init(|| {
        let text = std::env::var("VICTORY_CARD_ONLY").unwrap_or_default();
        let mode = mode_of(&text);
        match &mode {
            Mode::Off => {}
            Mode::Auto => tracing::warn!(
                after = after(),
                "VICTORY_CARD_ONLY=auto: copies in the card's memory that only shaders write become card-only after this many frames; their title \
                 memory is made inaccessible, and the first access to it fetches the card's bytes and demotes the copy for good"
            ),
            Mode::Named(ranges) => {
                let named: Vec<String> = ranges.iter().map(|&(a, b)| format!("{a:#x}+{:#x}", b - a)).collect();
                tracing::warn!(
                    ranges = ?named,
                    "VICTORY_CARD_ONLY: copies in the card's memory that meet these ranges become card-only once shaders write them; their title \
                     memory is made inaccessible, and the first access to it fetches the card's bytes and demotes the copy for good"
                );
            }
        }
        mode
    })
}

fn mode_of(text: &str) -> Mode {
    match text.trim() {
        "" | "0" => Mode::Off,
        t if t.eq_ignore_ascii_case("auto") => Mode::Auto,
        t => {
            let ranges = parse(t);
            if ranges.is_empty() { Mode::Off } else { Mode::Named(ranges) }
        }
    }
}

/// Whether anything is asked.
pub(crate) fn on() -> bool {
    !matches!(mode(), Mode::Off)
}

/// Frames in a row before a copy becomes card-only with `auto`
/// (`VICTORY_CARD_ONLY_AFTER`, 30).
pub(crate) fn after() -> u32 {
    static AFTER: OnceLock<u32> = OnceLock::new();
    *AFTER.get_or_init(|| std::env::var("VICTORY_CARD_ONLY_AFTER").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(30u32).max(1))
}

/// `<address>+<length>[,...]` as sorted, joined `(start, end)` ranges; what
/// cannot be read is said and left out.
pub(crate) fn parse(text: &str) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for item in text.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        let range = item.split_once('+').and_then(|(a, n)| Some((number(a)?, number(n)?)));
        match range {
            Some((a, n)) if n > 0 && a.checked_add(n).is_some() => out.push((a as usize, (a + n) as usize)),
            _ => tracing::warn!(item, "a range of title memory not understood (<address>+<length>, hex with 0x or decimal): left out"),
        }
    }
    out.sort_unstable();
    let mut joined: Vec<(usize, usize)> = Vec::with_capacity(out.len());
    for (a, b) in out {
        match joined.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => joined.push((a, b)),
        }
    }
    joined
}

/// A number in hex with `0x`, or decimal.
pub(crate) fn number(text: &str) -> Option<u64> {
    let text = text.trim();
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

/// `[from, to)` without what `ranges` (sorted, joined) holds, in order.
pub(crate) fn outside_of(ranges: &[(usize, usize)], from: usize, to: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = from;
    for &(a, b) in ranges.iter().filter(|r| r.0 < to && r.1 > from) {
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

/// The whole 64 KiB blocks of title memory `[start, start + len)`, if any.
pub(crate) fn interior_of(start: usize, len: usize) -> Option<(usize, usize)> {
    let lo = start.checked_next_multiple_of(BLOCK)?;
    let hi = start.checked_add(len)? / BLOCK * BLOCK;
    (lo < hi).then_some((lo, hi))
}

// ---------------------------------------------------------------------------
// A copy's state.

const ORDINARY: u8 = 0;
/// Card-only: its interior is inaccessible.
const ON: u8 = 1;
/// Being brought back ([`demote`]): still inaccessible.
const DEMOTING: u8 = 2;
/// Demoted (or turned down for good): never card-only again in this run.
const DEMOTED: u8 = 3;

/// What a copy (`Shadow`) holds of this.
#[derive(Default)]
pub(crate) struct Only {
    state: AtomicU8,
    /// Frames in a row that ended with shaders declared to write the copy
    /// and nothing sent up to it.
    streak: AtomicU32,
    /// In the frame so far: shaders were declared to write it; something of
    /// the CPU's side was sent up to it.
    declared: AtomicBool,
    sent: AtomicBool,
    /// Whether a refusal that may pass (a window in use) was said.
    said: AtomicBool,
}

impl Only {
    /// Whether the copy is card-only (or being demoted): its interior is not
    /// to be touched through the title's addresses.
    pub(crate) fn now(&self) -> bool {
        matches!(self.state.load(Acquire), ON | DEMOTING)
    }

    #[cfg(test)]
    pub(crate) fn demoted(&self) -> bool {
        self.state.load(Acquire) == DEMOTED
    }

    /// Shaders of a submission are declared to write the copy.
    pub(crate) fn declared(&self) {
        if !self.declared.load(Relaxed) {
            self.declared.store(true, Relaxed);
        }
    }

    /// Something of the CPU's side goes up to the copy.
    pub(crate) fn sent(&self) {
        if !self.sent.load(Relaxed) {
            self.sent.store(true, Relaxed);
        }
    }
}

/// The interior of `copy` while it is card-only.
pub(crate) fn of(copy: &Shadow) -> Option<(usize, usize)> {
    if !copy.only().now() {
        return None;
    }
    let (start, len) = copy.span();
    interior_of(start as usize, len as usize)
}

/// `[from, to)` (title addresses) of `copy` without its card-only interior.
pub(crate) fn cut(copy: &Shadow, from: usize, to: usize) -> Vec<(usize, usize)> {
    match of(copy) {
        Some(inner) => outside_of(&[inner], from, to),
        None if from < to => vec![(from, to)],
        None => Vec::new(),
    }
}

/// Since the last line: bytes of declared shader writes left on the card (not
/// compared, fetched or landed), and bytes of the CPU's side not sent up.
static CUT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The declared shader writes `[from, to)` (title addresses) of `copy` to
/// compare and fetch: without its card-only interior. Notes the declaration
/// for [`frame`].
pub(crate) fn to_fetch(copy: &Shadow, from: usize, to: usize) -> Vec<(usize, usize)> {
    if !on() && !any() {
        return vec![(from, to)];
    }
    copy.only().declared();
    let kept = cut(copy, from, to);
    let left: usize = (to - from) - kept.iter().map(|r| r.1 - r.0).sum::<usize>();
    CUT[0].fetch_add(left as u64, Relaxed);
    kept
}

/// The offsets `runs` of `copy` that are to go up: without its card-only
/// interior. Notes for [`frame`] whether something still goes up.
pub(crate) fn cut_sends(copy: &Shadow, runs: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    if !on() && !any() {
        return runs;
    }
    let out = match of(copy) {
        Some(inner) => {
            let start = copy.span().0 as usize;
            cut_sends_of(&[inner], start, runs)
        }
        None => runs,
    };
    if !out.is_empty() {
        copy.only().sent();
    }
    out
}

fn cut_sends_of(ranges: &[(usize, usize)], start: usize, runs: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let mut out = Vec::with_capacity(runs.len());
    let mut cut = 0;
    for (a, b) in runs {
        let kept = outside_of(ranges, start + a, start + b);
        cut += (b - a) - kept.iter().map(|r| r.1 - r.0).sum::<usize>();
        out.extend(kept.into_iter().map(|(x, y)| (x - start, y - start)));
    }
    CUT[1].fetch_add(cut as u64, Relaxed);
    out
}

// ---------------------------------------------------------------------------
// The card-only copies, for the tripwire.

/// A card-only copy: its interior, the copy (held while it is card-only:
/// it is let go only after it was demoted) and its demotion, which knows the
/// other views of its pages.
struct Live {
    lo: usize,
    hi: usize,
    copy: Arc<Shadow>,
    job: Arc<Job>,
}

impl Live {
    /// Whether `[at, end)` meets the interior or one of its other views.
    fn meets(&self, at: usize, end: usize) -> bool {
        (self.lo < end && at < self.hi) || self.job.aliases.iter().any(|&(_, other)| other < end && at < other + BLOCK)
    }

    /// The interior and the other views' blocks, as ranges.
    fn ranges(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        std::iter::once((self.lo, self.hi)).chain(self.job.aliases.iter().map(|&(_, other)| (other, other + BLOCK)))
    }
}

/// Who asked for a demotion.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Who {
    /// An instruction faulted: its address, and whether it wrote.
    Fault { at: usize, write: bool, layer: bool },
    /// A copy of the layer's, a kernel call, a change of mapping...
    Asked(&'static str),
}

#[derive(Default)]
struct JobState {
    asked: bool,
    done: bool,
    abandoned: bool,
    /// Title addresses the kernel writes (or wrote): not landed.
    keep: Vec<(usize, usize)>,
}

#[derive(Default)]
struct Job {
    state: Mutex<JobState>,
    moved: Condvar,
    /// The other views of the interior's pages, closed with it: per 64 KiB
    /// block, the block's address in the interior and another address that
    /// shows the same physical page (`crate::inplace::aliases_of`).
    aliases: Vec<(usize, usize)>,
}

/// The card-only copies, by interior.
static LIVE: RwLock<Vec<Live>> = RwLock::new(Vec::new());

/// How many are in [`LIVE`]: [`touch`]'s first look.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// Every interior that ever was card-only in this run: a thread that faulted
/// there just before the copy was demoted finds the page open and runs again.
static EVER: RwLock<Vec<(usize, usize)>> = RwLock::new(Vec::new());
static EVER_ANY: AtomicBool = AtomicBool::new(false);

/// A bit per MiB of the address space (hashed into 4,096): a range that
/// meets no set bit meets no card-only copy nor another view of one.
static FILTER: [AtomicU64; 64] = [const { AtomicU64::new(0) }; 64];

fn chunks(at: usize, len: usize) -> impl Iterator<Item = usize> {
    let first = at >> 20;
    let last = at.saturating_add(len.max(1) - 1) >> 20;
    // (More than 4,096 MiB: every bit is looked at anyway.)
    (first..=last.min(first + 4096)).map(|c| (c ^ (c >> 12) ^ (c >> 24)) & 4095)
}

fn refilter(live: &[Live]) {
    let mut bits = [0u64; 64];
    for l in live {
        for (a, b) in l.ranges() {
            for c in chunks(a, b - a) {
                bits[c / 64] |= 1 << (c % 64);
            }
        }
    }
    for (word, bits) in FILTER.iter().zip(bits) {
        word.store(bits, Release);
    }
}

fn filtered(at: usize, len: usize) -> bool {
    chunks(at, len).any(|c| FILTER[c / 64].load(Acquire) & (1 << (c % 64)) != 0)
}

/// Whether any copy is card-only now.
pub(crate) fn any() -> bool {
    ACTIVE.load(Relaxed) != 0
}

/// The title is about to change the protection of its memory
/// `[at, at + len)` (its own `VirtualProtect`): a card-only copy there gives
/// its bytes back first, and is opened.
pub fn title_memory_protecting(at: usize, len: usize) {
    touch(at, len, "the title changes the protection of its memory");
}

/// Whether any 64 KiB block of `[from, to)` (block numbers) is card-only:
/// the watch leaves such blocks' protection alone.
pub(crate) fn holds_blocks(from: usize, to: usize) -> bool {
    if ACTIVE.load(Acquire) == 0 {
        return false;
    }
    let (at, end) = (from.saturating_mul(BLOCK), to.saturating_mul(BLOCK));
    if !filtered(at, end - at) {
        return false;
    }
    LIVE.read().unwrap_or_else(|e| e.into_inner()).iter().any(|l| l.meets(at, end))
}

/// Block numbers `[from, to)` without the card-only ones, in runs; `None` if
/// none of them is card-only.
pub(crate) fn outside_blocks(from: usize, to: usize) -> Option<Vec<(usize, usize)>> {
    if !holds_blocks(from, to) {
        return None;
    }
    let inner: Vec<(usize, usize)> = LIVE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .flat_map(|l| l.ranges().map(|(a, b)| (a / BLOCK, b / BLOCK)).collect::<Vec<_>>())
        .collect();
    let mut inner = inner;
    inner.sort_unstable();
    Some(outside_of(&inner, from, to))
}

thread_local! {
    /// The demoting thread: its own writes go through.
    static DEMOTER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Before the layer reads or writes title memory `[at, at + len)` through
/// the title's addresses (`crate::safecopy`, the kernel's copies in
/// `crate::host`), and before the runtime changes it (unmaps, frees,
/// protects, maps it again): a card-only copy there is demoted first.
#[inline]
pub(crate) fn touch(at: usize, len: usize, why: &'static str) {
    if ACTIVE.load(Relaxed) == 0 || len == 0 {
        return;
    }
    touch_slow(at, len, Who::Asked(why), None);
}

/// [`touch`] of both sides of a copy.
#[inline]
pub(crate) fn touch2(a: usize, b: usize, len: usize) {
    if ACTIVE.load(Relaxed) == 0 || len == 0 {
        return;
    }
    touch_slow(a, len, Who::Asked("a copy of the layer's"), None);
    touch_slow(b, len, Who::Asked("a copy of the layer's"), None);
}

/// The kernel writes, or wrote through another view, title memory
/// `[at, at + len)`: a card-only copy there is demoted with the card's bytes
/// everywhere but there.
pub(crate) fn kernel_write(at: usize, len: usize) {
    if ACTIVE.load(Relaxed) == 0 || len == 0 {
        return;
    }
    touch_slow(at, len, Who::Asked("a write of the kernel's"), Some((at, at.saturating_add(len))));
}

fn touch_slow(at: usize, len: usize, who: Who, keep: Option<(usize, usize)>) {
    touch_but(None, at, len, who, keep);
}

/// [`touch_slow`], but not of the card-only copy `but` itself.
fn touch_but(but: Option<&Shadow>, at: usize, len: usize, who: Who, keep: Option<(usize, usize)>) {
    if DEMOTER.with(std::cell::Cell::get) || !filtered(at, len) {
        return;
    }
    let end = at.saturating_add(len);
    let met: Vec<(Arc<Job>, Arc<Shadow>, usize, usize)> = LIVE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|l| l.meets(at, end) && !but.is_some_and(|b| std::ptr::eq(Arc::as_ptr(&l.copy), b)))
        .map(|l| (l.job.clone(), l.copy.clone(), l.lo, l.hi))
        .collect();
    for (job, copy, lo, hi) in met {
        demote(&job, &copy, lo, hi, who, keep);
    }
}

/// A host copy (`copy`: a title buffer's, a window, ...) is given to a list
/// for `[at, at + len)` (`Shadow::refresh`): a card-only copy whose memory,
/// or another view of it, lies there is demoted first (the copy's refresh
/// asks the watch what the title wrote, which cannot say what shaders wrote
/// into the card-only copy: its bytes must be in title memory first). Not
/// the card-only copy itself.
#[inline]
pub(crate) fn asked(copy: &Shadow, at: usize, len: usize) {
    if ACTIVE.load(Relaxed) == 0 || len == 0 {
        return;
    }
    touch_but(Some(copy), at, len, Who::Asked("another host copy of its memory was given to a list"), None);
}

/// From the exception handler of `crate::watch`, first: an access violation
/// in a card-only copy's interior is served ([`demote`]) and the instruction
/// is to run again (true). Also true for one in an interior that was
/// card-only and is open now (it faulted before the demotion ended).
pub(crate) fn fault(code: i32, parameters: u32, information: &[usize], instruction: usize) -> bool {
    const ACCESS_VIOLATION: i32 = 0xC000_0005_u32 as i32;
    if code != ACCESS_VIOLATION || parameters < 2 || !EVER_ANY.load(Acquire) || DEMOTER.with(std::cell::Cell::get) {
        return false;
    }
    let (kind, at) = (information[0], information[1]);
    let met = LIVE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|l| l.meets(at, at + 1))
        .map(|l| (l.job.clone(), l.copy.clone(), l.lo, l.hi));
    if let Some((job, copy, lo, hi)) = met {
        let layer = crate::safecopy::failing_exit(instruction).is_some();
        demote(&job, &copy, lo, hi, Who::Fault { at: instruction, write: kind == 1, layer }, None);
        return true;
    }
    if !EVER.read().unwrap_or_else(|e| e.into_inner()).iter().any(|&(lo, hi)| lo <= at && at < hi) {
        return false;
    }
    open_for(at, kind == 1)
}

/// Whether the page at `at` is committed and open to the access now.
fn open_for(at: usize, write: bool) -> bool {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_READONLY, PAGE_READWRITE, VirtualQuery,
    };
    // SAFETY: plain data the query fills in.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out pointer of the right size.
    let n = unsafe { VirtualQuery(at as *const _, &mut info, size_of_val(&info)) };
    n != 0
        && info.State == MEM_COMMIT
        && match info.Protect & 0xff {
            PAGE_READWRITE | PAGE_EXECUTE_READWRITE => true,
            PAGE_READONLY | PAGE_EXECUTE_READ => !write,
            _ => false,
        }
}

/// The longest a thread waits for a demotion; then the pages are opened
/// with what title memory held.
const WAIT_MOST: std::time::Duration = std::time::Duration::from_secs(10);

/// Demotes the card-only copy `copy` (interior `[lo, hi)`) once, and waits
/// until it is done: by the thread of this module, which fetches the card's
/// bytes and lands them; `keep` (title addresses) is the kernel's to write.
fn demote(job: &Arc<Job>, copy: &Arc<Shadow>, lo: usize, hi: usize, who: Who, keep: Option<(usize, usize)>) {
    let began = std::time::Instant::now();
    let mut state = job.state.lock().unwrap_or_else(|e| e.into_inner());
    if state.done {
        return;
    }
    if let Some(keep) = keep {
        state.keep.push(keep);
    }
    if !state.asked {
        state.asked = true;
        let _ = copy.only().state.compare_exchange(ON, DEMOTING, AcqRel, Acquire);
        send(Demotion { job: job.clone(), copy: copy.clone(), lo, hi, who, asked: began });
    }
    while !state.done {
        let left = WAIT_MOST.saturating_sub(began.elapsed());
        if left.is_zero() {
            // The demoting thread is held up (by something this thread holds,
            // it may be): the pages are opened with what title memory holds.
            state.abandoned = true;
            drop(state);
            open_pages(job, lo, hi);
            done(job, copy, lo, hi);
            tracing::warn!(
                at = format_args!("{lo:#x}+{:#x}", hi - lo),
                who = %said(who),
                "VICTORY_CARD_ONLY: a demotion was not done in ten seconds; the copy's title memory is opened as it was (stale bytes)"
            );
            return;
        }
        state = job.moved.wait_timeout(state, left).unwrap_or_else(|e| e.into_inner()).0;
    }
}

struct Demotion {
    job: Arc<Job>,
    copy: Arc<Shadow>,
    lo: usize,
    hi: usize,
    who: Who,
    asked: std::time::Instant,
}

fn send(d: Demotion) {
    static LINE: OnceLock<Mutex<std::sync::mpsc::Sender<Demotion>>> = OnceLock::new();
    let line = LINE.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Demotion>();
        let _ = std::thread::Builder::new().name("victory card-only demotions".into()).spawn(move || {
            DEMOTER.with(|d| d.set(true));
            while let Ok(d) = rx.recv() {
                demote_now(d);
            }
        });
        Mutex::new(tx)
    });
    let _ = line.lock().unwrap_or_else(|e| e.into_inner()).send(d);
}

/// The card's bytes of `[at, at + n)` of `copy` (offsets in the copy).
fn card_bytes(copy: &Shadow, at: usize, n: usize) -> Option<Vec<u8>> {
    #[cfg(test)]
    if let Some(card) = tests::card_of(copy.id()) {
        return card(at, n);
    }
    crate::host::host()?.card_only_fetch(&copy.buffer, at as u64, n as u64)
}

fn demote_now(d: Demotion) {
    let (start, _) = d.copy.span();
    let start = start as usize;
    let fetching = std::time::Instant::now();
    let bytes = card_bytes(&d.copy, d.lo - start, d.hi - d.lo);
    let fetched = fetching.elapsed();
    let mut state = d.job.state.lock().unwrap_or_else(|e| e.into_inner());
    if state.abandoned || state.done {
        return;
    }
    let keep = {
        // (What the kernel writes at another view is these bytes of the
        // interior.)
        let mut keep = in_interior(&d.job, d.lo, d.hi, std::mem::take(&mut state.keep));
        keep.sort_unstable();
        let mut joined: Vec<(usize, usize)> = Vec::new();
        for (a, b) in keep {
            match joined.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => joined.push((a, b)),
            }
        }
        joined
    };
    let landing = std::time::Instant::now();
    let landed = land(&d.copy, &d.job, d.lo, d.hi, bytes.as_deref(), &keep);
    done(&d.job, &d.copy, d.lo, d.hi);
    state.done = true;
    d.job.moved.notify_all();
    drop(state);
    let waited = d.asked.elapsed();
    DEMOTED_NOW.fetch_add(1, Relaxed);
    if let Who::Fault { .. } = d.who {
        HITS.lock().unwrap_or_else(|e| e.into_inner()).push(said(d.who));
    }
    tracing::warn!(
        copy = format_args!("{:#x}+{:#x}", start, d.copy.span().1),
        interior = format_args!("{:#x}+{:#x}", d.lo, d.hi - d.lo),
        who = %said(d.who),
        fetched = bytes.is_some(),
        landed_mb = format_args!("{:.2}", landed as f64 / 1e6),
        fetch_ms = format_args!("{:.2}", fetched.as_secs_f64() * 1e3),
        land_ms = format_args!("{:.2}", landing.elapsed().as_secs_f64() * 1e3),
        waited_ms = format_args!("{:.2}", waited.as_secs_f64() * 1e3),
        "VICTORY_CARD_ONLY: tripwire: a card-only copy was touched; the card's bytes were put into title memory and the copy is an ordinary \
         one for the rest of the run (fetched=false: the card could not be read, the title sees what its memory held)"
    );
}

/// Puts the card's `bytes` of the interior `[lo, hi)` into title memory and
/// the copy's CPU side, block by block, each block opened just before it is
/// written (a thread that touches a block not yet written faults and
/// waits); `keep` is left to the kernel (its CPU side too: what the kernel
/// writes then differs from it and goes up). Without bytes the blocks are
/// opened as they are. The bytes put into title memory.
fn land(copy: &Shadow, job: &Job, lo: usize, hi: usize, bytes: Option<&[u8]>, keep: &[(usize, usize)]) -> usize {
    let start = copy.span().0 as usize;
    let mut landed = 0;
    let mut at = lo;
    while at < hi {
        let end = (at + BLOCK).min(hi);
        protect(at, end - at, PAGE_READWRITE_);
        if let Some(bytes) = bytes {
            for (a, b) in outside_of(keep, at, end) {
                let from = &bytes[a - lo..b - lo];
                // SAFETY: title memory just opened; a page that went
                // meanwhile fails the copy.
                if unsafe { crate::safecopy::copy(a as *mut u8, from.as_ptr(), b - a) } {
                    landed += b - a;
                }
                copy.put_side(a - start, from);
            }
        }
        // The same physical page at its other views shows those bytes now:
        // they are opened after them.
        for &(_, other) in job.aliases.iter().filter(|&&(own, _)| own == at) {
            protect(other, BLOCK, PAGE_READWRITE_);
        }
        at = end;
    }
    landed
}

/// `keep` (title addresses, some at other views of the interior's pages) as
/// addresses of the interior `[lo, hi)`.
fn in_interior(job: &Job, lo: usize, hi: usize, keep: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (a, b) in keep {
        if a < hi && lo < b {
            out.push((a.max(lo), b.min(hi)));
        }
        for &(own, other) in &job.aliases {
            let (x, y) = (a.max(other), b.min(other + BLOCK));
            if x < y {
                out.push((own + (x - other), own + (y - other)));
            }
        }
    }
    out
}

const PAGE_READWRITE_: u32 = windows_sys::Win32::System::Memory::PAGE_READWRITE;

/// Sets the protection of committed pages of `[at, at + len)`, region by
/// region; whether every region took it.
fn protect(at: usize, len: usize, to: u32) -> bool {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, VirtualProtect, VirtualQuery};
    let end = at + len;
    let mut all = true;
    let mut here = at;
    while here < end {
        // SAFETY: plain data the query fills in.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a valid out pointer of the right size.
        if unsafe { VirtualQuery(here as *const _, &mut info, size_of_val(&info)) } == 0 {
            return false;
        }
        let next = (info.BaseAddress as usize).saturating_add(info.RegionSize).min(end).max(here + 4096);
        if info.State == MEM_COMMIT {
            let mut old = 0;
            // SAFETY: committed title memory of one region; only its
            // protection changes.
            all &= unsafe { VirtualProtect(here as *const _, next - here, to, &mut old) } != 0;
        } else {
            all = false;
        }
        here = next;
    }
    all
}

fn open_pages(job: &Job, lo: usize, hi: usize) {
    protect(lo, hi - lo, PAGE_READWRITE_);
    for &(_, other) in &job.aliases {
        protect(other, BLOCK, PAGE_READWRITE_);
    }
}

/// The demotion of `copy` is over: it is an ordinary copy for good, and
/// nothing of it is card-only any more.
fn done(job: &Arc<Job>, copy: &Arc<Shadow>, lo: usize, hi: usize) {
    copy.only().state.store(DEMOTED, Release);
    let mut live = LIVE.write().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = live.iter().position(|l| Arc::ptr_eq(&l.job, job)) {
        let gone = live.remove(i);
        ACTIVE.fetch_sub(1, AcqRel);
        LIVE_BYTES.fetch_sub((gone.hi - gone.lo) as u64, Relaxed);
    }
    refilter(&live);
    let _ = (lo, hi);
}

/// `<module file>+<offset>` of an instruction (`?` if no module holds it).
pub(crate) fn name_of(at: usize) -> String {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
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

fn said(who: Who) -> String {
    match who {
        Who::Fault { at, write, layer } => {
            format!("{} {} ({})", name_of(at), if write { "wrote" } else { "read" }, if layer { "a copy of the layer's" } else { "an instruction" })
        }
        Who::Asked(why) => why.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Becoming card-only.

/// Card-only copies' interiors' bytes.
static LIVE_BYTES: AtomicU64 = AtomicU64::new(0);
/// Since the last line: copies made card-only, copies demoted.
static PROMOTED_NOW: AtomicU64 = AtomicU64::new(0);
static DEMOTED_NOW: AtomicU64 = AtomicU64::new(0);
/// Since the last line: the tripwire's hits by instruction.
static HITS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Makes `copy` card-only: its interior is protected, and it stays so until
/// something touches it. Not if it was ever card-only, or turned down for
/// good (pages that are not all committed read-write: memory the title
/// protects itself, or holds in place).
pub(crate) fn promote(copy: &Arc<Shadow>) -> Result<(), &'static str> {
    let (start, len) = copy.span();
    let (lo, hi) = interior_of(start as usize, len as usize).ok_or("no whole 64 KiB block")?;
    // Every other view of its pages is closed with it (the title shows the
    // same physical pages at several addresses, `re_notes/pools.md`).
    let aliases = crate::inplace::aliases_of(lo, hi)?;
    copy.only().state.compare_exchange(ORDINARY, ON, AcqRel, Acquire).map_err(|_| "card-only or demoted before")?;
    crate::watch::install();
    let job = Arc::new(Job { aliases, ..Job::default() });
    {
        let mut live = LIVE.write().unwrap_or_else(|e| e.into_inner());
        let at = live.partition_point(|l| l.lo < lo);
        live.insert(at, Live { lo, hi, copy: copy.clone(), job: job.clone() });
        ACTIVE.fetch_add(1, AcqRel);
        LIVE_BYTES.fetch_add((hi - lo) as u64, Relaxed);
        refilter(&live);
    }
    {
        let mut ever = EVER.write().unwrap_or_else(|e| e.into_inner());
        ever.push((lo, hi));
        ever.extend(job.aliases.iter().map(|&(_, other)| (other, other + BLOCK)));
        EVER_ANY.store(true, Release);
    }
    let mut runs: Vec<(usize, usize)> = vec![(lo, hi)];
    let mut others: Vec<usize> = job.aliases.iter().map(|a| a.1).collect();
    others.sort_unstable();
    for other in others {
        match runs.last_mut() {
            Some(last) if runs.len() > 1 && last.1 == other => last.1 = other + BLOCK,
            _ => runs.push((other, other + BLOCK)),
        }
    }
    let closed = runs.iter().position(|&(a, b)| !crate::watch::card_only_protect(a, b));
    if let Some(failed) = closed {
        for &(a, b) in &runs[..failed] {
            protect(a, b - a, PAGE_READWRITE_);
        }
        // Nothing was protected: as it was, and not asked again.
        job.state.lock().unwrap_or_else(|e| e.into_inner()).done = true;
        done(&job, copy, lo, hi);
        return Err("its pages are not all committed read-write");
    }
    PROMOTED_NOW.fetch_add(1, Relaxed);
    Ok(())
}

/// For tests and the end of a copy: makes `copy` an ordinary copy with its
/// card bytes (if card-only), as a touch would.
pub(crate) fn demote_copy(copy: &Shadow, why: &'static str) {
    if !copy.only().now() {
        return;
    }
    let met: Vec<(Arc<Job>, Arc<Shadow>, usize, usize)> = LIVE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|l| std::ptr::eq(Arc::as_ptr(&l.copy), copy))
        .map(|l| (l.job.clone(), l.copy.clone(), l.lo, l.hi))
        .collect();
    for (job, copy, lo, hi) in met {
        demote(&job, &copy, lo, hi, Who::Asked(why), None);
    }
}

/// What a frame's end decides for `copy` (its flags taken): whether it is to
/// become card-only now.
pub(crate) fn wanted(copy: &Shadow, mode: &Mode, after: u32) -> bool {
    let only = copy.only();
    let declared = only.declared.swap(false, Relaxed);
    let sent = only.sent.swap(false, Relaxed);
    if only.state.load(Acquire) != ORDINARY {
        return false;
    }
    match mode {
        Mode::Off => false,
        Mode::Auto => {
            if !declared || sent {
                only.streak.store(0, Relaxed);
                return false;
            }
            only.streak.fetch_add(1, Relaxed) + 1 >= after
        }
        Mode::Named(ranges) => {
            let (start, len) = copy.span();
            let (start, end) = (start as usize, (start + len) as usize);
            declared && ranges.iter().any(|&(a, b)| a < end && start < b)
        }
    }
}

/// A frame ended (the title's present): the copies that are to become
/// card-only do, those that may.
pub(crate) fn frame() {
    if !on() {
        return;
    }
    let mode = mode();
    let after = after();
    let want: Vec<Arc<Shadow>> = crate::shadow::carded_copies().into_iter().filter(|c| wanted(c, mode, after)).collect();
    if want.is_empty() {
        return;
    }
    // Under the submission lock, with nothing in the air: no refresh or
    // landing of these copies is under way while their pages close.
    // And no change of mapping meanwhile (`crate::watch::title_memory_reading`):
    // the other views of a copy's pages are what they were when listed until
    // they are closed; a view mapped after that demotes it
    // (`crate::watch::views_mapped`).
    crate::host::quiet(|| {
        let _mapping = crate::watch::title_memory_reading();
        for copy in &want {
            let fits = copy.card_only_fits();
            let made = fits.and_then(|()| promote(copy));
            let (start, len) = copy.span();
            match made {
                Ok(()) => tracing::info!(
                    copy = format_args!("{start:#x}+{len:#x}"),
                    "VICTORY_CARD_ONLY: a copy is card-only (its title memory is closed until something touches it)"
                ),
                Err(why) if why.starts_with("a window in use") => {
                    // A window may fall idle: asked again after as many frames.
                    copy.only().streak.store(0, Relaxed);
                    if !copy.only().said.swap(true, Relaxed) {
                        tracing::info!(copy = format_args!("{start:#x}+{len:#x}"), why, "VICTORY_CARD_ONLY: a copy stays ordinary for now");
                    }
                }
                Err(why) => {
                    // Not again: what made it unfit stays, as a rule.
                    copy.only().state.store(DEMOTED, Release);
                    // Pages shown at other addresses too: the title may read or
                    // write them there, where no tripwire is (`crate::inplace`).
                    let (from, to) = (start as usize, (start + len) as usize);
                    let others = crate::inplace::other_views(from, to, 4096);
                    let said: Vec<String> = others.iter().take(16).map(|at| format!("{at:#x}")).collect();
                    tracing::info!(
                        copy = format_args!("{start:#x}+{len:#x}"),
                        why,
                        other_views = others.len(),
                        at = %said.join(" "),
                        "VICTORY_CARD_ONLY: a copy stays ordinary (other_views: 64 KiB pages of other addresses showing its pages, the first 16 named)"
                    );
                }
            }
        }
    });
}

/// For the frame-rate line, over `frames` frames.
#[cfg(feature = "diagnostics")]
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let per = |n: u64| n as f64 / frames.max(1.0);
    let mb = |i: usize| per(CUT[i].swap(0, Relaxed)) / 1e6;
    let hits = std::mem::take(&mut *HITS.lock().unwrap_or_else(|e| e.into_inner()));
    tracing::info!(
        "VICTORY_CARD_ONLY per frame: {} copies card-only ({:.1} MB of title memory closed); {:.2} promoted and {:.2} demoted per frame ({} and {} \
         since the last line); {:.2} MB of declared shader writes left on the card, {:.2} MB of the CPU's side not sent up over them; tripwire hits: {}",
        ACTIVE.load(Relaxed),
        LIVE_BYTES.load(Relaxed) as f64 / 1e6,
        per(PROMOTED_NOW.load(Relaxed)),
        per(DEMOTED_NOW.load(Relaxed)),
        PROMOTED_NOW.swap(0, Relaxed),
        DEMOTED_NOW.swap(0, Relaxed),
        mb(0),
        mb(1),
        if hits.is_empty() { "none".to_owned() } else { hits.join("; ") }
    );
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// What a test's "card" holds for a copy: its bytes at offsets of the
    /// copy, by the copy's number.
    pub(crate) type Card = Arc<dyn Fn(usize, usize) -> Option<Vec<u8>> + Send + Sync>;

    static CARDS: Mutex<Vec<(u64, Card)>> = Mutex::new(Vec::new());

    /// The card of the copy numbered `id`, if a test gave one.
    pub(super) fn card_of(id: u64) -> Option<Card> {
        CARDS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|c| c.0 == id).map(|c| c.1.clone())
    }

    /// Gives the copy numbered `id` a card.
    pub(crate) fn give_card(id: u64, card: Card) {
        CARDS.lock().unwrap_or_else(|e| e.into_inner()).push((id, card));
    }

    #[test]
    fn settings_are_read() {
        assert!(matches!(mode_of(""), Mode::Off));
        assert!(matches!(mode_of("0"), Mode::Off));
        assert!(matches!(mode_of(" Auto "), Mode::Auto));
        assert!(matches!(mode_of("nonsense"), Mode::Off));
        match mode_of("0x960710000+0x2d00000, 0xaeaf30000+0x1cc000") {
            Mode::Named(r) => assert_eq!(r, [(0x9_6071_0000, 0x9_6341_0000), (0xa_eaf3_0000, 0xa_eb0f_c000)]),
            _ => panic!("a list"),
        }
        assert_eq!(parse("100+50,140+20,160+1,nonsense,5+0,7"), [(100, 161)]);
        assert_eq!(number("0X1f"), Some(31));
    }

    #[test]
    fn the_interior_is_the_whole_blocks() {
        // The 20 MB buffer of the traffic line: its last 0x2200 bytes are no
        // whole block.
        assert_eq!(interior_of(0x234_b396_0000, 0x141_2200), Some((0x234_b396_0000, 0x234_b4d7_0000)));
        assert_eq!(interior_of(0x9_5fa6_4c00, 0x17_5c00), Some((0x9_5fa7_0000, 0x9_5fbd_0000)));
        assert_eq!(interior_of(0x1_0001_0000, 0x1_0000), Some((0x1_0001_0000, 0x1_0002_0000)));
        assert_eq!(interior_of(0x1_0000_1000, 0x1_0000), None);
        assert_eq!(outside_of(&[(100, 200), (300, 400)], 0, 1000), [(0, 100), (200, 300), (400, 1000)]);
        assert!(outside_of(&[(100, 200)], 120, 180).is_empty());
        assert_eq!(cut_sends_of(&[(0x1100, 0x1300)], 0x1000, vec![(0, 0x80), (0xf0, 0x400)]), [(0, 0x80), (0xf0, 0x100), (0x300, 0x400)]);
    }

    #[test]
    fn the_filter_finds_what_meets_a_range() {
        assert_eq!(chunks(0x400_0000 - 1, 2).collect::<Vec<_>>(), [0, 1]);
        assert_eq!(chunks(0x1_0000_0000, 1).collect::<Vec<_>>(), [0x40 & 4095]);
    }
}
