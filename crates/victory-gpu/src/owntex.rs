//! Textures brought up to date by announced writes only (`VICTORY_OWN_TEXTURES`,
//! off by default; `re_notes/owntex.md`).
//!
//! A title texture's host copy is filled from title memory. The old way finds
//! out afterwards that the memory changed: the write watch for private memory,
//! guards on views, a hash of the memory, and looks again after an upload of a
//! texture picked by index. A port does none of that: the bytes come up when
//! something says they are there. Here that something is an **announcement**:
//! every place where the runtime or the title tells the layer that bytes of
//! title memory are there or changed (DirectStorage's page notice at every
//! address showing the page, the end of file reads, mappings and unmappings,
//! the title's "done" and "pages written" words through `crate::ownres`) calls
//! [`announce`], which stamps exactly those bytes (at 4 KiB) with a new epoch.
//! A taken texture is detiled when the newest epoch over its own bytes is newer
//! than the one it was detiled at, and otherwise answered held: no asking, no
//! guard, no hash, no look.
//!
//! Which textures are taken ([`takes`]): those whose memory lies wholly in the
//! tiled heap (both its views, the title's own words at title+0x9e1dac0), the
//! loaded and streamed textures, whose bytes only our DirectStorage writes as
//! far as the title's code is read, **less any memory the title ever locked**
//! ([`locked`]): a lock is how the title starts writing a texture on the
//! processor (Bink's video planes are locked once, at title+0x442f760, and then
//! written every frame with no word), so such memory stays on the old path.
//!
//! The modes:
//! - `1`: as above.
//! - `check`: as `1`, except that one taken texture in
//!   `VICTORY_OWN_TEXTURES_SAMPLE` (16 unless given; by its address, fixed)
//!   stays on the old path, and every change the old path finds is compared
//!   with the announcements. It acts: 15 in 16 of the taken textures follow
//!   the announcements only.
//! - `observe`: nothing is taken; every texture stays on the old path and
//!   every change it finds is compared. A pure observer, but for the cost of
//!   stamping and of a digest of write-watched textures when they are read.
//!
//! A change the old path finds with nothing announced over the texture's bytes
//! since its last read is **unannounced**: counted, logged once per texture
//! address (with the path, the region, the views, a landing near it, the
//! writer if a guard fault named one), and summed per address in a line every
//! five seconds beside the port line.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, RwLock};

use crate::portline::{Fig, add};

/// What the switch asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    On,
    Check,
    Observe,
}

pub(crate) fn mode_of(text: &str) -> Mode {
    match text.trim() {
        "1" => Mode::On,
        t if t.eq_ignore_ascii_case("on") => Mode::On,
        t if t.eq_ignore_ascii_case("check") => Mode::Check,
        t if t.eq_ignore_ascii_case("observe") => Mode::Observe,
        _ => Mode::Off,
    }
}

/// The switch, read once.
pub(crate) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = mode_of(&std::env::var("VICTORY_OWN_TEXTURES").unwrap_or_default());
        if mode != Mode::Off {
            tracing::warn!(
                ?mode,
                sample = sample(),
                "own textures (VICTORY_OWN_TEXTURES): announcements stamped; {}",
                match mode {
                    Mode::Observe => "nothing taken, every change the old path finds compared with them",
                    Mode::Check => "textures wholly in the tiled heap and never locked follow them, a sample stays on the old path and is compared",
                    _ => "textures wholly in the tiled heap and never locked follow them, not watched, guarded, hashed or looked at again",
                }
            );
        }
        mode
    })
}

/// Announcements are stamped.
pub(crate) fn on() -> bool {
    mode() != Mode::Off
}

/// Textures are taken off the old path.
pub(crate) fn acting() -> bool {
    matches!(mode(), Mode::On | Mode::Check)
}

/// Changes the old path finds are compared with the announcements.
pub(crate) fn checking() -> bool {
    matches!(mode(), Mode::Check | Mode::Observe)
}

/// One taken texture in this many stays on the old path in `check` (0: none).
fn sample() -> u64 {
    static N: OnceLock<u64> = OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("VICTORY_OWN_TEXTURES_SAMPLE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(16)
    })
}

/// Whether the texture at `at` is one of the sample ([`sample`]).
pub(crate) fn sampled_by(at: u64, every: u64) -> bool {
    if every == 0 {
        return false;
    }
    // By its 64 KiB block, mixed: textures follow each other in memory.
    let mut x = (at >> 16).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^= x >> 29;
    x.is_multiple_of(every)
}

// ---------------------------------------------------------------------------
// The announcements.

