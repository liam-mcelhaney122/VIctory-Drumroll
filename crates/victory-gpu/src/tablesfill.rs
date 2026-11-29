//! Descriptor tables written where the title fills them
//! (`VICTORY_TABLES_AT_FILL=1`, off by default; needs `VICTORY_VIEW_PLACES`;
//! design, verifications and figures in `re_notes/tablesfill.md`).
//!
//! The title copies a holder's record into a new table for nearly every draw
//! (`title+0x248c2a0` and `+0x32130`, compute `+0x248c6b0`, filler
//! `+0x4d9efd0` / `+0x4eec8e0`), into a ring that is its frame allocator's
//! pool, and takes a block of that ring again only after the card has passed
//! the fence of the submission that carried the lists recorded from it
//! (`re_notes/alloc.md` 1.3). This is a PC renderer's descriptor ring. Here
//! the host does the same at the same moment, on the title's thread: for each
//! slot the layout names, the record the filler has just written gives the
//! view's place (`crate::viewplace`, by the record's key: arithmetic, no
//! lookup of the view), and the place's descriptor is copied into the host
//! slot that is the title's slot. A draw that binds such a table binds the
//! title's own offset and makes nothing: no record read or hashed, no host
//! descriptor made, no table made afresh. What stays per draw is readiness
//! (buffer copies brought up to date, textures uploaded and put in the read
//! state: stage B's, `plan.md` P), done for the slots the fill wrote, from
//! what the fill wrote.
//!
//! What it needs, all checked at start, else nothing of it is used and every
//! table goes the old way:
//! - the title's pool made smaller (`victory_loader::pool_blocks`, by default
//!   to [`DEFAULT_BLOCKS`] of 128 KiB): the title's heap is views, samplers
//!   and the pool, 1,245,184 slots with the title's 216 blocks, and the host's
//!   heap holds 1,000,000 on this card. With 144 blocks the title's heap is
//!   950,272 slots, all of them host slots, and 49,727 dynamic slots stay for
//!   what goes the old way (derived: [`title_slots`], [`one_to_one`]);
//! - the host heap laid out one for one ([`one_to_one`] at its making, told
//!   by [`heap_laid`]);
//! - all three filler calls hooked (`crate::tablefill::hooked`);
//! - no raw twins in the host heap (this card has none: its heaps cannot hold
//!   2^22 views).
//!
//! The order the slots' reuse rests on: the title takes a block again only
//! after the card passed the fence of the submission that carried its lists,
//! and our layer sets the title's fences only when the card has run the work
//! (`crate::queue` waits for submissions; with `VICTORY_LATE_WAIT` the fence is
//! set when the flights are settled, `crate::host::late_signal`). So a host
//! slot is written again only after the card has read it, as the title's own
//! constants in the same pool are.
//!
//! What falls back, per table at its bind, counted by reason ([`Why`]): a
//! table the fill did not note (not one of the three fillers': the tables
//! given from outside, `+0x4fd29e0`); constants read through the table; a
//! shader that picks slots by an index; a buffer gone to the card or another
//! buffer object over the memory since the fill; a slot the fill could not
//! write (no place for its view, a place of another epoch, a record not ours,
//! a slot a list has for itself); a slot changed since the fill.
//!
//! The fill runs on whichever of the title's threads records, for whichever
//! context: nothing here is per list or per thread but the counts and the
//! check's turn; the notes are per title slot.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::{Acquire, Relaxed, Release}};

/// The pool's blocks asked for by default: 144 of 128 KiB (18 MiB, about 1.6
/// frames of the 11.2-11.8 MB a frame takes, `alloc.md` 3.1).
pub const DEFAULT_BLOCKS: u32 = 144;
/// Slots of a 128 KiB block.
pub(crate) const BLOCK_SLOTS: u32 = 4096;
/// Dynamic slots the host heap keeps at the least beside the title's.
pub(crate) const FLOOR: u32 = 1 << 15;

/// Whether it is asked for (at start: the pool's size and the heap's layout
/// are set before the title runs). `VICTORY_AB` naming it alternates its use
/// inside a run ([`used`]), on top of a pool and heap set for it.
pub fn wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        crate::switch::on("VICTORY_TABLES_AT_FILL")
            || std::env::var("VICTORY_AB").is_ok_and(|ab| ab.split([',', '+']).any(|s| s.trim() == "VICTORY_TABLES_AT_FILL"))
    })
}

/// The pool's most blocks (`VICTORY_TABLES_AT_FILL_BLOCKS`, from 33 to 215;
/// [`DEFAULT_BLOCKS`] unless set).
pub fn pool_most() -> u32 {
    static MOST: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| {
        std::env::var("VICTORY_TABLES_AT_FILL_BLOCKS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(DEFAULT_BLOCKS).clamp(33, 215)
    })
}

