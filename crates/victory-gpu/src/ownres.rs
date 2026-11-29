//! The title's loaded and streamed resources, owned from the moments its own
//! code names (`VICTORY_OWN_RESOURCES`, off by default; `re_notes/ownres.md`).
//!
//! The title tells (patches of `victory_loader::own_resources`, and the
//! buffer creation and destructor of `crate::port_classes`):
//!
//! - a loaded resource's chunks get their addresses (title+0x14c7fc): its
//!   physical chunks, the bytes the card reads, are **filling** from here;
//! - its place routine calls the write-back title+0x50f75c0 with the map
//!   (one of 31 calls): the physical chunks are **final** ("done");
//! - the chunks are given back (title+0x4f8ed40): they **end**;
//! - a DirectStorage batch counts its pages being written (title+0x4f65910
//!   with 1) and written (with 0): the pages are final when the count is
//!   back at 0;
//! - a buffer created with its bytes copied in (title+0x6dc20, initialiser
//!   with data) or a texture laid out from bytes at creation (title+0x193de10
//!   from the factory, sampled-only in title memory) is final as it is made,
//!   and ends with its destructor or release;
//! - the title's lock of such a buffer or texture takes it back until its
//!   unlock, which makes it final again.
//!
//! Each of these is a unit ([`Life`]): a byte range at the address the card
//! reads it at, its state, and a generation that changes whenever its bytes
//! may have (final again, our DirectStorage writing into it after it was
//! final, its pages mapped anew). With `VICTORY_OWN_RESOURCES=1` a copy of
//! title memory asked for a range that lies wholly in final units takes it
//! once per generation and is then answered with no refresh at all
//! ([`answer`], from `Shadow`'s request), and a title texture whose memory
//! lies wholly in final units is detiled once per generation and never
//! watched or hashed ([`texture_generation`], `crate::texture`). Everything
//! else goes the old way. `census` keeps the table and the counts, and
//! changes nothing.
//!
//! The title releases at once (no fence of its own on these paths), so a
//! unit that ends is kept, unanswered, until the submissions that were
//! running then have finished ([`crate::host::retire_after_submissions`]):
//! a chunk used again before that is a new unit, which the burial of the old
//! one leaves alone.
//!
//! `VICTORY_OWN_RESOURCES_CHECK=1` (builds with diagnostics) is the proof:
//! one owned answer in sixteen is compared byte for byte with title memory
//! (at most 256 KiB a frame), and the 4 KiB pages of every final unit are
//! made read-only once it is final, so that a write of the title's after
//! that faults once, is counted with its instruction, and is let through.
//! Both counts must stay at zero over a whole run for a class to be right.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{OnceLock, RwLock};

// ---------------------------------------------------------------------------
// The title's places this module names by their image offsets (build 1.0.2.1,
// read; `victory_loader::own_resources` has the patched ones).

/// Where the buffer creation returns to in the placement constructor of
/// buffers that come in loaded resources (R1).
const PLACED_BUFFER: u32 = 0x4ec5496;
/// Where it returns to in the transient placer (R9).
const TRANSIENT_BUFFERS: [u32; 2] = [0x131a2ab, 0x131a2b5];
/// The closures of the rotating sets (R6), as the place above the factory.
const ROTATING: [u32; 2] = [0x226c5e9, 0x226c559];
/// Buffers over memory another object brought (R5): the factory's return and
/// the place above it.
const BROUGHT: (u32, u32) = (0xad0b5c, 0x59f9d);
/// Where the texture creation returns to: the loaded-texture placement (R2),
/// the factory (R11 with bytes, R12 without), the transient placer (R9).
const PLACED_TEXTURE: u32 = 0x325146;
const FACTORY_TEXTURE: u32 = 0x34c001;
const TRANSIENT_TEXTURE: u32 = 0x131a28d;
/// The mip-streaming texture manager's routine that makes its textures over
/// tiled-heap memory (`re_notes/writers-open.md` 3.3; 1,072 bytes, read).
const MIP_MANAGER: (u32, u32) = (0x122ce0, 0x122ce0 + 1072);
/// The tiled heap's three words: processor base, size, card base.
pub const TILED_HEAP: usize = 0x9e1dac0;

/// Ids of streamed pages below this the title itself ignores (title+0x4f65917).
const FIRST_ID: u32 = 0x20_0000;
/// The tiled heap's page.
const PAGE: u64 = 0x1_0000;

// ---------------------------------------------------------------------------
// The switch.

/// 0 off, 1 `census` (the table and the counts, nothing acted on), 2 `1`.
fn mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    // Read once, here: the switch of the owned resources.
    *MODE.get_or_init(|| mode_of(&std::env::var("VICTORY_OWN_RESOURCES").unwrap_or_default()))
}

fn mode_of(text: &str) -> u8 {
    match text.trim() {
        "1" => 2,
        t if t.eq_ignore_ascii_case("census") => 1,
        _ => 0,
    }
}

/// The switch's place among those that change while the title runs
/// (`VICTORY_AB`, diagnostics): off in its phases is as `census`.
fn changing() -> Option<u32> {
    #[cfg(feature = "diagnostics")]
    {
        static BIT: OnceLock<Option<u32>> = OnceLock::new();
        *BIT.get_or_init(|| crate::ab::bit("VICTORY_OWN_RESOURCES"))
    }
    #[cfg(not(feature = "diagnostics"))]
    None
}

/// `VICTORY_OWN_RESOURCES_COPIES=1` (with the switch): every final unit of a
/// kind answered for is a title buffer of the layer's own
/// (`crate::shadow::register`): its copy is of the unit's extent, made at its
/// first use, found by the unit at bind time, and let go at the title's
/// release. Read once.
fn own_copies() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_OWN_RESOURCES_COPIES").is_ok_and(|v| v.trim() == "1"))
}

/// The smallest unit given a copy of its own
/// (`VICTORY_OWN_RESOURCES_COPIES_MIN`, bytes; 256 KiB unless given): a copy
/// is rounded up to 64 KiB, so a 4 KiB piece would cost sixteen times its
/// size; those under it stay in the windows (69 % of the loaded chunks of
/// run ownres-census fit in one 64 KiB block).
fn copies_min() -> u64 {
    static MIN: OnceLock<u64> = OnceLock::new();
    *MIN.get_or_init(|| std::env::var("VICTORY_OWN_RESOURCES_COPIES_MIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(256 << 10))
}

/// `VICTORY_OWN_RESOURCES_TOLD=1`: R5's writers tell the layer at the write
/// (`victory_loader::own_resources::TOLD`), and R5 is answered for again.
pub fn told_wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| wanted() && std::env::var("VICTORY_OWN_RESOURCES_TOLD").is_ok_and(|v| v.trim() == "1"))
}

static TOLD_WORKING: AtomicBool = AtomicBool::new(false);

/// Told by the launcher: whether R5's writers are patched.
pub fn told_hooked(working: bool) {
    TOLD_WORKING.store(working, Relaxed);
    if told_wanted() && !working {
        tracing::warn!("own resources: R5's writers do not tell the layer; R5 stays out of the answers");
    }
}

/// Where the R5 writers' hooks are, in the order of `own_resources::TOLD`.
pub fn told_hook_addresses() -> [usize; 3] {
    [r5_hide as *const () as usize, r5_tint as *const () as usize, matrix_store as *const () as usize]
}

/// `VICTORY_OWN_RESOURCES_UNLOCKED=1`: a buffer or texture made with bytes
/// that the title locks is final again at its unlock (per-frame data told
/// at the unlock), not taken out for good at the first lock.
fn unlocked_final() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_OWN_RESOURCES_UNLOCKED").is_ok_and(|v| v.trim() == "1"))
}

/// `VICTORY_OWN_RESOURCES_SMALL=1` (with `VICTORY_OWN_RESOURCES_COPIES=1`):
/// every card-part unit gets a copy of its own whatever its size, rounded to
/// 4 KiB, not 64 KiB (`re_notes/ownres.md` 12.3 step 2).
fn small_copies() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_OWN_RESOURCES_SMALL").is_ok_and(|v| v.trim() == "1"))
}

/// The bytes of the host copy `shadow::lookup` makes for title buffer `key`
/// of `len` bytes: rounded up to 64 KiB as for every buffer, so that views
/// ending in the buffer's last 256 bytes fit; a unit's own copy with
/// [`small_copies`] to 4 KiB beyond those 256 bytes.
pub(crate) fn copy_size(key: usize, len: u64) -> u64 {
    copy_size_of(key & UNIT_KEY == UNIT_KEY && small_copies(), len)
}

/// [`copy_size`] with the choice made.
fn copy_size_of(small: bool, len: u64) -> u64 {
    if small { (len + 256).next_multiple_of(4096) } else { len.next_multiple_of(1 << 16) }
}

/// The keys units are registered under: above every user-space address,
/// so no resource of the device's has one (`shadow::register` keys by it).
const UNIT_KEY: usize = 0x7e00_0000_0000_0000;

fn unit_key(epoch: u64) -> usize {
    UNIT_KEY | (epoch as usize & 0x00ff_ffff_ffff_ffff)
}

/// Whether the launcher is to patch the title for it.
pub fn wanted() -> bool {
    mode() != 0 || changing().is_some()
}

/// Whether the title's patches are in (all of them, or none).
static WORKING: AtomicBool = AtomicBool::new(false);

/// Whether copies and textures are answered by the units now.
#[inline]
pub(crate) fn acting() -> bool {
    if !WORKING.load(Relaxed) {
        return false;
    }
    #[cfg(feature = "diagnostics")]
    if let Some(bit) = changing() {
        return crate::ab::on(bit);
    }
    mode() == 2
}

/// Whether the proof runs ([`check`]).
#[cfg(feature = "diagnostics")]
fn checking() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    static BIT: OnceLock<Option<u32>> = OnceLock::new();
    // It can change while the title runs too (`VICTORY_AB`).
    if let Some(bit) = *BIT.get_or_init(|| crate::ab::bit("VICTORY_OWN_RESOURCES_CHECK")) {
        return crate::ab::on(bit);
    }
    *ON.get_or_init(|| std::env::var("VICTORY_OWN_RESOURCES_CHECK").is_ok_and(|v| v.trim() == "1"))
}

/// Told by the launcher: whether the patches are in, and the image offset
/// of the tiled heap's three words ([`TILED_HEAP`]).
pub fn hooked(working: bool, heap_words: usize) {
    let working = working && crate::callers::title().is_some();
    let _ = HEAP_WORDS.set(heap_words);
    WORKING.store(working, Relaxed);
    if wanted() {
        if working {
            tracing::warn!(
                acting = mode() == 2,
                "own resources (VICTORY_OWN_RESOURCES): loaded resources' chunks, their write-back, streamed pages, textures and buffers made with bytes are kept by \
                 the title's own moments{}",
                if mode() == 2 { "; copies and textures wholly in final ones are taken once a generation and not watched" } else { "; nothing else changes (census)" }
            );
        } else {
            tracing::warn!("own resources: not working, the title's places do not tell the layer (their bytes differ, or no image was named)");
        }
    }
}

/// Where the hooks are, in the order of `victory_loader::own_resources::Hooks`
/// (texture making, made, given, gone; chunks, chunks given back; pages;
/// video; the write-back).
pub fn hook_addresses() -> [usize; 9] {
    [
        texture_making as *const () as usize,
        texture_made as *const () as usize,
        texture_given as *const () as usize,
        texture_gone as *const () as usize,
        chunks as *const () as usize,
        chunks_free as *const () as usize,
        pages as *const () as usize,
        video as *const () as usize,
        done as *const () as usize,
    ]
}

// ---------------------------------------------------------------------------
// The tiled heap's addresses.

static HEAP_WORDS: OnceLock<usize> = OnceLock::new();
static HEAP: OnceLock<Heap> = OnceLock::new();

/// The tiled heap as the title set it up: memory at `[cpu, cpu + size)` is
/// handed to the card at `card + (at - cpu)` (`+0x6dd27..+0x6dd48`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Heap {
    cpu: u64,
    size: u64,
    card: u64,
}

impl Heap {
    fn to_card(self, at: u64) -> u64 {
        if at >= self.cpu && at - self.cpu < self.size { at - self.cpu + self.card } else { at }
    }

    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    fn to_cpu(self, at: u64) -> u64 {
        if at >= self.card && at - self.card < self.size { at - self.card + self.cpu } else { at }
    }
}

/// The heap, once the title has set it up (read from its words then, once).
fn heap() -> Option<Heap> {
    if let Some(h) = HEAP.get() {
        return Some(*h);
    }
    let (base, size) = crate::callers::title()?;
    let at = *HEAP_WORDS.get()?;
    if at + 24 > size {
        return None;
    }
    // SAFETY: inside the title's mapped image (its data, always readable).
    let [cpu, len, card] = [0, 8, 16].map(|i| unsafe { ((base + at + i) as *const u64).read_unaligned() });
    if cpu == 0 || len == 0 || card == 0 {
        return None;
    }
    let h = Heap { cpu, size: len, card };
    let _ = HEAP.set(h);
    Some(h)
}

/// The tiled heap's processor base, size and card base, once the title has
/// set it up and the launcher has told where its words are (`crate::owntex`).
pub(crate) fn tiled_heap() -> Option<(u64, u64, u64)> {
    heap().map(|h| (h.cpu, h.size, h.card))
}

/// The memory of a title texture object (tag 0x980 in `[object+0x10] &
/// 0x1f80`, the lock's own test at title+0x5121690): its address `[+0x18]`
/// and bytes, if plausible (`crate::owntex::locked`).
pub(crate) fn texture_object_memory(object: u64) -> Option<(u64, u64)> {
    if object < 0x1_0000 {
        return None;
    }
    let tag = u16::from_le_bytes(read::<2>(object + 0x10)?);
    if tag & 0x1f80 != 0x980 {
        return None;
    }
    let (len, memory, _) = object_words(object)?;
    plausible(memory, len).then_some((memory, len))
}

fn to_card(at: u64) -> u64 {
    heap().map_or(at, |h| h.to_card(at))
}

// ---------------------------------------------------------------------------
// The table.

/// What a unit is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Kind {
    /// A loaded resource's physical chunk (R1, R2: the buffers and textures
    /// placed over it).
    Chunk = 0,
    /// A buffer made with its bytes copied in (R4).
    Buffer = 1,
    /// A texture laid out from bytes at creation (R11).
    Texture = 2,
    /// A buffer made over instance data its owner's parser loaded (R5:
    /// `re_notes/writers-open.md` 1, made in the parser's post-load callback
    /// with the bytes final).
    Brought = 3,
    /// A loaded resource's processor part (objects, vtables, counts): kept
    /// to say where a range meets it; never final, never answered for.
    Processor = 4,
}

/// The bit of [`Life::refused`] for streamed pages.
const PAGES_BIT: u8 = 1 << 7;