/// Title memory kept: everything the title is given above 4 GiB in the runs
/// read (`re_notes/mirrorlist.md` 0: the tiled heap's two views at
/// 0x100000000 and 0x500000000, the regions from 0x900000000 up to our upload
/// arenas below 0xb40000000). Measured, not a rule: an announcement or a
/// texture outside is not kept, and such a texture is not taken.
pub(crate) const LOW: u64 = 0x1_0000_0000;
pub(crate) const HIGH: u64 = 0xc_0000_0000;
/// A block (the console's page) and the finer grain inside it.
pub(crate) const SHIFT: u32 = 16;
pub(crate) const FINE: u32 = 12;
/// Fine stamps are kept in leaves of this many bytes of addresses, made when
/// first stamped.
const LEAF_SHIFT: u32 = 30;
const FINE_PER_BLOCK: usize = 1 << (SHIFT - FINE);

/// The newest epoch announced over title memory `[low, high)`: per 64 KiB
/// block, the newest announcement that covered it whole (`whole`) and the
/// newest that touched it at all (`any`); per 4 KiB inside a block, the newest
/// that covered only part of the block (`fine`). A range asked about that
/// covers a block whole takes `any`; a part of a block takes `whole` and the
/// fine stamps under that part. So a texture that shares a block with others
/// is not stamped by their announcements (to 4 KiB).
pub(crate) struct Blocks {
    low: u64,
    high: u64,
    whole: Box<[AtomicU64]>,
    any: Box<[AtomicU64]>,
    fine: Box<[OnceLock<Box<[AtomicU64]>>]>,
    epoch: AtomicU64,
}

impl Blocks {
    pub(crate) fn new(low: u64, high: u64) -> Self {
        let n = ((high - low) >> SHIFT) as usize;
        let leaves = ((high - low) >> LEAF_SHIFT).max(1) as usize + 1;
        let zeros = |n: usize| (0..n).map(|_| AtomicU64::new(0)).collect::<Box<[_]>>();
        Self { low, high, whole: zeros(n), any: zeros(n), fine: (0..leaves).map(|_| OnceLock::new()).collect(), epoch: AtomicU64::new(0) }
    }

    /// `[at, at + len)` clipped to the range, as offsets from `low`.
    fn clip(&self, at: u64, len: u64) -> Option<(u64, u64)> {
        let end = at.saturating_add(len.max(1));
        let (from, to) = (at.max(self.low), end.min(self.high));
        (from < to).then(|| (from - self.low, to - self.low))
    }

    fn fine_cell(&self, offset: u64, make: bool) -> Option<&AtomicU64> {
        let leaf = (offset >> LEAF_SHIFT) as usize;
        let slot = self.fine.get(leaf)?;
        let cells = if make {
            slot.get_or_init(|| (0..1usize << (LEAF_SHIFT - FINE)).map(|_| AtomicU64::new(0)).collect())
        } else {
            slot.get()?
        };
        cells.get(((offset & ((1 << LEAF_SHIFT) - 1)) >> FINE) as usize)
    }

    /// Stamps `[at, at + len)` with a new epoch; returns it (0: nothing of it
    /// is kept).
    pub(crate) fn announce(&self, at: u64, len: u64) -> u64 {
        let Some((from, to)) = self.clip(at, len) else {
            return 0;
        };
        let epoch = self.epoch.fetch_add(1, Relaxed) + 1;
        let (first, last) = (from >> SHIFT, (to - 1) >> SHIFT);
        for b in first..=last {
            let (bs, be) = (b << SHIFT, (b + 1) << SHIFT);
            self.any[b as usize].fetch_max(epoch, Relaxed);
            if from <= bs && to >= be {
                self.whole[b as usize].fetch_max(epoch, Relaxed);
            } else {
                let mut f = from.max(bs) >> FINE << FINE;
                while f < to.min(be) {
                    if let Some(cell) = self.fine_cell(f, true) {
                        cell.fetch_max(epoch, Relaxed);
                    }
                    f += 1 << FINE;
                }
            }
        }
        epoch
    }

    /// The newest epoch over `[at, at + len)` (0: never announced), or None if
    /// it does not lie wholly in the range.
    pub(crate) fn generation(&self, at: u64, len: u64) -> Option<u64> {
        if at < self.low || at.saturating_add(len) > self.high {
            return None;
        }
        let (from, to) = self.clip(at, len)?;
        let (first, last) = (from >> SHIFT, (to - 1) >> SHIFT);
        let mut newest = 0;
        for b in first..=last {
            let (bs, be) = (b << SHIFT, (b + 1) << SHIFT);
            if from <= bs && to >= be {
                newest = newest.max(self.any[b as usize].load(Relaxed));
                continue;
            }
            newest = newest.max(self.whole[b as usize].load(Relaxed));
            // Nothing finer was ever stamped there: `any` equals `whole`.
            if self.any[b as usize].load(Relaxed) <= newest {
                continue;
            }
            let mut f = from.max(bs) >> FINE << FINE;
            while f < to.min(be) {
                if let Some(cell) = self.fine_cell(f, false) {
                    newest = newest.max(cell.load(Relaxed));
                }
                f += 1 << FINE;
            }
        }
        Some(newest)
    }
}

