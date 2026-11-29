//! Views made once and copied after (`VICTORY_VIEW_PLACES=1`; off by
//! default; read at every making, so `VICTORY_AB` can alternate it; design
//! and figures in `re_notes/nativedesc.md` 3.A and 9).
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
//! of the same view in the same form is a copy of that place while the place
//! is valid (`Entry::valid`):
//!
//! - **The host copy it names is still the one a making would name.** A place
//!   records the resource its descriptor names (the host copy's buffer or
//!   texture) and that resource's generation in [`GENS`]; the generation moves
//!   when that copy stops being what a making finds ([`copy_gone`]: a window
//!   or in-place copy taken out of the tables, a texture copy replaced by one
//!   with more levels or let go, a title texture released, a texture made
//!   whole from the store). One copy going stales only the places over it.
//! - **Nothing moved that says another copy may answer for the memory now**,
//!   for which no single copy can be named: a buffer copy gone to the card or
//!   back (`crate::cardonly::promotions`), another buffer object over the
//!   memory (`crate::shadow::answers_moved`), a placed texture shown from
//!   another level ([`levels_moved`]). These stay one count for all places
//!   ([`epoch`]); they are rare beside copies let go (run 6: copies closed
//!   card-only 0.01 a frame).
//!
//! A copy can be let go while a making uses it only through those calls, and
//! the count [`GONE`] they move is read before and after a making: a place is
//! not kept if it moved meanwhile. A place holds the resource its descriptor
//! names, so a copy of it never names a freed resource.
//!
//! Places lie in sets of [`WAYS`] (the set is the key's, by a fixed
//! calculation); a live place (valid and used within [`AGE`] frames) is never
//! put out for another view: when all ways of a set are live, the new view is
//! not placed and that is counted ("set full"). So "no place" at a table's fill
//! means the view was not made since its copy came, or its set was full,
//! counted apart. Each set is behind one mutex held only to compare and copy,
//! never while a view is made. Constant buffers and samplers are not placed.
//!
//! The check (`VICTORY_VIEW_PLACES_CHECK=<n>`, 0 by default): every n-th
//! hit is made the old way as well, into the caller's destination, and the
//! bytes (the view's and the twin's) and the resource are compared with the
//! place's; the old making is what the caller gets. A place that outlived its
//! copy shows there as another resource (or other bytes).
//!
//! Counts are kept per thread and summed at the line (exact for the line's
//! interval, as `crate::portline`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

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

/// Ways of a set.
const WAYS: usize = 4;

/// Places in the store (`VICTORY_VIEW_PLACES_CELLS`, a power of two from
/// 2^12 to 2^21; 2^17 unless set: 131,072 places in 32,768 sets, 8 MiB of
/// descriptors on a card of 32-byte descriptors, two a place).
fn places_wanted() -> usize {
    let asked = std::env::var("VICTORY_VIEW_PLACES_CELLS").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(1 << 17);
    asked.clamp(1 << 12, 1 << 21).next_power_of_two()
}

/// A place not used for this many frames may be put out for another view
/// (and is let go at the next sweep). A place holds the resource its
/// descriptor names, and the layer lets a host copy go only when nothing but
/// the copy holds its resource and it was idle for 4 frames
/// (`crate::shadow::let_go_idle`, `crate::resource::let_go_idle`): a place
/// kept longer than that would keep copies alive that would have gone. So:
/// the same 4 frames.
const AGE: u64 = 4;
/// Every this many makings asked on a thread, the next [`SWEEP_SETS`] sets
/// are looked at.
const SWEEP_EVERY: u32 = 256;
const SWEEP_SETS: usize = 64;

/// Sets a sweep looks at: [`SWEEP_SETS`] up to 2^14 sets (2^16 places), and
/// a 256th of a larger store (the integrator's rule of `fast/combined`
/// `a334b29e4`), so that the whole store is swept in about as many makings
/// whatever its size: a place kept much longer than [`AGE`] frames keeps host
/// copies alive that would have gone.
fn sweep_sets(sets: usize) -> usize {
    SWEEP_SETS.max(sets >> 8).min(sets)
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

/// Every bit of `x` reaches every bit of the result (a finaliser of
/// SplitMix64).
fn mix(mut h: u64) -> u64 {
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^ (h >> 31)
}

/// The set of `key` in `form` among `sets` (a power of two).
pub(crate) fn set_of(key: u64, form: u8, sets: usize) -> usize {
    debug_assert!(sets.is_power_of_two());
    mix(key ^ u64::from(form).wrapping_mul(0x9E37_79B9_7F4A_7C15)) as usize & (sets - 1)
}

/// Whether a view of this kind is placed: views of resources and of placed
/// memory. Constant buffers (bound as root views, or copied per draw) and
/// samplers (another heap) are not.
pub(crate) fn placeable(view: &View) -> bool {
    matches!(view, View::Shader(..) | View::Unordered(..) | View::Placed(..))
}

// ---------------------------------------------------------------------------
// Validity.

/// Generations of the resources host copies hand to descriptors, by a hash
/// of the resource's address (several resources share a counter: a move for
/// one makes the places over the others be made again, nothing worse).
const GENERATIONS: usize = 1 << 16;
static GENS: [AtomicU32; GENERATIONS] = [const { AtomicU32::new(0) }; GENERATIONS];
/// Every [`copy_gone`] so far (read around a making: see the module).
static GONE: AtomicU64 = AtomicU64::new(0);
/// Placed textures shown from another level (see [`levels_moved`]).
static LEVELS: AtomicU64 = AtomicU64::new(0);
/// What only tests and the rare whole-store change move ([`changed`]).
static OURS: AtomicU64 = AtomicU64::new(0);

/// The generation of `resource` now (tests).
#[cfg(test)]
pub(crate) fn generation(resource: &ID3D12Resource) -> u32 {
    generation_of(resource.as_raw() as usize).load(Relaxed)
}

fn generation_of(resource: usize) -> &'static AtomicU32 {
    &GENS[mix(resource as u64) as usize & (GENERATIONS - 1)]
}

/// A copy token (`crate::tablemoves`): which host copy a descriptor names and
/// that copy's generation when the descriptor was made, in one word. 0: not
/// known. [`NO_COPY`]: the descriptor names no copy of ours (a null view),
/// which no copy going can stale.
pub(crate) const NO_COPY: u64 = 1 << 63;
const TOKEN_KNOWN: u64 = 1 << 62;

/// The token of a descriptor naming the copy at `copy` (its resource's
/// address; 0 for none) made at `generation` (pure but for the bucket's
/// calculation, which is [`generation_of`]'s).
pub(crate) fn token_of(copy: usize, generation: u32) -> u64 {
    if copy == 0 {
        return NO_COPY;
    }
    let bucket = (mix(copy as u64) as usize & (GENERATIONS - 1)) as u64;
    TOKEN_KNOWN | bucket << 32 | u64::from(generation)
}

