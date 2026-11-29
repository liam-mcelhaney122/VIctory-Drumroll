//! Who asks the write watch and who guards title pages, by region
//! (condition (B) of plan.md section P; `re_notes/heapbufs.md`).
//!
//! Every kernel asking ([`crate::watch`]'s `kernel_walk`) is booked to the
//! code path of ours that made it (a tag the caller sets on its thread, or the
//! refresh under way, [`Caller`]) and to the region of its first page
//! ([`place`]); an answered asking adds its walk, a refused one is counted
//! apart with the range it named (the kernel walked nothing). Every guard is
//! booked to the region of its block as an attempt and, if the protection was
//! made and kept, as kept; every guard fault the same way.
//!
//! The counts are always kept (an atomic add per asking or guard: about 150
//! and 100 a frame) and summed per caller and per region class on the port
//! line ([`crate::portline`]). With `VICTORY_ASK_CENSUS=1` a line per
//! caller and region (and per guarded region) that was ever counted is
//! written with the port line: totals since the process began and since the
//! world began.
//!
//! Known limits: a joined asking is booked whole to its first page's region
//! (one asking can span regions up to the join's gap); a guard of a block
//! shown at several addresses is booked once per address guarded.

use std::cell::Cell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::portline::Fig;

/// The code path of ours that asked the write watch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Caller {
    /// No tag and no refresh under way.
    Other = 0,
    /// The submission's one asking for every range it refreshes
    /// (`watch::ask_once`).
    Submission,
    /// A flush's asking ahead for the copies it refreshes (`watch::ask_ahead`).
    Ahead,
    /// The asking again after flights were settled (`Host::settle_stale`).
    Settle,
    /// `crate::memory`'s directory and arenas (`bring`, `possible`).
    Memory,
    /// A host copy's own refresh, asked for last by a read through the heap's
    /// views, a table, indirect arguments, or another read (vertex, index,
    /// constants, root views, fills).
    RefreshHeapView,
    RefreshTable,
    RefreshIndirect,
    RefreshOther,
    /// A landing's merge under the title's writes (`Shadow::merge_under_writes`).
    Landing,
    /// A seal's own asking (`crate::seal`).
    Seal,
    /// A texture refresh (`crate::texture`).
    Texture,
    /// The owned buffer's placing (`crate::ownbuf`; its asking is a
    /// diagnostics path).
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    Owned,
    /// A diagnostics check (`host::upcheck`).
    Check,
}

pub(crate) const CALLERS: usize = Caller::Check as usize + 1;

/// The callers' names (the census line's and, with `ask_`, the port line's).
pub(crate) const CALLER_NAMES: [&str; CALLERS] = [
    "other",
    "submission",
    "ahead",
    "settle",
    "memory",
    "refresh_heap_view",
    "refresh_table",
    "refresh_indirect",
    "refresh_other",
    "landing",
    "seal",
    "texture",
    "owned",
    "check",
];

/// Each caller's answered askings on the port line.
const CALLER_FIG: [Fig; CALLERS] = [
    Fig::AskOther,
    Fig::AskSubmission,
    Fig::AskAhead,
    Fig::AskSettle,
    Fig::AskMemory,
    Fig::AskRefreshHeapView,
    Fig::AskRefreshTable,
    Fig::AskRefreshIndirect,
    Fig::AskRefreshOther,
    Fig::AskLanding,
    Fig::AskSeal,
    Fig::AskTexture,
    Fig::AskOwned,
    Fig::AskCheck,
];

thread_local! {
    static TAG: Cell<u8> = const { Cell::new(Caller::Other as u8) };
}

/// Until it goes, kernel askings on this thread are its caller's.
pub(crate) struct Tagged(u8);

impl Drop for Tagged {
    fn drop(&mut self) {
        TAG.set(self.0);
    }
}

/// Askings on this thread are `caller`'s until the guard goes.
pub(crate) fn by(caller: Caller) -> Tagged {
    Tagged(TAG.replace(caller as u8))
}

