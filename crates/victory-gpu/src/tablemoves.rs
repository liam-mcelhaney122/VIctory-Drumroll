//! Two validity rules of the tables a draw takes as they stand (stage A2's
//! filled tables, `crate::tablesfill`, and stage A3's tables given from
//! outside, `crate::tablesrest`); design, readings and figures in
//! `re_notes/tablemoves.md`.
//!
//! **1. Moved since the fill, per copy** (`VICTORY_TABLE_MOVES`, off by
//! default). Until now a table taken as it stands fell back as "moved" when
//! one global sum ([`crate::tablesfill::moves`]: buffers gone to the card or
//! back, another buffer object over memory) had moved since its fill, whatever
//! the table names. What a slot written from a view's place depends on is the
//! host copy its descriptor names: the slot is right as long as a making of
//! its view now would name that copy and describe it so. Every event that
//! changes that lets the copy go by name (`crate::viewplace::copy_gone`: the
//! copy's generation moves), with the movers that did not do it before made
//! to do it while the switch is on (`re_notes/tablemoves.md` 1 lists every
//! mover with file and line): a title buffer over memory another object's
//! copy answered (`crate::shadow::register`), a buffer released over memory
//! a window answered for it (`unregister`), a placed texture shown from
//! another first level (`crate::resource`'s `uploaded` and `card_wrote`).
//! Promotions to and from card-only memory keep the copy and are not movers
//! of a descriptor (the copy's resource stays; readiness at the bind asks
//! the card-only state itself). So each slot keeps its descriptor's copy
//! token (the copy and its generation when the place was made,
//! `crate::viewplace::token_of`) and the bind compares it per slot read: one
//! load and a comparison, beside the note the bind already reads. With `=1`
//! the view places drop the same global count from their validity
//! (`crate::viewplace::epoch`), for the same reason: a place is then stale
//! by its own copy only.
//!
//! - `1` (or `on`): the per-copy rule decides at the bind, and the fill's
//!   "shown already" shortcut asks the slot's token instead of the sum.
//! - `check`: the global sum decides as before; the per-copy rule is worked
//!   out beside it and the two are counted against each other.
//! - `VICTORY_TABLE_MOVES_CHECK=<n>` (with either): every n-th table the
//!   per-copy rule takes is checked: each slot read has its view made the
//!   old way into a place of ours, and the resource that making names is
//!   compared with the resource the slot holds. A slot that names another
//!   copy than a making now is a mover the rule does not see
//!   (`moves_missed`, which must stay 0).
//!
//! **2. Outside tables rewritten under a list** (`VICTORY_OUTSIDE_REUSE=check`,
//! off by default). The host heap is laid out slot for slot over the title's,
//! so our device's write of an outside table's slot writes the host slot in
//! place. What keeps a list that reads the old descriptors from running after
//! that is the title's own order (read in the image, `re_notes/tablemoves.md`
//! 2: two objects per id alternated by a flip once a frame, and the frame
//! end waits for the frame before) and our layer's fences, which are set
//! only when the work submitted before them has run. The check counts what
//! would break it: a slot rewritten while a list that bound its table has not
//! been submitted yet (the sum of the slots' write counts at the list's first
//! bind of the table against the sum at its submission), or while the
//! submission that carries such a list has not finished (the newest
//! submission that reads each slot against the finished one, at the
//! rewrite). Both must stay 0 (`outside_in_flight`).
//!
//! Counts are per thread, summed at the line; the port-line figures are
//! `moves_copy_kept`, `moves_copy_only`, `moves_missed`, `outside_in_flight`
//! and `outside_reuse_checked`.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

/// What `VICTORY_TABLE_MOVES` asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    /// The per-copy rule decides.
    Decide,
    /// The global sum decides; the per-copy rule is counted beside it.
    Compare,
}

/// The mode a value names (pure): `1`, `on`, `true`, `yes` decide, `check`
/// compares, anything else is off.
pub(crate) fn mode_of(value: &str) -> Mode {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Mode::Decide,
        "check" => Mode::Compare,
        _ => Mode::Off,
    }
}