/// The two dwords the pool's stub notes what the title asked for in (its
/// blocks, the bytes of a block).
static SEEN: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

/// Where the pool's stub notes what the title asked for.
pub fn pool_seen_address() -> usize {
    SEEN.as_ptr() as usize
}

static POOL: AtomicBool = AtomicBool::new(false);
static HEAP: AtomicBool = AtomicBool::new(false);
static FILLS: AtomicBool = AtomicBool::new(false);
static IMAGE: AtomicU64 = AtomicU64::new(0);

/// The title slots below the pool (views and samplers), once the heap's count
/// is known to be those and the pool ([`heap_laid`]); 0 until then.
static BELOW_POOL: AtomicU32 = AtomicU32::new(0);

/// The first title slot of the pool, if known ([`BELOW_POOL`]).
pub(crate) fn pool_first_slot() -> Option<u32> {
    Some(BELOW_POOL.load(Relaxed)).filter(|&n| n != 0)
}

/// The title's image base as the launcher told it (0: not told).
pub(crate) fn image_base() -> usize {
    IMAGE.load(Relaxed) as usize
}

/// Told by the launcher: whether the pool's count is patched, in the image at
/// `base`.
pub fn pool_patched(base: usize, done: bool) {
    IMAGE.store(base as u64, Relaxed);
    POOL.store(done, Relaxed);
    if !done {
        tracing::warn!("tables at fill: the pool is not made smaller; every table goes the old way");
    }
}

/// Told by `crate::tablefill::hooked`: whether all three filler calls tell
/// the layer what they filled.
pub(crate) fn fills_hooked(all: bool) {
    FILLS.store(all, Relaxed);
    if wanted() && !all {
        tracing::warn!("tables at fill: not every call of the title's table filler is hooked; every table goes the old way");
    }
}

/// Whether a view heap of the title's of `count` slots is to be laid out one
/// for one: asked for, the pool patched, and `count` more than the slots below
/// the dynamic ones on a capped host (the title's main heap).
pub(crate) fn lay_out(count: u32, reach: u32) -> bool {
    wanted() && POOL.load(Relaxed) && count > reach
}

/// Told by the host heap's making: whether the title's view heap of `count`
/// slots is laid out one for one, with `dynamic` slots beside; what the
/// title's pool asked for and became.
pub(crate) fn heap_laid(count: u32, dynamic: u32, null: u32, done: bool) {
    let asked = [SEEN[0].load(Relaxed), SEEN[1].load(Relaxed)];
    let base = IMAGE.load(Relaxed) as usize;
    // SAFETY: a dword of the mapped image's data (the pool's count, as the
    // stub left it).
    let now = if base == 0 { 0 } else { unsafe { ((base + 0xa94_3914) as *const u32).read_volatile() } };
    // (What the heap's count says of the views and samplers below the pool,
    // and how many blocks of 128 KiB would fit: for the log.)
    let views = count.saturating_sub(now.saturating_mul(BLOCK_SLOTS));
    let agrees = now != 0 && title_slots(views, now) == count;
    let most = blocks_that_fit(views, null, FLOOR);
    if agrees {
        BELOW_POOL.store(views, Relaxed);
    }
    HEAP.store(done, Relaxed);
    crate::tablesrest::tell_parts();
    if done {
        tracing::info!(
            count,
            dynamic,
            asked_blocks = asked[0],
            block_bytes = asked[1],
            blocks = now,
            views_below_pool = views,
            count_is_views_plus_pool = agrees,
            most_blocks_that_fit = most,
            "tables at fill: the title's view heap is the host's slot for slot ({count} slots, {dynamic} dynamic beside); its pool asked {} blocks of {} bytes and has {now} (VICTORY_TABLES_AT_FILL)",
            asked[0],
            asked[1],
        );
    } else {
        tracing::warn!(
            count,
            asked_blocks = asked[0],
            block_bytes = asked[1],
            blocks = now,
            most_blocks_that_fit = most,
            "tables at fill: the title's view heap does not fit the host's slot for slot; every table goes the old way"
        );
    }
}

/// Whether tables are written at the fill and bound so now.
pub(crate) fn used() -> bool {
    POOL.load(Relaxed) && HEAP.load(Relaxed) && FILLS.load(Relaxed) && crate::opted!("VICTORY_TABLES_AT_FILL") && crate::viewplace::on()
}

// ---------------------------------------------------------------------------
// The slot arithmetic (pure).

