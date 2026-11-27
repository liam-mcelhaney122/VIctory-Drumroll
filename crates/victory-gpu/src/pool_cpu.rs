//! The title's pool of frame blocks as memory only the processor writes, with
//! renderer port 1 off (`VICTORY_POOL_CPU=1`, off by default; with
//! `VICTORY_AB` naming it, on and off while the title runs).
//!
//! What is known (`re_notes/alloc.md`, `re_notes/pools.md` section 4): the
//! first 27 MiB of the title's 174 MB graphics buffer are its frame
//! allocator's pool, blocks a render context takes, writes on the processor
//! (constants, tables' copies, list nodes) and gives back with a fence. No
//! shader of the title writes there: run `pools-map-2` found 0 of those 432
//! blocks written by shaders in 60 frames. Yet with port 1 off the buffer is
//! a host copy in the card's memory, and every pipeline that binds all of it
//! for unordered access (seven, about twelve times a frame) declares the
//! pool written too. So for the pool the layer pays what shader writes cost:
//! the title's bytes put in under the flights' writes one changed run at a
//! time (`Shadow::merge_under_writes`), the compare after the lists, the
//! fills of constants out of it done on the card instead of on the processor
//! (`host::card_steps`), the fetch and landing of what a compare flags.
//!
//! What this does: a declared shader write is cut where it covers the pool
//! (`Shadow::gpu_writes`), so none of that is asked for the pool. Everything
//! else stays: the title's writes there still go up with the refreshes that
//! read it, as for any memory the processor writes.
//!
//! The nets. With the switch named (on or off) the layer counts, per frame,
//! the pieces of the pool the compare found changed on the card and the
//! bytes their landing put into title memory: in phases with the switch off
//! the pool is compared as before, so that is the census of what shaders
//! write there (the bar is zero). With it on one slice of the pool of
//! [`SLICE`] bytes, a different one every frame, is left declared, so the
//! check goes on (all of the pool in 27 frames). A slice the check finds
//! written is logged with its address.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

// The second switch, `VICTORY_POOL_EARLY=1` (off by default; with
// `VICTORY_AB`, on and off while the title runs): a root constant's copy
// whose source lies wholly in the pool is made when the draw is recorded,
// on the thread that records the list, and the list gets no step for it
// (as `VICTORY_ROOT_EARLY` does for every root constant, which leans on the
// same reading for memory it was not checked for). What it leans on, read
// in the title (`re_notes/alloc.md` 1.3, 1.4): the title copies a draw's
// constants into a block before it writes the view that names them, a block
// is written only by the context that holds it, and it is not taken again
// before the card has passed the fence of the submission that carried the
// lists recorded from it. The census run `alloc-census` compared 618,000
// fills out of the pool at submission with their bytes at recording: none
// differed. The net here: one copy in [`CHECK_EVERY`] is compared again at
// the submission with what the title holds then ([`early_checked`]).

/// The slice of the pool left declared in a frame while the switch acts.
pub(crate) const SLICE: usize = 1 << 20;

/// Whether declared shader writes are cut where they cover the pool.
pub(crate) fn acting() -> bool {
    crate::opted!("VICTORY_POOL_CPU")
}

/// Whether the switch is named at all (its counts are kept then).
pub(crate) fn asked() -> bool {
    #[cfg(feature = "diagnostics")]
    if crate::ab::bit("VICTORY_POOL_CPU").is_some() {
        return true;
    }
    crate::switch::on("VICTORY_POOL_CPU")
}

/// The pool, once the title has set it up: its two addresses (where the
/// title writes it, where it tells the card it lies) and its bytes. Read
/// from the title's globals once (`crate::port_alloc::pool`); the title sets
/// the pool up once (title+0x247ac20 has one caller).
static SPAN: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

pub(crate) fn span() -> Option<(usize, usize, usize)> {
    let bytes = SPAN[2].load(Relaxed);
    if bytes != 0 {
        return Some((SPAN[0].load(Relaxed), SPAN[1].load(Relaxed), bytes));
    }
    let pool = crate::port_alloc::pool()?;
    SPAN[0].store(pool.base, Relaxed);
    SPAN[1].store(pool.card, Relaxed);
    SPAN[2].store(pool.bytes(), Relaxed);
    Some((pool.base, pool.card, pool.bytes()))
}

