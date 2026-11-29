//! The port's conditions as one line (plan.md section P, the goal): what of
//! the console-only stages still runs, counted always, in every build.
//!
//! The goal is met by one whole-film run whose log shows (A) no descriptor
//! table made or converted for a draw, (B) the write watch never asked, no
//! title page guarded for the layer, nothing copied back that the title's code
//! does not read, (C) the submitted lists host lists with no second pass on
//! list threads. This module counts what each of those is made of and prints,
//! every five seconds and at a run's end, one line:
//!
//! ```text
//! port conditions: world=1 frames=5120 since_world_s=212.4 interval_frames=118 | A tables_made=123/4.5 ... | B ... | C ...
//! ```
//!
//! Every figure is `name=total/mean`: the total since the world began (the
//! first frame of 500 draws or more, the rule `crate::capture` uses; before
//! it, since the process began and `world=0`) and the mean per frame over the
//! interval since the line before. `tools/bench/portline` reads it.
//!
//! The counters are the threads' own: a thread adds to cells only it writes
//! (a load and a store, no locked instruction), and the line's thread sums
//! every thread's cells. So a figure is exact up to the moment it is read, and
//! cheap enough to sit on paths taken tens of thousands of times a frame.
//!
//! What each figure counts and what it cannot see is said at [`Fig`]; the
//! reader repeats it.

