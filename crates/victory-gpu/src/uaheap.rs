//! The write-combined heap's buffers that shaders write, whatever the title's
//! processor does with them, in card memory of ours (`VICTORY_CARD_UA_HEAP`,
//! off by default; nothing changes when it is off). The reading behind it is
//! `re_notes/cardua2.md`.
//!
//! **What it ends.** With `VICTORY_OWN_HEAP=1` the heap at `0x948a00000` (the
//! engine's "Game Physical" pool, write-combined by the title's own
//! declaration) still keeps its buffers *with* unordered access in title
//! memory: their copies are refreshed by the processor (about 540 refreshes a
//! frame in run 7's repeat), the write watch is asked for them, and what
//! shaders write there is landed back. `crate::cardua`'s rule takes only the
//! ways the title never locked, never named read back or dynamic, up to
//! 1 MiB; the rest (locked ways, read-back and dynamic rows, big buffers) has
//! had no taker.
//!
//! **The form.** The title's creation (title+0x6dce2) is answered with room in
//! the own heap's pool (card memory the processor maps, `crate::cardua`'s
//! pool) for every buffer with unordered access that the title asks its
//! write-combined heap for (allocator argument below 2), up to the own heap's
//! biggest (`VICTORY_OWN_HEAP_MOST`, 16 MiB), decided at the creation by the
//! creation's own words ([`decide`]), never by address. Then title memory
//! *is* the card's memory, as on the console:
//! - a title lock (title+0x5121690, the rotating lock title+0x5121550 and the
//!   read-back lock title+0x524dab0 go through it) hands out the pool's
//!   mapping: what the processor writes there is in card memory when it is
//!   written (write-combined, as the title asked), ordered before the lists
//!   submitted after it by the title's own order (it writes, then submits);
//! - what shaders write stays where the title reads it: nothing is landed;
//! - a title `memcpy` out of such a buffer (through our wrapper,
//!   `crate::port_descriptors::copied`) is done with streaming loads
//!   ([`copy_out`]): full lines out of the write-combined mapping, not one
//!   bus read per load; the title's other reads read the mapping as they are
//!   (correct, slow: 0.8-3.4 us a load on this PC) and are not seen.
//!
//! What the title relies on between them (read in the image, notes 2): its
//! frame end (title+0x2474740) waits on the fence of the frame before the
//! last, so the card is at most one frame behind when the title writes the
//! next; the rotating sets are two or three buffers picked by the frame;
//! the read-back ring (title+0x53f1950 marks a slot written,
//! title+0x524dab0 locks one at least two frames old). Our fences are told
//! when the card has run what stood before them, later than the console's,
//! never earlier.
//!
//! **The check** (`VICTORY_CARD_UA_HEAP=check`, diagnostics builds): nothing
//! is placed, the old path runs; the buffers the form would take are kept by
//! address with their way of making, and for each the line counts what the
//! old path did for it that the form removes (refreshes, landings, their
//! bytes), the title's touches (locks by kind, `memcpy` reads, reads the read
//! census saw), and the **differences**: a title lock or `memcpy` read of
//! such a buffer while shaders' writes declared on its copy have not been
//! landed. There the old path gives the title the bytes from before those
//! writes and the form the card's bytes of that moment: the two disagree,
//! and the title's order did not wait for the writes. Totals since the start
//! and since the world, and one line per buffer with a count.
//!
//! With `1` the same table counts the touches of the placed buffers; a
//! difference cannot be seen there (one memory), the own heap's check
//! (`VICTORY_OWN_HEAP_CHECK`) counts the card's lag behind the title's
//! frames, which is what the title's order needs bounded.

// The check and the line run from diagnostics paths only.
#![cfg_attr(not(feature = "diagnostics"), allow(dead_code))]

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{OnceLock, RwLock};

use crate::port_classes::{Made, UNORDERED, WaySoFar};

/// What `VICTORY_CARD_UA_HEAP` asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    /// Placed in the pool (with the own heap's switch; without it, off).
    On,
    /// The old path, counted (diagnostics builds; `1` otherwise).
    Check,
}