/// Whether `[from, to)` touches the pool at either of its addresses.
fn touches(span: (usize, usize, usize), from: usize, to: usize) -> bool {
    let (base, card, bytes) = span;
    [base, card].iter().any(|&b| from < b.saturating_add(bytes) && to > b)
}

/// The holes cut out of declarations in `frame`: the pool at each of its
/// addresses, less the frame's check slice if `check`.
pub(crate) fn holes(span: (usize, usize, usize), frame: u64, check: bool) -> Vec<(usize, usize)> {
    let (base, card, bytes) = span;
    let slices = bytes.div_ceil(SLICE).max(1);
    let k = (frame % slices as u64) as usize;
    let mut out = Vec::with_capacity(4);
    for b in if base == card { vec![base] } else { vec![base, card] } {
        let end = b.saturating_add(bytes);
        if check {
            let (s, e) = (b + k * SLICE, (b + (k + 1) * SLICE).min(end));
            out.extend([(b, s), (e, end)].into_iter().filter(|r| r.0 < r.1));
        } else {
            out.push((b, end));
        }
    }
    out.sort_unstable();
    out
}

/// `[from, to)` less the `holes` (sorted, not overlapping): what is left, in
/// order.
pub(crate) fn outside(from: usize, to: usize, holes: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = from;
    for &(a, e) in holes {
        if e <= at || a >= to {
            continue;
        }
        if a > at {
            out.push((at, a));
        }
        at = at.max(e);
        if at >= to {
            break;
        }
    }
    if at < to {
        out.push((at, to));
    }
    out
}

/// A declared shader write of `len` bytes at `address`: `None` to declare it
/// as it is, else the parts to declare (maybe none).
pub(crate) fn declared(address: usize, len: usize) -> Option<Vec<(usize, usize)>> {
    let span = span()?;
    let to = address.saturating_add(len);
    if !touches(span, address, to) || !acting() {
        return None;
    }
    let parts = outside(address, to, &holes(span, crate::frame::current(), true));
    let kept: usize = parts.iter().map(|p| p.1 - p.0).sum();
    COUNTS[CUT].fetch_add(1, Relaxed);
    COUNTS[CUT_BYTES].fetch_add((len - kept) as u64, Relaxed);
    Some(parts.into_iter().map(|(a, e)| (a, e - a)).collect())
}

const CUT: usize = 0;
const CUT_BYTES: usize = 1;
const FLAGGED_POOL: usize = 2;
const FLAGGED_REST: usize = 3;
const LANDED_POOL: usize = 4;
const LANDED_REST: usize = 5;
const UNDER_POOL: usize = 6;
const UNDER_POOL_BYTES: usize = 7;
const UNDER_REST: usize = 8;
const UNDER_REST_BYTES: usize = 9;
const SENT_POOL: usize = 10;
const SENT_REST: usize = 11;
const FLAGGED_ON: usize = 12;
const LANDED_ON: usize = 13;
const PHASE_ON: usize = 14;
const PHASE_ALL: usize = 15;

/// Since the last frame line, see the constants' names; pieces and bytes.
static COUNTS: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];

/// Since the start: pieces of the pool found written, bytes landed there.
static EVER: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Where `[from, to)` lies against the pool: `Some(true)` in it, `Some(false)`
/// in the copy that holds it but outside (`copy` is that copy's span),
/// `None` neither.
fn place(copy: (u64, u64), from: usize, to: usize) -> Option<bool> {
    let span = span()?;
    if touches(span, from, to) {
        return Some(true);
    }
    let (start, len) = (copy.0 as usize, copy.1 as usize);
    touches(span, start, start + len).then_some(false)
}

