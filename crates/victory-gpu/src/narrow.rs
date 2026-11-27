//! Declared shader writes narrowed to the pieces shaders have written
//! (`VICTORY_NARROW_DECLARED=<address>+<length>|*+<length>[,...]`, off by
//! default: unset or empty, nothing changes). `*+<length>` names the copies of
//! exactly that length (the title's 174 MB graphics buffer, `*+0xae00000`,
//! lies at another address in every run).
//!
//! Why. A pipeline that binds a whole buffer for unordered access declares
//! all of it written, and after every submission that does the card hashes
//! every 64 KiB piece of the declared range to find what shaders wrote
//! (`Host::card_before`). Of the title's 174 MB buffer as a copy in the card's
//! memory seven pipelines declare all 2,784 pieces, about twelve times a
//! frame: 2,150 MB a frame hashed on the card, for 140 pieces shaders wrote in
//! 60 frames (run pools-map-2, `VICTORY_BUFFER_MAP`).
//!
//! What it does, for the copies named, in the card's memory, with the
//! landing on its own thread (`crate::shadow::relay`):
//! - A piece a compare found written is hot for `VICTORY_NARROW_DECLARED_COOL`
//!   frames (120 unless given) after it was last found so. After a submission
//!   only the hot pieces of what it declares are compared, and of the others
//!   a share, from where the last share ended: all of them once in
//!   `VICTORY_NARROW_DECLARED_FRAMES` frames (4 unless given).
//! - So a piece shaders write for the first time (or again after it went
//!   cold) is noticed at most that many frames late. Until then the card
//!   holds the right bytes (what shaders read there is right), and title
//!   memory and the CPU's side hold the bytes from before: a late fetch.
//! - Never wrong bytes on the card on that account, by two things. (1) The
//!   copy's sends are exact to the dword (`Shadow::keep_stores`): a refresh
//!   sends up only the dwords title memory changed, so a page that holds a
//!   shader's bytes not yet fetched keeps them when the title stores beside
//!   them. (A send of whole pages or blocks would put title memory's older
//!   bytes over them: `VICTORY_WRITTEN_COMPARE` alone is not enough here.)
//!   (2) Before a send goes into a piece that is not hot, the piece is
//!   compared ([`before_send`]): a send is followed by a pass that takes the
//!   piece's hash anew, which would make a shader's bytes there, never yet
//!   compared, part of the hash "from before", and no later compare would
//!   find them. What that compare flags is fetched and landed with the
//!   submission's own.
//!
//! With `VICTORY_AB` naming the switch (diagnostics builds) the narrowing goes
//! on and off while the title runs; the exact sends and the compare before a
//! send stay, in both phases (a piece left unchecked by a phase with it must
//! still be found in the phase without).
//!
//! What it does not do: nothing is taken from the landing (what a compare
//! flags is fetched and landed as before), and nothing is kept on the card
//! for good (`crate::cardonly`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use crate::shadow::Shadow;

/// The compare's piece (of title memory).
const PIECE: usize = 64 << 10;

/// What is known of a copy's pieces.
pub(crate) struct Pieces {
    /// Per piece: the frame, plus one, a compare last found it written by
    /// shaders in; 0: never.
    last: Vec<u32>,
    /// The next piece the share looks at.
    cursor: usize,
    /// The frame the share was last set for, and what is left of it.
    frame: u64,
    left: u32,
}

impl Pieces {
    fn new(pieces: usize) -> Pieces {
        Pieces { last: vec![0; pieces], cursor: 0, frame: u64::MAX, left: 0 }
    }

    /// Whether `piece` is compared after every submission in `frame`.
    fn hot(&self, piece: usize, frame: u64, cool: u64) -> bool {
        self.last.get(piece).is_some_and(|&last| last != 0 && (frame + 1).saturating_sub(u64::from(last)) < cool)
    }

