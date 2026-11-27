//! When an answer a thread remembers of a map of title memory by start
//! address still holds: stamps of the map's changes by where the changed
//! entry starts.
//!
//! `crate::shadow::lookup` finds the copy of the innermost title buffer that
//! holds an ask by walking back from the ask's address, and each recording
//! thread remembers its last answers. They were remembered with a count of
//! all the map's changes, so every buffer the title made or released
//! anywhere forgot every answer of every thread, and the walk (a BTreeMap
//! under a shared lock, up to 64 nodes back) was a tenth of the list threads'
//! running samples (`shadow::lookup < buffer_copy < readable < State::bind`,
//! 15 of 151, profiles fast-heavy-stacks and fast-cand-stacks of 2026-11-26).
//!
//! The walk for an ask at `address` that found the entry starting at `start`
//! looked only at entries starting in `[start, address]`: a change to any
//! other entry cannot change its answer. So a change stamps where its entry
//! starts, in blocks of four sizes (64 KiB to 16 GiB, each kept in 1,024
//! slots by a hash: two blocks that share a slot only forget more than they
//! need), and an answer holds while no block over `[start, address]` was
//! stamped after it was found.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

/// The block sizes, as shifts: 64 KiB, 4 MiB, 256 MiB, 16 GiB.
const LEVELS: [u32; 4] = [16, 22, 28, 34];

/// Slots of each level.
const SLOTS: usize = 1024;

/// The most blocks an answer's range is looked at in before it is taken as
/// changed (at most 63 of each size at either end and the 16 GiB blocks
/// between: a range of 64 GiB fits).
const MOST_LOOKS: usize = 512;

/// Stamps of a map's changes ([`Stamps::changed`]).
pub(crate) struct Stamps {
    tick: AtomicU64,
    at: [[AtomicU64; SLOTS]; LEVELS.len()],
}

impl Stamps {
    pub(crate) const fn new() -> Stamps {
        Stamps { tick: AtomicU64::new(1), at: [const { [const { AtomicU64::new(0) }; SLOTS] }; LEVELS.len()] }
    }

    fn slot(block: u64) -> usize {
        (block.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - SLOTS.trailing_zeros())) as usize
    }

    /// The entry starting at `start` is about to change (made, let go, its
    /// answer replaced). Under the map's write lock, before the change.
    pub(crate) fn changed(&self, start: u64) {
        let tick = self.tick.fetch_add(1, Ordering::SeqCst) + 1;
        for (level, shift) in LEVELS.iter().enumerate() {
            self.at[level][Self::slot(start >> shift)].fetch_max(tick, Ordering::SeqCst);
        }
    }

    /// The stamp an answer found now is remembered with. Under the map's
    /// lock (shared is enough), so that every change before it has a stamp
    /// no later than this and every change after it a later one.
    pub(crate) fn now(&self) -> u64 {
        self.tick.load(Ordering::SeqCst)
    }

    /// Whether no entry starting in `[lo, hi]` changed after stamp `since`.
    pub(crate) fn quiet(&self, lo: u64, hi: u64, since: u64) -> bool {
        if hi < lo {
            return false;
        }
        let first = LEVELS[0];
        let (mut block, end) = (lo >> first, hi >> first);
        for _ in 0..MOST_LOOKS {
            // The largest block that begins here and ends by `end`.
            let mut level = 0;
            while level + 1 < LEVELS.len() {
                let mask = (1u64 << (LEVELS[level + 1] - first)) - 1;
                if block & mask != 0 || block | mask > end {
                    break;
                }
                level += 1;
            }
            let shift = LEVELS[level] - first;
            if self.at[level][Self::slot(block >> shift)].load(Ordering::SeqCst) > since {
                return false;
            }
            let next = block + (1 << shift);
            if next > end {
                return true;
            }
            block = next;
        }
        false
    }
}

/// An ask (address, bytes), the stamp or count it was answered at, where
/// the answer starts, and the answer.
pub(crate) type Found<T> = (u64, u64, u64, u64, Weak<T>);

/// Answers a thread remembers (40 bytes each: 160 KiB a thread). With
/// 1,024, a thread that asked over 1,500 buffers found half its answers
/// pushed out by others of the same place (`quick_find_bench`).
pub(crate) const FOUND_MOST: usize = 4096;

/// With [`wide`]: eight times as many (1.25 MiB a thread). The list threads
/// ask 34,000-48,000 a frame and found 53-59 % answered (run `rd-prof`,
/// `re_notes/readiness.md`).
pub(crate) const FOUND_WIDE: usize = 32768;

/// Whether threads keep room for [`FOUND_WIDE`] answers: `VICTORY_FOUND_WIDE`
/// set, or named in `VICTORY_AB` (then in both phases).
pub(crate) fn wide_wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        crate::switch::on("VICTORY_FOUND_WIDE")
            || std::env::var("VICTORY_AB").is_ok_and(|ab| ab.split([',', '+']).any(|s| s.trim() == "VICTORY_FOUND_WIDE"))
    })
}

/// Whether answers are placed among [`FOUND_WIDE`] (with `VICTORY_AB` on and
/// off in a run; an answer placed under the other setting is just not found).
pub(crate) fn wide() -> bool {
    wide_wanted() && crate::opted!("VICTORY_FOUND_WIDE")
}

