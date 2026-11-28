//! Host descriptors made where the title fills a table, and bound as a run
//! (`VICTORY_BIND_HOLDERS=1`; off by default; precondition P3 of
//! `re_notes/direct.md`; design and results in `re_notes/bindholders.md`).
//!
//! What the title does (read in game_scarlett_master.exe 1.0.2.1, image
//! offsets; `re_notes/drawcensus.md` 2, `re_notes/tablefill.md` 1): every
//! table a draw or dispatch takes is filled by one of three calls of the
//! filler (`+0x4d9efd0` graphics, `+0x4eec8e0` compute), whose return
//! `victory_loader::table_fill` hooks (`crate::tablefill`). The filler copies,
//! for each entry of the table's layout, the 32-byte record its holder points
//! at: three runs of entries (counts at `layout+0xb`, `+0xd`, `+0xf`, entries
//! as dwords from `layout+0x18`: slot `e & 0x7ff`, byte offset `(e >> 11) &
//! 0x7fe0`), holders at `ctx+0x40`, `+0x39c0`, `+0x5540` (8 bytes a slot),
//! the record pointer at the holder's `+0x18`, `+0x18`, `+0x38`; a null holder
//! takes one of the title's fixed default records. The compute filler reads
//! the same arrays of the same context (read: `+0x4eec92a..+0x4eeca61`, its
//! `rcx` is the context plus 0x12300). A holder outside the context kept its
//! record for its whole life in two census runs; the context's own holders
//! (`[ctx, ctx + 0x50000)`) get a new record whenever the title makes their
//! constants or views anew, written in place at the holder's fixed record.
//!
//! Here, at the hook, each slot of the table is looked up by (its holder, the
//! 32 bytes the filler wrote) in a store of host descriptors made once in a
//! heap of ours the card does not see; one not there is made now from the
//! record. The table's run (the store's place for each slot, what each
//! shows) is kept by the table's address ([`run`]). A draw that binds the
//! table (`crate::draw::State::tables`) copies the run into dynamic slots of
//! its list's heap with one `CopyDescriptors` and points the table's offset
//! there, instead of making each slot from its record. What a draw still does
//! per slot is the readiness of what the view shows in its list (buffer
//! copies brought up to date, textures uploaded and put in the read state):
//! that is P1 and P2.
//!
//! A stored descriptor shows what a making now would show while (a) the
//! record names the same view (a released resource's views get another
//! generation: [`crate::descriptor::forgets`] says one was released, and the
//! entry is checked against the views then) and (b) the host copy behind it
//! is the one a making would find (the entry holds what it shows, so that copy
//! is not let go; any copy let go or placed texture shown at other levels
//! moves [`crate::host::copies_gone`], and the entry is made again in a new
//! place). The check (`VICTORY_BIND_HOLDERS_CHECK=1`, diagnostics) makes
//! every bound slot again the old way and compares the bytes.
//!
//! `VICTORY_BIND_LATE=1` takes that work off the title's threads: at the hook
//! a fill of the first fillers is only written down ([`Written`]: the table,
//! what the layout names at each slot, the 32 bytes of each record as the
//! filler copied them), and its run is made from that by the list thread
//! that first binds the table ([`built`]), or before that by threads of ours
//! that take the fills as they are written down (`VICTORY_BIND_AHEAD=1`).
//! Measured before it (`bh-s5t`, `bh-m1`): the fill at the hook is 8.7 to
//! 9.9 us a table on six title threads, 52 to 60 ms a frame added up, and a
//! present's chain passes through it.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};
use std::sync::{Arc, Mutex};
use windows::Win32::Graphics::Direct3D12::*;

use crate::descriptor::View;

/// Whether the switch is set at start (any value, or named in
/// `VICTORY_AB`): the fill hook is then installed and runs are made in both
/// phases of an A/B, so a phase that turns the use on finds them.
pub fn wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        crate::switch::on("VICTORY_BIND_HOLDERS")
            || std::env::var("VICTORY_AB").is_ok_and(|ab| ab.split([',', '+']).any(|s| s.trim() == "VICTORY_BIND_HOLDERS"))
    })
}

/// Whether draws bind runs (with `VICTORY_AB` on and off in a run).
pub(crate) fn used() -> bool {
    WORKING.load(Relaxed) && crate::opted!("VICTORY_BIND_HOLDERS")
}

/// Whether every bound run is checked against the old making
/// (`VICTORY_BIND_HOLDERS_CHECK=1`; diagnostics builds).
pub(crate) fn check() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| cfg!(feature = "diagnostics") && crate::switch::on("VICTORY_BIND_HOLDERS_CHECK"))
}

static WORKING: AtomicBool = AtomicBool::new(false);

/// Stage 2 (`re_notes/bindholders.md` 10), each with `VICTORY_AB` on and off
/// in a run, all under `VICTORY_BIND_HOLDERS`:
/// - `VICTORY_BIND_FROM_HOLDERS`: the fill takes each record from where its
///   holder has it (ordinary memory), never from the table;
pub(crate) fn from_holders() -> bool {
    crate::opted!("VICTORY_BIND_FROM_HOLDERS")
}

/// - `VICTORY_BIND_NO_COMPARE`: a bind takes the run kept for the table's
///   address without comparing records (the check still compares);
pub(crate) fn no_compare() -> bool {
    crate::opted!("VICTORY_BIND_NO_COMPARE")
}

/// - `VICTORY_BIND_OUTSIDE`: runs for the tables of the second filler
///   (`+0x4fd29e0`, the tables given from outside the fill);
pub(crate) fn outside_on() -> bool {
    crate::opted!("VICTORY_BIND_OUTSIDE")
}

/// - `VICTORY_BIND_AT_RECORD`: a slot's answer kept by the record's address
///   in a table of the filling thread's own (with
///   `VICTORY_BIND_FROM_HOLDERS`), valid while our device has not written
///   that record again ([`record_changed`]): a slot costs the holder's record
///   pointer, one cell of the thread's and the record's version, with no
///   lock and no read of the record;
pub(crate) fn at_record() -> bool {
    crate::opted!("VICTORY_BIND_AT_RECORD")
}

/// - `VICTORY_BIND_UNMARK`: a table kept as a run is taken out of renderer
///   port 2's marks, so the heaps' sync does not read it.
pub(crate) fn unmark_on() -> bool {
    crate::opted!("VICTORY_BIND_UNMARK")
}

/// - `VICTORY_BIND_GONE`: a run is not bound as it is once a host copy was
///   let go since its fill (`Run.gone`): a table of the second filler has its
///   run made up again from our device's writes, any other goes the old way.
///   A switch of its own because `crate::host::copies_gone` says only that
///   some copy went, not whose (a median of 7-8 times a frame in run `bh-s3`,
///   where a kept run named such a copy in three seconds of 240): what it
///   costs in tables sent the old way is to be measured before it is the rule.
pub(crate) fn gone_on() -> bool {
    crate::opted!("VICTORY_BIND_GONE")
}

/// `VICTORY_BIND_ANSWERS`: a stored descriptor and a run taken before a title
/// buffer came over memory another buffer object has a copy of, or went from
/// it (`crate::shadow::answers_moved`), are not used: a view of that memory is
/// made on another copy from then on, which neither the record's words nor
/// `crate::host::copies_gone` say (run `bh-s5`, `re_notes/bindholders.md`
/// 10.18). Off unless set: not run in the title yet. The comings and goings
/// are counted either way.
pub(crate) fn answers_on() -> bool {
    crate::opted!("VICTORY_BIND_ANSWERS")
}

/// `crate::shadow::answers_moved` where [`answers_on`], else 0.
fn answers_now() -> u64 {
    if answers_on() { crate::shadow::answers_moved() } else { 0 }
}

/// `VICTORY_BIND_LATE`: a fill of the first fillers is only written down on
/// the title's thread, and its run is made by the list thread that first
/// binds the table ([`Written`], [`built`]). With `VICTORY_AB` naming it the
/// two forms alternate while the title runs. The second filler's tables
/// (some 40 fills a frame, their runs taken from our device's notes) are
/// made at the hook either way.
pub(crate) fn late() -> bool {
    crate::opted!("VICTORY_BIND_LATE")
}

/// `VICTORY_BIND_AHEAD` (with `VICTORY_BIND_LATE`): threads of ours
/// (`VICTORY_BIND_AHEAD_THREADS`, 2 unless set, 1 to 4) take the fills as
/// they are written down and make their runs, so that a bind finds the run
/// made. A bind that comes first makes it itself, as without the switch.
pub(crate) fn ahead() -> bool {
    crate::opted!("VICTORY_BIND_AHEAD")
}

/// Told by `crate::tablefill::hooked`: whether all three filler calls tell
/// the layer (a table of a call not patched would have no run, which only
/// sends it the old way, but a run left at its address by an earlier fill
/// would be taken if its records matched: all or nothing).
pub(crate) fn hooked(all: bool) {
    WORKING.store(all && wanted(), Relaxed);
    if wanted() {
        if all {
            tracing::info!("bind holders: host descriptors made at the title's table fill, keyed by holder and record (VICTORY_BIND_HOLDERS)");
        } else {
            tracing::warn!("bind holders: not working, not every call of the title's table filler is patched");
        }
    }
}

// ---------------------------------------------------------------------------
// The title's side (read; provenance in the header and `re_notes/drawcensus.md`).

/// The three runs of a layout: holder array in the context, the holder's
/// field that points at its record.
const RUNS: [(u64, u64); 3] = [(0x40, 0x18), (0x39c0, 0x18), (0x5540, 0x38)];

/// The context's own holders lie in this span from the context (measured by
/// the census as the holders the filler points at inside the context: its
/// constant buffers at `+0x321a0`, its views at `+0x7440`).
const CONTEXT_SPAN: u64 = 0x5_0000;

/// The most slots of a table taken (the title's largest seen: 185).
const MOST: usize = 256;

fn plausible(address: u64, align: u64) -> bool {
    (0x1_0000..1 << 47).contains(&address) && address % align == 0
}

// ---------------------------------------------------------------------------
// The store.

/// What a stored descriptor shows, held while anything keeps it: the view
/// its record named, the record, what the descriptor names (held), its word
/// in the table of element strides.
pub(crate) struct Side {
    pub(crate) view: View,
    pub(crate) words: [u32; 3],
    kept: Option<windows::Win32::Graphics::Direct3D12::ID3D12Resource>,
    pub(crate) word: u32,
    pub(crate) texture: bool,
}

impl Drop for Side {
    fn drop(&mut self) {
        // (A list recorded and not yet sent may name it: the host's rule.)
        if let Some(kept) = self.kept.take() {
            crate::host::retire_resource(kept);
        }
    }
}

/// Who holds a slot's record: a holder outside the context, the context's
/// own, none (a default record), or nothing to show (a slot that is no
/// view, a constant buffer bound as a root view).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Holder {
    Outside,
    Own,
    Default,
    Nothing,
}

/// What a run's slot shows, copied out of the store's entry (no count taken
/// on the entry: a count a slot, taken on title threads and given back on
/// list threads, was a third of the fill's time, run `bh-ab3`). The store's
/// entry holds the resource; an entry let go goes through the host's
/// `retire_resource` (dropped only `bury_lag` submissions after every one
/// running or queued then), and a run is bound within `RUN_FRAMES` of its
/// fill: the resource outlives every list that copied the descriptor.
#[derive(Clone)]
pub(crate) struct SlotView {
    pub(crate) view: View,
    pub(crate) words: [u32; 3],
    pub(crate) word: u32,
    pub(crate) texture: bool,
    /// The check's samples: the resource the stored descriptor names (its
    /// address, 0 for none; never followed).
    #[cfg(feature = "diagnostics")]
    kept_at: usize,
}

impl SlotView {
    fn of(side: &Side) -> SlotView {
        SlotView {
            view: side.view.clone(),
            words: side.words,
            word: side.word,
            texture: side.texture,
            #[cfg(feature = "diagnostics")]
            kept_at: side.kept.as_ref().map_or(0, |kept| windows::core::Interface::as_raw(kept) as usize),
        }
    }
}

/// One slot of a run.
#[derive(Clone)]
pub(crate) struct RunSlot {
    place: u32,
    stamp: u32,
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    pub(crate) holder: Holder,
    /// The record words the filler wrote.
    pub(crate) words: [u32; 3],
    pub(crate) side: Option<SlotView>,
}

/// A table as the fill left it: per slot the store's place and what it shows.
pub(crate) struct Run {
    table: u64,
    frame: u64,
    /// `crate::cardonly::promotions` at the fill: a buffer copy gone to the
    /// card since, and a view of it shows another copy than the run's.
    cards: u64,
    /// `crate::host::copies_gone` at the fill: a host copy let go since (a
    /// texture's replaced by one with more levels, a buffer's). Looked at
    /// only with `VICTORY_BIND_GONE` (measured, run `bh-s4`: with it the
    /// lines with byte differences stayed).
    gone: u64,
    /// [`answers_now`] at the fill: a buffer object came over memory another
    /// has a copy of since, or went from it, and a view of that memory shows
    /// another copy than the run's.
    answers: u64,
    /// Whether a slot holds a constant buffer's record (it reads nothing
    /// through the run: such a table is bound so only where constant buffers
    /// are root views, `crate::rootcb`).
    pub(crate) constants: bool,
    pub(crate) slots: Vec<RunSlot>,
    /// A table of the second filler: the table as our device writes it, and
    /// its count of writes when the run's slots were taken from its notes
    /// (under its lock). The run is the table's while that count stands: no
    /// record of the table is read to know it.
    outside: Option<(Arc<OutsideTable>, u64)>,
}

impl Run {
    /// Whether our device has written the run's table since the run was
    /// taken from its notes (one load; a table of the first fillers: never).
    pub(crate) fn behind(&self) -> bool {
        self.outside.as_ref().is_some_and(|(table, seen)| table.writes.load(Acquire) != *seen)
    }

    /// Whether the table's first `n` records are still those of the run. A
    /// table of the second filler: by its count of writes, nothing read. Any
    /// other: the first and the last record. Every one in the check.
    pub(crate) fn current(&self, n: u32) -> (bool, u32) {
        if self.cards != crate::cardonly::promotions() {
            count(Count::Promoted, 1);
            return (false, 0);
        }
        if self.answers != answers_now() {
            count(Count::AnswersMoved, 1);
            return (false, 0);
        }
        // (Not in the tests: they share one process, and another's host
        // copies let go would send this one's run the old way.)
        #[cfg(not(test))]
        if gone_on() && self.gone != crate::host::copies_gone() {
            count(Count::CopiesMoved, 1);
            return (false, 0);
        }
        let n = (n as usize).min(self.slots.len());
        if n == 0 {
            return (false, 0);
        }
        if let Some((table, seen)) = &self.outside {
            if table.writes.load(Acquire) != *seen {
                count(Count::OutsideBehind, 1);
                return (false, 0);
            }
            #[cfg(feature = "diagnostics")]
            if check() {
                return self.outside_checked(table, *seen, n);
            }
            return (true, 0);
        }
        // (The run is the table's while the allocator does not hand its
        // address out again, which it does only after the lists recorded
        // from it have run, `re_notes/alloc.md`; a newer fill at the address
        // replaces it, an incomplete one drops it.)
        if no_compare() && !check() {
            return (true, 0);
        }
        let read = |k: usize| {
            crate::tablereads::read(crate::tablereads::Site::Bind, self.table + k as u64 * 32, 12);
            // SAFETY: a slot of the table the title filled (the run's), in its
            // frame memory, which the title takes again only after the lists
            // recorded from it have run.
            // (Through the side store where the table lies on the owned
            // buffer's mapping, `crate::ownbuf::records`.)
            crate::ownbuf::record_words(self.table + k as u64 * 32)
        };
        if check() {
            // (Two records neither of which is a view's make the same null
            // descriptor: no change of what the table shows. Counted apart.)
            let tag = crate::descriptor::VIEW_TAG;
            let mut differing = false;
            let changed = (0..n)
                .filter(|&k| {
                    let (there, kept) = (read(k), self.slots[k].words);
                    differing |= there != kept;
                    there != kept && (there[0] == tag || kept[0] == tag)
                })
                .count() as u32;
            #[cfg(feature = "diagnostics")]
            if differing {
                stale_causes(self, n);
            }
            return (changed == 0, changed);
        }
        let same = read(0) == self.slots[0].words && read(n - 1) == self.slots[n - 1].words;
        (same, u32::from(!same))
    }

    /// The check of a run of a table of the second filler, under the table's
    /// lock (no write of our device is under way, and the count is the
    /// run's): each of the table's first `n` records against our device's
    /// note of the slot, and the run's slot against the note. The table's
    /// record not being the note is a writer that does not go through our
    /// device, nothing else; the run's slot not being the note is a fault of
    /// the run's keeping.
    #[cfg(feature = "diagnostics")]
    fn outside_checked(&self, table: &Arc<OutsideTable>, seen: u64, n: usize) -> (bool, u32) {
        let tag = crate::descriptor::VIEW_TAG;
        let mut found: Vec<(Count, usize, [u32; 3], [u32; 3], [u32; 3], [usize; 3], Option<[u32; 3]>)> = Vec::new();
        let mut changed = 0u32;
        {
            let slots = lock_slots(table, false);
            if table.writes.load(Acquire) != seen {
                count(Count::OutsideBehind, 1);
                return (false, 0);
            }
            for k in 0..n {
                let at = self.table + k as u64 * 32;
                crate::tablereads::read(crate::tablereads::Site::Bind, at, 12);
                // (A slot of the table (the run's), which our device does
                // not write while the lock is held. On the owned buffer's
                // mapping: the side store's record, as every reader takes it.)
                let there = crate::ownbuf::record_words(at);
                let kept = self.slots[k].words;
                changed += u32::from(there != kept && (there[0] == tag || kept[0] == tag));
                match slots.get(k).and_then(|s| s.last.words().map(|note| (note, s.wrote, s.before))) {
                    Some((note, who, before)) => {
                        if there != note {
                            found.push((Count::StaleDirect, k, there, kept, note, who, before));
                        } else if kept != note {
                            found.push((Count::StaleRunNotNote, k, there, kept, note, who, before));
                        }
                    }
                    None if there != kept && (there[0] == tag || kept[0] == tag) => found.push((Count::StaleNeverDevice, k, there, kept, [0; 3], [0; 3], None)),
                    None => {}
                }
            }
            count(Count::OutsideLockedCompared, n as u64);
        }
        for (cause, k, there, kept, note, who, before) in found {
            let at = self.table + k as u64 * 32;
            cause_seen(cause, who, (at, there, kept, note));
            if cause != Count::StaleNeverDevice {
                static SAID: AtomicU32 = AtomicU32::new(0);
                said(&SAID, 64, || {
                    tracing::info!(
                        table = %format_args!("{:#x}", self.table),
                        k,
                        cause = ?cause,
                        table_holds = %format_args!("{there:08x?}"),
                        note = %format_args!("{note:08x?}"),
                        noted_before = %format_args!("{before:08x?}"),
                        run_has = %format_args!("{kept:08x?}"),
                        writes = seen,
                        noted_writer = %crate::callers::names(&who),
                        "bind holders: at a bind, under the table's lock and at the run's count of writes, a record is not our device's note (check sample)"
                    );
                });
            }
        }
        (changed == 0, changed)
    }
}