/// The compare flagged the piece `[from, to)` (title memory) of `copy`.
pub(crate) fn flagged(copy: (u64, u64), from: usize, to: usize) {
    if !asked() {
        return;
    }
    match place(copy, from, to) {
        Some(true) => {
            COUNTS[FLAGGED_POOL].fetch_add(1, Relaxed);
            if acting() {
                COUNTS[FLAGGED_ON].fetch_add(1, Relaxed);
            }
            let n = EVER[0].fetch_add(1, Relaxed) + 1;
            if n <= 16 || n.is_power_of_two() {
                tracing::warn!(
                    from = format_args!("{from:#x}"),
                    to = format_args!("{to:#x}"),
                    n,
                    acting = acting(),
                    "the title's pool of frame blocks: a piece the compare found changed on the card (VICTORY_POOL_CPU's census)"
                );
            }
        }
        Some(false) => {
            COUNTS[FLAGGED_REST].fetch_add(1, Relaxed);
        }
        None => {}
    }
}

/// The landing of a flagged piece put `bytes` into title memory at `[from, to)` of `copy`.
pub(crate) fn landed(copy: (u64, u64), from: usize, to: usize, bytes: usize) {
    if !asked() || bytes == 0 {
        return;
    }
    match place(copy, from, to) {
        Some(true) => {
            COUNTS[LANDED_POOL].fetch_add(bytes as u64, Relaxed);
            if acting() {
                COUNTS[LANDED_ON].fetch_add(bytes as u64, Relaxed);
            }
            EVER[1].fetch_add(bytes as u64, Relaxed);
        }
        Some(false) => {
            COUNTS[LANDED_REST].fetch_add(bytes as u64, Relaxed);
        }
        None => {}
    }
}

/// The title's bytes of a page at `at` were put in under flights' writes:
/// `runs` changed runs, `bytes` bytes.
pub(crate) fn under(copy: (u64, u64), at: usize, runs: usize, bytes: u64) {
    if !asked() {
        return;
    }
    match place(copy, at, at + 1) {
        Some(true) => {
            COUNTS[UNDER_POOL].fetch_add(runs as u64, Relaxed);
            COUNTS[UNDER_POOL_BYTES].fetch_add(bytes, Relaxed);
        }
        Some(false) => {
            COUNTS[UNDER_REST].fetch_add(runs as u64, Relaxed);
            COUNTS[UNDER_REST_BYTES].fetch_add(bytes, Relaxed);
        }
        None => {}
    }
}

/// Ranges of `copy` (offsets in it) go up to its side in the card's memory.
pub(crate) fn sent(copy: (u64, u64), ranges: &[(usize, usize)]) {
    if !asked() {
        return;
    }
    let Some(span) = span() else {
        return;
    };
    let start = copy.0 as usize;
    if !touches(span, start, start + copy.1 as usize) {
        return;
    }
    let pool = holes(span, 0, false);
    for &(a, b) in ranges {
        let (a, b) = (start + a, start + b);
        let rest: usize = outside(a, b, &pool).iter().map(|p| p.1 - p.0).sum();
        COUNTS[SENT_POOL].fetch_add((b - a - rest) as u64, Relaxed);
        COUNTS[SENT_REST].fetch_add(rest as u64, Relaxed);
    }
}

/// A list reads `[address, address + len)` of `copy` (a refresh is asked):
/// wholly in the pool, over a part of it and beside it, or beside it only.
pub(crate) fn read(copy: (u64, u64), address: usize, len: usize) {
    if !asked() {
        return;
    }
    let Some(span) = span() else {
        return;
    };
    let start = copy.0 as usize;
    if !touches(span, start, start + copy.1 as usize) {
        return;
    }
    HEAP[0].store(start, Relaxed);
    HEAP[1].store(copy.1 as usize, Relaxed);
    let end = address.saturating_add(len);
    let rest: usize = outside(address, end, &holes(span, 0, false)).iter().map(|p| p.1 - p.0).sum();
    let i = if rest == 0 {
        0
    } else if rest < len {
        1
    } else {
        2
    };
    READS[i].fetch_add(1, Relaxed);
    READS[3 + i].fetch_add(len as u64, Relaxed);
}

/// Refreshes asked of the copy that holds the pool: wholly in it, over it
/// and beside it, beside it; then their bytes.
static READS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// Once a submission is prepared: whether the switch acted, for the share
/// of the line's time it did.
pub(crate) fn submission() {
    if asked() {
        COUNTS[PHASE_ALL].fetch_add(1, Relaxed);
        if acting() {
            COUNTS[PHASE_ON].fetch_add(1, Relaxed);
        }
    }
}

