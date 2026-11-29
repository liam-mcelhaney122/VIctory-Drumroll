//! Views made once and copied after (`VICTORY_VIEW_PLACES=1`; off by
//! default; read at every making, so `VICTORY_AB` can alternate it; design
//! and figures in `re_notes/nativedesc.md` 3.A).
//!
//! The title writes a view once, where it creates it (a holder's record), and
//! copies that record into a new table for nearly every draw
//! (`title+0x4d9efd0`). The layer turned each copy into a host descriptor of
//! its own: a title slot whose record changed is made from scratch
//! (`HostHeap::mirror`), and a table past the host's slots is made per
//! recording (`HostHeap::make_listed`, `make_listed_all`), so one view used by
//! ten slots or ten lists was made ten times (`make_twinned`: the host copy
//! found, the description built, the driver called; 1.3-1.5 us a buffer view,
//! `re_notes/viewstore.md` 3).
//!
//! Here a view's host descriptor is kept in a place of a heap of ours the
//! card does not see, by what the record names (its two words: a views-table
//! entry and generation, or a placed view's address and shape), and a making
//! of the same view in the same form at the same epoch is a copy of that
//! place. The epoch is what a making depends on beyond the view
//! ([`epoch`]): a host copy let go or a placed texture shown at other levels
//! (`crate::host::copies_gone`), a buffer copy gone to the card
//! (`crate::cardonly::promotions`), another buffer object over the memory
//! (`crate::shadow::answers_moved`), a resource released
//! (`crate::descriptor::forgets`), a texture made whole from the store
//! ([`changed`]). That is the rule `crate::bindholders`' store keeps (its
//! check: 0 differences in runs `bh-m1`, `bh-l1`), with the last two added.
//! A place holds the resource its descriptor names, so a copy of it never
//! names a freed resource; stale places are swept and their resource retired
//! as slots' holds are.
//!
//! Places are direct-mapped (one cell a key, the newest wins), each cell
//! behind a mutex of its own that is held only to compare and copy, never
//! while a view is made. Constant buffers and samplers are not placed. A
//! making whose destination is not in a heap of ours the card does not see
//! (no staged place for the thread) is not placed either: a copy may only
//! come from such a heap.
//!
//! The check (`VICTORY_VIEW_PLACES_CHECK=<n>`, 0 by default): every n-th
//! hit is made the old way as well, into the caller's destination, and the
//! bytes (the view's and the twin's) and the resource are compared with the
//! place's; the old making is what the caller gets.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::descriptor::{VIEW_TAG, View};

macro_rules! once {
    ($($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!($($arg)*));
    }};
}
/// What a making holds: the resource its descriptor names, if any.
pub(crate) type Kept = Option<ID3D12Resource>;