pub(crate) fn mode_of(text: &str, diagnostics: bool) -> Mode {
    match text.trim() {
        "1" => Mode::On,
        t if t.eq_ignore_ascii_case("check") => {
            if diagnostics {
                Mode::Check
            } else {
                Mode::On
            }
        }
        _ => Mode::Off,
    }
}

pub(crate) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let m = mode_of(&std::env::var("VICTORY_CARD_UA_HEAP").unwrap_or_default(), cfg!(feature = "diagnostics"));
        if m == Mode::On && !crate::ownheap::wanted() {
            tracing::warn!("card UA heap (VICTORY_CARD_UA_HEAP=1) needs the own heap's pool (VICTORY_OWN_HEAP=1): off");
            return Mode::Off;
        }
        m
    })
}

/// Whether the creation's and the lock's hooks are wanted for this module.
pub(crate) fn wanted() -> bool {
    mode() != Mode::Off
}

/// Why a buffer is not the form's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// No unordered access: the own heap's rule (`crate::cardua::decide_written`).
    NotUnordered,
    /// The title asks its other allocator (its pool 0, memory it reads cached).
    OtherAllocator,
    /// The creation's beginning was not told on this thread.
    NotTold,
    /// None, or bigger than the own heap's biggest.
    Size,
}

/// Whether a buffer with the usage word `usage` of `bytes` bytes, asked of the
/// allocator `kind` (`dl` at title+0x6dce2), made the way `way` says, is the
/// form's. Pure. A lock of the way, a read-back or dynamic row, and the size
/// up to `most` are no bar: in card memory the processor maps the title's
/// locks, writes and reads see the card's memory as the console's do.
pub(crate) fn decide(usage: u16, bytes: u64, kind: u8, way: Option<&WaySoFar>, most: u64) -> Result<(), Refusal> {
    if usage & UNORDERED == 0 {
        return Err(Refusal::NotUnordered);
    }
    if kind >= crate::cardua::HEAP_KINDS_PUB {
        return Err(Refusal::OtherAllocator);
    }
    if way.is_none() {
        return Err(Refusal::NotTold);
    }
    if bytes == 0 || bytes > most {
        return Err(Refusal::Size);
    }
    Ok(())
}

/// The lock kinds the title's lock record carries (`+0x3c`): 1 the read-back
/// lock (title+0x524dab0), 2 the rotating lock (title+0x5121550), others.
const LOCK_KINDS: usize = 3;
fn lock_slot(kind: u8) -> usize {
    match kind {
        1 => 0,
        2 => 1,
        _ => 2,
    }
}

/// What is counted for one buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    /// Refreshes by the processor of its copy, bytes asked, bytes copied.
    pub(crate) refreshes: [u64; 3],
    /// Landings into it and their bytes.
    pub(crate) landings: [u64; 2],
    /// Title locks by kind ([`lock_slot`]).
    pub(crate) locks: [u64; LOCK_KINDS],
    /// Title `memcpy` reads out of it and their bytes.
    pub(crate) copies: [u64; 2],
    /// Reads the read census saw (a page's first touch in a frame).
    pub(crate) plain_reads: u64,
    /// Differences: locks and `memcpy` reads while declared shader writes on
    /// its copy were not landed.
    pub(crate) differences: [u64; 2],
}

impl Counts {
    fn add(&mut self, o: &Counts) {
        for (a, b) in self.refreshes.iter_mut().zip(o.refreshes) {
            *a += b;
        }
        for (a, b) in self.landings.iter_mut().zip(o.landings) {
            *a += b;
        }
        for (a, b) in self.locks.iter_mut().zip(o.locks) {
            *a += b;
        }
        for (a, b) in self.copies.iter_mut().zip(o.copies) {
            *a += b;
        }
        self.plain_reads += o.plain_reads;
        for (a, b) in self.differences.iter_mut().zip(o.differences) {
            *a += b;
        }
    }

    fn touched(&self) -> u64 {
        self.refreshes[0] + self.landings[0] + self.locks.iter().sum::<u64>() + self.copies[0] + self.plain_reads
    }
}