#[cfg(test)]
thread_local! {
    static TEST_MODE: std::cell::Cell<Option<Mode>> = const { std::cell::Cell::new(None) };
}

/// The mode on this thread for a test (`None`: the switch's).
#[cfg(test)]
pub(crate) fn test_mode(mode: Option<Mode>) {
    TEST_MODE.set(mode);
}

/// The mode asked at start (said once).
pub(crate) fn mode() -> Mode {
    #[cfg(test)]
    if let Some(mode) = TEST_MODE.get() {
        return mode;
    }
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = std::env::var("VICTORY_TABLE_MOVES").map(|v| mode_of(&v)).unwrap_or(Mode::Off);
        if mode != Mode::Off {
            tracing::info!(
                mode = ?mode,
                check_every = check_every(),
                "table moves (VICTORY_TABLE_MOVES): a table taken as it stands is moved only when a copy one of its slots names went; {}",
                if mode == Mode::Decide { "this rule decides at the bind" } else { "the global sum decides, this rule is counted beside it" }
            );
        }
        mode
    })
}

/// Whether slots keep their copy tokens (either mode).
pub(crate) fn wanted() -> bool {
    mode() != Mode::Off
}

/// Whether the per-copy rule decides.
pub(crate) fn rule_on() -> bool {
    mode() == Mode::Decide
}

