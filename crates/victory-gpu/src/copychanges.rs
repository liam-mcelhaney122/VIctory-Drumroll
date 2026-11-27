//! Diagnostics: which host copies of title memory change, and which never do
//! (`VICTORY_COPY_CHANGES=1`, or a path to write every copy's row to as
//! `<path>.<n>.tsv`; builds with diagnostics; off unless set).
//!
//! A console title writes into memory the card also sees and tells nobody, so
//! every frame the layer asks, for every copy a draw reads, whether its
//! memory was written (`crate::watch`), and takes what was. This says who that
//! is spent on: for `VICTORY_COPY_CHANGES_FRAMES` frames (60 unless given)
//! from each of the times `VICTORY_COPY_CHANGES_AT` gives (seconds after the
//! first present, `190` unless given; several with commas), per host copy:
//!
//! - the frames it was refreshed in and its refreshes (visits: a refresh
//!   answered with nothing asked counts, `Shadow::nothing_new`), and their
//!   time (summed over the threads that refresh);
//! - the frames in which pages of it were written since the copy took them,
//!   and their bytes ("written": what the watch says, and what a seal of the
//!   copy would fault on); bytes taken for the first time are not a change;
//! - of those bytes, the ones that differed from what the copy held
//!   ("differed": a write of the same value is written and does not differ);
//!   for memory nothing watches, which is taken whole at every refresh, the
//!   bytes that differed are all that is known;
//! - what asking for it cost: the submissions' askings that held its range
//!   and the bytes of it, and the kernel askings its own refreshes made;
//! - what it is: a title buffer or a window outside buffers, watched, guarded
//!   (view memory) or not watched, in the card's memory, written by shaders.
//!
//! At the window's end a summary is logged: copies, megabytes and refreshes
//! of those that were never written, written in under one frame in ten, in
//! more, and in every frame they were refreshed in; the same by what
//! differed; the costliest of each end; and how many copies share a 4 KiB
//! page with another (what a seal of whole copies has to mind).
//!
//! While a window is on each visit takes a lock of sixteen and, for bytes
//! taken again, reads them twice (once to compare): the frame is slower by
//! that, and the times here are of this build with the record on.
#![cfg(feature = "diagnostics")]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// What a copy is, a bit each: a window outside buffers, in the card's
/// memory, written by shaders, in place.
pub(crate) const WINDOW: u8 = 1;
pub(crate) const CARD: u8 = 2;
pub(crate) const SHADERS: u8 = 4;
pub(crate) const IN_PLACE: u8 = 8;
/// How its memory is watched, in the two bits above: not known yet, by the
/// write watch, not at all, by guards (view memory).
pub(crate) const WATCH_SHIFT: u8 = 4;

/// What is kept of a copy over a window.
#[derive(Default, Clone, Debug, PartialEq)]
pub(crate) struct Rec {
    pub(crate) id: u64,
    pub(crate) start: usize,
    pub(crate) len: usize,
    pub(crate) kind: u8,
    /// The hull of what was refreshed.
    pub(crate) lo: usize,
    pub(crate) hi: usize,
    /// Visits, those of them answered with nothing asked, and those answered
    /// by a seal (`crate::seal`).
    pub(crate) refreshes: u64,
    pub(crate) known: u64,
    pub(crate) sealed: u64,
    /// Frames with a visit, with bytes written, with bytes that differed; and
    /// the frame (plus one) each was last counted in.
    pub(crate) frames: u64,
    pub(crate) written_frames: u64,
    pub(crate) differed_frames: u64,
    last: [u64; 3],
    /// Bytes taken again because their pages were written, bytes of them that
    /// differed, bytes taken for the first time.
    pub(crate) written: u64,
    pub(crate) differed: u64,
    pub(crate) first: u64,
    /// Nanoseconds in its refreshes; and nanoseconds (summed over the
    /// threads of a long refresh, so it can be more) that this record spent
    /// comparing what was taken with what the copy held.
    pub(crate) ns: u64,
    pub(crate) comparing: u64,
    /// Kernel askings its refreshes made, and the KiB they walked.
    pub(crate) own_asks: u64,
    pub(crate) own_kib: u64,
    /// Submissions whose asking held its range, and the bytes of it; the
    /// submission and the range being gathered.
    pub(crate) ahead_asks: u64,
    pub(crate) ahead_bytes: u64,
    asking: (u64, usize, usize),
    /// Of the bytes that differed (`crate::port_locks`, the lock census):
    /// those in a range the title unlocked since the copy was last looked at,
    /// in one it unlocked in the three frames before, in a resource mapped
    /// in the last two frames, in one mapped for longer.
    pub(crate) under: [u64; 4],
    /// The refreshes' census: refreshes that were looked at (not answered
    /// with nothing asked), those of them that found bytes written or
    /// differing, those that took bytes for the first time, and their
    /// nanoseconds; the looked-at ones by the seal's bar the copy met then
    /// ([`BARS`]).
    pub(crate) looked: u64,
    pub(crate) found: u64,
    pub(crate) firsts: u64,
    pub(crate) looked_ns: u64,
    pub(crate) bars: [u64; BARS.len()],
    /// The title's buffer object at the copy's start (`crate::port_classes`):
    /// its way of making, its class, its start and length ("" if none).
    pub(crate) way: String,
    pub(crate) class: &'static str,
    pub(crate) buffer: (u64, u64),
}