/// The title's view heap's slots with a pool of `blocks` blocks of 128 KiB
/// after `views` slots of views and samplers (`+0x5cabb00`: their bytes over
/// the descriptor size). Measured: 360,448 + 216 * 4,096 = 1,245,184.
pub(crate) fn title_slots(views: u32, blocks: u32) -> u32 {
    views.saturating_add(blocks.saturating_mul(BLOCK_SLOTS))
}

/// The most blocks of 128 KiB whose heap ([`title_slots`]) a host heap whose
/// null slot is `null` holds one for one with `floor` dynamic slots kept.
pub(crate) fn blocks_that_fit(views: u32, null: u32, floor: u32) -> u32 {
    null.saturating_sub(floor).saturating_sub(views) / BLOCK_SLOTS
}

/// Dynamic slots of a host heap whose null slot is `null` laid out one for
/// one with the title's `count` slots: what is left, if it is `floor` or more.
pub(crate) fn one_to_one(count: u32, null: u32, floor: u32) -> Option<u32> {
    null.checked_sub(count).filter(|&left| left >= floor)
}

/// The first title slot of a table at `table` in a heap at `start` of `count`
/// slots that is `slots` long: on a slot and wholly inside.
pub(crate) fn first_slot(table: u64, start: u64, count: u32, slots: u32) -> Option<u32> {
    let at = table.checked_sub(start)?;
    if at % 32 != 0 || slots == 0 {
        return None;
    }
    let first = u32::try_from(at / 32).ok()?;
    (u64::from(first) + u64::from(slots) <= u64::from(count)).then_some(first)
}

/// The slot of the table a layout entry names (`+0x4d9efd0`: the record goes
/// to `table + ((e >> 11) & 0x7fe0)`).
pub(crate) fn entry_slot(entry: u32) -> u32 {
    ((entry >> 11) & 0x7fe0) / 32
}

// ---------------------------------------------------------------------------
// The notes: per title slot, what the latest fill that wrote it left.

/// What one slot's note says beside the fill's number ([`note_of`]): written
/// from a place, or why not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Slot {
    Written = 0,
    /// A constant buffer's record: not written (with constants as root views a
    /// table's constant buffers read nothing through it).
    Constant = 1,
    /// Not a view's record of ours.
    NotOurs = 2,
    /// No place for its view (an empty cell, or another record's).
    NoPlace = 3,
    /// A place of another epoch (a host copy let go, a buffer gone to the
    /// card, ... since it was made).
    PlaceStale = 4,
    /// A slot a list has for itself (a constant buffer made in place).
    Claimed = 5,
    /// Outside the host's slots, or the heap has twins.
    Outside = 6,
}

impl Slot {
    fn of(bits: u32) -> Slot {
        match bits {
            0 => Slot::Written,
            1 => Slot::Constant,
            2 => Slot::NotOurs,
            3 => Slot::NoPlace,
            4 => Slot::PlaceStale,
            5 => Slot::Claimed,
            _ => Slot::Outside,
        }
    }
}

/// Bits of a note that number the fill (the rest say [`Slot`]).
const SERIAL_BITS: u32 = 28;
const SERIAL_MASK: u32 = (1 << SERIAL_BITS) - 1;
/// The number of no fill: a slot of a table given from outside, written by our
/// device where the title copies into it (`crate::tablesrest`).
pub(crate) const OUTSIDE: u32 = SERIAL_MASK;

/// A slot's note: the fill's number and what became of the slot.
pub(crate) fn note_of(serial: u32, slot: Slot) -> u32 {
    (serial & SERIAL_MASK) | (slot as u32) << SERIAL_BITS
}

/// The fill's number and what became of the slot ([`note_of`]); 0 numbers no
/// fill.
pub(crate) fn note_parts(note: u32) -> (u32, Slot) {
    (note & SERIAL_MASK, Slot::of(note >> SERIAL_BITS))
}

/// Why a table went the old way at its bind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Why {
    /// No note of a fill at its first slot (a table given from outside, or of
    /// another heap; one filled before the switch).
    NotFilled = 0,
    /// Constants read through the table (not root views).
    Constants,
    /// A shader that picks slots by an index.
    Indexed,
    /// A buffer gone to the card, or another buffer over the memory, since
    /// the fill.
    Moved,
    /// A slot whose view had no place at the fill.
    NoPlace,
    /// A slot whose place was of another epoch at the fill.
    PlaceStale,
    /// A slot whose record is not ours, or that a list has for itself.
    NotOurs,
    /// A slot written since the fill (another fill, or the old path), or
    /// whose view is gone.
    Changed,
    /// Not a view heap of the title's laid out one for one.
    Heap,
}

const WHYS: usize = Why::Heap as usize + 1;