/// The place of an ask among a thread's answers.
pub(crate) fn found_at(address: u64, len: u64) -> usize {
    let places = if wide() { FOUND_WIDE } else { FOUND_MOST };
    let h = (address ^ len.rotate_left(32)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (h >> (64 - places.trailing_zeros())) as usize
}

/// Whether the place of the ask holds another ask's answer (why an ask was
/// not answered: pushed out, not gone stale).
pub(crate) fn taken_by_other<T>(found: &[Found<T>], address: u64, len: u64) -> bool {
    found.get(found_at(address, len)).is_some_and(|(a, n, ..)| *a != 0 && (*a, *n) != (address, len))
}

/// What `found` remembers of the ask, if `holds(start, at)` says it still
/// holds before and after it is taken: whoever lets an answer go stamps
/// first, so one taken while it went is not handed out.
pub(crate) fn recall<T>(found: &[Found<T>], address: u64, len: u64, holds: impl Fn(u64, u64) -> bool) -> Option<Arc<T>> {
    let (a, n, at, start, answer) = found.get(found_at(address, len))?;
    if (*a, *n) != (address, len) || !holds(*start, *at) {
        return None;
    }
    let answer = answer.upgrade()?;
    std::sync::atomic::fence(Ordering::SeqCst);
    holds(*start, *at).then_some(answer)
}

/// Remembers an answer found at `at`.
pub(crate) fn note<T>(found: &mut Vec<Found<T>>, address: u64, len: u64, at: u64, start: u64, answer: &Arc<T>) {
    let places = if wide_wanted() { FOUND_WIDE } else { FOUND_MOST };
    if found.len() < places {
        found.resize_with(places, || (0, 0, 0, 0, Weak::new()));
    }
    found[found_at(address, len)] = (address, len, at, start, Arc::downgrade(answer));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small random source (xorshift).
    pub(crate) struct Rng(pub(crate) u64);

    impl Rng {
        pub(crate) fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    /// Whether a change stamped at `changes` (start, stamp) lies in [lo, hi]
    /// after `since`: what `quiet` answers, looked at one by one.
    fn changed_in(changes: &[(u64, u64)], lo: u64, hi: u64, since: u64) -> bool {
        changes.iter().any(|&(start, at)| at > since && (lo..=hi).contains(&start))
    }

    #[test]
    fn an_ask_not_answered_tells_whether_another_had_its_place() {
        let answer = Arc::new(5u32);
        let mut found: Vec<Found<u32>> = Vec::new();
        // Nothing yet: not pushed out.
        assert!(!taken_by_other(&found, 0x1000, 64));
        note(&mut found, 0x1000, 64, 1, 0x1000, &answer);
        assert!(found.len() >= FOUND_MOST);
        // Its own place: not another's.
        assert!(!taken_by_other(&found, 0x1000, 64));
        // An ask of the same place: pushed out by the first.
        let (other, n) = (1u64..).map(|k| (0x1000 + k * 64, 64)).find(|&(a, n)| found_at(a, n) == found_at(0x1000, 64)).unwrap();
        assert!(taken_by_other(&found, other, n));
        // (Without the switch, 4,096 places.)
        assert!(found_at(other, n) < FOUND_MOST);
    }

    #[test]
    fn a_quiet_range_has_no_change_in_it_and_a_change_is_always_seen() {
        let stamps = Box::new(Stamps::new());
        let mut rng = Rng(0x1234_5678_9abc_def1);
        let mut changes = Vec::new();
        let base = 0x2_0000_0000u64;
        let (mut said_quiet, mut asked) = (0, 0);
        for round in 0..20_000 {
            if round % 3 == 0 {
                let start = base + (rng.next() % (1 << 32)) & !0xff;
                changes.push((start, stamps.tick.load(Ordering::SeqCst) + 1));
                stamps.changed(start);
            }
            let lo = base + (rng.next() % (1 << 32));
            let span = match rng.next() % 4 {
                0 => 0,
                1 => rng.next() % (1 << 16),
                2 => rng.next() % (1 << 24),
                _ => rng.next() % (1 << 31),
            };
            let since = stamps.now().saturating_sub(rng.next() % 200);
            let quiet = stamps.quiet(lo, lo + span, since);
            asked += 1;
            said_quiet += usize::from(quiet);
            // Never quiet over a change: a slot shared by two blocks may only
            // make it say "changed" where nothing did.
            if quiet {
                assert!(!changed_in(&changes, lo, lo + span, since), "round {round}: {lo:#x}+{span:#x} since {since}");
            }
        }
        // (And it is not "changed" for everything.)
        assert!(said_quiet > asked / 4, "{said_quiet} of {asked} quiet");
    }

    #[test]
    fn the_blocks_looked_at_cover_the_range_exactly() {
        // With nothing else stamped, one change is seen by exactly the
        // ranges that hold its start (slots of different blocks may be
        // shared, so the blocks are far apart in hash here: one change).
        let mut rng = Rng(77);
        for _ in 0..2_000 {
            let stamps = Box::new(Stamps::new());
            let start = rng.next() % (1 << 40);
            stamps.changed(start);
            let lo = start.saturating_sub(rng.next() % (1 << (rng.next() % 35)));
            let hi = start + rng.next() % (1 << (rng.next() % 35));
            assert!(!stamps.quiet(lo, hi, 1), "{lo:#x}..={hi:#x} holds {start:#x}");
            assert!(stamps.quiet(lo, hi, 2), "stamped at 2");
        }
    }

    #[test]
    fn an_answer_let_go_is_not_recalled() {
        let mut found = Vec::new();
        let answer = Arc::new(5u32);
        note(&mut found, 0x1000, 16, 7, 0x1000, &answer);
        assert_eq!(recall(&found, 0x1000, 16, |_, _| true).as_deref(), Some(&5));
        assert!(recall(&found, 0x1000, 16, |_, at| at > 7).is_none());
        assert!(recall(&found, 0x1000, 32, |_, _| true).is_none());
        drop(answer);
        assert!(recall(&found, 0x1000, 16, |_, _| true).is_none());
    }
}

#[cfg(test)]
pub(crate) use tests::Rng;