/// Why a copy was not sealed when a refresh of it was looked at
/// (`Shadow::seal_bar`).
pub(crate) const BARS: [&str; 10] = [
    "sealed",
    "could be (not quiet long enough)",
    "in place",
    "not watched",
    "guarded",
    "watch not known",
    "sent as changes only",
    "a window, windows left alone",
    "shader writes wait to be landed",
    "more refreshed than a seal holds",
];

/// The refreshes' census of a big copy (`VICTORY_COPY_CHANGES` windows), by
/// the MiB its refreshes begin in.
#[derive(Default, Clone, Debug)]
pub(crate) struct Sub {
    pub(crate) refreshes: u64,
    pub(crate) known: u64,
    pub(crate) looked: u64,
    pub(crate) found: u64,
    pub(crate) written: u64,
    pub(crate) differed: u64,
    pub(crate) ns: u64,
    pub(crate) bytes: u64,
}

/// Copies at least this long get [`Sub`]s.
const BIG: usize = 16 << 20;
static SUBS: Mutex<Option<HashMap<(u64, u64), Sub>>> = Mutex::new(None);

fn sub(copy: &crate::shadow::Shadow, from: usize, to: usize, f: impl FnOnce(&mut Sub)) {
    let (start, len) = copy.span();
    if (len as usize) < BIG {
        return;
    }
    let mut subs = SUBS.lock().unwrap_or_else(|e| e.into_inner());
    let s = subs.get_or_insert_with(HashMap::new).entry((start, (from as u64).saturating_sub(start) >> 20)).or_default();
    s.refreshes += 1;
    s.bytes += to.saturating_sub(from) as u64;
    f(s);
}

impl Rec {
    fn watch(&self) -> u8 {
        self.kind >> WATCH_SHIFT & 3
    }

    /// Whether nothing watches its memory: every refresh takes all of it.
    fn unwatched(&self) -> bool {
        self.watch() == 2
    }

    /// The frames that count as changed for the classes: by what was written,
    /// or for memory nothing watches by what differed.
    fn changed_frames(&self, by_differed: bool) -> u64 {
        if by_differed || self.unwatched() { self.differed_frames } else { self.written_frames }
    }

    fn close_asking(&mut self) {
        let (submission, from, to) = std::mem::take(&mut self.asking);
        if submission != 0 {
            self.ahead_asks += 1;
            self.ahead_bytes += (to - from) as u64;
        }
    }
}

const SHARDS: usize = 16;
static RECS: [Mutex<Option<HashMap<u64, Rec>>>; SHARDS] = [const { Mutex::new(None) }; SHARDS];

/// Whether a window is on.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// The frame of the window (from 1).
static FRAME: AtomicU64 = AtomicU64::new(0);

/// Whether refreshes are noted now.
#[inline]
pub(crate) fn on() -> bool {
    ACTIVE.load(Relaxed)
}

fn with<R>(copy: &crate::shadow::Shadow, f: impl FnOnce(&mut Rec, u64) -> R) -> R {
    let id = copy.id();
    let mut recs = RECS[id as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner());
    let rec = recs.get_or_insert_with(HashMap::new).entry(id).or_insert_with(|| {
        let (start, len) = copy.span();
        let (way, class, buffer) = match crate::port_classes::way_at(start) {
            Some((way, class, at, n)) => (way, class, (at, n)),
            None => (String::new(), "", (0, 0)),
        };
        Rec { id, start: start as usize, len: len as usize, lo: usize::MAX, way, class, buffer, ..Rec::default() }
    });
    // (What it is may change: shaders are declared to write it, the watch is
    // found out.)
    rec.kind = copy.kind_bits();
    f(rec, FRAME.load(Relaxed))
}

fn visit(rec: &mut Rec, frame: u64, from: usize, to: usize) {
    rec.refreshes += 1;
    (rec.lo, rec.hi) = (rec.lo.min(from), rec.hi.max(to));
    if rec.last[0] != frame + 1 {
        rec.last[0] = frame + 1;
        rec.frames += 1;
    }
}