/// The store's places and what is known of each.
struct Store {
    heap: ID3D12DescriptorHeap,
    start: usize,
    step: usize,
    places: u32,
    /// Per place: even while its descriptor stands, odd while it is written.
    stamps: Box<[AtomicU32]>,
    next: AtomicU32,
    free: Mutex<Vec<u32>>,
    stripes: Box<[Mutex<Stripe>]>,
}

// SAFETY: the heap is a COM object the device made; its descriptors are
// written only under the place's generation (above), and the object itself is
// only read after it is made.
unsafe impl Send for Store {}
// SAFETY: as above.
unsafe impl Sync for Store {}

type Key = (u64, [u64; 4]);

struct Entry {
    place: u32,
    stamp: u32,
    side: Arc<Side>,
    seen: u64,
    forgets: u64,
    gone: u64,
}

#[derive(Default)]
struct Stripe {
    map: std::collections::HashMap<Key, Entry, std::hash::BuildHasherDefault<crate::host::AddressHash>>,
    /// The context's own holders' latest record (their earlier ones never
    /// come again: a constant made anew lies at a new address).
    own: std::collections::HashMap<u64, [u64; 4], std::hash::BuildHasherDefault<crate::host::AddressHash>>,
    swept: u64,
}

const STRIPES: usize = 256;
/// An entry not seen for this many frames gives its place back.
const AGE: u64 = 240;
/// A stripe looks for such entries at most this often.
const SWEEP_EVERY: u64 = 32;
/// Place 0: a null view.
const NULL_PLACE: u32 = 0;

fn places_wanted() -> u32 {
    std::env::var("VICTORY_BIND_HOLDERS_PLACES").ok().and_then(|v| v.parse().ok()).unwrap_or(1 << 18).clamp(1 << 10, 1 << 20)
}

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
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: places, ..Default::default() })
                    .ok()?;
                let start = heap.GetCPUDescriptorHandleForHeapStart().ptr;
                let step = host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
                (heap, start, step)
            };
            crate::descriptor::host::null_beside(D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start });
            tracing::info!(places, bytes = places as usize * step, "bind holders: store of host descriptors made");
            Some(Store {
                heap,
                start,
                step,
                places,
                stamps: (0..places).map(|_| AtomicU32::new(0)).collect(),
                next: AtomicU32::new(1),
                free: Mutex::new(Vec::new()),
                stripes: (0..STRIPES).map(|_| Mutex::new(Stripe::default())).collect(),
            })
        })
        .as_ref()
}

impl Store {
    fn at(&self, place: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        debug_assert!(place < self.places && !windows::core::Interface::as_raw(&self.heap).is_null());
        D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.start + place as usize * self.step }
    }

    fn take_place(&self) -> Option<u32> {
        if let Some(place) = self.free.lock().unwrap_or_else(|e| e.into_inner()).pop() {
            return Some(place);
        }
        let place = self.next.fetch_add(1, Relaxed);
        (place < self.places).then_some(place)
    }

    fn give_place(&self, place: u32) {
        if place != NULL_PLACE {
            self.free.lock().unwrap_or_else(|e| e.into_inner()).push(place);
        }
    }

    /// Makes `view`'s descriptor in a place of its own: (place, its
    /// generation, what it shows). `None`: the store is full.
    fn make(&self, view: View, words: [u32; 3]) -> Option<(u32, u32, Arc<Side>)> {
        let place = self.take_place()?;
        let stamp = &self.stamps[place as usize];
        let odd = stamp.load(Relaxed).wrapping_add(1) | 1;
        stamp.store(odd, Release);
        std::sync::atomic::fence(Release);
        let began = cycles();
        let (kept, word) = crate::descriptor::host::make_beside(&view, self.at(place));
        count(Count::MakeCycles, cycles().wrapping_sub(began));
        let even = odd.wrapping_add(1);
        stamp.store(even, Release);
        MADE.fetch_add(1, Relaxed);
        let texture = crate::descriptor::host::is_texture_view(&view);
        Some((place, even, Arc::new(Side { view, words, kept, word, texture })))
    }

    fn stripe(&self, holder: u64) -> &Mutex<Stripe> {
        let h = holder.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        &self.stripes[(h >> 56) as usize % STRIPES]
    }

    /// Entries of `stripe` not seen for [`AGE`] frames give their places back.
    fn sweep(&self, stripe: &mut Stripe, now: u64) {
        if stripe.swept + SWEEP_EVERY > now {
            return;
        }
        stripe.swept = now;
        let mut gone = 0u64;
        stripe.map.retain(|_, e| {
            let keep = e.seen + AGE >= now;
            if !keep {
                self.give_place(e.place);
                gone += 1;
            }
            keep
        });
        if gone > 0 {
            count(Count::Evicted, gone);
        }
    }
}

thread_local! {
    /// This thread's last answers: (key, place, generation, what it shows,
    /// the frame, and the two counts it was valid at).
    static FRONT: std::cell::RefCell<Vec<Option<(Key, u32, u32, Arc<Side>, u64, u64, u64)>>> = const { std::cell::RefCell::new(Vec::new()) };
}

const FRONT_SLOTS: usize = 4096;

/// A thread's answer stands this many frames (its place's stamp and the
/// epochs still checked at every use), then is asked of the stripe again, so
/// that the entry is seen well within [`AGE`]. Within one frame only, every
/// thread asked every stripe again each frame: about 12,000 lookups under a
/// lock a frame (`bh-s2t`).
const FRONT_FRAMES: u64 = 64;

fn front_slot(key: &Key) -> usize {
    let mut h = key.0.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for w in key.1 {
        h = (h ^ w).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    }
    (h >> 40) as usize % FRONT_SLOTS
}

/// A number that moves whenever a host copy is let go, a placed texture shows
/// other levels (`crate::host::copies_gone`), or buffer copies go to the
/// card's memory (`crate::cardonly::promotions`: a view of such a buffer is
/// made on another copy, which `copies_gone` does not say: measured by the
/// check, run `bh-check2`). An entry made before it moved is made again.
fn copies_epoch() -> u64 {
    crate::host::copies_gone().wrapping_add(crate::cardonly::promotions()).wrapping_add(answers_now())
}

/// What the store gives for a slot whose holder is `holder` (0: none) and
/// whose 32 record bytes are `record`.
///
/// The view is the one the record's words name (`crate::descriptor::view_of`,
/// or `given` for a view our device made where the caller has it): the record
/// is not read a second time, so the words and the view are of one reading
/// (they were read apart before, the view out of the table or the holder's
/// record again, which a write of our device between the two could part).
fn slot_of(store: &Store, holder: u64, own: bool, record: [u64; 4], given: Option<&View>, now: u64) -> Result<(u32, u32, SlotView), Count> {
    slot_with(store, holder, own, record, given, now, |side| SlotView::of(side))
}

/// [`slot_of`], with what the caller keeps of the entry's side (`of`: a copy
/// of what it shows for a run's slot, the side itself for a thread's cell).
fn slot_with<R>(store: &Store, holder: u64, own: bool, record: [u64; 4], given: Option<&View>, now: u64, of: impl Fn(&Arc<Side>) -> R) -> Result<(u32, u32, R), Count> {
    let key: Key = (holder, record);
    let (forgets, gone) = (crate::descriptor::forgets(), copies_epoch());
    let slot = front_slot(&key);
    // This thread's answer, if it still stands.
    let front = FRONT.with(|f| {
        let f = f.borrow();
        match f.get(slot) {
            Some(Some((k, place, stamp, side, frame, fg, gn))) if *k == key && *frame + FRONT_FRAMES > now && *fg == forgets && *gn == gone && store.stamps[*place as usize].load(Acquire) == *stamp => {
                Some((*place, *stamp, of(side)))
            }
            _ => None,
        }
    });
    if let Some(found) = front {
        count(Count::FrontHits, 1);
        return Ok(found);
    }
    let words = [record[0] as u32, (record[0] >> 32) as u32, record[1] as u32];
    let named = || given.cloned().or_else(|| crate::descriptor::view_of(words));
    let mut stripe = store.stripe(holder).lock().unwrap_or_else(|e| e.into_inner());
    store.sweep(&mut stripe, now);
    let mut why = if holder == 0 {
        Count::DefaultMade
    } else if own {
        Count::OwnMade
    } else {
        Count::OutsideMade
    };
    if let Some(e) = stripe.map.get_mut(&key) {
        let mut valid = e.gone == gone && store.stamps[e.place as usize].load(Acquire) == e.stamp;
        if valid && e.forgets != forgets {
            // A resource was released: is this record's view still its own?
            if named().as_ref() == Some(&e.side.view) {
                e.forgets = forgets;
            } else {
                valid = false;
                why = Count::RemadeForgotten;
            }
        } else if !valid {
            why = Count::RemadeCopiesGone;
        }
        if valid {
            e.seen = now;
            let (place, stamp, side) = (e.place, e.stamp, e.side.clone());
            drop(stripe);
            let found = (place, stamp, of(&side));
            FRONT.with(|f| {
                let mut f = f.borrow_mut();
                if f.is_empty() {
                    f.resize(FRONT_SLOTS, None);
                }
                f[slot] = Some((key, place, stamp, side, now, forgets, gone));
            });
            return Ok(found);
        }
        // (Made again in a new place: runs made before may still copy the old
        // one until it is aged out.)
        if let Some(old) = stripe.map.remove(&key) {
            store.give_place_later(old.place);
        }
    }
    // Not there (or no more): made now from the record.
    let Some(view) = named() else {
        return Err(Count::DeadView);
    };
    if matches!(view, View::Constant(..)) {
        return Err(Count::ConstantSlot);
    }
    if own && let Some(last) = stripe.own.insert(holder, record)
        && last != record
        && let Some(old) = stripe.map.remove(&(holder, last))
    {
        store.give_place_later(old.place);
    }
    let Some((place, stamp, side)) = store.make(view, words) else {
        return Err(Count::Full);
    };
    let found = of(&side);
    let old = stripe.map.insert(key, Entry { place, stamp, side, seen: now, forgets, gone });
    drop(stripe);
    drop(old);
    count(why, 1);
    Ok((place, stamp, found))
}

/// What a slot shows, by its record.
enum Shown {
    /// No view's record: nothing.
    Null,
    /// A constant buffer's record (a root view: nothing through the table).
    Constant,
    /// A view whose resource is gone: nothing.
    Dead,
    /// The store's place, its stamp, what it shows.
    View(u32, u32, SlotView),
}

/// What the record `record` of `holder` shows (found in the store or made).
fn shown_of(store: &Store, holder: u64, own: bool, record: [u64; 4], given: Option<&View>, now: u64) -> Result<Shown, Count> {
    let words = [record[0] as u32, (record[0] >> 32) as u32, record[1] as u32];
    if words[0] != crate::descriptor::VIEW_TAG {
        return Ok(Shown::Null);
    }
    if crate::descriptor::constant_record(words).is_some() {
        return Ok(Shown::Constant);
    }
    match slot_of(store, holder, own, record, given, now) {
        Ok((place, stamp, side)) => Ok(Shown::View(place, stamp, side)),
        Err(Count::ConstantSlot) => Ok(Shown::Constant),
        Err(Count::DeadView) => Ok(Shown::Dead),
        Err(why) => Err(why),
    }
}

// ---------------------------------------------------------------------------
// A slot's answer by its record's address (`VICTORY_BIND_AT_RECORD`).
//
// A holder's record lies at a fixed address, and every record the fillers
// copy is written by our device (`crate::descriptor` `record` for the views
// it makes, `copy_simple` for its copies; measured: every changed record of
// the context's own holders had a device write, runs `bh-check`, `bh-check4`,
// and a holder outside the context keeps its record for life). So our device
// counts its writes by the record's address ([`record_changed`]: one counter
// of 2^18, nothing made there), and the filling thread keeps, in a table of
// its own, the answer it last got for a record's address with the count it
// was got under. A slot of a fill then costs: the holder's record pointer,
// one cell of the thread's, one counter; no lock, and the record itself is
// not read (it may lie in the title's view heap, which is card memory in
// the end). An answer whose count moved is asked of the store again (made
// only if the fill needs it: the store by address before this one made a
// descriptor at every device write, 7,100 a frame against the 3,900 the
// fills took, run `bh-s2`).

const VERSIONS: usize = 1 << 18;

/// Device writes by the record's address (many addresses share a counter: a
/// write at another address only asks the store again).
static RECORD_VERSIONS: [AtomicU32; VERSIONS] = [const { AtomicU32::new(0) }; VERSIONS];

fn version_of(address: u64) -> &'static AtomicU32 {
    &RECORD_VERSIONS[((address >> 2).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - VERSIONS.trailing_zeros())) as usize]
}

/// Our device wrote a record at `handle` (made a view there, or copied one
/// to it): answers kept for that address stand no longer. Called after the
/// write, so an answer got under the count read before it never outlives it.
pub(crate) fn record_changed(handle: u64) {
    if cfg!(test) || WORKING.load(Relaxed) {
        version_of(handle).fetch_add(1, Release);
    }
}

/// Our device made a view at `handle` (record words `words`) on this thread:
/// [`record_changed`], and the words kept for this thread's fills. The
/// context's own holders are made anew by the filler's own thread right
/// before the fill copies their records (read: `+0x4d9f200` and `+0x4d9f510`
/// are called from the fillers), so a fill that finds the record written
/// here, and by nobody since, takes its words from here and does not read
/// the record (which may lie in the title's view heap).
pub(crate) fn record_made(handle: u64, words: [u32; 3]) {
    if !(cfg!(test) || WORKING.load(Relaxed)) {
        return;
    }
    let version = version_of(handle).fetch_add(1, Release).wrapping_add(1);
    WROTE.with(|wrote| {
        let mut wrote = wrote.borrow_mut();
        if wrote.is_empty() {
            wrote.resize(WROTE_SLOTS, (0, 0, [0; 3]));
        }
        wrote[wrote_index(handle)] = (handle, version, words);
    });
}

const WROTE_SLOTS: usize = 1 << 10;

thread_local! {
    /// Records this thread's device calls made: address, the address's
    /// version after it, the words.
    static WROTE: std::cell::RefCell<Vec<(u64, u32, [u32; 3])>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn wrote_index(address: u64) -> usize {
    ((address >> 3).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - WROTE_SLOTS.trailing_zeros())) as usize
}

/// What a thread's cell keeps of a record's answer.
enum CellShown {
    Null,
    Constant,
    Dead,
    /// (`resources`: the title's resource objects the view is of; a release
    /// of another leaves the answer standing.)
    View { place: u32, stamp: u32, side: Arc<Side>, forgets: u64, gone: u64, resources: [usize; 2] },
}

struct Cell {
    address: u64,
    version: u32,
    frame: u64,
    words: [u32; 3],
    shown: CellShown,
}

const CELL_SLOTS: usize = 1 << 13;

thread_local! {
    /// This thread's answers by the record's address.
    static CELLS: std::cell::RefCell<Vec<Option<Cell>>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn cell_index(address: u64) -> usize {
    ((address >> 3).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) >> (64 - CELL_SLOTS.trailing_zeros())) as usize
}