use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The figures, in the line's order. Each says what it counts and what it
/// cannot see.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Fig {
    // ---- (A) descriptor work for draws (`crate::draw::State::tables` and
    // `crate::descriptor::host`). Not seen: whatever `fast/nativedesc`'s new
    // paths (`VICTORY_VIEW_PLACES`) do, until that branch counts them here.
    /// Tables made afresh that draws asked for (`TableCount::Asked`): each
    /// one's records read and hashed to find it again or make it.
    FreshAsked,
    /// Of them, found again by that hash in the list (`TableCount::Again`).
    FreshAgain,
    /// Tables made in dynamic slots (`TableCount::Made`).
    TablesMade,
    /// Their slots (`TableCount::Slots`).
    TableSlots,
    /// Root views bound as one-view tables, made (`TableCount::RootMade`).
    RootTablesMade,
    /// Tables of the title's own slots a draw read (`TableCount::OwnAsked`):
    /// hashed by `own_table` or found by the fill's note (`crate::tablefill`).
    OwnTablesRead,
    /// Tables bound by the run the title's fill left (`crate::bindholders`):
    /// a run of host descriptors copied into dynamic slots for the draw.
    RunsBound,
    /// Calls of `HostHeap::mirror` for a draw: a title slot's record turned
    /// into (or found as) a host descriptor, one slot at a time.
    SlotsMirrored,
    /// Views made for a list (`ListViews`, `make_listed` and
    /// `make_listed_all`): a host descriptor made from a record per list.
    ListViewsMade,
    /// Of the host descriptors a draw's tables asked for, copied from a
    /// view's place (`crate::viewplace`, `VICTORY_VIEW_PLACES`): no making,
    /// but still a copy per slot or list view at the draw.
    PlacesServed,
    /// Made by a draw's tables and put in a view's place (a place missed).
    PlacesMade,
    /// Tables bound as the title's fill wrote them (`crate::tablesfill`,
    /// `VICTORY_TABLES_AT_FILL`): no record read, nothing made or hashed.
    TablesAtFill,
    /// Tables that went the old way although written at the fill was on:
    /// all reasons. Not seen: tables bound while the switch is off.
    TablesFellBack,
    /// Of them: no fill noted at the table (tables given from outside).
    FellNotFilled,
    /// Of them: a slot whose view had no place at the fill.
    FellNoPlace,
    /// Of them: a slot whose place was of another epoch at the fill (host
    /// copies let go: stage B).
    FellPlaceStale,
    /// Of them: a buffer gone to the card or another buffer over the memory
    /// between the fill and the bind (stage B).
    FellMoved,
    /// Of them: the shader reads constants through the table or picks slots
    /// by an index.
    FellShader,
    /// Of them: a record not ours, a slot a list has, a slot changed since the
    /// fill, another heap.
    FellOther,
    /// Of them: a slot picked by an index that the fill did not write (or the
    /// bind that computes the index off, `VICTORY_TABLES_REST`).
    FellIndex,
    /// Tables given from outside (`+0x4fd29e0`'s) bound as our device wrote
    /// them where the title copied into them (`crate::tablesrest`): nothing
    /// read, made or hashed.
    OutsideAtWrite,
    /// Sampler tables bound at the title's offset (`crate::tablesrest`): the
    /// host's sampler made where the title wrote its slot, nothing at the draw.
    SamplerTablesBound,
    /// Tables bound as filled or written whose shader picks slots by an index
    /// (the index computed, its slot's note checked).
    PickedBound,
    /// Tables given from outside that went the old way although
    /// `VICTORY_TABLES_REST` was on (also in `tables_fell_back`).
    FellOutside,
    /// Sampler tables that went the old way (also in `tables_fell_back`).
    FellSamplers,
    /// `crate::tablesrest`'s part `outside` saw something: a slot of the
    /// outside tables' range written by our device, or a table of it bound.
    /// 0 with the part on: the range was not found (its start line says why).
    RestOutsideSeen,
    /// Part `samplers` saw a table of the sampler heap at a bind.
    RestSamplersSeen,
    /// Part `picked` saw a table whose shader picks slots by an index.
    RestPickedSeen,
    /// Part `pool`: the view heap's fallback asked the watch with the pool
    /// left out.
    RestPoolAsks,
    /// Of `fell_not_filled`: tables given from outside (an outside object's
    /// table, `+0x4fa8620`/`+0x4fa9380`, `crate::notfilled`) that no other
    /// path took (with `VICTORY_TABLES_REST`'s outside part they are its).
    NotFilledOutside,
    /// Of `fell_not_filled`: in no outside object's table (the pool, or
    /// elsewhere below it): no writer of these is known in the image.
    NotFilledOther,
    /// Of `fell_not_filled`: not classed (the outside objects not read yet).
    NotFilledUnclassed,
    /// Tables taken as they stand that only the global sum calls moved since
    /// their fill or write, not the per-copy rule (`crate::tablemoves`,
    /// `VICTORY_TABLE_MOVES`): what that rule keeps (with `=1`, bound; with
    /// `check`, still in `fell_moved` or `fell_outside`).
    MovesCopyKept,
    /// Tables the per-copy rule calls moved and the global sum does not (a
    /// copy let go or shown from another level since the fill: the sum does
    /// not count these).
    MovesCopyOnly,
    /// `VICTORY_TABLE_MOVES_CHECK`: slots of tables the per-copy rule took
    /// whose held resource is not what a making of their view names now (a
    /// mover the rule does not see). Must be 0.
    MovesMissed,
    /// `VICTORY_OUTSIDE_REUSE=check`: writes of our device into an outside
    /// table's slot while a list that bound the table had not been submitted
    /// or its submission had not finished. Must be 0.
    OutsideInFlight,
    /// Writes of our device into an outside table's slot that check looked at.
    OutsideReuseChecked,
    // ---- (B) mirroring of title memory (`crate::watch`, `crate::host`,
    // `crate::seal`, `crate::cardonly`).
    /// Kernel askings of the write watch (`GetWriteWatch`, every caller:
    /// submissions, refreshes, textures, seals, memory by address).
    WatchAsks,
    /// KiB the answered askings walked (the kernel's range, not what was
    /// asked for); a refused asking walks nothing (`WatchRefusedKib`).
    WatchKibWalked,
    /// Of the askings, refused by the kernel (memory not watched, or a range
    /// across reservations).
    WatchRefused,
    /// Askings of a range the layer allocated without the write watch
    /// (`VICTORY_UNWATCHED_CPU`): the tripwire; answered "all written", named
    /// in the log.
    UnwatchedAsks,
    /// KiB of them.
    UnwatchedKib,
    /// 64 KiB blocks made read-only for the guards (`protect_alias`,
    /// `protect_views`); a block made so again counts again. Not counted:
    /// the diagnostics' guards (`readsites`, `writers`, `ownres` check,
    /// `cardua` check) and the seals' and card-only closings (below).
    GuardBlocks,
    /// Blocks noted guarded without a call, shown by the tile table with no
    /// view (`crate::tiletable::lazy`).
    GuardBlocksTabled,
    /// Guard faults that opened a block (`open_faulted`).
    GuardFaults,
    /// Refreshes of host copies (`Prepared::update`: a copy brought up to
    /// date from title memory at a submission).
    Refreshes,
    /// Bytes they copied.
    RefreshBytes,
    /// Bytes landed into title memory from what shaders wrote
    /// (`crate::watch::landing`), by the class of the title buffer there
    /// (`crate::port_classes`): card-only (by class: the title's processor
    /// does not read it).
    LandedCardOnly,
    /// Written-once (by class: the processor wrote it once and does not read
    /// it back; shaders writing it means the class is wrong).
    LandedWrittenOnce,
    /// Read-back (shaders write it, the processor reads it).
    LandedReadBack,
    /// Dynamic (the processor writes it again and again; whether it reads
    /// what shaders wrote is not known).
    LandedDynamic,
    /// No class or no buffer object there (not known whether read).
    LandedUnknown,
    /// Bytes landed into title buffers no code of the title is known to read
    /// (`crate::port_classes::unread_runs`: never locked, nor any buffer
    /// made the same way, not read back or dynamic, no read seen by the read
    /// census; counted at `crate::land::piece` by `crate::landread`, at the
    /// card's address). Not seen: a read with no lock outside the census.
    LandedUnread,
    /// Bytes of declared shader writes left on the card instead of landed
    /// (`VICTORY_LAND_READ_ONLY`, `crate::landread`).
    LeftOnCard,
    /// Bytes `crate::landread` brought back from the card (a write, a lock,
    /// another copy, a release, a reader of ours, a tripwire).
    BroughtBack,
    /// Seals made (`crate::seal`: a copy's pages made read-only).
    SealsMade,
    /// Bytes they made read-only.
    SealBytes,
    /// Refreshes a seal answered.
    SealAnswers,
    /// Seals taken off (a write, ours or the title's, or the memory changed).
    SealsOpened,
    /// Copies closed card-only (`crate::cardonly`, `PAGE_NOACCESS`).
    CardOnlyClosed,
    /// Bytes of them.
    CardOnlyBytes,
    /// KiB walked by askings that overlap our upload arenas
    /// (`crate::upload`; the whole asking's walk is booked here when it
    /// touches an arena).
    ArenaKibWalked,
    /// Refreshes of copies of our upload arenas.
    ArenaRefreshes,
    /// Bytes they copied.
    ArenaRefreshBytes,
    /// Askings of announced memory of ours (`crate::memory`'s directory and
    /// arenas, `VICTORY_MEMORY_ANNOUNCED=1`) answered from the announcements,
    /// no kernel asked.
    AnnouncedAnswers,
    /// KiB of them.
    AnnouncedKib,
    /// Askings that crossed announced memory and other memory: refused.
    AnnouncedPartial,
    /// Writes announced (`crate::watch::announce`).
    AnnouncedWrites,
    /// `check`: askings compared with the kernel's answer.
    AnnouncedChecks,
    /// `check`: 4 KiB parts the kernel found written and nothing announced
    /// (nor a landing wrote): misses, named in the log.
    AnnouncedMisses,
    /// `check`: announced pages the kernel did not find written.
    AnnouncedExtra,
    /// `check`: of the askings compared, those over regions side by side
    /// (the joined asking `=1` answers whole).
    AnnouncedJoinedChecks,
    /// `check`: missed parts announced later (`=1` sends them late).
    AnnouncedLate,
    /// `check`: parts `=1` answered that the kernel found written only at a
    /// later asking, with no announcement between (sent early, or a second
    /// write not announced).
    AnnouncedEarly,
    /// `check`: writers caught at guarded missed parts (named at the close).
    AnnouncedWritersCaught,
    /// KiB walked by askings that overlap any memory of ours from
    /// `crate::upload::reserve_with`: the upload arenas and the directory of title
    /// memory by address with its arenas (`crate::memory`, 16 and 64 MiB).
    OursKibWalked,
    // ---- (B) the census of askings and guards (`crate::askcensus`).
    /// KiB named by refused askings (not walked).
    WatchRefusedKib,
    /// Submissions whose own asking (`watch::ask_once`) had any range: a
    /// submission with nothing to refresh by asking is not counted.
    SubmissionsAsking,
    /// Answered askings by the code path of ours that made them.
    AskSubmission,
    AskAhead,
    AskSettle,
    AskMemory,
    AskRefreshHeapView,
    AskRefreshTable,
    AskRefreshIndirect,
    AskRefreshOther,
    AskLanding,
    AskSeal,
    AskTexture,
    AskOwned,
    AskCheck,
    AskOther,
    /// KiB walked by answered askings, by the class of their first page's
    /// region: ours (arenas and `crate::memory`), the tiled heap's sides, the
    /// moved reservation, the title's write-combined, coherent and cached
    /// graphics regions, the rest.
    WalkOurs,
    WalkTiled,
    WalkReservation,
    WalkGfxWc,
    WalkGfxCoherent,
    WalkGfxCached,
    WalkOther,
    /// 64 KiB blocks the guards tried to make read-only (`GuardBlocks` is
    /// those made and kept).
    GuardAttempts,
    /// Kept, by what is guarded: the tiled heap's processor side, its card
    /// side, the reservation's first part (the descriptor view heap), the
    /// cached graphics regions (`0x9b6000000`), the rest.
    GuardTileCpu,
    GuardTileCard,
    GuardViewHeap,
    GuardGfxCached,
    GuardOther,
    /// Tried, the same.
    GuardTriedTileCpu,
    GuardTriedTileCard,
    GuardTriedViewHeap,
    GuardTriedGfxCached,
    GuardTriedOther,
    // ---- (B) the proof switch (`crate::proof`, `VICTORY_PROOF`).
    /// Kernel askings of the write watch after the world began, counted by
    /// the switch (with `=trip` refused: not in `watch_asks`).
    ProofAsks,
    /// 64 KiB blocks guards were to make read-only after the world began.
    ProofGuards,
    /// Of the askings, refused (`=trip`).
    ProofAsksTripped,
    /// Of the blocks, noted guarded with no protection (`=trip`).
    ProofGuardsTripped,
    // ---- (B) textures (`crate::owntex`, `VICTORY_OWN_TEXTURES`).
    /// Announcements kept for textures (`crate::owntex::announce`; switch on).
    TexAnnounced,
    /// Taken textures detiled because their memory was announced.
    TexAnnouncedDetiled,
    /// KiB they read.
    TexAnnouncedKib,
    /// Taken textures answered held (nothing announced since their last detiling).
    TexHeld,
    /// Texture refreshes that went the old way (watch, guards, hash).
    TexOldPath,
    /// Of them, askings of the write watch, and askings that guard.
    TexWatchAsks,
    TexGuardAsks,
    /// KiB of title memory hashed for textures (refreshes, fingerprints).
    TexHashedKib,
    /// Fingerprints taken at uploads and looks after upload made by the texture pass.
    TexLooks,
    /// `check`: changes the old path found that something announced.
    TexChangesAnnounced,
    /// `check`: changes the old path found that nothing announced (named in the log).
    TexUnannounced,
    /// KiB of tiled-heap memory the title locked, left on the old path.
    TexExcludedKib,
    /// Announcements repeated at another address showing the same bytes.
    TexAnnouncedElsewhere,
    /// When comparing: tiled-heap textures with an unannounced change and no
    /// writer named, guarded once so the next write names its writer.
    TexWriterTraps,
    // ---- (B) the pool of buffers read live by the card (`crate::ownheap`,
    // `VICTORY_OWN_HEAP_CHECK`; all zero without the check). Not seen: a write
    // outside any lock to bytes no compared range holds.
    /// Locks of pool buffers by the title while a submission that read the
    /// buffer had not run on the card.
    HeapWindowLocks,
    /// Pool room handed out again while a submission that read its earlier
    /// buffer had not run.
    HeapWindowReuses,
    /// Fills and ranges read in place whose bytes at the submission's
    /// preparation were compared with those the card had when it ran it.
    HeapCompared,
    /// Of them, the ones that differed with no card copy into them.
    HeapDiffering,
    // ---- (B) the write-combined heap's buffers with unordered access in the
    // own heap's pool (`crate::uaheap`, `VICTORY_CARD_UA_HEAP`).
    /// KiB of such buffers made in the pool (`=1`).
    UaHeapMadeKib,
    /// Bytes the title's `memcpy` read out of such buffers (out of the pool
    /// with `=1`, out of title memory with `=check`).
    UaHeapCopyBytes,
    /// `=check`: title locks and `memcpy` reads of such buffers while shaders'
    /// writes declared on their copy were not landed (the old path and the
    /// form show the title different bytes).
    UaHeapDifferences,
    // ---- (B) the coherent region's census and structure memory (`crate::pool0`;
    // all zero without `VICTORY_POOL0_CENSUS` and `VICTORY_STRUCTURE_MEMORY`).
    /// Submissions whose one asking had any range (census).
    AskingSubmissions,
    /// Of them, those with a range in the coherent graphics region (pool 0).
    Pool0Submissions,
    /// Of them, those whose every range lay there.
    Pool0Only,
    /// Their ranges there, and KiB.
    Pool0Ranges,
    Pool0Kib,
    /// `=1`: askings of `crate::memory` in the structure block answered with no kernel.
    StructAnswers,
    /// Pages of them.
    StructPages,
    /// `=check`: askings whose kernel answer was compared with `=1`'s.
    StructChecks,
    /// `=check`: pages `=1` would have left that the kernel found written (named in the log).
    StructMisses,
    // ---- (C) lists (`crate::list::thin`, `crate::queue`).
    /// Lists the title submitted (`ExecuteCommandLists`, non-null entries).
    ListsSubmitted,
    /// Recordings our list threads replayed to the end (`VICTORY_THIN`).
    ListsReplayed,
    /// Calls they replayed.
    CallsReplayed,
    /// Submitted lists that were host lists already (no path counts this yet:
    /// `fast/hostlists` is to call [`add`] with it).
    HostListsSubmitted,
}