#[cfg(test)]
thread_local! {
    static TEST_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether makings are served from places.
pub(crate) fn on() -> bool {
    #[cfg(test)]
    if TEST_ON.get() {
        return true;
    }
    crate::opted!("VICTORY_VIEW_PLACES")
}

fn check_every() -> u64 {
    static EVERY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *EVERY.get_or_init(|| std::env::var("VICTORY_VIEW_PLACES_CHECK").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

/// Cells in the store (`VICTORY_VIEW_PLACES_CELLS`, a power of two from
/// 2^10 to 2^20; 2^16 unless set: 4 MiB of descriptors on a card of 32-byte
/// descriptors, two a cell).
fn cells_wanted() -> usize {
    let asked = std::env::var("VICTORY_VIEW_PLACES_CELLS").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(1 << 16);
    asked.clamp(1 << 10, 1 << 20).next_power_of_two()
}

/// A place not used for this many frames is let go at the next sweep. A
/// place holds the resource its descriptor names, and the layer lets a host
/// copy go only when nothing but the copy holds its resource and it was idle
/// for 4 frames (`crate::shadow::let_go_idle`, `crate::resource::let_go_idle`):
/// a place kept longer than that would keep copies alive that would have
/// gone (and with them the epoch it is valid at). So: the same 4 frames.
const AGE: u64 = 4;
/// Every this many makings asked on a thread, the next [`sweep_cells`] cells
/// are looked at (about 20,000 makings a frame: the whole store of 2^16 cells
/// in about three frames).
const SWEEP_EVERY: u32 = 256;
const SWEEP_CELLS: usize = 256;

/// Cells a sweep looks at: [`SWEEP_CELLS`] up to 2^16 cells, and a 256th of a
/// larger store, so that the whole store is swept in about as many makings as
/// 2^16 cells were (a place kept much longer than [`AGE`] frames keeps host
/// copies alive that would have gone).
fn sweep_cells(cells: usize) -> usize {
    SWEEP_CELLS.max(cells >> 8).min(cells)
}

/// A making's form beside the view: whether a raw twin is made with it, and
/// whether into the thread's staged place (the only place `move_raw` moves a
/// twin to; elsewhere the same view's twin can differ).
pub(crate) fn form(twin: bool, twin_staged: bool) -> u8 {
    u8::from(twin) | u8::from(twin && twin_staged) << 1
}

/// The record's two words as one key, if it is a view's record.
pub(crate) fn key_of(words: [u32; 3]) -> Option<u64> {
    (words[0] == VIEW_TAG).then(|| u64::from(words[2]) << 32 | u64::from(words[1]))
}

/// The cell of `key` in `form` among `cells` (a power of two).
pub(crate) fn cell_of(key: u64, form: u8, cells: usize) -> usize {
    debug_assert!(cells.is_power_of_two());
    // (Every bit of the key and the form reaches every bit of the cell: a
    // finaliser of SplitMix64.)
    let mut h = key ^ u64::from(form).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (h ^ (h >> 31)) as usize & (cells - 1)
}

/// Whether a view of this kind is placed: views of resources and of placed
/// memory. Constant buffers (bound as root views, or copied per draw) and
/// samplers (another heap) are not.
pub(crate) fn placeable(view: &View) -> bool {
    matches!(view, View::Shader(..) | View::Unordered(..) | View::Placed(..))
}

static OURS: AtomicU64 = AtomicU64::new(0);

/// Something a making depends on changed that none of the counts in
/// [`epoch`] says (a texture made whole from the store): every place is
/// stale.
pub(crate) fn changed() {
    OURS.fetch_add(1, Relaxed);
}

/// The sum of everything a making depends on beyond its view; a place made
/// at another sum is not served. Each count only grows, so the sum moves
/// whenever one does.
pub(crate) fn epoch() -> u64 {
    crate::host::copies_gone()
        .wrapping_add(crate::cardonly::promotions())
        .wrapping_add(crate::shadow::answers_moved())
        .wrapping_add(crate::descriptor::forgets())
        .wrapping_add(OURS.load(Relaxed))
}

struct Entry {
    key: u64,
    form: u8,
    epoch: u64,
    seen: u64,
    view: View,
    kept: Kept,
}

impl Drop for Entry {
    fn drop(&mut self) {
        // (A list recorded and not yet sent may name it: the host's rule.)
        if let Some(kept) = self.kept.take() {
            crate::host::retire_resource(kept);
        }
    }
}

struct Store {
    _heap: ID3D12DescriptorHeap,
    start: usize,
    step: usize,
    cells: Box<[Mutex<Option<Entry>>]>,
    sweep_next: AtomicU64,
}

// SAFETY: the heap is a COM object the device made, free-threaded; its
// descriptors are written only under their cell's lock.
unsafe impl Send for Store {}
// SAFETY: as above.
unsafe impl Sync for Store {}

static STORE: std::sync::OnceLock<Option<Store>> = std::sync::OnceLock::new();

fn store() -> Option<&'static Store> {
    STORE
        .get_or_init(|| {
            let host = crate::host::host()?;
            let cells = cells_wanted();
            // SAFETY: plain object creation and queries.
            let (heap, start, step) = unsafe {
                let heap: ID3D12DescriptorHeap = host
                    .device
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                        NumDescriptors: 2 * cells as u32,
                        ..Default::default()
                    })
                    .inspect_err(|e| tracing::warn!(error = %e, "view places: no heap, views are made as before"))
                    .ok()?;
                let start = heap.GetCPUDescriptorHandleForHeapStart().ptr;
                let step = host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
                (heap, start, step)
            };
            tracing::info!(cells, bytes = 2 * cells * step, "view places: store of host descriptors made");
            Some(Store { _heap: heap, start, step, cells: (0..cells).map(|_| Mutex::new(None)).collect(), sweep_next: AtomicU64::new(0) })
        })
        .as_ref()
}