/// As [`by`], unless an outer caller tagged the thread already (a settle's
/// asking goes through the submission's asking: it stays the settle's).
pub(crate) fn unless_tagged(caller: Caller) -> Tagged {
    let was = TAG.get();
    if was == Caller::Other as u8 {
        TAG.set(caller as u8);
    }
    Tagged(was)
}

/// The tag of this thread now (for work handed to other threads).
pub(crate) fn tag() -> u8 {
    TAG.get()
}

/// Sets a tag taken with [`tag`] on another thread.
pub(crate) fn tagged_as(tag: u8) -> Tagged {
    Tagged(TAG.replace(tag.min(CALLERS as u8 - 1)))
}

/// The caller of an asking made now on this thread: the tag, else the
/// refresh under way (`crate::ownbuf::account::refreshing`, set on every
/// build), else other. Pure but for the two thread-locals.
fn caller_now() -> usize {
    let tag = TAG.get();
    if tag != Caller::Other as u8 {
        return tag as usize;
    }
    let (copy, read) = crate::ownbuf::account::under();
    caller_of_refresh(copy, read) as usize
}

/// The caller for a refresh of copy kind `copy` (`account`'s `COPY`: 3 is
/// none) asked for last by a read of kind `read` (`account`'s `READ`). Pure.
pub(crate) fn caller_of_refresh(copy: u8, read: u8) -> Caller {
    if copy >= crate::ownbuf::account::NO_COPY {
        return Caller::Other;
    }
    match read {
        6 => Caller::RefreshHeapView,
        4 => Caller::RefreshTable,
        7 => Caller::RefreshIndirect,
        _ => Caller::RefreshOther,
    }
}

// ---------------------------------------------------------------------------
// Places.

/// The account's regions, then our upload arenas and our other memory
/// (`crate::memory`'s directory and arenas).
pub(crate) const PLACES: usize = crate::ownbuf::account::REGIONS + 2;
const ARENAS: usize = PLACES - 2;
const OURS: usize = PLACES - 1;

/// The place of `at`.
pub(crate) fn place(at: usize) -> usize {
    if crate::upload::ARENA_RANGES.holds(at as u64) {
        ARENAS
    } else if crate::upload::OURS.holds(at as u64) {
        OURS
    } else {
        crate::ownbuf::account::region(at)
    }
}

/// A place's name.
pub(crate) fn place_name(p: usize) -> String {
    match p {
        ARENAS => "ours-upload-arenas".to_owned(),
        OURS => "ours-memory".to_owned(),
        _ => crate::ownbuf::account::region_name(p),
    }
}

/// The class of a place on the port line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Ours,
    Tiled,
    Reservation,
    GfxWc,
    GfxCoherent,
    GfxCached,
    Other,
}

/// What [`class_of`] needs to know of a place: ours, the account's fixed row
/// (0-3 the reservation's parts, 4 below 4 GiB, 5 and 6 the tiled heap's
/// sides, 7 other), or a declared row's kind (`crate::declared` numbers: 2
/// coherent, 3 write-combined, 4 cached). Pure.
pub(crate) fn class_of(ours: bool, fixed: Option<usize>, declared_kind: Option<usize>) -> Class {
    if ours {
        return Class::Ours;
    }
    match (fixed, declared_kind) {
        (Some(0..=3), _) => Class::Reservation,
        (Some(5 | 6), _) => Class::Tiled,
        (Some(_), _) => Class::Other,
        (None, Some(2)) => Class::GfxCoherent,
        (None, Some(3)) => Class::GfxWc,
        (None, Some(4)) => Class::GfxCached,
        (None, _) => Class::Other,
    }
}

/// The port line's class of the place of `at`.
pub(crate) fn class_at(at: usize) -> Class {
    class_of_place(place(at))
}

fn class_of_place(p: usize) -> Class {
    let fixed = crate::ownbuf::account::FIXED;
    if p >= ARENAS {
        class_of(true, None, None)
    } else if p < fixed {
        class_of(false, Some(p), None)
    } else {
        class_of(false, None, crate::declared::row_kind(p - fixed))
    }
}