pub(crate) const FIGS: usize = Fig::HostListsSubmitted as usize + 1;

/// The figures' names in the line, and the condition each belongs to.
pub(crate) const NAMES: [(&str, char); FIGS] = [
    ("fresh_asked", 'A'),
    ("fresh_again", 'A'),
    ("tables_made", 'A'),
    ("table_slots", 'A'),
    ("root_tables_made", 'A'),
    ("own_tables_read", 'A'),
    ("runs_bound", 'A'),
    ("slots_mirrored", 'A'),
    ("list_views_made", 'A'),
    ("places_served", 'A'),
    ("places_made", 'A'),
    ("tables_at_fill", 'A'),
    ("tables_fell_back", 'A'),
    ("fell_not_filled", 'A'),
    ("fell_no_place", 'A'),
    ("fell_place_stale", 'A'),
    ("fell_moved", 'A'),
    ("fell_shader", 'A'),
    ("fell_other", 'A'),
    ("fell_index", 'A'),
    ("outside_at_write", 'A'),
    ("sampler_tables_bound", 'A'),
    ("picked_bound", 'A'),
    ("fell_outside", 'A'),
    ("fell_samplers", 'A'),
    ("rest_outside_seen", 'A'),
    ("rest_samplers_seen", 'A'),
    ("rest_picked_seen", 'A'),
    ("rest_pool_asks", 'A'),
    ("notfilled_outside", 'A'),
    ("notfilled_other", 'A'),
    ("notfilled_unclassed", 'A'),
    ("moves_copy_kept", 'A'),
    ("moves_copy_only", 'A'),
    ("moves_missed", 'A'),
    ("outside_in_flight", 'A'),
    ("outside_reuse_checked", 'A'),
    ("watch_asks", 'B'),
    ("watch_kib_walked", 'B'),
    ("watch_refused", 'B'),
    ("unwatched_asks", 'B'),
    ("unwatched_kib", 'B'),
    ("guard_blocks", 'B'),
    ("guard_blocks_tabled", 'B'),
    ("guard_faults", 'B'),
    ("refreshes", 'B'),
    ("refresh_bytes", 'B'),
    ("landed_card_only", 'B'),
    ("landed_written_once", 'B'),
    ("landed_read_back", 'B'),
    ("landed_dynamic", 'B'),
    ("landed_unknown", 'B'),
    ("landed_unread", 'B'),
    ("left_on_card", 'B'),
    ("brought_back", 'B'),
    ("seals_made", 'B'),
    ("seal_bytes", 'B'),
    ("seal_answers", 'B'),
    ("seals_opened", 'B'),
    ("card_only_closed", 'B'),
    ("card_only_bytes", 'B'),
    ("arena_kib_walked", 'B'),
    ("arena_refreshes", 'B'),
    ("arena_refresh_bytes", 'B'),
    ("announced_answers", 'B'),
    ("announced_kib", 'B'),
    ("announced_partial", 'B'),
    ("announced_writes", 'B'),
    ("announced_checks", 'B'),
    ("announced_misses", 'B'),
    ("announced_extra", 'B'),
    ("announced_joined_checks", 'B'),
    ("announced_late", 'B'),
    ("announced_early", 'B'),
    ("announced_writers_caught", 'B'),
    ("ours_kib_walked", 'B'),
    ("watch_refused_kib", 'B'),
    ("submissions_asking", 'B'),
    ("ask_submission", 'B'),
    ("ask_ahead", 'B'),
    ("ask_settle", 'B'),
    ("ask_memory", 'B'),
    ("ask_refresh_heap_view", 'B'),
    ("ask_refresh_table", 'B'),
    ("ask_refresh_indirect", 'B'),
    ("ask_refresh_other", 'B'),
    ("ask_landing", 'B'),
    ("ask_seal", 'B'),
    ("ask_texture", 'B'),
    ("ask_owned", 'B'),
    ("ask_check", 'B'),
    ("ask_other", 'B'),
    ("walk_ours", 'B'),
    ("walk_tiled", 'B'),
    ("walk_reservation", 'B'),
    ("walk_gfx_wc", 'B'),
    ("walk_gfx_coherent", 'B'),
    ("walk_gfx_cached", 'B'),
    ("walk_other", 'B'),
    ("guard_attempts", 'B'),
    ("guard_tile_cpu", 'B'),
    ("guard_tile_card", 'B'),
    ("guard_view_heap", 'B'),
    ("guard_gfx_cached", 'B'),
    ("guard_other", 'B'),
    ("guard_tried_tile_cpu", 'B'),
    ("guard_tried_tile_card", 'B'),
    ("guard_tried_view_heap", 'B'),
    ("guard_tried_gfx_cached", 'B'),
    ("guard_tried_other", 'B'),
    ("proof_asks", 'B'),
    ("proof_guards", 'B'),
    ("proof_asks_tripped", 'B'),
    ("proof_guards_tripped", 'B'),
    ("tex_announced", 'B'),
    ("tex_announced_detiled", 'B'),
    ("tex_announced_kib", 'B'),
    ("tex_held", 'B'),
    ("tex_old_path", 'B'),
    ("tex_watch_asks", 'B'),
    ("tex_guard_asks", 'B'),
    ("tex_hashed_kib", 'B'),
    ("tex_looks", 'B'),
    ("tex_changes_announced", 'B'),
    ("tex_unannounced", 'B'),
    ("tex_excluded_kib", 'B'),
    ("tex_announced_elsewhere", 'B'),
    ("tex_writer_traps", 'B'),
    ("heap_window_locks", 'B'),
    ("heap_window_reuses", 'B'),
    ("heap_compared", 'B'),
    ("heap_differing", 'B'),
    ("ua_heap_made_kib", 'B'),
    ("ua_heap_copy_bytes", 'B'),
    ("ua_heap_differences", 'B'),
    ("asking_submissions", 'B'),
    ("pool0_submissions", 'B'),
    ("pool0_only", 'B'),
    ("pool0_ranges", 'B'),
    ("pool0_kib", 'B'),
    ("struct_answers", 'B'),
    ("struct_pages", 'B'),
    ("struct_checks", 'B'),
    ("struct_misses", 'B'),
    ("lists_submitted", 'C'),
    ("lists_replayed", 'C'),
    ("calls_replayed", 'C'),
    ("host_lists_submitted", 'C'),
];

