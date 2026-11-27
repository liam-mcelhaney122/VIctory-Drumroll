//! Less of a host copy refreshed than its spans' hulls (both off by default,
//! each switchable inside a run with `VICTORY_AB`).
//!
//! The census of the looked-at refreshes (`re_notes/refreshes.md`, run
//! `rf-census`): in the steady stretch about 100 of the 1,400 refreshes a
//! frame that are looked at are of 4 MiB windows over view memory (guarded,
//! written in nearly every frame), and they are the largest share of the
//! refreshes' time; the loaded vertex buffers at the start of some windows
//! are another 15. What is refreshed of a window is the hull of what a
//! submission's lists read of it, and two things make that hull long:
//!
//! - **`VICTORY_CUT_TO_OBJECT`**: a root view has no length, so its refresh
//!   runs from the view's address to the end of its copy
//!   (`draw.rs`, `root_view_at` and the root SRVs: "all that is left of the
//!   buffer"). For a window that is the end of the 4 MiB window, past the
//!   title's buffer object the view is of and over the title's other objects
//!   there (their flags and counts are written every frame:
//!   `re_notes/writes.md` 2). With this, a refresh that reaches its copy's
//!   end is cut at the end of the title's buffer object that holds its start
//!   (`crate::port_classes`' table, made at the title's buffer creation),
//!   when there is one and it ends sooner. Assumed, not proven: a shader
//!   given a root view of a buffer object reads nothing past that object.
//! - **`VICTORY_FRONT_UNION`**: the refreshes in front of a submission's
//!   steps (`host::Batch::refresh_front`) take one span per copy, the hull of
//!   every range its lists refresh. With this only the ranges themselves are
//!   refreshed (merged where they lie closer than [`MERGE`]); the hull stays
//!   what the steps are measured against (`Batch::ahead`), which holds,
//!   because every range a step of the submission refreshes is in the union.
//!   Nothing is skipped that any list of the submission reads.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Ranges of one copy closer than this are refreshed as one (a guarded
/// block is 64 KiB: two ranges in one block cost one block either way).
pub(crate) const MERGE: usize = 64 << 10;

/// Whether refreshes that reach their copy's end are cut at their object's.
#[inline]
pub(crate) fn cut_on() -> bool {
    crate::opted!("VICTORY_CUT_TO_OBJECT")
}

/// Whether the refreshes in front take the ranges, not the hull.
#[inline]
pub(crate) fn union_on() -> bool {
    crate::opted!("VICTORY_FRONT_UNION")
}

/// Whether either was asked for in this run (the counts are kept then).
pub(crate) fn wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        ["VICTORY_CUT_TO_OBJECT", "VICTORY_FRONT_UNION"].iter().any(|n| {
            #[cfg(feature = "diagnostics")]
            if crate::ab::bit(n).is_some() {
                return true;
            }
            crate::switch::on(n)
        })
    })
}

/// Since the last line: refreshes that reached their copy's end and lay in a
/// buffer object ending sooner, their bytes before and after the cut, and
/// those of them cut; spans in front, their hulls' bytes, the bytes of their
/// ranges merged, the ranges, and the spans taken by ranges; checks of a
/// refreshed range against title memory, and those that found bytes
/// differing (diagnostics).
static N: [AtomicU64; 12] = [const { AtomicU64::new(0) }; 12];

/// `[address, address + len)` of a copy that ends at `copy_end`: cut at the
/// end of the title's buffer object that holds `address`, if the switch is
/// on, the range reaches the copy's end, and the object ends sooner.
pub(crate) fn cut(address: u64, len: u64, copy_end: u64) -> u64 {
    if !wanted() || len == 0 || address.saturating_add(len) != copy_end {
        return len;
    }
    let Some(end) = crate::port_classes::object_end(address) else {
        return len;
    };
    let Some(short) = cut_at(address, len, end) else {
        return len;
    };
    N[0].fetch_add(1, Relaxed);
    N[1].fetch_add(len, Relaxed);
    N[2].fetch_add(short, Relaxed);
    if cut_on() {
        N[3].fetch_add(1, Relaxed);
        return short;
    }
    len
}