const _: () = assert!(FINE_PER_BLOCK == 16);

fn blocks() -> &'static Blocks {
    static BLOCKS: OnceLock<Blocks> = OnceLock::new();
    BLOCKS.get_or_init(|| Blocks::new(LOW, HIGH))
}

/// Who announced, for the five-second line.
#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub(crate) enum Source {
    /// DirectStorage's page notice, or the runtime's write through its own view.
    Filled,
    /// The end of a file read into an address (`watch::KernelWrite` dropped).
    KernelEnd,
    /// `watch::title_memory_written`.
    Written,
    /// A mapping done.
    Remapped,
    /// An unmapping (and the tile table's change of what a page shows).
    Unmapping,
    /// The title's "done" (title+0x50f75c0).
    Done,
    /// The title's "pages written" (title+0x4f65910 with 0).
    Pages,
}
const SOURCES: usize = Source::Pages as usize + 1;
const SOURCE_NAMES: [&str; SOURCES] = ["filled", "file_read_end", "written", "remapped", "unmapping", "done", "pages"];
static BY_SOURCE: [AtomicU64; SOURCES] = [const { AtomicU64::new(0) }; SOURCES];

/// Bytes `[at, at + len)` of title memory are there or changed, at this
/// address (the caller names every address that shows them). Nothing when the
/// switch is off.
pub(crate) fn announce(at: usize, len: usize, from: Source) {
    if !on() || len == 0 {
        return;
    }
    if blocks().announce(at as u64, len as u64) != 0 {
        add(Fig::TexAnnounced, 1);
        BY_SOURCE[from as usize].fetch_add(1, Relaxed);
    }
    // The same bytes at every other address that shows them: a read into the
    // tiled heap's processor view lands in a texture sampled at its card
    // view (run 6: the credit card's picture kept the one before, held at the
    // card view while the new one was read in at the other).
    for (to, n) in other_views_of(at, len, crate::ownres::tiled_heap()) {
        blocks().announce(to as u64, n as u64);
        add(Fig::TexAnnouncedElsewhere, 1);
        // Slots of textures placed there are due again too (taken ones are
        // not looked at after their upload). Not when only observing.
        if acting() {
            crate::descriptor::host::remapped(to, n);
        }
    }
}