/// One thread's cells: written by that thread only.
struct Cells([AtomicU64; FIGS]);

impl Cells {
    const fn new() -> Cells {
        Cells([const { AtomicU64::new(0) }; FIGS])
    }
}

/// Every thread's cells (kept when a thread ends: its counts stay).
static THREADS: Mutex<Vec<&'static Cells>> = Mutex::new(Vec::new());
/// Counts of threads whose cells are gone already (a thread ending).
static SPILL: Cells = Cells::new();

thread_local! {
    static MINE: &'static Cells = {
        let cells: &'static Cells = Box::leak(Box::new(Cells::new()));
        THREADS.lock().unwrap_or_else(|e| e.into_inner()).push(cells);
        cells
    };
}

/// Adds `n` to `fig`.
#[inline]
pub(crate) fn add(fig: Fig, n: u64) {
    if MINE
        .try_with(|cells| {
            let cell = &cells.0[fig as usize];
            cell.store(cell.load(Relaxed).wrapping_add(n), Relaxed);
        })
        .is_err()
    {
        SPILL.0[fig as usize].fetch_add(n, Relaxed);
    }
}

/// Every figure summed over the threads now.
pub(crate) fn totals() -> [u64; FIGS] {
    let mut sum = [0u64; FIGS];
    for (s, c) in sum.iter_mut().zip(&SPILL.0) {
        *s = c.load(Relaxed);
    }
    for cells in THREADS.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        for (s, c) in sum.iter_mut().zip(&cells.0) {
            *s = s.wrapping_add(c.load(Relaxed));
        }
    }
    sum
}