/// What `VICTORY_OWN_RESOURCES_NOT` names (`chunks`, `buffers`, `textures`,
/// `brought`, `pages`, comma-separated): kinds not answered for, though
/// kept and counted.
fn refused_of(text: &str) -> u8 {
    text.split(',').map(str::trim).fold(0, |bits, name| {
        bits | match name {
            "chunks" => 1 << Kind::Chunk as u8,
            "buffers" => 1 << Kind::Buffer as u8,
            "textures" => 1 << Kind::Texture as u8,
            "brought" => 1 << Kind::Brought as u8,
            "pages" => PAGES_BIT,
            _ => 0,
        }
    })
}

/// Where a unit is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// Its memory is the resource's; the bytes are coming.
    Filling,
    /// The title said its bytes are final.
    Final,
    /// Under the title's lock.
    Locked,
    /// The title let it go; kept until the submissions running then finish.
    Ending,
}

/// No copy has taken it.
const NONE: u64 = u64::MAX;
/// Copies whose taking of a unit is kept.
const SLOTS: usize = 4;
/// The most units one range is answered from, and pages.
const COVER_MOST: usize = 16;
const PAGES_MOST: u64 = 1024;

fn slot(copy: u32, generation: u64) -> u64 {
    u64::from(copy) << 32 | (generation & 0xffff_ffff)
}

/// A range of memory the title tells the life of.
pub(crate) struct Unit {
    len: u64,
    kind: Kind,
    state: State,
    /// Batches writing pages of it now.
    inflight: u16,
    generation: u64,
    /// Which life of the place it is (a burial names it).
    epoch: u64,
    /// The title's object, for a buffer or texture; 0 for a chunk.
    object: u64,
    /// The frame it was last made final in.
    #[allow(dead_code)]
    since: u64,
    /// The place routine whose write-back call made it final (an image
    /// offset; 0: not a write-back).
    #[allow(dead_code)]
    by: u32,
    /// Registered as a title buffer of its own ([`own_copies`]).
    registered: bool,
    /// Not answered before this frame: a write was told just before it
    /// happened ([`Life::told`]); its copies go the old way meanwhile, and
    /// take it anew after.
    hot_until: u64,
    taken: [AtomicU64; SLOTS],
}

impl Unit {
    fn owned(&self) -> bool {
        self.state == State::Final && self.inflight == 0
    }
}

/// A page of the tiled heap the title's batches write.
#[derive(Default)]
pub(crate) struct Page {
    inflight: u16,
    generation: u64,
    /// Written by a batch, and not being written now.
    told: bool,
    taken: [AtomicU64; SLOTS],
}

impl Page {
    fn owned(&self) -> bool {
        self.told && self.inflight == 0
    }
}

fn fresh() -> [AtomicU64; SLOTS] {
    [const { AtomicU64::new(NONE) }; SLOTS]
}

fn taken_by(taken: &[AtomicU64; SLOTS], copy: u32, generation: u64) -> bool {
    let want = slot(copy, generation);
    taken.iter().any(|t| t.load(Relaxed) == want)
}

/// Notes that `copy` holds `generation`: in its own slot, or a free one, or
/// (all four others') the oldest by turn.
fn take(taken: &[AtomicU64; SLOTS], copy: u32, generation: u64) {
    let want = slot(copy, generation);
    for t in taken {
        let was = t.load(Relaxed);
        if was != NONE && (was >> 32) as u32 == copy {
            t.store(want, Relaxed);
            return;
        }
    }
    if taken.iter().any(|t| t.compare_exchange(NONE, want, Relaxed, Relaxed).is_ok()) {
        return;
    }
    taken[(generation as usize) % SLOTS].store(want, Relaxed);
}

/// What a unit or page a taking named is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Unit(u64),
    Page(u64),
}

/// What a copy is to take ([`Own::Take`]).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Taking {
    pub(crate) from: usize,
    pub(crate) to: usize,
    of: Vec<(Part, u64)>,
}

/// What a refresh of a range of a copy is.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Own {
    /// Every byte lies in final units or pages the copy took at their
    /// generation now: nothing to do.
    Held,
    /// Every byte lies in final units or pages, some not taken yet: take this.
    Take(Taking),
    /// Not owned: the old way.
    No,
}

/// Why a refresh's range is not answered for by the units ([`Life::why_not`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Refusal {
    /// It begins in no unit, and meets no processor part.
    NoUnit = 0,
    /// It begins in a unit and reaches past its end (into memory of no unit,
    /// or of a unit that is not the next one after it).
    LeavesUnit = 1,
    /// The unit is not final now (filling, being written, locked, ending,
    /// or held out after a write told).
    NotFinal = 2,
    /// It meets a loaded resource's processor part.
    Processor = 3,
    /// The unit's kind is not answered for (`VICTORY_OWN_RESOURCES_NOT`).
    Kind = 4,
    /// None of these (several units with a gap, more than the most looked at).
    Other = 5,
}

const REFUSALS: usize = 6;
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
const REFUSAL_NAMES: [&str; REFUSALS] = ["no unit", "leaves its unit", "unit not final", "meets a processor part", "kind not answered", "other"];
/// Since the line: answers given (held, taken) by copies of units' own and by
/// other copies; refusals by reason.
static ANSWERED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static REFUSED: [AtomicU64; REFUSALS] = [const { AtomicU64::new(0) }; REFUSALS];
/// Since the last line: refusals for no unit by where the range begins
/// ([`side_of`]: elsewhere, the tiled heap's processor side, its card side).
static NO_UNIT_BY_SIDE: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// What the bytes found differing at an address lie in (the census).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) enum Lies {
    /// A loaded resource's card part the title said final ("done").
    Done = 0,
    /// A buffer or texture made with its bytes (R4, R11).
    Made = 1,
    /// A buffer over instance data loaded before it was made (R5).
    Brought = 2,
    /// A page the title's batch said written.
    PageWritten = 3,
    /// A page or unit being written by a batch now.
    Streaming = 4,
    /// A chunk with its address and no "done" yet.
    Filling = 5,
    /// A unit under the title's lock, or ending.
    Locked = 6,
    /// Nothing of these, in the tiled heap.
    Heap = 7,
    /// Nothing of these, elsewhere.
    Elsewhere = 8,
}

#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
const LIES: usize = 9;
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
const LIES_NAMES: [&str; LIES] = ["told done", "made with bytes", "R5 at creation", "told page", "streaming", "filling", "locked/ending", "none (tiled heap)", "none (elsewhere)"];

/// Every unit and page, at the addresses the card reads them at.
#[derive(Default)]
pub(crate) struct Life {
    units: BTreeMap<u64, Unit>,
    objects: HashMap<u64, u64>,
    pages: HashMap<u64, Page>,
    /// Kinds (bit `1 << kind`) and pages ([`PAGES_BIT`]) not answered for.
    refused: u8,
    /// Whether final units of kinds answered for get a copy of their own
    /// ([`own_copies`]), and from what size on ([`copies_min`]).
    copies: bool,
    copies_min: u64,
    /// Copies of units to register (true) or let go (false), as (start,
    /// length, epoch): done by [`flush`] once the table's lock is let go.
    pub(crate) todo: Vec<(bool, u64, u64, u64)>,
    /// The frame answers are given in (for [`Unit::hot_until`]).
    pub(crate) now: AtomicU64,
    /// Whether the unlock makes a locked unit final again ([`unlocked_final`]).
    pub(crate) unlock_final: bool,
    /// The tiled heap's card base and size (the pages' addresses).
    page_base: u64,
    page_span: u64,
    generation: u64,
    epochs: u64,
    /// Since the start: units replaced by a unit made over them, made final
    /// with no address told before, buried, burials of a unit used again.
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    pub(crate) counts: [u64; 4],
}

impl Life {
    pub(crate) fn set_pages(&mut self, base: u64, span: u64) {
        self.page_base = base;
        self.page_span = span;
    }