/// The other addresses of `[at, at + len)`: its twin in the tiled heap's other
/// view (`heap`: the title's three words), and those the runtime's views show
/// the same pages at (`crate::inplace`), as (address, bytes), joined where
/// they repeat.
fn other_views_of(at: usize, len: usize, heap: Option<(u64, u64, u64)>) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = twin(at as u64, len as u64, heap).into_iter().collect();
    let end = at.saturating_add(len);
    for (page, others) in crate::inplace::shown_elsewhere(at & !0xffff, end) {
        let (lo, hi) = (at.max(page), end.min(page + 0x1_0000));
        if lo >= hi {
            continue;
        }
        out.extend(others.into_iter().map(|o| (o + (lo - page), hi - lo)));
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// `[at, at + len)` at the tiled heap's other view, if it lies wholly in one.
pub(crate) fn twin(at: u64, len: u64, heap: Option<(u64, u64, u64)>) -> Option<(usize, usize)> {
    let (cpu, size, card) = heap?;
    let end = at.checked_add(len)?;
    if at >= cpu && end <= cpu.saturating_add(size) {
        Some(((at - cpu + card) as usize, len as usize))
    } else if at >= card && end <= card.saturating_add(size) {
        Some(((at - card + cpu) as usize, len as usize))
    } else {
        None
    }
}

/// The newest epoch over a texture's memory, None outside the kept range.
pub(crate) fn generation(at: usize, len: usize) -> Option<u64> {
    blocks().generation(at as u64, len as u64)
}

// ---------------------------------------------------------------------------
// What the title locks stays on the old path.

/// Ranges of the tiled heap the title locked (both views), joined, sorted.
static EXCLUDED: RwLock<Vec<(u64, u64)>> = RwLock::new(Vec::new());
static ANY_EXCLUDED: AtomicBool = AtomicBool::new(false);
static EXCLUDED_BYTES: AtomicU64 = AtomicU64::new(0);

/// Adds `[at, at + len)` to `ranges` (sorted, joined); returns the bytes new.
pub(crate) fn join_in(ranges: &mut Vec<(u64, u64)>, at: u64, len: u64) -> u64 {
    let (mut s, mut e) = (at, at.saturating_add(len));
    if s >= e {
        return 0;
    }
    let i = ranges.partition_point(|r| r.1 < s);
    let mut j = i;
    let mut covered = 0;
    while j < ranges.len() && ranges[j].0 <= e {
        covered += ranges[j].1.min(e).saturating_sub(ranges[j].0.max(s));
        s = s.min(ranges[j].0);
        e = e.max(ranges[j].1);
        j += 1;
    }
    let new = (at.saturating_add(len) - at) - covered;
    ranges.splice(i..j, [(s, e)]);
    new
}

/// Whether `[at, at + len)` meets any range of `ranges` (sorted, joined).
pub(crate) fn meets(ranges: &[(u64, u64)], at: u64, len: u64) -> bool {
    let end = at.saturating_add(len.max(1));
    let i = ranges.partition_point(|r| r.1 <= at);
    ranges.get(i).is_some_and(|r| r.0 < end)
}

pub(crate) fn exclude(at: u64, len: u64, heap: (u64, u64, u64), why: &'static str) {
    let (cpu, size, card) = heap;
    let other = if at >= card && at < card + size { at - card + cpu } else if at >= cpu && at < cpu + size { at - cpu + card } else { return };
    let new = {
        let mut r = EXCLUDED.write().unwrap_or_else(|e| e.into_inner());
        join_in(&mut r, at, len) + join_in(&mut r, other, len)
    };
    if new != 0 {
        ANY_EXCLUDED.store(true, Relaxed);
        EXCLUDED_BYTES.fetch_add(new / 2, Relaxed);
        add(Fig::TexExcludedKib, (new / 2).div_ceil(1024));
        static SAID: AtomicU64 = AtomicU64::new(0);
        if SAID.fetch_add(1, Relaxed) < 50 {
            tracing::info!(
                address = format_args!("{at:#x}"),
                bytes = len,
                why,
                "own textures: tiled-heap memory the title writes on the processor stays on the old path"
            );
        }
    }
}

/// The title's lock returned: it will write `[at, at + size)` (its record),
/// of the object `description` (a texture's memory is read from it).
pub(crate) fn locked(at: usize, size: usize, description: usize) {
    if !on() {
        return;
    }
    // Anywhere, for the comparing log only: whether a change's memory was
    // ever locked (a texture of the pool written under a lock is one the
    // lock-to-unlock span can announce).
    if checking() {
        let mut r = LOCKED_ANYWHERE.write().unwrap_or_else(|e| e.into_inner());
        if size != 0 && r.len() < LOCKED_ANYWHERE_MOST {
            join_in(&mut r, at as u64, size as u64);
        }
        if let Some((memory, len)) = crate::ownres::texture_object_memory(description as u64)
            && r.len() < LOCKED_ANYWHERE_MOST
        {
            join_in(&mut r, memory, len);
        }
    }
    let Some(heap) = crate::ownres::tiled_heap() else {
        return;
    };
    if size != 0 && in_tiled(at as u64, size as u64, heap) {
        exclude(at as u64, size as u64, heap, "a lock's range");
    }
    if let Some((memory, len)) = crate::ownres::texture_object_memory(description as u64)
        && in_tiled(memory, len, heap)
    {
        exclude(memory, len, heap, "a locked texture's memory");
    }
}

/// Every range the title locked, any region (when comparing; bounded).
static LOCKED_ANYWHERE: RwLock<Vec<(u64, u64)>> = RwLock::new(Vec::new());
const LOCKED_ANYWHERE_MOST: usize = 1 << 16;

fn locked_anywhere(at: u64, len: u64) -> bool {
    meets(&LOCKED_ANYWHERE.read().unwrap_or_else(|e| e.into_inner()), at, len)
}

/// The title made an instance list (R5: a buffer over memory another object
/// brought, title+0xad0b5c from title+0x59f9d) at `[at, at + len)`: its
/// processor writes it every so often with no word (title+0x55c76f0's
/// half-float per entity, the matrix stores of title+0x4f14830, the float
/// adds of title+0xa124e0), so its memory stays on the old path for the run.
pub(crate) fn instance_list(at: u64, len: u64) {
    if !on() {
        return;
    }
    if let Some(heap) = crate::ownres::tiled_heap()
        && in_tiled(at, len, heap)
    {
        exclude(at, len, heap, "an instance list (R5)");
    }
}

fn excluded(at: u64, len: u64) -> bool {
    ANY_EXCLUDED.load(Relaxed) && meets(&EXCLUDED.read().unwrap_or_else(|e| e.into_inner()), at, len)
}

// ---------------------------------------------------------------------------
// Which textures are taken.

/// Whether `[at, at + len)` lies wholly in one view of the tiled heap
/// (`cpu`, `size`, `card`: the title's three words).
pub(crate) fn in_tiled(at: u64, len: u64, (cpu, size, card): (u64, u64, u64)) -> bool {
    let end = at.saturating_add(len);
    let inside = |base: u64| at >= base && end <= base.saturating_add(size);
    len != 0 && (inside(cpu) || inside(card))
}

/// Whether the switch takes the texture at `[at, at + len)` off the old path:
/// acting, wholly in the tiled heap, never locked, and not one of `check`'s
/// sample.
pub(crate) fn takes(at: usize, len: usize) -> bool {
    if !acting() {
        return false;
    }
    let Some(heap) = crate::ownres::tiled_heap() else {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                "own textures: the tiled heap's words are not known (VICTORY_OWN_RESOURCES not set, or its patches are not in): no texture is taken"
            )
        });
        return false;
    };
    if !in_tiled(at as u64, len as u64, heap) || excluded(at as u64, len as u64) {
        return false;
    }
    !(mode() == Mode::Check && sampled_by(at as u64, sample()))
}