fn walk_fig(c: Class) -> Fig {
    match c {
        Class::Ours => Fig::WalkOurs,
        Class::Tiled => Fig::WalkTiled,
        Class::Reservation => Fig::WalkReservation,
        Class::GfxWc => Fig::WalkGfxWc,
        Class::GfxCoherent => Fig::WalkGfxCoherent,
        Class::GfxCached => Fig::WalkGfxCached,
        Class::Other => Fig::WalkOther,
    }
}

/// What is guarded, for the port line: the tiled heap's processor side, its
/// card side, the moved reservation's first part (the descriptor view heap),
/// a cached graphics region (`0x9b6000000` in the runs so far), the rest.
/// Pure: from the place's fixed row and class.
pub(crate) fn guard_target(fixed: Option<usize>, class: Class) -> usize {
    match (fixed, class) {
        (Some(5), _) => 0,
        (Some(6), _) => 1,
        (Some(0), _) => 2,
        (_, Class::GfxCached) => 3,
        _ => 4,
    }
}

const GUARD_KEPT_FIG: [Fig; 5] = [Fig::GuardTileCpu, Fig::GuardTileCard, Fig::GuardViewHeap, Fig::GuardGfxCached, Fig::GuardOther];
const GUARD_TRIED_FIG: [Fig; 5] =
    [Fig::GuardTriedTileCpu, Fig::GuardTriedTileCard, Fig::GuardTriedViewHeap, Fig::GuardTriedGfxCached, Fig::GuardTriedOther];

fn target_of_place(p: usize) -> usize {
    let fixed = crate::ownbuf::account::FIXED;
    guard_target((p < fixed).then_some(p), class_of_place(p))
}

// ---------------------------------------------------------------------------
// The counts.

/// By caller and place: answered askings, their KiB, refused askings, the KiB
/// they named.
static ASKS: [[[AtomicU64; 4]; PLACES]; CALLERS] = [const { [const { [const { AtomicU64::new(0) }; 4] }; PLACES] }; CALLERS];
/// By place: guard attempts, guards kept, guard faults.
static GUARDS: [[AtomicU64; 3]; PLACES] = [const { [const { AtomicU64::new(0) }; 3] }; PLACES];

/// Whether the proof switch refuses a kernel asking of `[at, at + kib KiB)`
/// about to be made on this thread (`crate::proof`, `=trip` after the world
/// began); counted there either way.
pub(crate) fn proof_refuses(at: usize, kib: u64) -> bool {
    crate::proof::refuse_asking(caller_now(), place(at), at, kib)
}

/// A kernel asking of `[at, at + kib KiB)` was made on this thread;
/// `answered`: the kernel answered (else it refused).
pub(crate) fn asked(at: usize, kib: u64, answered: bool) {
    let caller = caller_now();
    let p = place(at);
    let cells = &ASKS[caller][p];
    if answered {
        cells[0].fetch_add(1, Relaxed);
        cells[1].fetch_add(kib, Relaxed);
        crate::portline::add(CALLER_FIG[caller], 1);
        crate::portline::add(walk_fig(class_of_place(p)), kib);
    } else {
        cells[2].fetch_add(1, Relaxed);
        cells[3].fetch_add(kib, Relaxed);
        crate::portline::add(Fig::WatchRefusedKib, kib);
    }
}

/// `blocks` 64 KiB blocks at `at` were to be made read-only for a guard;
/// `kept`: the protection was made and kept.
pub(crate) fn guarded(at: usize, blocks: u64, kept: bool) {
    let p = place(at);
    GUARDS[p][0].fetch_add(blocks, Relaxed);
    let t = target_of_place(p);
    crate::portline::add(Fig::GuardAttempts, blocks);
    crate::portline::add(GUARD_TRIED_FIG[t], blocks);
    if kept {
        GUARDS[p][1].fetch_add(blocks, Relaxed);
        crate::portline::add(GUARD_KEPT_FIG[t], blocks);
    }
}

/// A guard fault at `at` opened a block.
pub(crate) fn faulted(at: usize) {
    GUARDS[place(at)][2].fetch_add(1, Relaxed);
}