/// The landing figure for a title buffer class (`crate::port_classes`
/// numbers: 0 unknown, 1 card-only, 2 written-once, 3 dynamic, 4 read-back;
/// none: no buffer object).
pub(crate) fn landed_fig(class: Option<u8>) -> Fig {
    match class {
        Some(1) => Fig::LandedCardOnly,
        Some(2) => Fig::LandedWrittenOnce,
        Some(3) => Fig::LandedDynamic,
        Some(4) => Fig::LandedReadBack,
        _ => Fig::LandedUnknown,
    }
}

// ---------------------------------------------------------------------------
// Address ranges looked up without a lock: our upload arenas, the regions
// allocated without the write watch.

/// At most this many ranges in a set.
const RANGES: usize = 256;

/// An append-mostly set of address ranges `[start, end)`: a lookup is a walk
/// over atomics, no lock; a range is taken out by zeroing its slot.
pub(crate) struct Ranges {
    starts: [AtomicU64; RANGES],
    ends: [AtomicU64; RANGES],
    /// Slots used so far (a slot once used is looked at for good).
    used: AtomicU64,
    /// Whether any range was ever put in (one load on the paths that ask).
    any: std::sync::atomic::AtomicBool,
    put: Mutex<()>,
}

impl Ranges {
    pub(crate) const fn new() -> Ranges {
        Ranges {
            starts: [const { AtomicU64::new(0) }; RANGES],
            ends: [const { AtomicU64::new(0) }; RANGES],
            used: AtomicU64::new(0),
            any: std::sync::atomic::AtomicBool::new(false),
            put: Mutex::new(()),
        }
    }

    /// Puts `[start, end)` in; false if the set is full.
    pub(crate) fn insert(&self, start: u64, end: u64) -> bool {
        if end <= start {
            return false;
        }
        let _put = self.put.lock().unwrap_or_else(|e| e.into_inner());
        let used = self.used.load(Relaxed) as usize;
        // A free slot first (a range taken out), then a new one.
        let slot = (0..used).find(|&i| self.ends[i].load(Relaxed) == 0).or((used < RANGES).then_some(used));
        let Some(slot) = slot else {
            return false;
        };
        // (The end last: a lookup sees a slot whole or with end 0, empty.)
        self.ends[slot].store(0, Relaxed);
        self.starts[slot].store(start, Relaxed);
        self.ends[slot].store(end, std::sync::atomic::Ordering::Release);
        if slot == used {
            self.used.store(used as u64 + 1, std::sync::atomic::Ordering::Release);
        }
        self.any.store(true, Relaxed);
        true
    }

