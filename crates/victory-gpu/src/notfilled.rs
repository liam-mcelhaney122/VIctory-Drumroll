//! What the tables are that stage A2 sends back as "not filled"
//! (`crate::tablesfill::Why::NotFilled`: no fill's note at the table's first
//! slot), named at the bind (design, readings and figures in
//! `re_notes/notfilled.md`).
//!
//! Read in the title's image (1.0.2.1): a class root table the title binds is
//! one of two things, and nothing else computes a bound table's address
//! (`[image+0x75e73b0]`, the heap's processor-to-card offset, is read by five
//! functions only, by a scan of the image's code for every RIP-relative
//! reference to it):
//! - a ring table, taken from the context's frame allocator and filled by the
//!   filler A2 hooks (`+0x32130`, `+0x248c2a0`, `+0x248c6b0`);
//! - a table given from outside: `[object+0x10]` of one of the 124 objects
//!   at `image+0x7650d90 + 16 id + 8 buffer` (62 ids, two buffers flipped by
//!   `[image+0x7651188]`), put into the context's slot `ctx+0x32160 + 8 k`
//!   (graphics, `+0x4fa8620`) or `ctx+0x31ce0 + 8 k` (compute, `+0x4fa9380`)
//!   with the class's dirty bits set. The binder takes that slot instead of
//!   the ring while it is set, and nothing clears it but the next call of
//!   the same setter: so every later draw of the class binds that table again
//!   until the title names another.
//!
//! The binders also rebind the table they bound last (`ctx+0x32180 + 8 k`,
//! `ctx+0x479e0 + 8 k`, `ctx+0x31d00 + 8 k`) when the class is not dirty and
//! the root signature changed: a ring table so rebound carries its fill's
//! note, an outside table does not.
//!
//! Two parts:
//! - [`not_filled`] at every such fall-back classes the table as an outside
//!   object's table or not (always, while A2 is in use: one binary search over
//!   the 124 tables, read once from the title's memory when its set-up is
//!   done), for the port line (`notfilled_outside`, `notfilled_other`);
//! - the census (`VICTORY_NOT_FILLED_CENSUS=1`, diagnostics builds only)
//!   classes each such bind further: graphics or compute, where the table lies
//!   (an object's table at its start or inside, of the buffer the flip names
//!   now or the other; below the pool elsewhere; in the pool at a slot a fill
//!   wrote, or at none), whether the host slot shows the record the title's
//!   table holds now, how many frames ago our device last wrote the first slot
//!   (the outside filler `+0x4fd29e0` writes every slot through our device's
//!   `CopyDescriptorsSimple`), and how often the same table is bound: one
//!   line a frame line, per-slot cells bounded by the heap's count.

use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};

/// Where the objects of the tables given from outside are kept: 62 ids of
/// two pointers (`+0x4fd29c0`: `[image+0x7650d90 + 16 id + 8 flip]`).
const OBJECTS: usize = 0x765_0d90;
const IDS: usize = 62;
/// The flip that picks an id's buffer (`[image+0x7651188] & 1`).
const FLIP: usize = 0x765_1188;
/// Set to 1 when the set-up made every object (`+0x1a0deec`).
const SET_UP: usize = 0x765_118c;

