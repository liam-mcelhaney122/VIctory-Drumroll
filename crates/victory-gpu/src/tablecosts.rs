//! Where the time of descriptor tables goes, by part (`VICTORY_TABLE_COSTS=1`,
//! off by default; diagnostics): the processor's cycle counter read at the
//! seams of `crate::draw::State::tables` and of
//! `crate::descriptor::host::HostHeap::make_listed`, summed per thread and
//! added up every few thousand laps. With the frame line: milliseconds a frame
//! and nanoseconds a time for each part.
//!
//! A lap costs two reads of the counter (some 15 ns on this PC's processor),
//! so the parts' sums are a little high and the whole is slower while this is
//! on: it says where the time goes, not how long a frame takes.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The parts.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Part {
    /// A table's key: its records read and hashed, the list's tables asked.
    Key,
    /// A table of the title's own slots gone through (`table_entry`).
    Own,
    /// A table found again in the list: its entries made readable again.
    Again,
    /// Dynamic slots taken for a table.
    Reserve,
    /// `make_listed`: the thread's views borrowed, the record looked up.
    Look,
    /// `make_listed`: a view made that the list did not have.
    Make,
    /// `make_listed`: the view's descriptor copied to the slot.
    Copy,
    /// `make_listed`: the slot's hold of what it shows.
    Hold,
    /// A slot's view made readable (`readable`) for a table made afresh.
    Readable,
    /// The title's own slot of a view marked and made (`texture_slot_tabled`,
    /// `mirror_after`), and what a slot knows noted.
    Title,
    /// A constant buffer: upload memory, the fill put down, its view made.
    Constant,
    /// A slot made by itself (a view the list does not keep), or made null.
    Other,
    /// A table read where the title has it (`table_in_place`).
    InPlace,
    /// Tables of the title's own slots: their records hashed and their
    /// readiness asked (`own_table`, `OwnTables::ready`, the fill's notes).
    OwnCheck,
    /// An entry of one, skipped (`table_entry`: the slot's quick test and the
    /// list's mark of the view).
    OwnSkipped,
    /// An entry gone through: its slot made or found (`HostHeap::mirror`).
    OwnMirror,
    /// An entry gone through: its view made readable and noted.
    OwnReadable,
    /// Tables bound by the run their fill left (`crate::bindholders`).
    Runs,
}

const PARTS: usize = 18;
const NAMES: [&str; PARTS] = [
    "keys", "own tables", "tables again", "slots taken", "views looked up", "views made", "descriptors copied", "holds",
    "made readable", "title's slots", "constant buffers", "other slots", "in place", "own checked", "own entries skipped",
    "own entries mirrored", "own entries made readable", "bound by runs",
];

/// Whether the parts are timed.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_TABLE_COSTS"))
}

/// Cycles and laps of each part since the last line.
static SUMS: [[AtomicU64; 2]; PARTS] = [const { [const { AtomicU64::new(0) }; 2] }; PARTS];

thread_local! {
    static OWN: std::cell::Cell<([[u64; 2]; PARTS], u32)> = const { std::cell::Cell::new(([[0; 2]; PARTS], 0)) };
}

/// The counter, read when everything before it is done: without the fence a
/// lap that follows a store to the heap's memory or a locked instruction was
/// read early, and its time went to the next part (measured: the copy and the
/// hold of `make_listed` read 4 and 30 ns, the lookup after them 200).
fn cycles() -> u64 {
    // SAFETY: every x86-64 processor has both.
    unsafe {
        core::arch::x86_64::_mm_lfence();
        core::arch::x86_64::_rdtsc()
    }
}

fn add(part: Part, spent: u64) {
    OWN.with(|own| {
        let (mut sums, mut laps) = own.get();
        sums[part as usize][0] += spent;
        sums[part as usize][1] += 1;
        laps += 1;
        if laps >= 4096 {
            give(&sums);
            (sums, laps) = ([[0; 2]; PARTS], 0);
        }
        own.set((sums, laps));
    });
}

fn give(sums: &[[u64; 2]; PARTS]) {
    for (total, own) in SUMS.iter().zip(sums) {
        total[0].fetch_add(own[0], Relaxed);
        total[1].fetch_add(own[1], Relaxed);
    }
}

/// This thread's sums added to the totals now (a thread that ends, a test).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn flush() {
    OWN.with(|own| {
        give(&own.get().0);
        own.set(([[0; 2]; PARTS], 0));
    });
}

/// Whether tables and slots are counted by where they lie in the title's heap
/// (`VICTORY_TABLE_PLACES=1`, off by default; an addition a table).
pub(crate) fn places() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_TABLE_PLACES"))
}

/// Parts of 65,536 slots a heap is counted in (the last: all past them).
const PLACES: usize = 20;

/// Since the last line, by part of the title's heap: tables made afresh
/// there in a heap the host cannot mirror whole; tables made afresh in other
/// heaps; title slots made from a record that changed (`HostHeap::mirror`).
static PLACED: [[AtomicU64; PLACES]; 3] = [const { [const { AtomicU64::new(0) }; PLACES] }; 3];