/// Of the root constants' copies made early, one in this many is compared
/// again at the submission.
pub(crate) const CHECK_EVERY: u64 = 32;

/// Whether `[src, src + len)` lies wholly in the pool, at either address.
fn holds(span: (usize, usize, usize), src: usize, len: usize) -> bool {
    let (base, card, bytes) = span;
    len != 0 && [base, card].iter().any(|&b| src >= b && src - b < bytes && len <= bytes - (src - b))
}

/// Whether the root constants' copy of `len` bytes at `src` is made now
/// (`VICTORY_POOL_EARLY`): its source lies wholly in the pool.
pub(crate) fn early(src: usize, len: usize) -> bool {
    let pooled = span().is_some_and(|span| holds(span, src, len));
    if early_asked() {
        EARLY_COUNTS[if pooled { 0 } else { 1 }].fetch_add(1, Relaxed);
        EARLY_COUNTS[if pooled { 2 } else { 3 }].fetch_add(len as u64, Relaxed);
        if !pooled {
            BANDS[band(src, HEAP[0].load(Relaxed), HEAP[1].load(Relaxed))].fetch_add(1, Relaxed);
        }
    }
    pooled && crate::opted!("VICTORY_POOL_EARLY")
}

pub(crate) fn early_asked() -> bool {
    #[cfg(feature = "diagnostics")]
    if crate::ab::bit("VICTORY_POOL_EARLY").is_some() {
        return true;
    }
    crate::switch::on("VICTORY_POOL_EARLY")
}

/// Whether the copy just made early is to be compared at the submission.
pub(crate) fn check_due() -> bool {
    EARLY_COUNTS[4].fetch_add(1, Relaxed) % CHECK_EVERY == 0
}

/// At the submission: the copy made early at `copy` against title memory at
/// `title`, `len` bytes.
pub(crate) fn early_checked(copy: usize, title: usize, len: usize) {
    let mut now = vec![0u8; len];
    if !crate::host::read_into(title as *const u8, &mut now) {
        EARLY_COUNTS[7].fetch_add(1, Relaxed);
        return;
    }
    // SAFETY: the list's own mapped memory, which it holds until it is reset
    // (after this step has run), `len` bytes of it.
    let made = unsafe { std::slice::from_raw_parts(copy as *const u8, len) };
    EARLY_COUNTS[5].fetch_add(1, Relaxed);
    if made != &now[..] {
        let n = EARLY_COUNTS[6].fetch_add(1, Relaxed) + 1;
        if n <= 16 || n.is_power_of_two() {
            let first = made.iter().zip(&now).position(|(a, b)| a != b).unwrap_or(0);
            tracing::warn!(
                title = format_args!("{title:#x}"),
                len,
                first,
                n,
                "the title's pool of frame blocks: a root constant copied when recorded differs from the title's bytes at the submission \
                 (VICTORY_POOL_EARLY's check)"
            );
        }
    }
}

/// The copy that holds the pool (start, bytes; 0: not seen yet), as its
/// refreshes name it.
static HEAP: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

/// Bands of [`BANDS`]: one per MiB of that copy, and the last for memory
/// outside it.
const OUTSIDE: usize = 192;

/// Root constants' copies not out of the pool, by where their source lies.
static BANDS: [AtomicU64; OUTSIDE + 1] = [const { AtomicU64::new(0) }; OUTSIDE + 1];

/// The band of a source at `src`, for the copy at `start` of `len` bytes.
fn band(src: usize, start: usize, len: usize) -> usize {
    if len == 0 || src < start || src - start >= len {
        return OUTSIDE;
    }
    ((src - start) >> 20).min(OUTSIDE - 1)
}

/// Root constants' copies: out of the pool, not, their bytes; copies made
/// early since the start (the check's turn); compared at submission, of
/// them other bytes, title memory not there.
static EARLY_COUNTS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