/// Code windows of this build that the reading rests on (read in the image).
const WINDOWS: [(usize, &[u8]); 3] = [
    // +0x4fd29c0: mov eax, ecx; mov ecx, [rip -> +0x7651188]; lea rdx,
    // [rip -> +0x7650d90]; shl rax, 4; add rdx, rax; mov rax, [rdx + rcx*8]; ret
    (
        0x4fd_29c0,
        &[0x89, 0xc8, 0x8b, 0x0d, 0xc0, 0xe7, 0x67, 0x02, 0x48, 0x8d, 0x15, 0xc1, 0xe3, 0x67, 0x02, 0x48, 0xc1, 0xe0, 0x04, 0x48, 0x01, 0xc2, 0x48, 0x8b, 0x04, 0xca, 0xc3],
    ),
    // +0x1a0deec: mov byte [rip -> +0x765118c], 1
    (0x1a0_deec, &[0xc6, 0x05, 0x99, 0x32, 0xc4, 0x05, 0x01]),
    // +0x4fa8620 (the graphics setter): test r8, r8; je; mov rax, [rip ->
    // +0x75e73b0]; add rax, [r8 + 0x10]; ...; mov [rcx + rdx*8 + 0x32160], rax
    (
        0x4fa_8620,
        &[
            0x4d, 0x85, 0xc0, 0x74, 0x0d, 0x48, 0x8b, 0x05, 0x84, 0xed, 0x63, 0x02, 0x49, 0x03, 0x40, 0x10, 0xeb, 0x02, 0x31, 0xc0, 0x0f, 0xb6, 0xd2, 0x48, 0x89, 0x84, 0xd1, 0x60, 0x21,
            0x03, 0x00,
        ],
    ),
];

/// One object's table: its first title slot, its slots, its id and buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ObjectTable {
    pub(crate) first: u32,
    pub(crate) slots: u32,
    pub(crate) id: u8,
    pub(crate) buffer: u8,
}

/// Where a table that fell back as not filled lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Place {
    /// At the first slot of an object's table, of the buffer the flip names
    /// at the bind.
    ObjectNow = 0,
    /// At the first slot of an object's table of the other buffer.
    ObjectOther,
    /// Inside an object's table, not at its start.
    ObjectInside,
    /// Below the pool, in no object's table.
    BelowPool,
    /// In the pool, at a slot a fill wrote (not as its first).
    PoolFilledSlot,
    /// In the pool, at a slot no fill wrote.
    PoolUnwritten,
    /// The objects not read (the set-up not done, or refused).
    Unknown,
}

const PLACES: usize = Place::Unknown as usize + 1;

/// Where the table at title slot `first` lies (pure): `objects` sorted by
/// their first slot, `pool` the pool's first slot, `flip` the buffer the flip
/// names now, `slot_filled` whether a fill wrote slot `first`.
pub(crate) fn place_of(objects: Option<&[ObjectTable]>, first: u32, pool: Option<u32>, flip: u8, slot_filled: bool) -> Place {
    let Some(objects) = objects else { return Place::Unknown };
    let i = objects.partition_point(|o| o.first <= first);
    if let Some(o) = i.checked_sub(1).map(|i| objects[i]) {
        if o.first == first {
            return if o.buffer == flip { Place::ObjectNow } else { Place::ObjectOther };
        }
        if first < o.first + o.slots {
            return Place::ObjectInside;
        }
    }
    match pool {
        Some(pool) if first >= pool => {
            if slot_filled {
                Place::PoolFilledSlot
            } else {
                Place::PoolUnwritten
            }
        }
        _ => Place::BelowPool,
    }
}

/// The 124 objects' tables as slots of the heap at `start` of `count` slots
/// (pure, for tests): `raw` is `(id, buffer, table address, slots)`; a table
/// not on a slot, outside the heap, or of no slots or more than 1,024 refuses
/// the whole set (`Err`: why).
pub(crate) fn object_tables(raw: &[(u8, u8, u64, u32)], start: u64, count: u32) -> Result<Vec<ObjectTable>, &'static str> {
    let mut out = Vec::with_capacity(raw.len());
    for &(id, buffer, table, slots) in raw {
        let at = table.checked_sub(start).ok_or("a table below the heap")?;
        if at % 32 != 0 {
            return Err("a table not on a slot");
        }
        if slots == 0 || slots > 1024 {
            return Err("a table of no slots or more than 1,024");
        }
        let first = u32::try_from(at / 32).map_err(|_| "a table past the heap")?;
        if u64::from(first) + u64::from(slots) > u64::from(count) {
            return Err("a table past the heap");
        }
        out.push(ObjectTable { first, slots, id, buffer });
    }
    out.sort_by_key(|o| o.first);
    if out.windows(2).any(|w| w[0].first + w[0].slots > w[1].first) {
        return Err("two tables overlap");
    }
    Ok(out)
}