// ---------------------------------------------------------------------------
// The census line.

/// Whether the census line is written (`VICTORY_ASK_CENSUS=1`).
fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_ASK_CENSUS").is_ok_and(|v| v.trim() == "1"))
}

/// Every count now: askings (caller, place, 4), then guards (place, 3).
fn snapshot() -> Vec<u64> {
    let mut out = Vec::with_capacity(CALLERS * PLACES * 4 + PLACES * 3);
    for by_place in &ASKS {
        for cells in by_place {
            out.extend(cells.iter().map(|c| c.load(Relaxed)));
        }
    }
    for cells in &GUARDS {
        out.extend(cells.iter().map(|c| c.load(Relaxed)));
    }
    out
}

/// The counts at the world's first frame.
static AT_WORLD: Mutex<Option<Vec<u64>>> = Mutex::new(None);

/// The world began (`crate::portline::presented`).
pub(crate) fn world_began() {
    *AT_WORLD.lock().unwrap_or_else(|e| e.into_inner()) = Some(snapshot());
    crate::proof::world_began();
    #[cfg(windows)]
    crate::uaheap::world_began();
}

/// The census lines (with the port line, `when` as it says), if on.
pub(crate) fn line(when: &str) {
    crate::proof::line(when);
    if !on() {
        return;
    }
    let now = snapshot();
    let world = AT_WORLD.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for text in census_lines(&now, world.as_deref(), &place_name) {
        tracing::info!("{text} | when={}", when.replace(' ', "_"));
    }
}