/// The rule for a table at its bind (pure): its first slot's note `first`,
/// whether a buffer moved since the fill, and the notes and kinds of the
/// entries it reads (`constant`: read as a root view, so not through the
/// table). `Ok`: every entry the table reads was written by that fill.
pub(crate) fn rule(first: u32, moved: bool, entries: impl IntoIterator<Item = (u32, bool)>) -> Result<(), Why> {
    let (serial, _) = note_parts(first);
    if serial == 0 {
        return Err(Why::NotFilled);
    }
    if moved {
        return Err(Why::Moved);
    }
    for (note, constant) in entries {
        if constant {
            continue;
        }
        let (of, slot) = note_parts(note);
        if of != serial {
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
    }
    Ok(())
}

/// What may move a filled table's views before its bind (bindholders'
/// rule, whose check found no other): buffers gone to the card, another
/// buffer object over the memory. Its low 32 bits.
pub(crate) fn moves() -> u32 {
    crate::cardonly::promotions().wrapping_add(crate::shadow::answers_moved()) as u32
}

pub(crate) struct Notes {
    pub(crate) start: u64,
    count: u32,
    /// Per slot: [`note_of`] the latest fill that named it.
    slot: Box<[AtomicU32]>,
    /// Per first slot of a table: the fill's number (as a note of
    /// [`Slot::Written`]).
    first: Box<[AtomicU32]>,
    /// Per first slot of a table: [`moves`] at its fill.
    moved: Box<[AtomicU32]>,
}

static NOTES: std::sync::OnceLock<Option<Notes>> = std::sync::OnceLock::new();
static SERIAL: AtomicU32 = AtomicU32::new(0);

/// The notes, for the heap port 2 adopted, once it is.
pub(crate) fn notes() -> Option<&'static Notes> {
    if let Some(notes) = NOTES.get() {
        return notes.as_ref();
    }
    let (start, len) = crate::port_descriptors::marked_heap()?;
    NOTES
        .get_or_init(|| {
            let count = u32::try_from(len / 32).ok()?;
            let cells = || (0..count).map(|_| AtomicU32::new(0)).collect::<Box<[_]>>();
            // (Never freed: a fill may be noting while anything goes. Twelve
            // bytes a slot: 11.4 MB for 950,272.)
            Some(Notes { start, count, slot: cells(), first: cells(), moved: cells() })
        })
        .as_ref()
}

impl Notes {
    /// A new fill's number (never 0, never [`OUTSIDE`]).
    pub(crate) fn serial() -> u32 {
        loop {
            let n = SERIAL.fetch_add(1, Relaxed).wrapping_add(1) & SERIAL_MASK;
            if n != 0 && n != OUTSIDE {
                return n;
            }
        }
    }

    /// A slot of a table given from outside (`crate::tablesrest`) was written
    /// by our device and became `slot`: its note, and what may move its view
    /// ([`moves`]) as it is now.
    pub(crate) fn put_outside(&self, index: u32, slot: Slot) {
        if let (Some(cell), Some(m)) = (self.slot.get(index as usize), self.moved.get(index as usize)) {
            m.store(moves(), Relaxed);
            cell.store(note_of(OUTSIDE, slot), Release);
        }
    }

    /// The note of slot `index` written as [`Notes::put_outside`] wrote it,
    /// and whether something moved since.
    pub(crate) fn outside(&self, index: u32) -> (u32, bool) {
        let note = self.slot(index);
        let then = self.moved.get(index as usize).map_or(0, |c| c.load(Relaxed));
        (note, then != moves())
    }

    /// Slot `index` holds a record no fill or device write told of (found by
    /// renderer port 2's fallback): no table that reads it is bound as filled.
    pub(crate) fn forget(&self, index: u32) {
        self.put(index, 0);
    }

    pub(crate) fn count(&self) -> u32 {
        self.count
    }

    pub(crate) fn put(&self, index: u32, note: u32) {
        if let Some(cell) = self.slot.get(index as usize) {
            cell.store(note, Release);
        }
    }

    /// The table at `first` was filled as fill `serial` (after its slots).
    pub(crate) fn filled(&self, first: u32, serial: u32) {
        if let (Some(f), Some(m)) = (self.first.get(first as usize), self.moved.get(first as usize)) {
            m.store(moves(), Relaxed);
            f.store(note_of(serial, Slot::Written), Release);
        }
    }

    pub(crate) fn slot(&self, index: u32) -> u32 {
        self.slot.get(index as usize).map_or(0, |c| c.load(Acquire))
    }

    /// The table's note at `first` and whether something moved since.
    pub(crate) fn first(&self, first: u32) -> (u32, bool) {
        let note = self.first.get(first as usize).map_or(0, |c| c.load(Acquire));
        let then = self.moved.get(first as usize).map_or(0, |c| c.load(Relaxed));
        (note, then != moves())
    }
}