/// One buffer the form took (or, with the check, would have taken).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Buffer {
    pub(crate) len: u64,
    pub(crate) way: Made,
    /// Placed in the pool (else the check's: in title memory).
    pub(crate) placed: bool,
    pub(crate) counts: Counts,
}

/// The buffers by their first byte as the processor addresses them; the
/// counts of those ended (since the start) kept per way. Pure.
#[derive(Debug, Default)]
pub(crate) struct Table {
    pub(crate) by_start: BTreeMap<u64, Buffer>,
    pub(crate) ended: BTreeMap<Made, (u64, Counts)>,
}

impl Table {
    pub(crate) fn insert(&mut self, start: u64, len: u64, way: Made, placed: bool) {
        // What was there is no more (its end was not seen).
        let over: Vec<u64> = self.over(start, start + len.max(1)).collect();
        for s in over {
            self.end(s);
        }
        self.by_start.insert(start, Buffer { len, way, placed, counts: Counts::default() });
    }

    pub(crate) fn end(&mut self, start: u64) -> Option<Buffer> {
        let b = self.by_start.remove(&start)?;
        let e = self.ended.entry(b.way).or_default();
        e.0 += 1;
        e.1.add(&b.counts);
        Some(b)
    }

    /// The starts of the buffers that meet `[from, to)`.
    pub(crate) fn over(&self, from: u64, to: u64) -> impl Iterator<Item = u64> + '_ {
        let first = self.by_start.range(..=from).next_back().filter(|(s, b)| *s + b.len.max(1) > from).map(|(s, _)| *s);
        let rest = self.by_start.range(from.saturating_add(1)..to).map(|(s, _)| *s);
        first.into_iter().chain(rest)
    }

    /// The buffer holding `at`.
    pub(crate) fn at(&mut self, at: u64) -> Option<(u64, &mut Buffer)> {
        let (&s, b) = self.by_start.range_mut(..=at).next_back()?;
        (at < s + b.len.max(1)).then_some((s, b))
    }

    /// Adds to every buffer `[from, to)` meets what `f` does, with the bytes
    /// of the range inside it.
    pub(crate) fn each(&mut self, from: u64, to: u64, mut f: impl FnMut(&mut Counts, u64)) -> bool {
        let starts: Vec<u64> = self.over(from, to).collect();
        for s in &starts {
            if let Some(b) = self.by_start.get_mut(s) {
                let inside = to.min(s + b.len).saturating_sub(from.max(*s));
                f(&mut b.counts, inside);
            }
        }
        !starts.is_empty()
    }

    /// Every buffer's counts and the ended ones' together: the totals.
    pub(crate) fn totals(&self) -> Counts {
        let mut t = Counts::default();
        for b in self.by_start.values() {
            t.add(&b.counts);
        }
        for (_, c) in self.ended.values() {
            t.add(c);
        }
        t
    }
}

static TABLE: RwLock<Table> = RwLock::new(Table { by_start: BTreeMap::new(), ended: BTreeMap::new() });
/// Whether the table holds any buffer (one load on the hot paths).
static ANY: AtomicBool = AtomicBool::new(false);
/// The range the table's buffers lie in, `[lo, hi)` (grown only).
static LO: AtomicU64 = AtomicU64::new(u64::MAX);
static HI: AtomicU64 = AtomicU64::new(0);

fn table() -> std::sync::RwLockWriteGuard<'static, Table> {
    TABLE.write().unwrap_or_else(|e| e.into_inner())
}

#[inline]
fn near(from: u64, n: u64) -> bool {
    ANY.load(Relaxed) && from < HI.load(Relaxed) && from.saturating_add(n) > LO.load(Relaxed)
}

thread_local! {
    /// The object of the creation running on this thread that the form took
    /// (or would take), with its way, placed or not: told to [`made`].
    static TAKING: Cell<Option<(usize, Made, bool)>> = const { Cell::new(None) };
}

/// Since the start: buffers decided for the form, and their bytes; refused
/// by reason (with unordered access only).
static DECIDED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static REFUSED: [[AtomicU64; 2]; 3] = [const { [const { AtomicU64::new(0) }; 2] }; 3];

