//! Title memory whose host copy on the card is the only current one
//! (`VICTORY_CARD_ONLY=<address>+<length>[,...]`, off by default: unset or
//! empty, nothing changes).
//!
//! For copies in the card's memory (`crate::shadow::cards`) only. In the named
//! ranges of title memory (addresses and lengths in hex with `0x` or decimal,
//! as the traffic line prints them: `0x960710000+0x2d00000`):
//! - what shaders are declared to write is not compared on the card, not
//!   fetched and not landed in title memory (`Host::card_before` leaves those
//!   bytes out of the plan's ranges): the bytes shaders wrote stay on the card;
//! - once shaders were ever declared to write the copy, nothing of the CPU's
//!   side goes up over these bytes ([`cut_sends`]): title memory there is
//!   older than the card's and would undo what shaders wrote. Before the first
//!   declared write the title's bytes go up as before (what it put there
//!   first).
//!
//! What it is for: in run install4-s-3, `0x960710000+0x2d00000` had 9.07 MB a
//! frame fetched in 224 pieces and nothing sent up, `0xaeaf30000+0x1cc000` and
//! `0xaeb1f0000+0x1cc000` 1.75 MB each in 29: copies only shaders write. If
//! the title's CPU never reads them, fetching and landing them is the relay's
//! work for nothing.
//!
//! What breaks if the title's CPU does read a range named here: it reads
//! stale bytes (whatever was there before shaders first wrote it, or the last
//! landing before the switch took effect), with no error anywhere. So are
//! the layer's own CPU reads of that title memory: a buffer copy or a fill
//! done on the CPU from it, and any OTHER host copy of the same title memory
//! (a window of title memory, a second title buffer over the same bytes, a
//! texture made from it) refreshed from title memory. A title CPU write into
//! the range after shaders wrote it never reaches the card. Name only ranges
//! the read diagnostic (`VICTORY_READ_SITES`, `crate::readsites`) showed no
//! instruction of the title reads, and that are one title buffer's alone.
//! Copies in the PC's memory are not affected (their landing is as before).
//!
//! With the buffer port (`VICTORY_PORT_BUFFERS=1`, `crate::port_buffers`) the
//! buffers alive that the title's own code makes for shaders alone are named
//! too, from their creation on and for as long as they live ([`named`]): no
//! address is given by hand, and what is said above of a wrong range holds
//! for a wrong row of the port's table.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The named ranges, `(start, end)` of title memory, sorted and joined.
pub(crate) fn ranges() -> &'static [(usize, usize)] {
    static RANGES: OnceLock<Vec<(usize, usize)>> = OnceLock::new();
    RANGES.get_or_init(|| {
        let text = std::env::var("VICTORY_CARD_ONLY").unwrap_or_default();
        let ranges = parse(&text);
        if !ranges.is_empty() {
            let named: Vec<String> = ranges.iter().map(|&(a, b)| format!("{a:#x}+{:#x}", b - a)).collect();
            tracing::warn!(
                ranges = ?named,
                "VICTORY_CARD_ONLY: what shaders write in these ranges of title memory is not fetched or landed, and nothing is sent up \
                 over it; the title's CPU reads stale bytes there if it reads them"
            );
        }
        ranges
    })
}

/// Whether any range is named, or may come to be (the buffer port's).
pub(crate) fn on() -> bool {
    !ranges().is_empty() || crate::port_buffers::acting()
}

/// The ranges named now: the switch's, and with the buffer port those of the
/// buffers alive that its table calls shaders-only. Made anew only when the
/// port's buffers changed.
fn named() -> std::sync::Arc<Vec<(usize, usize)>> {
    type Kept = (u64, Option<std::sync::Arc<Vec<(usize, usize)>>>);
    static NAMED: std::sync::RwLock<Kept> = std::sync::RwLock::new((0, None));
    let version = crate::port_buffers::version();
    if let (at, Some(named)) = &*NAMED.read().unwrap_or_else(|e| e.into_inner())
        && *at == version
    {
        return named.clone();
    }
    let ported = if crate::port_buffers::acting() { crate::port_buffers::alive(crate::port_buffers::Kind::ShadersOnly) } else { Vec::new() };
    let named = std::sync::Arc::new(with(ranges(), ported));
    *NAMED.write().unwrap_or_else(|e| e.into_inner()) = (version, Some(named.clone()));
    named
}

