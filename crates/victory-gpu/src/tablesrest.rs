//! The tables stage A2 (`crate::tablesfill`) leaves on the old path by
//! construction, given the same treatment (`VICTORY_TABLES_REST`, off by
//! default; needs `VICTORY_TABLES_AT_FILL` in use; design, readings and
//! figures in `re_notes/tablesrest.md`).
//!
//! `VICTORY_TABLES_REST=1` (or `all`) takes every part; a list of
//! `outside`, `samplers`, `picked`, `pool` takes those:
//!
//! - **outside**: the tables given from outside (`title+0x4fa8620` binds
//!   `[object+0x10]`; filled once a frame by `+0x4fd29e0`, about 170 a
//!   frame). Read: their memory is one range of the main view heap taken at
//!   set-up (`+0x1a0ddb0` sums the 62 ids' layouts, twice for the two
//!   buffers; `+0x5cabe50` takes it from the heap's own linear allocator and
//!   keeps its start at `[image+0x75e7c20]` and its end at `[image+0x75e7c28]`);
//!   each of the 124 objects takes its table there once (`+0x156c1c0`) and
//!   keeps it for the program's life (let go only at `+0x25e0a00`). Every
//!   slot write into them is our device's (`CopyDescriptorsSimple`, or a view
//!   made in the slot), because the device object's byte `+0x18` is set
//!   (read in the fillers; no writer outside our device in `bindholders.md`
//!   10.18, measured). So the host slot is written where our device writes
//!   the title's: one descriptor copy from the view's place
//!   (`HostHeap::fill_slot`, A2's), a note per slot; a draw that binds such
//!   a table binds the title's offset when every slot it reads has the note.
//! - **samplers**: tables of the title's sampler heap. Read: one
//!   shader-visible sampler heap of 128 slots (`+0x2478440` calls
//!   `+0x5a54700(&image+0x75e73c0, type 1, 0x80, visible)`), taken whole at
//!   start; samplers come from a cache (`+0x12b9340`: a hash of the 0x24-byte
//!   state, a counter that only grows) and each is written once into its own
//!   slot (`+0x12b96b0` -> `+0x12b9800`: our device's console sampler, then
//!   `+0x4ecc830`'s copy into the visible heap). Our device makes a sampler's
//!   host descriptor at the write (samplers are never left for a draw,
//!   `HostHeap::mirror`), into a host heap of 2,048 that mirrors the title's
//!   128 slot for slot (2,048 is the most a shader-visible sampler heap holds
//!   on every tier: Microsoft Learn, "Hardware Tiers", invariable limits). So
//!   a sampler table is bound at the title's offset with nothing made, read
//!   or hashed.
//! - **picked**: a shader that picks a slot of its table by an index it
//!   computes from a root constant (`TableGroup::indexed`): the index is
//!   computed at the bind as the fresh path does, and the slot it picks must
//!   carry the same note as the table's other slots.
//! - **pool**: renderer port 2's fallback (`crate::descriptor::sync_heaps`)
//!   no longer guards the pool's part of the view heap: with tables at the
//!   fill each ring table is written at the fill or made by the draw that
//!   binds it on the old path, and run 6's fallback found no record in the
//!   pool that no store told of over the whole film (its 39 lay in slots 11
//!   to 337,269, below the pool at 360,448). The rest of the heap stays
//!   guarded (counted on the line).
//!
//! Every table that cannot take its path goes the old way, counted by reason
//! here and on the port line (`fell_outside`, `fell_samplers`, `fell_index`,
//! all also in `tables_fell_back`).

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use crate::tablesfill::{OUTSIDE as OUTSIDE_SERIAL, Slot, note_parts};

/// The parts of [`asked`].
pub(crate) const OUTSIDE: u32 = 1;
pub(crate) const SAMPLERS: u32 = 2;
pub(crate) const PICKED: u32 = 4;
pub(crate) const POOL: u32 = 8;
const ALL: u32 = OUTSIDE | SAMPLERS | PICKED | POOL;