    fn next(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    /// Whether `u` is answered for: owned, of a kind not refused, no write
    /// told just now.
    fn answers(&self, u: &Unit) -> bool {
        u.owned() && self.refused & (1 << u.kind as u8) == 0 && u.hot_until <= self.now.load(Relaxed)
    }

    /// A write of the title's into `[from, to)` is about to happen, told by
    /// the code that makes it: the units there are at a new generation and
    /// not answered for `frames` frames (the write lands meanwhile; a copy
    /// that took them before it would hold the old bytes at the new
    /// generation). The bytes of units it fell in.
    pub(crate) fn told(&mut self, from: u64, to: u64, frames: u64) -> u64 {
        let until = self.now.load(Relaxed) + frames;
        let mut bytes = 0;
        for start in self.over(from, to) {
            let generation = self.next();
            if let Some(u) = self.units.get_mut(&start) {
                u.generation = generation;
                u.hot_until = u.hot_until.max(until);
                bytes += (start + u.len).min(to) - start.max(from);
            }
        }
        // Written pages under it are new too (an R5 piece can lie in them).
        self.changed(from, to, true);
        bytes
    }

    /// The units that share a byte with `[from, to)`, by their starts.
    fn over(&self, from: u64, to: u64) -> Vec<u64> {
        if from >= to {
            return Vec::new();
        }
        let mut found: Vec<u64> = Vec::new();
        if let Some((&s, u)) = self.units.range(..from).next_back()
            && s + u.len > from
        {
            found.push(s);
        }
        found.extend(self.units.range(from..to).map(|(&s, _)| s));
        found
    }

    fn remove(&mut self, start: u64) -> Option<Unit> {
        let unit = self.units.remove(&start)?;
        if unit.registered {
            self.todo.push((false, start, unit.len, unit.epoch));
        }
        if unit.object != 0 && self.objects.get(&unit.object) == Some(&start) {
            self.objects.remove(&unit.object);
        }
        Some(unit)
    }

    /// A unit of `kind` at `[start, start + len)` whose bytes are coming;
    /// what was there is no more. Its epoch.
    pub(crate) fn fill(&mut self, start: u64, len: u64, kind: Kind, object: u64) -> u64 {
        for old in self.over(start, start.saturating_add(len)) {
            self.remove(old);
            self.counts[0] += 1;
        }
        self.epochs += 1;
        let epoch = self.epochs;
        let generation = self.next();
        if object != 0 {
            self.objects.insert(object, start);
        }
        self.units.insert(
            start,
            Unit { len, kind, state: State::Filling, inflight: 0, generation, epoch, object, since: 0, by: 0, registered: false, hot_until: 0, taken: fresh() },
        );
        epoch
    }

    /// The title says `[start, start + len)` is final; the bytes made so.
    pub(crate) fn finish(&mut self, start: u64, len: u64, frame: u64) -> u64 {
        let known = self.units.get(&start).is_some_and(|u| u.len == len && u.state != State::Ending);
        if !known {
            self.fill(start, len, Kind::Chunk, 0);
            self.counts[1] += 1;
        }
        let generation = self.next();
        let refused = self.refused;
        let copies = self.copies;
        let min = self.copies_min;
        let Some(u) = self.units.get_mut(&start) else {
            return 0;
        };
        u.state = State::Final;
        u.generation = generation;
        u.since = frame;
        if copies && !u.registered && len >= min && refused & (1 << u.kind as u8) == 0 {
            u.registered = true;
            let epoch = u.epoch;
            self.todo.push((true, start, len, epoch));
        }
        len
    }

    /// The place routine whose write-back made `start` final.
    pub(crate) fn finished_by(&mut self, start: u64, by: u32) {
        if let Some(u) = self.units.get_mut(&start) {
            u.by = by;
        }
    }

    /// What the proof says of the unit holding `at`: start, length, kind,
    /// the frame it was made final in, who did.
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    fn about(&self, at: u64) -> Option<(u64, u64, Kind, u64, u32)> {
        let (&s, u) = self.units.range(..=at).next_back()?;
        (at - s < u.len).then_some((s, u.len, u.kind, u.since, u.by))
    }

    /// A buffer or texture made final as it is made.
    pub(crate) fn own(&mut self, start: u64, len: u64, kind: Kind, object: u64, frame: u64) -> u64 {
        self.fill(start, len, kind, object);
        self.finish(start, len, frame)
    }

    /// The unit of the title's object `object`, if one is.
    fn of_object(&self, object: u64) -> Option<u64> {
        self.objects.get(&object).copied().filter(|s| self.units.get(s).is_some_and(|u| u.object == object))
    }

    /// The title locks its object: a buffer or texture it writes through its
    /// lock is not one written once, and is never answered again (the unlock
    /// leaves it so). Whether a final unit was.
    pub(crate) fn lock(&mut self, object: u64) -> bool {
        let Some(start) = self.of_object(object) else {
            return false;
        };
        let Some(u) = self.units.get_mut(&start) else {
            return false;
        };
        let was = u.state == State::Final;
        if was {
            u.state = State::Locked;
        }
        was
    }

    /// The title unlocks it: it stays taken back, at a new generation.
    pub(crate) fn unlock(&mut self, object: u64, _frame: u64) -> bool {
        let Some(start) = self.of_object(object) else {
            return false;
        };
        let generation = self.next();
        let Some(u) = self.units.get_mut(&start) else {
            return false;
        };
        if u.state != State::Locked {
            return false;
        }
        u.generation = generation;
        if self.unlock_final {
            u.state = State::Final;
        }
        true
    }

    /// The start and length of the object's unit.
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    fn span_of(&self, object: u64) -> Option<(u64, u64)> {
        let start = self.of_object(object)?;
        self.units.get(&start).map(|u| (start, u.len))
    }

    /// The title lets the unit at `start` go: its epoch, for its burial.
    pub(crate) fn end(&mut self, start: u64) -> Option<u64> {
        let u = self.units.get_mut(&start)?;
        if u.state == State::Ending {
            return None;
        }
        u.state = State::Ending;
        // Its copy is let go now: no list asks for it again (those that hold
        // it keep it alive); the unit itself waits for its burial.
        if u.registered {
            u.registered = false;
            let (len, epoch) = (u.len, u.epoch);
            self.todo.push((false, start, len, epoch));
        }
        Some(u.epoch)
    }

    /// [`Life::end`] of the object's unit: its start, length and epoch.
    pub(crate) fn end_object(&mut self, object: u64) -> Option<(u64, u64, u64)> {
        let start = self.of_object(object)?;
        let len = self.units.get(&start)?.len;
        self.end(start).map(|e| (start, len, e))
    }

    /// The submissions after the end finished: the unit goes, if it is
    /// still that life of the place.
    pub(crate) fn bury(&mut self, start: u64, epoch: u64) {
        match self.units.get(&start) {
            Some(u) if u.epoch == epoch && u.state == State::Ending => {
                self.remove(start);
                self.counts[2] += 1;
            }
            _ => self.counts[3] += 1,
        }
    }

    fn page_range(&self, first: u64, count: u64) -> Option<(u64, u64)> {
        if self.page_span == 0 || count == 0 {
            return None;
        }
        let from = self.page_base + first * PAGE;
        let to = from + count * PAGE;
        (to <= self.page_base + self.page_span).then_some((from, to))
    }

    /// A batch writes pages `[first, first + count)` (true) or has written
    /// them (false). Bytes made final (pages back at no batch).
    pub(crate) fn batch(&mut self, first: u64, count: u64, writing: bool) -> u64 {
        let Some((from, to)) = self.page_range(first, count) else {
            return 0;
        };
        let mut made = 0;
        for p in first..first + count {
            let generation = self.next();
            let page = self.pages.entry(p).or_default();
            if writing {
                page.inflight = page.inflight.saturating_add(1);
            } else {
                page.inflight = page.inflight.saturating_sub(1);
                if page.inflight == 0 {
                    page.told = true;
                    page.generation = generation;
                    made += PAGE;
                }
            }
        }
        for start in self.over(from, to) {
            let generation = self.next();
            if let Some(u) = self.units.get_mut(&start) {
                if writing {
                    u.inflight = u.inflight.saturating_add(1);
                } else {
                    u.inflight = u.inflight.saturating_sub(1);
                    if u.inflight == 0 {
                        u.generation = generation;
                    }
                }
            }
        }
        made
    }

    /// Our own write into `[from, to)` (DirectStorage, a file read), or (with
    /// `mapping`) its pages mapped anew: every unit and page there is at a
    /// new generation. The bytes of final units it lands in (a write after
    /// "done": counted by the caller; none for a mapping).
    pub(crate) fn changed(&mut self, from: u64, to: u64, mapping: bool) -> u64 {
        let mut after = 0;
        for start in self.over(from, to) {
            let generation = self.next();
            if let Some(u) = self.units.get_mut(&start) {
                if u.owned() && !mapping {
                    after += (start + u.len).min(to) - start.max(from);
                }
                u.generation = generation;
            }
        }
        if self.page_span != 0 && to > self.page_base && from < self.page_base + self.page_span {
            let first = (from.max(self.page_base) - self.page_base) / PAGE;
            let last = (to.min(self.page_base + self.page_span) - 1 - self.page_base) / PAGE;
            for p in first..=last {
                let generation = self.next();
                if let Some(page) = self.pages.get_mut(&p) {
                    page.generation = generation;
                }
            }
        }
        after
    }

    /// The final units that hold every byte of `[from, to)` one after the
    /// other, if they do.
    fn cover(&self, from: u64, to: u64) -> Option<Vec<(u64, &Unit)>> {
        if from >= to {
            return None;
        }
        let (&start, first) = self.units.range(..=from).next_back()?;
        let mut end = start + first.len;
        if end <= from || !self.answers(first) {
            return None;
        }
        let mut found = vec![(start, first)];
        while end < to {
            let (&next, unit) = self.units.range(end..).next()?;
            if next != end || !self.answers(unit) || found.len() >= COVER_MOST {
                return None;
            }
            found.push((next, unit));
            end = next + unit.len;
        }
        Some(found)
    }

    /// The written pages that hold every byte of `[from, to)`, if they do.
    fn cover_pages(&self, from: u64, to: u64) -> Option<(u64, u64)> {
        if from >= to || self.page_span == 0 || from < self.page_base || to > self.page_base + self.page_span || self.refused & PAGES_BIT != 0 {
            return None;
        }
        let (first, last) = ((from - self.page_base) / PAGE, (to - 1 - self.page_base) / PAGE);
        if last - first >= PAGES_MOST {
            return None;
        }
        (first..=last).all(|p| self.pages.get(&p).is_some_and(Page::owned)).then_some((first, last))
    }

    /// What a refresh of `[from, to)` of the copy `copy`, which holds
    /// `window`, is.
    pub(crate) fn answer(&self, copy: u32, window: (u64, u64), from: u64, to: u64) -> Own {
        if let Some(found) = self.cover(from, to) {
            if found.iter().all(|(_, u)| taken_by(&u.taken, copy, u.generation)) {
                return Own::Held;
            }
            let (Some(first), Some(last)) = (found.first(), found.last()) else {
                return Own::No;
            };
            let (a, b) = (first.0.max(window.0), (last.0 + last.1.len).min(window.1));
            if a >= b {
                return Own::No;
            }
            return Own::Take(Taking { from: a as usize, to: b as usize, of: found.iter().map(|(s, u)| (Part::Unit(*s), u.generation)).collect() });
        }
        if let Some((first, last)) = self.cover_pages(from, to) {
            let page = |p: u64| &self.pages[&p];
            if (first..=last).all(|p| taken_by(&page(p).taken, copy, page(p).generation)) {
                return Own::Held;
            }
            let a = (self.page_base + first * PAGE).max(window.0);
            let b = (self.page_base + (last + 1) * PAGE).min(window.1);
            if a >= b {
                return Own::No;
            }
            return Own::Take(Taking { from: a as usize, to: b as usize, of: (first..=last).map(|p| (Part::Page(p), page(p).generation)).collect() });
        }
        Own::No
    }

    /// The copy `copy` took what `taking` named: held from now on, each part
    /// whose generation did not move meanwhile.
    pub(crate) fn took(&self, copy: u32, taking: &Taking) {
        for &(part, generation) in &taking.of {
            match part {
                Part::Unit(s) => {
                    if let Some(u) = self.units.get(&s).filter(|u| u.generation == generation && u.owned()) {
                        take(&u.taken, copy, generation);
                    }
                }
                Part::Page(p) => {
                    if let Some(page) = self.pages.get(&p).filter(|page| page.generation == generation && page.owned()) {
                        take(&page.taken, copy, generation);
                    }
                }
            }
        }
    }

    /// Why `[from, to)` is not answered for ([`Refusal`]).
    pub(crate) fn why_not(&self, from: u64, to: u64) -> Refusal {
        let Some((&s, u)) = self.units.range(..=from).next_back().filter(|(s, u)| from - **s < u.len) else {
            return if self.over(from, to).iter().any(|s| self.units[s].kind == Kind::Processor) { Refusal::Processor } else { Refusal::NoUnit };
        };
        if u.kind == Kind::Processor || self.over(from, to).iter().any(|s| self.units[s].kind == Kind::Processor) {
            return Refusal::Processor;
        }
        if self.refused & (1 << u.kind as u8) != 0 {
            return Refusal::Kind;
        }
        if !u.owned() || u.hot_until > self.now.load(Relaxed) {
            return Refusal::NotFinal;
        }
        if s + u.len < to {
            return Refusal::LeavesUnit;
        }
        Refusal::Other
    }

    /// The generation of `[from, to)` if every byte of it is owned: the
    /// newest of what it lies in.
    pub(crate) fn generation(&self, from: u64, to: u64) -> Option<u64> {
        if let Some(found) = self.cover(from, to) {
            return found.iter().map(|(_, u)| u.generation).max();
        }
        let (first, last) = self.cover_pages(from, to)?;
        (first..=last).map(|p| self.pages[&p].generation).max()
    }

    /// What `at` lies in, for the census.
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    pub(crate) fn lies(&self, at: u64) -> Lies {
        if let Some((&s, u)) = self.units.range(..=at).next_back()
            && at - s < u.len
        {
            return match u.state {
                _ if u.kind == Kind::Processor => Lies::Heap,
                State::Final if u.inflight == 0 => match u.kind {
                    Kind::Chunk => Lies::Done,
                    Kind::Buffer | Kind::Texture => Lies::Made,
                    Kind::Brought => Lies::Brought,
                    Kind::Processor => Lies::Heap,
                },
                State::Final | State::Filling if u.inflight != 0 => Lies::Streaming,
                State::Filling => Lies::Filling,
                _ => Lies::Locked,
            };
        }
        if self.page_span != 0 && at >= self.page_base && at - self.page_base < self.page_span {
            if let Some(page) = self.pages.get(&((at - self.page_base) / PAGE)) {
                if page.inflight != 0 {
                    return Lies::Streaming;
                }
                if page.told {
                    return Lies::PageWritten;
                }
            }
        }
        if self.page_span != 0 && at >= self.page_base && at - self.page_base < self.page_span { Lies::Heap } else { Lies::Elsewhere }
    }

    /// Final units at their starts: (start, len, kind, generation), for the
    /// proof's read-only pages.
    #[cfg(feature = "diagnostics")]
    fn finals(&self) -> impl Iterator<Item = (u64, u64, Kind, u64)> + '_ {
        self.units.iter().filter(|(_, u)| u.owned()).map(|(&s, u)| (s, u.len, u.kind, u.generation))
    }

    /// The unit that holds `at`: its start, kind, generation.
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    fn at(&self, at: u64) -> Option<(u64, Kind, u64)> {
        let (&s, u) = self.units.range(..=at).next_back()?;
        (at - s < u.len).then_some((s, u.kind, u.generation))
    }

    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    pub(crate) fn alive(&self) -> [u64; 4] {
        let mut out = [0u64; 4];
        for u in self.units.values() {
            out[0] += 1;
            out[1] += u.len;
            if u.owned() {
                out[2] += 1;
                out[3] += u.len;
            }
        }
        out
    }
}

static LIFE: RwLock<Option<Life>> = RwLock::new(None);

struct LifeMut(std::sync::RwLockWriteGuard<'static, Option<Life>>);

impl std::ops::Deref for LifeMut {
    type Target = Life;
    fn deref(&self) -> &Life {
        self.0.as_ref().expect("made at the lock")
    }
}

impl std::ops::DerefMut for LifeMut {
    fn deref_mut(&mut self) -> &mut Life {
        self.0.as_mut().expect("made at the lock")
    }
}

fn life_mut() -> LifeMut {
    let h = heap();
    let waited = cfg!(feature = "diagnostics").then(std::time::Instant::now);
    let mut guard = LIFE.write().unwrap_or_else(|e| e.into_inner());
    if let Some(began) = waited {
        let ns = began.elapsed().as_nanos() as u64;
        TABLE_WAIT[0].fetch_add(ns, Relaxed);
        TABLE_WAIT[1].fetch_max(ns, Relaxed);
    }
    // R5 is left out unless the switch names what to leave out itself
    // (run ownres-check3: its memory changed after creation, 13 of 7,712 looks).
    let life = guard.get_or_insert_with(|| Life {
        refused: refused_of(&std::env::var("VICTORY_OWN_RESOURCES_NOT").unwrap_or_else(|_| if told_wanted() { "pages".into() } else { "brought,pages".into() })),
        copies: own_copies(),
        copies_min: if small_copies() { 0 } else { copies_min() },
        unlock_final: unlocked_final(),
        ..Life::default()
    });
    if let Some(h) = h
        && life.page_span == 0
    {
        life.set_pages(h.card, h.size);
    }
    LifeMut(guard)
}

/// Registers and lets go the units' own copies the table asked for, with
/// its lock let go (`crate::shadow`'s map has its own).
fn flush() {
    let _timed = timed(FLUSH);
    let todo = {
        let mut guard = LIFE.write().unwrap_or_else(|e| e.into_inner());
        match guard.as_mut() {
            Some(life) if !life.todo.is_empty() => std::mem::take(&mut life.todo),
            _ => return,
        }
    };
    for (add, start, len, epoch) in todo {
        if add {
            crate::shadow::register(unit_key(epoch), start, len);
            count(N_COPIES, 1);
        } else {
            crate::shadow::unregister(unit_key(epoch), start);
            count(N_COPIES_GONE, 1);
        }
    }
}

// ---------------------------------------------------------------------------
// Diagnostics: what this module costs the title's own threads (the film's
// missing content, `re_notes/ownres.md` 21): time in each hook and tap, the
// table's write lock waited for, `flush` (the title buffer map's write lock).

/// The hooks and taps timed, then `flush`.
#[cfg(feature = "diagnostics")]
const TIMED: [&str; 17] = [
    "chunks", "chunks-free", "done", "pages", "video", "r5-hide", "r5-tint", "matrix-store", "texture-making", "texture-made", "texture-given",
    "texture-gone", "buffer-made", "buffer-gone", "locked", "unlocked", "flush",
];
const FLUSH: usize = 16;
/// Since the last line, by [`TIMED`]: calls, nanoseconds, the longest call.
static TIMED_N: [AtomicU64; 17] = [const { AtomicU64::new(0) }; 17];
static TIMED_NS: [AtomicU64; 17] = [const { AtomicU64::new(0) }; 17];
static TIMED_MAX: [AtomicU64; 17] = [const { AtomicU64::new(0) }; 17];
/// Since the last line: the table's write lock waited for (ns), the longest wait.
static TABLE_WAIT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Times what runs until it is dropped, as `TIMED[i]`.
pub(crate) struct Timed(usize, std::time::Instant);

impl Drop for Timed {
    fn drop(&mut self) {
        let ns = self.1.elapsed().as_nanos() as u64;
        TIMED_N[self.0].fetch_add(1, Relaxed);
        TIMED_NS[self.0].fetch_add(ns, Relaxed);
        TIMED_MAX[self.0].fetch_max(ns, Relaxed);
    }
}

#[inline]
fn timed(i: usize) -> Option<Timed> {
    cfg!(feature = "diagnostics").then(|| Timed(i, std::time::Instant::now()))
}

/// The line of [`TIMED`], [`TABLE_WAIT`], the longest frame, and the tiled
/// heap's use and failure stores, once a second (diagnostics).
#[cfg(feature = "diagnostics")]
fn say_costs(frames: u64, longest_frame_ms: u64) {
    let mut parts = Vec::new();
    for i in 0..TIMED.len() {
        let n = TIMED_N[i].swap(0, Relaxed);
        let ns = TIMED_NS[i].swap(0, Relaxed);
        let most = TIMED_MAX[i].swap(0, Relaxed);
        if n != 0 {
            parts.push(format!("{} {}/{:.2}/{:.2}", TIMED[i], n, ns as f64 / 1e6, most as f64 / 1e6));
        }
    }
    let wait = TABLE_WAIT[0].swap(0, Relaxed);
    let wait_max = TABLE_WAIT[1].swap(0, Relaxed);
    let (used, limit) = crate::callers::title().map_or((0, 0), |(base, size)| {
        if size < 0x9c3e068 {
            return (0, 0);
        }
        // SAFETY: the title's globals (read: `victory_loader::piece_split`), in its mapped image.
        unsafe { (((base + 0x98d26d8) as *const u64).read() >> 20, ((base + 0x9c3e060) as *const u64).read() >> 20) }
    });
    let failed = crate::piecesplit::failures_since_start();
    tracing::info!(
        "own resources on the title's threads, a second of {frames} frames (calls/ms/longest ms): {}; the table's lock waited {:.2} ms, longest {:.2} ms; \
         longest frame {longest_frame_ms} ms; the tiled heap {used} of {limit} MB, its failure-flag stores since the start {} {} {} (page limit, +0x221c101, +0x4f9a5dc)",
        parts.join(", "),
        wait as f64 / 1e6,
        wait_max as f64 / 1e6,
        failed[0],
        failed[1],
        failed[2]
    );
}

fn with<T>(f: impl FnOnce(&Life) -> T) -> Option<T> {
    LIFE.read().unwrap_or_else(|e| e.into_inner()).as_ref().map(f)
}

/// A unit that ended, buried when the submissions running at its end are
/// done (dropped by [`crate::host::retire_after_submissions`]).
struct Burial {
    start: u64,
    epoch: u64,
}

impl Drop for Burial {
    fn drop(&mut self) {
        life_mut().bury(self.start, self.epoch);
        flush();
    }
}

fn ended(start: u64, len: u64, epoch: u64) {
    #[cfg(feature = "diagnostics")]
    disarm(start, start.saturating_add(len), false);
    let _ = len;
    crate::host::retire_after_submissions(Burial { start, epoch });
}

// ---------------------------------------------------------------------------
// The counts.

/// Since the last line: buffers and textures made and released by class;
/// the others below.
static MADE: [AtomicU64; 2 * CLASSES] = [const { AtomicU64::new(0) }; 2 * CLASSES];
static GONE: [AtomicU64; 2 * CLASSES] = [const { AtomicU64::new(0) }; 2 * CLASSES];
/// Chunks given addresses (processor part, card part) and their bytes;
/// given back; write-backs ("done") and their bytes; write-backs with no
/// card part; pages being written, written, bytes made final by batches;
/// textures given a resource later; video frames final; locks and unlocks
/// of owned units; our writes into final units and their bytes.
static N: [AtomicU64; 24] = [const { AtomicU64::new(0) }; 24];
const N_CHUNKS_A: usize = 0;
const N_CHUNKS_B: usize = 1;
const N_BYTES_A: usize = 2;
const N_BYTES_B: usize = 3;
const N_FREED: usize = 4;
const N_DONE: usize = 5;
const N_DONE_BYTES: usize = 6;
const N_DONE_EMPTY: usize = 7;
const N_WRITING: usize = 8;
const N_WRITTEN: usize = 9;
const N_PAGE_BYTES: usize = 10;
const N_GIVEN: usize = 11;
const N_VIDEO: usize = 12;
const N_LOCKS: usize = 13;
const N_UNLOCKS: usize = 14;
const N_OURS_AFTER: usize = 15;
const N_OURS_AFTER_BYTES: usize = 16;
/// Answers: held, taken (and bytes).
const N_HELD: usize = 17;
const N_TAKEN: usize = 18;
const N_TAKEN_BYTES: usize = 19;
/// Units registered as title buffers of their own, and let go.
const N_COPIES: usize = 20;
const N_COPIES_GONE: usize = 21;
/// Writes told by the title's code into units (R5's writers), and their bytes.
const N_TOLD: usize = 22;
const N_TOLD_BYTES: usize = 23;

/// Classes of buffers (first half) and textures (second), counted by
/// creation site.
const CLASSES: usize = 8;
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
const BUFFER_NAMES: [&str; CLASSES] = ["R1 loaded", "R4 with bytes", "R5 brought", "R6 rotating", "R9 transient", "unordered", "other", "-"];
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
const TEXTURE_NAMES: [&str; CLASSES] = ["R2 loaded", "R11 with bytes", "R12 empty", "R9 transient", "other", "-", "-", "-"];
/// Alive now, by class (buffers then textures).
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
static ALIVE: [AtomicU64; 2 * CLASSES] = [const { AtomicU64::new(0) }; 2 * CLASSES];
/// Buffers made with bytes and R5: their creation (where it returned to,
/// the place above) and bytes, for the census of the ones the title locks.
#[cfg(feature = "diagnostics")]
static PLACES: RwLock<Option<HashMap<u64, (u32, u32, u64)>>> = RwLock::new(None);

/// The mip-streaming manager's textures alive: their memory (card address, bytes).
static MIP: RwLock<Option<HashMap<u64, (u64, u64)>>> = RwLock::new(None);
/// The title's objects told made: their class (buffers and textures apart).
static OBJECTS: RwLock<Option<HashMap<u64, u8>>> = RwLock::new(None);

fn count(i: usize, n: u64) {
    N[i].fetch_add(n, Relaxed);
}

fn object_made(object: u64, class: usize) {
    MADE[class].fetch_add(1, Relaxed);
    ALIVE[class].fetch_add(1, Relaxed);
    let old = OBJECTS.write().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(object, class as u8);
    if let Some(old) = old {
        ALIVE[old as usize].fetch_sub(1, Relaxed);
    }
}

fn object_gone(object: u64) -> Option<usize> {
    let class = OBJECTS.write().unwrap_or_else(|e| e.into_inner()).as_mut()?.remove(&object)? as usize;
    GONE[class].fetch_add(1, Relaxed);
    ALIVE[class].fetch_sub(1, Relaxed);
    Some(class)
}

// ---------------------------------------------------------------------------
// The hooks. Registers as `victory_loader::buffer_hook::KEPT` hands them.

const RSI: usize = 5;
const RDX: usize = 12;
const RCX: usize = 13;
const RAX: usize = 14;

fn read<const N: usize>(at: u64) -> Option<[u8; N]> {
    let mut b = [0u8; N];
    (at >= 0x1_0000 && crate::host::read_into(at as *const u8, &mut b)).then_some(b)
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap_or_default())
}