    /// Takes out the range that starts at `start`, if one does: its bounds.
    pub(crate) fn remove_at(&self, start: u64) -> Option<(u64, u64)> {
        let _put = self.put.lock().unwrap_or_else(|e| e.into_inner());
        let used = self.used.load(Relaxed) as usize;
        let slot = (0..used).find(|&i| self.ends[i].load(Relaxed) != 0 && self.starts[i].load(Relaxed) == start)?;
        let end = self.ends[slot].swap(0, Relaxed);
        Some((start, end))
    }

    /// The range that overlaps `[start, end)`, the first found, and whether
    /// it holds all of `[start, end)`.
    #[inline]
    pub(crate) fn overlap(&self, start: u64, end: u64) -> Option<((u64, u64), bool)> {
        if !self.any.load(Relaxed) {
            return None;
        }
        let used = self.used.load(std::sync::atomic::Ordering::Acquire) as usize;
        for i in 0..used {
            let e = self.ends[i].load(std::sync::atomic::Ordering::Acquire);
            if e == 0 {
                continue;
            }
            let s = self.starts[i].load(Relaxed);
            if s < end && start < e {
                return Some(((s, e), s <= start && end <= e));
            }
        }
        None
    }

    /// Whether `[start, end)` lies wholly in the ranges together (ranges
    /// side by side join).
    pub(crate) fn covers(&self, start: u64, end: u64) -> bool {
        let mut at = start;
        // (Each step passes a range's end: at most one step a range.)
        for _ in 0..=RANGES {
            if at >= end {
                return true;
            }
            match self.overlap(at, at + 1) {
                Some((range, _)) => at = range.1,
                None => return false,
            }
        }
        false
    }

    /// Whether `at` lies in one of the ranges.
    #[inline]
    pub(crate) fn holds(&self, at: u64) -> bool {
        self.overlap(at, at.saturating_add(1)).is_some()
    }
}

// ---------------------------------------------------------------------------
// The world, the frames, the line.

/// Frames presented, and the frame the world began at (`u64::MAX`: not yet).
static FRAMES: AtomicU64 = AtomicU64::new(0);
static WORLD_FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
/// Draws at the last present.
static LAST_DRAWN: AtomicU64 = AtomicU64::new(0);

/// What the line keeps between prints.
struct Kept {
    /// The totals at the world's first frame.
    world: Option<([u64; FIGS], std::time::Instant)>,
    /// The totals and frames at the line before.
    last: [u64; FIGS],
    last_frames: u64,
}

static KEPT: Mutex<Kept> = Mutex::new(Kept { world: None, last: [0; FIGS], last_frames: 0 });

/// The draws a frame must run for the world to have begun (as
/// `crate::capture::frame_drew`).
const WORLD_DRAWS: u64 = 500;

/// A frame was presented with `drawn` draws run so far (the presenting
/// thread).
pub(crate) fn presented(drawn: u64) {
    let frame = FRAMES.fetch_add(1, Relaxed) + 1;
    let before = LAST_DRAWN.swap(drawn, Relaxed);
    if drawn.saturating_sub(before) >= WORLD_DRAWS
        && WORLD_FRAME.compare_exchange(u64::MAX, frame, Relaxed, Relaxed).is_ok()
    {
        let now = totals();
        KEPT.lock().unwrap_or_else(|e| e.into_inner()).world = Some((now, std::time::Instant::now()));
        crate::askcensus::world_began();
        // (The own heap's table of what its pool did not take counts from here too.)
        crate::ownheap::world_began();
        tracing::info!(frame, "port conditions: the world began (the first frame of {WORLD_DRAWS} draws or more); totals count from here");
        #[cfg(windows)]
        modules_line("at the world's begin");
    }
}

/// The process's modules with their bases and ends, one line each (ours,
/// the system's, the drivers'), so that an address a fault or a guard names
/// outside the title can be read as `module+offset` after the run: the bases
/// move from run to run. Printed at the world's begin and at the close
/// request (a module loaded in between shows in the second).
#[cfg(windows)]
pub(crate) fn modules_line(when: &str) {
    use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
    use windows_sys::Win32::System::ProcessStatus::{K32EnumProcessModules, K32GetModuleInformation, MODULEINFO};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut handles = vec![std::ptr::null_mut(); 4096];
    let mut needed = 0u32;
    let mut out = Vec::new();
    // SAFETY: a buffer of the size given; plain queries of our own process.
    unsafe {
        let process = GetCurrentProcess();
        if K32EnumProcessModules(process, handles.as_mut_ptr(), (handles.len() * 8) as u32, &mut needed) == 0 {
            tracing::warn!("process modules ({when}): the list could not be read");
            return;
        }
        for &module in &handles[..(needed as usize / 8).min(handles.len())] {
            let mut info: MODULEINFO = std::mem::zeroed();
            if K32GetModuleInformation(process, module, &mut info, size_of::<MODULEINFO>() as u32) == 0 {
                continue;
            }
            let mut path = [0u16; 512];
            let n = GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) as usize;
            let path = String::from_utf16_lossy(&path[..n.min(path.len())]);
            let base = module as u64;
            out.push((base, base + u64::from(info.SizeOfImage), path));
        }
    }
    out.sort();
    tracing::info!(count = out.len(), "process modules ({when}): base, end, path follow, one a line");
    for (base, end, path) in out {
        tracing::info!("process module: base={base:#x} end={end:#x} path={path}");
    }
}