/// The parts a value of `VICTORY_TABLES_REST` names (pure): `1`, `on`,
/// `all` every part; else a list of part names; anything else nothing.
pub(crate) fn parts_of(value: &str) -> u32 {
    let v = value.trim();
    if v.is_empty() || v == "0" {
        return 0;
    }
    if ["1", "on", "all", "true", "yes"].contains(&v.to_ascii_lowercase().as_str()) {
        return ALL;
    }
    v.split([',', '+']).fold(0, |parts, name| {
        parts
            | match name.trim() {
                "outside" => OUTSIDE,
                "samplers" => SAMPLERS,
                "picked" => PICKED,
                "pool" => POOL,
                _ => 0,
            }
    })
}

/// The parts asked for at start.
pub(crate) fn asked() -> u32 {
    static PARTS: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *PARTS.get_or_init(|| {
        let parts = std::env::var("VICTORY_TABLES_REST").map(|v| parts_of(&v)).unwrap_or(0);
        if parts != 0 {
            tracing::info!(
                outside = parts & OUTSIDE != 0,
                samplers = parts & SAMPLERS != 0,
                picked = parts & PICKED != 0,
                pool = parts & POOL != 0,
                "tables rest: the parts asked for (VICTORY_TABLES_REST; they act only while VICTORY_TABLES_AT_FILL is in use)"
            );
        }
        parts
    })
}

/// Whether `part` acts now: asked for, and tables at the fill in use.
pub(crate) fn on(part: u32) -> bool {
    asked() & part != 0 && crate::tablesfill::used()
}

// ---------------------------------------------------------------------------
// The outside tables' range.

/// `+0x5cabe50`, game_scarlett_master.exe 1.0.2.1: it takes the outside
/// tables' range from the view heap's linear allocator and stores its start
/// (`mov [rip+0x193bd92], rax` at `+0x5cabe87`: `[image+0x75e7c20]`) and its
/// end (`mov [rip+0x193bd7d], rsi` at `+0x5cabea4`: `[image+0x75e7c28]`).
/// Compared whole in the mapped image before either global is read.
pub(crate) const SPAN_CODE: usize = 0x5cab_e50;
pub(crate) const SPAN_CODE_BYTES: [u8; 105] = [
    0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x48, 0x8b, 0x05, 0x1b, 0xb5, 0x93, 0x01, 0x48, 0x89, 0xce, 0x48, 0x8d, 0x7c, 0x24, 0x20,
    0x48, 0x8d, 0x0d, 0x0c, 0xb5, 0x93, 0x01, 0x41, 0xb9, 0x80, 0x00, 0x00, 0x00, 0x48, 0x89, 0xfa, 0x49, 0x89, 0xf0, 0x48, 0x89,
    0x05, 0x99, 0xbd, 0x93, 0x01, 0xe8, 0x9c, 0x03, 0x8c, 0xfb, 0x48, 0x8b, 0x07, 0x48, 0x89, 0x05, 0x92, 0xbd, 0x93, 0x01, 0x48,
    0x8b, 0x05, 0x8b, 0xbd, 0x93, 0x01, 0x48, 0x8b, 0x0d, 0x7c, 0xbd, 0x93, 0x01, 0x48, 0x0f, 0xaf, 0x71, 0x30, 0x48, 0x01, 0xc6,
    0x48, 0x89, 0x35, 0x7d, 0xbd, 0x93, 0x01, 0x48, 0x8b, 0x05, 0x6e, 0xbd, 0x93, 0x01, 0x48, 0x83, 0xc4, 0x28, 0x5f, 0x5e, 0xc3,
];
const SPAN_START: usize = 0x75e_7c20;
const SPAN_END: usize = 0x75e_7c28;
/// The most slots the range may have: 62 ids, two buffers, a table of 1,024
/// slots at the most (`crate::tablesfill`'s bound) would be 126,976; the
/// title's largest layout seen is 185 slots.
const SPAN_MOST: u64 = 1 << 17;

/// The range's start and end as slots of a heap at `heap` (pure): on slots,
/// in order, inside the heap's slots below the pool, and not implausibly
/// long. `pool` is the pool's first slot.
pub(crate) fn span_slots(start: u64, end: u64, heap: u64, pool: u32) -> Option<(u32, u32)> {
    if start == 0 || end <= start || start < heap || (start - heap) % 32 != 0 || (end - start) % 32 != 0 {
        return None;
    }
    let (first, last) = ((start - heap) / 32, (end - heap) / 32);
    (last <= u64::from(pool) && last - first <= SPAN_MOST).then_some((first as u32, last as u32))
}