    /// A compare found `piece` written in `frame`. Whether it was not hot.
    fn flagged(&mut self, piece: usize, frame: u64, cool: u64) -> bool {
        let cold = !self.hot(piece, frame, cool);
        let Some(last) = self.last.get_mut(piece) else {
            return false;
        };
        *last = (frame + 1).min(u64::from(u32::MAX)) as u32;
        cold
    }

    /// The pieces of `[first, end)` to compare after a submission of `frame`
    /// that declares them: the hot ones, and of the others this frame's share
    /// (all of the copy's once in `every` frames) from where the last ended.
    /// As runs (first piece, pieces), in order.
    fn compare(&mut self, first: usize, end: usize, frame: u64, every: u64, cool: u64) -> Vec<(usize, usize)> {
        let (total, end) = (self.last.len(), end.min(self.last.len()));
        if first >= end {
            return Vec::new();
        }
        if self.frame != frame {
            let cold = (0..total).filter(|&p| !self.hot(p, frame, cool)).count() as u64;
            self.frame = frame;
            self.left = cold.div_ceil(every.max(1)) as u32;
        }
        let mut picked: Vec<bool> = (first..end).map(|p| self.hot(p, frame, cool)).collect();
        // (Around once at most; a piece this submission does not declare is
        // not its to look at, and is passed over.)
        let mut steps = 0;
        while self.left > 0 && steps < total {
            let p = self.cursor;
            self.cursor = (self.cursor + 1) % total;
            steps += 1;
            if (first..end).contains(&p) && !picked[p - first] {
                picked[p - first] = true;
                self.left -= 1;
            }
        }
        runs_of((first..end).filter(|p| picked[p - first]))
    }

    /// Of the pieces of `runs` (first piece, pieces), those that are not hot.
    fn cold(&self, runs: &[(usize, usize)], frame: u64, cool: u64) -> Vec<(usize, usize)> {
        runs_of(runs.iter().flat_map(|&(first, n)| first..(first + n).min(self.last.len())).filter(|&p| !self.hot(p, frame, cool)))
    }
}

/// Pieces in order as runs (first piece, pieces); a piece named twice once.
fn runs_of(pieces: impl Iterator<Item = usize>) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for p in pieces {
        match runs.last_mut() {
            Some(last) if p < last.0 + last.1 => {}
            Some(last) if p == last.0 + last.1 => last.1 += 1,
            _ => runs.push((p, 1)),
        }
    }
    runs
}

/// The pieces that hold title memory `[from, to)` of a copy that starts at
/// `start`: first and end, piece 0 holding the copy's first byte.
fn pieces_in(start: usize, from: usize, to: usize) -> (usize, usize) {
    (from / PIECE - start / PIECE, (to - 1) / PIECE + 1 - start / PIECE)
}

/// The title memory of pieces `[first, first + n)` of a copy of
/// `[start, end)`, cut to `[from, to)`.
fn memory_of(start: usize, (first, n): (usize, usize), from: usize, to: usize) -> (usize, usize) {
    let base = start / PIECE;
    (((base + first) * PIECE).max(from), ((base + first + n) * PIECE).min(to))
}

struct Settings {
    ranges: Vec<(usize, usize)>,
    lengths: Vec<usize>,
    every: u64,
    cool: u64,
}

/// `<address>+<length>` as ranges, `*+<length>` as lengths.
fn named_in(text: &str) -> (Vec<(usize, usize)>, Vec<usize>) {
    let (by_length, by_address): (Vec<&str>, Vec<&str>) = text.split(',').map(str::trim).filter(|t| !t.is_empty()).partition(|t| t.starts_with('*'));
    let lengths = by_length
        .iter()
        .filter_map(|t| crate::cardonly::number(t.trim_start_matches('*').trim_start_matches('+')))
        .filter(|&n| n > 0)
        .map(|n| n as usize)
        .collect();
    (crate::cardonly::parse(&by_address.join(",")), lengths)
}