/// What the record at `address` (of `holder`) shows, and its words: the
/// thread's answer for that address if our device has not written the record
/// since, else read and asked of the store.
fn cell_slot(store: &Store, holder: u64, own: bool, address: u64, now: u64) -> Result<([u32; 3], Shown), Count> {
    // (Read before the record: a write of our device after this is seen at
    // the answer's next use.)
    let version = version_of(address).load(Acquire);
    let index = cell_index(address);
    let (forgets, gone) = (crate::descriptor::forgets(), copies_epoch());
    let hit = CELLS.with(|cells| {
        let mut cells = cells.borrow_mut();
        let cell = cells.get_mut(index)?.as_mut()?;
        if cell.address != address || cell.version != version || cell.frame + FRONT_FRAMES <= now {
            return None;
        }
        let shown = match &mut cell.shown {
            CellShown::Null => Shown::Null,
            CellShown::Constant => Shown::Constant,
            CellShown::Dead => Shown::Dead,
            CellShown::View { place, stamp, side, forgets: f, gone: g, resources } => {
                if *g != gone || store.stamps[*place as usize].load(Acquire) != *stamp {
                    return None;
                }
                if *f != forgets {
                    // Resources were released since: one of this view's own?
                    // (A view of placed memory has none.)
                    if *resources != [0, 0] && crate::descriptor::forgotten_since(*f, *resources) != Some(false) {
                        return None;
                    }
                    *f = forgets;
                }
                Shown::View(*place, *stamp, SlotView::of(side))
            }
        };
        Some((cell.words, shown))
    });
    if let Some(hit) = hit {
        // The check: the record's words are still the answer's (a record
        // written by anything but our device would show here).
        #[cfg(feature = "diagnostics")]
        let stands = !check() || {
            crate::tablereads::read(crate::tablereads::Site::FillCheck, address, 12);
            // (The holder's record the filler has just copied.)
            let there = crate::ownbuf::record_words(address);
            there == hit.0
        };
        #[cfg(not(feature = "diagnostics"))]
        let stands = true;
        if stands {
            count(Count::RecordHits, 1);
            return Ok(hit);
        }
        count(Count::RecordCellStale, 1);
    }
    // The record: as this thread's device call wrote it, if nothing was
    // written there since (the version is the one that call left); else read.
    let here = WROTE.with(|wrote| match wrote.borrow().get(wrote_index(address)) {
        Some(&(at, left, words)) if at == address && left == version => Some(words),
        _ => None,
    });
    let record = match here {
        Some(words) => {
            count(Count::RecordHere, 1);
            made_record(words)
        }
        None => {
            crate::tablereads::read(crate::tablereads::Site::Fill, address, 32);
            record_read(address)
        }
    };
    let words = [record[0] as u32, (record[0] >> 32) as u32, record[1] as u32];
    let (shown, kept) = if words[0] != crate::descriptor::VIEW_TAG {
        (Shown::Null, CellShown::Null)
    } else if crate::descriptor::constant_record(words).is_some() {
        (Shown::Constant, CellShown::Constant)
    } else {
        match slot_with(store, holder, own, record, None, now, Arc::clone) {
            Ok((place, stamp, side)) => {
                let resources = crate::descriptor::resources_of(&side.view);
                (Shown::View(place, stamp, SlotView::of(&side)), CellShown::View { place, stamp, side, forgets, gone, resources })
            }
            Err(Count::ConstantSlot) => (Shown::Constant, CellShown::Constant),
            Err(Count::DeadView) => (Shown::Dead, CellShown::Dead),
            Err(why) => return Err(why),
        }
    };
    count(Count::RecordMade, 1);
    CELLS.with(|cells| {
        let mut cells = cells.borrow_mut();
        if cells.is_empty() {
            cells.resize_with(CELL_SLOTS, || None);
        }
        cells[index] = Some(Cell { address, version, frame: now, words, shown: kept });
    });
    Ok((words, shown))
}

impl Store {
    /// A place an entry no longer uses: runs made before may still copy it
    /// (they check its stamp), so it is given back only when every run that
    /// can name it is too old to be bound: [`RUN_FRAMES`] and two frames on.
    fn give_place_later(&self, place: u32) {
        static LATER: Mutex<std::collections::VecDeque<(u64, u32)>> = Mutex::new(std::collections::VecDeque::new());
        let now = crate::frame::current();
        let mut later = LATER.lock().unwrap_or_else(|e| e.into_inner());
        later.push_back((now, place));
        while let Some(&(at, p)) = later.front() {
            if at + RUN_FRAMES + 2 > now {
                break;
            }
            later.pop_front();
            self.give_place(p);
        }
    }
}

// ---------------------------------------------------------------------------
// The runs, by table.

const RUN_STRIPES: usize = 64;
/// A run is kept this many frames (a table is bound within a frame or two of
/// its fill).
const RUN_FRAMES: u64 = 8;

/// What a layout names at a slot of a table: its holder (0: none), whether
/// that is the context's own, and where the holder has the record the filler
/// copied (0: none, or the records are not taken from the holders).
#[derive(Clone, Copy, Default)]
struct Named {
    named: bool,
    holder: u64,
    own: bool,
    record: u64,
    /// The check's samples: the run and the entry that named the slot.
    #[cfg(feature = "diagnostics")]
    entry: (u8, u32),
}

/// A fill of the first fillers as the title's thread wrote it down
/// (`VICTORY_BIND_LATE`): everything that can change between the fill and the
/// translation of the list that binds the table.
///
/// - `named`: the holders the context had in its slots (the title binds
///   others for its next draw) and where each has its record.
/// - `records`: the 32 bytes of each record as they stood when the filler
///   returned. A record of the context's own holders is written in place at
///   the next make, and our device may write any holder's record again, so
///   they cannot be read where the holders have them later.
/// - What is not written down, because it is looked at when the run is made
///   and again at each bind as before: which view a record's words name
///   (`crate::descriptor::forgets`), which host copy a view shows
///   (`copies_epoch`), and the store's places and stamps.
struct Written {
    table: u64,
    /// The frame of the fill.
    frame: u64,
    kind: u32,
    /// Whether the records were taken from the holders (the switch at the fill).
    from_holders: bool,
    /// Whether the fill took the table's slots out of port 2's marks.
    unmarked: bool,
    named: Box<[Named]>,
    records: Box<[[u64; 4]]>,
    /// The run, once a thread has made it ([`built`]). `None` inside: a slot
    /// of it could not be made (the table goes the old way).
    run: std::sync::OnceLock<Option<Arc<Run>>>,
}

/// What is kept at a table's address: its run, or its fill written down,
/// whose run the first bind makes.
#[derive(Clone)]
enum Kept {
    Run(Arc<Run>),
    Written(Arc<Written>),
}

impl Kept {
    /// The frame of the fill.
    fn frame(&self) -> u64 {
        match self {
            Kept::Run(run) => run.frame,
            Kept::Written(written) => written.frame,
        }
    }

    /// The table's slots.
    #[cfg(feature = "diagnostics")]
    fn slots(&self) -> usize {
        match self {
            Kept::Run(run) => run.slots.len(),
            Kept::Written(written) => written.named.len(),
        }
    }
}

#[derive(Default)]
struct Runs {
    map: std::collections::HashMap<u64, Kept, std::hash::BuildHasherDefault<crate::host::AddressHash>>,
    order: std::collections::VecDeque<(u64, u64)>,
}

/// `table` was filled in `frame`: its place in the order of fills, and what
/// fills left [`RUN_FRAMES`] and more before (and nothing newer has replaced)
/// goes into `gone`, for the caller to drop after the lock.
fn aged(runs: &mut Runs, table: u64, frame: u64, gone: &mut Vec<Kept>) {
    runs.order.push_back((table, frame));
    while let Some(&(t, f)) = runs.order.front() {
        if f + RUN_FRAMES > frame {
            break;
        }
        runs.order.pop_front();
        if runs.map.get(&t).is_some_and(|r| r.frame() == f) {
            gone.extend(runs.map.remove(&t));
        }
    }
}

static RUN_MAP: std::sync::LazyLock<Box<[Mutex<Runs>]>> = std::sync::LazyLock::new(|| (0..RUN_STRIPES).map(|_| Mutex::new(Runs::default())).collect());

fn runs_of(table: u64) -> &'static Mutex<Runs> {
    &RUN_MAP[((table >> 5).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58) as usize % RUN_STRIPES]
}

/// Runs replaced within the frame of their fill, or dropped: a slot written
/// after the fill, a table filled twice in a frame (what a list keeps of a
/// run it looked up stands while this has not moved, [`runs_replaced`]).
static RUNS_REPLACED: AtomicU64 = AtomicU64::new(0);

/// See [`RUNS_REPLACED`].
pub(crate) fn runs_replaced() -> u64 {
    RUNS_REPLACED.load(Acquire)
}

fn keep_run(run: Run) -> Arc<Run> {
    let (table, frame) = (run.table, run.frame);
    let run = Arc::new(run);
    let kept = run.clone();
    // (Runs let go are dropped after the lock: dropping one gives back what
    // its slots copied.)
    let mut gone: Vec<Kept> = Vec::new();
    {
        let mut runs = runs_of(table).lock().unwrap_or_else(|e| e.into_inner());
        // A run of a table of the second filler is kept only over one taken
        // at a lower count of the table's writes: several threads make runs
        // of one table (a fill's hook each, a bind that found its run
        // behind), and the one kept last is not always the one taken last.
        if let (Some((_, new)), Some(Kept::Run(before))) = (&run.outside, runs.map.get(&table))
            && let Some((_, old)) = &before.outside
            && (old > new || (old == new && before.frame > frame))
        {
            count(Count::OutsideOlderRun, 1);
            return before.clone();
        }
        if let Some(before) = runs.map.insert(table, Kept::Run(run)) {
            if before.frame() == frame {
                RUNS_REPLACED.fetch_add(1, Release);
            }
            gone.push(before);
        }
        aged(&mut runs, table, frame, &mut gone);
    }
    drop(gone);
    kept
}

/// Keeps a fill written down at its table, over whatever an earlier fill
/// left there (on the title's thread: one lock of the table's stripe).
fn keep_written(written: Arc<Written>) {
    let (table, frame) = (written.table, written.frame);
    let mut gone: Vec<Kept> = Vec::new();
    {
        let mut runs = runs_of(table).lock().unwrap_or_else(|e| e.into_inner());
        if let Some(before) = runs.map.insert(table, Kept::Written(written)) {
            if before.frame() == frame {
                RUNS_REPLACED.fetch_add(1, Release);
            }
            gone.push(before);
        }
        aged(&mut runs, table, frame, &mut gone);
    }
    drop(gone);
}

/// Puts the run made of `written` in the fill's place at its table (the
/// run's frame is the fill's), unless the title has filled the table again
/// since: the newer fill stays there, and the run serves the binds that
/// asked for it.
fn keep_built(run: &Arc<Run>, written: &Arc<Written>) {
    let mut runs = runs_of(written.table).lock().unwrap_or_else(|e| e.into_inner());
    let ours = matches!(runs.map.get(&written.table), Some(Kept::Written(w)) if Arc::ptr_eq(w, written));
    // (What goes is the map's count of `written`, which the caller holds too.)
    let before = if ours { runs.map.insert(written.table, Kept::Run(run.clone())) } else { None };
    drop(runs);
    drop(before);
    if !ours {
        count(Count::LateNewer, 1);
    }
}

/// The run of a fill written down: made by the thread that asks first (a
/// bind, or a thread of [`ahead`]'s). Nobody waits for another's making: two
/// that ask at once both make it, and the one that finishes first is the
/// fill's run for everyone (the other's is dropped).
fn built(written: &Arc<Written>) -> Option<Arc<Run>> {
    if let Some(run) = written.run.get() {
        return run.clone();
    }
    let store = store()?;
    let _span = crate::timeline::span("bind holders: a run made of a fill written down");
    let began = cycles();
    let made = run_of(store, written.table, written.kind, written.from_holders, &written.named, Some(written), false, written.frame, began).map(Arc::new);
    let ours = written.run.set(made.clone()).is_ok();
    if ours {
        match &made {
            Some(run) => {
                keep_built(run, written);
                count(Count::Runs, 1);
            }
            // The fill took the table's slots out of port 2's marks when it
            // was written down: marked again, since the table goes the old
            // way (the fill stays written down with no run, so later binds
            // of it go the old way too).
            None => {
                if written.unmarked {
                    for k in 0..written.named.len() as u64 {
                        crate::port_descriptors::mark(written.table + k * 32);
                    }
                    count(Count::LateRemarked, written.named.len() as u64);
                }
                count(Count::Incomplete, 1);
            }
        }
    } else {
        count(Count::LateRaced, 1);
    }
    count(Count::LateBuilt, 1);
    count(Count::LateBuildCycles, cycles().wrapping_sub(began));
    if ours { made } else { written.run.get().cloned().flatten() }
}

// ---------------------------------------------------------------------------
// Runs made ahead of the binds (`VICTORY_BIND_AHEAD`).

/// Queues of fills written down, one a writing thread as far as they go (a
/// title thread takes the lock of its own queue and of no other's).
const AHEAD_QUEUES: usize = 8;
/// A queue longer than this takes no more (the binds make those runs).
const AHEAD_MOST: usize = 1 << 14;

static AHEAD: [Mutex<std::collections::VecDeque<Arc<Written>>>; AHEAD_QUEUES] = [const { Mutex::new(std::collections::VecDeque::new()) }; AHEAD_QUEUES];
static AHEAD_NEXT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// This thread's queue of [`AHEAD`].
    static AHEAD_QUEUE: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
}

fn ahead_threads() -> usize {
    std::env::var("VICTORY_BIND_AHEAD_THREADS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(2).clamp(1, 4)
}

/// A fill was written down: handed to the threads that make runs ahead of
/// the binds (started at the first one). Nothing is woken here: they look at
/// the queues by themselves, so the title's thread makes no system call.
fn hand_ahead(written: Arc<Written>) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let threads = ahead_threads();
        for n in 0..threads {
            if let Err(error) = std::thread::Builder::new().name(format!("victory-bind-ahead-{n}")).spawn(ahead_thread) {
                tracing::warn!(%error, "bind holders: a thread that makes runs ahead of the binds did not start");
            }
        }
        tracing::info!(threads, "bind holders: threads of ours make the runs of fills written down ahead of the binds (VICTORY_BIND_AHEAD)");
    });
    let queue = AHEAD_QUEUE.with(|q| {
        if q.get() == usize::MAX {
            q.set(AHEAD_NEXT.fetch_add(1, Relaxed) % AHEAD_QUEUES);
        }
        q.get()
    });
    let mut queue = AHEAD[queue].lock().unwrap_or_else(|e| e.into_inner());
    if queue.len() < AHEAD_MOST {
        queue.push_back(written);
    } else {
        drop(queue);
        count(Count::LateAheadFull, 1);
    }
}

/// One of the fills handed over, the oldest of a queue (`from`: where to
/// begin looking, so that the threads do not all stand at one queue).
fn ahead_take(from: usize) -> Option<Arc<Written>> {
    (0..AHEAD_QUEUES).find_map(|k| AHEAD[(from + k) % AHEAD_QUEUES].lock().unwrap_or_else(|e| e.into_inner()).pop_front())
}

/// A thread of ours that makes the runs of fills written down. It sleeps
/// when the queues are empty (a quarter of a millisecond, longer after many
/// empty looks), so a bind may come first: it makes the run itself then.
fn ahead_thread() {
    let from = AHEAD_NEXT.fetch_add(1, Relaxed);
    let mut idle = 0u32;
    loop {
        match ahead_take(from) {
            Some(written) => {
                idle = 0;
                // (Not one a bind has made, nor one too old to be bound.)
                if written.run.get().is_none() && written.frame + RUN_FRAMES > crate::frame::current() {
                    let began = cycles();
                    let _ = built(&written);
                    count(Count::LateAhead, 1);
                    count(Count::LateAheadCycles, cycles().wrapping_sub(began));
                }
            }
            None => {
                idle = idle.saturating_add(1);
                std::thread::sleep(std::time::Duration::from_micros(if idle < 64 { 250 } else { 4000 }));
            }
        }
    }
}

fn drop_run(table: u64) {
    let gone = runs_of(table).lock().unwrap_or_else(|e| e.into_inner()).map.remove(&table);
    if gone.is_some() {
        RUNS_REPLACED.fetch_add(1, Release);
    }
    drop(gone);
}

/// What is kept at `table`, if its fill is recent.
fn kept_at(table: u64) -> Option<Kept> {
    let kept = runs_of(table).lock().unwrap_or_else(|e| e.into_inner()).map.get(&table).cloned()?;
    (kept.frame() + RUN_FRAMES > crate::frame::current()).then_some(kept)
}

/// The run kept at `table`, if it is recent; of a fill written down, the run
/// made of it (now, if nobody has made it yet).
fn kept_run(table: u64) -> Option<Arc<Run>> {
    match kept_at(table)? {
        Kept::Run(run) => Some(run),
        Kept::Written(written) => {
            if written.run.get().is_none() {
                count(Count::LateAtBind, 1);
            }
            built(&written)
        }
    }
}

/// Whether a run starts within 64 slots before `table` (a table bound past
/// a fill's first slot; diagnostics, for the count of tables without a run).
#[cfg(feature = "diagnostics")]
pub(crate) fn run_before(table: u64) -> bool {
    (1..=64u64).any(|k| table.checked_sub(k * 32).is_some_and(|at| kept_at(at).is_some_and(|r| r.slots() as u64 > k)))
}

/// The run the fill left at `table`, if it is recent. A run of a table of
/// the second filler that our device has written since the run was taken
/// (its count of writes moved: one load here), or, with `VICTORY_BIND_GONE`,
/// one taken before a host copy was let go, is made up again from the
/// device's notes first.
pub(crate) fn run(table: u64) -> Option<Arc<Run>> {
    let run = kept_run(table)?;
    if run.outside.is_some() {
        let why = if run.behind() {
            Some(Count::OutsideMadeUp)
        } else if (gone_on() && run.gone != crate::host::copies_gone()) || run.answers != answers_now() {
            Some(Count::OutsideRefreshed)
        } else {
            None
        };
        if let Some(why) = why
            && let Some(fresh) = made_up(&run, why)
        {
            return Some(fresh);
        }
    }
    Some(run)
}

// ---------------------------------------------------------------------------
// The fill.

/// The title filled the table at `table` by `layout` in `context` (graphics:
/// `kind` 0, compute: 1); called on the title's thread from
/// `crate::tablefill`'s hook, right after the filler returned.
pub(crate) fn filled(table: u64, layout: u64, context: u64, kind: u32) {
    if !WORKING.load(Relaxed) || !plausible(table, 32) || !plausible(layout, 4) || !plausible(context, 8) || !crate::tablefill::descriptor_size_ok() {
        return;
    }
    fill_now(Fill::Table { table, layout }, context, kind);
}