/// 0: not known yet; 1: known ([`SPAN`]); 2: refused for good.
static SPAN_STATE: AtomicU32 = AtomicU32::new(0);
static SPAN: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// The outside tables' range of handles, once the title has set it and it was
/// found plausible; `None` until then (and for good if it was not).
pub(crate) fn span() -> Option<(u64, u64)> {
    match SPAN_STATE.load(Relaxed) {
        1 => return Some((SPAN[0].load(Relaxed), SPAN[1].load(Relaxed))),
        2 => return None,
        _ => {}
    }
    let base = crate::tablesfill::image_base();
    if base == 0 {
        return None;
    }
    static CODE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let code = *CODE.get_or_init(|| {
        // SAFETY: the mapped image's code, read only.
        let found = unsafe { std::slice::from_raw_parts((base + SPAN_CODE) as *const u8, SPAN_CODE_BYTES.len()) };
        let same = found == SPAN_CODE_BYTES;
        if !same {
            tracing::warn!("tables rest: the code that keeps the outside tables' range (title+0x5cabe50) is not this build's; outside tables go the old way");
        }
        same
    });
    if !code {
        SPAN_STATE.store(2, Relaxed);
        return None;
    }
    // SAFETY: two qwords of the mapped image's data (written once by
    // `+0x5cabe50` at set-up).
    let (start, end) = unsafe { (((base + SPAN_START) as *const u64).read_volatile(), ((base + SPAN_END) as *const u64).read_volatile()) };
    if start == 0 || end == 0 {
        return None;
    }
    let notes = crate::tablesfill::notes()?;
    let pool = crate::tablesfill::pool_first_slot()?;
    match span_slots(start, end, notes.start, pool) {
        Some((first, last)) => {
            SPAN[0].store(start, Relaxed);
            SPAN[1].store(end, Relaxed);
            SPAN_STATE.store(1, Relaxed);
            tracing::info!(
                first_slot = first,
                end_slot = last,
                slots = last - first,
                pool_first_slot = pool,
                "tables rest: the tables given from outside lie in the title's slots {first} to {last} (title+0x5cabe50's range); written where our device copies into them"
            );
            Some((start, end))
        }
        None => {
            SPAN_STATE.store(2, Relaxed);
            tracing::warn!(
                start = format_args!("{start:#x}"),
                end = format_args!("{end:#x}"),
                heap = format_args!("{:#x}", notes.start),
                pool_first_slot = pool,
                "tables rest: the outside tables' range is not inside the view heap below the pool; outside tables go the old way"
            );
            None
        }
    }
}

/// Whether the handle `at` lies in the outside tables' range.
pub(crate) fn in_outside(at: u64) -> bool {
    span().is_some_and(|(a, b)| (a..b).contains(&at))
}

// ---------------------------------------------------------------------------
// Rules (pure).

/// Why a table went the old way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Why {
    /// Constants read through the table (not root views).
    Constants = 0,
    /// A slot picked by an index lies past the table's range or the heap, or
    /// the bind that computes the index is off.
    Picked,
    /// A buffer gone to the card, or another buffer over the memory, since the
    /// slot was written.
    Moved,
    /// A slot whose view had no place when it was written.
    NoPlace,
    /// A slot whose place was of another epoch when it was written.
    PlaceStale,
    /// A record not ours, or a slot a list has for itself.
    NotOurs,
    /// A slot no device write noted (never written while the switch was on,
    /// or written since by something else).
    Changed,
    /// Not inside the heap or the range, or a heap not laid out slot for slot.
    Heap,
    /// Root layouts of the title's (`VICTORY_TITLE_ROOTS`): our samplers in
    /// the title's heap.
    Layout,
    /// A sampler table that names something other than samplers.
    Kind,
}

const WHYS: usize = Why::Kind as usize + 1;