/// The line (`when`: "every five seconds" or "at the run's end").
pub(crate) fn line(when: &str) {
    let now = totals();
    let frames = FRAMES.load(Relaxed);
    let world_frame = WORLD_FRAME.load(Relaxed);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let (base, since) = match kept.world {
        Some((at, began)) => (at, Some(began.elapsed().as_secs_f64())),
        None => ([0; FIGS], None),
    };
    let world_frames = if world_frame == u64::MAX { frames } else { frames.saturating_sub(world_frame) + 1 };
    let interval = frames.saturating_sub(kept.last_frames);
    let text = format_line(&Snapshot {
        world: since.is_some(),
        frames: world_frames,
        since_world_s: since.unwrap_or(0.0),
        interval_frames: interval,
        totals: std::array::from_fn(|i| now[i].wrapping_sub(base[i])),
        interval_counts: std::array::from_fn(|i| now[i].wrapping_sub(kept.last[i])),
        start_totals: now,
        thin: crate::list::thin::on(),
    });
    kept.last = now;
    kept.last_frames = frames;
    drop(kept);
    tracing::info!("{text} | when={}", when.replace(' ', "_"));
    // The texture announcements' own line beside it (`crate::owntex`).
    #[cfg(windows)]
    crate::owntex::line(when);
    // The census of askings and guards (`crate::askcensus`).
    crate::askcensus::line(when);
    // The coherent region's and structure memory's census (`crate::pool0`): its rows only at
    // the close request and at a normal end, never while the film runs.
    if when != "every five seconds" {
        crate::pool0::lines(when);
    }
    // What the own heap's pool did not take, by maker (`crate::ownheap`): at the close
    // request and at the run's end only.
    crate::ownheap::named_line(when);
}

/// The frames presented since the world began, its first one counted (as the line's
/// `frames=`); `None` before the world.
pub(crate) fn world_frames() -> Option<u64> {
    let world_frame = WORLD_FRAME.load(Relaxed);
    (world_frame != u64::MAX).then(|| FRAMES.load(Relaxed).saturating_sub(world_frame) + 1)
}

/// The figures whose rule is "zero over the run", not over the film: a
/// tripwire or a check's miss before the world began counts as much. The line
/// gives them since the start as well (` | S name_since_start=N`).
pub(crate) const RUN_RULE: [Fig; 7] = [
    Fig::UnwatchedAsks,
    Fig::AnnouncedPartial,
    Fig::AnnouncedMisses,
    Fig::TexUnannounced,
    Fig::StructMisses,
    Fig::AnnouncedLate,
    Fig::AnnouncedEarly,
];

/// What one line says.
pub(crate) struct Snapshot {
    pub(crate) world: bool,
    pub(crate) frames: u64,
    pub(crate) since_world_s: f64,
    pub(crate) interval_frames: u64,
    pub(crate) totals: [u64; FIGS],
    pub(crate) interval_counts: [u64; FIGS],
    /// Every figure since the process began (the line prints [`RUN_RULE`]'s).
    pub(crate) start_totals: [u64; FIGS],
    pub(crate) thin: bool,
}

/// The line's text (pure: the reader's tests and this one's agree on it).
pub(crate) fn format_line(s: &Snapshot) -> String {
    let mut out = format!(
        "port conditions: world={} frames={} since_world_s={:.1} interval_frames={} thin={}",
        u8::from(s.world),
        s.frames,
        s.since_world_s,
        s.interval_frames,
        u8::from(s.thin)
    );
    let mut part = ' ';
    for (i, &(name, condition)) in NAMES.iter().enumerate() {
        if condition != part {
            part = condition;
            let _ = write!(out, " | {condition}");
        }
        let mean = if s.interval_frames == 0 { 0.0 } else { s.interval_counts[i] as f64 / s.interval_frames as f64 };
        let _ = write!(out, " {name}={}/{}", s.totals[i], mean_text(mean));
    }
    out.push_str(" | S");
    for fig in RUN_RULE {
        let _ = write!(out, " {}_since_start={}", NAMES[fig as usize].0, s.start_totals[fig as usize]);
    }
    out
}

/// The title's window was asked to close (the bench harness's `WM_CLOSE`,
/// which the title answers by drawing on until it is ended from outside):
/// the line now, once, so that a reader cuts the film here.
pub(crate) fn close_requested() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        tracing::info!("port conditions: the window was asked to close (WM_CLOSE); the film ends here");
        line("at the close request");
        #[cfg(windows)]
        modules_line("at the close request");
        #[cfg(windows)]
        crate::watch::announced_report("at the close request");
    });
}

