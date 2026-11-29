//! The check of the pool's live read (`VICTORY_OWN_HEAP_CHECK`, with
//! `VICTORY_OWN_HEAP=1`).
//!
//! What it is about. Before the pool, a buffer of the title's heap reached the
//! card as a snapshot: the submitting thread took its bytes when it prepared
//! the submission that reads them, and they went up in the queue's order. In
//! the pool the card reads the title's own bytes when it runs the list, as the
//! console's card does. The two differ by the time between a submission's
//! preparation and the card running it. A title that writes a buffer again
//! only behind a fence of its own never sees the difference: our fences are
//! told when the card has run the lists, later than the console's and never
//! earlier. This title does not order every write by a fence: its lock for
//! buffers written every frame picks one of the two or three buffers of a set
//! by the frame (title+0x5121550, `victory_loader::port_locks`), and a set is
//! safe only while the card is less than that many frames behind the
//! processor. The console's frame events are its card's; ours tick on a clock
//! (`crate::frame`) and a present call returns when the frame before it was
//! sent, not when it ran (`crate::queue::behind`). So the card may be further
//! behind here than the title allows for.
//!
//! What it counts, for the pool's buffers only:
//!
//! - **How far behind the card runs**: for every submission, the frames the
//!   title began and the time that passed between its preparation and the
//!   card having run it ([`preparing`], [`ran`]).
//! - **Writes the title announces**: its lock of a buffer (the lock hook),
//!   its free, and the reuse of a buffer's room, each while a submission that
//!   read the buffer has not run on the card ("in the window"). A buffer's
//!   newest reader is known from the fills and title copies out of it and from
//!   every range of the pool's copy a list asks for (`Shadow::refresh`, the
//!   heap pass), stamped with the list's submission ([`Book`]).
//! - **The bytes themselves** (levels 2 and up, one in that many): a fill's
//!   bytes as the processor reads them at the submission's preparation,
//!   against what the card put into the fill's room; and the first bytes of a
//!   range a list reads in place, then and when the card has run the list,
//!   before any fence behind it is told. A difference is a write between the
//!   two moments that no fence ordered. Each snapshot is a read of card
//!   memory through the bus (counted): the check costs time, and a run with
//!   it is no timing run.
//!
//! **Buffers shaders may write** (unordered access: `VICTORY_CARD_UA`'s rules
//! and the heap form `VICTORY_CARD_UA_HEAP` put them into the same pool). The
//! lag, the frees and the reuse of rooms mean for them what they mean for the
//! others. Two things differ. Their bytes change between a submission's
//! preparation and its run because the card writes them, so they are never
//! compared (counted as left out). And the title locks some of them to read
//! what the card wrote: a lock in the window is then no write that overtakes
//! the card's read but a read that may come before the card's write. Their
//! locks are counted apart by the lock's kind, on a line of their own; they
//! stay in the first line's figures too. The stamp is a buffer's, not a
//! range's: a buffer whose parts the title reads and shaders write in turn
//! (a ring in one buffer) shows locks in the window that are no fault.
//!
//! What it cannot see: a write through a pointer the title kept, outside any
//! lock, to bytes no compared range holds; a read of the pool the layer does
//! not resolve through the places above.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::portline::{self, Fig};

/// `VICTORY_OWN_HEAP_CHECK` read: 0 off; 1 the lag and the announced writes
/// only (no read of card memory); n of 2 and up: one in n fills and one in n
/// ranges read in place compared too. `None`: not a number.
pub(crate) fn parse_level(spec: &str) -> Option<u64> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Some(0);
    }
    spec.parse::<u64>().ok().map(|n| n.min(1 << 16))
}

/// The level, with the heap's switch (else 0).
pub(crate) fn level() -> u64 {
    static LEVEL: OnceLock<u64> = OnceLock::new();
    *LEVEL.get_or_init(|| {
        let Ok(spec) = std::env::var("VICTORY_OWN_HEAP_CHECK") else {
            return 0;
        };
        if !super::wanted() {
            tracing::warn!("own heap check (VICTORY_OWN_HEAP_CHECK): nothing to check without VICTORY_OWN_HEAP=1");
            return 0;
        }
        match parse_level(&spec) {
            Some(n) => {
                if n != 0 {
                    tracing::warn!(
                        level = n,
                        "own heap check (VICTORY_OWN_HEAP_CHECK): the card's lag behind the title's frames, and locks, frees and reuse of pool buffers that a submission not yet run reads, are counted{}",
                        if n >= 2 { "; one in that many fills and ranges read in place is compared with its bytes at the submission (reads of card memory through the bus: no timing run)" } else { "" }
                    );
                }
                n
            }
            None => {
                tracing::warn!(spec, "own heap check (VICTORY_OWN_HEAP_CHECK): expected a number (0, 1, or 2 and up); not checked");
                0
            }
        }
    })
}