/// A resource map's chunks: (processor address, bytes) of the virtual ones,
/// then of the physical ones (`{u8 virtual count, u8 physical count, ...,
/// chunks at +0x10 of {source, destination, size}}`, read at title+0x14c640,
/// title+0x50f75c0, title+0x4f8ed40).
fn map_chunks(map: u64) -> Option<(Vec<(u64, u64)>, Vec<(u64, u64)>)> {
    let head: [u8; 2] = read(map)?;
    let (v, p) = (head[0] as usize, head[1] as usize);
    let n = v + p;
    let mut bytes = vec![0u8; n * 0x18];
    if n != 0 && !crate::host::read_into((map + 0x10) as *const u8, &mut bytes) {
        return None;
    }
    let chunk = |i: usize| (u64_at(&bytes, i * 0x18 + 8), u64_at(&bytes, i * 0x18 + 0x10));
    Some(((0..v).map(chunk).collect(), (v..n).map(chunk).collect()))
}

/// Whether a chunk's numbers are plausible: an address and a size under 4 GiB.
fn plausible(at: u64, len: u64) -> bool {
    at >= 0x1_0000 && len != 0 && len < 1 << 32 && at.checked_add(len).is_some()
}

/// title+0x14c7fc: the chunks of the map in `rsi` have their addresses.
extern "system" fn chunks(kept: *const [usize; 15], _stack: usize) {
    let _timed = timed(0);
    if !WORKING.load(Relaxed) || kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    let map = unsafe { (*kept)[RSI] } as u64;
    let Some((virtual_part, physical)) = map_chunks(map) else {
        return;
    };
    let h = heap();
    let card = |at: u64| h.map_or(at, |h| h.to_card(at));
    count(N_CHUNKS_A, virtual_part.len() as u64);
    count(N_BYTES_A, virtual_part.iter().map(|c| c.1).sum());
    count(N_CHUNKS_B, physical.len() as u64);
    count(N_BYTES_B, physical.iter().map(|c| c.1).sum());
    let fills: Vec<(u64, u64)> = physical.iter().filter(|c| plausible(c.0, c.1)).map(|&(at, len)| (card(at), len)).collect();
    let processor: Vec<(u64, u64)> = virtual_part.iter().filter(|c| plausible(c.0, c.1)).map(|&(at, len)| (card(at), len)).collect();
    let mut life = life_mut();
    for &(start, len) in &processor {
        life.fill(start, len, Kind::Processor, 0);
    }
    for &(start, len) in &fills {
        life.fill(start, len, Kind::Chunk, 0);
    }
    drop(life);
    flush();
    #[cfg(feature = "diagnostics")]
    for (part, list) in [(0u64, &virtual_part), (1, &physical)] {
        for &(at, len) in list.iter().filter(|c| plausible(c.0, c.1)) {
            crate::faultbook::note(crate::faultbook::What::Chunk, at as usize >> 16, (at + len - 1) as usize >> 16, part);
        }
    }
}

/// title+0x4f8ed40: the chunks of the map in `rdx` are given back.
extern "system" fn chunks_free(kept: *const [usize; 15], _stack: usize) {
    let _timed = timed(1);
    if !WORKING.load(Relaxed) || kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    let map = unsafe { (*kept)[RDX] } as u64;
    let Some((virtual_part, physical)) = map_chunks(map) else {
        return;
    };
    count(N_FREED, physical.len() as u64);
    let starts: Vec<(u64, u64)> =
        physical.iter().chain(&virtual_part).filter(|c| plausible(c.0, c.1)).map(|&(at, len)| (to_card(at), len)).collect();
    let ends: Vec<(u64, u64, u64)> = {
        let mut life = life_mut();
        starts.iter().filter_map(|&(start, len)| life.end(start).map(|e| (start, len, e))).collect()
    };
    for (start, len, epoch) in ends {
        ended(start, len, epoch);
    }    flush();
}

/// The calls of title+0x50f75c0: the map in `rcx` is placed; its physical
/// chunks are final. The return address names the place routine.
extern "system" fn done(kept: *const [usize; 15], stack: usize) {
    let _timed = timed(2);
    if !WORKING.load(Relaxed) || kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    let map = unsafe { (*kept)[RCX] } as u64;
    let Some((_, physical)) = map_chunks(map) else {
        return;
    };
    count(N_DONE, 1);
    if physical.is_empty() {
        count(N_DONE_EMPTY, 1);
        return;
    }
    let frame = crate::frame::current();
    let finals: Vec<(u64, u64)> = physical.iter().filter(|c| plausible(c.0, c.1)).map(|&(at, len)| (to_card(at), len)).collect();
    // SAFETY: the thunk's stack pointer as it was: the call's return address.
    let by = if stack >= 0x1_0000 { crate::callers::in_title(unsafe { *(stack as *const usize) }).unwrap_or(0) as u32 } else { 0 };
    // The title says the chunks final: at both views (`crate::owntex`).
    for &(at, len) in physical.iter().filter(|c| plausible(c.0, c.1)) {
        crate::owntex::announce(at as usize, len as usize, crate::owntex::Source::Done);
        crate::owntex::announce(to_card(at) as usize, len as usize, crate::owntex::Source::Done);
    }
    let mut bytes = 0;
    {
        let mut life = life_mut();
        for &(start, len) in &finals {
            bytes += life.finish(start, len, frame);
            life.finished_by(start, by);
        }
    }
    flush();
    count(N_DONE_BYTES, bytes);
    #[cfg(feature = "diagnostics")]
    for &(at, len) in physical.iter().filter(|c| plausible(c.0, c.1)) {
        crate::faultbook::note(crate::faultbook::What::Done, at as usize >> 16, (at + len - 1) as usize >> 16, 0);
    }
}

/// title+0x4f65910: pages `[ecx & 0x1fffff, + ecx >> 21)` are being written
/// (`dl` 1) or written (0).
extern "system" fn pages(kept: *const [usize; 15], _stack: usize) {
    let _timed = timed(3);
    if !WORKING.load(Relaxed) || kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    let (id, writing) = unsafe { ((*kept)[RCX] as u32, (*kept)[RDX] as u8 != 0) };
    if id < FIRST_ID {
        return;
    }
    let (first, n) = (u64::from(id & 0x1f_ffff), u64::from(id >> 21));
    if heap().is_none() {
        return;
    }
    count(if writing { N_WRITING } else { N_WRITTEN }, n);
    // Written: final at both views (`crate::owntex`).
    if !writing && let Some(h) = heap() {
        let at = h.cpu + first * PAGE;
        crate::owntex::announce(at as usize, (n * PAGE) as usize, crate::owntex::Source::Pages);
        crate::owntex::announce(h.to_card(at) as usize, (n * PAGE) as usize, crate::owntex::Source::Pages);
    }
    let made = life_mut().batch(first, n, writing);
    flush();
    count(N_PAGE_BYTES, made);
    #[cfg(feature = "diagnostics")]
    if !writing && let Some(h) = heap() {
        let at = (h.cpu + first * PAGE) as usize;
        crate::faultbook::note(crate::faultbook::What::Final, at >> 16, (at >> 16) + n as usize - 1, 0);
    }
}

/// title+0x532f140: a video frame is final (counted; R14 stays watched).
extern "system" fn video(kept: *const [usize; 15], _stack: usize) {
    let _timed = timed(4);
    if !WORKING.load(Relaxed) || kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    let movie = unsafe { (*kept)[RCX] } as u64;
    // The routine's own test (title+0x532f147..): [movie+0x198] == 0 and byte [movie+0x1c4] == 9.
    let (Some(a), Some(b)) = (read::<8>(movie + 0x198), read::<1>(movie + 0x1c4)) else {
        return;
    };
    if u64::from_le_bytes(a) == 0 && b[0] == 9 {
        count(N_VIDEO, 1);
    }
}

/// Frames a unit told written is left out of the answers.
const TOLD_FRAMES: u64 = 2;

/// A write the title's code tells of, of `len` bytes at `at` (its own
/// address): the units there are new and held out a moment ([`Life::told`]).
/// A look first, shared: most matrices stored are no unit's.
fn told_write(at: u64, len: u64) {
    if !TOLD_WORKING.load(Relaxed) || at < 0x1_0000 {
        return;
    }
    let from = to_card(at);
    let to = from.saturating_add(len);
    if !with(|life| !life.over(from, to).is_empty()).unwrap_or(false) {
        return;
    }
    let bytes = life_mut().told(from, to, TOLD_FRAMES);
    if bytes != 0 {
        count(N_TOLD, 1);
        count(N_TOLD_BYTES, bytes);
    }
}

/// title+0xa12529: `rax` the parent definition, `rcx` the instance's index;
/// the item is `[[rax+0x110]+0x90] + rcx*0x40`.
extern "system" fn r5_hide(kept: *const [usize; 15], _stack: usize) {
    let _timed = timed(5);
    if kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    let (parent, index) = unsafe { ((*kept)[RAX] as u64, (*kept)[RCX] as u64) };
    let Some(list) = read::<8>(parent + 0x110).map(u64::from_le_bytes) else {
        return;
    };
    if let Some(items) = read::<8>(list + 0x90).map(u64::from_le_bytes) {
        told_write(items + index * 0x40, 0x40);
    }
}

/// title+0x55c772e: `rdx` the item array, `rax` the index.
extern "system" fn r5_tint(kept: *const [usize; 15], _stack: usize) {
    let _timed = timed(6);
    if kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    let (items, index) = unsafe { ((*kept)[RDX] as u64, (*kept)[RAX] as u64 & 0xffff_ffff) };
    told_write(items + index * 0x40, 0x40);
}

/// title+0x4f14830: a 3x4 matrix stored at `rcx` (48 bytes).
extern "system" fn matrix_store(kept: *const [usize; 15], _stack: usize) {
    let _timed = timed(7);
    if kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    told_write(unsafe { (*kept)[RCX] } as u64, 0x30);
}

/// What the texture creation's beginning saw, for its end on this thread.
#[derive(Clone, Copy)]
struct Began {
    object: u64,
    /// The initialiser names bytes (`[rdx]` set).
    data: bool,
    path: u32,
    /// Made by the mip-streaming manager (a return address above lies in it).
    mip: bool,
}