impl Store {
    fn place(&self, cell: usize, which: usize) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.start + (2 * cell + which) * self.step }
    }

    fn lock(&self, cell: usize) -> std::sync::MutexGuard<'_, Option<Entry>> {
        self.cells[cell].lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Lets go of stale places among the next [`sweep_cells`] cells.
    fn sweep(&self, epoch: u64, frame: u64) {
        let n = sweep_cells(self.cells.len());
        let first = self.sweep_next.fetch_add(n as u64, Relaxed) as usize;
        let mut gone = 0;
        for k in 0..n {
            let cell = (first + k) & (self.cells.len() - 1);
            let Ok(mut held) = self.cells[cell].try_lock() else { continue };
            if held.as_ref().is_some_and(|e| e.epoch != epoch || e.seen + AGE < frame) {
                // (Dropped after the lock: the resource is retired.)
                let old = held.take();
                drop(held);
                drop(old);
                gone += 1;
            }
        }
        count(Count::Swept, gone);
    }
}

fn copy(to: D3D12_CPU_DESCRIPTOR_HANDLE, from: D3D12_CPU_DESCRIPTOR_HANDLE) {
    let Some(host) = crate::host::host() else { return };
    // SAFETY: both handles are slots of heaps the card does not see (the
    // callers' and ours), each written by one thread at a time.
    unsafe { host.device.CopyDescriptorsSimple(1, to, from, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) };
}

/// The first 32 bytes of the descriptor at `at` (a heap the card does not
/// see), for the check.
fn bytes_at(at: D3D12_CPU_DESCRIPTOR_HANDLE) -> [u8; 32] {
    let mut bytes = [0u8; 32];
    let _ = crate::host::read_into(at.ptr as *const u8, &mut bytes);
    bytes
}