/// For the frame-rate line.
pub(crate) fn log(frames: f64) {
    if early_asked() {
        let e: Vec<u64> = [0, 1, 2, 3, 5, 6, 7].iter().map(|&i| EARLY_COUNTS[i].swap(0, Relaxed)).collect();
        tracing::info!(
            "root constants out of the title's pool of frame blocks (VICTORY_POOL_EARLY is {}): {:.0} copies a frame ({:.1} KB) out of the pool, \
             {:.0} ({:.1} KB) out of other memory; compared again at the submission {:.1} a frame, {:.2} of them with other bytes, {:.2} not \
             readable",
            if crate::opted!("VICTORY_POOL_EARLY") { "on" } else { "off" },
            e[0] as f64 / frames.max(1e-9),
            e[2] as f64 / 1024.0 / frames.max(1e-9),
            e[1] as f64 / frames.max(1e-9),
            e[3] as f64 / 1024.0 / frames.max(1e-9),
            e[4] as f64 / frames.max(1e-9),
            e[5] as f64 / frames.max(1e-9),
            e[6] as f64 / frames.max(1e-9),
        );
    }
    if early_asked() {
        let b: Vec<u64> = BANDS.iter().map(|n| n.swap(0, Relaxed)).collect();
        let mut top: Vec<(u64, usize)> = b[..OUTSIDE].iter().enumerate().filter(|&(_, &n)| n > 0).map(|(i, &n)| (n, i)).collect();
        top.sort_unstable_by(|a, b| b.cmp(a));
        let named: Vec<String> =
            top.iter().take(12).map(|&(n, i)| format!("+{:#x}: {:.0}", i << 20, n as f64 / frames.max(1e-9))).collect();
        tracing::info!(
            "root constants not out of the pool, per frame, by where their source lies (VICTORY_POOL_EARLY's census): {:.0} outside the copy that holds the pool, {:.0} in it past the pool; by MiB of that copy: {}",
            b[OUTSIDE] as f64 / frames.max(1e-9),
            b[..OUTSIDE].iter().sum::<u64>() as f64 / frames.max(1e-9),
            named.join(", "),
        );
    }
    if !asked() {
        return;
    }
    let c: Vec<u64> = COUNTS.iter().map(|n| n.swap(0, Relaxed)).collect();
    let per = |n: u64| n as f64 / frames.max(1e-9);
    let mb = |n: u64| n as f64 / 1e6 / frames.max(1e-9);
    let span = span();
    let r: Vec<u64> = READS.iter().map(|n| n.swap(0, Relaxed)).collect();
    tracing::info!(
        "refreshes asked of the copy that holds the title's pool of frame blocks, per frame (VICTORY_POOL_CPU's census): {:.0} wholly in the pool ({:.1} MB), {:.0} over the pool and beside it ({:.1} MB), {:.0} beside it ({:.1} MB)",
        per(r[0]),
        mb(r[3]),
        per(r[1]),
        mb(r[4]),
        per(r[2]),
        mb(r[5]),
    );
    tracing::info!(
        "the title's pool of frame blocks as processor-only memory (VICTORY_POOL_CPU, on in {} of {} submissions): {:.0} declarations cut, {:.1} MB \
         of them; the compare found {:.2} pieces of the pool changed ({:.2} while acting, the check slice), {:.1} of the rest of its copy; landed \
         {:.4} MB in the pool ({:.4} while acting), {:.2} MB in the rest; put in under flights' writes {:.0} runs ({:.2} MB) in the pool, {:.0} \
         ({:.2} MB) in the rest; sent up {:.2} MB into the pool, {:.2} MB into the rest; since the start {} pieces of the pool found changed, {} \
         bytes landed there; the pool {}",
        c[PHASE_ON],
        c[PHASE_ALL],
        per(c[CUT]),
        mb(c[CUT_BYTES]),
        per(c[FLAGGED_POOL]),
        per(c[FLAGGED_ON]),
        per(c[FLAGGED_REST]),
        mb(c[LANDED_POOL]),
        mb(c[LANDED_ON]),
        mb(c[LANDED_REST]),
        per(c[UNDER_POOL]),
        mb(c[UNDER_POOL_BYTES]),
        per(c[UNDER_REST]),
        mb(c[UNDER_REST_BYTES]),
        mb(c[SENT_POOL]),
        mb(c[SENT_REST]),
        EVER[0].load(Relaxed),
        EVER[1].load(Relaxed),
        match span {
            Some((base, card, bytes)) => format!("at {base:#x} (the card's {card:#x}), {bytes:#x} bytes"),
            None => "not known yet".to_owned(),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const POOL: (usize, usize, usize) = (0x3909_0000, 0x3909_0000, 216 << 17);

    #[test]
    fn a_declaration_of_the_whole_buffer_loses_the_pool_and_keeps_the_check_slice() {
        let (base, _, bytes) = POOL;
        let whole = (base, base + 0xae0_0000);
        let holes = holes(POOL, 5, true);
        assert_eq!(holes, vec![(base, base + 5 * SLICE), (base + 6 * SLICE, base + bytes)]);
        let parts = outside(whole.0, whole.1, &holes);
        assert_eq!(parts, vec![(base + 5 * SLICE, base + 6 * SLICE), (base + bytes, whole.1)]);
        // Without the check slice only what lies past the pool is left.
        assert_eq!(outside(whole.0, whole.1, &super::holes(POOL, 5, false)), vec![(base + bytes, whole.1)]);
    }

    #[test]
    fn every_slice_of_the_pool_is_checked_in_turn() {
        let (base, _, bytes) = POOL;
        let slices = bytes.div_ceil(SLICE);
        let mut seen = vec![false; slices];
        for frame in 0..slices as u64 {
            let left = outside(base, base + bytes, &holes(POOL, frame, true));
            assert_eq!(left.len(), 1);
            let (a, e) = left[0];
            assert_eq!((a - base) % SLICE, 0);
            assert!(e - a <= SLICE);
            seen[(a - base) / SLICE] = true;
        }
        assert!(seen.iter().all(|&s| s));
    }

    #[test]
    fn ranges_beside_the_pool_or_in_it_come_out_as_they_should() {
        let (base, _, bytes) = POOL;
        let h = holes(POOL, 0, false);
        // Wholly outside: as it was.
        assert_eq!(outside(base + bytes, base + bytes + 64, &h), vec![(base + bytes, base + bytes + 64)]);
        assert_eq!(outside(base - 64, base, &h), vec![(base - 64, base)]);
        // Wholly inside: nothing.
        assert!(outside(base + 16, base + 4096, &h).is_empty());
        // Across either edge: the part outside.
        assert_eq!(outside(base - 64, base + 64, &h), vec![(base - 64, base)]);
        assert_eq!(outside(base + bytes - 64, base + bytes + 64, &h), vec![(base + bytes, base + bytes + 64)]);
        // Over it whole: both sides.
        assert_eq!(outside(base - 64, base + bytes + 64, &h), vec![(base - 64, base), (base + bytes, base + bytes + 64)]);
    }

    #[test]
    fn only_what_lies_wholly_in_the_pool_is_held() {
        let (base, _, bytes) = POOL;
        assert!(holds(POOL, base, 256));
        assert!(holds(POOL, base + bytes - 256, 256));
        assert!(!holds(POOL, base + bytes - 255, 256));
        assert!(!holds(POOL, base - 16, 256));
        assert!(!holds(POOL, base, 0));
        assert!(!holds(POOL, base + bytes, 16));
    }

    #[test]
    fn sources_fall_in_their_mib_or_outside() {
        assert_eq!(band(0x1000_0000, 0x1000_0000, 0xae0_0000), 0);
        assert_eq!(band(0x1000_0000 + (5 << 20) + 7, 0x1000_0000, 0xae0_0000), 5);
        assert_eq!(band(0x1000_0000 + 0xae0_0000, 0x1000_0000, 0xae0_0000), OUTSIDE);
        assert_eq!(band(0x0fff_ffff, 0x1000_0000, 0xae0_0000), OUTSIDE);
        assert_eq!(band(0x1000_0000, 0, 0), OUTSIDE);
    }

    #[test]
    fn a_pool_told_to_the_card_elsewhere_is_cut_at_both_addresses() {
        let pool = (0x1000_0000, 0x2000_0000, 0x10_0000);
        let h = holes(pool, 0, false);
        assert_eq!(h, vec![(0x1000_0000, 0x1010_0000), (0x2000_0000, 0x2010_0000)]);
        assert!(touches(pool, 0x2000_0000, 0x2000_0010));
        assert!(!touches(pool, 0x1010_0000, 0x2000_0000));
    }
}