/// The title filled the table of the object `object` in `context` by its
/// second filler `+0x4fd29e0` (the tables "given from outside" a draw's
/// fill: `+0x4fa8620` binds them); called on the title's thread from
/// `crate::tablefill`'s hook of that filler's three calls, right after it
/// returned.
///
/// Read (`+0x4fd29e0`, decompiled C, and its copiers `+0x4fd2b50`,
/// `+0x4fd2c60`, `+0x4fd2bf0`): the object's layout is `[object+8] & !3`, its
/// table `[object+0x10]`; the runs' counts are the sums of the bytes at
/// layout `+0xa`/`+0xb`, `+0xc`/`+0xd`, and `+0xf`; an entry's holder slot is
/// `e & 0x7ff` of the same holder arrays, its record's place in the table is
/// `(e >> 16) & 0x3ff` descriptors; null holders take the same default
/// records. The copy is 32 bytes, or our device's `CopyDescriptorsSimple`.
pub(crate) fn filled_outside(object: u64, context: u64) {
    if !OUTSIDE_WORKING.load(Relaxed) || !plausible(object, 8) || !plausible(context, 8) || !crate::tablefill::descriptor_size_ok() || !outside_on() {
        return;
    }
    fill_now(Fill::Object { object }, context, 2);
}

static OUTSIDE_WORKING: AtomicBool = AtomicBool::new(false);

/// Told by the launcher: whether all three calls of the second filler tell
/// the layer (all or none are patched).
pub fn outside_hooked(all: bool) {
    OUTSIDE_WORKING.store(all && wanted(), Relaxed);
    if wanted() {
        if all {
            tracing::info!("bind holders: the title's second table filler (+0x4fd29e0) tells the layer what it filled (VICTORY_BIND_OUTSIDE)");
        } else {
            tracing::warn!("bind holders: the second table filler is not patched (its calls are not as expected); its tables go the old way");
        }
    }
}

/// A fill of a table in a test's memory, as the hook makes it (without the
/// title's image to ask for its descriptor size).
#[cfg(test)]
pub(crate) fn filled_for_test(table: u64, layout: u64, context: u64) {
    fill_now(Fill::Table { table, layout }, context, 0);
}

/// A fill of an object's table by the second filler, in a test's memory.
#[cfg(test)]
pub(crate) fn filled_outside_for_test(object: u64, context: u64) {
    fill_now(Fill::Object { object }, context, 2);
}

/// What was filled: a draw's or dispatch's table by its layout, or an
/// object's table by the second filler.
#[derive(Clone, Copy)]
enum Fill {
    Table { table: u64, layout: u64 },
    Object { object: u64 },
}

/// The record the filler copied into a slot whose holder is `holder` (0:
/// none) by entry `entry` of run `run`: the holder's record pointer, or the
/// default record's. Read in both fillers (`drawcensus.md` 2): a holder's
/// record pointer is at its `+0x18` (runs 0 and 1) or `+0x38` (run 2); with no
/// holder, run 0 takes `[image+0x75e7540 + 8*i]`, run 1 `[image+0x75e7570 +
/// 8*i]` (`i` bits 12-13 of the entry, 4 if bit 15 is set), run 2
/// `[image+0x75e7598]`.
fn record_of(run: usize, holder: u64, entry: u32) -> Option<u64> {
    let at = if holder != 0 {
        holder + RUNS[run].1
    } else {
        let image = crate::tablefill::image() as u64;
        if image == 0 {
            return None;
        }
        let i = if entry & 0x8000 != 0 { 4 } else { u64::from(entry >> 12 & 3) };
        match run {
            0 => image + 0x75e_7540 + 8 * i,
            1 => image + 0x75e_7570 + 8 * i,
            _ => image + 0x75e_7598,
        }
    };
    // SAFETY: the holder's field (or the image's default pointer) the filler
    // has just read.
    let record = unsafe { (at as *const u64).read() };
    plausible(record, 4).then_some(record)
}

fn fill_now(fill: Fill, context: u64, kind: u32) {
    // (Only while draws bind runs: an A/B then puts this work on the side
    // that uses it. A phase that turns it on finds runs from its first fills.)
    #[cfg(not(test))]
    if !used() {
        return;
    }
    let Some(store) = store() else { return };
    #[cfg(test)]
    let lately = late() || TEST_LATE.get();
    #[cfg(not(test))]
    let lately = late();
    let lately = lately && matches!(fill, Fill::Table { .. });
    // (A span of ours: with a timeline, a present's chain says whether it
    // goes through a fill on a thread of the title's, where it would else be
    // counted as the title's own time outside our spans.)
    let _span = crate::timeline::span(if lately { "bind holders: a table's fill written down" } else { "bind holders: a table's fill kept as a run" });
    let began = cycles();
    #[cfg(feature = "diagnostics")]
    let _in_fill = InFill::enter(began);
    count([Count::Graphics, Count::Compute, Count::Outside][kind.min(2) as usize], 1);
    #[cfg(test)]
    let from_holders = from_holders() || TEST_FROM_HOLDERS.get();
    #[cfg(not(test))]
    let from_holders = from_holders();
    // The layout's runs and where each entry's record lands in the table.
    let (table, layout, counts, outside) = match fill {
        Fill::Table { table, layout } => {
            // SAFETY: the layout the filler has just read (the runs' counts).
            let counts = unsafe { [0xb, 0xd, 0xf].map(|o| usize::from(((layout + o) as *const u8).read())) };
            (table, layout, counts, false)
        }
        Fill::Object { object } => {
            // SAFETY: the object the second filler has just read: its layout
            // and its table.
            let (layout, table) = unsafe { (((object + 8) as *const u64).read() & !3, ((object + 0x10) as *const u64).read()) };
            if !plausible(layout, 4) || !plausible(table, 32) {
                count(Count::TooLong, 1);
                return;
            }
            // SAFETY: as above, the layout's counts.
            let b = |o: u64| usize::from(unsafe { ((layout + o) as *const u8).read() });
            (table, layout, [b(0xa) + b(0xb), b(0xc) + b(0xd), b(0xf)], true)
        }
    };
    // Each slot's holder and record, from the layout's entries (a slot no
    // entry names: nothing).
    let mut named = [Named::default(); MOST];
    let mut slots = 0usize;
    let mut e = layout + 0x18;
    for (run, &n) in counts.iter().enumerate() {
        for _ in 0..n {
            // SAFETY: an entry of the layout the filler has just read.
            let entry = unsafe { (e as *const u32).read_unaligned() };
            e += 4;
            let n = u64::from(entry & 0x7ff);
            let k = if outside { (entry >> 16 & 0x3ff) as usize } else { ((entry >> 11) & 0x7fe0) as usize / 32 };
            // SAFETY: the context's holder slot the filler has just read.
            let holder = unsafe { ((context + RUNS[run].0 + n * 8) as *const u64).read() };
            if k >= MOST {
                count(Count::TooLong, 1);
                return;
            }
            let own = holder >= context && holder < context + CONTEXT_SPAN;
            let record = if from_holders { record_of(run, holder, entry).unwrap_or(0) } else { 0 };
            named[k] = Named {
                named: true,
                holder,
                own,
                record,
                #[cfg(feature = "diagnostics")]
                entry: (run as u8, entry),
            };
            slots = slots.max(k + 1);
            #[cfg(feature = "diagnostics")]
            if own && check() && holder != 0 {
                own_record_seen(holder, RUNS[run].1, kind);
            }
        }
    }
    if !outside {
        // SAFETY: the layout the filler has just read: its slot count.
        let declared = usize::from(unsafe { ((layout + 8) as *const u16).read_unaligned() });
        slots = slots.max(declared);
    }
    if slots == 0 || slots > MOST {
        count(Count::TooLong, 1);
        return;
    }
    let now = crate::frame::current();
    if lately {
        write_down(table, kind, from_holders, &named[..slots], now, began);
        return;
    }
    match run_of(store, table, kind, from_holders, &named[..slots], None, outside, now, began) {
        Some(run) => {
            let kept = cycles();
            keep_run(run);
            count(Count::KeepCycles, cycles().wrapping_sub(kept));
            count(Count::Runs, 1);
            // Its slots need not be looked at by the heaps' sync (renderer port
            // 2's marks of the filler's stores, just set): draws bind the run.
            if unmark_on() {
                crate::port_descriptors::unmark(table, slots as u32);
                count(Count::Unmarked, slots as u64);
            }
        }
        None => {
            // (A run an earlier fill left at this address is not this table's.)
            drop_run(table);
            count(Count::Incomplete, 1);
        }
    }
    count(Count::FillCycles, cycles().wrapping_sub(began));
}

/// The 32 bytes of the record at `address` as they stand now: as this
/// thread's device call wrote them if nothing was written there since
/// ([`record_made`]: not read), else read where they lie ([`record_read`]).
fn record_now(address: u64) -> [u64; 4] {
    // (Read before the record, as in `cell_slot`.)
    let version = version_of(address).load(Acquire);
    let here = WROTE.with(|wrote| match wrote.borrow().get(wrote_index(address)) {
        Some(&(at, left, words)) if at == address && left == version => Some(words),
        _ => None,
    });
    match here {
        Some(words) => {
            count(Count::RecordHere, 1);
            made_record(words)
        }
        None => {
            crate::tablereads::read(crate::tablereads::Site::Fill, address, 32);
            record_read(address)
        }
    }
}

/// The fill written down (`VICTORY_BIND_LATE`), on the title's thread: what
/// the layout names at each slot and the record the filler copied there;
/// nothing is looked up, no descriptor made. What it costs here: the records'
/// bytes (the filler has just read them), three allocations and one lock of
/// the table's stripe (with [`ahead`], one more of the thread's own queue).
fn write_down(table: u64, kind: u32, from_holders: bool, named: &[Named], frame: u64, began: u64) {
    let records: Box<[[u64; 4]]> = named
        .iter()
        .enumerate()
        .map(|(k, slot)| {
            // (The record where the holder has it, or the table's slot: what
            // the fill at the hook reads.)
            let source = if from_holders { slot.record } else { table + k as u64 * 32 };
            if source == 0 { [0; 4] } else { record_now(source) }
        })
        .collect();
    let unmarked = unmark_on();
    let written = Arc::new(Written { table, frame, kind, from_holders, unmarked, named: named.into(), records, run: std::sync::OnceLock::new() });
    #[cfg(test)]
    let handed = ahead() || TEST_AHEAD.get();
    #[cfg(not(test))]
    let handed = ahead();
    let for_ahead = handed.then(|| written.clone());
    keep_written(written);
    // Its slots need not be looked at by the heaps' sync: draws bind the run
    // (one that cannot be made marks them again, `built`).
    if unmarked {
        crate::port_descriptors::unmark(table, named.len() as u32);
        count(Count::Unmarked, named.len() as u64);
    }
    if let Some(written) = for_ahead {
        hand_ahead(written);
    }
    count(Count::LateWritten, 1);
    let spent = cycles().wrapping_sub(began);
    count(Count::LateWriteCycles, spent);
    count(Count::FillCycles, spent);
}

/// The run of the table at `table` whose slots the layout names as `named`:
/// each slot found in the store or made. At the fill's hook (`down` none: the
/// title's thread), or of a fill written down (`down`: the records are those
/// written down, `frame` the fill's; on the thread that makes the run). Not
/// kept anywhere here: the caller's. `None`: a slot could not be found or
/// made, and the table goes the old way.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(feature = "diagnostics"), allow(unused_variables))]
fn run_of(store: &Store, table: u64, kind: u32, from_holders: bool, named: &[Named], down: Option<&Arc<Written>>, outside: bool, frame: u64, began: u64) -> Option<Run> {
    let slots = named.len();
    let now = crate::frame::current();
    #[cfg(test)]
    let by_record = from_holders && (at_record() || TEST_AT_RECORD.get());
    #[cfg(not(test))]
    let by_record = from_holders && at_record();
    // A table of the second filler: what our device last wrote at each slot
    // (the filler's own copies among them, made just now), taken under the
    // table's lock with its count of writes.
    let (device, known, side_differs): (Vec<Last>, Option<(Arc<OutsideTable>, u64)>, bool) = if outside {
        let known = outside_known(table, slots);
        let written = lock_slots(&known, false);
        let seen = known.writes.load(Acquire);
        let lasts: Vec<Last> = written.iter().take(slots).map(|s| s.last.clone()).collect();
        // (Where the heap has a side store, it is the store the redirect
        // reads: a note that is not its record makes no run.)
        let side_differs = !written.iter().take(slots).enumerate().all(|(k, s)| side_agrees(table + k as u64 * 32, &s.last));
        // The check, under the lock (no write of our device is under way):
        // the table's record at every noted slot is the note. Anything else
        // is a writer that does not go through our device.
        #[cfg(feature = "diagnostics")]
        let mut not_noted = Vec::new();
        #[cfg(feature = "diagnostics")]
        if check() {
            for (k, slot) in written.iter().enumerate().take(slots) {
                let Some(note) = slot.last.words() else { continue };
                let handle = table + k as u64 * 32;
                crate::tablereads::read(crate::tablereads::Site::FillCheck, handle, 32);
                // (A slot of the table the filler has just written.)
                let there = record_read(handle);
                let there_words = [there[0] as u32, (there[0] >> 32) as u32, there[1] as u32];
                count(Count::HookNoteCompared, 1);
                if there_words != note {
                    count(Count::HookNotNote, 1);
                    not_noted.push((k, there_words, note, slot.wrote, slot.before));
                } else if matches!(&slot.last, Last::Copied(_, record) if *record != there) {
                    // (The 20 bytes past the words: nothing of ours reads them.)
                    count(Count::HolderTail, 1);
                }
            }
        }
        drop(written);
        #[cfg(feature = "diagnostics")]
        for (k, there, note, who, before) in not_noted {
            static SAID: AtomicU32 = AtomicU32::new(0);
            said(&SAID, 64, || {
                tracing::info!(
                    table = %format_args!("{table:#x}"),
                    k,
                    table_holds = %format_args!("{there:08x?}"),
                    note = %format_args!("{note:08x?}"),
                    noted_before = %format_args!("{before:08x?}"),
                    writes = seen,
                    noted_writer = %crate::callers::names(&who),
                    "bind holders: at the fill's hook, under the table's lock, a record is not our device's note (check sample)"
                );
            });
        }
        (lasts, Some((known, seen)), side_differs)
    } else {
        (Vec::new(), None, false)
    };
    if down.is_none() {
        count(Count::NameCycles, cycles().wrapping_sub(began));
    }
    let words_of = |record: &[u64; 4]| [record[0] as u32, (record[0] >> 32) as u32, record[1] as u32];
    // (Read before the slots are looked up: a copy let go meanwhile sends
    // the run to be made up again.)
    let mut run = Run { table, frame, cards: crate::cardonly::promotions(), gone: crate::host::copies_gone(), answers: answers_now(), constants: false, slots: Vec::with_capacity(slots), outside: known.clone() };
    // Slots of a table of the second filler whose copy's source is the
    // record the layout's holder has: that holder is the store's key.
    let mut keyed: Vec<(usize, u64, u64, bool)> = Vec::new();
    let mut complete = !side_differs;
    if side_differs {
        count(Count::OutsideSideDiffers, 1);
    }
    for (k, slot) in named.iter().enumerate().take(slots) {
        let handle = table + k as u64 * 32;
        let looked = cycles();
        let mut class = if !slot.named {
            Holder::Nothing
        } else if slot.holder == 0 {
            Holder::Default
        } else if slot.own {
            Holder::Own
        } else {
            Holder::Outside
        };
        // The slot's words and what it shows; the record's 32 bytes where
        // they were read here (for the check).
        #[cfg_attr(not(feature = "diagnostics"), allow(unused_variables))]
        let (found, record): (Result<([u32; 3], Shown), Count>, Option<[u64; 4]>) = match device.get(k) {
            // Our device's last copy into the slot: the bytes it copied.
            Some(Last::Copied(src, record)) => {
                count(Count::OutsideByDevice, 1);
                let same = slot.named && (!from_holders || slot.record == *src);
                if !same {
                    if slot.named {
                        count(Count::OutsideSourceDiffers, 1);
                        #[cfg(feature = "diagnostics")]
                        sample(|| {
                            tracing::info!(
                                table = %format_args!("{table:#x}"),
                                k,
                                run = slot.entry.0,
                                entry = %format_args!("{:#x}", slot.entry.1),
                                holder = %format_args!("{:#x}", slot.holder),
                                own = slot.own,
                                layout_record = %format_args!("{:#x}", slot.record),
                                device_source = %format_args!("{src:#x}"),
                                "bind holders: a slot of the second filler's table was last copied by our device from another record than the layout's holder has (check sample)"
                            );
                        });
                    }
                    class = Holder::Default;
                }
                let (holder, own) = if same { (slot.holder, slot.own) } else { (0, false) };
                if same && holder != 0 {
                    keyed.push((k, *src, holder, own));
                }
                (shown_of(store, holder, own, *record, None, now).map(|shown| (words_of(record), shown)), Some(*record))
            }
            // A view our device made in the slot itself.
            Some(Last::Made(words, view)) => {
                count(Count::OutsideByDevice, 1);
                class = Holder::Default;
                (shown_of(store, 0, false, made_record(*words), Some(view), now).map(|shown| (*words, shown)), None)
            }
            // A slot the layout names in a table of the second filler, and
            // no note of it: the table's first fill (its copies came before
            // the table was known). What it holds is what the last of the
            // threads filling it copied, which this thread's holder need not
            // have (measured, run `bh-s4`): no run until a fill finds every
            // such slot noted.
            _ if outside && slot.named => (Err(Count::OutsideUnnoted), None),
            // The record where the holder has it (ordinary memory), or read
            // back out of the table.
            _ => {
                let source = if from_holders { slot.record } else { handle };
                if source == 0 {
                    (Ok(([0; 3], Shown::Null)), Some([0; 4]))
                } else if let Some(down) = down {
                    // (Written down at the fill: the record as the filler
                    // copied it, whatever lies at its address by now.)
                    let record = down.records[k];
                    (shown_of(store, slot.holder, slot.own, record, None, now).map(|shown| (words_of(&record), shown)), Some(record))
                } else if by_record {
                    (cell_slot(store, slot.holder, slot.own, source, now), None)
                } else {
                    // (Counted if it lies in the view heap: the table's slot, or
                    // a holder's record that lies there.)
                    crate::tablereads::read(crate::tablereads::Site::Fill, source, 32);
                    let record = record_read(source);
                    (shown_of(store, slot.holder, slot.own, record, None, now).map(|shown| (words_of(&record), shown)), Some(record))
                }
            }
        };
        count(Count::SlotCycles, cycles().wrapping_sub(looked));
        // (A slot our device has noted was compared under the table's lock,
        // above: here only those taken from the layout's holder.)
        #[cfg(feature = "diagnostics")]
        if from_holders && check() && matches!(device.get(k), None | Some(Last::Nothing)) && let Ok((words, _)) = &found {
            crate::tablereads::read(crate::tablereads::Site::FillCheck, handle, 32);
            // (The slot of the table the filler has just written.)
            let there = record_read(handle);
            let there_words = words_of(&there);
            let tag = crate::descriptor::VIEW_TAG;
            if there_words != *words && (there_words[0] == tag || words[0] == tag) {
                count(if slot.named { Count::HolderDiffers } else { Count::UnnamedView }, 1);
                sample(|| {
                    tracing::info!(
                        table = %format_args!("{table:#x}"),
                        k,
                        kind,
                        named = slot.named,
                        run = slot.entry.0,
                        entry = %format_args!("{:#x}", slot.entry.1),
                        holder = %format_args!("{:#x}", slot.holder),
                        own = slot.own,
                        record = %format_args!("{:#x}", slot.record),
                        table_holds = %format_args!("{there_words:08x?}"),
                        run_has = %format_args!("{words:08x?}"),
                        "bind holders: at the fill's hook a slot's record is not what the table holds (check sample)"
                    );
                });
            } else if record.is_some_and(|record| record != there) && there_words == *words {
                // (The 20 bytes past the words: nothing of ours reads them.)
                count(Count::HolderTail, 1);
            }
        }
        let nothing = |run: &mut Run, words| run.slots.push(RunSlot { place: NULL_PLACE, stamp: 0, holder: Holder::Nothing, words, side: None });
        match found {
            Ok((words, Shown::View(place, stamp, side))) => {
                count(
                    match class {
                        Holder::Default => Count::DefaultSlot,
                        Holder::Own => Count::OwnSlot,
                        _ => Count::OutsideSlot,
                    },
                    1,
                );
                run.slots.push(RunSlot { place, stamp, holder: class, words, side: Some(side) });
            }
            Ok((words, Shown::Null)) => {
                count(Count::NullSlot, 1);
                nothing(&mut run, words);
            }
            Ok((words, Shown::Constant)) => {
                count(Count::ConstantSlot, 1);
                run.constants = true;
                nothing(&mut run, words);
            }
            Ok((words, Shown::Dead)) => {
                count(Count::DeadView, 1);
                nothing(&mut run, words);
            }
            Err(why) => {
                count(why, 1);
                complete = false;
                break;
            }
        }
    }
    if complete {
        count(Count::Slots, slots as u64);
        if outside {
            count(Count::OutsideRuns, 1);
            if !keyed.is_empty()
                && let Some((known, _)) = &known
            {
                let mut written = lock_slots(known, false);
                for (k, src, holder, own) in keyed {
                    if let Some(slot) = written.get_mut(k)
                        && matches!(slot.last, Last::Copied(at, _) if at == src)
                    {
                        slot.key = (holder, own);
                    }
                }
            }
        }
        Some(run)
    } else {
        None
    }
}