/// 0: not read yet; 1: read; 2: refused for good.
static STATE: AtomicU8 = AtomicU8::new(0);
static TABLES: std::sync::OnceLock<Vec<ObjectTable>> = std::sync::OnceLock::new();

fn image() -> usize {
    crate::tablesfill::image_base()
}

fn readable(p: u64) -> bool {
    p >= 0x1_0000 && p < 0x7fff_ffff_0000 && p % 8 == 0
}

/// The objects' tables, once the title's set-up made them (read once: they
/// live for the program's life, `+0x25e0a00` lets them go at shutdown only;
/// the census reads them again at its line and counts a change).
pub(crate) fn objects() -> Option<&'static [ObjectTable]> {
    match STATE.load(Relaxed) {
        1 => return TABLES.get().map(Vec::as_slice),
        2 => return None,
        _ => {}
    }
    let base = image();
    if base == 0 {
        return None;
    }
    // SAFETY: bytes of the mapped image's code and a byte of its data.
    let (code, set_up) = unsafe {
        (WINDOWS.iter().all(|&(at, bytes)| std::slice::from_raw_parts((base + at) as *const u8, bytes.len()) == bytes), ((base + SET_UP) as *const u8).read_volatile())
    };
    if !code {
        STATE.store(2, Relaxed);
        tracing::warn!("not filled: the code that keeps the outside objects is not this build's; not-filled tables are not classed");
        return None;
    }
    if set_up != 1 {
        return None;
    }
    let notes = crate::tablesfill::notes()?;
    let raw = read_raw(base)?;
    match object_tables(&raw, notes.start, notes.count()) {
        Ok(tables) => {
            let (lo, hi) = (tables.first().map_or(0, |o| o.first), tables.last().map_or(0, |o| o.first + o.slots));
            let ids = tables.iter().map(|o| o.id).collect::<std::collections::BTreeSet<_>>().len();
            tracing::info!(
                tables = tables.len(),
                ids,
                first_slot = lo,
                end_slot = hi,
                pool_first_slot = crate::tablesfill::pool_first_slot().unwrap_or(0),
                "not filled: the outside objects' tables read ({} tables of {ids} of {IDS} ids, title slots {lo} to {hi}); not-filled binds are classed by them",
                tables.len(),
            );
            let _ = TABLES.set(tables);
            STATE.store(1, Relaxed);
            TABLES.get().map(Vec::as_slice)
        }
        Err(why) => {
            STATE.store(2, Relaxed);
            tracing::warn!(why, "not filled: the outside objects' tables are not plausible; not-filled binds are not classed");
            None
        }
    }
}

/// `(id, buffer, table, slots)` of every object there is (`None`: a pointer
/// not plausible).
fn read_raw(base: usize) -> Option<Vec<(u8, u8, u64, u32)>> {
    let mut raw = Vec::with_capacity(IDS * 2);
    for id in 0..IDS {
        for buffer in 0..2 {
            // SAFETY: a qword of the mapped image's data (the objects' array).
            let object = unsafe { ((base + OBJECTS + 16 * id + 8 * buffer) as *const u64).read_volatile() };
            if object == 0 {
                continue;
            }
            if !readable(object) {
                return None;
            }
            // SAFETY: the title's object (plausible address): its layout at
            // +8 (low two bits flags, `+0x4fd29e0`) and its table at +0x10.
            let (layout, table) = unsafe { ((((object + 8) as *const u64).read_volatile()) & !3, ((object + 0x10) as *const u64).read_volatile()) };
            if !readable(layout) {
                return None;
            }
            // SAFETY: the layout's slot count at +8 (`+0x1a0e040`).
            let slots = u32::from(unsafe { ((layout + 8) as *const u16).read_volatile() });
            raw.push((id as u8, buffer as u8, table, slots));
        }
    }
    Some(raw)
}

/// The buffer the flip names now.
fn flip() -> u8 {
    let base = image();
    if base == 0 {
        return 0;
    }
    // SAFETY: a dword of the mapped image's data.
    (unsafe { ((base + FLIP) as *const u32).read_volatile() } & 1) as u8
}