/// For `crate::cardua::allocating`: the creation of `object` (usage, bytes,
/// allocator, its way so far) asks for memory. `Some(true)`: place it in the
/// pool; `Some(false)`: the check's, left to the title; `None`: not the
/// form's (the caller goes on with its own rules).
pub(crate) fn asking(object: usize, usage: u16, bytes: u64, kind: u8, way: Option<&WaySoFar>) -> Option<bool> {
    let m = mode();
    if m == Mode::Off || usage & UNORDERED == 0 {
        return None;
    }
    match decide(usage, bytes, kind, way, crate::cardua::heap_most()) {
        Ok(()) => {
            DECIDED[0].fetch_add(1, Relaxed);
            DECIDED[1].fetch_add(bytes, Relaxed);
            let placed = m == Mode::On;
            TAKING.set(way.map(|w| (object, w.made, placed)));
            Some(placed)
        }
        Err(why) => {
            let i = match why {
                Refusal::OtherAllocator => 0,
                Refusal::Size => 1,
                _ => 2,
            };
            REFUSED[i][0].fetch_add(1, Relaxed);
            REFUSED[i][1].fetch_add(bytes, Relaxed);
            None
        }
    }
}

/// `crate::cardua`'s own rule (`VICTORY_CARD_UA=1`) placed the creation of
/// `object` in the pool: with this form on (either mode) it is kept in the
/// table as placed, so its locks and `memcpy` reads are counted and the
/// reads streamed, if it is one the form's rule would take too.
pub(crate) fn taken_by_card_ua(object: usize, usage: u16, kind: u8, way: Option<&WaySoFar>) {
    if mode() == Mode::Off || usage & UNORDERED == 0 || kind >= crate::cardua::HEAP_KINDS_PUB {
        return;
    }
    TAKING.set(way.map(|w| (object, w.made, true)));
}

/// The pool had no room for a buffer [`asking`] placed: the title's own
/// allocation goes on, and it is kept as the check's.
pub(crate) fn not_placed() {
    if let Some((o, w, _)) = TAKING.get() {
        TAKING.set(Some((o, w, false)));
    }
}

/// The title's creation of `object` ended with its memory at `memory` (the
/// processor's address) of `len` bytes (`crate::port_classes::made`).
pub(crate) fn made(object: usize, memory: u64, len: u64) {
    let Some((o, way, placed)) = TAKING.take() else {
        return;
    };
    if o != object || memory == 0 || len == 0 {
        return;
    }
    table().insert(memory, len, way, placed);
    LO.fetch_min(memory, Relaxed);
    HI.fetch_max(memory + len, Relaxed);
    ANY.store(true, Relaxed);
}

/// The title's destructor of the buffer at `memory` began.
pub(crate) fn gone(memory: u64) {
    if near(memory, 1) {
        table().end(memory);
    }
}

/// The processor refreshed `[from, to)` of a copy and copied `copied` bytes
/// (`Host::update`).
pub(crate) fn refreshed(from: usize, to: usize, copied: usize) {
    if near(from as u64, (to - from) as u64) {
        let mut first = true;
        table().each(from as u64, to as u64, |c, inside| {
            c.refreshes[0] += 1;
            c.refreshes[1] += inside;
            // (The bytes copied go to the first buffer of the range.)
            c.refreshes[2] += if first { copied as u64 } else { 0 };
            first = false;
        });
    }
}

/// What shaders wrote went into title memory at `[at, at + len)`.
pub(crate) fn landed(at: usize, len: usize) {
    if near(at as u64, len as u64) {
        table().each(at as u64, (at + len) as u64, |c, inside| {
            c.landings[0] += 1;
            c.landings[1] += inside;
        });
    }
}

/// Whether shaders' writes declared on the copy of `[at, at + len)` are still
/// to be landed (the check: in title memory). Never with the pool.
fn pending(at: u64, len: u64) -> bool {
    crate::shadow::peek(at, len).is_some_and(|s| s.pending_over(at as usize, len as usize))
}