/// What `make` makes of `view` (whose record words are `words`) into `at`
/// and `twin`, from a place where one stands for it, else made and placed.
/// `cpu_only`: `at` and `twin` lie in heaps the card does not see.
/// `twin_staged`: `twin` is the thread's staged place. `make` is the old
/// making ([`crate::descriptor::host`]'s `make_twinned` into `at`, `twin`).
pub(crate) fn made(
    view: &View,
    words: [u32; 3],
    at: D3D12_CPU_DESCRIPTOR_HANDLE,
    twin: Option<D3D12_CPU_DESCRIPTOR_HANDLE>,
    twin_staged: bool,
    cpu_only: bool,
    make: impl FnOnce() -> Option<Kept>,
) -> Option<Kept> {
    let make = || {
        let made = make();
        if made.is_some() {
            made_for_table();
        }
        made
    };
    if !on() {
        return make();
    }
    if !placeable(view) {
        return make();
    }
    let (Some(key), true) = (key_of(words), cpu_only) else {
        count(Count::NotCpuOnly, u64::from(!cpu_only));
        return make();
    };
    let Some(store) = store() else {
        return make();
    };
    let form = form(twin.is_some(), twin_staged);
    let (epoch, frame) = (epoch(), crate::frame::current());
    let cell = cell_of(key, form, store.cells.len());
    let (sweep, check) = CALLS.with(|c| {
        let n = c.get().wrapping_add(1);
        c.set(n);
        (n % SWEEP_EVERY == 0, check_every() > 0 && u64::from(n) % check_every() == 0)
    });
    if sweep {
        store.sweep(epoch, frame);
    }
    count(Count::Asked, 1);
    let missed = {
        let mut held = store.lock(cell);
        match held.as_mut() {
            Some(e) if e.key == key && e.form == form && e.epoch == epoch && e.view == *view => {
                if check {
                    let placed = (bytes_at(store.place(cell, 0)), bytes_at(store.place(cell, 1)), e.kept.as_ref().map(|k| k.as_raw() as usize));
                    drop(held);
                    return checked(placed, at, twin, make);
                }
                copy(at, store.place(cell, 0));
                if let Some(twin) = twin {
                    copy(twin, store.place(cell, 1));
                }
                e.seen = frame;
                let kept = e.kept.clone();
                drop(held);
                count(Count::Served, 1);
                if IN_TABLES.get() {
                    count(Count::TableCopies, 1);
                    crate::portline::add(crate::portline::Fig::PlacesServed, 1);
                }
                return Some(kept);
            }
            None => Count::MissEmpty,
            Some(e) if e.key == key && e.form == form && e.view == *view => Count::MissEpoch,
            Some(_) => Count::MissOther,
        }
    };
    count(missed, 1);
    let made = make();
    if let Some(kept) = &made {
        let old = {
            let mut held = store.lock(cell);
            copy(store.place(cell, 0), at);
            if let Some(twin) = twin {
                copy(store.place(cell, 1), twin);
            }
            // (At the epoch read before the making: a change during it leaves
            // the place unserved.)
            held.replace(Entry { key, form, epoch, seen: frame, view: view.clone(), kept: kept.clone() })
        };
        drop(old);
        count(Count::Placed, 1);
        if IN_TABLES.get() {
            crate::portline::add(crate::portline::Fig::PlacesMade, 1);
        }
    }
    made
}

/// What a table's fill found for one record (`crate::tablesfill`).
pub(crate) enum AtFill {
    /// The place's descriptor was copied into the destination: the view it
    /// was made from and the resource it holds (both cloned out of the cell).
    Copied(View, Kept),
    /// No place for this record's key in its cell.
    Empty,
    /// A place for it, made at another epoch.
    Epoch,
    /// The cell holds another record's place.
    Other,
    /// Not a view's record, or not a kind that is placed (a constant buffer,
    /// a sampler), or the store is not there.
    Unplaced,
}

/// For a table's fill (`crate::tablesfill`): the host descriptor of the view
/// the record `words` names, copied from its place into `to` (a slot of a
/// heap the card sees, written by this caller alone: the title's fill), if a
/// place of form 0 (no twin) stands for it at the epoch now. No view is made
/// and no view is looked up: the cell is the key's ([`cell_of`]), and the view
/// of a key is fixed for its life (a views-table entry and its generation, or
/// a view named whole by its record), so the place's own view is the
/// record's. The cell's lock is held for the compare and the copy only.
pub(crate) fn fill_into(words: [u32; 3], to: D3D12_CPU_DESCRIPTOR_HANDLE) -> AtFill {
    let Some(key) = key_of(words) else {
        return AtFill::Unplaced;
    };
    let Some(store) = store() else {
        return AtFill::Unplaced;
    };
    let form = form(false, false);
    let cell = cell_of(key, form, store.cells.len());
    let epoch = epoch();
    let mut held = store.lock(cell);
    match held.as_mut() {
        Some(e) if e.key == key && e.form == form && e.epoch == epoch => {
            if !placeable(&e.view) {
                return AtFill::Unplaced;
            }
            copy(to, store.place(cell, 0));
            e.seen = crate::frame::current();
            AtFill::Copied(e.view.clone(), e.kept.clone())
        }
        Some(e) if e.key == key && e.form == form => AtFill::Epoch,
        Some(_) => AtFill::Other,
        None => AtFill::Empty,
    }
}