/// Whether a descriptor of token `token` still names a copy that a making
/// would name: `None` the token is not known, else whether the copy's
/// generation is the one it was made at. One load and a comparison.
#[inline]
pub(crate) fn token_valid(token: u64) -> Option<bool> {
    if token == NO_COPY {
        return Some(true);
    }
    if token & TOKEN_KNOWN == 0 {
        return None;
    }
    let bucket = ((token >> 32) as usize) & (GENERATIONS - 1);
    Some(GENS[bucket].load(Relaxed) == token as u32)
}

/// The token of `resource` as it is now (tests: a descriptor made now of it).
#[cfg(test)]
pub(crate) fn token_now(resource: Option<&ID3D12Resource>) -> u64 {
    match resource {
        None => NO_COPY,
        Some(r) => {
            let at = r.as_raw() as usize;
            token_of(at, generation_of(at).load(Relaxed))
        }
    }
}

/// The host copy whose resource is `resource` is no longer what a making
/// finds for its memory or its title texture (taken out of the tables,
/// replaced, let go, made whole from the store): the places whose descriptor
/// names it are stale. Called where that happens, before the copy is
/// retired.
pub(crate) fn copy_gone(resource: &ID3D12Resource) {
    copy_gone_at(resource.as_raw() as usize);
}

fn copy_gone_at(resource: usize) {
    generation_of(resource).fetch_add(1, Relaxed);
    GONE.fetch_add(1, Relaxed);
    count(Count::CopiesGone, 1);
}

/// A placed texture shows from another first level
/// (`crate::descriptor::host::levels_changed`): no single resource names it,
/// so every place is stale.
pub(crate) fn levels_moved() {
    LEVELS.fetch_add(1, Relaxed);
}

/// Every place is stale (tests).
#[cfg(test)]
pub(crate) fn changed() {
    OURS.fetch_add(1, Relaxed);
}

/// What every place depends on that no single copy says: a place made at
/// another value is not served. Each count only grows.
///
/// With the per-copy rule of tables deciding (`VICTORY_TABLE_MOVES=1`,
/// `crate::tablemoves`), none of the three: promotions keep the copy and its
/// resource (no making reads card-only state), and the movers of
/// `answers_moved` and of the levels shown name their copy then
/// (`crate::shadow::register`, `crate::resource`'s `uploaded` and
/// `card_wrote`; `re_notes/tablemoves.md` 1.2), so a place is stale only by
/// its own copy's generation. `VICTORY_VIEW_PLACES_CHECK` compares bytes and
/// resource and so checks that.
pub(crate) fn epoch() -> u64 {
    if crate::tablemoves::rule_on() {
        return OURS.load(Relaxed);
    }
    crate::cardonly::promotions()
        .wrapping_add(crate::shadow::answers_moved())
        .wrapping_add(LEVELS.load(Relaxed))
        .wrapping_add(OURS.load(Relaxed))
}

struct Entry {
    key: u64,
    form: u8,
    epoch: u64,
    /// The resource the descriptor names (its address; 0 for none) and its
    /// generation when the place was made.
    copy: usize,
    generation: u32,
    seen: u64,
    view: View,
    kept: Kept,
    /// Where it was made, and [`stamps_now`] then (the check names a
    /// difference's case by them).
    path: Path,
    stamps: [u16; 4],
}

impl Entry {
    /// Whether the place still stands for its view (see the module).
    fn valid(&self, epoch: u64) -> bool {
        self.epoch == epoch && (self.copy == 0 || generation_of(self.copy).load(Relaxed) == self.generation)
    }

    fn live(&self, epoch: u64, frame: u64) -> bool {
        self.valid(epoch) && self.seen + AGE >= frame
    }
}

/// Whether `e` is valid at `epoch` (for tests).
#[cfg(test)]
fn valid(e: &Entry, epoch: u64) -> bool {
    e.valid(epoch)
}

impl Drop for Entry {
    fn drop(&mut self) {
        // (A list recorded and not yet sent may name it: the host's rule.)
        if let Some(kept) = self.kept.take() {
            crate::host::retire_resource(kept);
        }
    }
}

type Set = [Option<Entry>; WAYS];

struct Store {
    _heap: ID3D12DescriptorHeap,
    start: usize,
    step: usize,
    sets: Box<[Mutex<Set>]>,
    sweep_next: AtomicU64,
}

// SAFETY: the heap is a COM object the device made, free-threaded; its
// descriptors are written only under their set's lock.
unsafe impl Send for Store {}
// SAFETY: as above.
unsafe impl Sync for Store {}

static STORE: std::sync::OnceLock<Option<Store>> = std::sync::OnceLock::new();

fn store() -> Option<&'static Store> {
    STORE
        .get_or_init(|| {
            let host = crate::host::host()?;
            let places = places_wanted();
            // SAFETY: plain object creation and queries.
            let (heap, start, step) = unsafe {
                let heap: ID3D12DescriptorHeap = host
                    .device
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                        NumDescriptors: 2 * places as u32,
                        ..Default::default()
                    })
                    .inspect_err(|e| tracing::warn!(error = %e, "view places: no heap, views are made as before"))
                    .ok()?;
                let start = heap.GetCPUDescriptorHandleForHeapStart().ptr;
                let step = host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
                (heap, start, step)
            };
            let sets = places / WAYS;
            tracing::info!(
                places,
                sets,
                descriptor_bytes = 2 * places * step,
                entry_bytes = places * size_of::<Option<Entry>>(),
                "view places: store of host descriptors made"
            );
            Some(Store {
                _heap: heap,
                start,
                step,
                sets: (0..sets).map(|_| Mutex::new([const { None }; WAYS])).collect(),
                sweep_next: AtomicU64::new(0),
            })
        })
        .as_ref()
}