/// A refresh of `[from, to)` of `copy` was answered with nothing asked;
/// `sealed`: by its seal.
pub(crate) fn nothing_new(copy: &crate::shadow::Shadow, from: usize, to: usize, sealed: bool, ns: u64) {
    let kind = with(copy, |rec, frame| {
        visit(rec, frame, from, to);
        rec.ns += ns;
        if sealed {
            rec.sealed += 1;
        } else {
            rec.known += 1;
        }
        rec.kind
    });
    sub(copy, from, to, |s| {
        s.known += 1;
        s.ns += ns;
    });
    // By the title buffer the range lies in (`crate::port_classes`).
    crate::port_classes::census(from, to, kind & WINDOW != 0, crate::port_classes::Seen { known: !sealed, sealed, shaders: kind & SHADERS != 0, ns, ..Default::default() });
}

/// A refresh of `[from, to)` of `copy` was answered by the class of the
/// title buffers there (`crate::port_classes`): a visit known to copy
/// nothing.
pub(crate) fn classed(copy: &crate::shadow::Shadow, from: usize, to: usize) {
    let kind = with(copy, |rec, frame| {
        visit(rec, frame, from, to);
        rec.known += 1;
        rec.kind
    });
    crate::port_classes::census(from, to, kind & WINDOW != 0, crate::port_classes::Seen { classed: true, shaders: kind & SHADERS != 0, ..Default::default() });
}

/// What a refresh found, for [`refreshed`].
#[derive(Default, Clone, Copy, Debug)]
pub(crate) struct Found {
    /// Bytes taken again because their pages were written.
    pub(crate) written: u64,
    /// Of them (or, of memory nothing watches, of all taken), those that
    /// differed from what the copy held.
    pub(crate) differed: u64,
    /// Bytes taken for the first time.
    pub(crate) first: u64,
    pub(crate) ns: u64,
    /// Nanoseconds the record spent finding `differed` (all threads).
    pub(crate) comparing: u64,
    /// Kernel askings the refresh made, and the KiB they walked.
    pub(crate) asks: (u64, u64),
    /// Of `differed`, by what the title's locks said of the bytes
    /// ([`Rec::under`]).
    pub(crate) under: [u64; 4],
}

/// A refresh of `[from, to)` of `copy` was done.
pub(crate) fn refreshed(copy: &crate::shadow::Shadow, from: usize, to: usize, found: Found) {
    let kind = copy.kind_bits();
    let bar = copy.seal_bar() as usize;
    let any = found.written != 0 || found.differed != 0;
    sub(copy, from, to, |s| {
        s.looked += 1;
        s.found += u64::from(any);
        s.written += found.written;
        s.differed += found.differed;
        s.ns += found.ns;
    });
    crate::port_classes::census(
        from,
        to,
        kind & WINDOW != 0,
        crate::port_classes::Seen { shaders: kind & SHADERS != 0, ns: found.ns, written: found.written, differed: found.differed, first: found.first, ..Default::default() },
    );
    with(copy, |rec, frame| {
        visit(rec, frame, from, to);
        rec.ns += found.ns;
        rec.comparing += found.comparing;
        rec.written += found.written;
        rec.differed += found.differed;
        rec.first += found.first;
        rec.own_asks += found.asks.0;
        rec.own_kib += found.asks.1;
        rec.looked += 1;
        rec.found += u64::from(any);
        rec.firsts += u64::from(found.first != 0);
        rec.looked_ns += found.ns;
        rec.bars[bar.min(BARS.len() - 1)] += 1;
        for (to, from) in rec.under.iter_mut().zip(found.under) {
            *to += from;
        }
        // (Memory nothing watches is taken whole: that is not a write.)
        if found.written != 0 && !rec.unwatched() && rec.last[1] != frame + 1 {
            rec.last[1] = frame + 1;
            rec.written_frames += 1;
        }
        if found.differed != 0 && rec.last[2] != frame + 1 {
            rec.last[2] = frame + 1;
            rec.differed_frames += 1;
        }
    });
}

/// Submission `submission`'s asking holds `[from, to)` of `copy` (told once
/// for each refresh the submission's lists name).
pub(crate) fn asked(copy: &crate::shadow::Shadow, from: usize, to: usize, submission: u64) {
    crate::port_classes::census_asked(from, to, copy.kind_bits() & WINDOW != 0);
    with(copy, |rec, _| {
        if rec.asking.0 == submission {
            rec.asking = (submission, rec.asking.1.min(from), rec.asking.2.max(to));
        } else {
            rec.close_asking();
            rec.asking = (submission, from, to);
        }
    });
}

/// How often a copy is written, of the frames it was refreshed in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Class {
    Never = 0,
    /// In under one frame in ten.
    Rarely = 1,
    Often = 2,
    /// In every frame it was refreshed in (at least two).
    Always = 3,
}

pub(crate) const CLASSES: [(Class, &str); 4] = [
    (Class::Never, "never"),
    (Class::Rarely, "in under one frame in ten"),
    (Class::Often, "in more, not in all"),
    (Class::Always, "in every frame"),
];