/// The rule for the slots of a table given from outside that a draw reads
/// (pure): each slot's note and whether something moved since it was written.
pub(crate) fn outside_rule(slots: impl IntoIterator<Item = (u32, bool)>) -> Result<(), Why> {
    for (note, moved) in slots {
        let (serial, slot) = note_parts(note);
        if serial != OUTSIDE_SERIAL {
            return Err(Why::Changed);
        }
        match slot {
            Slot::Written => {}
            Slot::NoPlace => return Err(Why::NoPlace),
            Slot::PlaceStale => return Err(Why::PlaceStale),
            Slot::NotOurs | Slot::Claimed => return Err(Why::NotOurs),
            Slot::Constant => return Err(Why::Constants),
            Slot::Outside => return Err(Why::Heap),
        }
        if moved {
            return Err(Why::Moved);
        }
    }
    Ok(())
}

/// The slot of a table a shader picks (pure): the byte offset the shader
/// adds and the root constant shifted, over the descriptor's size (32 for
/// views, 16 for samplers), as the fresh path computes it.
pub(crate) fn picked_slot(byte_offset: u32, constant: u32, shift: u8, step: u32) -> u32 {
    byte_offset.wrapping_add(constant.wrapping_shl(u32::from(shift))) / step
}

/// The rule for slots picked by an index of a table filled as fill `serial`
/// (pure): each picked slot's note must be of that fill and written.
pub(crate) fn picked_rule(serial: u32, notes: impl IntoIterator<Item = u32>) -> Result<(), Why> {
    for note in notes {
        let (of, slot) = note_parts(note);
        if of != serial || slot != Slot::Written {
            return Err(Why::Picked);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The outside tables' slots, written where our device writes them.

/// Our device has just written the slot at `handle` (a view made in it, or a
/// record copied into it): if it is a slot of a table given from outside, the
/// host slot is written from the view's place and noted.
pub(crate) fn device_wrote(handle: u64) {
    if !on(OUTSIDE) {
        return;
    }
    let Some((a, b)) = span() else { return };
    if !(a..b).contains(&handle) || (handle - a) % 32 != 0 {
        return;
    }
    let Some(notes) = crate::tablesfill::notes() else { return };
    let Some(index) = u32::try_from((handle - notes.start) / 32).ok().filter(|&i| i < notes.count()) else {
        return;
    };
    let began = crate::tablesfill::cycles();
    let _span = crate::timeline::span("tables rest: an outside table's slot written where our device wrote the title's");
    let words = crate::ownbuf::record_words(handle);
    let check = check_now(Turn::Write);
    let slot = crate::descriptor::with_heap_at(handle, |host| host.fill_slot(index, words, check)).unwrap_or(Slot::Outside);
    notes.put_outside(index, slot);
    count(
        match slot {
            Slot::Written => Count::WrittenFromPlace,
            Slot::Constant => Count::WrittenConstant,
            Slot::NotOurs | Slot::Claimed => Count::WrittenNotOurs,
            Slot::NoPlace => Count::WrittenNoPlace,
            Slot::PlaceStale => Count::WrittenStale,
            Slot::Outside => Count::WrittenOutside,
        },
        1,
    );
    count(Count::Writes, 1);
    if check {
        count(Count::CheckedWrites, 1);
    }
    count(Count::WriteCycles, crate::tablesfill::cycles().wrapping_sub(began));
}

/// Renderer port 2's fallback found slot `index` of the marked heap with a
/// record nothing told of: no table that reads it is bound as filled or
/// written until it is written again.
pub(crate) fn slot_missed(index: u32) {
    if asked() == 0 {
        return;
    }
    if let Some(notes) = crate::tablesfill::notes()
        && index < notes.count()
    {
        notes.forget(index);
        count(Count::MissedForgotten, 1);
    }
}

// ---------------------------------------------------------------------------
// The pool left unguarded.

/// The part of the heap at `start` to `end` that renderer port 2's fallback
/// leaves out of its asking (the pool, byte range), if the part is on and the
/// heap is the one laid out for tables at the fill.
pub(crate) fn pool_unguarded(start: u64, end: u64) -> Option<(usize, usize)> {
    if !on(POOL) {
        return None;
    }
    let notes = crate::tablesfill::notes()?;
    if notes.start != start {
        return None;
    }
    let pool = crate::tablesfill::pool_first_slot()?;
    let from = start.checked_add(u64::from(pool) * 32)?;
    let to = start.checked_add(u64::from(notes.count()) * 32)?.min(end);
    (from < to).then_some((from as usize, to as usize))
}

/// The fallback asked the watch about `asked` bytes of the heap and left
/// `left` bytes of the pool out.
pub(crate) fn fallback_asked(asked: u64, left: u64) {
    count(Count::FallbackAsks, 1);
    count(Count::FallbackAskedBytes, asked);
    count(Count::FallbackPoolLeftBytes, left);
}

// ---------------------------------------------------------------------------
// The check (`VICTORY_TABLES_REST_CHECK=<n>`, 0 by default).

#[derive(Clone, Copy)]
pub(crate) enum Turn {
    Write = 0,
    Bind = 1,
}

fn check_every() -> u64 {
    static EVERY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *EVERY.get_or_init(|| std::env::var("VICTORY_TABLES_REST_CHECK").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

thread_local! {
    static TURNS: std::cell::Cell<[u64; 2]> = const { std::cell::Cell::new([0; 2]) };
}

/// Whether this thread's next write (an outside slot: made the old way too
/// and compared, A2's check of a fill) or bind (the table's records as the
/// title has them now against what each slot shows) is checked.
pub(crate) fn check_now(turn: Turn) -> bool {
    let every = check_every();
    every > 0
        && TURNS.with(|t| {
            let mut turns = t.get();
            turns[turn as usize] += 1;
            t.set(turns);
            turns[turn as usize] % every == 0
        })
}

// ---------------------------------------------------------------------------
// Counts.

#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Count {
    Writes = 0,
    WrittenFromPlace,
    WrittenConstant,
    WrittenNotOurs,
    WrittenNoPlace,
    WrittenStale,
    WrittenOutside,
    WriteCycles,
    OutsideBinds,
    OutsideBound,
    SamplerBinds,
    SamplerBound,
    PickedSlots,
    PickedBound,
    EntriesReadied,
    BindCycles,
    CheckedWrites,
    CheckedBinds,
    CheckRecords,
    MissedForgotten,
    FallbackAsks,
    FallbackAskedBytes,
    FallbackPoolLeftBytes,
}

const COUNTS: usize = Count::FallbackPoolLeftBytes as usize + 1;
static SUMS: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
/// Fall-backs of outside tables, then of sampler tables. (A ring table whose
/// picked slot the fill did not write is A2's `Why::Indexed`, `fell_index`.)
static FELL: [[AtomicU64; WHYS]; 2] = [const { [const { AtomicU64::new(0) }; WHYS] }; 2];

thread_local! {
    static OWN: std::cell::Cell<([u64; COUNTS], u32)> = const { std::cell::Cell::new(([0; COUNTS], 0)) };
}

pub(crate) fn count(what: Count, n: u64) {
    if n == 0 {
        return;
    }
    let urgent = matches!(what, Count::CheckRecords);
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

/// Which kind of table fell back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Outside = 0,
    Samplers = 1,
}

/// A table of `kind` went the old way at its bind, for `why`.
pub(crate) fn fell_back(kind: Kind, why: Why) {
    FELL[kind as usize][why as usize].fetch_add(1, Relaxed);
    crate::portline::add(crate::portline::Fig::TablesFellBack, 1);
    crate::portline::add(
        match kind {
            Kind::Outside => crate::portline::Fig::FellOutside,
            Kind::Samplers => crate::portline::Fig::FellSamplers,
        },
        1,
    );
}

/// A table of `kind` was bound with nothing made, read or hashed.
pub(crate) fn bound(kind: Kind) {
    match kind {
        Kind::Outside => {
            count(Count::OutsideBound, 1);
            crate::portline::add(crate::portline::Fig::OutsideAtWrite, 1);
        }
        Kind::Samplers => {
            count(Count::SamplerBound, 1);
            crate::portline::add(crate::portline::Fig::SamplerTablesBound, 1);
        }
    }
}

/// A table bound whose shader picks `slots` slots by an index.
pub(crate) fn picked_bound(slots: u64) {
    count(Count::PickedBound, 1);
    count(Count::PickedSlots, slots);
    crate::portline::add(crate::portline::Fig::PickedBound, 1);
}

fn per_ms() -> f64 {
    static PER: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *PER.get_or_init(|| {
        let (t, c) = (std::time::Instant::now(), crate::tablesfill::cycles());
        std::thread::sleep(std::time::Duration::from_millis(20));
        (crate::tablesfill::cycles().wrapping_sub(c)) as f64 / (t.elapsed().as_secs_f64() * 1000.0)
    })
}

/// With the frame line: per frame over `frames`. Nothing unless asked for.
pub(crate) fn line(frames: f64) {
    if asked() == 0 || frames <= 0.0 {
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
    let fell: Vec<Vec<f64>> = FELL.iter().map(|k| k.iter().map(|s| s.swap(0, Relaxed) as f64 / frames).collect()).collect();
    let c = |k: Count| n[k as usize];
    let why = |k: Kind| {
        let f = &fell[k as usize];
        format!(
            "constants {:.0}, picked {:.0}, moved {:.0}, no place {:.0}, place stale {:.0}, not ours {:.0}, changed {:.0}, heap {:.0}, layout {:.0}, kind {:.0}",
            f[Why::Constants as usize],
            f[Why::Picked as usize],
            f[Why::Moved as usize],
            f[Why::NoPlace as usize],
            f[Why::PlaceStale as usize],
            f[Why::NotOurs as usize],
            f[Why::Changed as usize],
            f[Why::Heap as usize],
            f[Why::Layout as usize],
            f[Why::Kind as usize],
        )
    };
    let span = match SPAN_STATE.load(Relaxed) {
        1 => "known",
        2 => "refused",
        _ => "not yet set",
    };
    tracing::info!(
        "tables rest per frame (VICTORY_TABLES_REST, in use {}): outside tables (range {span}): slots written by our device {:.0}, from a place {:.0}, \
         not: constant {:.0}, not ours {:.0}, no place {:.0}, place stale {:.0}, outside {:.0}; {:.3} ms of the title's threads; binds {:.0}, bound as written {:.0}; \
         fell back: {}; sampler tables: binds {:.0}, bound at the title's offset {:.0}; fell back: {}; picked by an index: tables {:.0} bound ({:.0} slots); \
         {:.0} entries made ready, {:.3} ms in those binds; check: writes {:.0}, binds {:.0}, records {:.0}; slots forgotten for the fallback's finds {:.0}; \
         the view heap's fallback: asked {:.2} times, {:.1} MiB, the pool's {:.1} MiB left out",
        if crate::tablesfill::used() { "yes" } else { "no" },
        c(Count::Writes),
        c(Count::WrittenFromPlace),
        c(Count::WrittenConstant),
        c(Count::WrittenNotOurs),
        c(Count::WrittenNoPlace),
        c(Count::WrittenStale),
        c(Count::WrittenOutside),
        c(Count::WriteCycles) / per_ms(),
        c(Count::OutsideBinds),
        c(Count::OutsideBound),
        why(Kind::Outside),
        c(Count::SamplerBinds),
        c(Count::SamplerBound),
        why(Kind::Samplers),
        c(Count::PickedBound),
        c(Count::PickedSlots),
        c(Count::EntriesReadied),
        c(Count::BindCycles) / per_ms(),
        c(Count::CheckedWrites),
        c(Count::CheckedBinds),
        c(Count::CheckRecords),
        c(Count::MissedForgotten),
        c(Count::FallbackAsks),
        c(Count::FallbackAskedBytes) / f64::from(1 << 20),
        c(Count::FallbackPoolLeftBytes) / f64::from(1 << 20),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tablesfill::note_of;

    #[test]
    fn the_switch_names_parts() {
        assert_eq!(parts_of(""), 0);
        assert_eq!(parts_of("0"), 0);
        assert_eq!(parts_of("1"), ALL);
        assert_eq!(parts_of("all"), ALL);
        assert_eq!(parts_of("outside"), OUTSIDE);
        assert_eq!(parts_of("samplers,picked"), SAMPLERS | PICKED);
        assert_eq!(parts_of("outside+pool"), OUTSIDE | POOL);
        assert_eq!(parts_of("nothing"), 0);
    }

    #[test]
    fn the_code_window_is_the_range_setter() {
        // The two stores' displacements reach the two globals from the end
        // of their instructions.
        let rel = |at: usize| i32::from_le_bytes(SPAN_CODE_BYTES[at..at + 4].try_into().unwrap()) as i64;
        // `mov [rip+d], rax` at +0x37 (7 bytes), `mov [rip+d], rsi` at +0x54.
        assert_eq!(&SPAN_CODE_BYTES[0x37..0x3a], &[0x48, 0x89, 0x05]);
        assert_eq!((SPAN_CODE as i64 + 0x37 + 7 + rel(0x3a)) as usize, SPAN_START);
        assert_eq!(&SPAN_CODE_BYTES[0x54..0x57], &[0x48, 0x89, 0x35]);
        assert_eq!((SPAN_CODE as i64 + 0x54 + 7 + rel(0x57)) as usize, SPAN_END);
        assert_eq!(*SPAN_CODE_BYTES.last().unwrap(), 0xc3, "ends with its ret");
    }

    #[test]
    fn the_range_lies_in_the_heap_below_the_pool() {
        let heap = 0x1a1_3b1d_0000u64;
        let pool = 360_448;
        assert_eq!(span_slots(heap + 32 * 1000, heap + 32 * 1800, heap, pool), Some((1000, 1800)));
        assert_eq!(span_slots(heap + 32 * 1000, heap + 32 * 1000, heap, pool), None, "empty");
        assert_eq!(span_slots(heap + 32 * 1000 + 16, heap + 32 * 1800, heap, pool), None, "not on a slot");
        assert_eq!(span_slots(heap - 32, heap + 32, heap, pool), None, "before the heap");
        assert_eq!(span_slots(heap + 32 * 360_000, heap + 32 * 360_449, heap, pool), None, "into the pool");
        assert_eq!(span_slots(heap, heap + 32 * (SPAN_MOST + 1), heap, pool), None, "implausibly long");
        assert_eq!(span_slots(0, heap, heap, pool), None);
    }

    #[test]
    fn an_outside_table_is_bound_only_as_our_device_wrote_it() {
        let w = note_of(OUTSIDE_SERIAL, Slot::Written);
        assert_eq!(outside_rule([(w, false), (w, false)]), Ok(()));
        assert_eq!(outside_rule([]), Ok(()));
        assert_eq!(outside_rule([(w, true)]), Err(Why::Moved));
        assert_eq!(outside_rule([(0, false)]), Err(Why::Changed), "never written");
        assert_eq!(outside_rule([(note_of(77, Slot::Written), false)]), Err(Why::Changed), "a ring fill's note");
        assert_eq!(outside_rule([(w, false), (note_of(OUTSIDE_SERIAL, Slot::NoPlace), false)]), Err(Why::NoPlace));
        assert_eq!(outside_rule([(note_of(OUTSIDE_SERIAL, Slot::PlaceStale), false)]), Err(Why::PlaceStale));
        assert_eq!(outside_rule([(note_of(OUTSIDE_SERIAL, Slot::NotOurs), false)]), Err(Why::NotOurs));
        assert_eq!(outside_rule([(note_of(OUTSIDE_SERIAL, Slot::Claimed), false)]), Err(Why::NotOurs));
        assert_eq!(outside_rule([(note_of(OUTSIDE_SERIAL, Slot::Constant), false)]), Err(Why::Constants));
        assert_eq!(outside_rule([(note_of(OUTSIDE_SERIAL, Slot::Outside), false)]), Err(Why::Heap));
    }

    #[test]
    fn a_picked_slot_is_the_fresh_paths_and_must_be_of_the_fill() {
        // The shader adds an i32 byte offset and the constant shifted, then
        // shifts by 5 (views) or 4 (samplers).
        assert_eq!(picked_slot(0, 3, 5, 32), 3);
        assert_eq!(picked_slot(64, 1, 5, 32), 3);
        assert_eq!(picked_slot(0, 5, 4, 16), 5);
        assert_eq!(picked_slot(32, 2, 6, 32), 5);
        let s = 41;
        assert_eq!(picked_rule(s, [note_of(s, Slot::Written)]), Ok(()));
        assert_eq!(picked_rule(s, []), Ok(()));
        assert_eq!(picked_rule(s, [note_of(s + 1, Slot::Written)]), Err(Why::Picked));
        assert_eq!(picked_rule(s, [note_of(s, Slot::NoPlace)]), Err(Why::Picked));
        assert_eq!(picked_rule(s, [0]), Err(Why::Picked));
    }
}
