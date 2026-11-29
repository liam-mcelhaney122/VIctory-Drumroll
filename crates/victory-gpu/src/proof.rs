//! The proof switch of condition (B) (plan.md section P, M10;
//! `re_notes/heapbufs.md` 8): `VICTORY_PROOF=1|trip`, off by default.
//!
//! After the world began (`crate::portline`'s first frame of 500 draws),
//! every kernel asking of the write watch and every guard placed for the
//! layer is the old means a port does not have. With `=1` each still happens
//! and is counted, booked to its caller (`crate::askcensus::Caller`) and the
//! region of its first page, and named: one line per (caller or guard,
//! region, first page) the first time it is seen, and the whole table with a
//! count per entry at the run's end. With `=trip` they are refused instead:
//! the kernel is not asked and the asking is answered "nothing written"; the
//! block is not made read-only but noted guarded and clean as if it were, so
//! a later write through it is never seen. What the picture then shows is
//! what the port's own means alone give; a wrong picture names the class
//! the old means still carried. Both count the same way.
//!
//! It extends what exists rather than doubling it: `VICTORY_UNWATCHED_CPU`'s
//! tripwire (askings of memory allocated without the watch, answered "every
//! page written", `crate::watch`) stays as it is and is counted with these on
//! the port line (`unwatched_asks`); landings are `VICTORY_LAND_READ_ONLY`'s
//! (`=trip` there leaves out landings no title code reads). A proof run sets
//! both trips.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use crate::askcensus::{CALLER_NAMES, CALLERS};
use crate::portline::Fig;

/// What `VICTORY_PROOF` asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    /// Counted and named; the old means still act.
    Count,
    /// Counted and named; the old means are refused.
    Trip,
}

/// `VICTORY_PROOF`'s text as a mode. Pure.
pub(crate) fn mode_of(text: &str) -> Mode {
    match text.trim() {
        "1" => Mode::Count,
        t if t.eq_ignore_ascii_case("trip") => Mode::Trip,
        _ => Mode::Off,
    }
}

pub(crate) fn mode() -> Mode {
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = mode_of(&std::env::var("VICTORY_PROOF").unwrap_or_default());
        if mode != Mode::Off {
            tracing::info!(
                ?mode,
                "proof (VICTORY_PROOF): every write-watch asking and guard of the layer after the world began is counted and named{}",
                if mode == Mode::Trip { "; refused (answered nothing written, guards noted without a protection)" } else { "" }
            );
        }
        mode
    })
}

/// Whether the world began (set by `crate::askcensus::world_began`).
static WORLD: AtomicBool = AtomicBool::new(false);

pub(crate) fn world_began() {
    WORLD.store(true, Relaxed);
}

/// What the switch does with one asking or guard: (counted, refused). Pure.
pub(crate) fn decide(mode: Mode, world: bool) -> (bool, bool) {
    let counted = world && mode != Mode::Off;
    (counted, counted && mode == Mode::Trip)
}

/// The guards' row in the table (after the callers).
const GUARD: usize = CALLERS;

/// At most this many entries are named one by one; the rest are counted.
const ENTRIES: usize = 1 << 16;

/// (caller or guard, place, first 64 KiB block) -> (count, KiB or blocks).
struct Table {
    entries: HashMap<(u8, u16, u64), (u64, u64)>,
    /// Counted after the table was full.
    over: (u64, u64),
    /// Entries not yet named in a line.
    new: Vec<(u8, u16, u64)>,
}

static TABLE: Mutex<Option<Table>> = Mutex::new(None);

fn note(who: usize, place: usize, at: usize, amount: u64) {
    let mut t = TABLE.lock().unwrap_or_else(|e| e.into_inner());
    let t = t.get_or_insert_with(|| Table { entries: HashMap::new(), over: (0, 0), new: Vec::new() });
    let key = (who as u8, place as u16, (at >> 16) as u64);
    if let Some(e) = t.entries.get_mut(&key) {
        e.0 += 1;
        e.1 += amount;
    } else if t.entries.len() < ENTRIES {
        t.entries.insert(key, (1, amount));
        t.new.push(key);
    } else {
        t.over.0 += 1;
        t.over.1 += amount;
    }
}