/// The title's lock of `[at, at + len)` of the kind `kind` (the record's
/// `+0x3c`, `crate::port_locks`).
pub(crate) fn locked(at: usize, len: usize, kind: u8) {
    if !near(at as u64, len as u64) {
        return;
    }
    let met = table().each(at as u64, (at + len) as u64, |c, _| c.locks[lock_slot(kind)] += 1);
    // (The copy is asked only for a buffer met, outside the table's lock.)
    let differs = met && mode() == Mode::Check && pending(at as u64, len as u64);
    if differs {
        table().each(at as u64, (at + len) as u64, |c, _| c.differences[0] += 1);
        crate::portline::add(crate::portline::Fig::UaHeapDifferences, 1);
        said(at as u64, "a lock");
    }
}

/// The read census saw the title's processor read title memory at `at`.
pub(crate) fn plain_read(at: usize) {
    if near(at as u64, 1) {
        table().each(at as u64, at as u64 + 1, |c, _| c.plain_reads += 1);
    }
}

/// The first differences, said with the buffer.
fn said(at: u64, what: &str) {
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Relaxed) < 16 {
        let way = TABLE.read().unwrap_or_else(|e| e.into_inner()).by_start.range(..=at).next_back().map(|(s, b)| (*s, b.len, b.way));
        tracing::warn!(
            at = format_args!("{at:#x}"),
            buffer = ?way.map(|(s, l, _)| format!("{s:#x}+{l:#x}")),
            way = ?way.map(|(_, _, w)| crate::port_classes::said_made(&w)),
            what,
            "card UA heap (VICTORY_CARD_UA_HEAP=check): the title touches a buffer the form would take while shaders' writes declared on its copy are not landed: the old path shows it the bytes from before them, the form the card's (a difference)"
        );
    }
}

/// Since the line: streaming copies out of the pool, bytes, nanoseconds.
static STREAMED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// For the title's `memcpy`/`memmove` wrapper: a copy of `n` bytes from
/// `from` to `to`. Counted for the buffers it reads; with the form on and
/// the whole source in one placed buffer, done here with streaming loads
/// (`true`: the caller does not copy). With the check, a read while declared
/// writes are not landed is a difference.
///
/// # Safety
/// The caller's `memcpy` contract: `from` readable and `to` writable for `n`
/// bytes.
pub(crate) unsafe fn copy_out(to: *mut u8, from: *const u8, n: usize) -> bool {
    if n == 0 || !near(from as u64, n as u64) {
        return false;
    }
    let (start, end) = (from as u64, from as u64 + n as u64);
    let mut whole_in_placed = false;
    {
        let mut t = table();
        let met = t.each(start, end, |c, inside| {
            c.copies[0] += 1;
            c.copies[1] += inside;
        });
        if !met {
            return false;
        }
        if let Some((s, b)) = t.at(start) {
            whole_in_placed = b.placed && end <= s + b.len;
        }
    }
    // (The copy is asked outside the table's lock.)
    let differs = mode() == Mode::Check && pending(start, n as u64);
    if differs {
        table().each(start, end, |c, _| c.differences[1] += 1);
        crate::portline::add(crate::portline::Fig::UaHeapDifferences, 1);
        said(start, "a memcpy");
    }
    crate::portline::add(crate::portline::Fig::UaHeapCopyBytes, n as u64);
    let apart = to as u64 + n as u64 <= start || end <= to as u64;
    if !(whole_in_placed && apart && crate::cardua::inside(start, n as u64)) {
        return false;
    }
    let began = std::time::Instant::now();
    // SAFETY: the caller's; the two ranges do not overlap.
    unsafe { stream_copy(to, from, n) };
    STREAMED[0].fetch_add(1, Relaxed);
    STREAMED[1].fetch_add(n as u64, Relaxed);
    STREAMED[2].fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
    true
}