impl Store {
    fn place(&self, set: usize, way: usize, which: usize) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.start + (2 * (set * WAYS + way) + which) * self.step }
    }

    fn lock(&self, set: usize) -> std::sync::MutexGuard<'_, Set> {
        self.sets[set].lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Lets go of stale and aged places among the next [`SWEEP_SETS`] sets.
    fn sweep(&self, epoch: u64, frame: u64) {
        let n = sweep_sets(self.sets.len());
        let first = self.sweep_next.fetch_add(n as u64, Relaxed) as usize;
        let (mut stale, mut aged) = (0, 0);
        let mut gone: Vec<Entry> = Vec::new();
        for k in 0..n {
            let set = (first + k) & (self.sets.len() - 1);
            let Ok(mut held) = self.sets[set].try_lock() else { continue };
            for way in held.iter_mut() {
                let why = match way.as_ref() {
                    Some(e) if !e.valid(epoch) => 1,
                    Some(e) if e.seen + AGE < frame => 2,
                    _ => 0,
                };
                if why > 0 {
                    stale += u64::from(why == 1);
                    aged += u64::from(why == 2);
                    if let Some(e) = way.as_ref() {
                        history_now(e.key, if why == 1 { Became::SweptStale } else { Became::SweptUnused });
                    }
                    gone.extend(way.take());
                }
            }
        }
        // (Dropped after the locks: the resources are retired.)
        drop(gone);
        count(Count::SweptStale, stale);
        count(Count::SweptAged, aged);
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

/// What a set has for `key` in `form`: the way of its place, and whether
/// that place is valid now.
fn find(set: &Set, key: u64, form: u8, epoch: u64) -> Option<(usize, bool)> {
    set.iter().position(|w| w.as_ref().is_some_and(|e| e.key == key && e.form == form)).map(|way| (way, set[way].as_ref().is_some_and(|e| e.valid(epoch))))
}

/// The way a new place for `key` goes to: its own stale one, an empty one,
/// one not live (stale or not used for [`AGE`] frames), else none (every
/// way live: no live place is put out).
fn room(set: &Set, key: u64, form: u8, epoch: u64, frame: u64) -> Option<usize> {
    set.iter()
        .position(|w| w.as_ref().is_some_and(|e| e.key == key && e.form == form))
        .or_else(|| set.iter().position(Option::is_none))
        .or_else(|| set.iter().position(|w| w.as_ref().is_some_and(|e| !e.live(epoch, frame))))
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
    let set = set_of(key, form, store.sets.len());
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
        let mut held = store.lock(set);
        match find(&held, key, form, epoch) {
            Some((way, true)) if held[way].as_ref().is_some_and(|e| e.view == *view) => {
                let e = held[way].as_mut().expect("found");
                if check {
                    let placed = (bytes_at(store.place(set, way, 0)), bytes_at(store.place(set, way, 1)), e.kept.as_ref().map(|k| k.as_raw() as usize));
                    let case = (e.path, e.stamps);
                    drop(held);
                    return checked(placed, at, twin, view, case, make);
                }
                copy(at, store.place(set, way, 0));
                if let Some(twin) = twin {
                    copy(twin, store.place(set, way, 1));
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
            Some((way, true)) => {
                // (The same record words, another view: cannot be while the
                // words name one view for life; counted, made again.)
                let _ = way;
                Count::MissOtherView
            }
            Some((way, false)) => {
                let e = held[way].as_ref().expect("found");
                if e.epoch != epoch { Count::MissEpoch } else { Count::MissCopyGone }
            }
            None => Count::MissNone,
        }
    };
    count(missed, 1);
    let gone_before = GONE.load(Relaxed);
    let stamps_before = stamps_now();
    let made = make();
    if let Some(kept) = &made {
        let copy_at = kept.as_ref().map_or(0, |k| k.as_raw() as usize);
        let generation = generation_of(copy_at).load(Relaxed);
        // (A copy that went while it was made: not placed.)
        if GONE.load(Relaxed) != gone_before {
            count(Count::NotPlacedGone, 1);
            return made;
        }
        let old = {
            let mut held = store.lock(set);
            match room(&held, key, form, epoch, frame) {
                Some(way) => {
                    copy(store.place(set, way, 0), at);
                    if let Some(twin) = twin {
                        copy(store.place(set, way, 1), twin);
                    }
                    // (At the epoch read before the making: a change during it
                    // leaves the place unserved.)
                    let path = if CREATING.get() { Path::Creation } else { Path::Making };
                    let entry = Entry { key, form, epoch, copy: copy_at, generation, seen: frame, view: view.clone(), kept: kept.clone(), path, stamps: stamps_before };
                    if let Some(old) = held[way].as_ref().filter(|e| e.key != key) {
                        history_now(old.key, Became::PutOut);
                    }
                    history_now(key, Became::Placed);
                    Some(held[way].replace(entry))
                }
                None => None,
            }
        };
        match old {
            Some(old) => {
                drop(old);
                count(Count::Placed, 1);
                if IN_TABLES.get() {
                    crate::portline::add(crate::portline::Fig::PlacesMade, 1);
                }
            }
            None => count(Count::SetFull, 1),
        }
    }
    made
}

/// What a table's fill found for one record (`crate::tablesfill`).
pub(crate) enum AtFill {
    /// The place's descriptor was copied into the destination: the view it
    /// was made from and the resource it holds (both cloned out of the set),
    /// and the copy token of the place ([`token_of`]: the copy it names and
    /// that copy's generation when the place was made).
    Copied(View, Kept, u64),
    /// No place for this record's key: its view was not made since its copy
    /// came (or its set was full when it was: counted at the making).
    Empty,
    /// A place for it, stale: its copy went, or the epoch moved.
    Epoch,
    /// Not a view's record, or not a kind that is placed (a constant buffer,
    /// a sampler), or the store is not there.
    Unplaced,
}

/// For a table's fill (`crate::tablesfill`): the host descriptor of the view
/// the record `words` names, copied from its place into `to` (a slot of a
/// heap the card sees, written by this caller alone: the title's fill), if a
/// valid place of form 0 (no twin) stands for it. No view is made and no view
/// is looked up: the set is the key's ([`set_of`]), and the view of a key is
/// fixed for its life (a views-table entry and its generation, or a view
/// named whole by its record), so the place's own view is the record's. The
/// set's lock is held for the compare and the copy only.
pub(crate) fn fill_into(words: [u32; 3], to: D3D12_CPU_DESCRIPTOR_HANDLE) -> AtFill {
    let Some(key) = key_of(words) else {
        return AtFill::Unplaced;
    };
    let Some(store) = store() else {
        return AtFill::Unplaced;
    };
    let form = form(false, false);
    let set = set_of(key, form, store.sets.len());
    let epoch = epoch();
    let mut held = store.lock(set);
    match find(&held, key, form, epoch) {
        Some((way, true)) => {
            let e = held[way].as_mut().expect("found");
            if !placeable(&e.view) {
                return AtFill::Unplaced;
            }
            copy(to, store.place(set, way, 0));
            e.seen = crate::frame::current();
            AtFill::Copied(e.view.clone(), e.kept.clone(), token_of(e.copy, e.generation))
        }
        Some((_, false)) => AtFill::Epoch,
        None => AtFill::Empty,
    }
}

/// For the check of a table's fill (`VICTORY_TABLES_AT_FILL_CHECK`): the bytes
/// and the resource of the valid place that stands for `words`, if one does.
pub(crate) fn placed_bytes(words: [u32; 3]) -> Option<([u8; 32], Option<usize>)> {
    let key = key_of(words)?;
    let store = store()?;
    let form = form(false, false);
    let set = set_of(key, form, store.sets.len());
    let epoch = epoch();
    let held = store.lock(set);
    let (way, true) = find(&held, key, form, epoch)? else {
        return None;
    };
    let e = held[way].as_ref()?;
    Some((bytes_at(store.place(set, way, 0)), e.kept.as_ref().map(|k| k.as_raw() as usize)))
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
    view: &View,
    (path, stamps): (Path, [u16; 4]),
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
        once!("VICTORY_VIEW_PLACES_CHECK: a placed view names another resource than the old making (a place that outlived its copy)");
    }
    if now != view_bytes || made_kept != kept || twin_now.is_some_and(|t| t != twin_bytes) {
        note_case(0, view, path, stamps);
    }
    made
}

// ---------------------------------------------------------------------------
// Places made where the title creates a view (`VICTORY_VIEW_PLACES_AT_CREATE`).

/// Whether our device's `create_*` makes the view's place right after it
/// writes the record (on the title's thread): the title writes each view once
/// into its holder's record (a view of the context's own holders anew for each
/// draw, `title+0x4d9f200` -> our device's `+0x230` with the holder's fixed
/// record, then the filler copies it), so the fill finds the place made.
/// `crate::opted!`: `VICTORY_AB` can alternate it.
pub(crate) fn at_create() -> bool {
    on() && crate::opted!("VICTORY_VIEW_PLACES_AT_CREATE")
}

/// Counts of [`at_create`]: asked, placed now, there already, not made (the
/// view's host resource is not known yet: a texture without its host copy),
/// and the processor's cycles it took on the title's threads.
pub(crate) fn created(placed: bool, already: bool, cycles: u64) {
    count(Count::CreateAsked, 1);
    count(if already { Count::CreateThere } else if placed { Count::CreatePlaced } else { Count::CreateNotMade }, 1);
    count(Count::CreateCycles, cycles);
}

/// What a table's fill would find for `words` now, without a copy or a
/// count: `None` a valid place of form 0, `Some(false)` none, `Some(true)`
/// a stale one.
pub(crate) fn probe(words: [u32; 3]) -> Option<bool> {
    let (Some(key), Some(store)) = (key_of(words), store()) else {
        return Some(false);
    };
    let set = set_of(key, 0, store.sets.len());
    let held = store.lock(set);
    match find(&held, key, 0, epoch()) {
        Some((_, true)) => None,
        Some((_, false)) => Some(true),
        None => Some(false),
    }
}

/// Whether a valid place of form 0 stands for `words` now (no copy, no
/// count): what a table's fill would find.
pub(crate) fn placed_now(words: [u32; 3]) -> bool {
    let (Some(key), Some(store)) = (key_of(words), store()) else {
        return false;
    };
    let set = set_of(key, 0, store.sets.len());
    let held = store.lock(set);
    matches!(find(&held, key, 0, epoch()), Some((_, true)))
}

// ---------------------------------------------------------------------------
// The census of fill-time misses (`VICTORY_VIEW_PLACES_CENSUS=1`, read once,
// off by default; free when off: one load of a once-read bool).

pub(crate) fn census_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_VIEW_PLACES_CENSUS"))
}