/// The lines of a snapshot (`world`: the counts at the world's start, if it
/// began), one per caller and place and one per guarded place counted since
/// the process began. Pure but for `name`.
pub(crate) fn census_lines(now: &[u64], world: Option<&[u64]>, name: &dyn Fn(usize) -> String) -> Vec<String> {
    let since = |i: usize| now[i] - world.map_or(0, |w| w[i]);
    let mut out = Vec::new();
    for c in 0..CALLERS {
        for p in 0..PLACES {
            let i = (c * PLACES + p) * 4;
            if now[i..i + 4].iter().all(|&v| v == 0) {
                continue;
            }
            out.push(format!(
                "write watch census: caller={} place={} since_start answered={} kib={} refused={} refused_kib={} | since_world answered={} kib={} refused={} refused_kib={}",
                CALLER_NAMES[c],
                name(p),
                now[i],
                now[i + 1],
                now[i + 2],
                now[i + 3],
                since(i),
                since(i + 1),
                since(i + 2),
                since(i + 3),
            ));
        }
    }
    let base = CALLERS * PLACES * 4;
    for p in 0..PLACES {
        let i = base + p * 3;
        if now[i..i + 3].iter().all(|&v| v == 0) {
            continue;
        }
        out.push(format!(
            "guard census: place={} since_start guard_attempts={} guard_blocks={} guard_faults={} | since_world guard_attempts={} guard_blocks={} guard_faults={}",
            name(p),
            now[i],
            now[i + 1],
            now[i + 2],
            since(i),
            since(i + 1),
            since(i + 2),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_holds_until_its_guard_goes_and_an_outer_tag_wins() {
        assert_eq!(tag(), Caller::Other as u8);
        {
            let _settle = by(Caller::Settle);
            {
                let _inner = unless_tagged(Caller::Submission);
                assert_eq!(tag(), Caller::Settle as u8, "the settle's asking goes through the submission's");
            }
            assert_eq!(tag(), Caller::Settle as u8);
        }
        assert_eq!(tag(), Caller::Other as u8);
        {
            let _sub = unless_tagged(Caller::Submission);
            assert_eq!(tag(), Caller::Submission as u8);
        }
        assert_eq!(tag(), Caller::Other as u8);
    }

    #[test]
    fn a_refresh_is_booked_by_the_read_that_asked_for_it() {
        let none = crate::ownbuf::account::NO_COPY;
        assert_eq!(caller_of_refresh(none, 6), Caller::Other, "no refresh under way");
        assert_eq!(caller_of_refresh(2, 6), Caller::RefreshHeapView);
        assert_eq!(caller_of_refresh(2, 4), Caller::RefreshTable);
        assert_eq!(caller_of_refresh(0, 7), Caller::RefreshIndirect);
        assert_eq!(caller_of_refresh(1, 1), Caller::RefreshOther);
        assert_eq!(caller_of_refresh(1, 8), Caller::RefreshOther);
    }

    #[test]
    fn places_are_classed_for_the_line() {
        assert_eq!(class_of(true, Some(5), None), Class::Ours, "ours first");
        assert_eq!(class_of(false, Some(0), None), Class::Reservation);
        assert_eq!(class_of(false, Some(3), None), Class::Reservation);
        assert_eq!(class_of(false, Some(5), None), Class::Tiled);
        assert_eq!(class_of(false, Some(6), None), Class::Tiled);
        assert_eq!(class_of(false, Some(4), None), Class::Other);
        assert_eq!(class_of(false, Some(7), None), Class::Other);
        assert_eq!(class_of(false, None, Some(2)), Class::GfxCoherent);
        assert_eq!(class_of(false, None, Some(3)), Class::GfxWc);
        assert_eq!(class_of(false, None, Some(4)), Class::GfxCached);
        assert_eq!(class_of(false, None, Some(0)), Class::Other);
        assert_eq!(class_of(false, None, None), Class::Other);
        assert_eq!(guard_target(Some(5), Class::Tiled), 0);
        assert_eq!(guard_target(Some(6), Class::Tiled), 1);
        assert_eq!(guard_target(Some(0), Class::Reservation), 2);
        assert_eq!(guard_target(None, Class::GfxCached), 3);
        assert_eq!(guard_target(Some(1), Class::Reservation), 4);
        assert_eq!(guard_target(None, Class::GfxWc), 4);
    }

    #[test]
    fn the_census_says_each_cell_counted_since_the_start_and_since_the_world() {
        let n = CALLERS * PLACES * 4 + PLACES * 3;
        let mut now = vec![0u64; n];
        let mut world = vec![0u64; n];
        // The submission's askings at place 9: 5 answered (40 KiB), 2 refused (8 KiB), 1 of each before the world.
        let i = (Caller::Submission as usize * PLACES + 9) * 4;
        now[i..i + 4].copy_from_slice(&[5, 40, 2, 8]);
        world[i..i + 4].copy_from_slice(&[1, 8, 1, 4]);
        // Guards at place 5: 10 tried, 4 kept, 3 faults.
        let g = CALLERS * PLACES * 4 + 5 * 3;
        now[g..g + 3].copy_from_slice(&[10, 4, 3]);
        let name = |p: usize| format!("p{p}");
        let lines = census_lines(&now, Some(&world), &name);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(
            lines[0],
            "write watch census: caller=submission place=p9 since_start answered=5 kib=40 refused=2 refused_kib=8 | since_world answered=4 kib=32 refused=1 refused_kib=4"
        );
        assert_eq!(
            lines[1],
            "guard census: place=p5 since_start guard_attempts=10 guard_blocks=4 guard_faults=3 | since_world guard_attempts=10 guard_blocks=4 guard_faults=3"
        );
        // Before the world: since_world is since the start.
        assert!(census_lines(&now, None, &name)[0].ends_with("since_world answered=5 kib=40 refused=2 refused_kib=8"));
    }

    #[test]
    fn askings_and_guards_reach_the_port_line_by_caller_and_class() {
        let before = crate::portline::totals();
        {
            let _t = by(Caller::Seal);
            asked(0x10, 64, true);
            asked(0x10, 32, false);
        }
        let after = crate::portline::totals();
        // (Other tests ask too, never as seals at a place with no title region.)
        assert!(after[Fig::AskSeal as usize] - before[Fig::AskSeal as usize] >= 1);
        assert!(after[Fig::WatchRefusedKib as usize] - before[Fig::WatchRefusedKib as usize] >= 32);
    }
}