// ---------------------------------------------------------------------------
// The census (`VICTORY_NOT_FILLED_CENSUS=1`, diagnostics builds).

/// Whether the census is asked for (diagnostics builds only).
pub(crate) fn census() -> bool {
    #[cfg(feature = "diagnostics")]
    {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| crate::switch::on("VICTORY_NOT_FILLED_CENSUS"))
    }
    #[cfg(not(feature = "diagnostics"))]
    {
        false
    }
}

/// Per title slot: the frame (plus one) our device last wrote it, and the
/// frame (plus one) a not-filled bind last named it as a table's first slot.
struct Cells {
    written: Box<[AtomicU32]>,
    bound: Box<[AtomicU32]>,
}

static CELLS: std::sync::OnceLock<Option<Cells>> = std::sync::OnceLock::new();

fn cells() -> Option<&'static Cells> {
    CELLS
        .get_or_init(|| {
            let notes = crate::tablesfill::notes()?;
            // (Bounded by the heap: 8 bytes a slot, 7.6 MB for 950,272.)
            let n = notes.count().min(1 << 21) as usize;
            let cells = || (0..n).map(|_| AtomicU32::new(0)).collect::<Box<[_]>>();
            Some(Cells { written: cells(), bound: cells() })
        })
        .as_ref()
}

fn frame_mark() -> u32 {
    (crate::frame::current() as u32).wrapping_add(1).max(1)
}

/// Our device wrote the title's slot at `handle` (a view made in it, or a
/// record copied into it): its frame, for the census.
pub(crate) fn device_wrote(handle: u64) {
    if !census() {
        return;
    }
    let (Some(notes), Some(cells)) = (crate::tablesfill::notes(), cells()) else { return };
    let Some(at) = handle.checked_sub(notes.start).filter(|at| at % 32 == 0) else { return };
    if let Some(cell) = usize::try_from(at / 32).ok().and_then(|i| cells.written.get(i)) {
        cell.store(frame_mark(), Relaxed);
    }
}

#[derive(Clone, Copy)]
#[repr(usize)]
enum Count {
    Binds = PLACES,
    Compute,
    ShowsRecord,
    ShowsOther,
    NotAView,
    WrittenThisFrame,
    WrittenFrameBefore,
    WrittenEarlier,
    WrittenNever,
    FirstThisFrame,
    BoundFrameBefore,
    BoundEarlier,
    BoundNever,
    ObjectsChanged,
}

const COUNTS: usize = Count::ObjectsChanged as usize + 1;
static SUMS: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

thread_local! {
    static OWN: std::cell::Cell<([u32; COUNTS], u32)> = const { std::cell::Cell::new(([0; COUNTS], 0)) };
}

fn add(parts: &[usize]) {
    OWN.with(|own| {
        let (mut sums, mut laps) = own.get();
        for &p in parts {
            sums[p] += 1;
        }
        laps += 1;
        if laps >= 256 {
            flush(&mut sums);
            laps = 0;
        }
        own.set((sums, laps));
    });
}

fn flush(sums: &mut [u32; COUNTS]) {
    for (sum, n) in SUMS.iter().zip(sums.iter_mut()) {
        if *n != 0 {
            sum.fetch_add(u64::from(*n), Relaxed);
            *n = 0;
        }
    }
}

/// How many frames ago a cell marked `then` (plus one) was, against `now`.
fn age(then: u32, now: u32) -> Option<u32> {
    (then != 0).then(|| now.wrapping_sub(then))
}