/// The fill by thread (diagnostics, for the line): which of the title's
/// threads fill tables, how long each is in the fill a frame, and how many
/// are in a fill at once. The fill runs on the thread that called the
/// title's filler; its time is that thread's.
#[cfg(feature = "diagnostics")]
const FILL_THREADS: usize = 16;
/// The system's ids of the threads seen in a fill, in the order they came
/// (those past [`FILL_THREADS`] share the last cell).
#[cfg(feature = "diagnostics")]
static FILL_THREAD_IDS: [AtomicU32; FILL_THREADS] = [const { AtomicU32::new(0) }; FILL_THREADS];
/// Since the last line, by thread: counter cycles in the fill, fills.
#[cfg(feature = "diagnostics")]
static FILL_THREAD_SUMS: [[AtomicU64; 2]; FILL_THREADS] = [const { [AtomicU64::new(0), AtomicU64::new(0)] }; FILL_THREADS];
#[cfg(feature = "diagnostics")]
static FILL_THREADS_SEEN: AtomicUsize = AtomicUsize::new(0);
/// Threads in a fill now.
#[cfg(feature = "diagnostics")]
static IN_FILL: AtomicU32 = AtomicU32::new(0);
/// Since the last line: fills begun with 0, 1, 2, 3, 4 or more other threads
/// in a fill.
#[cfg(feature = "diagnostics")]
static FILLS_BESIDE: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

#[cfg(feature = "diagnostics")]
thread_local! {
    /// This thread's cell of [`FILL_THREAD_SUMS`] (`usize::MAX`: none yet).
    static FILL_THREAD: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
}

/// A thread is in the fill from `enter` to the drop.
#[cfg(feature = "diagnostics")]
struct InFill(u64, usize);

#[cfg(feature = "diagnostics")]
impl InFill {
    fn enter(began: u64) -> InFill {
        let cell = FILL_THREAD.with(|c| {
            if c.get() == usize::MAX {
                let i = FILL_THREADS_SEEN.fetch_add(1, Relaxed).min(FILL_THREADS - 1);
                // SAFETY: a plain query.
                FILL_THREAD_IDS[i].store(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }, Relaxed);
                c.set(i);
            }
            c.get()
        });
        let others = IN_FILL.fetch_add(1, Relaxed) as usize;
        FILLS_BESIDE[others.min(FILLS_BESIDE.len() - 1)].fetch_add(1, Relaxed);
        InFill(began, cell)
    }
}

#[cfg(feature = "diagnostics")]
impl Drop for InFill {
    fn drop(&mut self) {
        IN_FILL.fetch_sub(1, Relaxed);
        FILL_THREAD_SUMS[self.1][0].fetch_add(cycles().wrapping_sub(self.0), Relaxed);
        FILL_THREAD_SUMS[self.1][1].fetch_add(1, Relaxed);
    }
}

/// With the line: the fill by thread over `frames` (nothing while no thread
/// filled).
#[cfg(feature = "diagnostics")]
fn fill_threads_line(frames: f64) {
    let seen = FILL_THREADS_SEEN.load(Relaxed).min(FILL_THREADS);
    let beside: Vec<u64> = FILLS_BESIDE.iter().map(|n| n.swap(0, Relaxed)).collect();
    let mut threads = Vec::new();
    for i in 0..seen {
        let (cycles, fills) = (FILL_THREAD_SUMS[i][0].swap(0, Relaxed), FILL_THREAD_SUMS[i][1].swap(0, Relaxed));
        if fills != 0 {
            threads.push(format!("thread {} {:.3} ms in {:.0} fills", FILL_THREAD_IDS[i].load(Relaxed), cycles as f64 / per_ms() / frames, fills as f64 / frames));
        }
    }
    if threads.is_empty() {
        return;
    }
    tracing::info!(
        "bind holders, the fill by thread, per frame: {} threads; {}; fills begun with 0 / 1 / 2 / 3 / 4 or more other threads in a fill: {:.0} / {:.0} / {:.0} / {:.0} / {:.0} (threads seen in a fill since the start: {})",
        threads.len(),
        threads.join(", "),
        beside[0] as f64 / frames,
        beside[1] as f64 / frames,
        beside[2] as f64 / frames,
        beside[3] as f64 / frames,
        beside[4] as f64 / frames,
        FILL_THREADS_SEEN.load(Relaxed)
    );
}

/// The check's samples: the first of them are said in the log, one line
/// each (what the counts alone do not place).
#[cfg(feature = "diagnostics")]
fn sample(say: impl FnOnce()) {
    static SAID: AtomicU32 = AtomicU32::new(0);
    if check() && SAID.fetch_add(1, Relaxed) < 96 {
        say();
    }
}

#[cfg(test)]
thread_local! {
    /// For a test's thread: records taken from the holders.
    pub(crate) static TEST_FROM_HOLDERS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// For a test's thread: descriptors kept by the record's address.
    pub(crate) static TEST_AT_RECORD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// For a test's thread: fills written down, their runs made at the first ask.
    pub(crate) static TEST_LATE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// For a test's thread: fills written down are handed to the threads that
    /// make runs ahead.
    pub(crate) static TEST_AHEAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

// ---------------------------------------------------------------------------
// The tables of the second filler, as our device writes them
// (`VICTORY_BIND_OUTSIDE`).
//
// Read (decompiled C): every write of the second filler `+0x4fd29e0` into an
// object's table (its copiers `+0x4fd2b50`, `+0x4fd2c60`, `+0x4fd2bf0`), of
// `+0x4e310f0`'s two ways after it (`+0x4e31b30` > `+0x4e31bb0`: a view made
// in a scratch record of the thread, `[image+0x75e75a0 + 8*i]`, copied into
// the slot of the run-0 entry with bit 15 set; `+0x317a0` > `+0x4fd2b50`: a
// holder's record copied into the slot of the entry that names a holder
// slot) is our device's `CopyDescriptorsSimple` of one record (the device
// object's byte at `+0x18` is set: ours is). So what such a table holds is
// what our device last wrote at each of its slots, and the table's run is
// kept from that: the 32 bytes of the source of the last copy (read at the
// copy, which reads them anyway; the table is never read), or the view our
// device made in the slot itself. The fill's hook only says which range is
// a table and that the fill is over; a slot our device has not written since
// the table is known is taken from the layout's holder, as before.

/// What our device last wrote at a slot of a table of the second filler.
#[derive(Clone, Default)]
enum Last {
    /// Nothing since the table is known.
    #[default]
    Nothing,
    /// A copy of the record at this address: its 32 bytes then.
    Copied(u64, [u64; 4]),
    /// A view made in the slot itself: its words, the view.
    Made([u32; 3], View),
}

impl Last {
    fn words(&self) -> Option<[u32; 3]> {
        match self {
            Last::Nothing => None,
            Last::Copied(_, record) => Some([record[0] as u32, (record[0] >> 32) as u32, record[1] as u32]),
            Last::Made(words, _) => Some(*words),
        }
    }
}

#[derive(Clone, Default)]
struct OutsideSlot {
    last: Last,
    /// The holder the fill's layout named for a copy's source (0: none
    /// known), and whether it is the context's own: the store's key.
    key: (u64, bool),
    /// The check: who asked for the write (the title's return addresses),
    /// and the words the slot was noted to hold before it.
    #[cfg(feature = "diagnostics")]
    wrote: [usize; 3],
    #[cfg(feature = "diagnostics")]
    before: Option<[u32; 3]>,
}

/// A table of the second filler as our device writes it. This is the
/// device's side: the lock and the count are taken at the device's write
/// ([`copy_noted`], [`made_noted`]); a run only carries the count it was
/// taken at.
struct OutsideTable {
    start: u64,
    /// Slots known (it only grows).
    len: AtomicUsize,
    /// What our device last wrote at each slot. Held over the store of a
    /// record's bytes into the table and their note here, so that stores and
    /// notes are in one order for every writer that goes through our device
    /// (measured, run `bh-s4`: several threads of the title fill one table
    /// together, each from its own context; with the note taken after the
    /// store, 50-126 slots a frame held another record than the one noted
    /// last).
    slots: Mutex<Vec<OutsideSlot>>,
    /// Writes of our device that changed what a slot holds, since the table
    /// is known: moved under `slots`' lock.
    writes: AtomicU64,
}

/// The tables of the second filler known so far, by their first byte.
static OUTSIDE: std::sync::RwLock<Vec<Arc<OutsideTable>>> = std::sync::RwLock::new(Vec::new());
/// The span they lie in (first byte, end): what a write outside it costs.
static OUTSIDE_SPAN: [AtomicU64; 2] = [AtomicU64::new(u64::MAX), AtomicU64::new(0)];
/// The slots of the longest of them (raised before the table's own length):
/// how far in front of an address a table that reaches it can begin.
static OUTSIDE_LONGEST: AtomicUsize = AtomicUsize::new(0);

fn device_on() -> bool {
    #[cfg(test)]
    if TEST_FROM_HOLDERS.get() {
        return true;
    }
    WORKING.load(Relaxed)
}

fn outside_used() -> bool {
    #[cfg(test)]
    if TEST_FROM_HOLDERS.get() {
        return true;
    }
    WORKING.load(Relaxed) && outside_on() && used()
}

/// Whether `handle` may be a slot of a table of the second filler (two
/// loads: for our device's every write).
pub(crate) fn outside_slot(handle: u64) -> bool {
    handle >= OUTSIDE_SPAN[0].load(Relaxed) && handle < OUTSIDE_SPAN[1].load(Relaxed) && device_on()
}

/// Whether a write of `len` bytes at `dst` may reach such a slot (two loads:
/// for our device's every copy).
pub(crate) fn outside_span(dst: u64, len: u64) -> bool {
    dst < OUTSIDE_SPAN[1].load(Relaxed) && dst.saturating_add(len) > OUTSIDE_SPAN[0].load(Relaxed) && device_on()
}

/// A take of a table's lock, counted: by our device's write (`write`: every
/// write into a known table takes it) or by anything else (a fill's hook, a
/// run made up again, the check); a take that had to wait, and how long.
fn lock_slots(table: &OutsideTable, write: bool) -> std::sync::MutexGuard<'_, Vec<OutsideSlot>> {
    if write {
        count(Count::OutsideWriteLocks, 1);
    }
    match table.slots.try_lock() {
        Ok(slots) => slots,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            let began = cycles();
            let slots = table.slots.lock().unwrap_or_else(|e| e.into_inner());
            let waited = cycles().wrapping_sub(began);
            count(if write { Count::OutsideWriteWaited } else { Count::OutsideOtherWaited }, 1);
            count(if write { Count::OutsideWriteWaitCycles } else { Count::OutsideOtherWaitCycles }, waited);
            slots
        }
    }
}

/// The table of the second filler `address` is a slot of, and which slot.
fn outside_at(address: u64) -> Option<(Arc<OutsideTable>, usize)> {
    if address < OUTSIDE_SPAN[0].load(Relaxed) || address >= OUTSIDE_SPAN[1].load(Relaxed) {
        return None;
    }
    let tables = OUTSIDE.read().unwrap_or_else(|e| e.into_inner());
    let table = tables.get(tables.partition_point(|t| t.start <= address).checked_sub(1)?)?;
    let offset = address - table.start;
    (offset % 32 == 0 && offset / 32 < table.len.load(Acquire) as u64).then(|| (table.clone(), (offset / 32) as usize))
}

/// The table of `slots` slots at `table`, known from now on (what our device
/// wrote in it while it was known shorter is kept: a table is never made
/// anew, so a run's count and a write under way stay those of one table).
fn outside_known(table: u64, slots: usize) -> Arc<OutsideTable> {
    let grown = |known: &Arc<OutsideTable>| {
        if known.len.load(Acquire) < slots {
            OUTSIDE_LONGEST.fetch_max(slots, Release);
            let mut all = lock_slots(known, false);
            if all.len() < slots {
                all.resize(slots, OutsideSlot::default());
            }
            // (After the slots are there: a write that finds the slot known
            // finds its note's place.)
            known.len.fetch_max(slots, Release);
            drop(all);
            OUTSIDE_SPAN[1].fetch_max(table + slots as u64 * 32, Relaxed);
        }
        known.clone()
    };
    {
        let tables = OUTSIDE.read().unwrap_or_else(|e| e.into_inner());
        if let Ok(i) = tables.binary_search_by_key(&table, |t| t.start) {
            return grown(&tables[i]);
        }
    }
    let mut tables = OUTSIDE.write().unwrap_or_else(|e| e.into_inner());
    let known = match tables.binary_search_by_key(&table, |t| t.start) {
        Ok(i) => tables[i].clone(),
        Err(i) => {
            tables.insert(i, Arc::new(OutsideTable { start: table, len: AtomicUsize::new(0), slots: Mutex::new(Vec::new()), writes: AtomicU64::new(0) }));
            tables[i].clone()
        }
    };
    drop(tables);
    OUTSIDE_SPAN[0].fetch_min(table, Relaxed);
    grown(&known)
}

/// The run of a table of the second filler made up again from what our
/// device last wrote at each of its slots (`why`: a bind found the table's
/// count of writes past the run's, or, with `VICTORY_BIND_GONE`, a host copy
/// was let go since the run's fill). A slot whose note is the run's record
/// keeps what the run has while nothing was let go; any other is asked of the
/// store. `None`: no such table, or a slot that cannot be made.
fn made_up(run: &Arc<Run>, why: Count) -> Option<Arc<Run>> {
    let (table, _) = run.outside.as_ref()?;
    if !outside_used() {
        return None;
    }
    let store = STORE.get().and_then(Option::as_ref)?;
    let (written, seen, side_differs): (Vec<OutsideSlot>, u64, bool) = {
        let slots = lock_slots(table, false);
        let side_differs = !slots.iter().take(run.slots.len()).enumerate().all(|(k, s)| side_agrees(table.start + k as u64 * 32, &s.last));
        (slots.iter().take(run.slots.len()).cloned().collect(), table.writes.load(Acquire), side_differs)
    };
    if written.len() < run.slots.len() {
        return None;
    }
    // (A note that is not the side store's record: no run of the table.)
    if side_differs {
        count(Count::OutsideSideDiffers, 1);
        return None;
    }
    let now = crate::frame::current();
    let (cards, gone, answers) = (crate::cardonly::promotions(), crate::host::copies_gone(), answers_now());
    let stands = cards == run.cards && gone == run.gone && answers == run.answers;
    let mut constants = run.constants;
    let mut slots = Vec::with_capacity(run.slots.len());
    for (was, slot) in run.slots.iter().zip(&written) {
        if stands && slot.last.words().is_none_or(|words| words == was.words) {
            slots.push(was.clone());
            continue;
        }
        let (words, shown) = match &slot.last {
            Last::Copied(_, record) => ([record[0] as u32, (record[0] >> 32) as u32, record[1] as u32], shown_of(store, slot.key.0, slot.key.1, *record, None, now)),
            Last::Made(words, view) => (*words, shown_of(store, 0, false, made_record(*words), Some(view), now)),
            // (Not written since the table is known, and showing nothing.)
            Last::Nothing if was.side.is_none() => {
                slots.push(was.clone());
                continue;
            }
            Last::Nothing => return None,
        };
        let nothing = RunSlot { place: NULL_PLACE, stamp: 0, holder: Holder::Nothing, words, side: None };
        slots.push(match shown.ok()? {
            Shown::View(place, stamp, side) => RunSlot { place, stamp, holder: if words == was.words { was.holder } else { Holder::Default }, words, side: Some(side) },
            Shown::Constant => {
                constants = true;
                nothing
            }
            Shown::Null | Shown::Dead => nothing,
        });
    }
    count(why, 1);
    Some(keep_run(Run { table: run.table, frame: run.frame, cards, gone, answers, constants, slots, outside: Some((table.clone(), seen)) }))
}