/// For the check of a table's fill (`VICTORY_TABLES_AT_FILL_CHECK`): the bytes
/// and the resource of the place that stands for `words` at the epoch now, if
/// one does.
pub(crate) fn placed_bytes(words: [u32; 3]) -> Option<([u8; 32], Option<usize>)> {
    let key = key_of(words)?;
    let store = store()?;
    let form = form(false, false);
    let cell = cell_of(key, form, store.cells.len());
    let epoch = epoch();
    let held = store.lock(cell);
    let e = held.as_ref().filter(|e| e.key == key && e.form == form && e.epoch == epoch)?;
    Some((bytes_at(store.place(cell, 0)), e.kept.as_ref().map(|k| k.as_raw() as usize)))
}

/// The first 32 bytes of a descriptor of a heap the card does not see (the
/// check of a table's fill).
pub(crate) fn descriptor_bytes(at: D3D12_CPU_DESCRIPTOR_HANDLE) -> [u8; 32] {
    bytes_at(at)
}

/// The check of a hit: the old making into the caller's places, compared with
/// the place's bytes and resource.
fn checked(
    (view_bytes, twin_bytes, kept): ([u8; 32], [u8; 32], Option<usize>),
    at: D3D12_CPU_DESCRIPTOR_HANDLE,
    twin: Option<D3D12_CPU_DESCRIPTOR_HANDLE>,
    make: impl FnOnce() -> Option<Kept>,
) -> Option<Kept> {
    count(Count::Checked, 1);
    let made = make();
    let Some(made_kept) = &made else {
        count(Count::CheckNotMade, 1);
        once!("VICTORY_VIEW_PLACES_CHECK: a placed view that the old way does not make (made null)");
        return made;
    };
    let now = bytes_at(at);
    let twin_now = twin.map(bytes_at);
    let made_kept = made_kept.as_ref().map(|k| k.as_raw() as usize);
    if now != view_bytes {
        count(Count::CheckBytes, 1);
        once!(placed = ?view_bytes, made = ?now, "VICTORY_VIEW_PLACES_CHECK: a placed view's bytes differ from the old making");
    }
    if twin_now.is_some_and(|t| t != twin_bytes) {
        count(Count::CheckTwin, 1);
        once!("VICTORY_VIEW_PLACES_CHECK: a placed view's twin differs from the old making");
    }
    if made_kept != kept {
        count(Count::CheckKept, 1);
        once!("VICTORY_VIEW_PLACES_CHECK: a placed view names another resource than the old making");
    }
    made
}

// ---------------------------------------------------------------------------
// Counts.

#[derive(Clone, Copy)]
#[repr(usize)]
enum Count {
    Asked,
    Served,
    Placed,
    MissEmpty,
    MissEpoch,
    MissOther,
    NotCpuOnly,
    Swept,
    Checked,
    CheckBytes,
    CheckTwin,
    CheckKept,
    CheckNotMade,
    // Condition (A) of `plan.md` P.goal: descriptor work for draws' tables.
    TableMakings,
    TableCopies,
    TablesMade,
    TablesHashed,
    RecordsHashed,
}

const COUNTS: usize = 18;

static COUNTED: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