/// Whether the kernel asking of `[at, at + kib KiB)` by `caller` is refused
/// (`=trip`, after the world began). Counts it either way.
pub(crate) fn refuse_asking(caller: usize, place: usize, at: usize, kib: u64) -> bool {
    let (counted, trip) = decide(mode(), WORLD.load(Relaxed));
    if !counted {
        return false;
    }
    crate::portline::add(Fig::ProofAsks, 1);
    note(caller, place, at, kib);
    if trip {
        crate::portline::add(Fig::ProofAsksTripped, 1);
    }
    trip
}

/// Whether making `blocks` blocks at `at` read-only for a guard is refused
/// (`=trip`, after the world began). Counts it either way.
pub(crate) fn refuse_guard(at: usize, blocks: u64) -> bool {
    let (counted, trip) = decide(mode(), WORLD.load(Relaxed));
    if !counted {
        return false;
    }
    crate::portline::add(Fig::ProofGuards, blocks);
    note(GUARD, crate::askcensus::place(at), at, blocks);
    if trip {
        crate::portline::add(Fig::ProofGuardsTripped, blocks);
    }
    trip
}

fn who_name(who: u8) -> &'static str {
    if (who as usize) < CALLERS { CALLER_NAMES[who as usize] } else { "guard" }
}

/// The proof's lines (with the port line): entries seen for the first time,
/// and at the run's end the whole table.
pub(crate) fn line(when: &str) {
    if mode() == Mode::Off {
        return;
    }
    let end = when.contains("end");
    let (lines, over) = {
        let mut t = TABLE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(t) = t.as_mut() else {
            return;
        };
        let keys: Vec<(u8, u16, u64)> = if end {
            t.new.clear();
            let mut all: Vec<_> = t.entries.keys().copied().collect();
            all.sort_unstable();
            all
        } else {
            std::mem::take(&mut t.new)
        };
        (keys.into_iter().map(|k| (k, t.entries[&k])).collect::<Vec<_>>(), t.over)
    };
    for ((who, place, block), (count, amount)) in lines {
        tracing::warn!(
            "proof: {} {} at {:#x} (first page's block) in {}: {} times, {} {} since the world{}",
            if (who as usize) < CALLERS { "write watch asked by" } else { "guard placed:" },
            who_name(who),
            block << 16,
            crate::askcensus::place_name(place as usize),
            count,
            amount,
            if (who as usize) < CALLERS { "KiB" } else { "blocks" },
            if end { " (the run's end)" } else { "" },
        );
    }
    if over.0 != 0 {
        tracing::warn!("proof: {} more askings and guards ({} KiB or blocks) after the table of {ENTRIES} was full", over.0, over.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_names_off_count_and_trip() {
        assert_eq!(mode_of(""), Mode::Off);
        assert_eq!(mode_of("0"), Mode::Off);
        assert_eq!(mode_of(" 1 "), Mode::Count);
        assert_eq!(mode_of("TRIP"), Mode::Trip);
        assert_eq!(mode_of("yes"), Mode::Off);
    }

    #[test]
    fn nothing_is_counted_before_the_world_and_only_trip_refuses() {
        assert_eq!(decide(Mode::Trip, false), (false, false), "before the world: the old means act, uncounted");
        assert_eq!(decide(Mode::Off, true), (false, false));
        assert_eq!(decide(Mode::Count, true), (true, false));
        assert_eq!(decide(Mode::Trip, true), (true, true));
    }

    #[test]
    fn entries_count_by_caller_place_and_block() {
        note(1, 9, 0x9_48a0_1000, 64);
        note(1, 9, 0x9_48a0_f000, 32);
        note(GUARD, 5, 0x1_0000_0000, 2);
        let t = TABLE.lock().unwrap();
        let t = t.as_ref().unwrap();
        assert_eq!(t.entries[&(1, 9, 0x9_48a0)], (2, 96), "one block, two askings");
        assert_eq!(t.entries[&(GUARD as u8, 5, 0x1_0000)], (1, 2));
        assert_eq!(who_name(GUARD as u8), "guard");
        assert_eq!(who_name(1), "submission");
    }
}