pub(crate) fn class_of(changed: u64, frames: u64) -> Class {
    match (changed, frames) {
        (0, _) => Class::Never,
        (c, f) if c >= f && f >= 2 => Class::Always,
        (c, f) if c * 10 < f => Class::Rarely,
        _ => Class::Often,
    }
}

/// The sum of a class.
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sum {
    pub(crate) copies: u64,
    /// Bytes of the copies, and of what was refreshed of them (the hulls).
    pub(crate) bytes: u64,
    pub(crate) hull: u64,
    pub(crate) refreshes: u64,
    pub(crate) known: u64,
    pub(crate) sealed: u64,
    pub(crate) written: u64,
    pub(crate) differed: u64,
    pub(crate) ns: u64,
    pub(crate) comparing: u64,
    pub(crate) ahead_asks: u64,
    pub(crate) ahead_bytes: u64,
    pub(crate) own_asks: u64,
    pub(crate) own_kib: u64,
    pub(crate) under: [u64; 4],
}

impl Sum {
    fn add(&mut self, r: &Rec) {
        self.copies += 1;
        self.bytes += r.len as u64;
        self.hull += r.hi.saturating_sub(r.lo) as u64;
        self.refreshes += r.refreshes;
        self.known += r.known;
        self.sealed += r.sealed;
        self.written += r.written;
        self.differed += r.differed;
        self.ns += r.ns;
        self.comparing += r.comparing;
        self.ahead_asks += r.ahead_asks;
        self.ahead_bytes += r.ahead_bytes;
        self.own_asks += r.own_asks;
        self.own_kib += r.own_kib;
        for (to, from) in self.under.iter_mut().zip(r.under) {
            *to += from;
        }
    }
}

/// What a window's records say.
#[derive(Default, Debug)]
pub(crate) struct Summary {
    /// By [`Class`], of what was written; and of what differed.
    pub(crate) written: [Sum; 4],
    pub(crate) differed: [Sum; 4],
    /// Of the copies never written: title buffers, windows outside buffers;
    /// under the write watch, guarded, not watched; written by shaders.
    pub(crate) never: [Sum; 6],
    /// Copies of which a 4 KiB page of the refreshed range holds bytes of
    /// another copy's refreshed range too; those of them never written; and
    /// copies that lie inside another.
    pub(crate) shared: [u64; 3],
    /// Copies refreshed in one frame of the window only.
    pub(crate) once: u64,
}

/// The summary of `recs` (those that were refreshed).
pub(crate) fn summarize(recs: &[Rec]) -> Summary {
    let mut s = Summary::default();
    for r in recs.iter().filter(|r| r.refreshes != 0) {
        s.written[class_of(r.changed_frames(false), r.frames) as usize].add(r);
        s.differed[class_of(r.changed_frames(true), r.frames) as usize].add(r);
        if r.frames == 1 {
            s.once += 1;
        }
        if class_of(r.changed_frames(false), r.frames) == Class::Never {
            s.never[usize::from(r.kind & WINDOW != 0)].add(r);
            s.never[match r.watch() {
                3 => 3,
                2 => 4,
                _ => 2,
            }]
            .add(r);
            if r.kind & SHADERS != 0 {
                s.never[5].add(r);
            }
        }
    }
    // Shared pages: by the pages of the refreshed ranges, in order of start.
    const PAGE: usize = 4096;
    let mut hulls: Vec<(usize, usize, bool, usize, usize)> = recs
        .iter()
        .filter(|r| r.refreshes != 0 && r.lo < r.hi)
        .map(|r| (r.lo / PAGE, r.hi.div_ceil(PAGE), class_of(r.changed_frames(false), r.frames) == Class::Never, r.lo, r.hi))
        .collect();
    hulls.sort_unstable();
    // The furthest page reached by the hulls before each, and by which.
    let mut shares = vec![false; hulls.len()];
    let mut reach: Option<(usize, usize)> = None;
    for i in 0..hulls.len() {
        let (first, last, _, lo, hi) = hulls[i];
        if let Some((end, by)) = reach
            && end > first
        {
            shares[i] = true;
            shares[by] = true;
            let (_, _, _, by_lo, by_hi) = hulls[by];
            if by_lo <= lo && hi <= by_hi {
                s.shared[2] += 1;
            }
        }
        if reach.is_none_or(|(end, _)| last > end) {
            reach = Some((last, i));
        }
    }
    // (A hull that reaches past the next one's start shares with it; one in
    // the middle of three is found by the one before it.)
    for i in 1..hulls.len() {
        if hulls[i - 1].1 > hulls[i].0 {
            shares[i - 1] = true;
            shares[i] = true;
        }
    }
    for (i, shared) in shares.iter().enumerate() {
        if *shared {
            s.shared[0] += 1;
            s.shared[1] += u64::from(hulls[i].2);
        }
    }
    s
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / 1048576.0
}