/// The check: who asks our device for a write (the title's return addresses).
#[cfg(feature = "diagnostics")]
fn wrote_now() -> [usize; 3] {
    if check() { crate::callers::outside::<3>() } else { [0; 3] }
}

/// The 32 bytes of the record at `at` (a holder's record, or a table's slot):
/// where it lies, or, in the heap's part on the owned buffer's mapping when
/// the readers take the side store (`crate::ownbuf::records`), out of the
/// side store: no load through the bus.
fn record_read(at: u64) -> [u64; 4] {
    if crate::ownbuf::redirect_in_mapping(at as usize)
        && crate::ownbuf::records_from_side()
        && let Some(side) = crate::port_descriptors::side_at(at, 32)
    {
        // SAFETY: inside the side store.
        return unsafe { (side as *const [u64; 4]).read_unaligned() };
    }
    // SAFETY: a record the filler has just copied (the callers').
    unsafe { (at as *const [u64; 4]).read_unaligned() }
}

/// Whether `kept`, the side store's bytes of a slot (`None`: the heap has no
/// side store), are what the note `last` says our device last wrote there:
/// a copy's 32 bytes, a made view's three words.
fn side_holds(kept: Option<&[u8]>, last: &Last) -> bool {
    let (noted, n): ([u64; 4], usize) = match last {
        Last::Nothing => return true,
        Last::Copied(_, record) => (*record, 32),
        Last::Made(words, _) => (made_record(*words), 12),
    };
    let Some(kept) = kept else { return true };
    // SAFETY: 32 bytes of ours, read as bytes.
    let noted = unsafe { std::slice::from_raw_parts(noted.as_ptr().cast::<u8>(), n) };
    kept.get(..n) == Some(noted)
}

/// Whether the side store beside the heap's records
/// (`crate::port_descriptors::side_at`: what the owned buffer's redirect
/// reads) holds at the slot `at` what our device noted there. Under the
/// table's lock: our device writes the heap, the side store and the note
/// under it, so the two differ only by a writer of the side store that is
/// not our device (a patched store of the title, a copy of title memory into
/// the heap, a pool block taken again). Such a table has no run: it goes the
/// old way, which reads the side store.
fn side_agrees(at: u64, last: &Last) -> bool {
    if matches!(last, Last::Nothing) {
        return true;
    }
    // SAFETY: 32 bytes inside the side store (`side_at`).
    let kept = crate::port_descriptors::side_at(at, 32).map(|side| unsafe { std::slice::from_raw_parts(side.cast_const(), 32) });
    side_holds(kept, last)
}

/// The title takes the pool block `[base, base + size)` again
/// (`crate::port_descriptors::forget`: the side store's records of it are
/// gone). A known table of the second filler in it holds nothing our device
/// wrote any more: its notes there go and its count of writes moves, so that
/// no run of before is the table's.
pub(crate) fn forgotten(base: u64, size: u64) {
    let end = base.saturating_add(size);
    if base >= OUTSIDE_SPAN[1].load(Relaxed) || end <= OUTSIDE_SPAN[0].load(Relaxed) {
        return;
    }
    let began = cycles();
    let tables: Vec<Arc<OutsideTable>> = {
        let all = OUTSIDE.read().unwrap_or_else(|e| e.into_inner());
        // (The tables lie in the order of their first bytes: none that begins
        // at the block's end or behind it, and none that begins so far in
        // front of the block that the longest table known does not reach it.
        // The title takes some 80 blocks a frame, measured in the owned
        // buffer's run 24: every table is not looked at for each.)
        let reach = OUTSIDE_LONGEST.load(Acquire) as u64 * 32;
        let first = all.partition_point(|t| t.start.saturating_add(reach) <= base);
        let behind = all.partition_point(|t| t.start < end);
        all.get(first..behind).unwrap_or(&[]).iter().filter(|t| t.start + t.len.load(Acquire) as u64 * 32 > base).cloned().collect()
    };
    for table in tables {
        let mut slots = lock_slots(&table, false);
        let mut any = false;
        for (k, slot) in slots.iter_mut().enumerate() {
            let at = table.start + k as u64 * 32;
            if at >= base && at < end && !matches!(slot.last, Last::Nothing) {
                *slot = OutsideSlot::default();
                any = true;
            }
        }
        if any {
            table.writes.fetch_add(1, Release);
            count(Count::OutsideForgotten, 1);
        }
    }
    count(Count::OutsideForgetCycles, cycles().wrapping_sub(began));
}

/// The tables of the second filler known so far (for the line).
fn outside_tables() -> usize {
    OUTSIDE.read().unwrap_or_else(|e| e.into_inner()).len()
}

/// Our device copies `record`, the 32 bytes at `src`, into the slot at
/// `dst`. If `dst` is a slot of a known table of the second filler, `put`
/// stores them and they are noted as what the slot holds, both under the
/// table's lock, and the table's count of writes moves if the slot holds
/// something else now. `false`: no such slot, and nothing was done (the
/// caller stores the bytes).
pub(crate) fn copy_noted(dst: u64, src: u64, record: [u64; 4], put: impl FnOnce(&[u64; 4])) -> bool {
    if !device_on() {
        return false;
    }
    let Some((table, k)) = outside_at(dst) else { return false };
    let began = cycles();
    // (Before the lock: it is held for the store and the note only.)
    #[cfg(feature = "diagnostics")]
    let wrote = wrote_now();
    let mut slots = lock_slots(&table, true);
    put(&record);
    if let Some(slot) = slots.get_mut(k) {
        match &mut slot.last {
            // The same bytes from the same record: the slot holds what it held.
            Last::Copied(at, old) if *old == record && *at == src => {}
            // The same bytes from another record (another thread's holder):
            // the slot shows the same; whose record it is, is not known.
            Last::Copied(at, old) if *old == record => {
                *at = src;
                slot.key = (0, false);
                #[cfg(feature = "diagnostics")]
                {
                    slot.wrote = wrote;
                }
            }
            _ => {
                #[cfg(feature = "diagnostics")]
                let before = slot.last.words();
                *slot = OutsideSlot {
                    last: Last::Copied(src, record),
                    key: (0, false),
                    #[cfg(feature = "diagnostics")]
                    wrote,
                    #[cfg(feature = "diagnostics")]
                    before,
                };
                table.writes.fetch_add(1, Release);
            }
        }
    }
    drop(slots);
    count(Count::OutsideWriteCycles, cycles().wrapping_sub(began));
    true
}

/// Our device makes `view` (record words `words`) in the slot at `handle`
/// itself: as [`copy_noted`], `write` storing the words. `false`: no such
/// slot, and nothing was done.
pub(crate) fn made_noted(handle: u64, view: &View, words: [u32; 3], write: impl FnOnce()) -> bool {
    if !device_on() {
        return false;
    }
    let Some((table, k)) = outside_at(handle) else { return false };
    #[cfg(feature = "diagnostics")]
    let wrote = wrote_now();
    let mut slots = lock_slots(&table, true);
    write();
    if let Some(slot) = slots.get_mut(k)
        && !matches!(&slot.last, Last::Made(old, _) if *old == words)
    {
        #[cfg(feature = "diagnostics")]
        let before = slot.last.words();
        *slot = OutsideSlot {
            last: Last::Made(words, view.clone()),
            key: (0, false),
            #[cfg(feature = "diagnostics")]
            wrote,
            #[cfg(feature = "diagnostics")]
            before,
        };
        table.writes.fetch_add(1, Release);
    }
    drop(slots);
    count(Count::OutsideMadeInto, 1);
    true
}

/// The store's key for a view made in a slot itself: its words (the rest of
/// the slot's bytes is not read).
fn made_record(words: [u32; 3]) -> [u64; 4] {
    [u64::from(words[0]) | u64::from(words[1]) << 32, u64::from(words[2]), 0, 0]
}

// The check: why a bound table's records are not its run's.

/// Per cause and writer: slots counted, and one of them (the slot's address,
/// the table's words, the run's, our device's note).
#[cfg(feature = "diagnostics")]
type StaleSample = (u64, [u32; 3], [u32; 3], [u32; 3]);
#[cfg(feature = "diagnostics")]
static STALE_CAUSES: Mutex<Vec<((Count, [usize; 3]), u64, StaleSample)>> = Mutex::new(Vec::new());

/// One slot of a bound table that is not its run's, put down to `cause` and
/// to the title's caller of our device that wrote the slot last.
#[cfg(feature = "diagnostics")]
fn cause_seen(cause: Count, who: [usize; 3], sample: StaleSample) {
    count(cause, 1);
    let mut causes = STALE_CAUSES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = causes.iter().position(|(key, _, _)| *key == (cause, who)) {
        causes[i].1 += 1;
    } else if causes.len() < 256 {
        causes.push(((cause, who), 1, sample));
    }
}

/// The check's samples of one kind: the first `most` are said in the log.
#[cfg(feature = "diagnostics")]
fn said(so_far: &AtomicU32, most: u32, say: impl FnOnce()) {
    if check() && so_far.fetch_add(1, Relaxed) < most {
        say();
    }
}

/// The first `n` slots of a run of a table that is none of the second
/// filler's against the table now, each difference put down to a cause
/// (`VICTORY_BIND_HOLDERS_CHECK=1`): neither record a view's (nothing shown
/// either way), or a record changed since the fill. (A table of the second
/// filler is compared under its lock, [`Run::outside_checked`].)
#[cfg(feature = "diagnostics")]
fn stale_causes(run: &Run, n: usize) {
    let tag = crate::descriptor::VIEW_TAG;
    for k in 0..n.min(run.slots.len()) {
        let at = run.table + k as u64 * 32;
        // (As the compare's read, `Run::current`.)
        let there = crate::ownbuf::record_words(at);
        let kept = run.slots[k].words;
        if there == kept {
            continue;
        }
        let cause = if there[0] != tag && kept[0] != tag { Count::StaleNoView } else { Count::StaleElsewhere };
        cause_seen(cause, [0; 3], (at, there, kept, [0; 3]));
    }
}

/// With the frame line: the causes of the second, the most slots first.
#[cfg(feature = "diagnostics")]
fn stale_line(frames: f64) {
    let mut causes = std::mem::take(&mut *STALE_CAUSES.lock().unwrap_or_else(|e| e.into_inner()));
    if causes.is_empty() {
        return;
    }
    causes.sort_by_key(|&(_, slots, _)| std::cmp::Reverse(slots));
    let said: Vec<String> = causes
        .iter()
        .take(12)
        .map(|((cause, who), slots, (at, there, kept, last))| {
            format!(
                "{:.1} {:?} by {} (one: slot {at:#x} holds {there:08x?}, the run {kept:08x?}, our device's last {last:08x?})",
                *slots as f64 / frames,
                cause,
                crate::callers::names(who)
            )
        })
        .collect();
    tracing::info!("bind holders, records changed since the fill by cause, slots per frame (check; {} causes): {}", causes.len(), said.join("; "));
}

// ---------------------------------------------------------------------------
// The bind (on a list thread; `crate::draw::State::tables`).

/// Copies the first `n` slots of `run` into the dynamic slots from `first`
/// on in `host`. `false`: a place was made again since the fill (nothing the
/// caller can trust was written; it makes the slots itself).
pub(crate) fn put(host: &crate::descriptor::host::HostHeap, first: u32, run: &Run, n: u32) -> bool {
    let Some(store) = store() else { return false };
    let n = n as usize;
    let mut from = [D3D12_CPU_DESCRIPTOR_HANDLE { ptr: 0 }; MOST];
    let mut words = [0u32; MOST];
    for (k, slot) in run.slots.iter().enumerate().take(n) {
        from[k] = store.at(slot.place);
        words[k] = slot.side.as_ref().map_or(0, |s| s.word);
    }
    let stamps_now = || run.slots.iter().take(n).all(|s| s.place == NULL_PLACE || store.stamps[s.place as usize].load(Acquire) == s.stamp);
    if !stamps_now() || !host.put_run(first, &from[..n], &words[..n]) {
        return false;
    }
    // (Read again after the copy: a place written meanwhile is not trusted.)
    std::sync::atomic::fence(Acquire);
    stamps_now()
}

/// The check of a bound run: every slot of the first `n` made again from the
/// table's record now, as the old way makes it, and the bytes compared with
/// the store's. Counted by who holds the slot's record.
#[cfg(feature = "diagnostics")]
pub(crate) fn check_run(run: &Run, n: u32) {
    let Some(store) = store() else { return };
    thread_local! {
        static SCRATCH: Option<(ID3D12DescriptorHeap, usize)> = {
            let host = crate::host::host();
            host.and_then(|host| {
                // SAFETY: plain object creation and a query.
                unsafe {
                    let heap: ID3D12DescriptorHeap = host
                        .device
                        .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 1, ..Default::default() })
                        .ok()?;
                    let start = heap.GetCPUDescriptorHandleForHeapStart().ptr;
                    Some((heap, start))
                }
            })
        };
    }
    let step = store.step.min(64);
    for (k, slot) in run.slots.iter().enumerate().take(n as usize) {
        let handle = run.table + k as u64 * 32;
        let Some(now) = crate::descriptor::record_at(handle) else {
            if slot.side.is_some() {
                count(Count::CheckStale, 1);
            }
            continue;
        };
        if now != slot.words {
            count(Count::CheckStale, 1);
            continue;
        }
        let Some(side) = &slot.side else { continue };
        if store.stamps[slot.place as usize].load(Acquire) != slot.stamp {
            continue;
        }
        let Some(view) = crate::descriptor::view(handle) else {
            count_differ(slot.holder, Differ::Gone);
            continue;
        };
        if view != side.view {
            count_differ(slot.holder, Differ::View);
            continue;
        }
        SCRATCH.with(|scratch| {
            let Some((_, at)) = scratch else { return };
            let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: *at };
            let (kept, word) = crate::descriptor::host::make_beside(&view, at);
            let (mut made, mut stored) = ([0u8; 64], [0u8; 64]);
            let read = crate::host::read_into(at.ptr as *const u8, &mut made[..step]) && crate::host::read_into(store.at(slot.place).ptr as *const u8, &mut stored[..step]);
            count(Count::CheckCompared, 1);
            if !read {
                return;
            }
            if made[..step] != stored[..step] {
                count_differ(slot.holder, Differ::Bytes);
                // The first of them whole: which resource each descriptor
                // names, and the counts a stored descriptor is tested by.
                static SAID: AtomicU32 = AtomicU32::new(0);
                said(&SAID, 64, || {
                    let made_names = kept.as_ref().map_or(0, |r| windows::core::Interface::as_raw(r) as usize);
                    // SAFETY: a query of a resource held here.
                    let described = kept.as_ref().map(|r| unsafe { r.GetDesc() });
                    let described = described.map(|d| format!("dimension {} {}x{}x{} levels {} format {} flags {:#x}", d.Dimension.0, d.Width, d.Height, d.DepthOrArraySize, d.MipLevels, d.Format.0, d.Flags.0));
                    tracing::info!(
                        table = %format_args!("{:#x}", run.table),
                        k,
                        holder = ?slot.holder,
                        words = %format_args!("{:08x?}", slot.words),
                        view = ?view,
                        made_names = %format_args!("{made_names:#x}"),
                        stored_names = %format_args!("{:#x}", side.kept_at),
                        made_resource = described.as_deref().unwrap_or("none"),
                        made = %format_args!("{:02x?}", &made[..step]),
                        stored = %format_args!("{:02x?}", &stored[..step]),
                        word_made = word,
                        word_stored = side.word,
                        run_frame = run.frame,
                        frame = crate::frame::current(),
                        run_gone = run.gone,
                        gone = crate::host::copies_gone(),
                        run_cards = run.cards,
                        cards = crate::cardonly::promotions(),
                        releases = crate::descriptor::forgets(),
                        "bind holders: a bound slot's stored descriptor is not the one a making gives now (check sample)"
                    );
                });
            } else if word != side.word {
                count_differ(slot.holder, Differ::Word);
            }
        });
    }
}

#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy)]
enum Differ {
    Bytes,
    Word,
    View,
    Gone,
}

#[cfg(feature = "diagnostics")]
fn count_differ(holder: Holder, what: Differ) {
    count(
        match holder {
            Holder::Outside => Count::DifferOutside,
            Holder::Own => Count::DifferOwn,
            _ => Count::DifferDefault,
        },
        1,
    );
    count(
        match what {
            Differ::Bytes => Count::DifferBytes,
            Differ::Word => Count::DifferWord,
            Differ::View => Count::DifferView,
            Differ::Gone => Count::DifferGone,
        },
        1,
    );
}

// ---------------------------------------------------------------------------
// The gap of the census (`re_notes/drawcensus.md` 6.3): own holders' records
// that changed against the makings counted. Every device write of a record
// (`crate::descriptor` `record`, `copy_simple`) bumps a count by the slot's
// address; at each fill an own holder's record is compared with the one its
// last fill saw, and a change is put down to the writer whose count moved.