/// The length of `[address, address + len)` cut at `end`, if `end` lies
/// inside it.
pub(crate) fn cut_at(address: u64, len: u64, end: u64) -> Option<u64> {
    (end > address && end < address.saturating_add(len)).then(|| end - address)
}

/// `ranges` (any order, any overlap) sorted and merged where they overlap or
/// lie closer than `merge`, each cut to `[from, to)`.
pub(crate) fn union(mut ranges: Vec<(usize, usize)>, from: usize, to: usize, merge: usize) -> Vec<(usize, usize)> {
    ranges.retain_mut(|r| {
        (r.0, r.1) = (r.0.max(from), r.1.min(to));
        r.0 < r.1
    });
    ranges.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (a, b) in ranges {
        match out.last_mut() {
            Some(last) if a <= last.1.saturating_add(merge) => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// A span of `hull` bytes was refreshed in front as `ranges`, which hold
/// `bytes`; `taken`: by its ranges.
pub(crate) fn span(hull: usize, ranges: usize, bytes: usize, taken: bool) {
    N[4].fetch_add(1, Relaxed);
    N[5].fetch_add(hull as u64, Relaxed);
    N[6].fetch_add(bytes as u64, Relaxed);
    N[7].fetch_add(ranges as u64, Relaxed);
    N[8].fetch_add(u64::from(taken), Relaxed);
}

/// At most 64 KiB of `[from, to)`, from its middle (what the net checks).
pub(crate) fn piece(from: usize, to: usize) -> (usize, usize) {
    const MOST: usize = 64 << 10;
    if to - from <= MOST {
        return (from, to);
    }
    let at = from + (to - from - MOST) / 2;
    (at, at + MOST)
}

/// Diagnostics: whether this refresh in front is checked against title
/// memory after it (one in 32).
#[cfg(feature = "diagnostics")]
pub(crate) fn check_now() -> bool {
    static TURN: AtomicU64 = AtomicU64::new(0);
    TURN.fetch_add(1, Relaxed).is_multiple_of(32)
}

/// Diagnostics: a refreshed range was checked; `differing` bytes of title
/// memory were not what the copy held right after its refresh.
#[cfg(feature = "diagnostics")]
pub(crate) fn checked(differing: u64) {
    N[9].fetch_add(1, Relaxed);
    if differing != 0 {
        N[10].fetch_add(1, Relaxed);
        N[11].fetch_add(differing, Relaxed);
    }
}

/// Diagnostics, over the copy-changes windows: refresh ranges asked for
/// where lists are recorded, by the kind of binding (`crate::bufmap::Read`)
/// and whether the copy is a window: ranges, bytes, and bytes in no title
/// buffer object (past the object at the range's start, or all of it if
/// none is there).
#[cfg(feature = "diagnostics")]
static ASKED: [[AtomicU64; 3]; 18] = [const { [const { AtomicU64::new(0) }; 3] }; 18];

#[cfg(feature = "diagnostics")]
pub(crate) fn requested(kind: u8, window: bool, address: u64, len: u64) {
    let row = &ASKED[(kind as usize).min(8) * 2 + usize::from(window)];
    let end = address.saturating_add(len);
    let beyond = match crate::port_classes::object_end(address) {
        Some(object) => end.saturating_sub(object.max(address)),
        None => len,
    };
    row[0].fetch_add(1, Relaxed);
    row[1].fetch_add(len, Relaxed);
    row[2].fetch_add(beyond, Relaxed);
}

/// Diagnostics: [`requested`]'s counts over `frames`, logged and cleared.
#[cfg(feature = "diagnostics")]
pub(crate) fn say_requested(frames: u64) {
    const KINDS: [&str; 9] = ["other", "vertex", "index", "constants", "table view", "root view", "heap view", "indirect", "fill"];
    let f = frames.max(1) as f64;
    for (i, row) in ASKED.iter().enumerate() {
        let n: Vec<u64> = row.iter().map(|n| n.swap(0, Relaxed)).collect();
        if n[0] == 0 {
            continue;
        }
        tracing::info!(
            "copy changes: refreshes asked where lists are recorded, {} of {}: {:.0} a frame, {:.1} MB, {:.1} MB of it in no title buffer object",
            KINDS[i / 2],
            if i % 2 == 1 { "windows" } else { "buffers" },
            n[0] as f64 / f,
            n[1] as f64 / 1048576.0 / f,
            n[2] as f64 / 1048576.0 / f,
        );
    }
}

/// For the frame-rate line.
pub(crate) fn line(frames: f64) {
    if !wanted() {
        return;
    }
    let n: Vec<u64> = N.iter().map(|n| n.swap(0, Relaxed)).collect();
    let f = frames.max(1.0);
    tracing::info!("the helper threads (victory-wide-*) worked {:.2} ms a frame in jobs", crate::shadow::wide_worked() as f64 / 1e6 / f);
    let mb = |b: u64| b as f64 / 1048576.0 / f;
    tracing::info!(
        "refreshes cut (VICTORY_CUT_TO_OBJECT {}, VICTORY_FRONT_UNION {}) per frame: {:.1} refreshes reached their copy's end past their buffer object ({:.1} MB, {:.1} MB to the object's end), \
         {:.1} of them cut; {:.1} spans in front of {:.1} MB, their ranges {:.1} MB in {:.1}, {:.1} spans taken by their ranges; checked after the refresh {:.1}, {:.2} of them differing \
         ({:.1} KB)",
        if cut_on() { "on" } else { "off" },
        if union_on() { "on" } else { "off" },
        n[0] as f64 / f,
        mb(n[1]),
        mb(n[2]),
        n[3] as f64 / f,
        n[4] as f64 / f,
        mb(n[5]),
        mb(n[6]),
        n[7] as f64 / f,
        n[8] as f64 / f,
        n[9] as f64 / f,
        n[10] as f64 / f,
        n[11] as f64 / 1024.0 / f,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_merged_sorted_and_cut_to_the_span() {
        let got = union(vec![(500, 600), (100, 200), (150, 300), (310, 320), (900, 1200), (50, 60)], 80, 1000, 10);
        assert_eq!(got, vec![(100, 320), (500, 600), (900, 1000)]);
        assert_eq!(union(vec![(0, 10)], 20, 30, 0), vec![]);
        assert_eq!(union(vec![(0, 10), (10, 20)], 0, 100, 0), vec![(0, 20)]);
        assert_eq!(union(vec![(0, 10), (11, 20)], 0, 100, 0), vec![(0, 10), (11, 20)]);
    }

    /// Every byte of every range lies in the union, and the union lies in
    /// the hull: nothing a step refreshes is left out.
    #[test]
    fn the_union_holds_every_range_and_lies_in_the_hull() {
        let mut seed = 0x2545_f491_u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for _ in 0..2000 {
            let ranges: Vec<(usize, usize)> = (0..1 + next(20))
                .map(|_| {
                    let a = next(10_000);
                    (a, a + 1 + next(500))
                })
                .collect();
            let (from, to) = (ranges.iter().map(|r| r.0).min().unwrap(), ranges.iter().map(|r| r.1).max().unwrap());
            let merge = next(300);
            let u = union(ranges.clone(), from, to, merge);
            for w in u.windows(2) {
                assert!(w[0].1 + merge < w[1].0);
            }
            for &(a, b) in &ranges {
                assert!(u.iter().any(|&(x, y)| x <= a && b <= y), "{a}..{b} not in {u:?}");
            }
            assert!(u.iter().all(|&(x, y)| from <= x && y <= to));
        }
    }

    #[test]
    fn the_checked_piece_is_short_and_inside() {
        assert_eq!(piece(0, 100), (0, 100));
        let (a, b) = piece(1000, 1000 + (1 << 30));
        assert_eq!(b - a, 64 << 10);
        assert!(a >= 1000 && b <= 1000 + (1 << 30));
    }

    #[test]
    fn a_cut_lies_inside_the_range() {
        assert_eq!(cut_at(100, 50, 120), Some(20));
        assert_eq!(cut_at(100, 50, 150), None);
        assert_eq!(cut_at(100, 50, 100), None);
        assert_eq!(cut_at(100, 50, 90), None);
    }
}