fn kind_name(kind: u8) -> String {
    let mut name = String::from(if kind & WINDOW != 0 { "window" } else { "buffer" });
    name.push_str(match kind >> WATCH_SHIFT & 3 {
        1 => ", write watch",
        2 => ", not watched",
        3 => ", guarded",
        _ => ", watch not known",
    });
    if kind & CARD != 0 {
        name.push_str(", on the card");
    }
    if kind & SHADERS != 0 {
        name.push_str(", shaders write it");
    }
    if kind & IN_PLACE != 0 {
        name.push_str(", in place");
    }
    name
}

/// A class's line.
fn class_line(sum: &Sum, frames: f64) -> String {
    format!(
        "{} copies of {:.1} MB ({:.1} MB of them refreshed), {:.0} refreshes a frame ({:.0} known to copy nothing, {:.0} answered by a seal) in \
         {:.2} ms ({:.2} ms the record's own comparing, in or beside it), {:.1} KB written and {:.1} KB differing a frame; askings: {:.0} ranges of {:.1} MB in submissions' askings, {:.1} kernel \
         askings over {:.1} MB of their own, a frame",
        sum.copies,
        mb(sum.bytes),
        mb(sum.hull),
        sum.refreshes as f64 / frames,
        sum.known as f64 / frames,
        sum.sealed as f64 / frames,
        sum.ns as f64 / 1e6 / frames,
        sum.comparing as f64 / 1e6 / frames,
        sum.written as f64 / 1024.0 / frames,
        sum.differed as f64 / 1024.0 / frames,
        sum.ahead_asks as f64 / frames,
        mb(sum.ahead_bytes) / frames,
        sum.own_asks as f64 / frames,
        sum.own_kib as f64 / 1024.0 / frames,
    )
}

/// What the title's locks said of the bytes that differed, of a sum of
/// `differed` bytes (the lock census).
fn under_line(differed: u64, under: [u64; 4], frames: f64) -> String {
    let kb = |bytes: u64| bytes as f64 / 1024.0 / frames;
    format!(
        "{:.1} KB a frame differing: {:.1} in a range unlocked since the copy was last looked at, {:.1} in one unlocked in the three frames before that, {:.1} in a \
         resource mapped in the last two frames, {:.1} in one mapped for longer, {:.1} under none of them",
        kb(differed),
        kb(under[0]),
        kb(under[1]),
        kb(under[2]),
        kb(under[3]),
        kb(differed.saturating_sub(under.iter().sum())),
    )
}

/// A copy's line.
fn copy_line(r: &Rec, frames: f64) -> String {
    format!(
        "{:#x}+{:#x} ({}; refreshed {:#x}+{:#x}): in {} frames, {:.1} refreshes a frame, written in {} frames, differing in {}, {:.1} KB \
         written and {:.1} KB differing a frame, {:.3} ms a frame ({:.3} the record's comparing)",
        r.start,
        r.len,
        kind_name(r.kind),
        r.lo.min(r.hi),
        r.hi.saturating_sub(r.lo),
        r.frames,
        r.refreshes as f64 / frames,
        r.written_frames,
        r.differed_frames,
        r.written as f64 / 1024.0 / frames,
        r.differed as f64 / 1024.0 / frames,
        r.ns as f64 / 1e6 / frames,
        r.comparing as f64 / 1e6 / frames,
    )
}

/// The settings: the times, the frames, the file.
fn settings() -> Option<&'static (Vec<u64>, u64, Option<String>)> {
    static SETTINGS: OnceLock<Option<(Vec<u64>, u64, Option<String>)>> = OnceLock::new();
    SETTINGS
        .get_or_init(|| {
            let value = std::env::var("VICTORY_COPY_CHANGES").ok().filter(|v| !v.is_empty() && v != "0")?;
            let times = std::env::var("VICTORY_COPY_CHANGES_AT").unwrap_or_else(|_| "190".into());
            let times: Vec<u64> = times.split(',').filter_map(|t| t.trim().parse().ok()).collect();
            let frames = std::env::var("VICTORY_COPY_CHANGES_FRAMES").ok().and_then(|f| f.trim().parse().ok()).unwrap_or(60u64).max(2);
            tracing::warn!(at = ?times, frames, "copy changes (VICTORY_COPY_CHANGES): every refresh of a host copy is noted for the frames asked for");
            Some((times, frames, (value != "1").then_some(value)))
        })
        .as_ref()
}

