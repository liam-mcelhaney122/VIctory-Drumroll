//! The proof switch of condition (B) (plan.md section P, M10;
//! `re_notes/heapbufs.md` 8): `VICTORY_PROOF=1|trip`, off by default.
//!
//! After the world began (`crate::portline`'s first frame of 500 draws),
//! every kernel asking of the write watch and every guard placed for the
//! layer is the old means a port does not have. With `=1` each still happens
//! and is counted, booked to its caller (`crate::askcensus::Caller`) and the
//! region of its first page, in memory only: nothing is written while the
//! film runs. The table is written at the window's close request (the bench
//! harness ends the process after it) and again at a normal exit: one line
//! per (caller or guard, region) with its count and amount, and the blocks it
//! touched most (at most [`BLOCKS`] distinct 64 KiB blocks kept per row, the
//! rest counted as such). With `=trip` they are refused instead:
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

/// Distinct first blocks kept per row; the rest of a row's are counted
/// together (a guard of the tile pages touches thousands).
pub(crate) const BLOCKS: usize = 32;

/// One row: (caller or guard, place).
#[derive(Default)]
pub(crate) struct Row {
    /// Askings or guards, and KiB or blocks.
    pub(crate) count: u64,
    pub(crate) amount: u64,
    /// First 64 KiB block -> (count, amount), at most [`BLOCKS`].
    pub(crate) blocks: HashMap<u64, (u64, u64)>,
    /// Counted at blocks beyond those: askings or guards, and their amount.
    pub(crate) other: (u64, u64),
}

impl Row {
    /// Adds one asking or guard of `amount` at `block`. Bounded memory.
    pub(crate) fn add(&mut self, block: u64, amount: u64) {
        self.count += 1;
        self.amount += amount;
        if let Some(b) = self.blocks.get_mut(&block) {
            b.0 += 1;
            b.1 += amount;
        } else if self.blocks.len() < BLOCKS {
            self.blocks.insert(block, (1, amount));
        } else {
            self.other.0 += 1;
            self.other.1 += amount;
        }
    }
}

/// (caller or guard, place) -> row. At most `(CALLERS + 1) * PLACES` rows.
static TABLE: Mutex<Option<HashMap<(u8, u16), Row>>> = Mutex::new(None);

fn note(who: usize, place: usize, at: usize, amount: u64) {
    let mut t = TABLE.lock().unwrap_or_else(|e| e.into_inner());
    t.get_or_insert_with(HashMap::new).entry((who as u8, place as u16)).or_default().add((at >> 16) as u64, amount);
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

/// The proof's table (with the port line), only at the close request and at
/// a normal exit; silent while the film runs.
pub(crate) fn line(when: &str) {
    if mode() == Mode::Off || !(when.contains("close") || when.contains("end")) {
        return;
    }
    let text = {
        let t = TABLE.lock().unwrap_or_else(|e| e.into_inner());
        match t.as_ref() {
            Some(t) => table_lines(t, &crate::askcensus::place_name),
            None => Vec::new(),
        }
    };
    tracing::info!(rows = text.len(), "proof (VICTORY_PROOF): the table since the world began ({when}), one row a line");
    for line in text {
        tracing::info!("{line} | when={}", when.replace(' ', "_"));
    }
}

/// The table's lines, rows in order, each row's blocks by count. Pure but for
/// `name`.
pub(crate) fn table_lines(t: &HashMap<(u8, u16), Row>, name: &dyn Fn(usize) -> String) -> Vec<String> {
    let mut keys: Vec<_> = t.keys().copied().collect();
    keys.sort_unstable();
    keys.into_iter()
        .map(|(who, place)| {
            let row = &t[&(who, place)];
            let mut blocks: Vec<_> = row.blocks.iter().map(|(&b, &v)| (b, v)).collect();
            blocks.sort_unstable_by(|a, b| b.1.0.cmp(&a.1.0).then(a.0.cmp(&b.0)));
            let named: Vec<String> = blocks.iter().map(|(b, (n, a))| format!("{:#x}:{n}/{a}", b << 16)).collect();
            format!(
                "proof row: {}={} place={} count={} {}={} blocks_named={} blocks=[{}] other_blocks_count={} other_blocks_{}={}",
                if (who as usize) < CALLERS { "caller" } else { "what" },
                who_name(who),
                name(place as usize),
                row.count,
                if (who as usize) < CALLERS { "kib" } else { "blocks" },
                row.amount,
                row.blocks.len(),
                named.join(" "),
                row.other.0,
                if (who as usize) < CALLERS { "kib" } else { "blocks" },
                row.other.1,
            )
        })
        .collect()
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
    fn a_row_keeps_a_bounded_set_of_blocks_and_counts_the_rest() {
        let mut row = Row::default();
        row.add(7, 64);
        row.add(7, 32);
        for b in 0..(BLOCKS as u64 + 10) {
            row.add(1000 + b, 1);
        }
        assert_eq!(row.count, 2 + BLOCKS as u64 + 10);
        assert_eq!(row.blocks.len(), BLOCKS, "bounded");
        assert_eq!(row.blocks[&7], (2, 96));
        assert_eq!(row.other, (11, 11), "the blocks beyond the bound, counted");
        row.add(7, 1);
        assert_eq!(row.blocks[&7], (3, 97), "a kept block still counts");
    }

    #[test]
    fn the_table_is_one_line_a_row_with_its_blocks_by_count() {
        let mut t: HashMap<(u8, u16), Row> = HashMap::new();
        t.entry((1, 9)).or_default().add(0x9_48a0, 64);
        t.entry((1, 9)).or_default().add(0x9_48a1, 8);
        t.entry((1, 9)).or_default().add(0x9_48a1, 8);
        t.entry((GUARD as u8, 5)).or_default().add(0x1_0000, 2);
        let lines = table_lines(&t, &|p| format!("p{p}"));
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0],
            "proof row: caller=submission place=p9 count=3 kib=80 blocks_named=2 blocks=[0x948a10000:2/16 0x948a00000:1/64] other_blocks_count=0 other_blocks_kib=0"
        );
        assert!(lines[1].starts_with("proof row: what=guard place=p5 count=1 blocks=2 "), "{}", lines[1]);
        assert_eq!(who_name(GUARD as u8), "guard");
    }
}