#[inline]
pub(crate) fn on() -> bool {
    level() != 0
}

/// A buffer of the pool as the check knows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stamp {
    /// Its bytes.
    pub(crate) len: u64,
    /// The newest submission that read it (0: none yet).
    pub(crate) read: u64,
    /// The title freed it: its room waits for the pool or is the pool's again.
    pub(crate) freed: bool,
    /// Shaders may write it (unordered access: `VICTORY_CARD_UA`'s and
    /// `VICTORY_CARD_UA_HEAP`'s buffers), not only the title's processor. Its
    /// bytes change between a submission's preparation and its run with no
    /// write of the title's, so it is never compared; and the title may lock
    /// it to read what the card wrote, so its locks are counted apart.
    pub(crate) card: bool,
}

/// The pool's buffers by their first address, each with its newest reader.
/// Pure.
#[derive(Default, Debug)]
pub(crate) struct Book {
    buffers: BTreeMap<u64, Stamp>,
}

impl Book {
    /// The buffer that holds `at`: where it starts, and its stamp.
    pub(crate) fn holding(&self, at: u64) -> Option<(u64, Stamp)> {
        let (&start, &stamp) = self.buffers.range(..=at).next_back()?;
        (at < start.saturating_add(stamp.len.max(1))).then_some((start, stamp))
    }

    /// A buffer of `len` bytes is made at `at`. What it lies over (buffers
    /// freed before, whose room the pool handed out again) goes, cut where
    /// the new one ends; the newest reader of any of it is returned (0: none).
    pub(crate) fn made(&mut self, at: u64, len: u64) -> u64 {
        let end = at.saturating_add(len.max(1));
        let over: Vec<(u64, Stamp)> = self
            .buffers
            .range(..end)
            .rev()
            .take_while(|&(&start, stamp)| start.saturating_add(stamp.len.max(1)) > at)
            .map(|(&start, &stamp)| (start, stamp))
            .collect();
        let mut newest = 0;
        for (start, stamp) in over {
            newest = newest.max(stamp.read);
            self.buffers.remove(&start);
            let old_end = start.saturating_add(stamp.len.max(1));
            // What of the old one lies before and behind the new one keeps
            // its reader: the next buffer made there is asked the same.
            if start < at {
                self.buffers.insert(start, Stamp { len: at - start, ..stamp });
            }
            if old_end > end {
                self.buffers.insert(end, Stamp { len: old_end - end, ..stamp });
            }
        }
        self.buffers.insert(at, Stamp { len: len.max(1), read: 0, freed: false, card: false });
        newest
    }

    /// The buffer that starts at `at` is one shaders may write.
    pub(crate) fn card_writes(&mut self, at: u64) {
        if let Some(stamp) = self.buffers.get_mut(&at) {
            stamp.card = true;
        }
    }

    /// Submission `number` reads the buffer that holds `at`. False: no buffer
    /// the check knows holds it.
    pub(crate) fn read(&mut self, at: u64, number: u64) -> bool {
        let Some((start, _)) = self.holding(at) else {
            return false;
        };
        if let Some(stamp) = self.buffers.get_mut(&start) {
            stamp.read = stamp.read.max(number);
        }
        true
    }

    /// The title frees the buffer at `at`: its newest reader (`None`: no
    /// buffer starts there).
    pub(crate) fn freed(&mut self, at: u64) -> Option<u64> {
        let stamp = self.buffers.get_mut(&at)?;
        stamp.freed = true;
        Some(stamp.read)
    }
}

/// Where a write stands against the card: `read` the newest submission that
/// reads the buffer, `ran` the newest the card has run. Pure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Window {
    /// No submission read it yet.
    NeverRead,
    /// Every submission that read it has run.
    Behind,
    /// One that read it has not run: by how many submissions.
    Inside(u64),
}

pub(crate) fn window(read: u64, ran: u64) -> Window {
    if read == 0 {
        Window::NeverRead
    } else if read > ran {
        Window::Inside(read - ran)
    } else {
        Window::Behind
    }
}