const HISTORY: usize = 1 << 18;
/// By a hash of the record's key: the key and the frame its record was last
/// written by our device (`created_now`), and the key and what last became of
/// its place (`history_now`). Several keys share an entry: the census says
/// "not seen" then, never another key's history.
static CREATED: [(AtomicU64, AtomicU64); HISTORY] = [const { (AtomicU64::new(0), AtomicU64::new(0)) }; HISTORY];
static PLACED: [(AtomicU64, AtomicU64); HISTORY] = [const { (AtomicU64::new(0), AtomicU64::new(0)) }; HISTORY];

/// What became of a key's place last.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u64)]
enum Became {
    Placed = 1,
    SweptStale = 2,
    SweptUnused = 3,
    PutOut = 4,
}

fn history_slot(key: u64) -> usize {
    mix(key ^ 0x5851_F42D_4C95_7F2D) as usize & (HISTORY - 1)
}

/// Our device wrote a record naming `words` (`crate::descriptor` `record`).
pub(crate) fn created_now(words: [u32; 3]) {
    if !census_on() {
        return;
    }
    let Some(key) = key_of(words) else { return };
    let e = &CREATED[history_slot(key)];
    e.0.store(key, Relaxed);
    e.1.store(crate::frame::current(), Relaxed);
}

fn history_now(key: u64, became: Became) {
    if !census_on() {
        return;
    }
    let e = &PLACED[history_slot(key)];
    e.0.store(key, Relaxed);
    e.1.store(became as u64, Relaxed);
}

/// Kinds of a missed view, in the census line's order.
const KINDS: [&str; 8] = ["texture view", "buffer view of a resource", "unordered texture", "unordered buffer", "placed texture", "placed buffer", "gone (no view)", "other"];

fn kind_of(view: Option<&View>) -> usize {
    let Some(view) = view else { return 6 };
    let texture = crate::descriptor::host::is_texture_view(view);
    match view {
        View::Shader(..) => usize::from(!texture),
        View::Unordered(..) => 2 + usize::from(!texture),
        View::Placed(..) => 4 + usize::from(!texture),
        _ => 7,
    }
}

/// Regions of the census: `crate::ownbuf::account`'s rows (the moved
/// reservation's parts, the tiled heap's two sides, the title's declared
/// regions, below 4 GiB, other), then "no address" (views of texture objects).
const REGIONS: usize = crate::ownbuf::account::REGIONS + 1;

/// A table's fill found no valid place for `words` (`stale`: a place, stale).
pub(crate) fn fill_missed(words: [u32; 3], stale: bool) {
    if !census_on() {
        return;
    }
    let Some(key) = key_of(words) else { return };
    let view = crate::descriptor::view_of(words);
    let kind = kind_of(view.as_ref());
    let region = view
        .as_ref()
        .and_then(crate::descriptor::host::view_address)
        .filter(|&a| a != 0)
        .map_or(REGIONS - 1, |a| crate::ownbuf::account::region(a as usize).min(REGIONS - 2));
    let now = crate::frame::current();
    let created = &CREATED[history_slot(key)];
    let age = if created.0.load(Relaxed) != key {
        3
    } else {
        match now.saturating_sub(created.1.load(Relaxed)) {
            0 => 0,
            1..=3 => 1,
            _ => 2,
        }
    };
    let placed = &PLACED[history_slot(key)];
    let history = if placed.0.load(Relaxed) != key {
        0
    } else {
        match placed.1.load(Relaxed) {
            1 => 1,
            2 => 2,
            3 => 3,
            _ => 4,
        }
    };
    let mut c = CENSUS.lock().unwrap_or_else(|e| e.into_inner());
    c.kinds[kind] += 1;
    if c.regions.len() < REGIONS {
        c.regions.resize(REGIONS, 0);
    }
    c.regions[region] += 1;
    c.ages[age] += 1;
    c.history[history] += 1;
    c.stale += u64::from(stale);
    c.missed += 1;
}

struct Census {
    missed: u64,
    stale: u64,
    kinds: [u64; 8],
    regions: Vec<u64>,
    ages: [u64; 4],
    history: [u64; 5],
}

static CENSUS: Mutex<Census> = Mutex::new(Census { missed: 0, stale: 0, kinds: [0; 8], regions: Vec::new(), ages: [0; 4], history: [0; 5] });