/// The most slots a title heap with tables made afresh had, and the slots of
/// it the host mirrors.
static HEAP: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// A table was made afresh for the title's table at slot `index` of a heap
/// of `slots` slots, of which the host mirrors `mirrored`.
pub(crate) fn table_at(index: u32, slots: u32, mirrored: u32) {
    let whole = mirrored >= slots;
    PLACED[usize::from(whole)][(index as usize >> 16).min(PLACES - 1)].fetch_add(1, Relaxed);
    if !whole && HEAP[0].fetch_max(u64::from(slots), Relaxed) <= u64::from(slots) {
        HEAP[1].store(u64::from(mirrored), Relaxed);
    }
}

/// Title slot `index` was made from a record that changed.
pub(crate) fn slot_at(index: u32) {
    PLACED[2][(index as usize >> 16).min(PLACES - 1)].fetch_add(1, Relaxed);
}

/// With the frame line.
pub(crate) fn places_line(frames: f64) {
    if !places() {
        return;
    }
    let text = |counts: &[AtomicU64; PLACES]| {
        let per: Vec<String> = counts.iter().map(|c| format!("{:.0}", c.swap(0, Relaxed) as f64 / frames)).collect();
        per.join("/")
    };
    tracing::info!(
        "tables made afresh per frame by where the title's table lies (VICTORY_TABLE_PLACES=1; parts of 65,536 slots from slot 0 on): in the \
         heap of {} slots of which the host mirrors {}: {}; in heaps the host mirrors whole: {}; title slots made from a changed record: {}",
        HEAP[0].load(Relaxed),
        HEAP[1].load(Relaxed),
        text(&PLACED[0]),
        text(&PLACED[1]),
        text(&PLACED[2]),
    );
}

/// A clock that is read at the seams: each [`Clock::lap`] gives the time
/// since the last one (or since the start) to a part. Nothing when the parts
/// are not timed.
pub(crate) struct Clock(Option<u64>);

impl Clock {
    pub(crate) fn start() -> Clock {
        Clock(on().then(cycles))
    }

    #[inline]
    pub(crate) fn lap(&mut self, part: Part) {
        if let Some(last) = self.0 {
            let now = cycles();
            add(part, now.wrapping_sub(last));
            self.0 = Some(now);
        }
    }

    /// The time since the last lap is another clock's (a function that has
    /// its own): not counted here.
    #[inline]
    pub(crate) fn skip(&mut self) {
        if self.0.is_some() {
            self.0 = Some(cycles());
        }
    }
}

/// Cycles a nanosecond, measured once.
fn per_ns() -> f64 {
    static RATE: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *RATE.get_or_init(|| {
        let (began, first) = (std::time::Instant::now(), cycles());
        while began.elapsed() < std::time::Duration::from_millis(20) {
            std::hint::spin_loop();
        }
        (cycles() - first) as f64 / began.elapsed().as_nanos() as f64
    })
}

/// The totals since the last call: per part, nanoseconds and laps.
pub(crate) fn take() -> [(f64, u64); PARTS] {
    let rate = per_ns();
    SUMS.each_ref().map(|s| (s[0].swap(0, Relaxed) as f64 / rate, s[1].swap(0, Relaxed)))
}

/// What [`take`] gives, in words: milliseconds over `per` (frames, or 1) and
/// nanoseconds a lap for each part that has any.
pub(crate) fn text(taken: &[(f64, u64); PARTS], per: f64) -> String {
    let mut out = String::new();
    for (name, &(ns, laps)) in NAMES.iter().zip(taken) {
        if laps > 0 {
            use std::fmt::Write;
            let _ = write!(out, "{name} {:.2} ms ({:.0} times, {:.0} ns each); ", ns / 1e6 / per, laps as f64 / per, ns / laps as f64);
        }
    }
    out
}

/// With the frame line.
pub(crate) fn line(frames: f64) {
    if !on() {
        return;
    }
    let taken = take();
    let all: f64 = taken.iter().map(|t| t.0).sum();
    if all > 0.0 {
        tracing::info!(
            "table costs per frame (VICTORY_TABLE_COSTS=1, all threads, {:.1} ms timed): {}",
            all / 1e6 / frames,
            text(&taken, frames)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_that_is_off_counts_nothing_and_one_that_is_on_gives_each_lap_to_its_part() {
        let mut off = Clock(None);
        off.lap(Part::Copy);
        off.skip();
        assert!(off.0.is_none());
        let mut on = Clock(Some(cycles()));
        on.lap(Part::Hold);
        on.skip();
        on.lap(Part::Hold);
        let (sums, laps) = OWN.with(std::cell::Cell::get);
        assert_eq!((sums[Part::Hold as usize][1], laps), (2, 2));
        assert_eq!(sums[Part::Copy as usize], [0, 0]);
        assert!(per_ns() > 0.1);
        assert_eq!(NAMES.len(), Part::Runs as usize + 1);
    }
}