/// A present ended (`crate::queue`).
pub(crate) fn frame() {
    static BEGAN: OnceLock<std::time::Instant> = OnceLock::new();
    static LEFT: AtomicU64 = AtomicU64::new(0);
    static MADE: AtomicUsize = AtomicUsize::new(0);
    let began = *BEGAN.get_or_init(std::time::Instant::now);
    let Some((times, frames, file)) = settings() else {
        return;
    };
    if on() {
        FRAME.fetch_add(1, Relaxed);
        if LEFT.fetch_sub(1, Relaxed) > 1 {
            return;
        }
        ACTIVE.store(false, Relaxed);
        let recs = take();
        let n = MADE.load(Relaxed);
        say(&recs, *frames, began.elapsed().as_secs());
        let subs = SUBS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
        say_looked(&recs, &subs, *frames);
        crate::refreshcut::say_requested(*frames);
        if let Some(file) = file {
            write(&format!("{file}.{}.tsv", n - 1), &recs);
            write_subs(&format!("{file}.{}.big.tsv", n - 1), &subs);
        }
        crate::port_locks::say(*frames, file.as_ref().map(|file| format!("{file}.{}", n - 1)).as_deref());
        crate::port_alloc::say(*frames, file.as_ref().map(|file| format!("{file}.{}", n - 1)).as_deref());
        // The same by where the title made each buffer (`crate::port_classes`).
        crate::port_classes::say_census(*frames, n - 1);
        crate::texsites::say();
        // Who writes the ones that change: `crate::writers`.
        if crate::writers::wanted() {
            crate::writers::begin(hot(&recs));
        }
    } else if times.get(MADE.load(Relaxed)).is_some_and(|&t| began.elapsed().as_secs() >= t) {
        MADE.fetch_add(1, Relaxed);
        drop(take());
        SUBS.lock().unwrap_or_else(|e| e.into_inner()).take();
        FRAME.store(0, Relaxed);
        LEFT.store(*frames, Relaxed);
        ACTIVE.store(true, Relaxed);
    }
}

/// Of `recs`, for `crate::writers`: what was refreshed of the copies under
/// the write watch that were written in one frame in ten or more, as (from,
/// to, the copy's start and length, bytes written).
pub(crate) fn hot(recs: &[Rec]) -> Vec<(usize, usize, usize, usize, u64)> {
    recs.iter()
        .filter(|r| r.refreshes != 0 && r.lo < r.hi && r.watch() == 1)
        .filter(|r| matches!(class_of(r.changed_frames(false), r.frames), Class::Often | Class::Always))
        .map(|r| (r.lo, r.hi, r.start, r.len, r.written))
        .collect()
}

/// The records, taken.
fn take() -> Vec<Rec> {
    let mut all = Vec::new();
    for shard in &RECS {
        if let Some(recs) = shard.lock().unwrap_or_else(|e| e.into_inner()).take() {
            all.extend(recs.into_values().map(|mut r| {
                r.close_asking();
                r
            }));
        }
    }
    all.sort_unstable_by_key(|r| (r.start, r.len, r.id));
    all
}

/// The window's summary, logged.
fn say(recs: &[Rec], frames: u64, at: u64) {
    let s = summarize(recs);
    let f = frames as f64;
    let seen = recs.iter().filter(|r| r.refreshes != 0).count();
    tracing::info!(
        "copy changes (VICTORY_COPY_CHANGES) over {frames} frames ending {at} s after the first present: {seen} host copies were refreshed, \
         {} of them in one frame only; {} share a 4 KiB page of what is refreshed of them with another copy ({} of those never written), \
         {} lie inside another's",
        s.once,
        s.shared[0],
        s.shared[1],
        s.shared[2],
    );
    for (class, name) in CLASSES {
        tracing::info!("copy changes: written {name}: {}", class_line(&s.written[class as usize], f));
    }
    for (class, name) in CLASSES {
        tracing::info!("copy changes: differing {name}: {}", class_line(&s.differed[class as usize], f));
    }
    for (i, name) in ["title buffers", "windows outside buffers", "under the write watch", "guarded (view memory)", "not watched", "written by shaders"]
        .iter()
        .enumerate()
    {
        tracing::info!("copy changes: of those never written, {name}: {}", class_line(&s.never[i], f));
    }
    let top = |name: &str, keep: &dyn Fn(&Rec) -> bool, key: &dyn Fn(&Rec) -> u64, n: usize| {
        let mut of: Vec<&Rec> = recs.iter().filter(|r| r.refreshes != 0 && keep(r)).collect();
        of.sort_unstable_by_key(|r| std::cmp::Reverse(key(r)));
        for r in of.into_iter().take(n) {
            tracing::info!("copy changes: {name}: {}", copy_line(r, f));
        }
    };
    let class = |r: &Rec| class_of(r.changed_frames(false), r.frames);
    top("written in every frame, by bytes written", &|r| class(r) == Class::Always, &|r| r.written.max(r.differed), 32);
    top("written in more than one frame in ten, by bytes written", &|r| class(r) == Class::Often, &|r| r.written.max(r.differed), 12);
    top("never written, by the time of its refreshes", &|r| class(r) == Class::Never, &|r| r.ns, 16);
    top("never written, by its refreshes", &|r| class(r) == Class::Never, &|r| r.refreshes, 8);
    top("of all, by the time of its refreshes", &|_| true, &|r| r.ns, 16);
    if crate::port_locks::on() {
        // What the title's locks said of the bytes that differed.
        let none = |r: &Rec| r.differed.saturating_sub(r.under.iter().sum());
        for (class, name) in CLASSES {
            let sum = &s.written[class as usize];
            tracing::info!("copy changes: locks: written {name}: {}", under_line(sum.differed, sum.under, f));
        }
        for (watch, name) in [(1, "under the write watch"), (3, "guarded (view memory)"), (2, "not watched")] {
            let mut sum = Sum::default();
            recs.iter().filter(|r| r.refreshes != 0 && r.watch() == watch).for_each(|r| sum.add(r));
            tracing::info!("copy changes: locks: {name}: {}", under_line(sum.differed, sum.under, f));
        }
        let mut of: Vec<&Rec> = recs.iter().filter(|r| r.refreshes != 0 && r.differed != 0).collect();
        of.sort_unstable_by_key(|r| std::cmp::Reverse(none(r)));
        for r in of.iter().take(32) {
            tracing::info!("copy changes: locks: most differing under no lock: {:#x}+{:#x} ({}): {}", r.start, r.len, kind_name(r.kind), under_line(r.differed, r.under, f));
        }
        of.sort_unstable_by_key(|r| std::cmp::Reverse(r.under[0] + r.under[1]));
        for r in of.iter().take(24).filter(|r| r.under[0] + r.under[1] != 0) {
            tracing::info!("copy changes: locks: most differing in unlocked ranges: {:#x}+{:#x} ({}): {}", r.start, r.len, kind_name(r.kind), under_line(r.differed, r.under, f));
        }
    }
}