thread_local! {
    static BEGAN: std::cell::RefCell<Vec<Began>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// title+0x193de10: `rcx` the texture, `rdx` the initialiser or null.
extern "system" fn texture_making(kept: *const [usize; 15], stack: usize) {
    let _timed = timed(8);
    if !WORKING.load(Relaxed) || kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    let kept = unsafe { &*kept };
    let (object, init) = (kept[RCX] as u64, kept[RDX] as u64);
    let data = init != 0 && read::<8>(init).is_some_and(|b| u64::from_le_bytes(b) != 0);
    // SAFETY: the routine's first instruction has not run: the stack pointer
    // and registers are its caller's.
    let stack = unsafe { crate::port_classes::callers::<4>(stack, kept) };
    let mip = stack.iter().any(|&r| r > MIP_MANAGER.0 && r <= MIP_MANAGER.1);
    BEGAN.with_borrow_mut(|b| {
        if b.len() < 16 {
            b.push(Began { object, data, path: stack[0], mip });
        }
    });
}

/// The texture's class by where its creation returns to.
fn texture_class(path: u32, data: bool) -> usize {
    match path {
        PLACED_TEXTURE => 0,
        FACTORY_TEXTURE if data => 1,
        FACTORY_TEXTURE => 2,
        TRANSIENT_TEXTURE => 3,
        _ => 4,
    }
}

/// The words of a title texture or buffer object read here: (bytes
/// `[+8] * ([+0xc] & 0xfff)`, memory `[+0x18]`, resource `[+0x20]`; the
/// stored size compared at title+0x3250de..+0x3250f4 for textures).
fn object_words(object: u64) -> Option<(u64, u64, u64)> {
    let w: [u8; 0x28] = read(object)?;
    let count = u64::from(u32::from_le_bytes(w[8..12].try_into().ok()?));
    let unit = u64::from(u16::from_le_bytes(w[0xc..0xe].try_into().ok()?) & 0xfff);
    Some((count * unit, u64_at(&w, 0x18), u64_at(&w, 0x20)))
}

/// title+0x193e2ea: the texture creation ends, `al` whether it made it.
extern "system" fn texture_made(kept: *const [usize; 15], _stack: usize) {
    let _timed = timed(9);
    if !WORKING.load(Relaxed) || kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    let ok = unsafe { (*kept)[RAX] } as u8 != 0;
    let Some(began) = BEGAN.with_borrow_mut(Vec::pop) else {
        return;
    };
    if !ok {
        return;
    }
    let class = texture_class(began.path, began.data);
    object_made(began.object, CLASSES + class);
    if began.mip
        && let Some((len, memory, _)) = object_words(began.object)
        && plausible(memory, len)
    {
        let start = to_card(memory);
        MIP.write().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(began.object, (start, len));
    }
    // R11: laid out from bytes into title memory, sampled only (no resource).
    if class == 1
        && let Some((len, memory, resource)) = object_words(began.object)
        && resource == 0
        && plausible(memory, len)
    {
        let start = to_card(memory);
        life_mut().own(start, len, Kind::Texture, began.object, crate::frame::current());
        flush();
    }
}

/// title+0x56f7fc0: a texture is given a resource over its memory (R13).
extern "system" fn texture_given(kept: *const [usize; 15], _stack: usize) {
    let _timed = timed(10);
    if !WORKING.load(Relaxed) || kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    let object = unsafe { (*kept)[RCX] } as u64;
    // (The routine returns at once if it has one: title+0x56f7fc9.)
    if read::<8>(object + 0x20).is_some_and(|b| u64::from_le_bytes(b) == 0) {
        count(N_GIVEN, 1);
    }
}

/// title+0x4fb0460: the texture in `rcx` is released.
extern "system" fn texture_gone(kept: *const [usize; 15], _stack: usize) {
    let _timed = timed(11);
    if !WORKING.load(Relaxed) || kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    let object = unsafe { (*kept)[RCX] } as u64;
    object_gone(object);
    if let Some(mip) = MIP.write().unwrap_or_else(|e| e.into_inner()).as_mut() {
        mip.remove(&object);
    }
    let end = life_mut().end_object(object);
    if let Some((start, len, epoch)) = end {
        ended(start, len, epoch);
    }
    flush();
}

/// `crate::port_classes`: the title made the buffer `object` over
/// `[start, start + len)` (the card's address) as `made`.
pub(crate) fn buffer_made(object: u64, start: u64, len: u64, made: &crate::port_classes::Made) {
    let _timed = timed(12);
    use crate::port_classes::{INIT_DATA, INIT_UNKNOWN, UNORDERED};
    if !WORKING.load(Relaxed) {
        return;
    }
    let class = if made.path == PLACED_BUFFER {
        0
    } else if made.path == BROUGHT.0 && made.place == BROUGHT.1 {
        2
    } else if ROTATING.contains(&made.place) {
        3
    } else if TRANSIENT_BUFFERS.contains(&made.path) {
        4
    } else if made.usage & UNORDERED != 0 {
        5
    } else if made.init != INIT_UNKNOWN && made.init & INIT_DATA != 0 {
        1
    } else {
        6
    };
    object_made(object, class);
    // Instance lists stay off the texture switch (`crate::owntex`): the
    // processor writes them with no word.
    if class == 2 {
        crate::owntex::instance_list(start, len);
    }
    let kind = match class {
        1 => Kind::Buffer,
        2 => Kind::Brought,
        _ => return,
    };
    #[cfg(feature = "diagnostics")]
    PLACES.write().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(object, (made.path, made.place, len));
    // A constants table the title made over card memory of ours (`VICTORY_CONSTANTS_TABLE`,
    // `crate::consttable`) is not title memory to answer for: its views are bound in that
    // buffer and the title's copies into it run on the card, both by that module. The object
    // stays counted above; its range is not taken.
    if crate::consttable::holds(start) {
        return;
    }
    if plausible(start, len) {
        life_mut().own(start, len, kind, object, crate::frame::current());
        flush();
    }
}

/// `crate::port_classes`: the title's destructor of the buffer `object`
/// whose memory the card reads at `start`.
pub(crate) fn buffer_gone(object: u64, start: u64) {
    let _timed = timed(13);
    if !WORKING.load(Relaxed) {
        return;
    }
    let _ = (object_gone(object), start);
    let end = life_mut().end_object(object);
    if let Some((start, len, epoch)) = end {
        ended(start, len, epoch);
    }
    flush();
}

/// `crate::port_locks`: the title locked its object `object` (a buffer or
/// texture): an owned one is not answered until its unlock.
pub(crate) fn locked(object: usize) {
    let _timed = timed(14);
    if !WORKING.load(Relaxed) || object == 0 {
        return;
    }
    let (was, _span) = {
        let mut life = life_mut();
        (life.lock(object as u64), life.span_of(object as u64))
    };
    if was {
        count(N_LOCKS, 1);
        #[cfg(feature = "diagnostics")]
        if let Some((start, len)) = _span {
            disarm(start, start + len, false);
        }
    }
    #[cfg(feature = "diagnostics")]
    proof::locked_place(object as u64);
}

/// `crate::port_locks`: the title unlocks its object: final again.
pub(crate) fn unlocked(object: usize) {
    let _timed = timed(15);
    if WORKING.load(Relaxed) && object != 0 && life_mut().unlock(object as u64, crate::frame::current()) {
        count(N_UNLOCKS, 1);
    }
}

// ---------------------------------------------------------------------------
// What the layer is told by the runtime (`crate::watch`).

/// Our write into title memory `[at, at + len)` (DirectStorage, a file read)
/// is coming or came: the units there are at a new generation; one into a
/// final unit is counted (a write after "done").
pub(crate) fn ours_wrote(at: usize, len: usize) {
    if !WORKING.load(Relaxed) || len == 0 {
        return;
    }
    #[cfg(feature = "diagnostics")]
    disarm(at as u64, at.saturating_add(len) as u64, false);
    let from = to_card(at as u64);
    let after = life_mut().changed(from, from.saturating_add(len as u64), false);
    flush();
    if after != 0 {
        count(N_OURS_AFTER, 1);
        count(N_OURS_AFTER_BYTES, after);
    }
}

/// Title memory `[at, at + len)` is mapped anew (`side`: 1 processor side, 2
/// the card's, 3 unmapped): what shows there is new.
pub(crate) fn remapped(at: usize, len: usize, side: u8) {
    #[cfg(feature = "diagnostics")]
    crate::faultbook::note(crate::faultbook::What::Remapped, at >> 16, at.saturating_add(len).saturating_sub(1) >> 16, u64::from(side));
    let _ = side;
    if !WORKING.load(Relaxed) || len == 0 {
        return;
    }
    #[cfg(feature = "diagnostics")]
    disarm(at as u64, at.saturating_add(len) as u64, true);
    let from = to_card(at as u64);
    life_mut().changed(from, from.saturating_add(len as u64), true);
}

/// The side of title memory at `at` for [`remapped`]: 1 the tiled heap's
/// processor side, 2 its card side, 0 elsewhere.
pub(crate) fn side_of(at: usize) -> u8 {
    match heap() {
        Some(h) if (at as u64).wrapping_sub(h.cpu) < h.size => 1,
        Some(h) if (at as u64).wrapping_sub(h.card) < h.size => 2,
        _ => 0,
    }
}

// ---------------------------------------------------------------------------
// The answers (`Shadow`'s request, `crate::texture`).

/// What a refresh of `[address, address + len)` of the copy numbered `id`,
/// which holds title memory `window`, is.
pub(crate) fn answer(id: u64, window: (usize, usize), address: usize, len: usize) -> Own {
    if !acting() || len == 0 {
        return Own::No;
    }
    let (from, to) = (address as u64, address.saturating_add(len) as u64);
    let (own, why, unit_copy) = with(|life| {
        life.now.store(crate::frame::current(), Relaxed);
        let own = life.answer(id as u32, (window.0 as u64, window.1 as u64), from, to);
        let why = (own == Own::No).then(|| life.why_not(from, to));
        // A unit's own copy holds exactly its unit (`flush`): one that starts there.
        let unit_copy = life.units.get(&(window.0 as u64)).is_some_and(|u| u.registered);
        (own, why, unit_copy)
    })
    .unwrap_or((Own::No, Some(Refusal::NoUnit), false));
    match (&own, why) {
        (Own::Held, _) => ANSWERED[if unit_copy { 0 } else { 2 }].fetch_add(1, Relaxed),
        (Own::Take(_), _) => ANSWERED[if unit_copy { 1 } else { 3 }].fetch_add(1, Relaxed),
        (Own::No, Some(why)) => {
            if why == Refusal::NoUnit {
                NO_UNIT_BY_SIDE[usize::from(side_of(address))].fetch_add(1, Relaxed);
            }
            REFUSED[why as usize].fetch_add(1, Relaxed)
        }
        (Own::No, None) => 0,
    };
    match &own {
        Own::Held => count(N_HELD, 1),
        Own::Take(t) => {
            count(N_TAKEN, 1);
            count(N_TAKEN_BYTES, (t.to - t.from) as u64);
        }
        Own::No => {}
    }
    own
}

/// The copy numbered `id` took what `taking` named.
pub(crate) fn took(id: u64, taking: &Taking) {
    with(|life| life.took(id as u32, taking));
}

/// The generation of a title texture's memory `[at, at + len)` if all of it
/// is owned (`crate::texture`: detiled once a generation, never watched or
/// hashed); none if not, or not acting.
pub(crate) fn texture_generation(at: usize, len: usize) -> Option<u64> {
    if !acting() || len == 0 {
        return None;
    }
    let from = to_card(at as u64);
    with(|life| {
        life.now.store(crate::frame::current(), Relaxed);
        life.generation(from, from.saturating_add(len as u64))
    })
    .flatten()
}

// ---------------------------------------------------------------------------
// The census and the proof (diagnostics).

#[cfg(feature = "diagnostics")]
pub(crate) use proof::{check_now, differed, fault, frame, texture_checked, title_changed, unreadable};

#[cfg(feature = "diagnostics")]
fn disarm(from: u64, to: u64, gone: bool) {
    proof::disarm(from, to, gone);
}

#[cfg(feature = "diagnostics")]
mod proof {
    use super::*;
    use std::sync::Mutex;
    use windows_sys::Win32::System::Memory::{PAGE_READONLY, PAGE_READWRITE, VirtualProtect};

    const KP: u64 = 4096;
    /// One owned answer in this many is compared; no more than this a frame.
    const CHECK_EVERY: u64 = 16;
    const CHECK_A_FRAME: u64 = 256 << 10;
    const CHECK_PIECE: usize = 64 << 10;
    /// The most 4 KiB pages made read-only in a frame.
    const ARM_A_FRAME: u64 = 16 << 10;

    /// The bytes found differing, by what they lie in ([`Lies`]), since the line.
    static LIES_BYTES: [AtomicU64; LIES] = [const { AtomicU64::new(0) }; LIES];
    /// Of those in final units: in buffer objects or not.
    static IN_OBJECT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    /// Sampled compares, their bytes, those that differed and their bytes;
    /// the same for textures.
    static CHECKS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
    /// Pages written by the title after "done" (faults on read-only pages
    /// of final units), by kind; beside a unit on such a page; armed now.
    static TRIPS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
    static BESIDE: AtomicU64 = AtomicU64::new(0);
    /// The instructions that tripped, by kind: image offset (or the address
    /// outside the image) to pages.
    static SITES: Mutex<Option<HashMap<(u8, usize), u64>>> = Mutex::new(None);

    /// Pages made read-only: 4 KiB page (processor address) to the unit's
    /// start (card address) and its kind.
    static ARMED: Mutex<BTreeMap<u64, (u64, Kind)>> = Mutex::new(BTreeMap::new());
    /// Units armed: start to generation (armed again at a new one).
    static ARMED_UNITS: Mutex<Option<HashMap<u64, u64>>> = Mutex::new(None);

    pub(crate) fn differed(at: usize, bytes: u64) {
        if !WORKING.load(Relaxed) {
            return;
        }
        let card = to_card(at as u64);
        let lies = with(|life| life.lies(card)).unwrap_or(Lies::Elsewhere);
        LIES_BYTES[lies as usize].fetch_add(bytes, Relaxed);
        let in_object = crate::port_classes::object_end(at as u64).is_some();
        if lies == Lies::Done {
            IN_OBJECT[usize::from(!in_object)].fetch_add(bytes, Relaxed);
        }
        // The asker is not known where bytes are compared (0xff).
        crate::faultbook::note(crate::faultbook::What::Differed, at >> 16, bytes as usize, 0xff | if in_object { 0 } else { 0x100 } | (lies as u64) << 16);
    }

    /// If this owned answer, for `[from, to)`, is one the proof compares: the
    /// piece of it to compare.
    pub(crate) fn check_now(from: usize, to: usize) -> Option<(usize, usize)> {
        static N: AtomicU64 = AtomicU64::new(0);
        static FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
        static USED: AtomicU64 = AtomicU64::new(0);
        if !checking() || from >= to {
            return None;
        }
        let n = N.fetch_add(1, Relaxed);
        if !n.is_multiple_of(CHECK_EVERY) {
            return None;
        }
        let frame = crate::frame::current();
        if FRAME.swap(frame, Relaxed) != frame {
            USED.store(0, Relaxed);
        }
        let len = to - from;
        let (a, b) = if len <= CHECK_PIECE {
            (from, to)
        } else {
            let at = from + ((n / CHECK_EVERY) % len.div_ceil(CHECK_PIECE) as u64) as usize * CHECK_PIECE;
            (at, (at + CHECK_PIECE).min(to))
        };
        (USED.fetch_add((b - a) as u64, Relaxed) < CHECK_A_FRAME).then_some((a, b))
    }

    /// The proof compared `[from, to)` of a copy it answered for: `differing`
    /// bytes. A difference makes the units there new (their copies take
    /// them again).
    /// The pieces looked at, by their range: the generation they were
    /// first looked at in and the digest of the title's bytes then.
    static DIGESTS: Mutex<Option<HashMap<(usize, usize), (u64, Vec<u128>)>>> = Mutex::new(None);
    const DIGESTS_MOST: usize = 50_000;
    /// Changes said in the log so far (the first ones only).
    static SAID: AtomicU64 = AtomicU64::new(0);

    /// The proof's question for an owned answer's piece `[from, to)`: did
    /// title memory change there within the generation it is owned at? The
    /// first look at a piece in a generation notes a digest of its bytes;
    /// a later look in the same generation that finds other bytes is a
    /// change nobody told (counted by what it lies in, and the units there
    /// move to a new generation: their copies take them again). This asks
    /// title memory only, so it holds whatever the copies are and whenever
    /// their refreshes run.
    pub(crate) fn title_changed(from: usize, to: usize) -> bool {
        let card = to_card(from as u64);
        let Some(generation) = with(|life| life.generation(card, card + (to - from) as u64)).flatten() else {
            return false;
        };
        let mut title = vec![0u8; to - from];
        if readable_at(from, to - from, &mut title).is_none() {
            READS[2].fetch_add(1, Relaxed);
            return false;
        }
        let digest: Vec<u128> = title.chunks(4096).map(|c| crate::texture::digest(c).0).collect();
        let mut digests = DIGESTS.lock().unwrap_or_else(|e| e.into_inner());
        let digests = digests.get_or_insert_with(HashMap::new);
        match digests.get(&(from, to)) {
            Some((g, d)) if *g == generation => {
                let changed: Vec<usize> = d.iter().zip(&digest).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
                let differing = changed.len() as u64 * 4096;
                drop(title);
                if differing != 0 && SAID.fetch_add(1, Relaxed) < 40 {
                    let about = with(|life| life.about(card)).flatten();
                    tracing::warn!(
                        piece = format_args!("{from:#x}+{:#x}", to - from),
                        pages = ?changed,
                        unit = ?about.map(|(s, n, k, since, by)| format!("{s:#x}+{n:#x} {k:?} final at frame {since} (now {}) by title+{by:#x}", crate::frame::current())),
                        "own resources proof: title memory of an owned piece changed within its generation, nobody telling"
                    );
                }
                checked(from, to, differing);
                differing != 0
            }
            _ => {
                if digests.len() >= DIGESTS_MOST {
                    digests.clear();
                }
                digests.insert((from, to), (generation, digest));
                FIRST_LOOKS.fetch_add(1, Relaxed);
                false
            }
        }
    }

    /// Pieces looked at for the first time in their generation (a digest noted).
    static FIRST_LOOKS: AtomicU64 = AtomicU64::new(0);

    fn checked(from: usize, to: usize, differing: u64) {
        CHECKS[0].fetch_add(1, Relaxed);
        CHECKS[1].fetch_add((to - from) as u64, Relaxed);
        let card = to_card(from as u64);
        let lies = with(|life| life.lies(card)).unwrap_or(Lies::Elsewhere) as usize;
        CHECK_LIES[lies * 3].fetch_add(1, Relaxed);
        if differing != 0 {
            CHECKS[2].fetch_add(1, Relaxed);
            CHECKS[3].fetch_add(differing, Relaxed);
            CHECK_LIES[lies * 3 + 1].fetch_add(1, Relaxed);
            CHECK_LIES[lies * 3 + 2].fetch_add(differing, Relaxed);
            life_mut().changed(card, card + (to - from) as u64, true);
        }
    }

    /// Bytes the census found differing on pages it could not read (left out).
    static UNREADABLE: AtomicU64 = AtomicU64::new(0);

    pub(crate) fn unreadable(bytes: u64) {
        UNREADABLE.fetch_add(bytes, Relaxed);
    }

    /// Locks of buffers made with bytes (or R5) since the line, by creation:
    /// (where it returned to, place) -> (locks, distinct objects, their bytes).
    static LOCKED: Mutex<Option<(HashMap<(u32, u32), (u64, u64, u64)>, std::collections::HashSet<u64>)>> = Mutex::new(None);

    pub(crate) fn locked_place(object: u64) {
        let Some(&(path, place, len)) = PLACES.read().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|p| p.get(&object)) else {
            return;
        };
        let mut g = LOCKED.lock().unwrap_or_else(|e| e.into_inner());
        let (by, seen) = g.get_or_insert_with(Default::default);
        let row = by.entry((path, place)).or_default();
        row.0 += 1;
        if seen.insert(object) {
            row.1 += 1;
            row.2 += len;
        }
    }

    /// The proof's reads of title memory: at the copy's own address, at the
    /// processor side's twin, neither (not compared).
    static READS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

    /// Reads title memory `[at, at + len)` into `into` where the processor
    /// can: at `at`, or (the tiled heap's card side) at its processor twin.
    /// The address read, if either could be.
    pub(crate) fn readable_at(at: usize, len: usize, into: &mut [u8]) -> Option<usize> {
        if crate::host::read_into(at as *const u8, &mut into[..len]) {
            READS[0].fetch_add(1, Relaxed);
            return Some(at);
        }
        let twin = heap().map(|h| h.to_cpu(at as u64) as usize).filter(|&t| t != at)?;
        crate::host::read_into(twin as *const u8, &mut into[..len]).then(|| {
            READS[1].fetch_add(1, Relaxed);
            twin
        })
    }

    /// Sampled compares by what the piece's first byte lies in: compares,
    /// those that differed, their differing bytes.
    static CHECK_LIES: [AtomicU64; 3 * LIES] = [const { AtomicU64::new(0) }; 3 * LIES];

    /// The proof hashed an owned texture's memory: whether it differed from
    /// what was detiled.
    pub(crate) fn texture_checked(differing: bool) {
        CHECKS[4].fetch_add(1, Relaxed);
        CHECKS[5].fetch_add(u64::from(differing), Relaxed);
    }

    /// Whether the texture proof looks this time (one in [`CHECK_EVERY`]).
    pub(crate) fn texture_turn() -> bool {
        static N: AtomicU64 = AtomicU64::new(0);
        checking() && N.fetch_add(1, Relaxed).is_multiple_of(CHECK_EVERY)
    }

    fn protect(page: u64, protection: u32) -> Option<u32> {
        let mut old = 0;
        // SAFETY: a page of title memory, made read-only or writable again;
        // the handler of `crate::watch` lets through what faults on it.
        (unsafe { VirtualProtect(page as *const _, KP as usize, protection, &mut old) } != 0).then_some(old)
    }

    /// Makes the pages of final units read-only, those not armed at their
    /// generation yet, up to [`ARM_A_FRAME`] pages.
    fn arm() {
        let Some(h) = heap() else {
            return;
        };
        let finals: Vec<(u64, u64, Kind, u64)> = with(|life| life.finals().collect()).unwrap_or_default();
        let mut units = ARMED_UNITS.lock().unwrap_or_else(|e| e.into_inner());
        let units = units.get_or_insert_with(HashMap::new);
        let mut armed = ARMED.lock().unwrap_or_else(|e| e.into_inner());
        let mut budget = ARM_A_FRAME;
        for (start, len, kind, generation) in finals {
            if budget == 0 {
                break;
            }
            if units.get(&start) == Some(&generation) {
                continue;
            }
            units.insert(start, generation);
            // The processor's side, the pages wholly inside the unit.
            let cpu = h.to_cpu(start);
            let (first, last) = (cpu.div_ceil(KP) * KP, (cpu + len) / KP * KP);
            let mut page = first;
            while page < last && budget != 0 {
                budget -= 1;
                if !armed.contains_key(&page) && !crate::watch::guarded(page as usize, (page + KP) as usize) {
                    match protect(page, PAGE_READONLY) {
                        Some(PAGE_READWRITE) => {
                            armed.insert(page, (start, kind));
                        }
                        Some(old) => {
                            protect(page, old);
                        }
                        None => {}
                    }
                }
                page += KP;
            }
        }
        TRIPS[5].store(armed.len() as u64, Relaxed);
    }

    /// The proof is off (a phase of `VICTORY_AB`): every page it made
    /// read-only is writable again, and armed anew when it is back on.
    fn disarm_all() {
        let pages: Vec<u64> = {
            let mut armed = ARMED.lock().unwrap_or_else(|e| e.into_inner());
            if armed.is_empty() {
                return;
            }
            std::mem::take(&mut *armed).into_keys().collect()
        };
        for page in pages {
            protect(page, PAGE_READWRITE);
        }
        if let Some(units) = ARMED_UNITS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            units.clear();
        }
        TRIPS[5].store(0, Relaxed);
    }

    /// The pages of `[from, to)` (either side) are no longer armed; made
    /// writable again unless `gone` (unmapped or mapped anew: a new view).
    pub(crate) fn disarm(from: u64, to: u64, gone: bool) {
        if !checking() || from >= to {
            return;
        }
        let mut armed = ARMED.lock().unwrap_or_else(|e| e.into_inner());
        if armed.is_empty() {
            return;
        }
        let h = heap();
        let mut ranges = vec![(from, to)];
        if let Some(h) = h {
            let (a, b) = (h.to_cpu(from), h.to_cpu(to - 1) + 1);
            if a != from {
                ranges.push((a, b));
            }
        }
        for (a, b) in ranges {
            let pages: Vec<u64> = armed.range(a / KP * KP..b).map(|(&p, _)| p).collect();
            for p in pages {
                armed.remove(&p);
                if !gone {
                    protect(p, PAGE_READWRITE);
                }
            }
        }
    }

    /// A write fault at `at` by the instruction at `instruction`: if it is
    /// on a page the proof made read-only, it is counted and let through
    /// (the unit is new for its copies). Whether it was one of ours.
    pub(crate) fn fault(at: usize, instruction: usize) -> bool {
        if !checking() {
            return false;
        }
        let page = at as u64 / KP * KP;
        let Some((start, kind)) = ARMED.lock().unwrap_or_else(|e| e.into_inner()).remove(&page) else {
            return false;
        };
        let card = to_card(at as u64);
        let inside = with(|life| life.at(card).is_some_and(|(s, _, _)| s == start)).unwrap_or(false);
        if inside {
            TRIPS[kind as usize].fetch_add(1, Relaxed);
            let site = crate::callers::in_title(instruction).unwrap_or(instruction);
            *SITES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).entry((kind as u8, site)).or_default() += 1;
            life_mut().changed(card, card + 1, true);
        } else {
            BESIDE.fetch_add(1, Relaxed);
        }
        // The watch's own guard there now: left to it, which opens the page.
        if crate::watch::guarded(at, at + 1) {
            return false;
        }
        protect(page, PAGE_READWRITE).is_some()
    }

    /// The title's present is over: the proof's pages, and the line once a
    /// second.
    pub(crate) fn frame() {
        if !WORKING.load(Relaxed) {
            return;
        }
        if checking() {
            arm();
        } else {
            disarm_all();
        }
        static LAST: AtomicU64 = AtomicU64::new(0);
        static FRAMES: AtomicU64 = AtomicU64::new(0);
        static PRESENT: AtomicU64 = AtomicU64::new(0);
        static LONGEST: AtomicU64 = AtomicU64::new(0);
        let frames = FRAMES.fetch_add(1, Relaxed) + 1;
        let now = crate::host::now_ms();
        let before = PRESENT.swap(now, Relaxed);
        if before != 0 {
            LONGEST.fetch_max(now.saturating_sub(before), Relaxed);
        }
        let last = LAST.load(Relaxed);
        if now < last + 1000 || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
            return;
        }
        FRAMES.store(0, Relaxed);
        say(frames.max(1));
        super::say_costs(frames.max(1), LONGEST.swap(0, Relaxed));
    }

    fn say(frames: u64) {
        let take = |a: &[AtomicU64]| a.iter().map(|n| n.swap(0, Relaxed)).collect::<Vec<u64>>();
        let made = take(&MADE);
        let gone = take(&GONE);
        let n = take(&N);
        let lies = take(&LIES_BYTES);
        let in_object = take(&IN_OBJECT);
        let checks = take(&CHECKS);
        let trips = [TRIPS[0].swap(0, Relaxed), TRIPS[1].swap(0, Relaxed), TRIPS[2].swap(0, Relaxed), TRIPS[3].swap(0, Relaxed), TRIPS[5].load(Relaxed)];
        let beside = BESIDE.swap(0, Relaxed);
        let alive: Vec<u64> = ALIVE.iter().map(|a| a.load(Relaxed)).collect();
        let units = with(Life::alive).unwrap_or_default();
        let counts = with(|l| l.counts).unwrap_or_default();
        // The mip-streaming manager's textures: wholly in written pages or
        // final units (told), or not.
        let mip: Vec<(u64, u64)> = MIP.read().unwrap_or_else(|e| e.into_inner()).as_ref().map(|m| m.values().copied().collect()).unwrap_or_default();
        let mip_told = with(|l| mip.iter().filter(|&&(s, n)| l.generation(s, s + n).is_some()).count()).unwrap_or(0);
        let per = |x: u64| x as f64 / frames as f64;
        let classes = |names: &[&str], off: usize| {
            names
                .iter()
                .enumerate()
                .filter(|(_, n)| **n != "-")
                .map(|(i, name)| format!("{name} {} (+{} -{})", alive[off + i], made[off + i], gone[off + i]))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let all_lies: u64 = lies.iter().sum();
        let lies_text = LIES_NAMES
            .iter()
            .zip(&lies)
            .map(|(name, b)| format!("{name} {:.1} KB ({:.0}%)", per(*b) / 1024.0, if all_lies == 0 { 0.0 } else { *b as f64 * 100.0 / all_lies as f64 }))
            .collect::<Vec<_>>()
            .join(", ");
        tracing::info!(
            frames,
            "own resources: alive buffers [{}]; textures [{}] (of them the mip-streaming manager's {}, told {}); given a resource later {}; units {} ({:.1} MB), final {} ({:.1} MB); replaced {}, final with no address told {}, buried {}, burials of a place used again {}",
            classes(&BUFFER_NAMES, 0),
            classes(&TEXTURE_NAMES, CLASSES),
            mip.len(),
            mip_told,
            n[N_GIVEN],
            units[0],
            units[1] as f64 / 1048576.0,
            units[2],
            units[3] as f64 / 1048576.0,
            counts[0],
            counts[1],
            counts[2],
            counts[3]
        );
        tracing::info!(
            "own resources a frame: chunks given addresses {:.1} processor ({:.1} KB) {:.1} card ({:.1} KB), given back {:.1}; write-backs (done) {:.2} ({:.1} KB made final, {:.2} with no card part); pages being written {:.1}, written {:.1} ({:.1} KB final); video frames final {:.2}; locks of owned {:.2}, unlocks {:.2}; our writes into final units {:.2} ({:.1} KB); answers held {:.1}, taken {:.1} ({:.1} KB); units given copies of their own {:.2}, let go {:.2}; writes told into units {:.2} ({:.2} KB)",
            per(n[N_CHUNKS_A]),
            per(n[N_BYTES_A]) / 1024.0,
            per(n[N_CHUNKS_B]),
            per(n[N_BYTES_B]) / 1024.0,
            per(n[N_FREED]),
            per(n[N_DONE]),
            per(n[N_DONE_BYTES]) / 1024.0,
            per(n[N_DONE_EMPTY]),
            per(n[N_WRITING]),
            per(n[N_WRITTEN]),
            per(n[N_PAGE_BYTES]) / 1024.0,
            per(n[N_VIDEO]),
            per(n[N_LOCKS]),
            per(n[N_UNLOCKS]),
            per(n[N_OURS_AFTER]),
            per(n[N_OURS_AFTER_BYTES]) / 1024.0,
            per(n[N_HELD]),
            per(n[N_TAKEN]),
            per(n[N_TAKEN_BYTES]) / 1024.0,
            per(n[N_COPIES]),
            per(n[N_COPIES_GONE]),
            per(n[N_TOLD]),
            per(n[N_TOLD_BYTES]) / 1024.0,
        );
        let unreadable = UNREADABLE.swap(0, Relaxed);
        if all_lies != 0 || unreadable != 0 {
            tracing::info!(
                "own resources: bytes found differing a frame {:.1} KB (readable pages only; {:.1} KB more on pages that could not be read, left out), by what they lie in: {lies_text}; of the told-done ones {:.1} KB in buffer objects, {:.1} KB outside them",
                per(all_lies) / 1024.0,
                per(unreadable) / 1024.0,
                per(in_object[0]) / 1024.0,
                per(in_object[1]) / 1024.0
            );
        }
        {
            let looks = crate::port_writes::flag_counts();
            if looks.iter().any(|&(n, _)| n != 0) {
                let names = ["+0x4e9d2ae", "+0x4e9d821", "+0x4e9d84f", "+0x4e9d87d", "+0x4e9d8aa"];
                let text = names
                    .iter()
                    .zip(&looks)
                    .map(|(n, &(r, s))| format!("{n} {:.1} looked, {:.1} left out", per(r), per(s)))
                    .collect::<Vec<_>>()
                    .join("; ");
                tracing::info!("the title's flag stores a frame (VICTORY_PORT_WRITES_FLAGS): {text}");
            }
        }
        {
            let a: Vec<u64> = ANSWERED.iter().map(|n| n.swap(0, Relaxed)).collect();
            let r: Vec<u64> = REFUSED.iter().map(|n| n.swap(0, Relaxed)).collect();
            if a.iter().chain(&r).any(|&n| n != 0) {
                let refusals = REFUSAL_NAMES.iter().zip(&r).map(|(n, &c)| format!("{n} {:.1}", per(c))).collect::<Vec<_>>().join(", ");
                let sides: Vec<u64> = NO_UNIT_BY_SIDE.iter().map(|n| n.swap(0, Relaxed)).collect();
                tracing::info!(
                    "own resources answers a frame: from units' own copies held {:.1}, taken {:.1}; from other copies held {:.1}, taken {:.1}; refused: {refusals}; no unit by where: tiled heap's processor side {:.1}, its card side {:.1}, elsewhere {:.1}",
                    per(a[0]),
                    per(a[1]),
                    per(a[2]),
                    per(a[3]),
                    per(sides[1]),
                    per(sides[2]),
                    per(sides[0])
                );
            }
        }
        if crate::cardonly::land_at_lock() {
            tracing::info!(
                "own resources: copies kept off card-only for a buffer the title locks (VICTORY_LAND_AT_LOCK) {:.1} a frame",
                per(crate::cardonly::KEPT_FOR_LOCK.swap(0, Relaxed))
            );
        }
        if let Some((by, seen)) = LOCKED.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let mut rows: Vec<_> = by.into_iter().collect();
            rows.sort_by(|a, b| b.1.0.cmp(&a.1.0));
            let text = rows
                .iter()
                .take(10)
                .map(|((path, place), (locks, objects, bytes))| format!("title+{path:#x} < title+{place:#x}: {:.1} locks a frame, {objects} buffers, {:.1} KB", per(*locks), *bytes as f64 / 1024.0))
                .collect::<Vec<_>>()
                .join("; ");
            tracing::info!(buffers = seen.len(), "own resources: buffers made with bytes that the title locks, by creation: {text}");
        }
        if checking() {
            let mut sites: Vec<((u8, usize), u64)> = SITES.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default().into_iter().collect();
            sites.sort_by(|a, b| b.1.cmp(&a.1));
            let top = sites
                .iter()
                .take(8)
                .map(|((k, s), n)| format!("{} title+{s:#x} {n}", ["chunk", "buffer with bytes", "texture with bytes", "R5", "processor part"][*k as usize]))
                .collect::<Vec<_>>()
                .join(", ");
            tracing::warn!(
                "own resources proof a frame: pages written by the title after done {:.2} in chunks, {:.2} in buffers with bytes, {:.2} in textures with bytes, {:.2} in R5 (beside a unit {:.2}; armed now {}) [{top}]; \
                 sampled compares {:.1} ({:.1} KB), differing {:.2} ({:.1} bytes); textures looked at {:.1}, differing {:.2}",
                per(trips[0]),
                per(trips[1]),
                per(trips[2]),
                per(trips[3]),
                per(beside),
                trips[4],
                per(checks[0]),
                per(checks[1]) / 1024.0,
                per(checks[2]),
                per(checks[3]),
                per(checks[4]),
                per(checks[5]),
            );
            let by = take(&CHECK_LIES);
            let text = LIES_NAMES
                .iter()
                .enumerate()
                .filter(|(i, _)| by[i * 3] != 0)
                .map(|(i, name)| format!("{name}: {} compared, {} differed ({} bytes)", by[i * 3], by[i * 3 + 1], by[i * 3 + 2]))
                .collect::<Vec<_>>()
                .join("; ");
            let reads = take(&READS);
            if !text.is_empty() || reads.iter().any(|&r| r != 0) {
                tracing::warn!(
                    frames,
                    read_at_the_copy_s_address = reads[0],
                    read_at_the_processor_twin = reads[1],
                    not_readable = reads[2],
                    first_looks = FIRST_LOOKS.swap(0, Relaxed),
                    "own resources proof, title memory of owned pieces looked at again within their generation, by what they lie in (differed: changed with nobody telling; bytes are the pieces' whole length): {text}"
                );
            }
        }
    }
}