// ---------------------------------------------------------------------------
// The epoch a taken texture's host copy holds, in its "held" digest.

/// Marks a held digest that is an epoch, not a digest (only taken textures
/// keep such; see `texture.rs` `unchanged`).
pub(crate) const EPOCH_MARK: u128 = 1 << 127;

pub(crate) fn epoch_digest(epoch: u64) -> u128 {
    EPOCH_MARK | u128::from(epoch)
}

pub(crate) fn digest_epoch(held: u128) -> Option<u64> {
    (held & EPOCH_MARK != 0 && held >> 64 == EPOCH_MARK >> 64).then_some(held as u64)
}

/// Whether the host copy of the texture at `[at, at + len)` that holds epoch
/// `held` holds what is announced now: nothing announced since.
pub(crate) fn unchanged_since(at: usize, len: usize, held: u64) -> bool {
    let same = generation(at, len) == Some(held);
    if same {
        add(Fig::TexHeld, 1);
    }
    same
}

// ---------------------------------------------------------------------------
// Counts on the paths (into the port line).

/// A taken texture was detiled because its memory was announced; or answered
/// held because nothing was.
pub(crate) fn detiled(bytes: usize) {
    add(Fig::TexAnnouncedDetiled, 1);
    add(Fig::TexAnnouncedKib, (bytes as u64).div_ceil(1024));
}

pub(crate) fn held() {
    add(Fig::TexHeld, 1);
}

/// A texture's refresh went the old way.
pub(crate) fn old_path() {
    add(Fig::TexOldPath, 1);
}

/// A texture's refresh asked the write watch (`guarded`: and its guards).
pub(crate) fn asked(guarded: bool) {
    add(if guarded { Fig::TexGuardAsks } else { Fig::TexWatchAsks }, 1);
}

/// Bytes of title memory hashed for a texture (refresh or look).
pub(crate) fn hashed(bytes: usize) {
    add(Fig::TexHashedKib, (bytes as u64).div_ceil(1024));
}

/// A look after an upload was made, or a fingerprint taken for one.
pub(crate) fn looked() {
    add(Fig::TexLooks, 1);
}

/// Whether the texture pass looks again at the slot whose texture is at
/// `[at, at + len)` after its upload: not for a taken one.
pub(crate) fn looks_after_upload(at: u64, len: u64) -> bool {
    !takes(at as usize, len as usize)
}

// ---------------------------------------------------------------------------
// Comparing: changes found by the old path against the announcements.

/// The last instruction that faulted on a guarded block (when comparing), by
/// block; bounded.
static WRITERS: Mutex<Option<HashMap<u64, usize>>> = Mutex::new(None);
const WRITERS_MOST: usize = 1 << 16;

/// The guards' handler opened a block for a write at `at` by `instruction`.
pub(crate) fn faulted(at: usize, instruction: usize) {
    if !checking() {
        return;
    }
    let mut w = WRITERS.lock().unwrap_or_else(|e| e.into_inner());
    let w = w.get_or_insert_with(HashMap::new);
    if w.len() >= WRITERS_MOST {
        w.clear();
    }
    w.insert(at as u64 >> SHIFT, instruction);
}

/// The last writer named for the texture's blocks or for the blocks of the
/// other addresses that show its pages.
fn writer_of(at: u64, len: u64) -> Option<usize> {
    let mut blocks: Vec<u64> = (at >> SHIFT..=(at + len.max(1) - 1) >> SHIFT).collect();
    for (_, others) in crate::inplace::shown_elsewhere(at as usize & !0xffff, (at + len) as usize) {
        blocks.extend(others.into_iter().map(|o| o as u64 >> SHIFT));
    }
    let w = WRITERS.lock().unwrap_or_else(|e| e.into_inner());
    let w = w.as_ref()?;
    blocks.iter().find_map(|b| w.get(b).copied())
}

/// An instruction as `title+0x...` when it lies in the image, else its address.
fn writer_name(at: usize) -> String {
    match crate::callers::in_title(at) {
        Some(o) => format!("title+{o:#x}"),
        None => format!("{at:#x}"),
    }
}

/// What a change found by the old path was, given the epoch over the
/// texture's bytes at its last read (`then`) and now (`now`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// Something was announced over its bytes since its last read.
    Announced,
    /// Nothing was: the switch would have missed it.
    Unannounced,
    /// No read to compare with yet (its first), or outside the kept range.
    First,
}

pub(crate) fn judge(then: Option<u64>, now: Option<u64>) -> Change {
    match (then, now) {
        (Some(then), Some(now)) if now > then => Change::Announced,
        (Some(_), Some(_)) => Change::Unannounced,
        _ => Change::First,
    }
}