/// The refreshes' census of a window, logged: the refreshes looked at, by
/// what they found and by the seal's bar; and the big copies by MiB.
fn say_looked(recs: &[Rec], subs: &HashMap<(u64, u64), Sub>, frames: u64) {
    let f = frames.max(1) as f64;
    let (mut looked, mut found, mut firsts, mut ns) = (0u64, 0u64, 0u64, 0u64);
    let mut bars = [0u64; BARS.len()];
    for r in recs {
        looked += r.looked;
        found += r.found;
        firsts += r.firsts;
        ns += r.looked_ns;
        bars.iter_mut().zip(r.bars).for_each(|(a, b)| *a += b);
    }
    tracing::info!(
        "copy changes: refreshes looked at a frame {:.1} in {:.2} ms (threads summed), {:.1} of them found bytes written or differing, {:.1} took bytes first; by why the copy was not sealed: {}",
        looked as f64 / f,
        ns as f64 / 1e6 / f,
        found as f64 / f,
        firsts as f64 / f,
        BARS.iter().zip(bars).map(|(name, n)| format!("{name} {:.1}", n as f64 / f)).collect::<Vec<_>>().join(", "),
    );
    let mut big: Vec<(&(u64, u64), &Sub)> = subs.iter().collect();
    big.sort_unstable_by_key(|(_, s)| std::cmp::Reverse(s.ns));
    for ((start, mib), s) in big.into_iter().take(24) {
        tracing::info!(
            "copy changes: big copy {start:#x} MiB {mib:#x}: {:.1} refreshes a frame begin there ({:.1} known, {:.1} looked at, {:.1} found something) over {:.1} MB, {:.3} ms, {:.1} KB written, {:.1} KB differing",
            s.refreshes as f64 / f,
            s.known as f64 / f,
            s.looked as f64 / f,
            s.found as f64 / f,
            s.bytes as f64 / 1048576.0 / f,
            s.ns as f64 / 1e6 / f,
            s.written as f64 / 1024.0 / f,
            s.differed as f64 / 1024.0 / f,
        );
    }
}

/// The big copies' rows by MiB.
fn write_subs(file: &str, subs: &HashMap<(u64, u64), Sub>) {
    use std::fmt::Write;
    let mut out = String::from("copy_start\tmib\trefreshes\tknown\tlooked\tfound\twritten\tdiffered\tns\tbytes\n");
    let mut rows: Vec<_> = subs.iter().collect();
    rows.sort_unstable_by_key(|(k, _)| **k);
    for ((start, mib), s) in rows {
        let _ = writeln!(out, "{start:#x}\t{mib}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", s.refreshes, s.known, s.looked, s.found, s.written, s.differed, s.ns, s.bytes);
    }
    if let Err(e) = std::fs::write(file, out) {
        tracing::warn!(file, %e, "copy changes: the big copies' rows were not written");
    }
}

