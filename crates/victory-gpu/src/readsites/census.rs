//! The read census of `VICTORY_READ_SITES` (`VICTORY_READ_SITES_CENSUS=1`):
//! for the title's first read of each guarded page in a frame, who read it
//! (the instruction and the return address above it) and whose bytes the page
//! held (the last writer the census saw: a landing of what the card wrote, by
//! the title buffer's class there, or the title itself).
//!
//! Why: the decision whether the write-combined heap at `0x948a00000` can lie
//! in card memory of ours (`re_notes/submitpath.md` 7). There a processor
//! read costs 0.8 to 3.4 microseconds a load (Resizable BAR on this PC), so
//! what the title reads back of it decides.
//!
//! What it observes: one guard fault per page and frame (`readsites`), the
//! page's first touch by code that is not the layer's copies. Not observed:
//! the loads after the first in the frame, the bytes a load reads, a second
//! reader of the page in the frame. "Bytes" below are pages times 4 KiB: an
//! upper bound of what was touched, not what was read. Whose bytes: a page a
//! landing wrote ([`landing`]) counts as the card's until the title's first
//! write of a later frame faults on it (a title write after a read in the
//! same frame is not seen, and leaves it the card's).
//!
//! Cost: per counted fault the system's dispatch of the guard fault (not
//! measured here; some microseconds) and this module's work, which is
//! measured (the stack walk is most of it); per frame the guards set again
//! over every page of the ranges, measured too ([`ARMING`]).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whose bytes a page held when the title read it.
pub(super) const WHOSE: [&str; 4] = ["the title's own", "landed, read-back class", "landed, unknown class", "landed, another class"];

/// The slot of [`WHOSE`] for a read of a page that was landed (`Some` with
/// the title buffer's class there, `None` inside the option: no buffer known)
/// or not (`None`).
pub(super) fn whose(landed: Option<Option<crate::port_classes::Class>>) -> usize {
    use crate::port_classes::Class;
    match landed {
        None => 0,
        Some(Some(Class::ReadBack)) => 1,
        Some(Some(Class::Unknown)) => 2,
        Some(_) => 3,
    }
}

/// The table's slots: (instruction, caller) pairs kept a window.
const SLOTS: usize = 4096;
/// Places looked at before a pair is counted as lost.
const PROBES: usize = 64;

/// A pair's words: key (0: free), instruction, caller, then a count per
/// [`WHOSE`].
const WORDS: usize = 3 + WHOSE.len();

pub(super) struct Table {
    slots: Box<[[AtomicU64; WORDS]]>,
    lost: AtomicU64,
}

impl Table {
    pub(super) fn new() -> Table {
        Table { slots: (0..SLOTS).map(|_| [const { AtomicU64::new(0) }; WORDS]).collect(), lost: AtomicU64::new(0) }
    }

    fn key(instruction: usize, caller: usize) -> u64 {
        let mut k = (instruction as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (caller as u64).rotate_left(29).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
        k ^= k >> 31;
        k | 1
    }

    /// Counts one read of `instruction` under `caller` for `whose`; takes no
    /// lock and allocates nothing (from inside the exception handler).
    pub(super) fn count(&self, instruction: usize, caller: usize, whose: usize) {
        let key = Self::key(instruction, caller);
        let start = (key >> 7) as usize % SLOTS;
        for probe in 0..PROBES {
            let slot = &self.slots[(start + probe) % SLOTS];
            let found = match slot[0].compare_exchange(0, key, Relaxed, Relaxed) {
                Ok(_) => {
                    slot[1].store(instruction as u64, Relaxed);
                    slot[2].store(caller as u64, Relaxed);
                    true
                }
                Err(k) => k == key,
            };
            if found {
                slot[3 + whose.min(WHOSE.len() - 1)].fetch_add(1, Relaxed);
                return;
            }
        }
        self.lost.fetch_add(1, Relaxed);
    }

    /// The pairs, the most read first: instruction, caller, counts; and the
    /// reads lost for a full table. The table is emptied.
    pub(super) fn take(&self) -> (Vec<(usize, usize, [u64; WHOSE.len()])>, u64) {
        let mut out = Vec::new();
        for slot in self.slots.iter() {
            if slot[0].swap(0, Relaxed) == 0 {
                continue;
            }
            let mut counts = [0u64; WHOSE.len()];
            for (i, c) in counts.iter_mut().enumerate() {
                *c = slot[3 + i].swap(0, Relaxed);
            }
            out.push((slot[1].swap(0, Relaxed) as usize, slot[2].swap(0, Relaxed) as usize, counts));
        }
        out.sort_unstable_by_key(|p| std::cmp::Reverse(p.2.iter().sum::<u64>()));
        (out, self.lost.swap(0, Relaxed))
    }
}

/// Since the window began: reads counted per [`WHOSE`], nanoseconds of this
/// module's work in the handler, reads counted.
pub(super) static READS: [AtomicU64; WHOSE.len()] = [const { AtomicU64::new(0) }; WHOSE.len()];
/// The same for reads by code outside the title's image whose caller is
/// outside it too: the layer's own (run combined3: `VCRUNTIME140` copies
/// called from `victory.exe`, 2.45 of 3.5 a frame, were counted as the
/// title's). Not part of the rule's P: they are ours to change.
pub(super) static OURS: [AtomicU64; WHOSE.len()] = [const { AtomicU64::new(0) }; WHOSE.len()];

/// Whether a read by `instruction` under `caller` is the layer's own: neither
/// lies in the title's image (`title`: its start and bytes). A copy routine of
/// the system the title calls has the title as its caller. Pure.
pub(super) fn ours(instruction: usize, caller: usize, title: Option<(usize, usize)>) -> bool {
    let Some((base, size)) = title else {
        return false;
    };
    let inside = |at: usize| base <= at && at - base < size;
    !inside(instruction) && !inside(caller)
}
pub(super) static HANDLER: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Since the window began: nanoseconds of setting the guards again at each
/// frame, frames.
pub(super) static ARMING: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The census's table, made once.
pub(super) fn table() -> &'static Table {
    static TABLE: std::sync::OnceLock<Table> = std::sync::OnceLock::new();
    TABLE.get_or_init(Table::new)
}