/// A title copy on the card into the pool, of submission `number`: bytes of
/// `[dst, dst + len)` change in the queue's order, by no write of the
/// processor's.
#[derive(Clone, Copy, Debug)]
struct Copied {
    dst: u64,
    len: u64,
    number: u64,
}

/// Whether one of `copies` writes any of `[at, at + len)` in a submission
/// behind `ran_then` and not behind `number`: the bytes may differ then with
/// no write of the title's processor. Pure.
fn copied_between(copies: &VecDeque<Copied>, at: u64, len: u64, ran_then: u64, number: u64) -> bool {
    let end = at.saturating_add(len.max(1));
    copies.iter().any(|c| c.number > ran_then && c.number <= number && c.dst < end && at < c.dst.saturating_add(c.len.max(1)))
}

/// Bytes taken at a submission's preparation, to be read again when the card
/// has run it.
struct Compare {
    number: u64,
    /// Where they are read again: a fill's room, or the pool (a read in place).
    again: usize,
    /// The pool address they were taken from.
    src: u64,
    snap: Vec<u8>,
    fill: bool,
    ran_then: u64,
    took: Instant,
    _keep: Option<ID3D12Resource>,
}

#[derive(Default)]
struct State {
    book: Book,
    /// What each host list read of the pool since its last submission.
    reads: HashMap<usize, Vec<(u64, u64)>>,
    copies: VecDeque<Copied>,
    compares: VecDeque<Compare>,
    /// Submissions prepared and not yet run: number, when, the title's frame.
    prepared: VecDeque<(u64, Instant, u64)>,
    /// Since the last line: buffers locked in the window, by their start:
    /// locks, bytes, the lock's kind, the most submissions behind.
    locked: HashMap<u64, (u64, u64, u8, u64)>,
}

// SAFETY: D3D12 objects are free-threaded; the rest is plain data.
unsafe impl Send for State {}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// The submission the submitting thread prepares now, and the newest the card
/// has run.
static PREPARING: AtomicU64 = AtomicU64::new(0);
static RAN: AtomicU64 = AtomicU64::new(0);

/// Since the last line. Locks of pool buffers: in the window by the rotating
/// lock and by the plain one, behind it (both), of buffers never read (both).
static LOCKS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
/// Frees in the window, other frees; rooms taken again in the window, others.
static ROOMS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Submissions run with the title 0, 1, 2, 3 or more frames further on than
/// at their preparation; their milliseconds summed (as microseconds); the most.
static LAG: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
/// Fills: compared, differing, bytes differing, not comparable. Reads in
/// place: the same.
static COMPARED: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
/// The check's own reads of card memory through the bus, and their bytes.
static BUS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Ranges noted as read; of those stamped at a submission, the ones no known
/// buffer holds.
static NOTED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Lines said of single events since the start (the first of each kind).
static SAID: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static SAMPLE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Since the last line, of pool buffers shaders may write ([`Stamp::card`]):
/// locks in the window, behind it, of buffers never read, each by the lock's
/// kind ([`lock_kind`]: read-back, rotating, other).
static CARD_LOCKS: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];
/// Since the last line: fills and ranges read in place that were drawn for
/// the compare and left out because shaders may write their buffer.
static CARD_SKIPPED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Since the start: pool buffers made that shaders may write.
static CARD_MADE: AtomicU64 = AtomicU64::new(0);

/// The cell of a lock record's kind: 0 the read-back lock (1, title+0x524dab0
/// goes through it, as `re_notes/cardua2.md` reads it), 1 the rotating lock
/// (2, title+0x5121550), 2 any other. Pure.
pub(crate) fn lock_kind(kind: u8) -> usize {
    match kind {
        1 => 0,
        2 => 1,
        _ => 2,
    }
}

/// The most bytes of one range read in place that are compared.
const MOST_COMPARED: u64 = 1024;
/// The most bytes of one fill compared.
const MOST_FILL: usize = 4096;
/// The copies into the pool remembered (about ten frames of them).
const COPIES_KEPT: usize = 512;

fn sampled(which: usize) -> bool {
    let n = level();
    n >= 2 && SAMPLE[which].fetch_add(1, Relaxed).is_multiple_of(n)
}

fn name_of(at: u64) -> String {
    match crate::port_classes::way_at(at) {
        Some((made, class, start, len)) => format!("made at {made}, class {class}, {start:#x}+{len:#x}"),
        None => "no row".to_owned(),
    }
}