/// A mean as the line writes it: enough digits to tell a small figure from
/// zero, none wasted on large ones.
fn mean_text(mean: f64) -> String {
    if mean == 0.0 {
        "0".to_owned()
    } else if mean >= 100.0 {
        format!("{mean:.0}")
    } else if mean >= 1.0 {
        format!("{mean:.2}")
    } else {
        format!("{mean:.4}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_figures_and_the_conditions_in_order() {
        assert_eq!(NAMES.len(), FIGS);
        assert_eq!(NAMES[Fig::FreshAsked as usize].0, "fresh_asked");
        assert_eq!(NAMES[Fig::ListViewsMade as usize], ("list_views_made", 'A'));
        assert_eq!(NAMES[Fig::WatchAsks as usize], ("watch_asks", 'B'));
        assert_eq!(NAMES[Fig::ArenaRefreshBytes as usize], ("arena_refresh_bytes", 'B'));
        assert_eq!(NAMES[Fig::WatchRefusedKib as usize], ("watch_refused_kib", 'B'));
        assert_eq!(NAMES[Fig::AskOther as usize], ("ask_other", 'B'));
        assert_eq!(NAMES[Fig::WalkOther as usize], ("walk_other", 'B'));
        assert_eq!(NAMES[Fig::GuardTriedOther as usize], ("guard_tried_other", 'B'));
        assert_eq!(NAMES[Fig::TexAnnounced as usize], ("tex_announced", 'B'));
        assert_eq!(NAMES[Fig::UaHeapMadeKib as usize], ("ua_heap_made_kib", 'B'));
        assert_eq!(NAMES[Fig::UaHeapDifferences as usize], ("ua_heap_differences", 'B'));
        assert_eq!(NAMES[Fig::ListsSubmitted as usize], ("lists_submitted", 'C'));
        assert_eq!(NAMES[Fig::HostListsSubmitted as usize], ("host_lists_submitted", 'C'));
        let parts: Vec<char> = NAMES.iter().map(|n| n.1).collect();
        assert!(parts.windows(2).all(|w| w[0] <= w[1]), "A, then B, then C");
        let mut names: Vec<&str> = NAMES.iter().map(|n| n.0).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), FIGS, "every name once");
    }

    #[test]
    fn a_thread_counts_into_its_own_cells_and_the_sum_holds_every_thread() {
        let before = totals()[Fig::HostListsSubmitted as usize];
        add(Fig::HostListsSubmitted, 3);
        std::thread::spawn(|| add(Fig::HostListsSubmitted, 4)).join().unwrap();
        // (Other tests may count too, never this figure.)
        assert_eq!(totals()[Fig::HostListsSubmitted as usize] - before, 7);
    }

    #[test]
    fn the_line_has_a_total_and_a_mean_per_figure_by_condition() {
        let mut s = Snapshot {
            world: true,
            frames: 1000,
            since_world_s: 42.04,
            interval_frames: 100,
            totals: [0; FIGS],
            interval_counts: [0; FIGS],
            start_totals: [0; FIGS],
            thin: true,
        };
        s.totals[Fig::TablesMade as usize] = 12345;
        s.interval_counts[Fig::TablesMade as usize] = 450;
        s.totals[Fig::WatchAsks as usize] = 7;
        s.interval_counts[Fig::WatchAsks as usize] = 3;
        let line = format_line(&s);
        assert!(line.starts_with("port conditions: world=1 frames=1000 since_world_s=42.0 interval_frames=100 thin=1 | A fresh_asked=0/0 "));
        assert!(line.contains(" tables_made=12345/4.50 "));
        assert!(line.contains(" | B watch_asks=7/0.0300 "));
        assert!(line.contains(" | C lists_submitted=0/0 "));
        assert!(line.contains(" host_lists_submitted=0/0 | S unwatched_asks_since_start=0 "));
        s.start_totals[Fig::AnnouncedMisses as usize] = 20382;
        assert!(format_line(&s).contains(" announced_misses_since_start=20382 tex_unannounced_since_start=0 struct_misses_since_start=0 "));
        assert!(format_line(&s).ends_with(" struct_misses_since_start=0 announced_late_since_start=0 announced_early_since_start=0"));
        // No interval yet: means are 0, not a division by zero.
        s.interval_frames = 0;
        assert!(format_line(&s).contains(" tables_made=12345/0 "));
    }

    #[test]
    fn landings_are_booked_by_the_class_there() {
        assert_eq!(landed_fig(Some(1)), Fig::LandedCardOnly);
        assert_eq!(landed_fig(Some(2)), Fig::LandedWrittenOnce);
        assert_eq!(landed_fig(Some(3)), Fig::LandedDynamic);
        assert_eq!(landed_fig(Some(4)), Fig::LandedReadBack);
        assert_eq!(landed_fig(Some(0)), Fig::LandedUnknown);
        assert_eq!(landed_fig(None), Fig::LandedUnknown);
    }

    #[test]
    fn ranges_are_found_by_overlap_and_taken_out_by_their_start() {
        let r = Ranges::new();
        assert_eq!(r.overlap(0, u64::MAX), None);
        assert!(r.insert(0x1000, 0x3000));
        assert!(r.insert(0x8000, 0x9000));
        assert!(!r.insert(5, 5), "empty");
        assert_eq!(r.overlap(0x2000, 0x2800), Some(((0x1000, 0x3000), true)));
        assert_eq!(r.overlap(0x2000, 0x4000), Some(((0x1000, 0x3000), false)));
        assert_eq!(r.overlap(0x3000, 0x8000), None, "ends are open");
        assert!(r.holds(0x8fff) && !r.holds(0x9000));
        // Side by side, as the directory and the arena after it.
        assert!(r.insert(0x3000, 0x5000));
        assert!(r.covers(0x2000, 0x4800) && r.covers(0x1000, 0x5000));
        assert!(!r.covers(0x2000, 0x5001) && !r.covers(0x4000, 0x8800), "a hole is not covered");
        assert!(r.remove_at(0x3000).is_some());
        assert_eq!(r.remove_at(0x1000), Some((0x1000, 0x3000)));
        assert_eq!(r.remove_at(0x1000), None);
        assert!(!r.holds(0x2000));
        // The free slot is used again.
        assert!(r.insert(0x20000, 0x30000));
        assert_eq!(r.used.load(Relaxed), 3, "two, and the side-by-side one taken out");
        assert!(r.holds(0x2ffff));
        for i in 0..(RANGES as u64 - 2) {
            assert!(r.insert(0x100000 + i * 16, 0x100000 + i * 16 + 8));
        }
        assert!(!r.insert(1, 2), "full");
    }

    #[test]
    fn means_keep_small_figures_apart_from_zero() {
        assert_eq!(mean_text(0.0), "0");
        assert_eq!(mean_text(0.00012), "0.0001");
        assert_eq!(mean_text(3.14159), "3.14");
        assert_eq!(mean_text(13950.4), "13950");
    }
}