fn settings() -> Option<&'static Settings> {
    static SETTINGS: OnceLock<Option<Settings>> = OnceLock::new();
    SETTINGS
        .get_or_init(|| {
            let (ranges, lengths) = named_in(&std::env::var("VICTORY_NARROW_DECLARED").ok()?);
            if ranges.is_empty() && lengths.is_empty() {
                return None;
            }
            let number = |name: &str, unless: u64| std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(unless).max(1);
            let (every, cool) = (number("VICTORY_NARROW_DECLARED_FRAMES", 4), number("VICTORY_NARROW_DECLARED_COOL", 120));
            tracing::warn!(
                every,
                cool,
                "VICTORY_NARROW_DECLARED: of the copies named, after a submission only the pieces shaders were found to write are compared, \
                 the others once in so many frames; their sends are exact to the dword, and a piece that is not compared every time is compared \
                 before a send goes into it"
            );
            Some(Settings { ranges, lengths, every, cool })
        })
        .as_ref()
}

fn named(s: &Settings, start: usize, len: usize) -> bool {
    s.lengths.contains(&len) || s.ranges.iter().any(|r| r.0 < start + len && start < r.1)
}

/// Whether the narrowing itself is on now (`VICTORY_AB` may turn it off and on).
fn on_now() -> bool {
    #[cfg(feature = "diagnostics")]
    {
        static BIT: OnceLock<Option<u32>> = OnceLock::new();
        if let Some(bit) = BIT.get_or_init(|| crate::ab::bit("VICTORY_NARROW_DECLARED")) {
            return crate::ab::on(*bit);
        }
    }
    true
}

static COPIES: Mutex<Option<HashMap<u64, Pieces>>> = Mutex::new(None);

/// Since the last line: pieces declared in the copies named, pieces compared
/// after submissions, pieces compared before sends, pieces found written
/// that were not hot.
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// `f` with what is known of `shadow`'s pieces, if it is a copy named.
fn with<T>(shadow: &Shadow, f: impl FnOnce(&mut Pieces, &Settings, usize, usize) -> T) -> Option<T> {
    let s = settings()?;
    let (start, len) = (shadow.span().0 as usize, shadow.span().1 as usize);
    if !shadow.carded() || !crate::shadow::relay() || !named(s, start, len) {
        return None;
    }
    let mut copies = COPIES.lock().unwrap_or_else(|e| e.into_inner());
    let pieces = copies.get_or_insert_with(HashMap::new).entry(shadow.id()).or_insert_with(|| {
        // From here on only the dwords title memory changes go up.
        shadow.keep_stores();
        let (_, n) = pieces_in(start, start, start + len);
        tracing::info!(start = format_args!("{start:#x}"), len, pieces = n, "VICTORY_NARROW_DECLARED: a copy named");
        Pieces::new(n)
    });
    Some(f(pieces, s, start, len))
}

/// Of the declared range `[from, to)` (title memory) of `shadow`: what the
/// card compares after this submission. All of it for a copy not named.
pub(crate) fn spans(shadow: &Shadow, from: usize, to: usize) -> Vec<(usize, usize)> {
    let frame = crate::frame::current();
    let on = on_now();
    let narrowed = with(shadow, |pieces, s, start, len| {
        let (from, to) = (from.max(start), to.min(start + len));
        if from >= to {
            return Some(Vec::new());
        }
        let (first, end) = pieces_in(start, from, to);
        COUNTS[0].fetch_add((end - first) as u64, Relaxed);
        if !on {
            COUNTS[1].fetch_add((end - first) as u64, Relaxed);
            return None;
        }
        let runs = pieces.compare(first, end, frame, s.every, s.cool);
        COUNTS[1].fetch_add(runs.iter().map(|r| r.1 as u64).sum(), Relaxed);
        Some(runs.into_iter().map(|run| memory_of(start, run, from, to)).filter(|r| r.0 < r.1).collect())
    });
    narrowed.flatten().unwrap_or_else(|| vec![(from, to)])
}