thread_local! {
    static CALLS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static COUNTING: std::cell::Cell<[u64; COUNTS]> = const { std::cell::Cell::new([0; COUNTS]) };
    static COUNTED_HERE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static IN_TABLES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While it lives, the thread is in a draw's or dispatch's descriptor tables
/// (`crate::draw::State::tables`): makings there are counted as condition
/// (A)'s.
pub(crate) struct InTables(bool);

impl Drop for InTables {
    fn drop(&mut self) {
        IN_TABLES.set(self.0);
    }
}

pub(crate) fn in_tables() -> InTables {
    InTables(IN_TABLES.replace(true))
}

/// A host descriptor was made (not copied from a place) for whatever asked;
/// counted if a draw's tables asked.
pub(crate) fn made_for_table() {
    if IN_TABLES.get() {
        count(Count::TableMakings, 1);
    }
}

/// A table made afresh in dynamic slots for a draw.
pub(crate) fn table_made() {
    count(Count::TablesMade, 1);
}

/// A table's `records` read and hashed to find it again.
pub(crate) fn table_hashed(records: u64) {
    count(Count::TablesHashed, 1);
    count(Count::RecordsHashed, records);
}

/// Added to the thread's counts, and to the shared ones every 1,024 asks
/// (and at every check difference).
fn count(what: Count, n: u64) {
    if n == 0 {
        return;
    }
    COUNTING.with(|c| {
        let mut counts = c.get();
        counts[what as usize] += n;
        let here = COUNTED_HERE.get() + 1;
        if here >= 1024 || matches!(what, Count::CheckBytes | Count::CheckTwin | Count::CheckKept | Count::CheckNotMade) {
            for (total, n) in COUNTED.iter().zip(counts) {
                total.fetch_add(n, Relaxed);
            }
            counts = [0; COUNTS];
            COUNTED_HERE.set(0);
        } else {
            COUNTED_HERE.set(here);
        }
        c.set(counts);
    });
}

static LAST_EPOCH: AtomicU64 = AtomicU64::new(0);

/// With the frame line: the places per frame over `frames`. Nothing while
/// none was asked for.
pub(crate) fn line(frames: f64) {
    let c = COUNTED.each_ref().map(|t| t.swap(0, Relaxed) as f64 / frames);
    let epoch = epoch();
    let moved = epoch.wrapping_sub(LAST_EPOCH.swap(epoch, Relaxed)) as f64 / frames;
    let at = |what: Count| c[what as usize];
    if at(Count::TableMakings) + at(Count::TableCopies) + at(Count::TablesMade) + at(Count::TablesHashed) > 0.0 {
        tracing::info!(
            "condition (A) per frame, descriptor work for draws' tables: {:.0} host descriptors made, {:.0} copied from a view's place \
             (found by the record's words), {:.0} tables made afresh in dynamic slots, {:.0} tables hashed by their records ({:.0} records read); \
             the condition is 0 in all (tables bound by holders' runs are counted in their own line)",
            at(Count::TableMakings),
            at(Count::TableCopies),
            at(Count::TablesMade),
            at(Count::TablesHashed),
            at(Count::RecordsHashed),
        );
    }
    if at(Count::Asked) + at(Count::NotCpuOnly) == 0.0 {
        return;
    }
    tracing::info!(
        "view places per frame (VICTORY_VIEW_PLACES now {}): {:.0} makings asked, {:.0} served by a copy, {:.0} made and placed; missed: {:.0} empty cell, \
         {:.0} the same view at another epoch, {:.0} another view in the cell; {:.0} not asked (no heap of ours the card does not see); {:.0} places swept; \
         the epoch moved {:.1} times; check: {:.1} compared, {:.1} bytes differed, {:.1} twins differed, {:.1} another resource, {:.1} not made the old way",
        if on() { "on" } else { "off" },
        at(Count::Asked),
        at(Count::Served),
        at(Count::Placed),
        at(Count::MissEmpty),
        at(Count::MissEpoch),
        at(Count::MissOther),
        at(Count::NotCpuOnly),
        at(Count::Swept),
        moved,
        at(Count::Checked),
        at(Count::CheckBytes),
        at(Count::CheckTwin),
        at(Count::CheckKept),
        at(Count::CheckNotMade),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sweep_covers_a_256th_of_a_large_store_and_256_cells_of_a_small_one() {
        assert_eq!(sweep_cells(1 << 10), 256);
        assert_eq!(sweep_cells(1 << 16), 256);
        assert_eq!(sweep_cells(1 << 19), 2048);
        assert_eq!(sweep_cells(1 << 20), 4096);
    }

    #[test]
    fn a_cell_costs_at_most_192_bytes_beside_its_two_descriptors() {
        // (What VICTORY_VIEW_PLACES_CELLS costs in the process's own memory:
        // the cells are written whole when the store is made.)
        assert!(size_of::<Mutex<Option<Entry>>>() <= 192, "{}", size_of::<Mutex<Option<Entry>>>());
    }

    #[test]
    fn keys_are_view_records_only() {
        assert_eq!(key_of([VIEW_TAG, 7, 3]), Some(3 << 32 | 7));
        assert_eq!(key_of([0, 7, 3]), None);
    }

    #[test]
    fn cells_lie_in_the_store_and_forms_part_one_key() {
        let cells = 1 << 10;
        let mut differ = 0;
        for key in (0..5000u64).map(|k| k.wrapping_mul(0x1234_5678_9abc_def1)) {
            let a = cell_of(key, form(false, false), cells);
            let b = cell_of(key, form(true, true), cells);
            assert!(a < cells && b < cells);
            differ += usize::from(a != b);
        }
        assert!(differ > 4900, "{differ}");
        // Neighbouring entries of the views table spread over the cells.
        let used: std::collections::HashSet<usize> = (0..1024u64).map(|i| cell_of(1 << 32 | i, 0, cells)).collect();
        assert!(used.len() > 600, "{}", used.len());
        // And records that differ only in their second word (a generation, a
        // placed view's shape and high address bits).
        let used: std::collections::HashSet<usize> = (0..1024u64).map(|g| cell_of(g << 32 | 7, 0, cells)).collect();
        assert!(used.len() > 600, "{}", used.len());
    }

    #[test]
    fn forms_tell_twins_apart() {
        assert_eq!(form(false, false), 0);
        assert_eq!(form(false, true), 0);
        assert_eq!(form(true, false), 1);
        assert_eq!(form(true, true), 3);
    }

    #[test]
    fn only_views_of_resources_and_placed_memory_are_placed() {
        assert!(placeable(&View::Shader(1, None)));
        assert!(placeable(&View::Unordered(1, 0, None)));
        assert!(placeable(&View::Placed(false, [0; 14], [0; 16])));
        assert!(!placeable(&View::Constant(0x1000, 256)));
        assert!(!placeable(&View::Sampler([0; 13])));
    }

    /// A heap of ours the card does not see, and its first slots.
    fn scratch(host: &crate::host::Host, n: u32) -> Option<(ID3D12DescriptorHeap, usize, usize)> {
        // SAFETY: plain object creation and queries.
        unsafe {
            let heap: ID3D12DescriptorHeap = host
                .device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: n, ..Default::default() })
                .ok()?;
            let start = heap.GetCPUDescriptorHandleForHeapStart().ptr;
            let step = host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            Some((heap, start, step))
        }
    }

    #[test]
    fn a_view_made_once_is_copied_until_the_epoch_or_the_view_changes() {
        let Some(host) = crate::host::host() else {
            return; // no host GPU
        };
        let Some((_heap, start, step)) = scratch(host, 4) else {
            return;
        };
        let slot = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + i * step };
        TEST_ON.set(true);
        // A typed null buffer view: something the driver makes from a
        // description alone, its bytes those of that description.
        let make_into = |at: D3D12_CPU_DESCRIPTOR_HANDLE, elements: u32| {
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_UINT,
                ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                Shader4ComponentMapping: 5768,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D12_BUFFER_SRV { FirstElement: 0, NumElements: elements, ..Default::default() } },
            };
            // SAFETY: a slot of our heap; a null resource with a full description.
            unsafe { host.device.CreateShaderResourceView(None, Some(&desc), at) };
        };
        // (A key no other test's views take: a views-table index far out.)
        let words = [VIEW_TAG, 0x7fff_0001, 0x0123_4567];
        let view = View::Shader(0x5151_0000, None);
        let makings = std::cell::Cell::new(0);
        let ask = |at: D3D12_CPU_DESCRIPTOR_HANDLE, view: &View| {
            made(view, words, at, None, false, true, || {
                makings.set(makings.get() + 1);
                make_into(at, 4);
                Some(None)
            })
        };
        // Made and placed, then served by a copy into another slot.
        let epoch_before = epoch();
        assert_eq!(ask(slot(0), &view).map(|k| k.is_none()), Some(true));
        // (Another test may let a copy go meanwhile: then a second making.)
        assert_eq!(ask(slot(1), &view).map(|k| k.is_none()), Some(true));
        let served = epoch() == epoch_before;
        if served {
            assert_eq!(makings.get(), 1);
            assert_eq!(bytes_at(slot(0)), bytes_at(slot(1)));
        }
        // The epoch moved: made again.
        let before = makings.get();
        changed();
        ask(slot(2), &view);
        assert_eq!(makings.get(), before + 1);
        // Another view under the same record words (a reused entry): made.
        let other = View::Shader(0x5151_0040, None);
        let mut again = 0;
        made(&other, words, slot(3), None, false, true, || {
            again += 1;
            make_into(slot(3), 8);
            Some(None)
        });
        assert_eq!(again, 1);
        // Not a heap of ours the card does not see: made, never placed.
        let mut plain = 0;
        made(&view, words, slot(3), None, false, false, || {
            plain += 1;
            Some(None)
        });
        assert_eq!(plain, 1);
        TEST_ON.set(false);
    }

    /// A table's fill (`crate::tablesfill`): a place at the epoch now is
    /// copied into the destination with its view and resource; one of
    /// another epoch, another record's, none, or a record not placed is not.
    #[test]
    fn a_fill_copies_a_place_of_the_epoch_now_and_nothing_else() {
        let Some(host) = crate::host::host() else {
            return; // no host GPU
        };
        let Some((_heap, start, step)) = scratch(host, 4) else {
            return;
        };
        let slot = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + i * step };
        TEST_ON.set(true);
        let make_into = |at: D3D12_CPU_DESCRIPTOR_HANDLE| {
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_UINT,
                ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                Shader4ComponentMapping: 5768,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D12_BUFFER_SRV { FirstElement: 0, NumElements: 12, ..Default::default() } },
            };
            // SAFETY: a slot of our heap; a null resource with a full description.
            unsafe { host.device.CreateShaderResourceView(None, Some(&desc), at) };
        };
        // (Keys no other test's views take.)
        let words = [VIEW_TAG, 0x7ffe_0001, 0x0765_4321];
        let view = View::Shader(0x5252_0000, None);
        made(&view, words, slot(0), None, false, true, || {
            make_into(slot(0));
            Some(None)
        });
        let epoch_then = epoch();
        match fill_into(words, slot(1)) {
            AtFill::Copied(v, kept) => {
                assert_eq!(v, view);
                assert!(kept.is_none());
                assert_eq!(bytes_at(slot(0)), bytes_at(slot(1)));
                assert!(placed_bytes(words).is_some_and(|(b, k)| b == bytes_at(slot(0)) && k.is_none()));
            }
            // (Another test let a copy go between the making and the fill.)
            AtFill::Epoch => assert_ne!(epoch(), epoch_then),
            _ => panic!("a place made just now"),
        }
        // Another record's key: nothing there (or another's place in the cell).
        assert!(matches!(fill_into([VIEW_TAG, 0x7ffe_0002, 0x0765_4321], slot(2)), AtFill::Empty | AtFill::Other));
        // Not a view's record, a constant buffer's record: not placed.
        assert!(matches!(fill_into([0, 1, 2], slot(2)), AtFill::Unplaced));
        // The epoch moved: not served.
        changed();
        assert!(matches!(fill_into(words, slot(2)), AtFill::Epoch));
        assert!(placed_bytes(words).is_none());
        TEST_ON.set(false);
    }
}