/// The submitting thread begins to prepare submission `number`.
pub(crate) fn preparing(number: u64) {
    if !on() {
        return;
    }
    PREPARING.store(number, Relaxed);
    let frame = crate::frame::current();
    with(|s| {
        s.prepared.push_back((number, Instant::now(), frame));
        // (A run without flights never tells: bounded all the same.)
        while s.prepared.len() > 4096 {
            s.prepared.pop_front();
        }
    });
}

/// A buffer of the pool is made at `[at, at + len)`.
pub(crate) fn made(at: u64, len: u64) {
    if !on() {
        return;
    }
    let ran = RAN.load(Relaxed);
    // (Asked of the pool outside this module's lock: the pool notes a buffer
    // only the processor writes before it tells of it.)
    let card = !crate::cardua::only_processor_writes(at);
    if card {
        CARD_MADE.fetch_add(1, Relaxed);
    }
    let newest = with(|s| {
        let newest = s.book.made(at, len);
        if card {
            s.book.card_writes(at);
        }
        newest
    });
    match window(newest, ran) {
        Window::Inside(behind) => {
            ROOMS[2].fetch_add(1, Relaxed);
            portline::add(Fig::HeapWindowReuses, 1);
            if SAID[1].fetch_add(1, Relaxed) < 32 {
                tracing::warn!(
                    at = format_args!("{at:#x}"),
                    len,
                    read_by_submission = newest,
                    card_ran = ran,
                    behind,
                    "own heap check: a buffer is made in room whose earlier buffer a submission NOT YET RUN reads (the room came back too early)"
                );
            }
        }
        _ => {
            ROOMS[3].fetch_add(1, Relaxed);
        }
    }
}

/// The title frees the pool buffer at `at`.
pub(crate) fn freed(at: u64) {
    if !on() {
        return;
    }
    let ran = RAN.load(Relaxed);
    let Some(read) = with(|s| s.book.freed(at)) else {
        return;
    };
    let inside = matches!(window(read, ran), Window::Inside(_));
    ROOMS[usize::from(!inside)].fetch_add(1, Relaxed);
}

/// The title locks `[at, at + len)` to write it; `kind` is its lock record's
/// (2: the rotating lock).
pub(crate) fn locked(at: u64, len: u64, kind: u8) {
    if !on() || !crate::cardua::inside(at, len) {
        return;
    }
    let ran = RAN.load(Relaxed);
    // (The cells come in pairs: the rotating lock's first, the plain one's second.)
    let which = usize::from(kind != 2);
    let found = with(|s| {
        let (start, stamp) = s.book.holding(at)?;
        let w = window(stamp.read, ran);
        if let Window::Inside(behind) = w {
            let e = s.locked.entry(start).or_insert((0, stamp.len, kind, 0));
            e.0 += 1;
            e.3 = e.3.max(behind);
        }
        Some((start, stamp, w))
    });
    let Some((start, stamp, w)) = found else {
        return;
    };
    // (A buffer shaders may write: the same three places again, by the lock's
    // kind. The title may lock it to read what the card wrote.)
    if stamp.card {
        let place = match w {
            Window::Inside(_) => 0,
            Window::Behind => 3,
            Window::NeverRead => 6,
        };
        CARD_LOCKS[place + lock_kind(kind)].fetch_add(1, Relaxed);
    }
    match w {
        Window::Inside(behind) => {
            LOCKS[which].fetch_add(1, Relaxed);
            portline::add(Fig::HeapWindowLocks, 1);
            if SAID[0].fetch_add(1, Relaxed) < 32 {
                tracing::warn!(
                    at = format_args!("{at:#x}"),
                    len,
                    lock = if kind == 2 { "rotating" } else { "plain" },
                    buffer = format_args!("{start:#x}+{:#x}", stamp.len),
                    read_by_submission = stamp.read,
                    card_ran = ran,
                    behind,
                    row = name_of(start),
                    "own heap check: the title locks a pool buffer that a submission NOT YET RUN on the card reads"
                );
            }
        }
        Window::Behind => {
            LOCKS[2 + which].fetch_add(1, Relaxed);
        }
        Window::NeverRead => {
            LOCKS[4 + which].fetch_add(1, Relaxed);
        }
    }
}

/// A list reads `[address, address + len)` of the pool in place: noted until
/// its submission, by the list's `key`.
pub(crate) fn read_by(key: usize, address: u64, len: u64) {
    if !on() {
        return;
    }
    NOTED[0].fetch_add(1, Relaxed);
    with(|s| {
        let mine = s.reads.entry(key).or_default();
        if mine.len() < 1 << 16 {
            mine.push((address, len));
        }
    });
}