/// `fixed` (sorted, joined) and `more`, sorted and joined.
fn with(fixed: &[(usize, usize)], more: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let mut all = fixed.to_vec();
    all.extend(more.into_iter().filter(|r| r.0 < r.1));
    all.sort_unstable();
    let mut joined: Vec<(usize, usize)> = Vec::with_capacity(all.len());
    for (a, b) in all {
        match joined.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => joined.push((a, b)),
        }
    }
    joined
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

/// Since the last line: bytes of declared shader writes left on the card (not
/// compared, fetched or landed), and bytes not sent up.
static CUT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The declared shader writes `[from, to)` (title addresses) to compare and
/// fetch: without the named ranges.
pub(crate) fn to_fetch(from: usize, to: usize) -> Vec<(usize, usize)> {
    if !on() {
        return vec![(from, to)];
    }
    let kept = outside_of(&named(), from, to);
    let left: usize = (to - from) - kept.iter().map(|r| r.1 - r.0).sum::<usize>();
    CUT[0].fetch_add(left as u64, Relaxed);
    kept
}

/// The offsets `runs` of a copy at title address `start` that are to go up,
/// without the named ranges if shaders were ever declared to write the copy
/// (`written`).
pub(crate) fn cut_sends(start: usize, written: bool, runs: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    if !written || !on() {
        return runs;
    }
    cut_sends_of(&named(), start, runs)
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

/// For the frame-rate line, over `frames` frames.
#[cfg(feature = "diagnostics")]
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let mb = |i: usize| CUT[i].swap(0, Relaxed) as f64 / 1e6 / frames.max(1.0);
    tracing::info!(
        "VICTORY_CARD_ONLY per frame: {:.2} MB of declared shader writes left on the card (not compared, fetched or landed), {:.2} MB of the CPU's side \
         not sent up over them",
        mb(0),
        mb(1)
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_read_as_the_traffic_line_prints_them() {
        assert_eq!(
            parse("0x960710000+0x2d00000, 0xaeaf30000+0x1cc000,0xaeb1f0000+0x1cc000"),
            [(0x9_6071_0000, 0x9_6341_0000), (0xa_eaf3_0000, 0xa_eb0f_c000), (0xa_eb1f_0000, 0xa_eb3b_c000)]
        );
        // Decimal, overlapping and touching ranges join; what is not a range
        // is left out.
        assert_eq!(parse("100+50,140+20,160+1,nonsense,5+0,7"), [(100, 161)]);
        assert!(parse("").is_empty());
        assert_eq!(number("0X1f"), Some(31));
    }

    #[test]
    fn the_named_ranges_are_cut_out() {
        let named = [(100, 200), (300, 400)];
        assert_eq!(outside_of(&named, 0, 1000), [(0, 100), (200, 300), (400, 1000)]);
        assert_eq!(outside_of(&named, 150, 350), [(200, 300)]);
        assert!(outside_of(&named, 120, 180).is_empty());
        assert_eq!(outside_of(&named, 400, 450), [(400, 450)]);
        assert_eq!(outside_of(&[], 5, 9), [(5, 9)]);
    }

    /// The buffer port's buffers join the ranges named by hand: sorted,
    /// touching and overlapping ones one range, empty ones left out.
    #[test]
    fn the_ports_buffers_join_the_named_ranges() {
        let fixed = [(100, 200), (300, 400)];
        assert_eq!(with(&fixed, vec![]), fixed);
        assert_eq!(with(&fixed, vec![(500, 600), (10, 20), (200, 250), (390, 450), (7, 7)]), [(10, 20), (100, 250), (300, 450), (500, 600)]);
        assert_eq!(with(&[], vec![(5, 9), (1, 5)]), [(1, 9)]);
        // What is cut out of a declared write then is the port's buffer too.
        assert_eq!(outside_of(&with(&fixed, vec![(500, 600)]), 450, 700), [(450, 500), (600, 700)]);
    }

    /// Sends are offsets in the copy; the ranges are title addresses.
    #[test]
    fn sends_over_named_memory_are_cut_by_title_address() {
        let named = [(0x1100, 0x1300)];
        let start = 0x1000;
        assert_eq!(cut_sends_of(&named, start, vec![(0, 0x80), (0xf0, 0x400), (0x500, 0x600)]), [(0, 0x80), (0xf0, 0x100), (0x300, 0x400), (0x500, 0x600)]);
        assert!(cut_sends_of(&named, start, vec![(0x100, 0x300)]).is_empty());
    }
}