/// Who wrote a record through our device.
#[derive(Clone, Copy)]
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) enum Writer {
    /// A view made (`Create*View`, placed views).
    Made,
    /// Copied (`CopyDescriptors(Simple)`).
    Copied,
}

#[cfg(feature = "diagnostics")]
const WRITES: usize = 1 << 16;

#[cfg(feature = "diagnostics")]
static DEVICE_WRITES: std::sync::LazyLock<Box<[[AtomicU64; 2]]>> = std::sync::LazyLock::new(|| (0..WRITES).map(|_| [AtomicU64::new(0), AtomicU64::new(0)]).collect());

#[cfg(feature = "diagnostics")]
fn write_slot(handle: u64) -> usize {
    ((handle >> 5).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 48) as usize % WRITES
}

/// A record was written at `handle` through our device (diagnostics, with the
/// check on).
#[cfg(feature = "diagnostics")]
pub(crate) fn device_wrote(handle: u64, by: Writer) {
    if !check() || !WORKING.load(Relaxed) {
        return;
    }
    DEVICE_WRITES[write_slot(handle)][by as usize].fetch_add(1, Relaxed);
}

/// Per own holder: its record pointer and hash, and the device writes counted
/// at that record when its last fill saw it.
#[cfg(feature = "diagnostics")]
static OWN_SEEN: std::sync::LazyLock<Mutex<std::collections::HashMap<u64, (u64, u64, [u64; 2]), std::hash::BuildHasherDefault<crate::host::AddressHash>>>> =
    std::sync::LazyLock::new(Default::default);

#[cfg(feature = "diagnostics")]
fn own_record_seen(holder: u64, field: u64, kind: u32) {
    // SAFETY: the holder's field the filler has just read, and the 32 bytes
    // it points at, which the filler has just copied.
    let (at, record) = unsafe {
        let at = ((holder + field) as *const u64).read();
        if !plausible(at, 4) {
            return;
        }
        (at, (at as *const [u64; 4]).read_unaligned())
    };
    let mut h = 0x9E37_79B9_7F4A_7C15u64;
    for w in record {
        h = (h ^ w).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    }
    let slot = &DEVICE_WRITES[write_slot(at)];
    let writes = [slot[0].load(Relaxed), slot[1].load(Relaxed)];
    let before = OWN_SEEN.lock().unwrap_or_else(|e| e.into_inner()).insert(holder, (at, h, writes));
    let Some((was_at, was_hash, was_writes)) = before else {
        return;
    };
    let compute = kind != 0;
    if was_at == at && was_hash == h {
        count(if compute { Count::OwnSameCompute } else { Count::OwnSameGraphics }, 1);
        return;
    }
    count(if compute { Count::OwnChangedCompute } else { Count::OwnChangedGraphics }, 1);
    count(
        if was_at != at {
            Count::OwnChangedPointer
        } else if writes[0] != was_writes[0] {
            Count::OwnChangedMade
        } else if writes[1] != was_writes[1] {
            Count::OwnChangedCopied
        } else {
            Count::OwnChangedUnseen
        },
        1,
    );
}

// ---------------------------------------------------------------------------
// Counters.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum Count {
    Graphics,
    Compute,
    Slots,
    Runs,
    Incomplete,
    TooLong,
    OutsideSlot,
    OwnSlot,
    DefaultSlot,
    OutsideMade,
    OwnMade,
    DefaultMade,
    RemadeCopiesGone,
    RemadeForgotten,
    NullSlot,
    ConstantSlot,
    DeadView,
    Full,
    Evicted,
    FillCycles,
    MakeCycles,
    Outside,
    OutsideRuns,
    OutsidePatched,
    OutsideDropped,
    Unmarked,
    RecordMade,
    RecordHits,
    HolderDiffers,
    UnnamedView,
    SlotCycles,
    KeepCycles,
    FrontHits,
    PutCycles,
    MarkCycles,
    ReadyCycles,
    // The bind.
    Bound,
    BoundSlots,
    BoundAgain,
    NoRun,
    Stale,
    Short,
    Indexed,
    NotRooted,
    NoBatch,
    NoRoom,
    PlaceMoved,
    NoHeap,
    OldSlots,
    NoRunPast,
    Promoted,
    ReadyAsked,
    ReadySkipped,
    BindCycles,
    // The check.
    CheckCompared,
    CheckStale,
    DifferOutside,
    DifferOwn,
    DifferDefault,
    DifferBytes,
    DifferWord,
    DifferView,
    DifferGone,
    // The census's gap.
    OwnSameGraphics,
    OwnSameCompute,
    OwnChangedGraphics,
    OwnChangedCompute,
    OwnChangedPointer,
    OwnChangedMade,
    OwnChangedCopied,
    OwnChangedUnseen,
    // Stage 2, the second filler's tables by our device's writes; the
    // record cells; the causes of records changed since the fill (check).
    OutsideByDevice,
    OutsideSourceDiffers,
    OutsideMadeInto,
    HolderTail,
    RecordCellStale,
    RecordHere,
    NameCycles,
    StaleNoView,
    StaleRunNotNote,
    StaleDirect,
    StaleNeverDevice,
    StaleElsewhere,
    // A draw's constant buffers taken from the table's run.
    ConstantFromRun,
    ConstantDiffers,
    // Host copies let go between a run's fill and its bind.
    CopiesMoved,
    OutsideRefreshed,
    // The second filler's tables as our device writes them: the lock taken
    // at the device's write, the count of writes a run carries, and the
    // check under the lock.
    OutsideWriteLocks,
    OutsideWriteWaited,
    OutsideWriteWaitCycles,
    OutsideWriteCycles,
    OutsideOtherWaited,
    OutsideOtherWaitCycles,
    OutsideBehind,
    OutsideMadeUp,
    OutsideOlderRun,
    OutsideUnnoted,
    OutsideLockedCompared,
    HookNoteCompared,
    HookNotNote,
    AnswersMoved,
    OutsideSideDiffers,
    OutsideForgotten,
    OutsideForgetCycles,
    // Fills written down (`VICTORY_BIND_LATE`) on the title's threads, their
    // runs made by the binding threads or ahead of them by ours.
    LateWritten,
    LateWriteCycles,
    LateBuilt,
    LateBuildCycles,
    LateAtBind,
    LateAhead,
    LateAheadCycles,
    LateAheadFull,
    LateRaced,
    LateNewer,
    LateRemarked,
}

const COUNTS: usize = Count::LateRemarked as usize + 1;
static SUMS: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

thread_local! {
    /// This thread's counts, added to in place (a copy of the array a count
    /// cost more than the work counted).
    static OWN: std::cell::RefCell<([u64; COUNTS], u32)> = const { std::cell::RefCell::new(([0; COUNTS], 0)) };
}

pub(crate) fn count(what: Count, n: u64) {
    OWN.with(|own| {
        let Ok(mut own) = own.try_borrow_mut() else { return };
        let (sums, laps) = &mut *own;
        sums[what as usize] += n;
        *laps += 1;
        if *laps >= 4096 {
            for (sum, n) in SUMS.iter().zip(sums.iter_mut()) {
                if *n != 0 {
                    sum.fetch_add(std::mem::take(n), Relaxed);
                }
            }
            *laps = 0;
        }
    });
}