/// Per texture address: unannounced changes, its bytes, the path that found
/// it first, whether in the world, whether in the tiled heap.
#[derive(Clone, Debug)]
struct Unannounced {
    count: u64,
    bytes: usize,
    how: &'static str,
    tiled: bool,
    writer: Option<usize>,
}
static BY_ADDRESS: Mutex<Option<HashMap<usize, Unannounced>>> = Mutex::new(None);
const ADDRESSES_MOST: usize = 1 << 14;
static UNANNOUNCED_ALL: AtomicU64 = AtomicU64::new(0);
static ANNOUNCED_ALL: AtomicU64 = AtomicU64::new(0);

/// The old path found the bytes of the texture at `[at, at + len)` changed
/// (`then`: the epoch over its bytes at its last read). `how` names the path.
pub(crate) fn changed(at: usize, len: usize, then: Option<u64>, how: &'static str) -> Change {
    if !checking() {
        return Change::First;
    }
    let change = judge(then, generation(at, len));
    match change {
        Change::Announced => {
            add(Fig::TexChangesAnnounced, 1);
            ANNOUNCED_ALL.fetch_add(1, Relaxed);
        }
        Change::Unannounced => {
            add(Fig::TexUnannounced, 1);
            UNANNOUNCED_ALL.fetch_add(1, Relaxed);
            let tiled = crate::ownres::tiled_heap().is_some_and(|h| in_tiled(at as u64, len as u64, h));
            let first = {
                let mut map = BY_ADDRESS.lock().unwrap_or_else(|e| e.into_inner());
                let map = map.get_or_insert_with(HashMap::new);
                let full = map.len() >= ADDRESSES_MOST;
                match map.get_mut(&at) {
                    Some(e) => {
                        e.count += 1;
                        false
                    }
                    None if !full => {
                        map.insert(at, Unannounced { count: 1, bytes: len, how, tiled, writer: None });
                        true
                    }
                    None => false,
                }
            };
            // The writer, looked up at every change until one is named.
            let writer = writer_of(at as u64, len as u64);
            if let Some(w) = writer
                && let Some(e) = BY_ADDRESS.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|m| m.get_mut(&at))
            {
                e.writer = Some(w);
            }
            // No writer yet for a tiled-heap texture on the old path without
            // guards (a look, a hash through the tile table): its blocks are
            // guarded once, so that the next write faults and is named.
            if first && writer.is_none() && tiled && !excluded(at as u64, len as u64) {
                let _ = crate::watch::writes(at, at + len, true);
                add(Fig::TexWriterTraps, 1);
            }
            if first {
                let elsewhere = crate::inplace::shown_elsewhere(at & !0xffff, at + len).len();
                tracing::warn!(
                    address = format_args!("{at:#x}"),
                    bytes = len,
                    path = how,
                    in_tiled_heap = tiled,
                    left_out = excluded(at as u64, len as u64),
                    locked_anywhere = locked_anywhere(at as u64, len as u64),
                    blocks_shown_elsewhere = elsewhere,
                    // A writer of ours that announces nothing: the relay's
                    // landing of what shaders wrote.
                    landed_in_last_64_frames = crate::watch::landed_lately(at, len, 64),
                    writer = writer.map_or_else(|| "no guard fault on its blocks or their other views".to_owned(), writer_name),
                    "own textures check: a texture's bytes changed with nothing announced over them since its last read (logged once per address; counts in the five-second line)"
                );
            }
        }
        Change::First => {}
    }
    change
}

