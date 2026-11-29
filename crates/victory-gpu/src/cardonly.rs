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

use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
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

/// Whether anything is asked: `VICTORY_CARD_ONLY`, or the buffer port's
/// rows (`VICTORY_PORT_BUFFERS=1|all`, `crate::port_buffers`).
pub(crate) fn on() -> bool {
    !matches!(mode(), Mode::Off) || crate::port_buffers::acting()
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
/// Named shaders-only by the buffer port when its copy was made, not closed
/// yet: its own refresh, sends and fetch leave its interior alone already
/// (it would otherwise read and land pages a closed neighbour shares), and it
/// is closed at the next frame's end after shaders wrote it ([`frame`]).
const PENDING: u8 = 4;
/// Card-only with its pages open: a buffer of the transient placer, in the
/// row ([`ROW`]); nothing of it is fetched, landed or sent up, and a rotating
/// look at its pages ([`row_frame`]) ends the row if something we did not
/// do writes them.
const OPEN: u8 = 5;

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
    /// The number of the last plan that declared shader writes of it
    /// ([`to_fetch`]): of copies over the same physical pages, the one
    /// declared last is the one whose bytes the page holds ([`demote_now`]).
    last: AtomicU64,
    /// A copy of the buffer port's, pending: frames its title memory was
    /// looked at and held the same ([`look`]), and what it held.
    looks: AtomicU32,
    seen: Mutex<Vec<u128>>,
    /// Looks that found its pages changed by a landing of ours ([`look`]).
    ours: AtomicU32,
    /// The frame before which it is not looked at again (a window in use).
    retry_at: AtomicU64,
    /// Whether its region is the whole 64 KiB pages it lies on, not only the
    /// whole blocks inside it ([`region`]).
    whole: AtomicBool,
}

impl Only {
    /// Whether the copy is card-only (or being demoted): its interior is not
    /// to be touched through the title's addresses.
    pub(crate) fn now(&self) -> bool {
        matches!(self.state.load(Acquire), ON | DEMOTING | PENDING | OPEN)
    }