/// The submission being prepared reads `[address, address + len)` of the pool
/// (a fill, a title copy out of it).
pub(crate) fn read_now(address: u64, _len: u64) {
    if !on() {
        return;
    }
    let number = PREPARING.load(Relaxed);
    NOTED[0].fetch_add(1, Relaxed);
    if !with(|s| s.book.read(address, number)) {
        NOTED[1].fetch_add(1, Relaxed);
    }
}

/// A title copy of the submission being prepared writes `[dst, dst + len)` of
/// the pool on the card.
pub(crate) fn copied_into(dst: u64, len: u64) {
    if !on() {
        return;
    }
    let number = PREPARING.load(Relaxed);
    with(|s| {
        s.copies.push_back(Copied { dst, len, number });
        while s.copies.len() > COPIES_KEPT {
            s.copies.pop_front();
        }
    });
}

/// Reads `n` bytes of the pool at `at` on the processor, through the bus.
///
/// # Safety
/// `[at, at + n)` lies in the pool's mapping (which stands for good).
unsafe fn take(at: u64, n: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; n];
    // SAFETY: the caller's; the destination is the vector's own.
    unsafe { std::ptr::copy_nonoverlapping(at as usize as *const u8, bytes.as_mut_ptr(), n) };
    BUS[0].fetch_add(1, Relaxed);
    BUS[1].fetch_add(n as u64, Relaxed);
    bytes
}

/// A fill of the submission being prepared is done by the card out of the
/// pool's `[src, src + len)` into `room` (mapped at `data`): one in so many
/// is taken now, as the submitting thread would have read it, to be compared
/// with what the card puts.
pub(crate) fn fill_noted(src: u64, len: usize, data: usize, room: &ID3D12Resource) {
    if !sampled(0) || len == 0 || !crate::cardua::inside(src, len as u64) {
        return;
    }
    // (A buffer shaders may write is not compared: [`Stamp::card`].)
    if with(|s| s.book.holding(src).is_some_and(|(_, stamp)| stamp.card)) {
        CARD_SKIPPED[0].fetch_add(1, Relaxed);
        return;
    }
    let n = len.min(MOST_FILL);
    // SAFETY: inside the pool, asked above.
    let snap = unsafe { take(src, n) };
    let (number, ran_then) = (PREPARING.load(Relaxed), RAN.load(Relaxed));
    with(|s| {
        s.compares.push_back(Compare { number, again: data, src, snap, fill: true, ran_then, took: Instant::now(), _keep: Some(room.clone()) });
    });
}

/// The lists with these keys are submitted now, as the submission being
/// prepared: what they read of the pool in place is stamped with it, and one
/// range in so many is taken to be compared.
pub(crate) fn submitting(keys: impl Iterator<Item = usize>) {
    if !on() {
        return;
    }
    let (number, ran_then) = (PREPARING.load(Relaxed), RAN.load(Relaxed));
    let (_, hi) = crate::cardua::span();
    let reads: Vec<(u64, u64)> = with(|s| keys.filter_map(|k| s.reads.remove(&k)).flatten().collect());
    if reads.is_empty() {
        return;
    }
    let mut wanted: Vec<(u64, usize)> = Vec::new();
    with(|s| {
        for &(address, len) in &reads {
            if !s.book.read(address, number) {
                NOTED[1].fetch_add(1, Relaxed);
                continue;
            }
            if sampled(1)
                && let Some((start, stamp)) = s.book.holding(address)
            {
                // (A buffer shaders may write is not compared: [`Stamp::card`].)
                if stamp.card {
                    CARD_SKIPPED[1].fetch_add(1, Relaxed);
                    continue;
                }
                // (An ask without a length runs to the buffer's end.)
                let left = (start + stamp.len).saturating_sub(address).min(hi.saturating_sub(address));
                let asked = if len > 1 { len.min(left) } else { left };
                let n = asked.min(MOST_COMPARED);
                if n != 0 {
                    wanted.push((address, n as usize));
                }
            }
        }
    });
    // (The reads of card memory outside the lock.)
    let taken: Vec<Compare> = wanted
        .into_iter()
        .map(|(address, n)| {
            // SAFETY: inside a buffer of the pool, cut to the pool's end.
            let snap = unsafe { take(address, n) };
            Compare { number, again: address as usize, src: address, snap, fill: false, ran_then, took: Instant::now(), _keep: None }
        })
        .collect();
    if !taken.is_empty() {
        with(|s| s.compares.extend(taken));
    }
}