/// With the places line: the census per frame since the last line.
fn census_line(frames: f64) {
    if !census_on() {
        return;
    }
    let c = std::mem::replace(&mut *CENSUS.lock().unwrap_or_else(|e| e.into_inner()), Census { missed: 0, stale: 0, kinds: [0; 8], regions: Vec::new(), ages: [0; 4], history: [0; 5] });
    if c.missed == 0 {
        return;
    }
    let per = |n: u64| n as f64 / frames;
    let mut kinds = String::new();
    for (name, n) in KINDS.iter().zip(c.kinds) {
        if n > 0 {
            kinds.push_str(&format!("{name} {:.0}, ", per(n)));
        }
    }
    let mut regions = String::new();
    for (r, &n) in c.regions.iter().enumerate() {
        if n > 0 {
            let name = if r == REGIONS - 1 { "no address".to_owned() } else { crate::ownbuf::account::region_name(r) };
            regions.push_str(&format!("{name} {:.0}, ", per(n)));
        }
    }
    tracing::info!(
        "view places census of the fills' misses per frame (VICTORY_VIEW_PLACES_CENSUS): {:.0} missed ({:.0} of them a stale place); by kind: {}by region: {}\
         by the frames since our device wrote the record: same frame {:.0}, 1-3 {:.0}, 4 or more {:.0}, not seen written {:.0}; by its place before: \
         never placed {:.0}, placed {:.0}, let go stale {:.0}, let go unused {:.0}, put out for another view {:.0}",
        per(c.missed),
        per(c.stale),
        kinds,
        regions,
        per(c.ages[0]),
        per(c.ages[1]),
        per(c.ages[2]),
        per(c.ages[3]),
        per(c.history[0]),
        per(c.history[1]),
        per(c.history[2]),
        per(c.history[3]),
        per(c.history[4]),
    );
}

// ---------------------------------------------------------------------------
// The check's differences by case (both checks: the places' and the fill's).

/// What may have moved since a place was made that no validity rule of its
/// own saw (to name the mover of a difference): host copies let go in all
/// (`crate::host::copies_gone`), resources released
/// (`crate::descriptor::forgets`), buffers registered over a window, buffers
/// released with their copy (`crate::shadow::answer_movers`).
fn stamps_now() -> [u16; 4] {
    let [covered, released] = crate::shadow::answer_movers();
    // (Their low 16 bits: a difference within a place's life of a few frames
    // is all the check asks of them.)
    [crate::host::copies_gone() as u16, crate::descriptor::forgets() as u16, covered as u16, released as u16]
}

const MOVERS: [&str; 4] = ["a host copy let go", "a resource released", "a buffer over a window", "a buffer released with its copy"];

/// Where a place was made.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
enum Path {
    Making = 0,
    Creation = 1,
}