    /// The buffer port names the copy shaders-only as it is made
    /// ([`PENDING`]).
    pub(crate) fn pend(&self) {
        let _ = self.state.compare_exchange(ORDINARY, PENDING, AcqRel, Acquire);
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

/// What `copy` is to card-only, in words (for lines).
pub(crate) fn state_of(copy: &Shadow) -> &'static str {
    match copy.only().state.load(Acquire) {
        ON => "card-only",
        DEMOTING => "being demoted",
        DEMOTED => "ordinary for good",
        PENDING => "pending",
        OPEN => "card-only, open (the transient row)",
        _ if by_place(copy).is_some() => "ordinary, the buffer port's",
        _ => "ordinary",
    }
}

/// The interior of `copy` while it is card-only.
pub(crate) fn of(copy: &Shadow) -> Option<(usize, usize)> {
    if !copy.only().now() {
        return None;
    }
    region(copy)
}

/// The return address of the title's placer of the frame's transient
/// resources (`re_notes/creators.md` section 5, read: `+0x2473e20` maps
/// whole 64 KiB pool pages at each entry's address and makes the resource
/// there, returning through `+0x24740d5`): a page it gives an entry holds
/// nothing of anyone else's while the entry lives.
const TRANSIENT_PLACER: usize = 0x24740d5;

/// What of `copy`'s title memory is closed when it is card-only: its whole
/// 64 KiB blocks; for a buffer of the transient placer that starts on a page,
/// every page it lies on, its last one whole (a tail left open is landed as
/// ordinary memory, onto a pool page another transient holds: the echo
/// between transients).
pub(crate) fn region(copy: &Shadow) -> Option<(usize, usize)> {
    let (start, len) = copy.span();
    let (start, len) = (start as usize, len as usize);
    if copy.only().whole.load(Relaxed) && start.is_multiple_of(BLOCK) && len > 0 {
        return Some((start, (start + len).next_multiple_of(BLOCK)));
    }
    interior_of(start, len)
}

/// Marks `copy` pending ([`PENDING`]) for the buffer port, its region whole
/// pages if the transient placer made it.
pub(crate) fn pend(copy: &Shadow, place: crate::port_buffers::Place) {
    if place == crate::port_buffers::Place::At(TRANSIENT_PLACER) {
        copy.only().whole.store(true, Relaxed);
    }
    copy.only().pend();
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
    static PLANS: AtomicU64 = AtomicU64::new(1);
    copy.only().last.store(PLANS.fetch_add(1, Relaxed), Relaxed);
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
    /// The same, with the address touched and (diagnostics builds) the
    /// layer's functions on the stack.
    Touched(&'static str, usize, usize),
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
    /// Where the title made it, if the buffer port closed it (else `auto` or
    /// the list did): for the lines per place.
    place: Option<crate::port_buffers::Place>,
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

/// Sorted, joined ranges of title memory: what [`CLOSED`] and [`ROW_RUNS`]
/// publish.
struct Runs(Vec<(usize, usize)>);

/// Every closed block (card-only copies' regions and every other view of
/// them), published for the paths that run thousands of times a frame (each
/// copy of the layer's, each copy given to a list): one load and a binary
/// search, no lock and no allocation. The ones replaced are kept for good in
/// [`GRAVE`] (a reader may still hold one; they change only when a copy is
/// closed or demoted).
static CLOSED: AtomicPtr<Runs> = AtomicPtr::new(std::ptr::null_mut());
static GRAVE: Mutex<Vec<Box<Runs>>> = Mutex::new(Vec::new());

/// `ranges` sorted and joined, published at `to`.
fn publish(to: &AtomicPtr<Runs>, mut ranges: Vec<(usize, usize)>) {
    ranges.sort_unstable();
    let mut joined: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (a, b) in ranges {
        match joined.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => joined.push((a, b)),
        }
    }
    let new = Box::into_raw(Box::new(Runs(joined)));
    let old = to.swap(new, AcqRel);
    if !old.is_null() {
        // SAFETY: made by `Box::into_raw` above, and no longer published.
        GRAVE.lock().unwrap_or_else(|e| e.into_inner()).push(unsafe { Box::from_raw(old) });
    }
}

/// Whether `[at, at + len)` meets what `from` publishes.
#[inline]
fn meets_runs(from: &AtomicPtr<Runs>, at: usize, len: usize) -> bool {
    let runs = from.load(Acquire);
    if runs.is_null() {
        return false;
    }
    // SAFETY: published by `publish` and never freed (`GRAVE`).
    let runs = unsafe { &(*runs).0 };
    let end = at.saturating_add(len.max(1));
    let i = runs.partition_point(|r| r.1 <= at);
    i < runs.len() && runs[i].0 < end
}

fn refilter(live: &[Live]) {
    publish(&CLOSED, live.iter().flat_map(|l| l.ranges().collect::<Vec<_>>()).collect());
    PROMOTIONS.fetch_add(1, Relaxed);
}

/// How often the closed blocks changed ([`refilter`]): what a list that
/// skips asking about a buffer view it asked about before
/// (`crate::listcost`) must see change, so that a copy card-only since gives
/// its bytes back first.
static PROMOTIONS: AtomicU64 = AtomicU64::new(0);

/// See [`PROMOTIONS`].
pub(crate) fn promotions() -> u64 {
    PROMOTIONS.load(Relaxed)
}

/// Whether `[at, at + len)` meets a closed block.
#[inline]
fn filtered(at: usize, len: usize) -> bool {
    meets_runs(&CLOSED, at, len)
}

/// Whether the page at `at` is closed by a card-only copy: what a question
/// about title memory that does not want its bytes is answered (it is
/// committed, and the card holds its bytes), instead of reading it and
/// demoting the copy (run portbuf2-s-1: two one-byte reads of
/// `texture::readable`, asking whether a texture's pages are there, demoted
/// the transient row, 72 copies).
#[inline]
pub(crate) fn closed(at: usize) -> bool {
    ACTIVE.load(Relaxed) != 0 && filtered(at, 1)
}

/// Whether any copy is card-only now.
pub(crate) fn any() -> bool {
    ACTIVE.load(Relaxed) != 0
}

/// The title is about to change the protection of its memory
/// `[at, at + len)` (its own `VirtualProtect`): a card-only copy there gives
/// its bytes back first, and is opened.
pub fn title_memory_protecting(at: usize, len: usize) {
    runtime(at, len, "the title changes the protection of its memory");
}

/// Whether any 64 KiB block of `[from, to)` (block numbers) is card-only:
/// the watch leaves such blocks' protection alone.
pub(crate) fn holds_blocks(from: usize, to: usize) -> bool {
    if ACTIVE.load(Acquire) == 0 {
        return false;
    }
    let (at, end) = (from.saturating_mul(BLOCK), to.saturating_mul(BLOCK));
    filtered(at, end - at)
}

/// Block numbers `[from, to)` without the card-only ones, in runs; `None` if
/// none of them is card-only.
pub(crate) fn outside_blocks(from: usize, to: usize) -> Option<Vec<(usize, usize)>> {
    if !holds_blocks(from, to) {
        return None;
    }
    let runs = CLOSED.load(Acquire);
    if runs.is_null() {
        return None;
    }
    // SAFETY: as in `meets_runs`.
    let inner: Vec<(usize, usize)> = unsafe { &(*runs).0 }.iter().map(|&(a, b)| (a / BLOCK, b.div_ceil(BLOCK))).collect();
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
    if len == 0 {
        return;
    }
    if ACTIVE.load(Relaxed) != 0 {
        touch_slow(at, len, Who::Asked("a write of the kernel's"), Some((at, at.saturating_add(len))));
    }
    // (What the kernel puts on the row's pages would never go up.)
    if ROW_ON.load(Acquire) && meets_runs(&ROW_RUNS, at, len) {
        end_row("a write of the kernel's on its pages");
    }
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
    if met.is_empty() {
        return;
    }
    let who = match who {
        Who::Asked(why) => {
            let stack = stack();
            if !stack.is_empty() {
                tracing::info!(at = format_args!("{at:#x}+{len:#x}"), why, stack = %stack, "VICTORY_CARD_ONLY: the layer's code that touches a card-only copy");
            }
            Who::Touched(why, at, len)
        }
        who => who,
    };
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
    #[cfg(any(test, feature = "diagnostics"))]
    asked_over(copy, at, len);
    if ACTIVE.load(Relaxed) == 0 || len == 0 || !filtered(at, len) {
        return;
    }
    // (Not what the copy itself holds card-only or pending: its refresh
    // leaves that alone, `Shadow::update`.)
    for (a, b) in cut(copy, at, at.saturating_add(len)) {
        touch_but(Some(copy), a, b - a, Who::Asked("another host copy of its memory was given to a list"), None);
    }
}

/// Diagnostics. The memory, at their own addresses, of the copies that are
/// card-only without closed pages: those pending ([`PENDING`]: not closed yet,
/// or kept from closing by a window in use for as long as it is in use) and
/// the row's ([`OPEN`]). What shaders write there is not landed, so another
/// host copy of the same addresses (a window, a copy of one view) that is
/// given to a list shows a draw what title memory held before, and nothing
/// stops it: no page is closed, so no tripwire. Published at every frame's
/// end ([`frame`]).
#[cfg(any(test, feature = "diagnostics"))]
static UNCLOSED: AtomicPtr<Runs> = AtomicPtr::new(std::ptr::null_mut());
/// Since the last line: such asks, and of whom over whom (the first few).
#[cfg(any(test, feature = "diagnostics"))]
static OVER: Mutex<(u64, std::collections::BTreeMap<String, (u64, u64)>)> = Mutex::new((0, std::collections::BTreeMap::new()));

/// A host copy is given to a list for `[at, at + len)`: counted if a copy
/// that is card-only without closed pages holds some of it at that address
/// and is not `copy` itself.
#[cfg(any(test, feature = "diagnostics"))]
fn asked_over(copy: &Shadow, at: usize, len: usize) {
    if len == 0 || !meets_runs(&UNCLOSED, at, len) {
        return;
    }
    // (Not what the copy itself holds card-only or pending.)
    let Some((a, b, held)) = cut(copy, at, at.saturating_add(len)).into_iter().find_map(|(a, b)| Some((a, b, first_in(&UNCLOSED, a, b)?))) else {
        return;
    };
    let (start, bytes) = copy.span();
    let asker = if copy.is_window() { "the window" } else { "the copy" };
    let what = format!("{asker} {start:#x}+{bytes:#x} ({}) over {}", state_of(copy), crate::shadow::copy_at(held));
    let mut over = OVER.lock().unwrap_or_else(|e| e.into_inner());
    over.0 += 1;
    if over.1.len() < 64 || over.1.contains_key(&what) {
        let e = over.1.entry(what).or_insert((0, 0));
        e.0 += 1;
        e.1 += (b - a) as u64;
    }
}

/// The first address of `[a, b)` that lies in what `from` publishes.
#[cfg(any(test, feature = "diagnostics"))]
fn first_in(from: &AtomicPtr<Runs>, a: usize, b: usize) -> Option<usize> {
    let runs = from.load(Acquire);
    if runs.is_null() {
        return None;
    }
    // SAFETY: published by `publish` and never freed (`GRAVE`).
    let runs = unsafe { &(*runs).0 };
    let i = runs.partition_point(|r| r.1 <= a);
    (i < runs.len() && runs[i].0 < b).then(|| runs[i].0.max(a))
}

/// The asks counted by [`asked_over`] since the last call, and whose.
#[cfg(any(test, feature = "diagnostics"))]
pub(crate) fn asked_over_taken() -> (u64, Vec<(String, u64, u64)>) {
    let mut over = OVER.lock().unwrap_or_else(|e| e.into_inner());
    let n = std::mem::take(&mut over.0);
    (n, std::mem::take(&mut over.1).into_iter().map(|(k, v)| (k, v.0, v.1)).collect())
}

/// Publishes [`UNCLOSED`]: the regions of the copies pending or in the row.
#[cfg(any(test, feature = "diagnostics"))]
pub(crate) fn unclosed_published() {
    static LAST: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());
    let mut now: Vec<(usize, usize)> =
        crate::shadow::carded_copies().iter().filter(|c| matches!(c.only().state.load(Acquire), PENDING | OPEN)).filter_map(|c| region(c)).collect();
    now.sort_unstable();
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if *last != now {
        publish(&UNCLOSED, now.clone());
        *last = now;
    }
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

/// Demotes the card-only copy `copy` (interior `[lo, hi)`), with every
/// card-only copy that shares a physical page with it ([`demote_now`]), once,
/// and waits until it is done: by the thread of this module, which fetches
/// the card's bytes and lands them; `keep` (title addresses) is the kernel's
/// to write.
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
        send(Demotion { job: job.clone(), who, asked: began });
    }
    while !state.done {
        let left = WAIT_MOST.saturating_sub(began.elapsed());
        if left.is_zero() {
            // The demoting thread is held up (by something this thread holds,
            // it may be): the pages are opened with what title memory holds.
            state.abandoned = true;
            drop(state);
            open_pages(job, lo, hi);
            done(job, copy);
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

/// A card-only copy of a demotion's group.
struct Member {
    job: Arc<Job>,
    copy: Arc<Shadow>,
    lo: usize,
    hi: usize,
}

/// The card-only copy of `job` and every card-only copy that shares a
/// physical page with one of the group (its interior or another view of
/// it): the transient resources of a frame lie on the same pool pages.
/// Empty if the copy is no longer card-only.
fn group_of(job: &Arc<Job>) -> Vec<Member> {
    let live = LIVE.read().unwrap_or_else(|e| e.into_inner());
    let Some(first) = live.iter().position(|l| Arc::ptr_eq(&l.job, job)) else {
        return Vec::new();
    };
    let mut group = vec![first];
    loop {
        let more: Vec<usize> = (0..live.len())
            .filter(|i| !group.contains(i))
            .filter(|&i| group.iter().any(|&g| live[g].ranges().any(|(a, b)| live[i].meets(a, b))))
            .collect();
        if more.is_empty() {
            break;
        }
        group.extend(more);
    }
    group.into_iter().map(|i| Member { job: live[i].job.clone(), copy: live[i].copy.clone(), lo: live[i].lo, hi: live[i].hi }).collect()
}

fn demote_now(d: Demotion) {
    let group = group_of(&d.job);
    if group.is_empty() {
        return;
    }
    let fetching = std::time::Instant::now();
    let bytes: Vec<Option<Vec<u8>>> = group.iter().map(|m| card_bytes(&m.copy, m.lo - m.copy.span().0 as usize, m.hi - m.lo)).collect();
    let fetched = fetching.elapsed();
    // Every member's state while its pages are written: a thread that gave up
    // waiting (and opened its pages) is not written over.
    let mut states: Vec<std::sync::MutexGuard<'_, JobState>> =
        group.iter().map(|m| m.job.state.lock().unwrap_or_else(|e| e.into_inner())).collect();
    let alive: Vec<bool> = states.iter().map(|s| !s.done && !s.abandoned).collect();
    if !alive[0] {
        return;
    }
    let mut keep: Vec<(usize, usize)> = Vec::new();
    for (m, state) in group.iter().zip(states.iter_mut()) {
        state.asked = true;
        let _ = m.copy.only().state.compare_exchange(ON, DEMOTING, AcqRel, Acquire);
        keep.append(&mut state.keep);
    }
    let landing = std::time::Instant::now();
    let landed = land_group(&group, &alive, &bytes, &keep);
    for ((m, state), &alive) in group.iter().zip(states.iter_mut()).zip(&alive) {
        if alive {
            done(&m.job, &m.copy);
            state.done = true;
            m.job.moved.notify_all();
        }
    }
    drop(states);
    let waited = d.asked.elapsed();
    let places: Vec<String> = group.iter().map(|m| m.job.place.map_or_else(|| "observed".to_owned(), |p| p.to_string())).collect();
    if let Who::Fault { .. } = d.who {
        HITS.lock().unwrap_or_else(|e| e.into_inner()).push(format!("{} ({})", said(d.who), places[0]));
        per_place(group[0].job.place, |p| p[2] += 1);
    }
    let copies: Vec<String> = group.iter().map(|m| format!("{:#x}+{:#x}", m.copy.span().0, m.copy.span().1)).collect();
    tracing::warn!(
        copies = %copies.join(" "),
        places = %places.join(" "),
        who = %said(d.who),
        fetched = bytes.iter().all(Option::is_some),
        landed_mb = format_args!("{:.2}", landed as f64 / 1e6),
        fetch_ms = format_args!("{:.2}", fetched.as_secs_f64() * 1e3),
        land_ms = format_args!("{:.2}", landing.elapsed().as_secs_f64() * 1e3),
        waited_ms = format_args!("{:.2}", waited.as_secs_f64() * 1e3),
        "VICTORY_CARD_ONLY: tripwire: a card-only copy was touched; it and the card-only copies that share pages with it got their card's bytes \
         back into title memory and are ordinary copies for the rest of the run (fetched: whether every card could be read; where one could not,\
         the title sees what its memory held)"
    );
}

/// Puts the group's card bytes into title memory and the copies' CPU sides.
/// A physical page that several members show gets the bytes of the one whose
/// shader writes were declared last (`Only::last`): on the console the page
/// holds what was written last, and the others' content there was dead (the
/// frame's transients reuse pages pass by pass); every member's CPU side
/// takes those same bytes, so that nothing goes up afterwards as if the title
/// had written it. Each page is written through its winner's own address,
/// opened just before; every other view of every member is opened after all
/// bytes are in, so that a thread touching a page not yet written faults and
/// waits. `keep` (title addresses, any view) is the kernel's to write. The
/// bytes put into title memory.
fn land_group(group: &[Member], alive: &[bool], bytes: &[Option<Vec<u8>>], keep: &[(usize, usize)]) -> usize {
    let members: Vec<usize> = (0..group.len()).filter(|&i| alive[i]).collect();
    let mut landed = 0;
    for &i in &members {
        let m = &group[i];
        let start = m.copy.span().0 as usize;
        let mut kept = in_interior(&m.job, m.lo, m.hi, keep.to_vec());
        kept.sort_unstable();
        let mut at = m.lo;
        while at < m.hi {
            let end = (at + BLOCK).min(m.hi);
            // Every address that shows this page, and the members whose
            // interior holds one of them.
            let views: Vec<usize> = std::iter::once(at).chain(m.job.aliases.iter().filter(|a| a.0 == at).map(|a| a.1)).collect();
            let owners: Vec<(usize, usize)> = members
                .iter()
                .filter_map(|&j| views.iter().find(|&&v| group[j].lo <= v && v < group[j].hi).map(|&v| (j, v)))
                .collect();
            let winner = owners.iter().max_by_key(|&&(j, _)| (group[j].copy.only().last.load(Relaxed), std::cmp::Reverse(j))).map_or(i, |w| w.0);
            if winner == i {
                protect(at, end - at, PAGE_READWRITE_);
                if let Some(bytes) = &bytes[i] {
                    for (a, b) in outside_of(&kept, at, end) {
                        let from = &bytes[a - m.lo..b - m.lo];
                        // SAFETY: title memory just opened; a page that went
                        // meanwhile fails the copy.
                        if unsafe { crate::safecopy::copy(a as *mut u8, from.as_ptr(), b - a) } {
                            landed += b - a;
                        }
                        for &(j, v) in &owners {
                            let n = &group[j];
                            n.copy.put_side(v + (a - at) - n.copy.span().0 as usize, from);
                        }
                    }
                }
            }
            let _ = start;
            at = end;
        }
    }
    for &i in &members {
        open_pages(&group[i].job, group[i].lo, group[i].hi);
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
fn done(job: &Arc<Job>, copy: &Arc<Shadow>) {
    copy.only().state.store(DEMOTED, Release);
    let mut live = LIVE.write().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = live.iter().position(|l| Arc::ptr_eq(&l.job, job)) {
        let gone = live.remove(i);
        ACTIVE.fetch_sub(1, AcqRel);
        let bytes = (gone.hi - gone.lo) as u64;
        LIVE_BYTES[usize::from(job.place.is_some())].fetch_sub(bytes, Relaxed);
        DEMOTED_NOW.fetch_add(1, Relaxed);
        per_place(job.place, |p| {
            p[0] = p[0].saturating_sub(1);
            p[1] = p[1].saturating_sub(bytes);
            p[3] += 1;
        });
    }
    refilter(&live);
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
        Who::Touched(why, at, len) => format!("{why} at {at:#x}+{len:#x} ({})", crate::shadow::copy_at(at)),
    }
}

/// The layer's functions on this thread's stack, innermost first, the first
/// few (diagnostics builds; empty otherwise): who touched a card-only copy.
fn stack() -> String {
    #[cfg(feature = "diagnostics")]
    {
        let trace = std::backtrace::Backtrace::force_capture().to_string();
        let names: Vec<&str> = trace
            .lines()
            .map(str::trim)
            .filter_map(|l| l.split_once(": ").map(|(_, f)| f))
            .filter(|f| f.starts_with("victory_gpu::") && !f.starts_with("victory_gpu::cardonly") && !f.starts_with("victory_gpu::safecopy"))
            .take(6)
            .collect();
        names.join(" < ")
    }
    #[cfg(not(feature = "diagnostics"))]
    String::new()
}

// ---------------------------------------------------------------------------
// Becoming card-only.

/// Card-only copies' interiors' bytes: closed by observation (`auto`, the
/// list), and by the buffer port's place of creation.
static LIVE_BYTES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Card-only copies now: by observation, by place.
static LIVE_COUNT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Since the last line: copies made card-only, copies demoted.
static PROMOTED_NOW: AtomicU64 = AtomicU64::new(0);
static DEMOTED_NOW: AtomicU64 = AtomicU64::new(0);
/// Since the last line: the tripwire's hits by instruction (and place).
static HITS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Per place of creation (the buffer port's; `observed` for the others):
/// copies card-only now, their bytes, tripwire hits and demotions since the
/// start.
static PLACES: Mutex<std::collections::BTreeMap<String, [u64; 4]>> = Mutex::new(std::collections::BTreeMap::new());

fn per_place(place: Option<crate::port_buffers::Place>, f: impl FnOnce(&mut [u64; 4])) {
    let key = place.map_or_else(|| "observed".to_owned(), |p| p.to_string());
    f(PLACES.lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_default());
}

/// Makes `copy` card-only: its interior and every other view of its pages
/// are protected, and stay so until something touches them. `place`: the
/// buffer port's place of creation, if that is why. Not if it was ever
/// card-only, or turned down for good (pages that are not all committed
/// read-write: memory the title protects itself, or holds in place). A block
/// another card-only copy closed already (the same pool page) stays as it
/// is: the two are demoted together.
pub(crate) fn promote(copy: &Arc<Shadow>, place: Option<crate::port_buffers::Place>) -> Result<(), &'static str> {
    let (lo, hi) = region(copy).ok_or("no whole 64 KiB block")?;
    // Every other view of its pages is closed with it (the title shows the
    // same physical pages at several addresses, `re_notes/pools.md`).
    let aliases = crate::inplace::aliases_of(lo, hi)?;
    let only = copy.only();
    if only.state.compare_exchange(ORDINARY, ON, AcqRel, Acquire).is_err() && only.state.compare_exchange(PENDING, ON, AcqRel, Acquire).is_err() {
        return Err("card-only or demoted before");
    }
    crate::watch::install();
    let mut blocks: Vec<usize> =
        (lo..hi).step_by(BLOCK).chain(aliases.iter().map(|a| a.1)).filter(|&b| !holds_blocks(b / BLOCK, b / BLOCK + 1)).collect();
    blocks.sort_unstable();
    blocks.dedup();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for b in blocks {
        match runs.last_mut() {
            Some(last) if last.1 == b => last.1 = b + BLOCK,
            _ => runs.push((b, b + BLOCK)),
        }
    }
    let job = Arc::new(Job { aliases, place, ..Job::default() });
    {
        let mut live = LIVE.write().unwrap_or_else(|e| e.into_inner());
        let at = live.partition_point(|l| l.lo < lo);
        live.insert(at, Live { lo, hi, copy: copy.clone(), job: job.clone() });
        ACTIVE.fetch_add(1, AcqRel);
        LIVE_BYTES[usize::from(place.is_some())].fetch_add((hi - lo) as u64, Relaxed);
        refilter(&live);
    }
    {
        let mut ever = EVER.write().unwrap_or_else(|e| e.into_inner());
        ever.push((lo, hi));
        ever.extend(job.aliases.iter().map(|&(_, other)| (other, other + BLOCK)));
        EVER_ANY.store(true, Release);
    }
    let mut why = String::new();
    let closed = runs.iter().position(|&(a, b)| match crate::watch::card_only_protect(a, b) {
        Ok(()) => false,
        Err(e) => {
            why = e;
            true
        }
    });
    if let Some(failed) = closed {
        let (start, len) = copy.span();
        tracing::info!(copy = format_args!("{start:#x}+{len:#x}"), page = %why, "VICTORY_CARD_ONLY: a page of the copy or of another view of it could not be closed");
        for &(a, b) in &runs[..failed] {
            protect(a, b - a, PAGE_READWRITE_);
        }
        // Nothing was protected: as it was, and not asked again.
        job.state.lock().unwrap_or_else(|e| e.into_inner()).done = true;
        {
            let mut live = LIVE.write().unwrap_or_else(|e| e.into_inner());
            if let Some(i) = live.iter().position(|l| Arc::ptr_eq(&l.job, &job)) {
                live.remove(i);
                ACTIVE.fetch_sub(1, AcqRel);
                LIVE_BYTES[usize::from(place.is_some())].fetch_sub((hi - lo) as u64, Relaxed);
            }
            refilter(&live);
        }
        only.state.store(DEMOTED, Release);
        return Err("its pages are not all committed read-write");
    }
    PROMOTED_NOW.fetch_add(1, Relaxed);
    crate::portline::add(crate::portline::Fig::CardOnlyClosed, 1);
    crate::portline::add(crate::portline::Fig::CardOnlyBytes, (hi - lo) as u64);
    LIVE_COUNT[usize::from(place.is_some())].fetch_add(1, Relaxed);
    per_place(place, |p| {
        p[0] += 1;
        p[1] += (hi - lo) as u64;
    });
    Ok(())
}

/// For tests and the end of a copy: makes `copy` an ordinary copy with its
/// card bytes (if card-only), as a touch would. A copy the buffer port named
/// that was not closed yet just stops being card-only.
pub(crate) fn demote_copy(copy: &Shadow, why: &'static str) {
    if copy.only().state.compare_exchange(PENDING, DEMOTED, AcqRel, Acquire).is_ok() || !copy.only().now() {
        return;
    }
    if copy.only().state.load(Acquire) == OPEN {
        row_remove(copy, why);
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

/// What a frame's end decides for `copy` by observation (its flags taken):
/// whether it is to become card-only now.
/// `VICTORY_LAND_AT_LOCK=1` (with `VICTORY_CARD_ONLY=auto`; off by
/// default): what shaders write is landed only for the title's read-back
/// buffers, read at its lock. A copy in the card's memory becomes card-only
/// after one frame of shader writes and no bytes of the CPU's sent up (not
/// 30), unless it holds a buffer the title locks (`port_classes::locked_over`:
/// its read-back buffers go through its lock, `+0x524dab0` > `+0x5121690`,
/// and read the records stamped two frames before, so the relay's landing
/// ahead of the lock costs the title no wait). The tripwire stays the net: a
/// touch of anything else brings the card's bytes back first
/// (`re_notes/ownres.md` 11.3 K4).
pub(crate) fn land_at_lock() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_LAND_AT_LOCK").is_ok_and(|v| v.trim() == "1"))
}

/// Since the last line: copies kept off card-only by [`land_at_lock`] for a
/// buffer the title locks.
pub(crate) static KEPT_FOR_LOCK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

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
            if land_at_lock() {
                let (start, len) = copy.span();
                if crate::port_classes::locked_over(start, len) {
                    only.streak.store(0, Relaxed);
                    KEPT_FOR_LOCK.fetch_add(1, Relaxed);
                    return false;
                }
                return true;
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

/// Frames a copy of the buffer port's is looked at before it is closed
/// (`VICTORY_PORT_BUFFERS_LOOK`, 8).
fn look_frames() -> u32 {
    static FRAMES: OnceLock<u32> = OnceLock::new();
    *FRAMES.get_or_init(|| std::env::var("VICTORY_PORT_BUFFERS_LOOK").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(8u32).max(1))
}

/// What a look at a pending copy of the port's found ([`look`]).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Look {
    /// The first look: nothing to compare with.
    First,
    /// The same bytes as at the last look.
    Same,
    /// Changed, and a write of ours lay on each changed page (at any of its
    /// views): which, and of what copy.
    Ours(String),
    /// Changed with nothing of ours writing there: the title's processor,
    /// the kernel, or a view nobody told of.
    Unknown(String),
}

/// While copies of the port's are looked at: the layer's own writes into
/// title memory since the last look (address, bytes, which path), at most
/// [`JOURNAL_MOST`]; more are counted and make every change "ours".
static JOURNAL: Mutex<Vec<(usize, usize, &'static str)>> = Mutex::new(Vec::new());
static JOURNAL_ON: AtomicBool = AtomicBool::new(false);
static JOURNAL_LOST: AtomicBool = AtomicBool::new(false);
const JOURNAL_MOST: usize = 1 << 16;

/// The layer writes title memory `[at, at + len)` (a landing, a copy into
/// title memory, a texture read back): noted while copies of the port's are
/// looked at, so that what changes their pages is told apart from a writer we
/// do not see. One atomic load otherwise.
#[inline]
pub(crate) fn ours(at: usize, len: usize, path: &'static str) {
    if len == 0 || !(JOURNAL_ON.load(Relaxed) || ROW_ON.load(Relaxed) && meets_runs(&ROW_RUNS, at, len)) {
        return;
    }
    let mut journal = JOURNAL.lock().unwrap_or_else(|e| e.into_inner());
    if journal.len() < JOURNAL_MOST {
        journal.push((at, len, path));
    } else {
        JOURNAL_LOST.store(true, Relaxed);
    }
}

/// A copy of the buffer port's, pending (its own refresh, sends and landings
/// are cut): a digest of each 64 KiB block of its region now (blocks another
/// card-only copy closed are left out), compared with the last look. A
/// changed block on whose page (at any view) the layer wrote since
/// ([`ours`], `journal`) is ours; one with no such write is a writer we do
/// not see.
pub(crate) fn look(copy: &Shadow, journal: &[(usize, usize, &'static str)], lost: bool) -> Look {
    let Some((lo, hi)) = region(copy) else {
        return Look::First;
    };
    let mut block = vec![0u8; BLOCK];
    let mut now: Vec<u128> = Vec::with_capacity((hi - lo) / BLOCK);
    for at in (lo..hi).step_by(BLOCK) {
        if holds_blocks(at / BLOCK, at / BLOCK + 1) {
            now.push(0);
            continue;
        }
        if !crate::host::read_into(at as *const u8, &mut block) {
            block.fill(0);
        }
        now.push(crate::texture::digest(&block).0 | 1);
    }
    let only = copy.only();
    let was = std::mem::replace(&mut *only.seen.lock().unwrap_or_else(|e| e.into_inner()), now.clone());
    if was.len() != now.len() {
        only.looks.store(0, Relaxed);
        return Look::First;
    }
    let changed: Vec<usize> = (0..now.len()).filter(|&i| was[i] != now[i] && was[i] != 0 && now[i] != 0).map(|i| lo + i * BLOCK).collect();
    if changed.is_empty() {
        only.looks.fetch_add(1, Relaxed);
        return Look::Same;
    }
    only.looks.store(0, Relaxed);
    let aliases = crate::inplace::aliases_of(lo, hi).unwrap_or_default();
    let mut said = None;
    for &at in &changed {
        let views: Vec<usize> = std::iter::once(at).chain(aliases.iter().filter(|a| a.0 == at).map(|a| a.1)).collect();
        let by = journal.iter().find(|&&(x, n, _)| views.iter().any(|&v| x < v + BLOCK && v < x + n));
        match by {
            Some(&(x, _, path)) => {
                if said.is_none() {
                    said = Some(format!("{path} at {x:#x} ({}) over its page {at:#x}", crate::shadow::copy_at(x)));
                }
            }
            None if lost => {}
            None => {
                return Look::Unknown(format!("{} of its pages changed, the first at {at:#x} ({} other views), with no write of ours there", changed.len(), views.len() - 1));
            }
        }
    }
    Look::Ours(format!("{} of its pages changed by writes of ours, the first: {}", changed.len(), said.unwrap_or_else(|| "(the journal was full)".into())))
}

/// Looks of a copy of the port's that find a write of ours on its pages
/// before it is no candidate (what lands there is an ordinary copy that stays
/// one).
const OURS_MOST: u32 = 4;

/// Frames a copy waits before it is looked at again after a window in use
/// kept it ordinary.
const RETRY_FRAMES: u64 = 120;

/// A pending copy of the buffer port's that is not to be card-only: what
/// shaders wrote (the card's bytes where they differ from the CPU's side)
/// goes into title memory, and what was written there meanwhile by others
/// stays and goes up with the next refresh (the CPU's side keeps the card's
/// bytes there, as after a landing). Then an ordinary copy for good.
pub(crate) fn give_back(copy: &Arc<Shadow>, why: &str) {
    let (start, _) = copy.span();
    let start = start as usize;
    if let Some((lo, hi)) = region(copy)
        && let Some(card) = card_bytes(copy, lo - start, hi - lo)
    {
        let mut title = vec![0u8; BLOCK];
        for at in (lo..hi).step_by(BLOCK) {
            if holds_blocks(at / BLOCK, at / BLOCK + 1) || !crate::host::read_into(at as *const u8, &mut title) {
                continue;
            }
            // (A region of whole pages reaches past the copy's end: only the
            // copy's bytes.)
            let side = copy.side(at - start, BLOCK);
            let n = side.len();
            let gpu = &card[at - lo..at - lo + n];
            let merged: Vec<u8> = title[..n].iter().zip(&side).zip(gpu).map(|((&t, &s), &g)| if g != s { g } else { t }).collect();
            // SAFETY: open title memory of the copy's; a page that went
            // meanwhile fails the write.
            unsafe { crate::safecopy::put_changed(at as *mut u8, &title[..n], &merged) };
            copy.put_side(at - start, gpu);
        }
    }
    copy.only().state.store(DEMOTED, Release);
    let (s, l) = copy.span();
    tracing::info!(copy = format_args!("{s:#x}+{l:#x}"), why, "VICTORY_CARD_ONLY: a copy the buffer port named stays ordinary");
}

/// Whether the buffer port names `copy`'s buffer shaders-only: such a copy
/// is card-only from the frame's end after its first shader write, without
/// frames of watching, and may share pages with others of its kind.
pub(crate) fn by_place(copy: &Shadow) -> Option<crate::port_buffers::Place> {
    port_place(copy).filter(|&place| port_now(place))
}

/// The place the buffer port names `copy`'s buffer shaders-only by, acted on
/// now or not ([`port_now`]).
fn port_place(copy: &Shadow) -> Option<crate::port_buffers::Place> {
    if !crate::port_buffers::acting() {
        return None;
    }
    let (start, len) = copy.span();
    if !crate::port_buffers::shaders_only(start, len) {
        return None;
    }
    Some(crate::port_buffers::place_at(start, len).unwrap_or(crate::port_buffers::Place::At(0)))
}

/// Whether the buffer port's row for `place` is acted on now: always, unless
/// `VICTORY_AB` names it (diagnostics builds), then in the phases that have
/// it on. Three names: `VICTORY_PORT_BUFFERS` (every row),
/// `VICTORY_PORT_BUFFERS_ROW` (the transient placer's buffers: the row) and
/// `VICTORY_PORT_BUFFERS_SURE` (the others: closed with the tripwire, or
/// pending). `VICTORY_PORT_BUFFERS` itself still says which rows there are
/// (`1`, `all`). When a phase turns one off, [`port_off`] gives every copy of
/// its back; in the phases without it the buffers it names are ordinary
/// copies, not looked at by `auto` either ([`frame`]), so that a phase with it
/// finds them as a run's beginning does.
#[inline]
pub(crate) fn port_now(place: crate::port_buffers::Place) -> bool {
    #[cfg(feature = "diagnostics")]
    {
        static BITS: OnceLock<[Option<u32>; 3]> = OnceLock::new();
        let [all, row, sure] =
            *BITS.get_or_init(|| ["VICTORY_PORT_BUFFERS", "VICTORY_PORT_BUFFERS_ROW", "VICTORY_PORT_BUFFERS_SURE"].map(crate::ab::bit));
        let on = |bit: Option<u32>| bit.is_none_or(crate::ab::on);
        return on(all) && on(if transient(place) { row } else { sure });
    }
    #[cfg(not(feature = "diagnostics"))]
    {
        let _ = place;
        true
    }
}

/// Whether `place` is the transient placer's (its buffers go to the row).
#[cfg_attr(not(any(test, feature = "diagnostics")), allow(dead_code))]
fn transient(place: crate::port_buffers::Place) -> bool {
    place == crate::port_buffers::Place::At(TRANSIENT_PLACER)
}

/// A phase of `VICTORY_AB` turns the buffer port off (called at the title's
/// present, before the switch changes): the row's copies leave it as its end
/// would have them leave (what shaders wrote given back, [`give_back`], the
/// copies whose shader writes were declared last last: on a shared page
/// theirs is what stays; not counted as an end of the row, which says that
/// something else wrote its pages), the copies the port closed are demoted as
/// a touch demotes them, those pending give back what shaders wrote. Each of
/// them then is an ordinary copy that may be the port's again when a phase
/// turns it on: not "for good", which those paths mean for a copy something
/// else touched.
#[cfg(feature = "diagnostics")]
pub(crate) fn port_off(switch: &str) {
    match switch {
        "VICTORY_PORT_BUFFERS" => port_off_of(|_| true),
        "VICTORY_PORT_BUFFERS_ROW" => port_off_of(|c| c.only().whole.load(Relaxed) || port_place(c).is_some_and(transient)),
        "VICTORY_PORT_BUFFERS_SURE" => port_off_of(|c| !c.only().whole.load(Relaxed) && !port_place(c).is_some_and(transient)),
        _ => {}
    }
}

/// [`port_off`], of the copies `mine` picks (a test's own).
#[cfg(any(test, feature = "diagnostics"))]
pub(crate) fn port_off_of(mine: impl Fn(&Shadow) -> bool) {
    const WHY: &str = "VICTORY_AB turns the buffer port off for a phase";
    let mut copies: Vec<Arc<Shadow>> = ROW.lock().unwrap_or_else(|e| e.into_inner()).copies.iter().filter(|c| mine(c)).cloned().collect();
    copies.sort_by_key(|c| c.only().last.load(Relaxed));
    for copy in &copies {
        row_remove(copy, WHY);
    }
    {
        // (Nothing left in it: the blocks looked at in turn go too, as at its
        // end; the copies come back with theirs.)
        let mut row = ROW.lock().unwrap_or_else(|e| e.into_inner());
        if row.copies.is_empty() && !row.blocks.is_empty() {
            row.blocks.clear();
            row.views.clear();
            row.next = 0;
            ROW_COUNT[1].store(0, Relaxed);
            row_publish(&row);
        }
    }
    let closed: Vec<Arc<Shadow>> = LIVE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|l| l.job.place.is_some() && mine(&l.copy))
        .map(|l| l.copy.clone())
        .collect();
    for copy in &closed {
        demote_copy(copy, WHY);
    }
    copies.extend(closed);
    for copy in crate::shadow::carded_copies() {
        if copy.only().state.load(Acquire) == PENDING && mine(&copy) {
            give_back(&copy, WHY);
            copies.push(copy);
        }
    }
    let n = copies.len();
    for copy in &copies {
        again(copy);
    }
    tracing::info!(copies = n, "VICTORY_CARD_ONLY: {WHY}: its copies are ordinary copies until a phase turns it on again");
}

/// `copy`, made ordinary by [`port_off`], may become card-only again.
#[cfg(any(test, feature = "diagnostics"))]
fn again(copy: &Shadow) {
    let only = copy.only();
    if only.state.compare_exchange(DEMOTED, ORDINARY, AcqRel, Acquire).is_ok() {
        only.looks.store(0, Relaxed);
        only.ours.store(0, Relaxed);
        only.streak.store(0, Relaxed);
        only.retry_at.store(0, Relaxed);
        only.declared.store(false, Relaxed);
        only.sent.store(false, Relaxed);
        only.seen.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Whether `other`, a host copy over memory a copy of the buffer port's
/// shares, may stay beside it card-only: it is one of those itself (closed,
/// or to be), so it neither reads nor lands those pages.
pub(crate) fn may_share(other: &Shadow) -> bool {
    // (One refused or demoted is an ordinary copy again: it refreshes and
    // lands those pages.)
    may_share_as(other.only().now(), by_place(other).is_some(), other.only().state.load(Acquire))
}

/// [`may_share`] of a copy card-only or pending (`now`), the port's (`port`),
/// in `state`.
pub(crate) fn may_share_as(now: bool, port: bool, state: u8) -> bool {
    now || (port && state == ORDINARY)
}

/// A frame ended (the title's present): the copies that are to become
/// card-only do, those that may.
pub(crate) fn frame() {
    if !on() {
        return;
    }
    frame_decides();
    #[cfg(feature = "diagnostics")]
    unclosed_published();
}

fn frame_decides() {
    let mode = mode();
    let after = after();
    let mut want: Vec<(Arc<Shadow>, Option<crate::port_buffers::Place>)> = Vec::new();
    let mut back: Vec<(Arc<Shadow>, String)> = Vec::new();
    let frame = crate::frame::current();
    let journal = std::mem::take(&mut *JOURNAL.lock().unwrap_or_else(|e| e.into_inner()));
    let lost = JOURNAL_LOST.swap(false, Relaxed);
    let mut looking = false;
    for copy in crate::shadow::carded_copies() {
        // A phase without the port's row for this buffer (`VICTORY_AB`): it is
        // an ordinary copy, and not `auto`'s either. (One named pending just
        // as the phase began gives back what it holds.)
        #[cfg(feature = "diagnostics")]
        if port_place(&copy).is_some_and(|place| !port_now(place)) {
            let only = copy.only();
            only.declared.swap(false, Relaxed);
            only.sent.swap(false, Relaxed);
            if only.state.load(Acquire) == PENDING {
                give_back(&copy, "VICTORY_AB turned the buffer port off for a phase");
                again(&copy);
            }
            continue;
        }
        if let Some(place) = by_place(&copy) {
            let only = copy.only();
            only.declared.swap(false, Relaxed);
            only.sent.swap(false, Relaxed);
            // (A buffer named after its copy was made, by its name: pending
            // from now on.)
            pend(&copy, place);
            if only.state.load(Acquire) != PENDING || !copy.written() || frame < only.retry_at.load(Relaxed) {
                continue;
            }
            looking = true;
            let transient = place == crate::port_buffers::Place::At(TRANSIENT_PLACER);
            match look(&copy, &journal, lost) {
                Look::Unknown(why) => back.push((copy, format!("its title memory changed with nothing of ours writing it: {why}"))),
                // A transient: the bytes a landing of ours put on its pages
                // are dead for it (the next pass that has the page writes
                // them anew), and its pages stay open: no reason to wait.
                Look::Ours(_) | Look::Same if transient => {
                    if only.looks.fetch_add(1, Relaxed) + 1 >= look_frames() {
                        row_add(&copy, &journal);
                    }
                }
                Look::Ours(why) => {
                    let n = only.ours.fetch_add(1, Relaxed) + 1;
                    if n == 1 {
                        let (s, l) = copy.span();
                        tracing::info!(copy = format_args!("{s:#x}+{l:#x}"), why, "VICTORY_CARD_ONLY: a copy the buffer port named is looked at again: a write of ours changed its pages");
                    }
                    if n >= OURS_MOST {
                        back.push((copy, format!("an ordinary copy of ours keeps writing its pages: {why}")));
                    }
                }
                Look::Same if only.looks.load(Relaxed) >= look_frames() => want.push((copy, Some(place))),
                _ => {}
            }
            continue;
        }
        if copy.only().state.load(Acquire) == PENDING {
            back.push((copy, "the buffer port no longer names it shaders-only (the title mapped it)".into()));
            continue;
        }
        if wanted(&copy, mode, after) {
            want.push((copy, None));
        }
    }
    JOURNAL_ON.store(looking, Relaxed);
    row_frame(&journal, lost);
    for (copy, why) in back {
        give_back(&copy, &why);
    }
    // What does not fit now waits, without the submission lock: entering it,
    // and settling everything in the air, every frame for a copy kept out by
    // a window in use cost the submitting thread 4-12 ms a frame (run
    // portbuf-s-1).
    let mut back: Vec<Arc<Shadow>> = Vec::new();
    want.retain(|(copy, place)| match copy.card_only_fits_as(place.is_some()) {
        Ok(()) => true,
        Err(why) => {
            refused(copy, *place, why, frame, &mut back);
            false
        }
    });
    for copy in back.drain(..) {
        give_back(&copy, "refused (above)");
    }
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
        for (copy, place) in &want {
            let (start, len) = copy.span();
            let fits = copy.card_only_fits_as(place.is_some());
            let made = fits.and_then(|()| promote(copy, *place));
            let by = place.map_or_else(|| "observation".to_owned(), |p| format!("its place of creation, {p}"));
            match made {
                Ok(()) => tracing::info!(
                    copy = format_args!("{start:#x}+{len:#x}"),
                    by = %by,
                    "VICTORY_CARD_ONLY: a copy is card-only (its title memory, at every view, is closed until something touches it)"
                ),
                Err(why) => refused(copy, *place, why, frame, &mut back),
            }
        }
    });
    for copy in back {
        give_back(&copy, "refused (above)");
    }
}

/// A copy that does not fit or could not be closed: a window in use keeps it
/// waiting [`RETRY_FRAMES`] (looked at afresh then); anything else for good
/// (a pending copy of the port's gives its bytes back, `back`).
fn refused(copy: &Arc<Shadow>, place: Option<crate::port_buffers::Place>, why: &'static str, frame: u64, back: &mut Vec<Arc<Shadow>>) {
    let (start, len) = copy.span();
    let by = place.map_or_else(|| "observation".to_owned(), |p| format!("its place of creation, {p}"));
    let only = copy.only();
    if why.starts_with("a window in use") {
        only.streak.store(0, Relaxed);
        only.looks.store(0, Relaxed);
        only.seen.lock().unwrap_or_else(|e| e.into_inner()).clear();
        only.retry_at.store(frame + RETRY_FRAMES, Relaxed);
        if !only.said.swap(true, Relaxed) {
            tracing::info!(copy = format_args!("{start:#x}+{len:#x}"), why, by = %by, "VICTORY_CARD_ONLY: a copy stays ordinary for now");
        }
        return;
    }
    if only.state.load(Acquire) == PENDING {
        back.push(copy.clone());
    } else {
        only.state.store(DEMOTED, Release);
    }
    let (from, to) = (start as usize, (start + len) as usize);
    let others = crate::inplace::other_views(from, to, 4096);
    let said: Vec<String> = others.iter().take(16).map(|at| format!("{at:#x}")).collect();
    tracing::info!(
        copy = format_args!("{start:#x}+{len:#x}"),
        why,
        by = %by,
        other_views = others.len(),
        at = %said.join(" "),
        "VICTORY_CARD_ONLY: a copy stays ordinary (other_views: 64 KiB pages of other addresses showing its pages, the first 16 named)"
    );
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
    let places: Vec<String> = PLACES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|(place, p)| format!("{place}: {} closed ({:.1} MB), {} hits, {} demoted", p[0], p[1] as f64 / 1e6, p[2], p[3]))
        .collect();
    let (promoted, demoted) = (PROMOTED_NOW.swap(0, Relaxed), DEMOTED_NOW.swap(0, Relaxed));
    let live = |i: usize| (LIVE_COUNT[i].load(Relaxed), LIVE_BYTES[i].load(Relaxed) as f64 / 1e6);
    let (observed, placed) = (live(0), live(1));
    let (row_looked, row_ended) = {
        let row = ROW.lock().unwrap_or_else(|e| e.into_inner());
        (row.looked, row.ended)
    };
    let (over, whose) = asked_over_taken();
    if over != 0 {
        let said: Vec<String> = whose.iter().take(12).map(|(what, n, bytes)| format!("{what}: {n} times, {:.2} MB", *bytes as f64 / 1e6)).collect();
        tracing::warn!(
            "VICTORY_CARD_ONLY: {:.1} times a frame ({over} since the last line) a host copy was given to a list over memory that a pending copy or a copy of the transient row holds on the card alone (what shaders wrote there is not in title memory, and no page is closed to say so: the draw reads what title memory held before): {}",
            per(over),
            said.join("; ")
        );
    }
    tracing::info!(
        "VICTORY_CARD_ONLY per frame: {} copies card-only ({:.1} MB of title memory closed): {} by observation ({:.1} MB), {} by place of creation \
         ({:.1} MB); {:.2} promoted and {:.2} demoted per frame ({promoted} and {demoted} since the last line); {:.2} MB of declared shader writes \
         left on the card, {:.2} MB of the CPU's side not sent up over them; the transient row: {} copies ({:.1} MB) card-only with open pages, {} blocks          looked at in turn since the start, ended {} times; tripwire hits: {}; per place since the start: {}",
        ACTIVE.load(Relaxed),
        observed.1 + placed.1,
        observed.0,
        observed.1,
        placed.0,
        placed.1,
        per(promoted),
        per(demoted),
        mb(0),
        mb(1),
        ROW_COUNT[0].load(Relaxed),
        ROW_COUNT[1].load(Relaxed) as f64 / 1e6,
        row_looked,
        row_ended,
        if hits.is_empty() { "none".to_owned() } else { hits.join("; ") },
        if places.is_empty() { "none".to_owned() } else { places.join("; ") }
    );
}

// ---------------------------------------------------------------------------
// The transient row: card-only with open pages.
//
// The frame's transient resources share pool pages with one another, so a
// tripwire over them demotes dozens of copies at one touch (run
// portbuf2-s-1: one probe of a page demoted 44, another 28). Their bytes are
// dead between passes (`re_notes/creators.md` section 5) and nothing of the
// title's reads them (`re_notes/readers.md`: no read at any view in 400
// guarded frames; the title never maps them). So for the buffers of the
// transient placer only: after their look frames they are card-only with
// their pages left open (nothing of them is fetched, landed or sent up; a
// landing of another copy on their pages is not taken for the title's), and
// what could make that wrong is looked for instead: a rotating look at a few
// of their pages each frame ([`row_frame`]; a change with no write of ours
// on the page ends the row, every copy of it, which gives what shaders wrote
// back to title memory), and the runtime's calls that write, free, unmap or
// protect their pages ([`runtime`]: they end the row too). What it does not
// see: a title read of them (none was ever seen).

/// The copies of the row, the 64 KiB blocks of their regions with what each
/// held when last looked at (0: not known), and every address that shows
/// each block's page, with the blocks it shows.
#[derive(Default)]
struct Row {
    copies: Vec<Arc<Shadow>>,
    blocks: Vec<(usize, u128)>,
    views: std::collections::BTreeMap<usize, Vec<usize>>,
    next: usize,
    /// Since the start: blocks looked at, rows ended.
    looked: u64,
    ended: u64,
}

static ROW: Mutex<Row> = Mutex::new(Row {
    copies: Vec::new(),
    blocks: Vec::new(),
    views: std::collections::BTreeMap::new(),
    next: 0,
    looked: 0,
    ended: 0,
});

/// Whether the row holds a copy (one load on the landing paths), and every
/// address of its pages, published ([`publish`]).
static ROW_ON: AtomicBool = AtomicBool::new(false);
static ROW_RUNS: AtomicPtr<Runs> = AtomicPtr::new(std::ptr::null_mut());
/// The row's copies and bytes now.
static ROW_COUNT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Blocks of the row looked at each frame (`VICTORY_PORT_BUFFERS_ROTATE`, 32:
/// 2 MiB a frame, the 361 MB of the transients every six seconds or so at
/// 30 frames a second).
fn rotate() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| std::env::var("VICTORY_PORT_BUFFERS_ROTATE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(32usize).max(1))
}

fn row_publish(row: &Row) {
    publish(&ROW_RUNS, row.views.keys().map(|&v| (v, v + BLOCK)).collect());
    ROW_ON.store(!row.copies.is_empty(), Release);
    ROW_COUNT[0].store(row.copies.len() as u64, Relaxed);
}

/// `copy` (pending, its look frames over) joins the row.
fn row_add(copy: &Arc<Shadow>, journal: &[(usize, usize, &'static str)]) {
    let Some((lo, hi)) = region(copy) else {
        return;
    };
    if copy.only().state.compare_exchange(PENDING, OPEN, AcqRel, Acquire).is_err() {
        return;
    }
    let aliases = crate::inplace::aliases_of(lo, hi).unwrap_or_default();
    let mut row = ROW.lock().unwrap_or_else(|e| e.into_inner());
    for at in (lo..hi).step_by(BLOCK) {
        let i = row.blocks.len();
        row.blocks.push((at, 0));
        for view in std::iter::once(at).chain(aliases.iter().filter(|a| a.0 == at).map(|a| a.1)) {
            row.views.entry(view).or_default().push(i);
        }
    }
    row.copies.push(copy.clone());
    ROW_COUNT[1].fetch_add((hi - lo) as u64, Relaxed);
    row_publish(&row);
    drop(row);
    let _ = journal;
    let (s, l) = copy.span();
    tracing::info!(
        copy = format_args!("{s:#x}+{l:#x}"),
        by = %format!("its place of creation, title+{TRANSIENT_PLACER:#x}"),
        "VICTORY_CARD_ONLY: a copy is card-only in the transient row (its pages open, looked at in turn)"
    );
}

/// The frame's end, for the row: the blocks the layer wrote since (`journal`,
/// at any view of their pages) are not known any more; the next blocks in
/// turn are looked at, and one that changed though it was known ends the row.
fn row_frame(journal: &[(usize, usize, &'static str)], lost: bool) {
    if !ROW_ON.load(Acquire) {
        return;
    }
    let mut row = ROW.lock().unwrap_or_else(|e| e.into_inner());
    if lost {
        row.blocks.iter_mut().for_each(|b| b.1 = 0);
    }
    for &(x, n, _) in journal {
        let first = x / BLOCK * BLOCK;
        let mut v = first;
        while v < x + n {
            if let Some(blocks) = row.views.get(&v).cloned() {
                for i in blocks {
                    row.blocks[i].1 = 0;
                }
            }
            v += BLOCK;
        }
    }
    let mut block = vec![0u8; BLOCK];
    let mut ended = None;
    for _ in 0..rotate().min(row.blocks.len()) {
        let i = row.next % row.blocks.len();
        row.next = i + 1;
        let (at, was) = row.blocks[i];
        if !crate::host::read_into(at as *const u8, &mut block) {
            continue;
        }
        row.looked += 1;
        let now = crate::texture::digest(&block).0 | 1;
        if was != 0 && was != now {
            ended = Some(format!("its page {at:#x} changed with no write of ours there"));
            break;
        }
        row.blocks[i].1 = now;
    }
    drop(row);
    if let Some(why) = ended {
        end_row(&why);
    }
}

/// The row ends: every copy of it gives what shaders wrote back to title
/// memory (`give_back`, the copies whose shader writes were declared last
/// last: on a shared page theirs is what stays) and is ordinary for good.
fn end_row(why: &str) {
    let copies = {
        let mut row = ROW.lock().unwrap_or_else(|e| e.into_inner());
        if row.copies.is_empty() {
            return;
        }
        row.ended += 1;
        let copies = std::mem::take(&mut row.copies);
        row.blocks.clear();
        row.views.clear();
        ROW_COUNT[1].store(0, Relaxed);
        row_publish(&row);
        copies
    };
    tracing::warn!(copies = copies.len(), why, "VICTORY_CARD_ONLY: the transient row ends: its copies give what shaders wrote back to title memory and are ordinary for good");
    let mut copies = copies;
    copies.sort_by_key(|c| c.only().last.load(Relaxed));
    for copy in copies {
        give_back(&copy, "the transient row ended");
    }
}

/// `copy`, of the row, is let go (its title buffer released): out of the row,
/// with what shaders wrote given back.
fn row_remove(copy: &Shadow, why: &'static str) {
    let found = {
        let mut row = ROW.lock().unwrap_or_else(|e| e.into_inner());
        let found = row.copies.iter().position(|c| std::ptr::eq(Arc::as_ptr(c), copy)).map(|i| row.copies.swap_remove(i));
        if let Some(c) = &found
            && let Some((lo, hi)) = region(c)
        {
            row.blocks.iter_mut().filter(|b| lo <= b.0 && b.0 < hi).for_each(|b| b.1 = 0);
            ROW_COUNT[1].fetch_sub((hi - lo) as u64, Relaxed);
        }
        row_publish(&row);
        found
    };
    if let Some(copy) = found {
        give_back(&copy, why);
    }
}

/// The runtime writes, frees, unmaps or protects title memory
/// `[at, at + len)` on the title's behalf: a card-only copy there gives its
/// bytes back first ([`touch`]), and if the row's pages lie there the row
/// ends (what the kernel puts there would never go up).
pub(crate) fn runtime(at: usize, len: usize, why: &'static str) {
    touch(at, len, why);
    if ROW_ON.load(Acquire) && meets_runs(&ROW_RUNS, at, len) {
        end_row(why);
    }
}

#[cfg(test)]
pub(crate) fn row_has(copy: &Shadow) -> bool {
    ROW.lock().unwrap_or_else(|e| e.into_inner()).copies.iter().any(|c| std::ptr::eq(Arc::as_ptr(c), copy))
}

/// The tests that use the row take this: there is one row, and its end takes
/// every copy out of it, another test's too.
#[cfg(test)]
pub(crate) static ROW_TESTS: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(crate) fn row_add_for_test(copy: &Arc<Shadow>) {
    copy.only().pend();
    row_add(copy, &[]);
}

#[cfg(test)]
pub(crate) fn row_frame_for_test(journal: &[(usize, usize, &'static str)]) {
    row_frame(journal, false);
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

    /// The published runs answer whether a range meets them with one
    /// binary search; what they cost per ask is measured (printed).
    #[test]
    fn published_runs_are_asked_in_a_few_nanoseconds() {
        let runs: AtomicPtr<Runs> = AtomicPtr::new(std::ptr::null_mut());
        assert!(!meets_runs(&runs, 0x1000, 1));
        // 6,000 blocks of other views, as the transient pool has.
        let ranges: Vec<(usize, usize)> = (0..6000usize).map(|i| (0xac0_0000_0000 + i * 2 * BLOCK, 0xac0_0000_0000 + i * 2 * BLOCK + BLOCK)).collect();
        publish(&runs, ranges);
        assert!(meets_runs(&runs, 0xac0_0000_0000 + 10, 1));
        assert!(!meets_runs(&runs, 0xac0_0000_0000 + BLOCK, BLOCK), "the gap between two");
        assert!(meets_runs(&runs, 0xac0_0000_0000 + BLOCK + 5, BLOCK), "reaches the next");
        assert!(!meets_runs(&runs, 0x9_0000_0000, 1 << 20));
        let began = std::time::Instant::now();
        let mut met = 0usize;
        for i in 0..1_000_000usize {
            met += usize::from(meets_runs(&runs, 0xa00_0000_0000 + i * 4096, 256));
        }
        let ns = began.elapsed().as_nanos() as f64 / 1e6;
        println!("published runs of 6,000: {ns:.1} ns an ask");
        assert_eq!(met, 0);
        assert!(ns < 1000.0, "{ns} ns an ask");
    }
}