/// Copies `n` bytes out of write-combined memory: the body with streaming
/// loads (whole lines per bus read), the ends plainly.
///
/// # Safety
/// `from` readable and `to` writable for `n` bytes, not overlapping.
pub(crate) unsafe fn stream_copy(to: *mut u8, from: *const u8, n: usize) {
    #[cfg(target_arch = "x86_64")]
    {
        static SSE41: OnceLock<bool> = OnceLock::new();
        if *SSE41.get_or_init(|| std::arch::is_x86_feature_detected!("sse4.1")) {
            // SAFETY: the caller's, and the feature is there.
            unsafe { stream_copy_sse41(to, from, n) };
            return;
        }
    }
    // SAFETY: the caller's.
    unsafe { std::ptr::copy_nonoverlapping(from, to, n) };
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse4.1")]
unsafe fn stream_copy_sse41(to: *mut u8, from: *const u8, n: usize) {
    use std::arch::x86_64::{__m128i, _mm_mfence, _mm_storeu_si128, _mm_stream_load_si128};
    // SAFETY (all of it): the caller's ranges; loads are of 16 bytes at
    // 16-byte aligned addresses inside `[from, from + n)`.
    unsafe {
        // (Orders the streaming loads after what this thread did before.)
        _mm_mfence();
        let head = ((16 - (from as usize & 15)) & 15).min(n);
        std::ptr::copy_nonoverlapping(from, to, head);
        let mut i = head;
        while i + 64 <= n {
            let s = from.add(i) as *mut __m128i;
            let (a, b, c, d) = (_mm_stream_load_si128(s), _mm_stream_load_si128(s.add(1)), _mm_stream_load_si128(s.add(2)), _mm_stream_load_si128(s.add(3)));
            let t = to.add(i) as *mut __m128i;
            _mm_storeu_si128(t, a);
            _mm_storeu_si128(t.add(1), b);
            _mm_storeu_si128(t.add(2), c);
            _mm_storeu_si128(t.add(3), d);
            i += 64;
        }
        while i + 16 <= n {
            _mm_storeu_si128(to.add(i) as *mut __m128i, _mm_stream_load_si128(from.add(i) as *mut __m128i));
            i += 16;
        }
        std::ptr::copy_nonoverlapping(from.add(i), to.add(i), n - i);
    }
}

/// The counts at the world's first frame.
static AT_WORLD: std::sync::Mutex<Option<Counts>> = std::sync::Mutex::new(None);

/// The world began (`crate::askcensus::world_began`).
pub(crate) fn world_began() {
    if ANY.load(Relaxed) {
        *AT_WORLD.lock().unwrap_or_else(|e| e.into_inner()) = Some(TABLE.read().unwrap_or_else(|e| e.into_inner()).totals());
    }
}

fn counts_text(c: &Counts) -> String {
    format!(
        "refreshes {} ({} KB asked, {} KB copied), landings {} ({} KB), locks read-back {} rotating {} other {}, memcpy reads {} ({} KB), reads the census saw {}, differences {} at locks and {} at memcpy reads",
        c.refreshes[0],
        c.refreshes[1] >> 10,
        c.refreshes[2] >> 10,
        c.landings[0],
        c.landings[1] >> 10,
        c.locks[0],
        c.locks[1],
        c.locks[2],
        c.copies[0],
        c.copies[1] >> 10,
        c.plain_reads,
        c.differences[0],
        c.differences[1]
    )
}

fn minus(a: &Counts, b: &Counts) -> Counts {
    let s = |x: u64, y: u64| x.saturating_sub(y);
    Counts {
        refreshes: [0, 1, 2].map(|i| s(a.refreshes[i], b.refreshes[i])),
        landings: [0, 1].map(|i| s(a.landings[i], b.landings[i])),
        locks: [0, 1, 2].map(|i| s(a.locks[i], b.locks[i])),
        copies: [0, 1].map(|i| s(a.copies[i], b.copies[i])),
        plain_reads: s(a.plain_reads, b.plain_reads),
        differences: [0, 1].map(|i| s(a.differences[i], b.differences[i])),
    }
}

/// Every ten seconds (from `crate::cardua::frame`'s line): the totals since
/// the start and since the world, and a line per buffer with a count (the
/// 24 most touched alive, then the ways of those ended).
pub(crate) fn log(frames: f64) {
    if mode() == Mode::Off {
        return;
    }
    let per = |a: &AtomicU64| a.swap(0, Relaxed) as f64 / frames.max(1.0);
    let (streamed, streamed_kb, streamed_ms) = (per(&STREAMED[0]), per(&STREAMED[1]) / 1024.0, per(&STREAMED[2]) / 1e6);
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_ms();
    let last = LAST.load(Relaxed);
    let full = now >= last + 10_000 && LAST.compare_exchange(last, now, Relaxed, Relaxed).is_ok();
    let t = TABLE.read().unwrap_or_else(|e| e.into_inner());
    let totals = t.totals();
    let world = AT_WORLD.lock().unwrap_or_else(|e| e.into_inner()).map(|w| minus(&totals, &w));
    let (alive, placed) = (t.by_start.len(), t.by_start.values().filter(|b| b.placed).count());
    let alive_kb = t.by_start.values().map(|b| b.len).sum::<u64>() >> 10;
    tracing::info!(
        mode = ?mode(),
        decided_since_start = format_args!("{} ({} KB)", DECIDED[0].load(Relaxed), DECIDED[1].load(Relaxed) >> 10),
        refused_since_start = format_args!(
            "the title's other allocator {} ({} KB), size {} ({} KB), not told {} ({} KB)",
            REFUSED[0][0].load(Relaxed),
            REFUSED[0][1].load(Relaxed) >> 10,
            REFUSED[1][0].load(Relaxed),
            REFUSED[1][1].load(Relaxed) >> 10,
            REFUSED[2][0].load(Relaxed),
            REFUSED[2][1].load(Relaxed) >> 10
        ),
        alive,
        placed,
        alive_kb,
        since_start = %counts_text(&totals),
        since_world = %world.map_or_else(|| "-".into(), |w| counts_text(&w)),
        streamed_copies = format_args!("{streamed:.1}"),
        streamed_kb = format_args!("{streamed_kb:.1}"),
        streamed_ms = format_args!("{streamed_ms:.3}"),
        "card UA heap a frame (VICTORY_CARD_UA_HEAP): the write-combined heap's buffers with unordered access, by what the title does to them; with =check what the old path did for them that the form removes, and the differences (to be 0)"
    );
    if !full {
        return;
    }
    let mut rows: Vec<(u64, &Buffer)> = t.by_start.iter().filter(|(_, b)| b.counts.touched() + b.counts.differences.iter().sum::<u64>() > 0).map(|(s, b)| (*s, b)).collect();
    rows.sort_by_key(|(_, b)| std::cmp::Reverse((b.counts.differences.iter().sum::<u64>(), b.counts.touched())));
    for (s, b) in rows.iter().take(24) {
        tracing::info!(
            buffer = format_args!("{s:#x}+{:#x}", b.len),
            placed = b.placed,
            way = %crate::port_classes::said_made(&b.way),
            counts = %counts_text(&b.counts),
            "card UA heap, a buffer since its making"
        );
    }
    let mut ended: Vec<(&Made, &(u64, Counts))> = t.ended.iter().filter(|(_, (_, c))| c.touched() > 0).collect();
    ended.sort_by_key(|(_, (_, c))| std::cmp::Reverse(c.touched()));
    for (w, (n, c)) in ended.iter().take(8) {
        tracing::info!(
            way = %crate::port_classes::said_made(w),
            ended = n,
            counts = %counts_text(c),
            "card UA heap, the buffers of a way ended since the start"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port_classes::Class;

    fn way() -> WaySoFar {
        WaySoFar { made: Made::default(), known: true, ended: 0, locks: 9, class: Class::ReadBack, write_combined: true }
    }

    #[test]
    fn the_form_takes_what_cardua_refuses_and_only_the_heaps_unordered_buffers() {
        const MOST: u64 = 16 << 20;
        // A locked way named read back, of 4 MiB: cardua's rule refuses it three times over.
        assert_eq!(decide(0x88, 4 << 20, 0, Some(&way()), MOST), Ok(()));
        assert_eq!(decide(0x80, MOST, 1, Some(&WaySoFar { class: Class::Dynamic, ..way() }), MOST), Ok(()));
        assert_eq!(decide(0x08, 4096, 0, Some(&way()), MOST), Err(Refusal::NotUnordered), "the own heap's");
        for kind in [2u8, 3, 0x82] {
            assert_eq!(decide(0x88, 4096, kind, Some(&way()), MOST), Err(Refusal::OtherAllocator));
        }
        assert_eq!(decide(0x88, 4096, 0, None, MOST), Err(Refusal::NotTold));
        assert_eq!(decide(0x88, 0, 0, Some(&way()), MOST), Err(Refusal::Size));
        assert_eq!(decide(0x88, MOST + 1, 0, Some(&way()), MOST), Err(Refusal::Size));
    }

    #[test]
    fn the_switch_reads() {
        assert_eq!(mode_of("", true), Mode::Off);
        assert_eq!(mode_of("0", true), Mode::Off);
        assert_eq!(mode_of("1", false), Mode::On);
        assert_eq!(mode_of("Check", true), Mode::Check);
        assert_eq!(mode_of("check", false), Mode::On, "a build without the check acts");
    }

    fn w(path: u32) -> Made {
        Made { path, place: 0x226c559, usage: 0x88, flags: 0x1c8d, init: 0, table: 0x61e0360 }
    }

    #[test]
    fn the_table_books_ranges_to_every_buffer_they_meet_and_keeps_what_ended_by_way() {
        let mut t = Table::default();
        t.insert(0x1000, 0x100, w(1), false);
        t.insert(0x1100, 0x200, w(2), false);
        t.insert(0x2000, 0x10, w(1), true);
        // A range over the end of the first and the start of the second.
        assert!(t.each(0x10f0, 0x1110, |c, inside| {
            c.refreshes[0] += 1;
            c.refreshes[1] += inside;
        }));
        assert_eq!(t.by_start[&0x1000].counts.refreshes[..2], [1, 0x10]);
        assert_eq!(t.by_start[&0x1100].counts.refreshes[..2], [1, 0x10]);
        assert!(!t.each(0x1300, 0x2000, |c, _| c.landings[0] += 1), "between the buffers: none");
        assert!(t.each(0x200f, 0x2010, |c, _| c.landings[0] += 1), "the last byte");
        assert!(!t.each(0x2010, 0x2011, |c, _| c.landings[0] += 1), "behind it");
        assert_eq!(t.at(0x12ff).map(|(s, _)| s), Some(0x1100));
        assert!(t.at(0x1300).is_none());
        // Ended: its counts stay in the totals, under its way.
        let before = t.totals();
        assert!(t.end(0x1000).is_some());
        assert!(t.end(0x1000).is_none());
        assert_eq!(t.totals(), before);
        assert_eq!(t.ended[&w(1)].0, 1);
        // A buffer made over another whose end was not seen ends it.
        t.insert(0x1180, 0x10, w(3), false);
        assert!(!t.by_start.contains_key(&0x1100));
        assert_eq!(t.ended[&w(2)].0, 1);
        assert_eq!(t.totals(), before);
    }

    #[test]
    fn a_streaming_copy_copies_every_byte_whatever_the_alignment() {
        let src: Vec<u8> = (0..1000u32).map(|i| (i * 7 + 3) as u8).collect();
        for off in [0usize, 1, 7, 15, 16, 33] {
            for n in [0usize, 1, 15, 16, 17, 63, 64, 65, 200, 999 - 33] {
                let mut dst = vec![0u8; n];
                // SAFETY: both inside their vectors, apart.
                unsafe { stream_copy(dst.as_mut_ptr(), src.as_ptr().add(off), n) };
                assert_eq!(dst[..], src[off..off + n], "off {off} n {n}");
            }
        }
    }

    #[test]
    fn counts_since_the_world_are_the_difference_of_totals() {
        let a = Counts { refreshes: [5, 50, 10], landings: [2, 20], locks: [1, 2, 3], copies: [4, 40], plain_reads: 6, differences: [1, 0] };
        let b = Counts { refreshes: [2, 20, 4], landings: [2, 20], locks: [0, 2, 1], copies: [1, 10], plain_reads: 6, differences: [0, 0] };
        let d = minus(&a, &b);
        assert_eq!(d, Counts { refreshes: [3, 30, 6], landings: [0, 0], locks: [1, 0, 2], copies: [3, 30], plain_reads: 0, differences: [1, 0] });
        assert_eq!(d.touched(), 3 + 3 + 3);
    }
}