pub(crate) fn cycles() -> u64 {
    // SAFETY: every x86-64 processor has it.
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// Counter cycles a millisecond.
fn per_ms() -> f64 {
    static PER: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *PER.get_or_init(|| {
        let (t, c) = (std::time::Instant::now(), cycles());
        std::thread::sleep(std::time::Duration::from_millis(20));
        (cycles().wrapping_sub(c)) as f64 / (t.elapsed().as_secs_f64() * 1000.0)
    })
}

/// Places in use (for the line).
static IN_USE: AtomicUsize = AtomicUsize::new(0);

/// Descriptors the store made since the start.
static MADE: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
pub(crate) fn made_count() -> u64 {
    MADE.load(Relaxed)
}

/// With the frame line: per frame over `frames`.
pub(crate) fn line(frames: f64) {
    if !wanted() || frames <= 0.0 {
        return;
    }
    OWN.with(|own| {
        if let Ok(mut own) = own.try_borrow_mut() {
            for (sum, n) in SUMS.iter().zip(own.0.iter_mut()) {
                sum.fetch_add(std::mem::take(n), Relaxed);
            }
            own.1 = 0;
        }
    });
    let n: Vec<f64> = SUMS.iter().map(|s| s.swap(0, Relaxed) as f64 / frames).collect();
    let c = |w: Count| n[w as usize];
    // How often every entry had to be looked at again: host copies let go,
    // views of released resources.
    static LAST: [AtomicU64; 4] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
    let moved = [crate::host::copies_gone(), crate::descriptor::forgets(), crate::cardonly::promotions(), crate::shadow::answers_moved()];
    let moves: Vec<f64> = moved.iter().zip(&LAST).map(|(&now, last)| now.saturating_sub(last.swap(now, Relaxed)) as f64 / frames).collect();
    if let Some(store) = store() {
        let free = store.free.lock().unwrap_or_else(|e| e.into_inner()).len();
        IN_USE.store((store.next.load(Relaxed).min(store.places) as usize).saturating_sub(free), Relaxed);
    }
    tracing::info!(
        "bind holders per frame (VICTORY_BIND_HOLDERS now {}; from holders {}, no compare {}, outside {}, at record {}, unmark {}): \
         stage 2: {:.0} tables of the second filler ({:.0} runs kept, {:.0} slots made anew where our device copied a record into one, {:.0} runs dropped so), by record address {:.0} answered by the thread's cell {:.0} asked of the store {:.0} cells not their record's words (check), {:.0} slots taken out of port 2's marks, check: {:.0} holder records not the table's, {:.0} slots no entry names holding a view; \
         fill: {:.0} tables ({:.0} for dispatches), {:.0} runs kept with {:.0} slots, {:.0} not kept ({:.0} too long); \
         slots: {:.0} outside holders, {:.0} own, {:.0} default records, {:.0} no view, {:.0} constant buffers, {:.0} of views let go; \
         made: {:.0} for outside holders, {:.0} own, {:.0} defaults, again {:.0} (copies gone) {:.0} (views released); store full {:.0}, evicted {:.0}, places in use {}; host copies let go {:.2}, releases of viewed resources {:.2}, copies gone to the card {:.2}; \
         {:.3} ms of the title's threads in the fill ({:.3} of it making descriptors, {:.3} finding what the slots show with the making, {:.3} keeping runs; {:.0} answers from the thread's front); \
         bind: {:.0} tables bound by a run with {:.0} slots ({:.0} of them a run the list had copied already), {:.0} without a run (given from outside the fill, or bound past a fill's start), {:.0} records changed since the fill, {:.0} buffer copies gone to the card since, \
         {:.0} reading past the run, {:.0} picking by index, {:.0} not rooted, {:.0} heap with raw twins, {:.0} no dynamic room, {:.0} not in a view heap, {:.0} entries of tables gone the old way, {:.0} without a run lying past a run's start (check), {:.0} a place made again; \
         readiness {:.0} entries, {:.0} skipped as known; {:.3} ms of the list threads in the run binds ({:.3} copying, {:.3} marking the title's slots, {:.3} readiness); \
         check: {:.0} compared, {:.0} stale records, differ: {:.0} outside {:.0} own {:.0} default ({:.0} bytes, {:.0} words, {:.0} views, {:.0} gone); \
         own holders at the fill: same {:.0} graphics {:.0} compute, changed {:.0} graphics {:.0} compute: record moved {:.0}, made by our device {:.0}, copied by our device {:.0}, no device write seen {:.0}; \
         our device's writes: {:.0} slots of the second filler's tables taken from them ({:.0} copied from another record than the layout's holder has, {:.0} views made in a slot itself), check: {:.0} records differing only past their words; {:.3} ms of the fill naming slots, {:.0} records asked of the store taken as this thread's device call wrote them (not read); \
         records changed since the fill by cause (check), slots: {:.0} neither a view, {:.0} the run's slot not our device's note at the run's count of writes, {:.0} the table's record not our device's note under the table's lock (a writer outside our device), {:.0} never written by our device, {:.0} in no table of the second filler; {:.0} constant buffers of draws taken from the table's run (not read in the table), {:.0} of them not the table's now (check; taken from the table); host copies let go between a run's fill and its bind (VICTORY_BIND_GONE now {}): {:.0} tables gone the old way for it, {:.0} runs of the second filler's tables made up again from our device's writes",
        if used() { "on" } else { "off" },
        if from_holders() { "on" } else { "off" },
        if no_compare() { "on" } else { "off" },
        if outside_on() { "on" } else { "off" },
        if at_record() { "on" } else { "off" },
        if unmark_on() { "on" } else { "off" },
        c(Count::Outside),
        c(Count::OutsideRuns),
        c(Count::OutsidePatched),
        c(Count::OutsideDropped),
        c(Count::RecordHits),
        c(Count::RecordMade),
        c(Count::RecordCellStale),
        c(Count::Unmarked),
        c(Count::HolderDiffers),
        c(Count::UnnamedView),
        c(Count::Graphics) + c(Count::Compute),
        c(Count::Compute),
        c(Count::Runs),
        c(Count::Slots),
        c(Count::Incomplete),
        c(Count::TooLong),
        c(Count::OutsideSlot),
        c(Count::OwnSlot),
        c(Count::DefaultSlot),
        c(Count::NullSlot),
        c(Count::ConstantSlot),
        c(Count::DeadView),
        c(Count::OutsideMade),
        c(Count::OwnMade),
        c(Count::DefaultMade),
        c(Count::RemadeCopiesGone),
        c(Count::RemadeForgotten),
        c(Count::Full),
        c(Count::Evicted),
        IN_USE.load(Relaxed),
        moves[0],
        moves[1],
        moves[2],
        c(Count::FillCycles) / per_ms(),
        c(Count::MakeCycles) / per_ms(),
        c(Count::SlotCycles) / per_ms(),
        c(Count::KeepCycles) / per_ms(),
        c(Count::FrontHits),
        c(Count::Bound),
        c(Count::BoundSlots),
        c(Count::BoundAgain),
        c(Count::NoRun),
        c(Count::Stale),
        c(Count::Promoted),
        c(Count::Short),
        c(Count::Indexed),
        c(Count::NotRooted),
        c(Count::NoBatch),
        c(Count::NoRoom),
        c(Count::NoHeap),
        c(Count::OldSlots),
        c(Count::NoRunPast),
        c(Count::PlaceMoved),
        c(Count::ReadyAsked),
        c(Count::ReadySkipped),
        c(Count::BindCycles) / per_ms(),
        c(Count::PutCycles) / per_ms(),
        c(Count::MarkCycles) / per_ms(),
        c(Count::ReadyCycles) / per_ms(),
        c(Count::CheckCompared),
        c(Count::CheckStale),
        c(Count::DifferOutside),
        c(Count::DifferOwn),
        c(Count::DifferDefault),
        c(Count::DifferBytes),
        c(Count::DifferWord),
        c(Count::DifferView),
        c(Count::DifferGone),
        c(Count::OwnSameGraphics),
        c(Count::OwnSameCompute),
        c(Count::OwnChangedGraphics),
        c(Count::OwnChangedCompute),
        c(Count::OwnChangedPointer),
        c(Count::OwnChangedMade),
        c(Count::OwnChangedCopied),
        c(Count::OwnChangedUnseen),
        c(Count::OutsideByDevice),
        c(Count::OutsideSourceDiffers),
        c(Count::OutsideMadeInto),
        c(Count::HolderTail),
        c(Count::NameCycles) / per_ms(),
        c(Count::RecordHere),
        c(Count::StaleNoView),
        c(Count::StaleRunNotNote),
        c(Count::StaleDirect),
        c(Count::StaleNeverDevice),
        c(Count::StaleElsewhere),
        c(Count::ConstantFromRun),
        c(Count::ConstantDiffers),
        if gone_on() { "on" } else { "off" },
        c(Count::CopiesMoved),
        c(Count::OutsideRefreshed),
    );
    tracing::info!(
        "bind holders, the second filler's tables as our device writes them, per frame: the tables' lock taken by {:.0} writes of our device, {:.0} of them waited for it ({:.4} ms waited; {:.4} ms in those writes with their store and note), {:.0} other takes waited ({:.4} ms); {:.0} binds found the table written since their run was taken, {:.0} runs made up again from the notes for it, {:.0} runs not kept over one taken later, {:.0} fills that kept no run for a named slot not noted yet; check under the lock: {:.0} noted slots compared at the fills' hooks, {:.0} of them not the note (a writer outside our device), {:.0} slots compared at binds; {:.2} times a buffer object came over memory another has a copy of or went from it, {:.0} binds whose run was taken before that (VICTORY_BIND_ANSWERS now {}); the side store: {:.0} tables without a run for a noted slot that is not its record, {:.0} tables whose notes went with a pool block taken again ({:.4} ms in the takes' look for them among {} tables known)",
        c(Count::OutsideWriteLocks),
        c(Count::OutsideWriteWaited),
        c(Count::OutsideWriteWaitCycles) / per_ms(),
        c(Count::OutsideWriteCycles) / per_ms(),
        c(Count::OutsideOtherWaited),
        c(Count::OutsideOtherWaitCycles) / per_ms(),
        c(Count::OutsideBehind),
        c(Count::OutsideMadeUp),
        c(Count::OutsideOlderRun),
        c(Count::OutsideUnnoted),
        c(Count::HookNoteCompared),
        c(Count::HookNotNote),
        c(Count::OutsideLockedCompared),
        moves[3],
        c(Count::AnswersMoved),
        if answers_on() { "on" } else { "off" },
        c(Count::OutsideSideDiffers),
        c(Count::OutsideForgotten),
        c(Count::OutsideForgetCycles) / per_ms(),
        outside_tables(),
    );
    let per = |cycles: Count, n: Count| if c(n) > 0.0 { c(cycles) / per_ms() * 1000.0 / c(n) } else { 0.0 };
    tracing::info!(
        "bind holders, fills written down (VICTORY_BIND_LATE now {}, VICTORY_BIND_AHEAD now {}), per frame: {:.0} fills written down by the title's threads in {:.4} ms ({:.3} us a fill); {:.0} runs made of them in {:.3} ms ({:.2} us a run), {:.0} of those by our threads ahead of the binds in {:.3} ms, {:.0} asked for by a bind before anyone had made them; {:.0} made twice at once (one dropped), {:.0} not put at the table (filled again meanwhile), {:.0} fills not handed ahead (queue full), {:.0} slots marked again for a run that could not be made",
        if late() { "on" } else { "off" },
        if ahead() { "on" } else { "off" },
        c(Count::LateWritten),
        c(Count::LateWriteCycles) / per_ms(),
        per(Count::LateWriteCycles, Count::LateWritten),
        c(Count::LateBuilt),
        c(Count::LateBuildCycles) / per_ms(),
        per(Count::LateBuildCycles, Count::LateBuilt),
        c(Count::LateAhead),
        c(Count::LateAheadCycles) / per_ms(),
        c(Count::LateAtBind),
        c(Count::LateRaced),
        c(Count::LateNewer),
        c(Count::LateAheadFull),
        c(Count::LateRemarked),
    );
    #[cfg(feature = "diagnostics")]
    stale_line(frames);
    #[cfg(feature = "diagnostics")]
    fill_threads_line(frames);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The side store's bytes against a note: a copy's 32 bytes, a made
    /// view's three words (the slot's other bytes are not the note's).
    #[test]
    fn a_note_is_held_against_the_side_stores_bytes() {
        let record = [0x1111_2222_4549_5676u64, 0x3333_4444_0000_0007, 5, 6];
        let bytes = |r: &[u64; 4]| r.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        let copied = Last::Copied(0x1000, record);
        assert!(side_holds(None, &copied), "no side store: nothing to hold against");
        assert!(side_holds(Some(&bytes(&record)), &copied));
        let mut other = record;
        other[3] = 7;
        assert!(!side_holds(Some(&bytes(&other)), &copied), "a copy's every byte is the note's");
        assert!(side_holds(Some(&bytes(&other)), &Last::Nothing));
        // A made view: its three words; what lies behind them is the slot's of before.
        let words = [crate::descriptor::VIEW_TAG, 9, 3];
        let made = Last::Made(words, View::Sampler([0; 13]));
        let mut slot = made_record(words);
        slot[2] = 0xdead;
        assert!(side_holds(Some(&bytes(&slot)), &made));
        slot[1] = 4;
        assert!(!side_holds(Some(&bytes(&slot)), &made));
    }

    /// A pool block taken again: the notes of a table in it go, its count
    /// moves, and a run of before is behind; a block elsewhere changes nothing.
    #[test]
    fn a_block_taken_again_drops_the_notes_of_a_table_in_it() {
        TEST_FROM_HOLDERS.set(true);
        // (Eight slots of the test's own: the table is the first four, the
        // block behind it the rest, where no other test's table can lie.)
        let at = table_of(8);
        let known = outside_known(at, 4);
        for k in 0..4u64 {
            assert!(copy_noted(at + k * 32, 0x9000 + k * 32, [k + 1, 2, 3, 4], |_| {}));
        }
        let seen = known.writes.load(Acquire);
        let run = Run { table: at, frame: crate::frame::current(), cards: 0, gone: 0, answers: 0, constants: false, slots: Vec::new(), outside: Some((known.clone(), seen)) };
        forgotten(at + 4 * 32, 4 * 32);
        assert_eq!(known.writes.load(Acquire), seen, "a block behind the table");
        assert!(!run.behind());
        forgotten(at + 32, 64);
        assert_eq!(known.writes.load(Acquire), seen + 1);
        assert!(run.behind());
        let slots = known.slots.lock().expect("the notes");
        assert!(matches!(slots[0].last, Last::Copied(..)) && matches!(slots[3].last, Last::Copied(..)));
        assert!(matches!(slots[1].last, Last::Nothing) && matches!(slots[2].last, Last::Nothing));
        drop(slots);
        TEST_FROM_HOLDERS.set(false);
    }

    #[test]
    fn counts_fit_their_table() {
        assert_eq!(COUNTS, Count::LateRemarked as usize + 1);
    }

    /// A block's take looks only at the tables that can reach the block: one
    /// that begins in front of it and reaches into it is found, whatever
    /// other tables are known in front of both.
    #[test]
    fn a_block_taken_again_finds_a_table_that_begins_in_front_of_it() {
        TEST_FROM_HOLDERS.set(true);
        // (One allocation: a short table, a long one behind it, the block in
        // the long one's last slots.)
        let at = table_of(64);
        let short = outside_known(at, 2);
        let long = outside_known(at + 8 * 32, 48);
        assert!(copy_noted(at, 0x9000, [1, 2, 3, 4], |_| {}));
        assert!(copy_noted(at + (8 + 47) * 32, 0x9020, [5, 6, 7, 8], |_| {}));
        let (short_seen, long_seen) = (short.writes.load(Acquire), long.writes.load(Acquire));
        forgotten(at + (8 + 40) * 32, 16 * 32);
        assert_eq!(short.writes.load(Acquire), short_seen, "the short table ends in front of the block");
        assert_eq!(long.writes.load(Acquire), long_seen + 1, "the long one reaches into it");
        assert!(matches!(long.slots.lock().expect("the notes")[47].last, Last::Nothing));
        assert!(matches!(short.slots.lock().expect("the notes")[0].last, Last::Copied(..)));
        TEST_FROM_HOLDERS.set(false);
    }

    /// A table of `n` slots in memory of the test's own (never freed: the
    /// list of known tables keeps its address).
    fn table_of(n: usize) -> u64 {
        Box::leak(vec![[0u64; 4]; n].into_boxed_slice()).as_ptr() as u64
    }

    #[test]
    fn several_threads_writing_one_table_leave_what_was_noted_last() {
        TEST_FROM_HOLDERS.set(true);
        let at = table_of(4);
        let known = outside_known(at, 4);
        let threads: Vec<_> = (1..=4u64)
            .map(|seed| {
                std::thread::spawn(move || {
                    TEST_FROM_HOLDERS.set(true);
                    let source = table_of(1);
                    for i in 0..20_000u64 {
                        let record = [seed << 32 | i, i, seed, !i];
                        let slot = at + (i % 4) * 32;
                        // SAFETY: the test's own memory, written under the table's lock.
                        assert!(copy_noted(slot, source, record, |r| unsafe { (slot as *mut [u64; 4]).write_volatile(*r) }));
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().expect("a writer");
        }
        let slots = known.slots.lock().expect("the notes");
        for k in 0..4usize {
            // SAFETY: the test's own memory.
            let there = unsafe { ((at + k as u64 * 32) as *const [u64; 4]).read() };
            assert!(matches!(&slots[k].last, Last::Copied(_, record) if *record == there), "slot {k}");
        }
        // (Every write stored other bytes than the slot held.)
        assert_eq!(known.writes.load(Acquire), 80_000);
    }

    #[test]
    fn a_table_s_count_moves_only_when_a_slot_holds_something_else() {
        TEST_FROM_HOLDERS.set(true);
        let at = table_of(3);
        let known = outside_known(at, 2);
        let (a, b) = (table_of(1), table_of(1));
        // SAFETY: the test's own memory.
        let put = |slot: u64| move |r: &[u64; 4]| unsafe { (slot as *mut [u64; 4]).write(*r) };
        assert!(copy_noted(at, a, [1, 2, 3, 4], put(at)));
        assert_eq!(known.writes.load(Acquire), 1);
        // The same bytes again, from the same record and from another: no move.
        assert!(copy_noted(at, a, [1, 2, 3, 4], put(at)));
        assert!(copy_noted(at, b, [1, 2, 3, 4], put(at)));
        assert_eq!(known.writes.load(Acquire), 1);
        assert!(matches!(&known.slots.lock().expect("the notes")[0].last, Last::Copied(src, _) if *src == b));
        // Other bytes: one move.
        assert!(copy_noted(at + 32, a, [5, 6, 7, 8], put(at + 32)));
        assert_eq!(known.writes.load(Acquire), 2);
        // A slot past the table as it is known: not noted, nothing done.
        assert!(!copy_noted(at + 64, a, [5, 6, 7, 8], |_| panic!("stored past the table")));
        // The table known longer is the same table: its notes and its count stay.
        let longer = outside_known(at, 3);
        assert!(Arc::ptr_eq(&known, &longer));
        assert_eq!(known.writes.load(Acquire), 2);
        assert!(copy_noted(at + 64, a, [5, 6, 7, 8], put(at + 64)));
        assert_eq!(known.writes.load(Acquire), 3);
        assert!(matches!(&known.slots.lock().expect("the notes")[1].last, Last::Copied(_, record) if *record == [5, 6, 7, 8]));
    }

    #[test]
    fn a_run_is_kept_only_over_one_taken_at_a_lower_count() {
        TEST_FROM_HOLDERS.set(true);
        let at = table_of(1);
        let known = outside_known(at, 1);
        let frame = crate::frame::current();
        let run = |seen: u64| Run { table: at, frame, cards: 0, gone: 0, answers: 0, constants: false, slots: Vec::new(), outside: Some((known.clone(), seen)) };
        let first = keep_run(run(5));
        let older = keep_run(run(3));
        assert!(Arc::ptr_eq(&first, &older));
        assert!(Arc::ptr_eq(&kept_run(at).expect("the run"), &first));
        let later = keep_run(run(7));
        assert!(!Arc::ptr_eq(&later, &first));
        assert!(Arc::ptr_eq(&kept_run(at).expect("the run"), &later));
    }

    fn named_at(holder: u64, own: bool, record: u64) -> Named {
        let mut slot = Named::default();
        (slot.named, slot.holder, slot.own, slot.record) = (true, holder, own, record);
        slot
    }

    fn written_at(table: u64, frame: u64) -> Arc<Written> {
        Arc::new(Written { table, frame, kind: 0, from_holders: true, unmarked: false, named: Box::new([Named::default(); 2]), records: Box::new([[0; 4]; 2]), run: std::sync::OnceLock::new() })
    }

    /// A fill written down stands at its table until its run is made; the
    /// run takes its place; a newer fill of the table is not replaced by the
    /// run of the one before it.
    #[test]
    fn a_run_made_of_a_fill_written_down_takes_its_place_unless_the_table_was_filled_again() {
        let at = table_of(2);
        let frame = crate::frame::current();
        let run = || Arc::new(Run { table: at, frame, cards: 0, gone: 0, answers: 0, constants: false, slots: Vec::new(), outside: None });
        let first = written_at(at, frame);
        keep_written(first.clone());
        assert!(matches!(kept_at(at), Some(Kept::Written(w)) if Arc::ptr_eq(&w, &first)), "the fill written down");
        let made = run();
        keep_built(&made, &first);
        assert!(matches!(kept_at(at), Some(Kept::Run(r)) if Arc::ptr_eq(&r, &made)), "the run in the fill's place");
        // Filled again (written down), then the run of the first fill comes late.
        let second = written_at(at, frame);
        keep_written(second.clone());
        keep_built(&run(), &first);
        assert!(matches!(kept_at(at), Some(Kept::Written(w)) if Arc::ptr_eq(&w, &second)), "the newer fill stays");
        // A fill at the hook over a fill written down: its run stands there.
        let hooked = keep_run(Run { table: at, frame, cards: 0, gone: 0, answers: 0, constants: false, slots: Vec::new(), outside: None });
        assert!(matches!(kept_at(at), Some(Kept::Run(r)) if Arc::ptr_eq(&r, &hooked)));
    }

    /// What a fill written down keeps of a record: the bytes as they stand
    /// when it is written down, from this thread's device call if that wrote
    /// them last, else read.
    #[test]
    fn a_record_is_taken_as_it_stands_at_the_fill() {
        let at = table_of(1);
        // SAFETY: the test's own memory.
        unsafe { (at as *mut [u64; 4]).write([0x1111, 0x2222, 0x3333, 0x4444]) };
        assert_eq!(record_now(at), [0x1111, 0x2222, 0x3333, 0x4444], "read where it lies");
        let words = [crate::descriptor::VIEW_TAG, 7, 9];
        record_made(at, words);
        assert_eq!(record_now(at), made_record(words), "as this thread's device call wrote it");
        // Written by another call since (the address's count moved): read again.
        record_changed(at);
        assert_eq!(record_now(at), [0x1111, 0x2222, 0x3333, 0x4444]);
    }

    /// A fill written down keeps the holders and the records of its moment,
    /// and is what stands at the table.
    #[test]
    fn a_fill_written_down_keeps_what_the_filler_copied() {
        let records = table_of(3);
        let table = table_of(3);
        for k in 0..3u64 {
            // SAFETY: the test's own memory.
            unsafe { ((records + k * 32) as *mut [u64; 4]).write([k + 1, 10 + k, 20 + k, 30 + k]) };
        }
        let named = [named_at(0x7ff0_1000_0000, false, records), Named::default(), named_at(0x7ff0_1000_0060, true, records + 64)];
        write_down(table, 0, true, &named, crate::frame::current(), cycles());
        // (Written again where the holder has it, after the fill.)
        // SAFETY: the test's own memory.
        unsafe { (records as *mut [u64; 4]).write([99, 99, 99, 99]) };
        let Some(Kept::Written(written)) = kept_at(table) else { panic!("the fill written down") };
        assert_eq!(written.records[..], [[1, 10, 20, 30], [0; 4], [3, 12, 22, 32]]);
        assert_eq!(written.named.len(), 3);
        assert!(written.named[0].named && !written.named[1].named && written.named[2].own);
        assert!(written.run.get().is_none());
    }

    /// Timing, not a test of behaviour (`--ignored --nocapture`): what a fill
    /// written down costs the thread that writes it, with five threads
    /// writing at once (tables of 7 slots at addresses of their own, each
    /// filled again every 512 fills, as frame memory comes again; a frame
    /// every 1,200 fills of a thread, so that old fills age out as they do).
    #[test]
    #[ignore]
    fn bench_fills_written_down_by_five_threads() {
        const FILLS: u64 = 400_000;
        let threads: Vec<_> = (0..5u64)
            .map(|seed| {
                std::thread::spawn(move || {
                    let records = table_of(7);
                    let mut named = [Named::default(); 7];
                    for (k, slot) in named.iter_mut().enumerate() {
                        *slot = named_at(0x7ff0_0000_0000 + seed * 0x10_0000 + k as u64 * 0x60, k % 2 == 0, records + k as u64 * 32);
                    }
                    let frame = crate::frame::current();
                    let began = std::time::Instant::now();
                    for i in 0..FILLS {
                        let table = 0x6000_0000_0000 + seed * 0x1000_0000 + (i % 512) * 7 * 32;
                        write_down(table, 0, true, &named, frame + i / 1200, cycles());
                    }
                    began.elapsed().as_nanos() as f64 / FILLS as f64
                })
            })
            .collect();
        let each: Vec<f64> = threads.into_iter().map(|t| t.join().expect("a writer")).collect();
        println!("a fill of 7 slots written down, five threads at once: {:.0} ns a fill (by thread: {:?})", each.iter().sum::<f64>() / each.len() as f64, each.iter().map(|ns| ns.round()).collect::<Vec<_>>());
        let records = table_of(7);
        let mut named = [Named::default(); 7];
        for (k, slot) in named.iter_mut().enumerate() {
            *slot = named_at(0x7ff8_0000_0000 + k as u64 * 0x60, false, records + k as u64 * 32);
        }
        let frame = crate::frame::current();
        let began = std::time::Instant::now();
        for i in 0..FILLS {
            write_down(0x6800_0000_0000 + (i % 512) * 7 * 32, 0, true, &named, frame + i / 1200, cycles());
        }
        println!("one thread alone: {:.0} ns a fill", began.elapsed().as_nanos() as f64 / FILLS as f64);
    }

    #[test]
    fn a_run_is_behind_once_our_device_writes_something_else() {
        TEST_FROM_HOLDERS.set(true);
        let at = table_of(1);
        let known = outside_known(at, 1);
        let source = table_of(1);
        // SAFETY: the test's own memory.
        let put = |r: &[u64; 4]| unsafe { (at as *mut [u64; 4]).write(*r) };
        assert!(copy_noted(at, source, [1, 0, 0, 0], put));
        let run = Run { table: at, frame: crate::frame::current(), cards: 0, gone: 0, answers: 0, constants: false, slots: Vec::new(), outside: Some((known.clone(), known.writes.load(Acquire))) };
        assert!(!run.behind());
        assert!(copy_noted(at, source, [1, 0, 0, 0], put));
        assert!(!run.behind());
        assert!(copy_noted(at, source, [2, 0, 0, 0], put));
        assert!(run.behind());
    }

    #[test]
    fn a_key_lands_in_one_front_slot_and_keys_spread() {
        let a: Key = (0x1000, [1, 2, 3, 4]);
        let b: Key = (0x1000, [1, 2, 3, 5]);
        assert_eq!(front_slot(&a), front_slot(&a));
        let slots: std::collections::HashSet<usize> = (0..1000u64).map(|i| front_slot(&(0x2000 + i * 0x60, [i, 0, 0, 0]))).collect();
        assert!(slots.len() > 800, "{}", slots.len());
        let _ = b;
    }

    #[test]
    fn holders_of_one_address_share_a_stripe() {
        // (Own holders' earlier records are found in the stripe of the holder.)
        let h = 0x7ff6_1234_5660u64;
        let s = |h: u64| (h.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as usize % STRIPES;
        assert_eq!(s(h), s(h));
        let spread: std::collections::HashSet<usize> = (0..4096u64).map(|i| s(h + i * 0x60)).collect();
        assert!(spread.len() > 200, "{}", spread.len());
    }
}