/// A table at title slot `first` (address `table`) fell back at its bind as
/// not filled. `shown` is the key the host slot shows (0: none).
pub(crate) fn not_filled(table: u64, first: u32, compute: bool, shown: u64) {
    let objects = objects();
    let pool = crate::tablesfill::pool_first_slot();
    let notes = crate::tablesfill::notes();
    let slot_filled = notes.is_some_and(|n| {
        let (serial, _) = crate::tablesfill::note_parts(n.slot(first));
        serial != 0 && serial != crate::tablesfill::OUTSIDE
    });
    let place = place_of(objects, first, pool, flip(), slot_filled);
    crate::portline::add(
        match place {
            Place::ObjectNow | Place::ObjectOther | Place::ObjectInside => crate::portline::Fig::NotFilledOutside,
            Place::Unknown => crate::portline::Fig::NotFilledUnclassed,
            _ => crate::portline::Fig::NotFilledOther,
        },
        1,
    );
    if !census() {
        return;
    }
    let mut parts = [0usize; 6];
    parts[0] = Count::Binds as usize;
    parts[1] = place as usize;
    let mut n = 2;
    if compute {
        parts[n] = Count::Compute as usize;
        n += 1;
    }
    let words = crate::ownbuf::record_words(table);
    parts[n] = if words[0] != crate::descriptor::VIEW_TAG {
        Count::NotAView
    } else if (u64::from(words[2]) << 32 | u64::from(words[1])) == shown {
        Count::ShowsRecord
    } else {
        Count::ShowsOther
    } as usize;
    n += 1;
    let now = frame_mark();
    if let Some(cells) = cells() {
        parts[n] = match cells.written.get(first as usize).and_then(|c| age(c.load(Relaxed), now)) {
            None => Count::WrittenNever,
            Some(0) => Count::WrittenThisFrame,
            Some(1) => Count::WrittenFrameBefore,
            Some(_) => Count::WrittenEarlier,
        } as usize;
        n += 1;
        if let Some(cell) = cells.bound.get(first as usize) {
            let then = cell.swap(now, Relaxed);
            if then != now {
                add(&[Count::FirstThisFrame as usize]);
                parts[n] = match age(then, now) {
                    None => Count::BoundNever,
                    Some(1) => Count::BoundFrameBefore,
                    Some(_) => Count::BoundEarlier,
                } as usize;
                n += 1;
            }
        }
    }
    add(&parts[..n]);
}