thread_local! {
    /// Inside `crate::descriptor::host::place_at_create`.
    static CREATING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While it lives, makings on this thread are made at a view's creation.
pub(crate) struct Creating(bool);

impl Drop for Creating {
    fn drop(&mut self) {
        CREATING.set(self.0);
    }
}

pub(crate) fn creating() -> Creating {
    Creating(CREATING.replace(true))
}

/// A case of a difference: the check (0 places, 1 fill), the view's kind, its
/// region, the path that made the place, the movers since (a bit each).
type Case = (u8, usize, usize, u8, u8);

struct Cases {
    /// Since the start, and since the world began.
    by: std::collections::BTreeMap<Case, (u64, u64)>,
}

static CASES: Mutex<Cases> = Mutex::new(Cases { by: std::collections::BTreeMap::new() });

fn region_of(view: &View) -> usize {
    crate::descriptor::host::view_address(view).filter(|&a| a != 0).map_or(REGIONS - 1, |a| crate::ownbuf::account::region(a as usize).min(REGIONS - 2))
}

fn mover_bits(then: [u16; 4]) -> u8 {
    let now = stamps_now();
    (0..4).fold(0u8, |bits, i| bits | (u8::from(now[i] != then[i]) << i))
}

fn note_case(check: u8, view: &View, path: Path, then: [u16; 4]) {
    let case = (check, kind_of(Some(view)), region_of(view), path as u8, mover_bits(then));
    #[cfg(all(windows, feature = "diagnostics"))]
    let world = crate::capture::world_began().is_some();
    // A build without diagnostics has no world clock here: the cases' "since the world" reads 0.
    #[cfg(not(all(windows, feature = "diagnostics")))]
    let world = false;
    let mut c = CASES.lock().unwrap_or_else(|e| e.into_inner());
    let e = c.by.entry(case).or_default();
    e.0 += 1;
    e.1 += u64::from(world);
}

/// For the fill's check (`crate::descriptor::host` `fill_checked`): a slot
/// written at the fill from the place of `words` differs from the old making;
/// counted by its case.
pub(crate) fn fill_differed(words: [u32; 3], view: &View) {
    let (Some(key), Some(store)) = (key_of(words), store()) else { return };
    let set = set_of(key, 0, store.sets.len());
    let found = {
        let held = store.lock(set);
        find(&held, key, 0, epoch()).and_then(|(way, _)| held[way].as_ref().map(|e| (e.path, e.stamps)))
    };
    let (path, stamps) = found.unwrap_or((Path::Making, stamps_now()));
    note_case(1, view, path, stamps);
}

fn cases_text() -> Option<String> {
    let c = CASES.lock().unwrap_or_else(|e| e.into_inner());
    if c.by.is_empty() {
        return None;
    }
    let mut all: Vec<(&Case, &(u64, u64))> = c.by.iter().collect();
    all.sort_by(|a, b| b.1.0.cmp(&a.1.0));
    Some(
        all.iter()
            .take(16)
            .map(|&(&(check, kind, region, path, movers), &(total, world))| {
                let region = if region == REGIONS - 1 { "no address".to_owned() } else { crate::ownbuf::account::region_name(region) };
                let movers: Vec<&str> = (0..4).filter(|i| movers >> i & 1 != 0).map(|i| MOVERS[i]).collect();
                format!(
                    "[{} check, {}, {region}, place made at {}, moved since: {}] {total} ({world} since the world)",
                    if check == 0 { "places'" } else { "fill's" },
                    KINDS[kind],
                    if path == Path::Creation as u8 { "creation" } else { "a making" },
                    if movers.is_empty() { "none of these".to_owned() } else { movers.join(", ") },
                )
            })
            .collect::<Vec<_>>()
            .join("; "),
    )
}

// ---------------------------------------------------------------------------
// Counts: per thread, each cell written by its thread only, summed at the
// line (exact for the line's interval, up to a count being added while the
// line reads it).

#[derive(Clone, Copy)]
#[repr(usize)]
enum Count {
    Asked,
    Served,
    Placed,
    MissNone,
    MissEpoch,
    MissCopyGone,
    MissOtherView,
    SetFull,
    NotPlacedGone,
    NotCpuOnly,
    SweptStale,
    SweptAged,
    CopiesGone,
    Checked,
    CheckBytes,
    CheckTwin,
    CheckKept,
    CheckNotMade,
    // Condition (A) of `plan.md` P.goal: descriptor work for draws' tables.
    TableMakings,
    TableCopies,
    // Places made where the title creates a view.
    CreateAsked,
    CreatePlaced,
    CreateThere,
    CreateNotMade,
    CreateCycles,
    TablesMade,
    TablesHashed,
    RecordsHashed,
}

const COUNTS: usize = Count::RecordsHashed as usize + 1;

struct Cells([AtomicU64; COUNTS]);

/// Every thread's cells (kept when a thread ends: its counts stay).
static THREADS: Mutex<Vec<&'static Cells>> = Mutex::new(Vec::new());
/// Counts of threads without cells (ending).
static SPILL: Cells = Cells([const { AtomicU64::new(0) }; COUNTS]);

thread_local! {
    static CALLS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static MINE: &'static Cells = {
        let cells: &'static Cells = Box::leak(Box::new(Cells([const { AtomicU64::new(0) }; COUNTS])));
        THREADS.lock().unwrap_or_else(|e| e.into_inner()).push(cells);
        cells
    };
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

fn count(what: Count, n: u64) {
    if n == 0 {
        return;
    }
    if MINE
        .try_with(|cells| {
            let cell = &cells.0[what as usize];
            cell.store(cell.load(Relaxed).wrapping_add(n), Relaxed);
        })
        .is_err()
    {
        SPILL.0[what as usize].fetch_add(n, Relaxed);
    }
}

fn totals() -> [u64; COUNTS] {
    let mut sum = [0u64; COUNTS];
    for cells in THREADS.lock().unwrap_or_else(|e| e.into_inner()).iter().chain([&&SPILL]) {
        for (s, c) in sum.iter_mut().zip(cells.0.iter()) {
            *s = s.wrapping_add(c.load(Relaxed));
        }
    }
    sum
}

/// The totals and the other counts at the last line.
static LAST: Mutex<([u64; COUNTS], [u64; 6])> = Mutex::new(([0; COUNTS], [0; 6]));

/// With the frame line: the places per frame over `frames`. Nothing while
/// none was asked for.
pub(crate) fn line(frames: f64) {
    let now = totals();
    let [covered, released] = crate::shadow::answer_movers();
    let others = [crate::cardonly::promotions(), crate::shadow::answers_moved(), LEVELS.load(Relaxed), crate::host::copies_gone(), covered, released];
    let (c, o) = {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let c: [f64; COUNTS] = std::array::from_fn(|i| now[i].wrapping_sub(last.0[i]) as f64 / frames);
        let o: [f64; 6] = std::array::from_fn(|i| others[i].wrapping_sub(last.1[i]) as f64 / frames);
        *last = (now, others);
        (c, o)
    };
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
    census_line(frames);
    if let Some(cases) = cases_text() {
        tracing::info!("view places: the checks' differences by case since the start (and since the world began): {cases}");
    }
    if at(Count::CreateAsked) > 0.0 {
        tracing::info!(
            "view places made where the title creates a view per frame (VICTORY_VIEW_PLACES_AT_CREATE now {}): {:.0} asked, {:.0} placed, \
             {:.0} there already, {:.0} not made (no host resource known yet); {:.3} ms of the title's threads",
            if at_create() { "on" } else { "off" },
            at(Count::CreateAsked),
            at(Count::CreatePlaced),
            at(Count::CreateThere),
            at(Count::CreateNotMade),
            at(Count::CreateCycles) / crate::tablesfill::per_ms(),
        );
    }
    if at(Count::Asked) + at(Count::NotCpuOnly) + at(Count::CopiesGone) == 0.0 {
        return;
    }
    tracing::info!(
        "view places per frame (VICTORY_VIEW_PLACES now {}): {:.0} makings asked, {:.0} served by a copy, {:.0} made and placed; missed: {:.0} no place, \
         {:.0} the epoch moved, {:.0} its copy went, {:.0} another view; not placed: {:.0} set full, {:.0} a copy went while it was made; {:.0} not asked \
         (no heap of ours the card does not see); swept {:.0} stale, {:.0} unused; copies gone (each stales its own places) {:.1}; the epoch's movers: \
         promotions {:.1}, other buffers over memory {:.1} (of them buffers over a window {:.1}, buffers released with their copy {:.1}), texture levels {:.1} (host copies let go, all kinds: {:.1}); check: {:.1} compared, \
         {:.1} bytes differed, {:.1} twins differed, {:.1} another resource, {:.1} not made the old way",
        if on() { "on" } else { "off" },
        at(Count::Asked),
        at(Count::Served),
        at(Count::Placed),
        at(Count::MissNone),
        at(Count::MissEpoch),
        at(Count::MissCopyGone),
        at(Count::MissOtherView),
        at(Count::SetFull),
        at(Count::NotPlacedGone),
        at(Count::NotCpuOnly),
        at(Count::SweptStale),
        at(Count::SweptAged),
        at(Count::CopiesGone),
        o[0],
        o[1],
        o[4],
        o[5],
        o[2],
        o[3],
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
    fn a_sweep_covers_a_256th_of_a_large_store_and_64_sets_of_a_small_one() {
        assert_eq!(sweep_sets(1 << 8), 64);
        assert_eq!(sweep_sets(1 << 14), 64);
        assert_eq!(sweep_sets(1 << 15), 128);
        assert_eq!(sweep_sets(1 << 19), 2048);
    }

    #[test]
    fn a_place_costs_at_most_192_bytes_beside_its_two_descriptors() {
        // (What VICTORY_VIEW_PLACES_CELLS costs in the process's own memory:
        // the sets are written whole when the store is made.)
        let per_place = size_of::<Mutex<Set>>() / WAYS;
        assert!(per_place <= 192, "{per_place}");
    }

    /// The census's kinds of what it cannot name (no view, not a placed kind).
    #[test]
    fn the_census_names_a_missing_view_and_other_kinds() {
        assert_eq!(KINDS[kind_of(None)], "gone (no view)");
        assert_eq!(KINDS[kind_of(Some(&View::Constant(0x1000, 256)))], "other");
        assert_eq!(KINDS[kind_of(Some(&View::Sampler([0; 13])))], "other");
        assert_eq!(REGIONS, crate::ownbuf::account::REGIONS + 1);
    }

    /// What a fill would find, without a copy: a valid place, none, a stale one.
    #[test]
    fn a_probe_says_what_a_fill_would_find() {
        let _one = one_at_a_time();
        let Some(host) = crate::host::host() else {
            return; // no host GPU
        };
        let Some((_heap, start, step)) = scratch(host, 2) else {
            return;
        };
        let slot = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + i * step };
        TEST_ON.set(true);
        let words = [VIEW_TAG, 0x7ffc_0001, 0x0aaa_0001];
        let (epoch_then, gone_then) = (epoch(), GONE.load(Relaxed));
        made(&View::Shader(0x5454_0000, None), words, slot(0), None, false, true, || {
            null_view(host, slot(0), 4);
            Some(None)
        });
        if epoch() == epoch_then && GONE.load(Relaxed) == gone_then {
            assert_eq!(probe(words), None);
            assert!(placed_now(words));
        }
        assert_eq!(probe([VIEW_TAG, 0x7ffc_0002, 0x0aaa_0001]), Some(false));
        assert_eq!(probe([0, 1, 2]), Some(false));
        changed();
        assert_eq!(probe(words), Some(true));
        assert!(!placed_now(words));
        TEST_ON.set(false);
    }

    #[test]
    fn keys_are_view_records_only() {
        assert_eq!(key_of([VIEW_TAG, 7, 3]), Some(3 << 32 | 7));
        assert_eq!(key_of([0, 7, 3]), None);
    }

    #[test]
    fn sets_lie_in_the_store_and_forms_part_one_key() {
        let sets = 1 << 10;
        let mut differ = 0;
        for key in (0..5000u64).map(|k| k.wrapping_mul(0x1234_5678_9abc_def1)) {
            let a = set_of(key, form(false, false), sets);
            let b = set_of(key, form(true, true), sets);
            assert!(a < sets && b < sets);
            differ += usize::from(a != b);
        }
        assert!(differ > 4900, "{differ}");
        // Neighbouring entries of the views table spread over the sets.
        let used: std::collections::HashSet<usize> = (0..1024u64).map(|i| set_of(1 << 32 | i, 0, sets)).collect();
        assert!(used.len() > 600, "{}", used.len());
        // And records that differ only in their second word (a generation, a
        // placed view's shape and high address bits).
        let used: std::collections::HashSet<usize> = (0..1024u64).map(|g| set_of(g << 32 | 7, 0, sets)).collect();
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

    fn entry(key: u64, copy: usize, epoch: u64, seen: u64) -> Entry {
        Entry { key, form: 0, epoch, copy, generation: generation_of(copy).load(Relaxed), seen, view: View::Shader(key as usize, None), kept: None, path: Path::Making, stamps: [0; 4] }
    }

    /// A copy going stales the places over it and no other; the epoch stales
    /// them all.
    #[test]
    fn a_copy_gone_stales_its_own_places_only() {
        // (Addresses no other test's resources take.)
        let (a, b) = (0x7a7a_0000_1000usize, 0x7a7a_0000_2000usize);
        // (Two that share a counter would both go stale: pick two that do not.)
        assert!(!std::ptr::eq(generation_of(a), generation_of(b)));
        let epoch = 5;
        let over_a = entry(1, a, epoch, 0);
        let over_b = entry(2, b, epoch, 0);
        let over_none = entry(3, 0, epoch, 0);
        assert!(valid(&over_a, epoch) && valid(&over_b, epoch) && valid(&over_none, epoch));
        copy_gone_at(a);
        assert!(!valid(&over_a, epoch), "a place that outlived its copy");
        assert!(valid(&over_b, epoch), "another copy's place");
        assert!(valid(&over_none, epoch));
        // A place made after the copy went (a new copy at that address) stands.
        let again = entry(4, a, epoch, 0);
        assert!(valid(&again, epoch));
        assert!(!valid(&over_b, epoch + 1) && !valid(&over_none, epoch + 1));
        // (The entries hold no resource: nothing to retire.)
    }

    /// With the per-copy rule deciding, the places' epoch does not follow
    /// levels shown (nor promotions or other buffers over memory: each names
    /// its copy then); without it, it does.
    #[test]
    fn the_places_epoch_leaves_the_named_movers_to_their_copies_under_the_per_copy_rule() {
        use crate::tablemoves::{Mode, test_mode};
        test_mode(Some(Mode::Decide));
        let (before, ours) = (epoch(), OURS.load(Relaxed));
        levels_moved();
        // (Only `changed`, of tests, moves it then.)
        assert!(epoch() == before || OURS.load(Relaxed) != ours, "levels shown do not move it");
        test_mode(Some(Mode::Off));
        let before = epoch();
        levels_moved();
        assert_ne!(epoch(), before, "without the rule they do");
        test_mode(None);
    }

    /// The token a table's slot keeps (`crate::tablemoves`): stale only when
    /// its own copy goes, never by another copy or the global epoch; a token
    /// of no copy never; an unknown token is not taken for valid.
    #[test]
    fn a_slots_copy_token_goes_stale_with_its_copy_only() {
        let (a, b) = (0x7a7b_0000_1000usize, 0x7a7b_0000_2000usize);
        assert!(!std::ptr::eq(generation_of(a), generation_of(b)));
        let on_a = token_of(a, generation_of(a).load(Relaxed));
        let on_b = token_of(b, generation_of(b).load(Relaxed));
        assert_eq!(token_valid(on_a), Some(true));
        assert_eq!(token_valid(on_b), Some(true));
        assert_eq!(token_valid(token_of(0, 7)), Some(true));
        assert_eq!(token_valid(0), None);
        changed();
        assert_eq!(token_valid(on_a), Some(true), "the global epoch does not stale a token");
        copy_gone_at(a);
        assert_eq!(token_valid(on_a), Some(false), "a slot whose copy went");
        assert_eq!(token_valid(on_b), Some(true), "another copy's slot");
        assert_eq!(token_valid(token_of(a, generation_of(a).load(Relaxed))), Some(true), "made after the copy went");
    }

    /// A live place is never put out for another view; a stale or unused one
    /// is, and a view's own stale place first.
    #[test]
    fn a_live_place_is_not_put_out() {
        let (epoch, frame) = (1, 100);
        let mut set: Set = [const { None }; WAYS];
        for (way, slot) in set.iter_mut().enumerate() {
            *slot = Some(entry(10 + way as u64, 0, epoch, frame));
        }
        assert_eq!(room(&set, 99, 0, epoch, frame), None, "every way live");
        assert!(find(&set, 99, 0, epoch).is_none());
        assert_eq!(find(&set, 12, 0, epoch), Some((2, true)));
        // Its own place, even when stale (the epoch moved), is the room.
        assert_eq!(room(&set, 12, 0, epoch + 1, frame), Some(2));
        assert_eq!(find(&set, 12, 0, epoch + 1), Some((2, false)));
        // One unused for longer than AGE frames makes room.
        set[1].as_mut().unwrap().seen = frame - AGE - 1;
        assert_eq!(room(&set, 99, 0, epoch, frame), Some(1));
        // An empty way before any other.
        set[3] = None;
        assert_eq!(room(&set, 99, 0, epoch, frame), Some(3));
    }

    /// The device tests here move the store's epoch (`changed`): one at a time.
    static DEVICE_TESTS: Mutex<()> = Mutex::new(());

    fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
        DEVICE_TESTS.lock().unwrap_or_else(|e| e.into_inner())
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

    /// A typed null buffer view: made by the driver from a description alone.
    fn null_view(host: &crate::host::Host, at: D3D12_CPU_DESCRIPTOR_HANDLE, elements: u32) {
        let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_UINT,
            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
            Shader4ComponentMapping: 5768,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D12_BUFFER_SRV { FirstElement: 0, NumElements: elements, ..Default::default() } },
        };
        // SAFETY: a slot of our heap; a null resource with a full description.
        unsafe { host.device.CreateShaderResourceView(None, Some(&desc), at) };
    }

    #[test]
    fn a_view_made_once_is_copied_until_the_epoch_or_the_view_changes() {
        let _one = one_at_a_time();
        let Some(host) = crate::host::host() else {
            return; // no host GPU
        };
        let Some((_heap, start, step)) = scratch(host, 4) else {
            return;
        };
        let slot = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + i * step };
        TEST_ON.set(true);
        // (A key no other test's views take: a views-table index far out.)
        let words = [VIEW_TAG, 0x7fff_0001, 0x0123_4567];
        let view = View::Shader(0x5151_0000, None);
        let makings = std::cell::Cell::new(0);
        let ask = |at: D3D12_CPU_DESCRIPTOR_HANDLE, view: &View| {
            made(view, words, at, None, false, true, || {
                makings.set(makings.get() + 1);
                null_view(host, at, 4);
                Some(None)
            })
        };
        // Made and placed, then served by a copy into another slot.
        let epoch_before = epoch();
        assert_eq!(ask(slot(0), &view).map(|k| k.is_none()), Some(true));
        // (Another test may move the epoch meanwhile: then a second making.)
        assert_eq!(ask(slot(1), &view).map(|k| k.is_none()), Some(true));
        if epoch() == epoch_before {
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
            null_view(host, slot(3), 8);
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

    /// A place over a resource is served until that resource's copy goes,
    /// and goes stale then without another copy's going.
    #[test]
    fn a_place_over_a_copy_stands_until_that_copy_goes() {
        let _one = one_at_a_time();
        let Some(host) = crate::host::host() else {
            return; // no host GPU
        };
        let Some((_heap, start, step)) = scratch(host, 4) else {
            return;
        };
        let slot = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + i * step };
        // Two small buffers the places' descriptors are said to name.
        let buffer = |bytes: u64| -> Option<ID3D12Resource> {
            let props = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: bytes,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let mut made: Option<ID3D12Resource> = None;
            // SAFETY: plain object creation.
            unsafe { host.device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made) }.ok()?;
            made
        };
        let (Some(first), Some(second)) = (buffer(4096), buffer(4096)) else {
            return;
        };
        TEST_ON.set(true);
        let (words_a, words_b) = ([VIEW_TAG, 0x7ffd_0001, 0x0abc_0001], [VIEW_TAG, 0x7ffd_0002, 0x0abc_0001]);
        let (view_a, view_b) = (View::Shader(0x5353_0000, None), View::Shader(0x5353_0040, None));
        let makings = std::cell::Cell::new(0);
        let ask = |words: [u32; 3], view: &View, resource: &ID3D12Resource, at: D3D12_CPU_DESCRIPTOR_HANDLE| {
            made(view, words, at, None, false, true, || {
                makings.set(makings.get() + 1);
                null_view(host, at, 4);
                Some(Some(resource.clone()))
            })
        };
        // (Another test may move the epoch or let a copy go meanwhile: what
        // follows is asserted only while neither moved.)
        let (epoch_then, gone_then) = (epoch(), GONE.load(Relaxed));
        let quiet = |gone: u64| epoch() == epoch_then && GONE.load(Relaxed) == gone;
        ask(words_a, &view_a, &first, slot(0));
        ask(words_b, &view_b, &second, slot(1));
        let made_then = makings.get();
        // Served: no making, the place's resource handed out.
        let kept = ask(words_a, &view_a, &first, slot(2));
        if quiet(gone_then) {
            assert_eq!(makings.get(), made_then);
            assert_eq!(kept.flatten().map(|k| k.as_raw()), Some(first.as_raw()));
            // The first copy goes: its place is stale, the other's stands.
            copy_gone(&first);
            let gone_now = GONE.load(Relaxed);
            ask(words_a, &view_a, &first, slot(2));
            assert_eq!(makings.get(), made_then + 1, "a place that outlived its copy was served");
            ask(words_b, &view_b, &second, slot(3));
            if quiet(gone_now) {
                assert_eq!(makings.get(), made_then + 1, "another copy's going staled a place");
                // At the fill: the place made again after the copy went is copied.
                assert!(matches!(fill_into(words_a, slot(3)), AtFill::Copied(..)));
            }
        }
        TEST_ON.set(false);
    }

    /// A table's fill (`crate::tablesfill`): a valid place is copied into the
    /// destination with its view and resource; a stale one, none, or a record
    /// not placed is not.
    #[test]
    fn a_fill_copies_a_place_of_the_epoch_now_and_nothing_else() {
        let _one = one_at_a_time();
        let Some(host) = crate::host::host() else {
            return; // no host GPU
        };
        let Some((_heap, start, step)) = scratch(host, 4) else {
            return;
        };
        let slot = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + i * step };
        TEST_ON.set(true);
        // (Keys no other test's views take.)
        let words = [VIEW_TAG, 0x7ffe_0001, 0x0765_4321];
        let view = View::Shader(0x5252_0000, None);
        // (Read before the making: another test may move either meanwhile.)
        let (epoch_then, gone_then) = (epoch(), GONE.load(Relaxed));
        made(&view, words, slot(0), None, false, true, || {
            null_view(host, slot(0), 12);
            Some(None)
        });
        match fill_into(words, slot(1)) {
            AtFill::Copied(v, kept, token) => {
                assert_eq!(token, NO_COPY, "a place of no resource stands for no copy");
                assert_eq!(v, view);
                assert!(kept.is_none());
                assert_eq!(bytes_at(slot(0)), bytes_at(slot(1)));
                if epoch() == epoch_then {
                    assert!(placed_bytes(words).is_some_and(|(b, k)| b == bytes_at(slot(0)) && k.is_none()));
                }
            }
            // (Another test moved the epoch between the making and the fill.)
            AtFill::Epoch => assert_ne!(epoch(), epoch_then),
            // (A copy went while it was made: not placed.)
            AtFill::Empty => assert_ne!(GONE.load(Relaxed), gone_then),
            AtFill::Unplaced => panic!("a place made just now"),
        }
        // Another record's key: no place.
        assert!(matches!(fill_into([VIEW_TAG, 0x7ffe_0002, 0x0765_4321], slot(2)), AtFill::Empty));
        // Not a view's record: not placed.
        assert!(matches!(fill_into([0, 1, 2], slot(2)), AtFill::Unplaced));
        // The epoch moved: not served.
        changed();
        assert!(matches!(fill_into(words, slot(2)), AtFill::Epoch));
        assert!(placed_bytes(words).is_none());
        TEST_ON.set(false);
    }
}