#[cfg(feature = "diagnostics")]
pub(crate) use proof::texture_turn;

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u64 = 0x5_0000_0000;

    fn life() -> Life {
        let mut l = Life::default();
        l.set_pages(BASE, 0x4_0000_0000);
        l
    }

    fn held(l: &Life, copy: u32, from: u64, to: u64) -> bool {
        l.answer(copy, (0, u64::MAX), from, to) == Own::Held
    }

    /// Answers and takes as a copy does: the taking, then the note.
    fn take_all(l: &Life, copy: u32, from: u64, to: u64) -> Option<(u64, u64)> {
        match l.answer(copy, (0, u64::MAX), from, to) {
            Own::Take(t) => {
                l.took(copy, &t);
                Some((t.from as u64, t.to as u64))
            }
            _ => None,
        }
    }

    /// R5 buffers are owned at creation as a kind of their own; a kind the
    /// switch refuses is kept and counted, not answered.
    #[test]
    fn kinds_refused_are_kept_not_answered() {
        assert_eq!(refused_of(""), 0);
        assert_eq!(refused_of("brought, pages"), 1 << 3 | PAGES_BIT);
        let mut l = life();
        let a = 0x9_2000_0000;
        l.own(a, 0x100, Kind::Brought, 0xbb, 1);
        assert_eq!(l.lies(a), Lies::Brought);
        assert!(take_all(&l, 1, a, a + 0x100).is_some());
        l.refused = refused_of("brought");
        assert_eq!(l.answer(1, (0, u64::MAX), a, a + 0x100), Own::No);
        assert_eq!(l.generation(a, a + 0x100), None);
        assert_eq!(l.lies(a), Lies::Brought, "still counted");
        l.batch(0x10, 1, true);
        l.batch(0x10, 1, false);
        let p = BASE + 0x10 * PAGE;
        assert!(l.generation(p, p + PAGE).is_some());
        l.refused = PAGES_BIT;
        assert_eq!(l.generation(p, p + PAGE), None);
        assert!(l.generation(a, a + 0x100).is_some());
    }

    /// With copies of their own: a unit made final is registered once (not
    /// again at a later done of the same life), let go at its end, and one
    /// replaced by a unit made over it is let go too; kinds refused never
    /// get one.
    #[test]
    fn units_get_copies_of_their_own_and_let_them_go() {
        let mut l = life();
        l.copies = true;
        // Under the smallest size: none.
        l.copies_min = 0x4000;
        l.fill(BASE + 0x90_0000, 0x1000, Kind::Chunk, 0);
        l.finish(BASE + 0x90_0000, 0x1000, 1);
        assert!(l.todo.is_empty(), "too small for a copy of its own");
        l.copies_min = 0;
        let a = BASE + 0x80_0000;
        let e = l.fill(a, 0x2000, Kind::Chunk, 0);
        assert!(l.todo.is_empty(), "not before done");
        l.finish(a, 0x2000, 1);
        assert_eq!(std::mem::take(&mut l.todo), vec![(true, a, 0x2000, e)]);
        l.finish(a, 0x2000, 2);
        assert!(l.todo.is_empty(), "once a life");
        assert_eq!(l.end(a), Some(e));
        assert_eq!(std::mem::take(&mut l.todo), vec![(false, a, 0x2000, e)]);
        l.bury(a, e);
        assert!(l.todo.is_empty(), "let go at the end, not again at the burial");
        // Replaced before its end: let go then.
        let e2 = l.fill(a, 0x1000, Kind::Chunk, 0);
        l.finish(a, 0x1000, 3);
        l.todo.clear();
        let e3 = l.fill(a, 0x3000, Kind::Chunk, 0);
        assert_eq!(std::mem::take(&mut l.todo), vec![(false, a, 0x1000, e2)]);
        assert_ne!(e2, e3);
        // A refused kind: kept, no copy.
        l.refused = 1 << Kind::Brought as u8;
        l.own(BASE, 0x100, Kind::Brought, 7, 1);
        assert!(l.todo.is_empty());
        assert_ne!(unit_key(e3), unit_key(e2));
        assert!(unit_key(e3) > 0x7fff_ffff_ffff, "above user space");
    }

    /// A write told just before it happens: the unit is new and held out
    /// for the frames given, then taken anew; units it does not touch stay held.
    #[test]
    fn a_write_told_holds_the_unit_out_then_it_is_taken_anew() {
        let mut l = life();
        let (a, b) = (0x9_3000_0000u64, 0x9_3000_1000u64);
        l.own(a, 0x1000, Kind::Brought, 1, 1);
        l.own(b, 0x1000, Kind::Brought, 2, 1);
        l.now.store(10, Relaxed);
        take_all(&l, 1, a, a + 0x1000);
        take_all(&l, 1, b, b + 0x1000);
        assert_eq!(l.told(a + 0x40, a + 0x80, 2), 0x40);
        assert_eq!(l.answer(1, (0, u64::MAX), a, a + 0x1000), Own::No, "held out");
        assert!(held(&l, 1, b, b + 0x1000), "the other one stays held");
        l.now.store(11, Relaxed);
        assert_eq!(l.answer(1, (0, u64::MAX), a, a + 0x1000), Own::No);
        l.now.store(12, Relaxed);
        assert!(take_all(&l, 1, a, a + 0x1000).is_some(), "taken anew after");
        assert!(held(&l, 1, a, a + 0x1000));
        assert_eq!(l.told(0x9_4000_0000, 0x9_4000_0040, 2), 0, "no unit there");
    }

    /// With the unlock as the moment: a locked unit is final again at its
    /// unlock, at a new generation.
    #[test]
    fn the_unlock_can_be_the_moment() {
        let mut l = life();
        l.unlock_final = true;
        let a = 0x9_5000_0000;
        l.own(a, 0x400, Kind::Buffer, 0xb0b, 1);
        take_all(&l, 1, a, a + 0x400);
        let g = l.generation(a, a + 0x400).unwrap();
        assert!(l.lock(0xb0b));
        assert_eq!(l.answer(1, (0, u64::MAX), a, a + 0x400), Own::No, "under the lock");
        assert!(l.unlock(0xb0b, 2));
        assert!(l.generation(a, a + 0x400).unwrap() > g);
        assert!(take_all(&l, 1, a, a + 0x400).is_some());
        assert!(held(&l, 1, a, a + 0x400));
    }

    /// Copies are made on 64 KiB, a unit's own with the small switch on 4 KiB
    /// beyond 256 bytes of room.
    #[test]
    fn copy_sizes() {
        assert_eq!(copy_size_of(false, 0x1000), 0x1_0000);
        assert_eq!(copy_size_of(false, 0x1_0001), 0x2_0000);
        assert_eq!(copy_size_of(true, 0x1000), 0x2000, "256 bytes of room past the end");
        assert_eq!(copy_size_of(true, 0xe00), 0x1000);
        assert_eq!(copy_size_of(true, 0x2_3000), 0x2_4000);
        // Not a unit's key: as every buffer, whatever the switch.
        assert_eq!(copy_size(0x1234, 0x1000), 0x1_0000);
    }

    /// Why a range is not answered for, each reason once.
    #[test]
    fn refusals_by_reason() {
        let mut l = life();
        let a = BASE + 0x90_0000;
        assert_eq!(l.why_not(a, a + 0x10), Refusal::NoUnit);
        l.fill(a, 0x1000, Kind::Chunk, 0);
        assert_eq!(l.why_not(a, a + 0x10), Refusal::NotFinal);
        l.finish(a, 0x1000, 1);
        assert_eq!(l.why_not(a + 0xf00, a + 0x1100), Refusal::LeavesUnit);
        l.fill(a + 0x1000, 0x1000, Kind::Processor, 0);
        assert_eq!(l.why_not(a + 0xf00, a + 0x1100), Refusal::Processor);
        assert_eq!(l.why_not(a + 0x1100, a + 0x1200), Refusal::Processor);
        assert_eq!(l.answer(1, (0, u64::MAX), a + 0x1100, a + 0x1200), Own::No, "a processor part is never answered");
        l.own(a + 0x3000, 0x100, Kind::Brought, 9, 1);
        l.refused = 1 << Kind::Brought as u8;
        assert_eq!(l.why_not(a + 0x3000, a + 0x3010), Refusal::Kind);
        l.refused = 0;
        l.now.store(5, Relaxed);
        l.told(a, a + 0x10, 2);
        assert_eq!(l.why_not(a, a + 0x10), Refusal::NotFinal, "held out after a told write");
    }

    #[test]
    fn the_switch_reads_off_census_and_on() {
        assert_eq!(mode_of(""), 0);
        assert_eq!(mode_of("0"), 0);
        assert_eq!(mode_of("census"), 1);
        assert_eq!(mode_of(" Census "), 1);
        assert_eq!(mode_of("1"), 2);
    }

    #[test]
    fn classes_by_site() {
        assert_eq!(texture_class(PLACED_TEXTURE, false), 0);
        assert_eq!(texture_class(FACTORY_TEXTURE, true), 1);
        assert_eq!(texture_class(FACTORY_TEXTURE, false), 2);
        assert_eq!(texture_class(TRANSIENT_TEXTURE, false), 3);
        assert_eq!(texture_class(0x1234, true), 4);
        assert_eq!(TEXTURE_NAMES[1], "R11 with bytes");
    }

    #[test]
    fn the_heap_turns_addresses_both_ways() {
        let h = Heap { cpu: 0x1_0000_0000, size: 0x4_0000_0000, card: 0x5_0000_0000 };
        assert_eq!(h.to_card(0x1_0000_1000), 0x5_0000_1000);
        assert_eq!(h.to_cpu(0x5_0000_1000), 0x1_0000_1000);
        assert_eq!(h.to_card(0x9_0000_0000), 0x9_0000_0000, "outside: as it is");
        assert_eq!(h.to_card(0x5_0000_0000), 0x5_0000_0000, "the card's side already");
    }

    /// The life of a loaded chunk: addresses (not owned), done (owned, taken
    /// once, then held), given back (not answered), buried after the fence.
    #[test]
    fn a_chunk_is_owned_from_done_to_its_end() {
        let mut l = life();
        let (a, n) = (BASE + 0x10_0000, 0x3000);
        let epoch = l.fill(a, n, Kind::Chunk, 0);
        assert_eq!(l.answer(1, (0, u64::MAX), a, a + n), Own::No, "filling: the old way");
        assert_eq!(l.generation(a, a + n), None);
        assert_eq!(l.lies(a + 5), Lies::Filling);
        assert_eq!(l.finish(a, n, 3), n);
        assert_eq!(l.lies(a + 5), Lies::Done);
        assert_eq!(take_all(&l, 1, a + 0x100, a + 0x200), Some((a, a + n)), "taken whole, once");
        assert!(held(&l, 1, a + 0x100, a + 0x200));
        assert!(held(&l, 1, a, a + n));
        assert!(!held(&l, 2, a, a + n), "another copy takes it for itself");
        let g = l.generation(a, a + n).unwrap();
        // Given back: not answered, still there until the burial.
        assert_eq!(l.end(a), Some(epoch));
        assert_eq!(l.end(a), None, "ended once");
        assert_eq!(l.answer(1, (0, u64::MAX), a, a + n), Own::No);
        assert_eq!(l.lies(a), Lies::Locked);
        l.bury(a, epoch);
        assert!(l.units.is_empty());
        assert_eq!(l.counts[2], 1);
        assert!(g > 0);
    }

    /// The release comes before "done" (a load given up): never owned, and
    /// the burial removes it.
    #[test]
    fn a_release_before_done_is_never_owned() {
        let mut l = life();
        let a = BASE + 0x20_0000;
        let epoch = l.fill(a, 0x1000, Kind::Chunk, 0);
        assert_eq!(l.end(a), Some(epoch));
        assert_eq!(l.answer(1, (0, u64::MAX), a, a + 0x1000), Own::No);
        l.bury(a, epoch);
        assert!(l.units.is_empty());
    }

    /// The chunk is used again (a new resource over the same memory) before
    /// the old one's burial: the old burial leaves the new unit alone, and the
    /// new one is not owned before its own "done".
    #[test]
    fn a_chunk_used_again_before_the_burial_is_a_new_life() {
        let mut l = life();
        let a = BASE + 0x30_0000;
        let old = l.fill(a, 0x2000, Kind::Chunk, 0);
        l.finish(a, 0x2000, 1);
        take_all(&l, 7, a, a + 0x2000);
        assert!(held(&l, 7, a, a + 0x2000));
        assert_eq!(l.end(a), Some(old));
        let new = l.fill(a, 0x2000, Kind::Chunk, 0);
        assert_ne!(old, new);
        assert_eq!(l.counts[0], 1, "the ending one was replaced");
        l.bury(a, old);
        assert_eq!(l.units.len(), 1, "the new life stays");
        assert_eq!(l.counts[3], 1);
        assert_eq!(l.answer(7, (0, u64::MAX), a, a + 0x2000), Own::No, "the new one is filling");
        l.finish(a, 0x2000, 2);
        assert!(take_all(&l, 7, a, a + 0x2000).is_some(), "taken again: the old taking was of the old life");
        // A chunk of another size over part of it replaces it too.
        l.fill(a + 0x1000, 0x4000, Kind::Chunk, 0);
        assert_eq!(l.units.len(), 1);
        assert_eq!(l.answer(7, (0, u64::MAX), a, a + 0x1000), Own::No);
    }

    /// "Done" without the addresses seen (hooks in late, or a map the
    /// allocator did not give): owned all the same, counted.
    #[test]
    fn done_with_no_addresses_told_is_owned_and_counted() {
        let mut l = life();
        let a = BASE + 0x40_0000;
        assert_eq!(l.finish(a, 0x1000, 1), 0x1000);
        assert_eq!(l.counts[1], 1);
        assert!(take_all(&l, 1, a, a + 0x1000).is_some());
        assert!(held(&l, 1, a, a + 0x1000));
    }

    /// Two chunks one after the other answer a range across both; a gap
    /// between them, or a range past the last, does not.
    #[test]
    fn ranges_across_chunks() {
        let mut l = life();
        let a = BASE + 0x50_0000;
        l.fill(a, 0x1000, Kind::Chunk, 0);
        l.fill(a + 0x1000, 0x1000, Kind::Chunk, 0);
        l.fill(a + 0x3000, 0x1000, Kind::Chunk, 0);
        for s in [a, a + 0x1000, a + 0x3000] {
            l.finish(s, 0x1000, 1);
        }
        assert_eq!(take_all(&l, 1, a + 0x800, a + 0x1800), Some((a, a + 0x2000)));
        assert!(held(&l, 1, a, a + 0x2000));
        assert_eq!(l.answer(1, (0, u64::MAX), a, a + 0x3800), Own::No, "a gap");
        assert_eq!(l.answer(1, (0, u64::MAX), a + 0x3000, a + 0x4800), Own::No, "past the last");
        // A copy that holds only part of a chunk takes its part.
        let window = (a + 0x400, a + 0x1000);
        match l.answer(2, window, a + 0x400, a + 0x800) {
            Own::Take(t) => {
                assert_eq!((t.from as u64, t.to as u64), window);
                l.took(2, &t);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(l.answer(2, window, a + 0x400, a + 0x800), Own::Held);
    }

    /// Our write into a final chunk (DirectStorage after "done"): a new
    /// generation, counted; the copies take it again. A mapping anew: the
    /// same, not counted as a write.
    #[test]
    fn our_writes_and_mappings_after_done_make_it_new() {
        let mut l = life();
        let a = BASE + 0x60_0000;
        l.fill(a, 0x2000, Kind::Chunk, 0);
        assert_eq!(l.changed(a, a + 0x2000, false), 0, "while filling: expected");
        l.finish(a, 0x2000, 1);
        take_all(&l, 1, a, a + 0x2000);
        assert!(held(&l, 1, a, a + 0x2000));
        assert_eq!(l.changed(a + 0x1800, a + 0x2800, false), 0x800);
        assert!(!held(&l, 1, a, a + 0x2000));
        take_all(&l, 1, a, a + 0x2000);
        assert!(held(&l, 1, a, a + 0x2000));
        assert_eq!(l.changed(a, a + 1, true), 0);
        assert!(!held(&l, 1, a, a + 0x2000));
    }

    /// A taking whose generation moved before the copy's refresh ran does
    /// not count: the next answer takes again.
    #[test]
    fn a_taking_overtaken_by_a_change_does_not_count() {
        let mut l = life();
        let a = BASE + 0x70_0000;
        l.own(a, 0x1000, Kind::Buffer, 0xb0, 1);
        let Own::Take(t) = l.answer(1, (0, u64::MAX), a, a + 0x1000) else { panic!() };
        l.changed(a, a + 0x10, false);
        l.took(1, &t);
        assert!(!held(&l, 1, a, a + 0x1000));
    }

    /// Streamed pages: being written (not owned) then written (owned); a
    /// second batch over a page owned takes it back until it is written.
    /// Pages never written by a batch are not owned.
    #[test]
    fn streamed_pages_are_owned_when_their_batches_are_done() {
        let mut l = life();
        let (first, n) = (0x100u64, 3u64);
        let a = BASE + first * PAGE;
        assert_eq!(l.batch(first, n, true), 0);
        assert_eq!(l.answer(1, (0, u64::MAX), a, a + 0x100), Own::No);
        assert_eq!(l.lies(a), Lies::Streaming);
        // Two batches over the first page: final only after both.
        l.batch(first, 1, true);
        assert_eq!(l.batch(first, n, false), 2 * PAGE);
        assert_eq!(l.lies(a), Lies::Streaming);
        assert_eq!(l.lies(a + PAGE), Lies::PageWritten);
        assert_eq!(take_all(&l, 1, a + PAGE, a + 3 * PAGE), Some((a + PAGE, a + 3 * PAGE)));
        assert!(held(&l, 1, a + PAGE, a + 3 * PAGE));
        assert_eq!(l.batch(first, 1, false), PAGE);
        assert!(take_all(&l, 1, a, a + 3 * PAGE).is_some());
        assert!(held(&l, 1, a, a + 3 * PAGE));
        assert!(l.generation(a, a + 3 * PAGE).is_some());
        assert_eq!(l.answer(1, (0, u64::MAX), a, a + 4 * PAGE), Own::No, "a page never written");
        assert_eq!(l.lies(a + 5 * PAGE), Lies::Heap);
        assert_eq!(l.lies(0x9_0000_0000), Lies::Elsewhere);
        // Written again (a batch) and again final: a new generation.
        l.batch(first + 1, 1, true);
        assert!(!held(&l, 1, a, a + 3 * PAGE));
        l.batch(first + 1, 1, false);
        assert!(!held(&l, 1, a, a + 3 * PAGE));
        // Ids past the heap say nothing.
        assert_eq!(l.batch(0x10_0000, 4, false), 0);
    }

    /// A batch over a final chunk: not owned while it writes, a new
    /// generation after.
    #[test]
    fn a_batch_over_a_final_chunk() {
        let mut l = life();
        let a = BASE + 0x200 * PAGE;
        l.fill(a, PAGE, Kind::Chunk, 0);
        l.finish(a, PAGE, 1);
        take_all(&l, 1, a, a + PAGE);
        l.batch(0x200, 1, true);
        assert_eq!(l.answer(1, (0, u64::MAX), a, a + PAGE), Own::No);
        assert_eq!(l.lies(a), Lies::Streaming);
        l.batch(0x200, 1, false);
        assert!(!held(&l, 1, a, a + PAGE));
        assert!(take_all(&l, 1, a, a + PAGE).is_some());
    }

    /// Made with bytes, locked, unlocked, released: the lock takes it back,
    /// the unlock gives a new generation; the release ends it by its object.
    #[test]
    fn made_with_bytes_locked_and_released() {
        let mut l = life();
        let a = 0x9_1000_0000;
        let object = 0xdead_0000;
        l.own(a, 0x400, Kind::Texture, object, 1);
        take_all(&l, 3, a, a + 0x400);
        assert!(held(&l, 3, a, a + 0x400));
        let g = l.generation(a, a + 0x400).unwrap();
        assert!(l.lock(object));
        assert!(!l.lock(object), "locked once");
        assert_eq!(l.answer(3, (0, u64::MAX), a, a + 0x400), Own::No);
        assert_eq!(l.generation(a, a + 0x400), None);
        assert!(l.unlock(object, 2));
        assert!(l.unlock(object, 2), "still taken back: every unlock moves it");
        assert_eq!(l.generation(a, a + 0x400), None, "never answered again");
        assert!(!held(&l, 3, a, a + 0x400));
        let _ = g;
        assert!(!l.lock(0x1234), "not an owned object");
        let (start, len, epoch) = l.end_object(object).unwrap();
        assert_eq!((start, len), (a, 0x400));
        assert!(l.end_object(object).is_none());
        l.bury(start, epoch);
        assert!(l.objects.is_empty() && l.units.is_empty());
    }

    /// The copies' slots: four kept, a fifth takes a slot by turn.
    #[test]
    fn five_copies_of_one_unit() {
        let mut l = life();
        let a = BASE;
        l.own(a, 0x100, Kind::Buffer, 1, 1);
        for copy in 1..=4 {
            take_all(&l, copy, a, a + 0x100);
        }
        assert!((1..=4).all(|c| held(&l, c, a, a + 0x100)));
        take_all(&l, 5, a, a + 0x100);
        assert!(held(&l, 5, a, a + 0x100));
        assert_eq!((1..=4).filter(|&c| held(&l, c, a, a + 0x100)).count(), 3);
    }

    /// The order the hooks can come in for one map: addresses, the pages'
    /// batch, its completion, done, given back, buried; and the same with
    /// the batch's completion after done (pages counted after the place
    /// routine: not owned until both).
    #[test]
    fn hooks_in_every_order_for_one_map() {
        for order in 0..2 {
            let mut l = life();
            let a = BASE + 0x400 * PAGE;
            let epoch = l.fill(a, 2 * PAGE, Kind::Chunk, 0);
            l.batch(0x400, 2, true);
            if order == 0 {
                l.batch(0x400, 2, false);
                l.finish(a, 2 * PAGE, 1);
            } else {
                l.finish(a, 2 * PAGE, 1);
                assert_eq!(l.answer(1, (0, u64::MAX), a, a + PAGE), Own::No, "still being written");
                l.batch(0x400, 2, false);
            }
            assert!(take_all(&l, 1, a, a + PAGE).is_some(), "order {order}");
            assert!(held(&l, 1, a, a + 2 * PAGE));
            assert_eq!(l.end(a), Some(epoch));
            l.bury(a, epoch);
            assert!(l.units.is_empty());
            // The pages stay written: a copy may still be answered by them.
            assert!(l.cover_pages(a, a + PAGE).is_some());
        }
    }
}