/// The card has run submission `number` (and every one before it); no fence
/// behind it is told yet.
pub(crate) fn ran(number: u64) {
    if !on() {
        return;
    }
    RAN.fetch_max(number, Relaxed);
    let frame = crate::frame::current();
    let (lags, due): (Vec<(Instant, u64)>, Vec<(Compare, bool)>) = with(|s| {
        let mut lags = Vec::new();
        while s.prepared.front().is_some_and(|p| p.0 <= number) {
            if let Some((_, at, then)) = s.prepared.pop_front() {
                lags.push((at, then));
            }
        }
        let mut due = Vec::new();
        while s.compares.front().is_some_and(|c| c.number <= number) {
            if let Some(c) = s.compares.pop_front() {
                let copied = copied_between(&s.copies, c.src, c.snap.len() as u64, c.ran_then, c.number);
                due.push((c, copied));
            }
        }
        (lags, due)
    });
    for (at, then) in lags {
        let us = at.elapsed().as_micros() as u64;
        LAG[frame.saturating_sub(then).min(3) as usize].fetch_add(1, Relaxed);
        LAG[4].fetch_add(us, Relaxed);
        LAG[5].fetch_max(us, Relaxed);
    }
    for (c, copied) in due {
        let k = if c.fill { 0 } else { 4 };
        if copied {
            COMPARED[k + 3].fetch_add(1, Relaxed);
            continue;
        }
        let now = if c.fill {
            // (The room is a buffer of a list's; read guarded, should it be gone.)
            let mut now = vec![0u8; c.snap.len()];
            if !crate::host::read_into(c.again as *const u8, &mut now) {
                COMPARED[k + 3].fetch_add(1, Relaxed);
                continue;
            }
            BUS[0].fetch_add(1, Relaxed);
            BUS[1].fetch_add(now.len() as u64, Relaxed);
            now
        } else {
            // SAFETY: the same range of the pool the snapshot was taken from.
            unsafe { take(c.src, c.snap.len()) }
        };
        COMPARED[k].fetch_add(1, Relaxed);
        portline::add(Fig::HeapCompared, 1);
        let differing = c.snap.iter().zip(&now).filter(|(a, b)| a != b).count();
        if differing == 0 {
            continue;
        }
        COMPARED[k + 1].fetch_add(1, Relaxed);
        COMPARED[k + 2].fetch_add(differing as u64, Relaxed);
        portline::add(Fig::HeapDiffering, 1);
        if SAID[2].fetch_add(1, Relaxed) < 48 {
            let first = c.snap.iter().zip(&now).position(|(a, b)| a != b).unwrap_or(0);
            let (buffer, read) = with(|s| s.book.holding(c.src).map_or((0, 0), |(start, stamp)| (start, stamp.read)));
            tracing::warn!(
                what = if c.fill { "a constant fill" } else { "a range a list reads in place" },
                at = format_args!("{:#x}", c.src),
                compared = c.snap.len(),
                differing,
                first_at = first,
                was = format_args!("{:02x?}", &c.snap[first..(first + 8).min(c.snap.len())]),
                is = format_args!("{:02x?}", &now[first..(first + 8).min(now.len())]),
                submission = c.number,
                ms = format_args!("{:.1}", c.took.elapsed().as_secs_f64() * 1e3),
                buffer = format_args!("{buffer:#x}"),
                buffer_read_by = read,
                row = name_of(c.src),
                "own heap check: the pool's bytes CHANGED between a submission's preparation and the card running it, with no card copy into them (a write of the title's processor that no fence ordered)"
            );
        }
    }
}