/// Every copy's row.
fn write(file: &str, recs: &[Rec]) {
    use std::fmt::Write;
    let mut out = String::from(
        "start\tlen\tkind\twhat\trefreshed_from\trefreshed_len\tframes\trefreshes\tknown\tsealed\twritten_frames\tdiffered_frames\twritten\tdiffered\tfirst\tns\tcomparing_ns\tahead_asks\tahead_bytes\town_asks\town_kib\tunder_unlocked\tunder_unlocked_before\tunder_mapped\tunder_mapped_long\tlooked\tfound\tfirsts\tlooked_ns\tbars\tclass\tbuffer_start\tbuffer_len\tway\n",
    );
    for r in recs.iter().filter(|r| r.refreshes != 0) {
        let _ = writeln!(
            out,
            "{:#x}\t{:#x}\t{}\t{}\t{:#x}\t{:#x}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:#x}\t{:#x}\t{}",
            r.start,
            r.len,
            r.kind,
            kind_name(r.kind),
            r.lo.min(r.hi),
            r.hi.saturating_sub(r.lo),
            r.frames,
            r.refreshes,
            r.known,
            r.sealed,
            r.written_frames,
            r.differed_frames,
            r.written,
            r.differed,
            r.first,
            r.ns,
            r.comparing,
            r.ahead_asks,
            r.ahead_bytes,
            r.own_asks,
            r.own_kib,
            r.under[0],
            r.under[1],
            r.under[2],
            r.under[3],
            r.looked,
            r.found,
            r.firsts,
            r.looked_ns,
            r.bars.iter().map(u64::to_string).collect::<Vec<_>>().join(","),
            r.class,
            r.buffer.0,
            r.buffer.1,
            r.way,
        );
    }
    match std::fs::write(file, out) {
        Ok(()) => tracing::info!(file, "copy changes: every copy's row written"),
        Err(e) => tracing::warn!(file, %e, "copy changes: the rows were not written"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(start: usize, len: usize, frames: u64, written_frames: u64, differed_frames: u64) -> Rec {
        Rec {
            start,
            len,
            lo: start,
            hi: start + len,
            kind: 1 << WATCH_SHIFT,
            refreshes: 2 * frames,
            frames,
            written_frames,
            differed_frames,
            written: 100 * written_frames,
            differed: 10 * differed_frames,
            ..Rec::default()
        }
    }

    #[test]
    fn classes_are_cut_at_one_frame_in_ten_and_at_all() {
        assert_eq!(class_of(0, 60), Class::Never);
        assert_eq!(class_of(5, 60), Class::Rarely);
        assert_eq!(class_of(6, 60), Class::Often);
        assert_eq!(class_of(59, 60), Class::Often);
        assert_eq!(class_of(60, 60), Class::Always);
        // Refreshed once, and written then: not "every frame".
        assert_eq!(class_of(1, 1), Class::Often);
        assert_eq!(class_of(0, 1), Class::Never);
    }

    #[test]
    fn a_summary_sums_the_copies_by_how_often_they_are_written() {
        const P: usize = 4096;
        let mut unwatched = rec(100 * P, 4 * P, 60, 0, 60);
        unwatched.kind = 2 << WATCH_SHIFT | WINDOW;
        let recs = [
            rec(0, 3 * P, 60, 0, 0),
            // Shares its first page with the one before: starts in page 2.
            rec(2 * P + 8, P, 60, 60, 3),
            rec(10 * P, 8 * P, 60, 4, 0),
            // Inside the one before.
            rec(12 * P, P, 30, 0, 0),
            rec(50 * P, P, 60, 30, 30),
            unwatched,
            // Never refreshed: not counted.
            Rec { start: 70 * P, len: P, ..Rec::default() },
        ];
        let s = summarize(&recs);
        let copies = |sums: &[Sum; 4]| sums.map(|s| s.copies);
        assert_eq!(copies(&s.written), [2, 1, 1, 2], "memory nothing watches counts by what differed");
        assert_eq!(copies(&s.differed), [3, 1, 1, 1]);
        assert_eq!(s.written[0].bytes, 4 * P as u64);
        assert_eq!(s.written[3].written, 100 * 60);
        assert_eq!(s.written[0].refreshes, 120 + 60);
        // Buffers and windows of those never written; all under the write watch.
        assert_eq!((s.never[0].copies, s.never[1].copies, s.never[2].copies, s.never[4].copies), (2, 0, 2, 0));
        // Four copies share a page (two pairs); two of them never written; one lies inside another.
        assert_eq!(s.shared, [4, 2, 1]);
        // For the writers: those under the write watch written often or always.
        let hot: Vec<usize> = hot(&recs).iter().map(|h| h.2).collect();
        assert_eq!(hot, [2 * P + 8, 50 * P]);
    }

    #[test]
    fn a_range_asked_in_one_submission_counts_once() {
        let mut r = Rec::default();
        for (submission, from, to) in [(7, 100, 200), (7, 150, 400), (8, 0, 50)] {
            if r.asking.0 == submission {
                r.asking = (submission, r.asking.1.min(from), r.asking.2.max(to));
            } else {
                r.close_asking();
                r.asking = (submission, from, to);
            }
        }
        r.close_asking();
        assert_eq!((r.ahead_asks, r.ahead_bytes), (2, 300 + 50));
    }
}