// ---------------------------------------------------------------------------
// The check (`VICTORY_TABLES_AT_FILL_CHECK=<n>`, 0 by default).

/// Every how many fills a thread checks one (0: none): each slot written is
/// made the old way too and compared with what was copied; and every how many
/// binds the table's records are read and compared with what the fill wrote.
pub(crate) fn check_every() -> u64 {
    static EVERY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *EVERY.get_or_init(|| std::env::var("VICTORY_TABLES_AT_FILL_CHECK").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

thread_local! {
    static TURNS: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
}

/// Whether this thread's next fill is checked.
pub(crate) fn check_fill_now() -> bool {
    let every = check_every();
    every > 0
        && TURNS.with(|t| {
            let (f, b) = t.get();
            t.set((f + 1, b));
            (f + 1) % every == 0
        })
}

/// Whether this thread's next bind of a filled table is checked.
pub(crate) fn check_bind_now() -> bool {
    let every = check_every();
    every > 0
        && TURNS.with(|t| {
            let (f, b) = t.get();
            t.set((f, b + 1));
            (b + 1) % every == 0
        })
}

macro_rules! fill_once {
    ($($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!($($arg)*));
    }};
}
pub(crate) use fill_once;

/// A descriptor of a heap of ours the card does not see, for the check's
/// making, while the guard is held.
pub(crate) fn scratch() -> Option<(windows::Win32::Graphics::Direct3D12::D3D12_CPU_DESCRIPTOR_HANDLE, std::sync::MutexGuard<'static, ()>)> {
    use windows::Win32::Graphics::Direct3D12::*;
    struct Scratch {
        _heap: ID3D12DescriptorHeap,
        at: D3D12_CPU_DESCRIPTOR_HANDLE,
        lock: std::sync::Mutex<()>,
    }
    // SAFETY: a COM object the device made, free-threaded; written under the lock.
    unsafe impl Send for Scratch {}
    // SAFETY: as above.
    unsafe impl Sync for Scratch {}
    static SCRATCH: std::sync::OnceLock<Option<Scratch>> = std::sync::OnceLock::new();
    let s = SCRATCH
        .get_or_init(|| {
            let host = crate::host::host()?;
            // SAFETY: plain object creation and a query.
            unsafe {
                let heap: ID3D12DescriptorHeap = host
                    .device
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 1, ..Default::default() })
                    .ok()?;
                let at = heap.GetCPUDescriptorHandleForHeapStart();
                Some(Scratch { _heap: heap, at, lock: std::sync::Mutex::new(()) })
            }
        })
        .as_ref()?;
    Some((s.at, s.lock.lock().unwrap_or_else(|e| e.into_inner())))
}

// ---------------------------------------------------------------------------
// Counts.

#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Count {
    Fills,
    FillsNoted,
    /// Fills not noted: outside the heap, no layout, the descriptor size.
    FillsOutside,
    SlotsNamed,
    SlotsWritten,
    /// Of them, a slot the same record had made already (nothing copied).
    SlotsShown,
    SlotsConstant,
    SlotsNotOurs,
    SlotsNoPlace,
    SlotsStale,
    SlotsClaimed,
    SlotsOutside,
    FillCycles,
    /// Fills noted at once at their first slot the fill could not write
    /// (`VICTORY_TABLES_AT_FILL_STOP`).
    FillsStopped,
    Binds,
    BindsAtFill,
    EntriesReadied,
    BindCycles,
    CheckedFills,
    CheckedSlots,
    CheckBytes,
    CheckKept,
    CheckNotMade,
    CheckedBinds,
    CheckRecords,
}

const COUNTS: usize = Count::CheckRecords as usize + 1;
static SUMS: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
static FELL: [AtomicU64; WHYS] = [const { AtomicU64::new(0) }; WHYS];

thread_local! {
    static OWN: std::cell::Cell<([u64; COUNTS], u32)> = const { std::cell::Cell::new(([0; COUNTS], 0)) };
}