/// The five-second line (called beside the port line): announcements by
/// source, locked memory left out, and the unannounced changes per address
/// since the start, the busiest first.
pub(crate) fn line(when: &str) {
    if !on() {
        return;
    }
    let sources: Vec<String> = SOURCE_NAMES.iter().zip(&BY_SOURCE).map(|(n, c)| format!("{n}={}", c.load(Relaxed))).collect();
    let mut top: Vec<(usize, Unannounced)> =
        BY_ADDRESS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|m| m.iter().map(|(a, e)| (*a, e.clone())).collect()).unwrap_or_default();
    top.sort_by(|a, b| b.1.count.cmp(&a.1.count).then(a.0.cmp(&b.0)));
    let addresses = top.len();
    let tiled_changes: u64 = top.iter().filter(|t| t.1.tiled).map(|t| t.1.count).sum();
    let open: Vec<(usize, Unannounced)> = top
        .iter()
        .filter(|(a, e)| e.tiled && !excluded(*a as u64, e.bytes as u64))
        .take(40)
        .cloned()
        .collect();
    let open_changes: u64 = top.iter().filter(|(a, e)| e.tiled && !excluded(*a as u64, e.bytes as u64)).map(|t| t.1.count).sum();
    let describe = |(a, e): &(usize, Unannounced)| {
        format!(
            "{a:#x}:{}x{}B:{}{}{}{}",
            e.count,
            e.bytes,
            e.how.replace(' ', "_"),
            if e.tiled { ":tiled" } else { "" },
            if locked_anywhere(*a as u64, e.bytes as u64) { ":locked" } else { "" },
            e.writer.map(|w| format!(":by_{}", writer_name(w))).unwrap_or_default()
        )
    };
    let open_shown: Vec<String> = open.iter().map(describe).collect();
    let shown: Vec<String> = top
        .iter()
        .take(12)
        .map(|(a, e)| {
            format!(
                "{a:#x}:{}x{}B:{}{}{}",
                e.count,
                e.bytes,
                e.how.replace(' ', "_"),
                if e.tiled { ":tiled" } else { "" },
                e.writer.map(|w| format!(":by_{}", writer_name(w))).unwrap_or_default()
            )
        })
        .collect();
    tracing::info!(
        "own textures since the start: announced {} | memory left out (locked, instance lists) {} KiB | compared changes: announced {}, unannounced {} ({} of them in the tiled heap, {} of those not left out) over {} addresses | tiled, not left out: {} | busiest: {} | when={}",
        sources.join(" "),
        EXCLUDED_BYTES.load(Relaxed) / 1024,
        ANNOUNCED_ALL.load(Relaxed),
        UNANNOUNCED_ALL.load(Relaxed),
        tiled_changes,
        open_changes,
        addresses,
        if open_shown.is_empty() { "none".to_owned() } else { open_shown.join(" ") },
        if shown.is_empty() { "none".to_owned() } else { shown.join(" ") },
        when.replace(' ', "_")
    );
}

/// The epochs over the memory of slots uploaded and looked at again, by
/// address (bounded; when comparing).
static UPLOADED: Mutex<Option<HashMap<u64, u64>>> = Mutex::new(None);

/// The texture pass took a fingerprint of `[at, at + len)` at an upload.
pub(crate) fn printed(at: u64, len: u64) {
    if !checking() {
        return;
    }
    let Some(now) = generation(at as usize, len as usize) else {
        return;
    };
    let mut u = UPLOADED.lock().unwrap_or_else(|e| e.into_inner());
    let u = u.get_or_insert_with(HashMap::new);
    if u.len() >= WRITERS_MOST {
        u.clear();
    }
    u.insert(at, now);
}