/// Offsets `ranges` (in order) of `shadow` are about to go up: the title
/// memory of the pieces among them that are not compared after every
/// submission, which the card is to compare first. None for a copy not named.
pub(crate) fn before_send(shadow: &Shadow, ranges: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let frame = crate::frame::current();
    with(shadow, |pieces, s, start, len| {
        let runs: Vec<(usize, usize)> = ranges
            .iter()
            .filter(|r| r.0 < r.1 && r.1 <= len)
            .map(|&(a, b)| pieces_in(start, start + a, start + b))
            .map(|(first, end)| (first, end - first))
            .collect();
        let cold = pieces.cold(&runs, frame, s.cool);
        COUNTS[2].fetch_add(cold.iter().map(|r| r.1 as u64).sum(), Relaxed);
        cold.into_iter().map(|run| memory_of(start, run, start, start + len)).collect()
    })
    .unwrap_or_default()
}

/// A compare found `piece` of `shadow` written by shaders.
pub(crate) fn flagged(shadow: &Shadow, piece: u32) {
    let frame = crate::frame::current();
    if with(shadow, |pieces, s, _, _| pieces.flagged(piece as usize, frame, s.cool)) == Some(true) {
        COUNTS[3].fetch_add(1, Relaxed);
    }
}

/// For the traffic lines, over `frames` frames.
#[cfg(feature = "diagnostics")]
pub(crate) fn line(frames: f64) {
    let Some(s) = settings() else {
        return;
    };
    let frame = crate::frame::current();
    let hot: usize = COPIES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .flat_map(|copies| copies.values())
        .map(|p| (0..p.last.len()).filter(|&i| p.hot(i, frame, s.cool)).count())
        .sum();
    let count = |i: usize| COUNTS[i].swap(0, Relaxed) as f64 / frames.max(1.0);
    let mb = |pieces: f64| pieces * PIECE as f64 / 1e6;
    let (declared, compared, before, late) = (count(0), count(1), count(2), count(3));
    tracing::info!(
        "declared shader writes narrowed (VICTORY_NARROW_DECLARED{}) per frame: {:.1} MB declared in the copies named, {:.1} MB of it compared after \
         submissions, {:.1} MB compared before sends; {late:.2} pieces found written that were not compared every time; {hot} pieces hot now",
        if on_now() { "" } else { ", off now" },
        mb(declared),
        mb(compared),
        mb(before),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_are_named_by_address_or_by_length() {
        let (ranges, lengths) = named_in("0x1000+0x100, *+0xae00000,*0x20,*+0,nonsense");
        assert_eq!((ranges.clone(), lengths.clone()), (vec![(0x1000, 0x1100)], vec![0xae0_0000, 0x20]));
        let s = Settings { ranges, lengths, every: 8, cool: 120 };
        assert!(named(&s, 0x5_0000, 0xae0_0000) && named(&s, 0x10f0, 0x40) && !named(&s, 0x1100, 0x40) && !named(&s, 0x5_0000, 0xae0_0001));
        assert_eq!(named_in(""), (vec![], vec![]));
    }

    /// Pieces of title memory, whatever the copy's first byte.
    #[test]
    fn pieces_are_cut_as_the_compare_cuts_them() {
        let start = 5 * PIECE + 100;
        assert_eq!(pieces_in(start, start, start + 1), (0, 1));
        assert_eq!(pieces_in(start, start, 6 * PIECE + 1), (0, 2));
        assert_eq!(pieces_in(start, 7 * PIECE, 9 * PIECE), (2, 4));
        assert_eq!(memory_of(start, (0, 1), start, start + 10 * PIECE), (start, 6 * PIECE));
        assert_eq!(memory_of(start, (2, 2), 7 * PIECE + 8, 8 * PIECE + 8), (7 * PIECE + 8, 8 * PIECE + 8));
        assert_eq!(runs_of([1, 2, 2, 3, 7, 9, 10].into_iter()), [(1, 3), (7, 1), (9, 2)]);
    }

    /// After a submission the hot pieces are compared and a share of the
    /// others; every piece is looked at within `every` frames, so a piece
    /// written for the first time is noticed by then at the latest, and is
    /// compared every time from then on.
    #[test]
    fn a_piece_written_for_the_first_time_is_noticed_within_the_frames_asked_for() {
        const TOTAL: usize = 100;
        const EVERY: u64 = 8;
        let mut p = Pieces::new(TOTAL);
        // A shader writes piece 77 in frame 0; nothing is hot yet.
        let written = 77;
        let mut noticed = None;
        let mut looked = vec![0u32; TOTAL];
        for frame in 0..EVERY {
            // Twelve submissions a frame declare all of it.
            for submission in 0..12 {
                let hot = usize::from(noticed.is_some());
                let runs = p.compare(0, TOTAL, frame, EVERY, 120);
                let pieces: usize = runs.iter().map(|r| r.1).sum();
                let share = if submission == 0 { (TOTAL - hot).div_ceil(EVERY as usize) } else { 0 };
                assert_eq!(pieces, share + hot, "frame {frame}, submission {submission}");
                for (first, n) in runs {
                    (first..first + n).for_each(|i| looked[i] += 1);
                    if (first..first + n).contains(&written) && noticed.is_none() {
                        noticed = Some(frame);
                        assert!(p.flagged(written, frame, 120), "it was not hot");
                    }
                }
            }
        }
        assert!(looked.iter().all(|&n| n >= 1), "every piece was looked at: {looked:?}");
        assert_eq!(noticed, Some(5), "piece 77 of 100, 13 a frame");
        // From then on after every submission, with the frame's share.
        let runs = p.compare(0, TOTAL, EVERY, EVERY, 120);
        assert!(runs.iter().any(|&(first, n)| (first..first + n).contains(&written)));
        assert_eq!(p.compare(0, TOTAL, EVERY, EVERY, 120), [(written, 1)]);
        // A submission that declares part of the copy: the hot pieces in it.
        assert_eq!(p.compare(70, 80, EVERY, EVERY, 120), [(written, 1)]);
        assert!(p.compare(0, 70, EVERY, EVERY, 120).is_empty());
        assert!(p.compare(90, 500, EVERY, EVERY, 120).is_empty() && p.compare(100, 120, EVERY, EVERY, 120).is_empty());
    }

    /// A piece not found written for `cool` frames is no longer compared
    /// every time; found again, it is.
    #[test]
    fn a_piece_goes_cold_and_hot_again() {
        let mut p = Pieces::new(10);
        assert!(p.flagged(3, 100, 20));
        assert!(!p.flagged(3, 101, 20), "hot already");
        assert!(p.hot(3, 120, 20) && !p.hot(3, 121, 20) && !p.hot(4, 101, 20) && !p.hot(99, 101, 20));
        assert!(p.flagged(3, 200, 20));
        assert!(p.hot(3, 219, 20));
        assert!(!p.flagged(99, 200, 20), "a piece the copy does not have is nothing");
    }

    /// What a send goes into: the pieces of it that are not compared every
    /// time are named, to be compared first; the hot ones are not.
    #[test]
    fn a_send_into_a_piece_not_compared_every_time_has_it_compared_first() {
        let mut p = Pieces::new(16);
        p.flagged(4, 0, 120);
        p.flagged(5, 0, 120);
        assert_eq!(p.cold(&[(2, 1), (3, 4), (9, 2), (15, 4)], 1, 120), [(2, 2), (6, 1), (9, 2), (15, 1)]);
        assert!(p.cold(&[(4, 2)], 1, 120).is_empty());
        assert_eq!(p.cold(&[(4, 2)], 500, 120), [(4, 2)], "cold again");
    }
}