pub(crate) fn count(what: Count, n: u64) {
    if n == 0 {
        return;
    }
    let urgent = matches!(what, Count::CheckBytes | Count::CheckKept | Count::CheckNotMade | Count::CheckRecords);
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

/// A table went the old way at its bind, for `why`.
pub(crate) fn fell_back(why: Why) {
    FELL[why as usize].fetch_add(1, Relaxed);
    crate::portline::add(crate::portline::Fig::TablesFellBack, 1);
    crate::portline::add(
        match why {
            Why::NotFilled => crate::portline::Fig::FellNotFilled,
            Why::NoPlace => crate::portline::Fig::FellNoPlace,
            Why::PlaceStale => crate::portline::Fig::FellPlaceStale,
            Why::Moved => crate::portline::Fig::FellMoved,
            Why::Constants => crate::portline::Fig::FellShader,
            // (A slot picked by an index that the fill did not write, or the
            // bind that computes the index off: `crate::tablesrest`.)
            Why::Indexed => crate::portline::Fig::FellIndex,
            Why::NotOurs | Why::Changed | Why::Heap => crate::portline::Fig::FellOther,
        },
        1,
    );
}

/// A table was bound as the fill wrote it.
pub(crate) fn bound_at_fill() {
    count(Count::BindsAtFill, 1);
    crate::portline::add(crate::portline::Fig::TablesAtFill, 1);
}

pub(crate) fn cycles() -> u64 {
    // SAFETY: every x86-64 processor has it.
    unsafe { core::arch::x86_64::_rdtsc() }
}

pub(crate) fn per_ms() -> f64 {
    static PER: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *PER.get_or_init(|| {
        let (t, c) = (std::time::Instant::now(), cycles());
        std::thread::sleep(std::time::Duration::from_millis(20));
        (cycles().wrapping_sub(c)) as f64 / (t.elapsed().as_secs_f64() * 1000.0)
    })
}

/// With the frame line: per frame over `frames`. Nothing unless asked for.
pub(crate) fn line(frames: f64) {
    if !wanted() || frames <= 0.0 {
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
    let f: Vec<f64> = FELL.iter().map(|s| s.swap(0, Relaxed) as f64 / frames).collect();
    let c = |k: Count| n[k as usize];
    let w = |k: Why| f[k as usize];
    tracing::info!(
        "tables at fill per frame (VICTORY_TABLES_AT_FILL now {}): fills {:.0}, noted {:.0}, not noted {:.0}; slots named {:.0}, written from a place {:.0} \
         (of them shown already {:.0}), not written: constant {:.0}, not ours {:.0}, no place {:.0}, place of another epoch {:.0}, claimed by a list {:.0}, outside {:.0}; \
         {:.3} ms of the title's threads in the fill; binds {:.0}, bound as filled {:.0} ({:.0} entries made ready), {:.3} ms in those binds; \
         fell back: not filled {:.0}, constants through the table {:.0}, picked by index {:.0}, moved since the fill {:.0}, no place {:.0}, place stale {:.0}, \
         not ours {:.0}, changed since the fill {:.0}, heap {:.0}; check: fills {:.0} ({:.0} slots), bytes {:.0}, resource {:.0}, not made {:.0}; binds {:.0}, records {:.0}",
        if used() { "on" } else { "off" },
        c(Count::Fills),
        c(Count::FillsNoted),
        c(Count::FillsOutside),
        c(Count::SlotsNamed),
        c(Count::SlotsWritten),
        c(Count::SlotsShown),
        c(Count::SlotsConstant),
        c(Count::SlotsNotOurs),
        c(Count::SlotsNoPlace),
        c(Count::SlotsStale),
        c(Count::SlotsClaimed),
        c(Count::SlotsOutside),
        c(Count::FillCycles) / per_ms(),
        c(Count::Binds),
        c(Count::BindsAtFill),
        c(Count::EntriesReadied),
        c(Count::BindCycles) / per_ms(),
        w(Why::NotFilled),
        w(Why::Constants),
        w(Why::Indexed),
        w(Why::Moved),
        w(Why::NoPlace),
        w(Why::PlaceStale),
        w(Why::NotOurs),
        w(Why::Changed),
        w(Why::Heap),
        c(Count::CheckedFills),
        c(Count::CheckedSlots),
        c(Count::CheckBytes),
        c(Count::CheckKept),
        c(Count::CheckNotMade),
        c(Count::CheckedBinds),
        c(Count::CheckRecords),
    );
    if stop_at_first() || c(Count::FillsStopped) > 0.0 {
        tracing::info!(
            "tables at fill per frame: {:.0} fills stopped at their first slot without a place (VICTORY_TABLES_AT_FILL_STOP now {})",
            c(Count::FillsStopped),
            if stop_at_first() { "on" } else { "off" },
        );
    }
}

/// Whether a fill that cannot write one of its slots is noted at once and
/// does no other work (`VICTORY_TABLES_AT_FILL_STOP`; off by default;
/// `crate::opted!`, so `VICTORY_AB` can alternate it).
pub(crate) fn stop_at_first() -> bool {
    crate::opted!("VICTORY_TABLES_AT_FILL_STOP")
}

// ---------------------------------------------------------------------------
// The fill.

/// The most slots of a table taken (the title's largest seen: 185).
const MOST: u32 = 1024;

/// The title has filled the table at `table` by the layout at `layout`
/// (graphics: `kind` 0, compute: 1), on its own thread, right after the
/// filler returned (`crate::tablefill::filled`).
pub(crate) fn filled(table: u64, layout: u64, kind: u32) {
    if kind > 1 || !used() {
        return;
    }
    let began = cycles();
    let _span = crate::timeline::span("tables at fill: a table written where the title filled it");
    count(Count::Fills, 1);
    if layout == 0 || !crate::tablefill::descriptor_size_ok() {
        count(Count::FillsOutside, 1);
        return;
    }
    let Some(notes) = notes() else {
        count(Count::FillsOutside, 1);
        return;
    };
    // SAFETY: the layout the filler has just read: its slot count at +8
    // (read by the title for the allocation, `+0x248c3f4`) and its three
    // runs' counts at +0xb, +0xd, +0xf, entries from +0x18.
    let (slots, counts) = unsafe { (u32::from(((layout + 8) as *const u16).read_unaligned()), [0xb, 0xd, 0xf].map(|o| u32::from(((layout + o) as *const u8).read()))) };
    let Some(first) = first_slot(table, notes.start, notes.count(), slots).filter(|_| slots <= MOST) else {
        count(Count::FillsOutside, 1);
        return;
    };
    let named = counts.iter().sum::<u32>();
    let serial = Notes::serial();
    let check = check_fill_now();
    // A table one of whose slots the fill cannot write goes the old way at
    // its bind (every slot it reads must be the fill's): with
    // `VICTORY_TABLES_AT_FILL_STOP`, such a table is found by a look at each
    // slot first (no copy, no hold, no note of a buffer), and noted at once
    // with the reason at every slot it names, so nothing of the fill's work is
    // done for a table its bind will make again.
    if stop_at_first() {
        let stopped = crate::descriptor::with_heap_at(table, |host| {
            let mut e = layout + 0x18;
            for _ in 0..named {
                // SAFETY: an entry of the layout the filler has just read.
                let entry = unsafe { (e as *const u32).read_unaligned() };
                e += 4;
                let k = entry_slot(entry);
                if k >= slots {
                    continue;
                }
                let words = crate::ownbuf::record_words(table + u64::from(k) * 32);
                if let Some(why) = host.fill_probe(first + k, words) {
                    if matches!(why, Slot::NoPlace | Slot::PlaceStale) {
                        crate::viewplace::fill_missed(words, why == Slot::PlaceStale);
                    }
                    return Some(why);
                }
            }
            None
        });
        if let Some(Some(why)) = stopped {
            let mut e = layout + 0x18;
            for _ in 0..named {
                // SAFETY: as above.
                let entry = unsafe { (e as *const u32).read_unaligned() };
                e += 4;
                let k = entry_slot(entry);
                if k < slots {
                    notes.put(first + k, note_of(serial, why));
                }
            }
            notes.filled(first, serial);
            count(Count::FillsNoted, 1);
            count(Count::FillsStopped, 1);
            count(Count::SlotsNamed, u64::from(named));
            count(Count::FillCycles, cycles().wrapping_sub(began));
            return;
        }
    }
    let done = crate::descriptor::with_heap_at(table, |host| {
        let mut e = layout + 0x18;
        for _ in 0..named {
            // SAFETY: an entry of the layout the filler has just read.
            let entry = unsafe { (e as *const u32).read_unaligned() };
            e += 4;
            let k = entry_slot(entry);
            if k >= slots {
                continue;
            }
            let index = first + k;
            count(Count::SlotsNamed, 1);
            crate::tablereads::read(crate::tablereads::Site::TableFill, table + u64::from(k) * 32, 12);
            // (Through the side store where the heap lies on the owned
            // buffer's mapping, `crate::ownbuf::records`.)
            let words = crate::ownbuf::record_words(table + u64::from(k) * 32);
            let slot = host.fill_slot(index, words, check);
            count(
                match slot {
                    Slot::Written => Count::SlotsWritten,
                    Slot::Constant => Count::SlotsConstant,
                    Slot::NotOurs => Count::SlotsNotOurs,
                    Slot::NoPlace => Count::SlotsNoPlace,
                    Slot::PlaceStale => Count::SlotsStale,
                    Slot::Claimed => Count::SlotsClaimed,
                    Slot::Outside => Count::SlotsOutside,
                },
                1,
            );
            notes.put(index, note_of(serial, slot));
        }
    });
    if done.is_some() {
        notes.filled(first, serial);
        count(Count::FillsNoted, 1);
        if check {
            count(Count::CheckedFills, 1);
        }
    } else {
        count(Count::FillsOutside, 1);
    }
    count(Count::FillCycles, cycles().wrapping_sub(began));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_heap_and_the_host_heap_by_arithmetic() {
        // Measured: 360,448 slots of views and samplers, 216 blocks.
        assert_eq!(title_slots(360_448, 216), 1_245_184);
        // This card: a heap of 1,000,000, the null slot 999,999.
        assert_eq!(blocks_that_fit(360_448, 999_999, FLOOR), 148);
        assert_eq!(title_slots(360_448, DEFAULT_BLOCKS), 950_272);
        assert_eq!(one_to_one(950_272, 999_999, FLOOR), Some(49_727));
        assert_eq!(one_to_one(1_245_184, 999_999, FLOOR), None, "the title's own pool does not fit");
        assert_eq!(one_to_one(980_000, 999_999, FLOOR), None, "too few dynamic slots left");
        assert!(title_slots(360_448, blocks_that_fit(360_448, 999_999, FLOOR)) + FLOOR <= 999_999);
    }

    #[test]
    fn a_table_lies_on_a_slot_and_wholly_in_the_heap() {
        let start = 0x3859_0000;
        assert_eq!(first_slot(start + 32 * 360_448, start, 950_272, 7), Some(360_448));
        assert_eq!(first_slot(start + 32 * 950_265, start, 950_272, 7), Some(950_265), "the last seven");
        assert_eq!(first_slot(start + 32 * 950_266, start, 950_272, 7), None, "past the end");
        assert_eq!(first_slot(start + 16, start, 950_272, 1), None, "not on a slot");
        assert_eq!(first_slot(start - 32, start, 950_272, 1), None, "before");
        assert_eq!(first_slot(start, start, 950_272, 0), None, "no slots");
    }

    #[test]
    fn a_layout_entry_names_the_slot_the_filler_writes() {
        // The filler stores at table + ((e >> 11) & 0x7fe0): bits 16..26 the slot.
        assert_eq!(entry_slot(0), 0);
        assert_eq!(entry_slot(5 << 16 | 0x7ff), 5);
        assert_eq!(entry_slot(0x3ff << 16), 0x3ff);
        assert_eq!(entry_slot(1 << 15), 0, "bit 15 is the low half of the 32-byte step");
    }

    #[test]
    fn notes_keep_the_fill_and_what_became_of_the_slot() {
        for slot in [Slot::Written, Slot::Constant, Slot::NotOurs, Slot::NoPlace, Slot::PlaceStale, Slot::Claimed, Slot::Outside] {
            assert_eq!(note_parts(note_of(12_345, slot)), (12_345, slot));
            assert_eq!(note_parts(note_of(SERIAL_MASK, slot)), (SERIAL_MASK, slot));
        }
        assert_eq!(note_parts(0).0, 0, "no fill");
        // A fill's number past its bits wraps, never to 0, and never takes
        // the number of the outside tables' slots.
        SERIAL.store(SERIAL_MASK - 2, Relaxed);
        let a = Notes::serial();
        let b = Notes::serial();
        assert_eq!(a, SERIAL_MASK - 1);
        assert_ne!(b, OUTSIDE);
        assert_ne!(b, 0);
    }

    #[test]
    fn the_fall_back_rule() {
        let s = 77;
        let w = note_of(s, Slot::Written);
        // Every entry read written by the table's own fill.
        assert_eq!(rule(w, false, [(w, false), (w, false)]), Ok(()));
        // A constant buffer read as a root view is not read through the table.
        assert_eq!(rule(w, false, [(w, false), (note_of(s, Slot::Constant), true)]), Ok(()));
        assert_eq!(rule(w, false, [(note_of(s, Slot::Constant), false)]), Err(Why::Constants));
        assert_eq!(rule(0, false, [(w, false)]), Err(Why::NotFilled));
        assert_eq!(rule(w, true, [(w, false)]), Err(Why::Moved));
        assert_eq!(rule(w, false, [(w, false), (note_of(s, Slot::NoPlace), false)]), Err(Why::NoPlace));
        assert_eq!(rule(w, false, [(note_of(s, Slot::PlaceStale), false)]), Err(Why::PlaceStale));
        assert_eq!(rule(w, false, [(note_of(s, Slot::NotOurs), false)]), Err(Why::NotOurs));
        assert_eq!(rule(w, false, [(note_of(s, Slot::Claimed), false)]), Err(Why::NotOurs));
        assert_eq!(rule(w, false, [(note_of(s, Slot::Outside), false)]), Err(Why::Heap));
        // A slot another fill wrote since (or never one).
        assert_eq!(rule(w, false, [(note_of(s + 1, Slot::Written), false)]), Err(Why::Changed));
        assert_eq!(rule(w, false, [(0, false)]), Err(Why::Changed));
        // No entries read: nothing to fall back for.
        assert_eq!(rule(w, false, []), Ok(()));
    }
}