/// A look found the slot's texture at `[at, at + len)` changed.
pub(crate) fn look_changed(at: u64, len: u64) {
    if !checking() {
        return;
    }
    let then = UPLOADED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|u| u.get(&at).copied());
    changed(at as usize, len as usize, then, "a look after an upload");
    // The next look compares with now.
    printed(at, len);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_reads_its_words() {
        assert_eq!(mode_of(""), Mode::Off);
        assert_eq!(mode_of("0"), Mode::Off);
        assert_eq!(mode_of(" 1 "), Mode::On);
        assert_eq!(mode_of("ON"), Mode::On);
        assert_eq!(mode_of("check"), Mode::Check);
        assert_eq!(mode_of("Observe"), Mode::Observe);
        assert_eq!(mode_of("yes"), Mode::Off);
    }

    #[test]
    fn an_announcement_moves_only_the_bytes_it_covers() {
        let b = Blocks::new(0x1_0000_0000, 0x1_0010_0000);
        let tex = (0x1_0002_0000, 0x2_0000);
        assert_eq!(b.generation(tex.0, tex.1), Some(0));
        // A neighbour's block only.
        assert_ne!(b.announce(0x1_0000_0000, 0x1_0000), 0);
        assert_eq!(b.generation(tex.0, tex.1), Some(0));
        // One byte of its last block.
        let e = b.announce(0x1_0003_ffff, 1);
        assert_eq!(b.generation(tex.0, tex.1), Some(e));
        // A later one over a part of it is newer.
        let f = b.announce(0x1_0002_8000, 0x100);
        assert!(f > e);
        assert_eq!(b.generation(tex.0, tex.1), Some(f));
        // An older stamp never replaces a newer one.
        assert_eq!(b.generation(0x1_0003_0000, 0x1_0000), Some(e));
    }

    #[test]
    fn textures_sharing_a_block_are_stamped_apart_to_four_kib() {
        let b = Blocks::new(0x1_0000_0000, 0x1_0010_0000);
        // Two 8 KiB textures in one 64 KiB block.
        let (one, two) = ((0x1_0001_0000u64, 0x2000u64), (0x1_0001_4000u64, 0x2000u64));
        let e = b.announce(one.0, one.1);
        assert_eq!(b.generation(one.0, one.1), Some(e));
        assert_eq!(b.generation(two.0, two.1), Some(0));
        // A whole-block announcement reaches both.
        let f = b.announce(0x1_0001_0000, 0x1_0000);
        assert_eq!(b.generation(one.0, one.1), Some(f));
        assert_eq!(b.generation(two.0, two.1), Some(f));
        // Then a part again: only the one under it.
        let g = b.announce(0x1_0001_5000, 0x10);
        assert_eq!(b.generation(one.0, one.1), Some(f));
        assert_eq!(b.generation(two.0, two.1), Some(g));
        // A range covering the block whole sees every stamp in it.
        assert_eq!(b.generation(0x1_0001_0000, 0x1_0000), Some(g));
        // A range crossing blocks: whole ones by `any`, edges finely.
        assert_eq!(b.generation(0x1_0001_e000, 0x4000), Some(f));
    }

    #[test]
    fn memory_outside_the_range_is_neither_kept_nor_taken() {
        let b = Blocks::new(0x1_0000_0000, 0x1_0010_0000);
        assert_eq!(b.announce(0xffff_0000, 0x1_0000), 0);
        assert_eq!(b.announce(0x1_0010_0000, 0x1_0000), 0);
        assert_eq!(b.generation(0xffff_0000, 0x2_0000), None);
        assert_eq!(b.generation(0x1_000f_0000, 0x2_0000), None);
        // A range crossing the start is stamped where it is kept.
        let e = b.announce(0xffff_0000, 0x2_0000);
        assert_eq!(b.generation(0x1_0000_0000, 0x1_0000), Some(e));
        assert_eq!(b.generation(0x1_0001_0000, 0x1_0000), Some(0));
    }

    #[test]
    fn the_tiled_heap_is_either_of_its_views_wholly() {
        let heap = (0x1_0000_0000, 0x4_0000_0000, 0x5_0000_0000);
        assert!(in_tiled(0x1_2345_0000, 0x1000, heap));
        assert!(in_tiled(0x5_2345_0000, 0x1000, heap));
        assert!(!in_tiled(0x4_ffff_f000, 0x2000, heap));
        assert!(!in_tiled(0x9_48a0_0000, 0x1000, heap));
        assert!(!in_tiled(0x1_2345_0000, 0, heap));
        assert!(in_tiled(0x8_ffff_f000, 0x1000, heap));
        assert!(!in_tiled(0x8_ffff_f000, 0x1001, heap));
    }

    #[test]
    fn a_change_is_unannounced_only_when_nothing_newer_was_stamped() {
        assert_eq!(judge(Some(5), Some(5)), Change::Unannounced);
        assert_eq!(judge(Some(5), Some(6)), Change::Announced);
        assert_eq!(judge(None, Some(6)), Change::First);
        assert_eq!(judge(Some(5), None), Change::First);
        assert_eq!(judge(Some(0), Some(0)), Change::Unannounced);
    }

    #[test]
    fn the_sample_is_about_one_in_n_and_stable() {
        let n = (0..64_000u64).filter(|&i| sampled_by(0x1_0000_0000 + (i << 16), 16)).count();
        assert!((3_000..5_000).contains(&n), "{n}");
        assert_eq!(sampled_by(0x1_2345_0000, 16), sampled_by(0x1_2345_ffff, 16));
        assert!(!(0..1000u64).any(|i| sampled_by(i << 16, 0)));
    }

    #[test]
    fn an_address_of_the_tiled_heap_has_its_twin_in_the_other_view() {
        let heap = Some((0x1_0000_0000, 0x4_0000_0000, 0x5_0000_0000));
        assert_eq!(twin(0x1_8c00_0000, 0x12_0000, heap), Some((0x5_8c00_0000, 0x12_0000)));
        assert_eq!(twin(0x5_8c00_0000, 0x12_0000, heap), Some((0x1_8c00_0000, 0x12_0000)));
        assert_eq!(twin(0x4_ffff_0000, 0x2_0000, heap), None);
        assert_eq!(twin(0x9_48a0_0000, 0x1000, heap), None);
        assert_eq!(twin(0x1_8c00_0000, 0x1000, None), None);
    }

    #[test]
    fn locked_ranges_join_and_are_met() {
        let mut r = Vec::new();
        assert_eq!(join_in(&mut r, 100, 50), 50);
        assert_eq!(join_in(&mut r, 300, 50), 50);
        assert_eq!(join_in(&mut r, 120, 10), 0);
        assert_eq!(join_in(&mut r, 140, 200), 150);
        assert_eq!(r, vec![(100, 350)]);
        assert_eq!(join_in(&mut r, 400, 0), 0);
        assert!(meets(&r, 349, 1));
        assert!(!meets(&r, 350, 10));
        assert!(meets(&r, 0, 101));
        assert!(!meets(&r, 0, 100));
    }

    #[test]
    fn an_epoch_digest_is_told_from_a_digest() {
        assert_eq!(digest_epoch(epoch_digest(77)), Some(77));
        assert_eq!(digest_epoch(0x1234_5678), None);
        assert_eq!(digest_epoch(EPOCH_MARK | (1 << 64) | 5), None);
    }
}