/// With the frame line: the census per frame over `frames` (nothing unless
/// asked for).
pub(crate) fn line(frames: f64) {
    if !census() || frames <= 0.0 {
        return;
    }
    // (The objects read again: a table that moved would make the classes
    // wrong; counted, never expected.)
    if let (Some(tables), Some(notes)) = (objects(), crate::tablesfill::notes()) {
        if let Some(Ok(now)) = read_raw(image()).map(|raw| object_tables(&raw, notes.start, notes.count())) {
            if now.as_slice() != tables {
                SUMS[Count::ObjectsChanged as usize].fetch_add(1, Relaxed);
            }
        }
    }
    OWN.with(|own| {
        let (mut sums, _) = own.get();
        flush(&mut sums);
        own.set((sums, 0));
    });
    let n: Vec<f64> = SUMS.iter().map(|s| s.swap(0, Relaxed) as f64 / frames).collect();
    let p = |k: Place| n[k as usize];
    let c = |k: Count| n[k as usize];
    tracing::info!(
        "not filled census per frame (VICTORY_NOT_FILLED_CENSUS): binds {:.0} ({:.0} compute); outside objects' tables: at the start {:.0} \
         (buffer the flip names now {:.0}, the other {:.0}), inside {:.0}; below the pool elsewhere {:.0}; pool: at a slot a fill wrote {:.0}, \
         at none {:.0}; objects not known {:.0}; the first slot shows the title's record now {:.0}, another {:.0}, not a view of ours {:.0}; \
         the first slot written by our device this frame {:.0}, the frame before {:.0}, earlier {:.0}, never {:.0}; tables bound {:.0} \
         (first bind of the frame), of them bound the frame before {:.0}, earlier only {:.0}, never before {:.0}; objects changed since read {:.0}",
        c(Count::Binds),
        c(Count::Compute),
        p(Place::ObjectNow) + p(Place::ObjectOther),
        p(Place::ObjectNow),
        p(Place::ObjectOther),
        p(Place::ObjectInside),
        p(Place::BelowPool),
        p(Place::PoolFilledSlot),
        p(Place::PoolUnwritten),
        p(Place::Unknown),
        c(Count::ShowsRecord),
        c(Count::ShowsOther),
        c(Count::NotAView),
        c(Count::WrittenThisFrame),
        c(Count::WrittenFrameBefore),
        c(Count::WrittenEarlier),
        c(Count::WrittenNever),
        c(Count::FirstThisFrame),
        c(Count::BoundFrameBefore),
        c(Count::BoundEarlier),
        c(Count::BoundNever),
        c(Count::ObjectsChanged) * frames,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(first: u32, slots: u32, id: u8, buffer: u8) -> ObjectTable {
        ObjectTable { first, slots, id, buffer }
    }

    #[test]
    fn a_table_is_placed_by_the_objects_and_the_pool() {
        let objects = [o(100, 8, 0, 0), o(108, 8, 0, 1), o(200, 4, 1, 0)];
        let s = Some(&objects[..]);
        assert_eq!(place_of(s, 100, Some(1000), 0, false), Place::ObjectNow);
        assert_eq!(place_of(s, 108, Some(1000), 0, false), Place::ObjectOther);
        assert_eq!(place_of(s, 108, Some(1000), 1, false), Place::ObjectNow);
        assert_eq!(place_of(s, 103, Some(1000), 0, false), Place::ObjectInside);
        assert_eq!(place_of(s, 116, Some(1000), 0, false), Place::BelowPool);
        assert_eq!(place_of(s, 99, Some(1000), 0, false), Place::BelowPool);
        assert_eq!(place_of(s, 204, Some(1000), 0, true), Place::BelowPool);
        assert_eq!(place_of(s, 1000, Some(1000), 0, true), Place::PoolFilledSlot);
        assert_eq!(place_of(s, 1001, Some(1000), 0, false), Place::PoolUnwritten);
        assert_eq!(place_of(s, 1001, None, 0, false), Place::BelowPool);
        assert_eq!(place_of(None, 100, Some(1000), 0, false), Place::Unknown);
        assert_eq!(place_of(Some(&[]), 5, Some(1000), 0, false), Place::BelowPool);
    }

    #[test]
    fn the_objects_tables_are_slots_of_the_heap_or_refused() {
        let start = 0x1_0000_0000u64;
        let ok = object_tables(&[(1, 0, start + 32 * 300, 4), (0, 1, start + 32 * 100, 8)], start, 1000).unwrap();
        assert_eq!(ok, vec![o(100, 8, 0, 1), o(300, 4, 1, 0)]);
        assert!(object_tables(&[(0, 0, start + 16, 4)], start, 1000).is_err());
        assert!(object_tables(&[(0, 0, start - 32, 4)], start, 1000).is_err());
        assert!(object_tables(&[(0, 0, start + 32 * 998, 4)], start, 1000).is_err());
        assert!(object_tables(&[(0, 0, start, 0)], start, 1000).is_err());
        assert!(object_tables(&[(0, 0, start, 8), (0, 1, start + 32 * 4, 8)], start, 1000).is_err());
    }

    #[test]
    fn ages_count_frames_and_never() {
        assert_eq!(age(0, 5), None);
        assert_eq!(age(5, 5), Some(0));
        assert_eq!(age(4, 5), Some(1));
        assert_eq!(age(u32::MAX, 1), Some(2));
    }

    #[test]
    fn the_code_windows_name_the_globals_read() {
        // (Each RIP-relative displacement reaches the global it is said to:
        // instruction end + disp.)
        let reach = |w: usize, ins: usize, disp: usize, len: usize| {
            let (at, bytes) = WINDOWS[w];
            let d = i32::from_le_bytes(bytes[disp..disp + 4].try_into().unwrap());
            (at + ins + len).wrapping_add_signed(d as isize)
        };
        assert_eq!(reach(0, 2, 4, 6), FLIP);
        assert_eq!(reach(0, 8, 11, 7), OBJECTS);
        assert_eq!(reach(1, 0, 2, 7), SET_UP);
        assert_eq!(reach(2, 5, 8, 7), 0x75e_73b0);
        assert_eq!(&WINDOWS[2].1[27..31], &0x32160u32.to_le_bytes());
    }
}