fn check_every() -> u64 {
    static EVERY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *EVERY.get_or_init(|| std::env::var("VICTORY_TABLE_MOVES_CHECK").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

thread_local! {
    static TURN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Whether this table taken by the per-copy rule is checked (every n-th on
/// a thread).
fn check_now() -> bool {
    let every = check_every();
    every != 0
        && TURN.with(|t| {
            let n = t.get() + 1;
            t.set(n);
            n % every == 0
        })
}

/// What the per-copy rule makes of one slot (pure): its token's validity
/// (`crate::descriptor::host::HostHeap::copy_valid`). Moved unless known and
/// valid: a slot written another way since its copy from a place has no
/// token, and goes the old way.
pub(crate) fn slot_moved(valid: Option<bool>) -> bool {
    valid != Some(true)
}

/// The four ways the two rules can stand on one table (pure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stand {
    /// Neither says moved.
    Both,
    /// Only the global sum says moved: what the per-copy rule keeps.
    CopyKept,
    /// Only the per-copy rule says moved (a copy went that the sum does not
    /// count: a copy let go, a texture shown from another level).
    CopyOnly,
    /// Both say moved.
    Neither,
}

pub(crate) fn stand(global_moved: bool, copy_moved: bool) -> Stand {
    match (global_moved, copy_moved) {
        (false, false) => Stand::Both,
        (true, false) => Stand::CopyKept,
        (false, true) => Stand::CopyOnly,
        (true, true) => Stand::Neither,
    }
}

/// Whether a table is moved for the bind, by the mode (pure): `global` the
/// global sum's answer, `copy` the per-copy rule's.
pub(crate) fn decided(mode: Mode, global: bool, copy: bool) -> bool {
    match mode {
        Mode::Decide => copy,
        Mode::Off | Mode::Compare => global,
    }
}

/// At a bind of a table taken as it stands, of the `slots` (title slot
/// indices) it reads: whether it is moved, by the mode, with the two rules
/// counted against each other. `global`: the global sum's answer (for
/// outside tables, whether any slot read has a sum older than now). Off:
/// `global`, and nothing else is read.
pub(crate) fn moved(host: &crate::descriptor::host::HostHeap, global: bool, slots: impl IntoIterator<Item = u32>) -> bool {
    let mode = mode();
    if mode == Mode::Off {
        return global;
    }
    let (mut unknown, mut gone) = (0u64, 0u64);
    for at in slots {
        let valid = host.copy_valid(at);
        if slot_moved(valid) {
            if valid.is_some() {
                gone += 1;
            } else {
                unknown += 1;
            }
        }
    }
    let copy = unknown + gone > 0;
    count(Count::Tables, 1);
    count(Count::SlotsUnknown, unknown);
    count(Count::SlotsGone, gone);
    match stand(global, copy) {
        Stand::Both => count(Count::StandBoth, 1),
        Stand::CopyKept => {
            count(Count::StandCopyKept, 1);
            crate::portline::add(crate::portline::Fig::MovesCopyKept, 1);
        }
        Stand::CopyOnly => {
            count(Count::StandCopyOnly, 1);
            crate::portline::add(crate::portline::Fig::MovesCopyOnly, 1);
        }
        Stand::Neither => count(Count::StandNeither, 1),
    }
    decided(mode, global, copy)
}

/// After the bind took a table by the per-copy rule (not moved, every other
/// condition met), of the `slots` it reads: the check, if it is this
/// table's turn (`VICTORY_TABLE_MOVES_CHECK`).
pub(crate) fn taken(host: &crate::descriptor::host::HostHeap, slots: impl IntoIterator<Item = u32>) {
    if !rule_on() || !check_now() {
        return;
    }
    count(Count::CheckedTables, 1);
    for at in slots {
        let Some((same, view)) = host.made_now_names_held(at) else {
            count(Count::CheckNotMade, 1);
            continue;
        };
        count(Count::CheckedSlots, 1);
        if !same {
            count(Count::CheckMissed, 1);
            crate::portline::add(crate::portline::Fig::MovesMissed, 1);
            static SAID: AtomicU64 = AtomicU64::new(0);
            if SAID.fetch_add(1, Relaxed) < 16 {
                tracing::warn!(slot = at, ?view, "VICTORY_TABLE_MOVES_CHECK: a slot bound by the per-copy rule holds another resource than a making of its view names now (a mover the rule does not see)");
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Rule 2's check: outside slots rewritten under a list.

/// Whether `VICTORY_OUTSIDE_REUSE=check` is set.
pub(crate) fn reuse_on() -> bool {
    #[cfg(test)]
    if TEST_REUSE.get() {
        return true;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("VICTORY_OUTSIDE_REUSE").is_ok_and(|v| v.trim().eq_ignore_ascii_case("check"));
        if on {
            tracing::info!("outside reuse (VICTORY_OUTSIDE_REUSE=check): a write of our device into an outside table's slot is counted when a list that bound the table has not been submitted or its submission has not finished");
        }
        on
    })
}

#[cfg(test)]
thread_local! {
    static TEST_REUSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What the check keeps per title slot of the notes' heap: how often our
/// device wrote it, and the newest submission that carries a list that read
/// it (0 none). Made at the first use (12 bytes a slot: 11.4 MB for
/// 950,272); atomics only, so the title's threads that write slots never
/// wait for the submitting thread that notes reads.
struct Reuse {
    writes: Box<[AtomicU32]>,
    read_by: Box<[AtomicU64]>,
}

static REUSE: std::sync::OnceLock<Option<Reuse>> = std::sync::OnceLock::new();

fn reuse() -> Option<&'static Reuse> {
    REUSE
        .get_or_init(|| {
            let count = crate::tablesfill::notes()?.count();
            Some(Reuse { writes: (0..count).map(|_| AtomicU32::new(0)).collect(), read_by: (0..count).map(|_| AtomicU64::new(0)).collect() })
        })
        .as_ref()
}

/// The sum of the write counts of slots `first` to `first + n` (pure but
/// for the reads): it grows with every write, so two sums differ when a slot
/// was written in between (wrapping only after 2^32 writes).
fn writes_over(writes: &[AtomicU32], first: u32, n: u32) -> u32 {
    (first..first.saturating_add(n)).filter_map(|i| writes.get(i as usize)).fold(0u32, |sum, w| sum.wrapping_add(w.load(Relaxed)))
}

/// A list bound the outside table of slots `first` to `first + n`: what it
/// keeps for its submission (the caller keeps one per table and list, the
/// first bind's: a write after it reaches every draw of the list).
pub(crate) fn outside_bound(first: u32, n: u32) -> Option<u32> {
    if !reuse_on() {
        return None;
    }
    let reuse = reuse()?;
    Some(writes_over(&reuse.writes, first, n))
}

/// The lists of submission `number` are about to go to the card: for each
/// outside table they bound (`first`, `n`, the sum at their first bind), a
/// write since that bind is counted; then each slot is noted as read by this
/// submission.
pub(crate) fn submitted(tables: impl IntoIterator<Item = (u32, u32, u32)>, number: u64) {
    let Some(reuse) = reuse() else { return };
    for (first, n, sum) in tables {
        if writes_over(&reuse.writes, first, n) != sum {
            in_flight(first, n, "between the list's bind and its submission", number, 0);
        }
        for at in (first..first.saturating_add(n)).filter_map(|i| reuse.read_by.get(i as usize)) {
            at.fetch_max(number, Relaxed);
        }
    }
}

/// Whether a write now meets a submission not finished (pure): `read_by` the
/// newest submission that read the slot, `finished` the newest of which all
/// before have finished.
pub(crate) fn unfinished(read_by: u64, finished: u64) -> bool {
    read_by > finished
}

/// Our device writes the outside slot `index` (before the host slot is
/// written): counted if a submission that reads it has not finished.
pub(crate) fn outside_written(index: u32) {
    if !reuse_on() {
        return;
    }
    let Some(reuse) = reuse() else { return };
    count(Count::ReuseChecked, 1);
    crate::portline::add(crate::portline::Fig::OutsideReuseChecked, 1);
    if let Some(w) = reuse.writes.get(index as usize) {
        w.fetch_add(1, Relaxed);
    }
    let read_by = reuse.read_by.get(index as usize).map_or(0, |at| at.load(Relaxed));
    let (_, finished) = crate::host::submissions();
    if unfinished(read_by, finished) {
        in_flight(index, 1, "while the submission that reads it has not finished", read_by, finished);
    }
}

fn in_flight(first: u32, n: u32, when: &str, submission: u64, finished: u64) {
    count(Count::ReuseInFlight, 1);
    crate::portline::add(crate::portline::Fig::OutsideInFlight, 1);
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Relaxed) < 16 {
        tracing::warn!(first, n, submission, finished, "VICTORY_OUTSIDE_REUSE: an outside table's slot was rewritten by our device {when}");
    }
}

// ---------------------------------------------------------------------------
// Counts and the line.

#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub(crate) enum Count {
    Tables = 0,
    SlotsUnknown,
    SlotsGone,
    StandBoth,
    StandCopyKept,
    StandCopyOnly,
    StandNeither,
    CheckedTables,
    CheckedSlots,
    CheckNotMade,
    CheckMissed,
    ReuseChecked,
    ReuseInFlight,
}

const COUNTS: usize = Count::ReuseInFlight as usize + 1;
static SUMS: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

thread_local! {
    static OWN: std::cell::Cell<([u64; COUNTS], u32)> = const { std::cell::Cell::new(([0; COUNTS], 0)) };
}

pub(crate) fn count(what: Count, n: u64) {
    if n == 0 {
        return;
    }
    let urgent = matches!(what, Count::CheckMissed | Count::ReuseInFlight);
    OWN.with(|own| {
        let (mut sums, mut laps) = own.get();
        sums[what as usize] += n;
        laps += 1;
        if laps >= 512 || urgent {
            for (sum, n) in SUMS.iter().zip(sums) {
                if n != 0 {
                    sum.fetch_add(n, Relaxed);
                }
            }
            (sums, laps) = ([0; COUNTS], 0);
        }
        own.set((sums, laps));
    });
}

/// With the frame line: per frame over `frames`. Nothing unless asked for.
pub(crate) fn line(frames: f64) {
    if (!wanted() && !reuse_on()) || frames <= 0.0 {
        return;
    }
    OWN.with(|own| {
        let (sums, _) = own.get();
        for (sum, n) in SUMS.iter().zip(sums) {
            sum.fetch_add(n, Relaxed);
        }
        own.set(([0; COUNTS], 0));
    });
    let n: Vec<f64> = SUMS.iter().map(|s| s.swap(0, Relaxed) as f64 / frames).collect();
    let c = |k: Count| n[k as usize];
    tracing::info!(
        "table moves per frame (VICTORY_TABLE_MOVES {:?}): tables judged {:.0}; neither rule moved {:.0}, only the global sum moved (kept by the per-copy rule) {:.0}, \
         only the per-copy rule moved {:.0}, both {:.0}; slots read with no token {:.0}, with their copy gone {:.0}; check: tables {:.0}, slots {:.0}, not made {:.0}, \
         naming another copy than a making now {:.0}; outside reuse (VICTORY_OUTSIDE_REUSE {}): writes checked {:.0}, under a list not run {:.0}",
        mode(),
        c(Count::Tables),
        c(Count::StandBoth),
        c(Count::StandCopyKept),
        c(Count::StandCopyOnly),
        c(Count::StandNeither),
        c(Count::SlotsUnknown),
        c(Count::SlotsGone),
        c(Count::CheckedTables),
        c(Count::CheckedSlots),
        c(Count::CheckNotMade),
        c(Count::CheckMissed),
        if reuse_on() { "check" } else { "off" },
        c(Count::ReuseChecked),
        c(Count::ReuseInFlight),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_names_the_mode() {
        assert_eq!(mode_of("1"), Mode::Decide);
        assert_eq!(mode_of(" On "), Mode::Decide);
        assert_eq!(mode_of("check"), Mode::Compare);
        assert_eq!(mode_of("CHECK"), Mode::Compare);
        assert_eq!(mode_of("0"), Mode::Off);
        assert_eq!(mode_of(""), Mode::Off);
        assert_eq!(mode_of("per-copy"), Mode::Off);
    }

    /// A slot is taken only with a known, valid token; the two rules stand
    /// four ways; the mode says which decides.
    #[test]
    fn the_rule_takes_a_slot_only_with_a_valid_token_and_the_mode_decides() {
        assert!(!slot_moved(Some(true)));
        assert!(slot_moved(Some(false)));
        assert!(slot_moved(None));
        assert_eq!(stand(false, false), Stand::Both);
        assert_eq!(stand(true, false), Stand::CopyKept);
        assert_eq!(stand(false, true), Stand::CopyOnly);
        assert_eq!(stand(true, true), Stand::Neither);
        assert!(!decided(Mode::Decide, true, false), "the per-copy rule keeps what only the sum moved");
        assert!(decided(Mode::Decide, false, true), "and sends back what only it moved");
        assert!(decided(Mode::Compare, true, false), "check: the sum decides");
        assert!(!decided(Mode::Compare, false, true));
        assert!(decided(Mode::Off, true, true) && !decided(Mode::Off, false, true));
    }

    /// The reuse check fails where it must: a rewrite under a submission not
    /// finished, and a rewrite between a list's bind and its submission; and
    /// stays quiet for a rewrite after the reader finished.
    #[test]
    fn a_rewrite_under_a_list_not_run_is_counted() {
        assert!(unfinished(7, 6));
        assert!(!unfinished(7, 7));
        assert!(!unfinished(0, 0), "a slot no submission read");
        let writes: Vec<AtomicU32> = (0..8).map(|_| AtomicU32::new(0)).collect();
        let at_bind = writes_over(&writes, 2, 3);
        writes[5].fetch_add(1, Relaxed);
        assert_eq!(writes_over(&writes, 2, 3), at_bind, "a slot past the table");
        writes[3].fetch_add(1, Relaxed);
        assert_ne!(writes_over(&writes, 2, 3), at_bind, "a slot of the table written since the bind");
        assert_eq!(writes_over(&writes, 7, 5), 0, "a table past the heap reads only its slots in it");
    }

    /// The check of the per-copy rule through the module's own counting: a
    /// `moved` with no tokens is moved under `Decide`, and counted as only
    /// the per-copy rule's; the global sum's answer passes through when off.
    #[test]
    fn moved_counts_the_two_rules() {
        TEST_MODE.set(Some(Mode::Off));
        assert!(decided(mode(), true, false));
        TEST_MODE.set(Some(Mode::Decide));
        assert!(rule_on() && wanted());
        TEST_MODE.set(Some(Mode::Compare));
        assert!(!rule_on() && wanted());
        TEST_MODE.set(None);
        TEST_REUSE.set(true);
        assert!(reuse_on());
        TEST_REUSE.set(false);
    }
}