/// For the frame-rate line.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let f = frames.max(1e-9);
    let drain = |cells: &[AtomicU64]| -> Vec<u64> { cells.iter().map(|c| c.swap(0, Relaxed)).collect() };
    let (locks, rooms, lag, compared, bus, noted) = (drain(&LOCKS), drain(&ROOMS), drain(&LAG), drain(&COMPARED), drain(&BUS), drain(&NOTED));
    let per = |n: u64| n as f64 / f;
    let ran: u64 = lag[..4].iter().sum();
    let mut worst: Vec<(u64, (u64, u64, u8, u64))> = with(|s| s.locked.drain().collect());
    worst.sort_by_key(|&(_, (n, ..))| std::cmp::Reverse(n));
    let worst: Vec<String> = worst
        .iter()
        .take(4)
        .map(|&(start, (n, len, kind, behind))| format!("{start:#x}+{len:#x} {n} locks ({}), up to {behind} submissions behind, {}", if kind == 2 { "rotating" } else { "plain" }, name_of(start)))
        .collect();
    tracing::info!(
        "own heap check (VICTORY_OWN_HEAP_CHECK={}): submissions the card ran with the title 0 / 1 / 2 / 3 or more frames further on than at their preparation: {} / {} / {} / {}, {:.1} ms a submission, {:.1} ms the most; \
         locks of pool buffers per frame IN THE WINDOW (a submission that read the buffer had not run): {:.2} rotating, {:.2} plain; behind it {:.1} and {:.1}; of buffers never read {:.1} and {:.1}; \
         frees in the window {:.2}, other {:.2}; rooms taken again IN THE WINDOW {:.2} (to be 0), other {:.2}; \
         fills compared {:.1}, DIFFERING {:.2} ({} bytes), not comparable {:.2}; ranges read in place compared {:.1}, DIFFERING {:.2} ({} bytes), not comparable {:.2}; \
         the check's reads through the bus {:.1} ({:.1} KB); ranges noted {:.0}, in no known buffer {:.1}; most locked in the window: [{}]",
        level(),
        lag[0],
        lag[1],
        lag[2],
        lag[3],
        if ran == 0 { 0.0 } else { lag[4] as f64 / 1e3 / ran as f64 },
        lag[5] as f64 / 1e3,
        per(locks[0]),
        per(locks[1]),
        per(locks[2]),
        per(locks[3]),
        per(locks[4]),
        per(locks[5]),
        per(rooms[0]),
        per(rooms[1]),
        per(rooms[2]),
        per(rooms[3]),
        per(compared[0]),
        per(compared[1]),
        compared[2],
        per(compared[3]),
        per(compared[4]),
        per(compared[5]),
        compared[6],
        per(compared[7]),
        per(bus[0]),
        per(bus[1]) / 1024.0,
        per(noted[0]),
        per(noted[1]),
        worst.join("; "),
    );
    // The pool's buffers shaders may write, once there is one: their locks are in
    // the figures above too (the plain lock's column holds the read-back lock's).
    let made = CARD_MADE.load(Relaxed);
    if made == 0 {
        return;
    }
    let (card, skipped) = (drain(&CARD_LOCKS), drain(&CARD_SKIPPED));
    tracing::info!(
        "own heap check, pool buffers shaders may write (VICTORY_CARD_UA, VICTORY_CARD_UA_HEAP; {made} made since the start): locks per frame by the read-back lock / the rotating lock / any other, \
         IN THE WINDOW (a submission that uses the buffer had not run; a read-back lock there reads bytes the card has yet to write): {:.2} / {:.2} / {:.2}; behind it {:.2} / {:.2} / {:.2}; of buffers no list used yet {:.2} / {:.2} / {:.2}; \
         left out of the compare (the card writes between the two moments): fills {:.2}, ranges read in place {:.2}",
        per(card[0]),
        per(card[1]),
        per(card[2]),
        per(card[3]),
        per(card[4]),
        per(card[5]),
        per(card[6]),
        per(card[7]),
        per(card[8]),
        per(skipped[0]),
        per(skipped[1]),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_level_reads() {
        assert_eq!(parse_level(""), Some(0));
        assert_eq!(parse_level("0"), Some(0));
        assert_eq!(parse_level(" 1 "), Some(1));
        assert_eq!(parse_level("8"), Some(8));
        assert_eq!(parse_level("check"), None);
        assert_eq!(parse_level("-1"), None);
    }

    #[test]
    fn a_write_is_in_the_window_while_a_reader_has_not_run() {
        assert_eq!(window(0, 100), Window::NeverRead);
        assert_eq!(window(100, 100), Window::Behind, "the card has run its newest reader");
        assert_eq!(window(90, 100), Window::Behind);
        assert_eq!(window(103, 100), Window::Inside(3));
    }

    #[test]
    fn a_buffer_keeps_its_newest_reader_until_its_room_is_taken_again() {
        let mut book = Book::default();
        assert_eq!(book.made(0x1000, 0x300), 0);
        assert_eq!(book.made(0x1400, 0x100), 0);
        assert!(book.read(0x1000, 7));
        assert!(book.read(0x12ff, 9), "any byte of it");
        assert!(book.read(0x1080, 8), "an older reader does not take the stamp back");
        assert!(!book.read(0x1300, 9), "between two buffers: no buffer");
        assert!(!book.read(0xfff, 9));
        assert_eq!(book.holding(0x1200), Some((0x1000, Stamp { len: 0x300, read: 9, freed: false, card: false })));
        assert_eq!(book.holding(0x1400).map(|(s, st)| (s, st.read)), Some((0x1400, 0)));
        // Freed: the stamp stays, for whoever is given the room.
        assert_eq!(book.freed(0x1000), Some(9));
        assert_eq!(book.freed(0x1001), None, "not a buffer's start");
        // A smaller buffer in the room's first part is told the old reader, and so is the
        // next one, in what is left of the room.
        assert_eq!(book.made(0x1000, 0x100), 9);
        assert_eq!(book.holding(0x1000), Some((0x1000, Stamp { len: 0x100, read: 0, freed: false, card: false })));
        assert_eq!(book.holding(0x1100), Some((0x1100, Stamp { len: 0x200, read: 9, freed: true, card: false })));
        assert_eq!(book.made(0x1100, 0x200), 9);
        // And a third there is told the reader of the one just before it only.
        assert!(book.read(0x1100, 12));
        assert_eq!(book.freed(0x1100), Some(12));
        assert_eq!(book.made(0x1100, 0x200), 12);
        // A buffer over the tail of one and the head of another.
        let mut book = Book::default();
        book.made(0x2000, 0x200);
        book.made(0x2200, 0x200);
        book.read(0x2000, 3);
        book.read(0x2200, 5);
        book.freed(0x2000);
        book.freed(0x2200);
        assert_eq!(book.made(0x2100, 0x200), 5, "the newest reader of both");
        assert_eq!(book.holding(0x2000).map(|(s, st)| (s, st.len, st.read)), Some((0x2000, 0x100, 3)));
        assert_eq!(book.holding(0x2300).map(|(s, st)| (s, st.len, st.read)), Some((0x2300, 0x100, 5)));
    }

    #[test]
    fn a_buffer_shaders_may_write_is_marked_until_its_room_is_taken_again() {
        let mut book = Book::default();
        book.made(0x1000, 0x400);
        book.made(0x2000, 0x100);
        book.card_writes(0x1000);
        // (Only a buffer's start marks it.)
        book.card_writes(0x2010);
        assert!(book.holding(0x13ff).is_some_and(|(_, s)| s.card));
        assert!(book.holding(0x2000).is_some_and(|(_, s)| !s.card));
        // Read and freed, it stays marked; a buffer made in part of its room is not, and
        // what is left of the room keeps the mark with the reader.
        assert!(book.read(0x1200, 4));
        assert_eq!(book.freed(0x1000), Some(4));
        assert_eq!(book.made(0x1000, 0x100), 4);
        assert_eq!(book.holding(0x1000), Some((0x1000, Stamp { len: 0x100, read: 0, freed: false, card: false })));
        assert_eq!(book.holding(0x1100), Some((0x1100, Stamp { len: 0x300, read: 4, freed: true, card: true })));
    }

    #[test]
    fn a_lock_records_kind_picks_its_cell() {
        assert_eq!(lock_kind(1), 0, "the read-back lock");
        assert_eq!(lock_kind(2), 1, "the rotating lock");
        assert_eq!(lock_kind(0), 2);
        assert_eq!(lock_kind(7), 2);
    }

    #[test]
    fn a_card_copy_between_the_two_moments_makes_a_compare_worthless() {
        let mut copies = VecDeque::new();
        copies.push_back(Copied { dst: 0x1000, len: 0x100, number: 12 });
        // Taken with the card at 10, for submission 14: copy 12 runs in between.
        assert!(copied_between(&copies, 0x1080, 0x40, 10, 14));
        assert!(copied_between(&copies, 0x0ff0, 0x20, 10, 14), "any byte in common");
        assert!(!copied_between(&copies, 0x1100, 0x40, 10, 14), "behind it");
        assert!(!copied_between(&copies, 0x1080, 0x40, 12, 14), "the card had run the copy when the bytes were taken");
        assert!(!copied_between(&copies, 0x1080, 0x40, 10, 11), "the copy is of a later submission");
        assert!(copied_between(&copies, 0x1080, 0x40, 10, 12), "of the same submission");
    }
}