/// Whether the census is asked for.
pub(super) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_READ_SITES_CENSUS").is_ok_and(|v| v.trim() == "1"))
}

/// The return address above `instruction`, from inside the exception handler
/// (as `crate::writers` finds it); 0 if the walk does not reach it.
pub(super) fn caller_of(instruction: usize) -> usize {
    let mut frames = [0usize; 24];
    // SAFETY: room for that many return addresses.
    let n = unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace(0, frames.len() as u32, frames.as_mut_ptr().cast(), std::ptr::null_mut())
    } as usize;
    frames[..n].iter().position(|&f| f == instruction).and_then(|i| frames.get(i + 1).filter(|_| i + 1 < n)).copied().unwrap_or(0)
}

/// A title read counted: `whose` its slot of [`WHOSE`], `began` when the
/// handler's part of it started.
pub(super) fn read(instruction: usize, whose: usize, began: std::time::Instant) {
    let caller = caller_of(instruction);
    table().count(instruction, caller, whose);
    let counts = if ours(instruction, caller, crate::callers::title()) { &OURS } else { &READS };
    counts[whose.min(WHOSE.len() - 1)].fetch_add(1, Relaxed);
    HANDLER[0].fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
    HANDLER[1].fetch_add(1, Relaxed);
}

/// The decision rule of `re_notes/submitpath.md` 7: the loads a frame that a
/// redirect to card memory may cost at most before it loses `gain_us` of the
/// chain, at `us_per_load` a load. Pure.
pub(crate) fn loads_at_break_even(gain_us: f64, us_per_load: f64) -> f64 {
    if us_per_load <= 0.0 { f64::INFINITY } else { gain_us / us_per_load }
}

/// The census of a window for the log: per frame over `frames`, with the
/// pages read over the window (`distinct`), `name` naming an address.
pub(super) fn said(frames: u64, distinct: u64, name: impl Fn(usize) -> String) -> Vec<String> {
    let f = frames.max(1) as f64;
    let reads: Vec<u64> = READS.iter().map(|r| r.swap(0, Relaxed)).collect();
    let ours: Vec<u64> = OURS.iter().map(|r| r.swap(0, Relaxed)).collect();
    let all: u64 = reads.iter().sum();
    let (handler_ns, counted) = (HANDLER[0].swap(0, Relaxed), HANDLER[1].swap(0, Relaxed));
    let (arming_ns, armed) = (ARMING[0].swap(0, Relaxed), ARMING[1].swap(0, Relaxed));
    let (pairs, lost) = table().take();
    let split: Vec<String> = WHOSE.iter().zip(&reads).map(|(w, n)| format!("{w} {:.1}", *n as f64 / f)).collect();
    let ours_split: Vec<String> = WHOSE.iter().zip(&ours).map(|(w, n)| format!("{w} {:.1}", *n as f64 / f)).collect();
    let mut out = vec![format!(
        "read census (VICTORY_READ_SITES_CENSUS) over {frames} frames: {:.1} first reads of a page a frame by the title ({:.0} KB a frame at most), {distinct} \
         different pages over the window ({:.1} MB at most); whose bytes, a frame: {}; this module's work {:.2} us a read ({:.2} ms a frame), the guards set \
         again {:.2} ms a frame ({armed} times); {lost} reads lost for a full table; by the layer's own code (not the title's, not in the rule), a frame: {}",
        all as f64 / f,
        all as f64 * 4.0 / f,
        distinct as f64 * 4096.0 / 1e6,
        split.join(", "),
        handler_ns as f64 / 1e3 / counted.max(1) as f64,
        handler_ns as f64 / 1e6 / f,
        arming_ns as f64 / 1e6 / armed.max(1) as f64,
        ours_split.join(", "),
    )];
    // The decision rule's figures for these reads (`re_notes/submitpath.md` 7).
    let p = all as f64 / f;
    out.push(format!(
        "read census, the rule: {p:.1} pages a frame from card memory cost {:.2} to {:.2} ms at one load a page and {:.1} to {:.1} ms at 256 \
         (0.8 to 3.4 us a load); break-even for 6 ms of the chain is {:.0} to {:.0} loads a frame",
        p * 0.8 / 1e3,
        p * 3.4 / 1e3,
        p * 256.0 * 0.8 / 1e3,
        p * 256.0 * 3.4 / 1e3,
        loads_at_break_even(6000.0, 3.4),
        loads_at_break_even(6000.0, 0.8),
    ));
    for (instruction, caller, counts) in pairs.iter().take(20) {
        let by: Vec<String> = WHOSE.iter().zip(counts).filter(|(_, n)| **n > 0).map(|(w, n)| format!("{w} {:.2}", *n as f64 / f)).collect();
        out.push(format!(
            "read census: {:.2} pages a frame read first by {} < {}: {}",
            counts.iter().sum::<u64>() as f64 / f,
            name(*instruction),
            if *caller == 0 { "?".to_owned() } else { name(*caller) },
            by.join(", ")
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pairs are counted apart, by whose bytes, and come out the most read
    /// first; the table is empty afterwards.
    #[test]
    fn pairs_are_counted_apart_and_sorted() {
        let t = Table::new();
        for _ in 0..3 {
            t.count(0x1000, 0x2000, 0);
        }
        t.count(0x1000, 0x2000, 1);
        t.count(0x1000, 0x3000, 2);
        t.count(0x5000, 0, 9);
        let (pairs, lost) = t.take();
        assert_eq!(lost, 0);
        assert_eq!(pairs[0], (0x1000, 0x2000, [3, 1, 0, 0]));
        assert!(pairs.contains(&(0x1000, 0x3000, [0, 0, 1, 0])));
        // (A slot past the last is the last.)
        assert!(pairs.contains(&(0x5000, 0, [0, 0, 0, 1])));
        assert!(t.take().0.is_empty());
    }

    /// A full table counts what it cannot keep as lost.
    #[test]
    fn a_full_table_counts_the_lost() {
        let t = Table::new();
        for i in 0..SLOTS + 10 {
            t.count(i * 16 + 1, i, 0);
        }
        let (pairs, lost) = t.take();
        assert_eq!(pairs.len() as u64 + lost, (SLOTS + 10) as u64);
        assert!(lost >= 10);
    }

    /// Whose bytes: not landed is the title's; landed by class.
    #[test]
    fn whose_bytes_by_class() {
        use crate::port_classes::Class;
        assert_eq!(whose(None), 0);
        assert_eq!(whose(Some(Some(Class::ReadBack))), 1);
        assert_eq!(whose(Some(Some(Class::Unknown))), 2);
        assert_eq!(whose(Some(None)), 3);
    }

    /// A read is the layer's when neither the instruction nor its caller lies
    /// in the title's image; unknown image: the title's.
    #[test]
    fn the_layers_reads_are_told_apart() {
        let title = Some((0x1000, 0x1000));
        assert!(ours(0x5000, 0x6000, title));
        assert!(!ours(0x1800, 0x6000, title));
        assert!(!ours(0x5000, 0x1fff, title));
        assert!(ours(0x5000, 0x2000, title));
        assert!(!ours(0x5000, 0x6000, None));
    }

    /// The break-even loads of the decision rule (6 ms of the chain).
    #[test]
    fn break_even_loads() {
        assert_eq!(loads_at_break_even(6000.0, 0.8).round(), 7500.0);
        assert_eq!(loads_at_break_even(6000.0, 3.4).round(), 1765.0);
        assert!(loads_at_break_even(1.0, 0.0).is_infinite());
    }
}
