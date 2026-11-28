//! The title's 174 MB graphics buffer as a buffer of ours on the card
//! (`VICTORY_OWN_BUFFER=1`, off by default; nothing changes when it is off).
//! Design and the reading behind it: `re_notes/ownbuffer.md`,
//! `re_notes/writers-buffer.md`.
//!
//! The buffer is the frame allocator's pool, then the reservation's fourth
//! and fifth placeholders (the arenas of title+0x31e30, the slab tail,
//! ranges only shaders write). Its start and the parts' sizes are the
//! title's globals, read when it has set them ([`Extent`]).
//!
//! With the switch:
//!
//! - One buffer `B` of ours, in a heap of ours in the card's memory, the size
//!   of the title's buffer. A title address `a` in the buffer is `B`'s GPU
//!   address plus `a - start`: [`lookup`] answers every ask of the layer's
//!   (`crate::shadow::find`, `find_any`, `peek`) inside the buffer with one
//!   copy shaped like a copy in place, so nothing refreshes, asks the write
//!   watch, guards or lands anything for it, and what shaders write stays in
//!   `B` ([`crate::shadow::Shadow::refresh`] returns at once for it).
//! - The bytes the processor writes reach `B` only by what the title's code
//!   says is now the card's ([`tell`]): every block a list's give-back names
//!   (title+0x24749d0, title+0x1f75eb0: before the title's submission of
//!   that list reaches the layer), every range the title writes back with
//!   `clwb` (title+0x4e4b670: the arenas' top ends right after they are
//!   written, arenas 1-3's bottoms and the slab tail once a frame), and on
//!   our side the CPU's copies and bottom-of-pipe writes into it. A telling
//!   compares the range with what the processor's side last told (a mirror,
//!   by 64-byte line, as `clwb` writes back only the lines that are dirty)
//!   and copies the lines that differ into upload memory of ours, at once,
//!   on the telling thread.
//! - Every submission ([`take_batch`], on the thread that submits to the
//!   host) first sends one list of copies of everything told since the last,
//!   into `B`, in an `ExecuteCommandLists` of its own on the one host queue
//!   that runs every title queue's lists (`crate::host`), ahead of the
//!   submission's lists: the queue's order is the order. The copies of a
//!   batch never overlap: a range told twice before a submission goes up as
//!   the later telling has it ([`last_told`]).
//! - Arenas 4 and 5 (write-combined, never written back by the title) are
//!   compared at each submission over the ranges they have handed out
//!   (`VICTORY_OWN_BUFFER_AT_SUBMIT`, the arenas named, `4,5` unless set;
//!   `none` for none).
//! - The material heap (a range of the fourth placeholder behind arenas 4
//!   and 5, [title+0x77ae380]: a block for each constant buffer of each
//!   material and one of the descriptor slot numbers of its textures, which
//!   the title's processor stores into whenever a parameter or a texture is
//!   set, title+0x4f96890, +0x4f669b0, +0x249a790, +0x4f966a0) is
//!   write-combined too and written back by nobody: compared at each
//!   submission over the units its bitmap says are taken (`heap` in
//!   `VICTORY_OWN_BUFFER_AT_SUBMIT`; whole if the bitmap cannot be read).
//!   Without it every material made after `B` read zeros on the card: skin,
//!   walls and seats black (runs `ownbuf-check` to `ownbuf-7-copies`).
//!
//! The check (`VICTORY_OWN_BUFFER_CHECK=1`, diagnostics builds): the write
//! watch is asked about the buffer at each submission and at each present,
//! and every 64 KiB block it says was written since is compared with the
//! mirror: bytes that differ are bytes the title wrote that no telling has
//! brought up, counted by where they lie (a block a context holds: not
//! given back yet; a block given back: a late write; an arena not written
//! back yet; ...) and by the instruction that first wrote the block after it
//! was guarded ([`faulted`]).

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

use crate::shadow::Shadow;

/// The unit compared and sent: the processor's cache line, what `clwb`
/// writes back.
pub(crate) const LINE: usize = 64;
/// Upload memory is taken in pieces of this many bytes.
const CHUNK: usize = 4 << 20;
/// Pieces of upload memory kept for reuse when none is in the air.
const KEEP_CHUNKS: usize = 16;
/// What is compared at a time (read through the copy that survives a page
/// that is not there).
const STEP: usize = 64 << 10;

/// `VICTORY_OWN_BUFFER=1` (or the check).
pub fn wanted() -> bool {
    on()
}

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        // Read once, here: the switch of the owned buffer.
        let on = std::env::var("VICTORY_OWN_BUFFER").is_ok_and(|v| v.trim() == "1") || check();
        if on {
            tracing::warn!(
                "own buffer (VICTORY_OWN_BUFFER=1): the title's 174 MB graphics buffer is a buffer of ours on the card; what the processor writes goes up \
                 when the title gives a list's blocks back or writes a range back, ahead of the next submission; nothing of it is refreshed or watched"
            );
        }
        on
    })
}

/// `VICTORY_OWN_BUFFER_CHECK=1`: the switch, and the write watch left on the
/// buffer to count what it brings up that no telling did (diagnostics).
pub(crate) fn check() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        // Read once, here.
        let asked = std::env::var("VICTORY_OWN_BUFFER_CHECK").is_ok_and(|v| v.trim() == "1");
        if asked && !cfg!(feature = "diagnostics") {
            tracing::warn!("own buffer: VICTORY_OWN_BUFFER_CHECK needs a build with diagnostics; not checked");
        }
        asked && cfg!(feature = "diagnostics")
    })
}

/// What is compared at each submission (`VICTORY_OWN_BUFFER_AT_SUBMIT`: a
/// list of arenas, `tail` and `slabs`, such as `1,2,3,4,5,tail,slabs`, or
/// `none`; `1,2,3,4,5,slabs,heap` unless set: the tail, 12-17 MB, goes up
/// with the bulk write-back, and no submitted list read a byte of it untold
/// in run `ownbuf-check2`), a bit each (bit 6 the slab tail, bit 7 the slabs
/// outside it, bit 8 the material heap, `heap`).
///
/// Why arenas 1-3 and the tail too: the bulk write-back that names them
/// (title+0x2678250) is a job that nothing waits for (`writers-open.md` 5.2;
/// measured in run `ownbuf-check`: it came after 1.4-2.5 of a frame's 19
/// submissions); the submission is the moment the title's own contract gives
/// (the bytes a list reads are written before it is submitted).
fn at_submit() -> u16 {
    static ARENAS: OnceLock<u16> = OnceLock::new();
    *ARENAS.get_or_init(|| arenas_named(std::env::var("VICTORY_OWN_BUFFER_AT_SUBMIT").ok().as_deref()))
}

/// The arenas a setting names, a bit each (unset: 4 and 5).
fn arenas_named(setting: Option<&str>) -> u16 {
    match setting.map(str::trim) {
        None => 0b1_1011_1110,
        // (`0` alone is off, as for the other switches: arena 0 is the
        // processor's own.)
        Some("none" | "" | "0") => 0,
        Some(list) => list
            .split(',')
            .map(str::trim)
            .filter_map(|a| match a {
                "tail" => Some(6),
                "slabs" => Some(7),
                "heap" => Some(8),
                _ => a.parse::<u16>().ok().filter(|&a| a < 6),
            })
            .fold(0, |m, a| m | 1 << a),
    }
}

/// Runs of changed lines nearer than this many bytes go up as one copy
/// (`VICTORY_OWN_BUFFER_GAP`; 0 unless set: only lines that differ go up,
/// since a line that did not change may hold what a shader wrote in `B`).
fn gap() -> usize {
    static GAP: OnceLock<usize> = OnceLock::new();
    *GAP.get_or_init(|| std::env::var("VICTORY_OWN_BUFFER_GAP").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

/// Where the facts lie in the mapped image (addresses), told by the
/// launcher after it compared the instructions that name them
/// (`victory_loader::own_buffer`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Globals {
    pub pool_base: usize,
    pub pool_size: usize,
    pub p4_base: usize,
    pub p4_size: usize,
    pub p5_base: usize,
    pub p5_size: usize,
    pub slices: usize,
    pub slice_bytes: usize,
    pub slice_counts: usize,
    pub current: usize,
    pub packed: usize,
    pub tail: usize,
    pub tail_bytes: usize,
    pub slab_count: usize,
    pub slab_table: usize,
    pub slab_2: usize,
    pub heap_base: usize,
    pub heap_bytes: usize,
    pub heap_range: usize,
    pub heap_range_bytes: usize,
    pub heap_bitmap: usize,
}

static GLOBALS: OnceLock<Globals> = OnceLock::new();
/// Which hooks were placed: give-back, the other give-back, write-back.
static HOOKED: [AtomicBool; 3] = [const { AtomicBool::new(false) }; 3];

/// Told by the launcher: where the facts lie.
pub fn found(globals: Globals) {
    let _ = GLOBALS.set(globals);
}

/// Told by the launcher: which of the three hooks are in place.
pub fn hooked(give_back: bool, give_back_2: bool, write_back: bool) {
    for (cell, v) in HOOKED.iter().zip([give_back, give_back_2, write_back]) {
        cell.store(v, Relaxed);
    }
    tracing::info!(give_back, give_back_2, write_back, "own buffer: the title's give-backs and write-back tell the layer");
    if !(give_back && give_back_2) {
        tracing::warn!("own buffer: a give-back of the title's is not patched: blocks it gives back are not brought up, the buffer is not owned");
    }
}

/// Whether the buffer may be owned: the globals found and both give-backs
/// patched (without them the pool's bytes would never go up).
fn ready() -> bool {
    GLOBALS.get().is_some() && HOOKED[0].load(Relaxed) && HOOKED[1].load(Relaxed)
}

/// The hooks, for `victory_loader::own_buffer::apply`.
pub fn give_back_hook() -> usize {
    give_back as *const () as usize
}
pub fn give_back_2_hook() -> usize {
    give_back_2 as *const () as usize
}
pub fn write_back_hook() -> usize {
    write_back as *const () as usize
}

/// The title's buffer as its globals say: where it starts, where its parts
/// begin, where it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Extent {
    pub(crate) start: u64,
    pub(crate) p4: u64,
    pub(crate) p5: u64,
    pub(crate) end: u64,
}

impl Extent {
    pub(crate) fn len(&self) -> u64 {
        self.end - self.start
    }

    /// The offset in `B` of `[address, address + len)`, if all of it lies in
    /// the buffer (a `len` of 0 is one byte).
    pub(crate) fn offset(&self, address: u64, len: u64) -> Option<u64> {
        let end = address.checked_add(len.max(1))?;
        (address >= self.start && end <= self.end).then(|| address - self.start)
    }
}

/// What the globals say, if it is the buffer: the pool, then the fourth and
/// the fifth placeholder, each following the one before, on 64 KiB, under
/// 4 GiB (the title asks for 32-bit memory), at most 1 GiB in all.
pub(crate) fn plausible(pool: u64, pool_size: u64, p4: u64, p4_size: u64, p5: u64, p5_size: u64) -> Option<Extent> {
    const K64: u64 = 64 << 10;
    let parts = [pool, pool_size, p4, p4_size, p5, p5_size];
    let end = p5.checked_add(p5_size)?;
    let fits = parts.iter().all(|&v| v != 0 && v % K64 == 0)
        && pool.checked_add(pool_size) == Some(p4)
        && p4.checked_add(p4_size) == Some(p5)
        && end <= 1 << 32
        && end - pool <= 1 << 30;
    fits.then_some(Extent { start: pool, p4, p5, end })
}

/// The title's words at `at` (plain loads of its globals).
fn word(at: usize) -> u64 {
    // SAFETY: a global of the title's mapped image whose place the launcher
    // checked.
    unsafe { (at as *const u64).read_volatile() }
}

fn dword(at: usize) -> u32 {
    // SAFETY: as [`word`].
    unsafe { (at as *const u32).read_volatile() }
}

/// The buffer as the title's globals say now.
fn extent_now() -> Option<Extent> {
    let g = GLOBALS.get()?;
    plausible(word(g.pool_base), word(g.pool_size), word(g.p4_base), word(g.p4_size), word(g.p5_base), word(g.p5_size))
}

/// One arena's slices and what it has handed out of its current one, as the
/// title's globals say now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Arena {
    pub(crate) slices: [u64; 3],
    pub(crate) count: u32,
    pub(crate) bytes: u64,
    pub(crate) current: u64,
    pub(crate) bottom: u64,
    pub(crate) top: u64,
}

impl Arena {
    /// The ranges handed out of the current slice: `[0, bottom)` and `[top,
    /// bytes)`, as title addresses; nothing if the words are not plausible.
    pub(crate) fn handed_out(&self) -> [(u64, u64); 2] {
        if self.current == 0 || self.bytes == 0 || self.bytes > 1 << 30 || self.bottom > self.top || self.top > self.bytes {
            return [(0, 0); 2];
        }
        [(self.current, self.current + self.bottom), (self.current + self.top, self.current + self.bytes)]
    }

    /// Whether `at` lies in one of its slices.
    pub(crate) fn holds(&self, at: u64) -> bool {
        self.slices.iter().take(self.count.min(3) as usize).any(|&s| s != 0 && at >= s && at - s < self.bytes)
    }
}

fn arenas_now() -> Option<[Arena; 6]> {
    let g = GLOBALS.get()?;
    let mut out = [Arena::default(); 6];
    for (i, a) in out.iter_mut().enumerate() {
        a.slices = [0, 1, 2].map(|k| word(g.slices + i * 0x18 + k * 8));
        a.count = dword(g.slice_counts + i * 4);
        a.bytes = u64::from(dword(g.slice_bytes + i * 4));
        a.current = word(g.current + i * 8);
        let packed = word(g.packed + i * 8);
        (a.bottom, a.top) = (packed & 0xffff_ffff, packed >> 32);
    }
    Some(out)
}

/// The slabs' element ranges as the title's slab objects say now (read in
/// title+0xcc0f80: +0x10 the elements' base, +0x20 an element's bytes, +0x24
/// how many): the table's and the second one.
fn slabs_now() -> Vec<(u64, u64)> {
    let Some(g) = GLOBALS.get() else { return Vec::new() };
    let count = dword(g.slab_count).min(64) as usize;
    let objects = (0..count).map(|i| word(g.slab_table + i * 8)).chain([word(g.slab_2)]);
    let mut out = Vec::new();
    for object in objects.filter(|&o| o != 0) {
        let mut words = [0u8; 0x28];
        // SAFETY: the title's slab object into a buffer of ours; a page that
        // is not there fails the copy.
        if !(crate::safecopy::on() && unsafe { crate::safecopy::copy(words.as_mut_ptr(), object as *const u8, words.len()) }) {
            continue;
        }
        let base = u64::from_le_bytes(words[0x10..0x18].try_into().unwrap_or_default());
        let size = u64::from(u32::from_le_bytes(words[0x20..0x24].try_into().unwrap_or_default()));
        let n = u64::from(u32::from_le_bytes(words[0x24..0x28].try_into().unwrap_or_default()));
        if base != 0 && size != 0 && n != 0 && size * n <= 1 << 30 {
            out.push((base, base + size * n));
        }
    }
    out
}

/// The slab tail: where, how many bytes.
fn tail_now() -> Option<(u64, u64)> {
    let g = GLOBALS.get()?;
    Some((word(g.tail), word(g.tail_bytes)))
}

/// The material heap: where, how many bytes, if the title has set it up and
/// its two records of it agree (the heap's own, read in title+0x5acf100, and
/// the arenas' set-up's, title+0xcc884e).
fn heap_now() -> Option<(u64, u64)> {
    let g = GLOBALS.get()?;
    let (base, bytes) = (word(g.heap_base), word(g.heap_bytes));
    (base != 0 && bytes != 0 && bytes <= 1 << 30 && base == word(g.heap_range) && bytes == word(g.heap_range_bytes)).then_some((base, bytes))
}

/// The bytes of the heap one dword of its bitmap stands for (32 units of 16).
const HEAP_GROUP: u64 = 32 * 16;
/// Free groups between taken ones that are compared with them: fewer,
/// longer ranges (a free unit's bytes are nobody's; comparing them costs a
/// compare).
const HEAP_GAP: usize = 8;

/// The runs of the bitmap's dwords that have a taken unit (a clear bit; a set
/// bit is a free unit, title+0x4fb0330), as (first dword, dwords), runs no
/// more than `gap` all-free dwords apart joined. `units`: how many bits there
/// are; those past them in the last dword count as free.
pub(crate) fn taken_runs(words: &[u32], units: usize, gap: usize) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (i, &word) in words.iter().enumerate() {
        let bits = units.saturating_sub(i * 32).min(32);
        if bits == 0 {
            break;
        }
        let free = if bits == 32 { word } else { word | !((1u32 << bits) - 1) };
        if free == u32::MAX {
            continue;
        }
        match runs.last_mut() {
            Some(last) if last.0 + last.1 + gap >= i => last.1 = i + 1 - last.0,
            _ => runs.push((i, 1)),
        }
    }
    runs
}

/// The heap's ranges that hold taken units now, as title addresses, by its
/// bitmap (`heap`: its base and bytes); `None` if the bitmap is not as read
/// (the caller compares the whole heap).
fn heap_taken(heap: (u64, u64)) -> Option<Vec<(u64, u64)>> {
    let g = GLOBALS.get()?;
    let (at, count, units) = (word(g.heap_bitmap), dword(g.heap_bitmap + 8) as usize, dword(g.heap_bitmap + 0xc) as usize);
    if at == 0 || units as u64 * 16 != heap.1 || count != units.div_ceil(32) {
        return None;
    }
    static WORDS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    let mut words = WORDS.lock().unwrap_or_else(|e| e.into_inner());
    words.resize(count, 0);
    // SAFETY: the title's bitmap into a vector of ours that holds it; a page
    // that is not there fails the copy.
    if !(crate::safecopy::on() && unsafe { crate::safecopy::copy(words.as_mut_ptr().cast(), at as *const u8, count * 4) }) {
        return None;
    }
    Some(
        taken_runs(&words, units, HEAP_GAP)
            .into_iter()
            .map(|(first, n)| (heap.0 + first as u64 * HEAP_GROUP, (heap.0 + (first + n) as u64 * HEAP_GROUP).min(heap.0 + heap.1)))
            .collect(),
    )
}

/// `B`, once made.
struct Owned {
    extent: Extent,
    buffer: ID3D12Resource,
    shadow: Arc<Shadow>,
}

// SAFETY: D3D12 resources are free-threaded; the copy is shared already.
unsafe impl Send for Owned {}
// SAFETY: as above.
unsafe impl Sync for Owned {}

static OWNED: OnceLock<Owned> = OnceLock::new();
/// `B`'s span (both 0 until made), and its copy's number: the quick look of
/// [`lookup`] and [`is_owned`].
static SPAN: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Where the pool ends in it (the fourth placeholder's start).
static POOL_END: AtomicU64 = AtomicU64::new(0);
static OWNED_ID: AtomicU64 = AtomicU64::new(0);
/// Not to be tried again: the host refused.
static REFUSED: AtomicBool = AtomicBool::new(false);
/// When `B` was last tried for (`crate::host::coarse_ms`).
static TRIED: AtomicU64 = AtomicU64::new(0);
static MAKING: Mutex<()> = Mutex::new(());

/// `B`, made now if it can be: the switch on, the hooks in place, the title's
/// globals set, the host there.
fn owned() -> Option<&'static Owned> {
    if let Some(o) = OWNED.get() {
        return Some(o);
    }
    if !on() || REFUSED.load(Relaxed) || !ready() {
        return None;
    }
    // A try every 50 ms at most until the title has set its buffer up.
    let now = crate::host::coarse_ms();
    let tried = TRIED.load(Relaxed);
    if tried != 0 && now < tried + 50 {
        return None;
    }
    TRIED.store(now.max(1), Relaxed);
    let extent = extent_now()?;
    let pool = crate::port_alloc::pool()?;
    if pool.base as u64 != extent.start || (pool.bytes() as u64) != extent.p4 - extent.start {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(?extent, pool = format_args!("{:#x}+{:#x}", pool.base, pool.bytes()), "own buffer: the pool's globals and the buffer's disagree; not owned");
        });
        REFUSED.store(true, Relaxed);
        return None;
    }
    let host = crate::host::host()?;
    let _making = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(o) = OWNED.get() {
        return Some(o);
    }
    let made = make(&host.device, extent);
    let Some(owned) = made else {
        REFUSED.store(true, Relaxed);
        return None;
    };
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(State::new(extent.len() as usize));
    OWNED_ID.store(owned.shadow.id(), Relaxed);
    let _ = OWNED.set(owned);
    let o = OWNED.get()?;
    // The span first: a write-back of the title's that comes while the whole
    // buffer is compared just below is then taken as one of the buffer's and
    // told behind that compare (it waits for the lock). Set behind it, such a
    // write-back counted as one outside the buffer and was lost: the identity
    // matrices and the set-up's other ranges, 2.9 KB that never went up
    // (measured, run `ownbuf-8-heap`, the look).
    POOL_END.store(extent.p4, Relaxed);
    SPAN[0].store(extent.start, Relaxed);
    SPAN[1].store(extent.end, Relaxed);
    // Everything the title wrote so far goes up with the first submission:
    // `B` is made zero, the mirror too, so the lines that differ are the ones
    // not zero.
    let began = std::time::Instant::now();
    let (looked, sent) = tell(extent.start, extent.len(), Kind::Made);
    tracing::warn!(
        start = format_args!("{:#x}", extent.start),
        bytes = extent.len(),
        pool = extent.p4 - extent.start,
        p4 = extent.p5 - extent.p4,
        p5 = extent.end - extent.p5,
        looked,
        sent,
        ms = began.elapsed().as_millis() as u64,
        "own buffer: the title's graphics buffer is a buffer of ours on the card from now on (its first bytes go up with the next submission)"
    );
    Some(o)
}

/// A heap of ours in the card's memory and `B` placed at its start, its
/// bytes zero, and the copy that stands for it.
fn make(device: &ID3D12Device, extent: Extent) -> Option<Owned> {
    let bytes = extent.len().next_multiple_of(64 << 10);
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: bytes,
        Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    if let Err(e) = unsafe { device.CreateHeap(&desc, &mut heap) } {
        tracing::warn!(error = %e, bytes, "own buffer: no heap of ours for the title's buffer; not owned");
        return None;
    }
    let heap = heap?;
    let resource = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let mut buffer: Option<ID3D12Resource> = None;
    // SAFETY: plain creation in a live heap.
    if let Err(e) = unsafe { device.CreatePlacedResource(&heap, 0, &resource, D3D12_RESOURCE_STATE_COMMON, None, &mut buffer) } {
        tracing::warn!(error = %e, bytes, "own buffer: no buffer of ours for the title's buffer; not owned");
        return None;
    }
    let buffer = buffer?;
    crate::host::name(&buffer, || format!("the title's graphics buffer {:#x}+{:#x}, ours", extent.start, extent.len()));
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    let placed = crate::inplace::Placed { buffer: buffer.clone(), heap, gpu, bias: 0 };
    let shadow = Arc::new(Shadow::owned(placed, extent.start, extent.len()));
    Some(Owned { extent, buffer, shadow })
}

/// Lookups answered by `B`, in parts by thread (thousands a frame from the
/// list threads: no shared line).
static LOOKUPS: [crate::ownbuf::Padded; 16] = [const { Padded(AtomicU64::new(0)) }; 16];
#[repr(align(64))]
pub(crate) struct Padded(AtomicU64);

fn part() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    thread_local! {
        static PART: usize = NEXT.fetch_add(1, Relaxed) % 16;
    }
    PART.try_with(|p| *p).unwrap_or(0)
}

/// Since the last line: asks that crossed `B`'s end (answered as before),
/// asks before `B` was made that fell in the buffer, refresh asks of `B`
/// left out, the layer's exact copies of `B`'s ranges, CPU copies out of
/// `B`'s memory (they read the processor's bytes, not what shaders wrote).
static ASKS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// The copy for `[address, address + len)` if it lies in the title's buffer
/// and `B` stands for it; `None` leaves the caller to do what it did.
#[inline]
pub(crate) fn lookup(address: u64, len: u64) -> Option<Arc<Shadow>> {
    let end = SPAN[1].load(Relaxed);
    if end == 0 {
        return before_made(address, len);
    }
    let start = SPAN[0].load(Relaxed);
    let last = address.saturating_add(len.max(1));
    if address >= start && last <= end {
        LOOKUPS[part()].0.fetch_add(1, Relaxed);
        return OWNED.get().map(|o| o.shadow.clone());
    }
    if address < end && last > start {
        ASKS[0].fetch_add(1, Relaxed);
    }
    None
}

#[cold]
fn before_made(address: u64, len: u64) -> Option<Arc<Shadow>> {
    if !on() {
        return None;
    }
    let o = owned()?;
    match o.extent.offset(address, len) {
        Some(_) => Some(o.shadow.clone()),
        None => {
            if extent_now().is_some_and(|e| address < e.end && address.saturating_add(len.max(1)) > e.start) {
                ASKS[1].fetch_add(1, Relaxed);
            }
            None
        }
    }
}

/// `list` reads `[address, address + len)` of `B` (its refresh, left out):
/// with the check, noted to be compared at the list's submission.
#[inline]
pub(crate) fn read_by(list: &crate::host::HostList, address: u64, len: u64) {
    if !(reads_told() || check()) {
        return;
    }
    let len = if len > MOST_READ {
        READS_CUT.fetch_add(1, Relaxed);
        MOST_READ
    } else {
        len.max(1)
    };
    let mut reads = READS.lock().unwrap_or_else(|e| e.into_inner());
    let mine = reads.get_or_insert_with(std::collections::HashMap::new).entry(list.key()).or_default();
    if mine.len() < 1 << 16 {
        mine.push((address, len));
    }
}

/// The most bytes of one read told or compared (a root view's ask has no
/// length and runs to the buffer's end; a view of the whole buffer is one
/// read of 174 MB).
const MOST_READ: u64 = 64 << 10;

/// What each host list read of `B` since its last submission, by the list's
/// key; reads cut to [`MOST_READ`] since the last line.
static READS: Mutex<Option<std::collections::HashMap<usize, Vec<(u64, u64)>>>> = Mutex::new(None);
static READS_CUT: AtomicU64 = AtomicU64::new(0);

/// Whether the ranges of `B` a submitted list reads (as far as the layer
/// resolves them: every refresh it leaves out for `B`) are told at that
/// list's submission (`VICTORY_OWN_BUFFER_READS`, on; `0`: off): compared
/// with the mirror and sent up ahead of the list like every other telling.
///
/// Why: the title's contract is that the bytes a list reads are written
/// when it is submitted, but its own tellings do not all come by then. A
/// pool block goes up when the list of the context that holds it is given
/// back; another context's list that reads its bytes may be submitted
/// first (measured, the tripwire of runs `ownbuf-check3` to `ownbuf-9-check`:
/// 1.2-3.5 KB a frame read from blocks still held). Arenas 1-3 go up with a
/// write-back that is a job nothing waits for. On the console the card
/// reads the title's memory when it runs the list, so it sees them; here
/// it read `B` a frame behind for those bytes: a draw with last frame's
/// matrices or vertices.
fn reads_told() -> bool {
    crate::toggled!("VICTORY_OWN_BUFFER_READS")
}

/// Whether arenas 1-3 are compared over everything their current slice has
/// handed out at each submission, not only over what was handed out since
/// the submission before the last (`VICTORY_OWN_BUFFER_ARENAS_WHOLE=1`; off).
///
/// Off, as it gains nothing: in run `ownbuf-10-reads-ab` (the switch on and
/// off in turn) the lists read as many untold bytes of arena 3 with it as
/// without (1.2-1.6 against 1.0-1.4 KB a frame) and it cost 6 ms a frame
/// (72 MB looked at against 30). Derived: the bytes a list finds untold lie
/// in a slice that is no longer the current one when the list is submitted
/// (the title's processor is a frame ahead of its submissions), which this
/// does not look at; the reads' own telling ([`reads_told`]) brings them up.
fn arenas_whole() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_ARENAS_WHOLE")
}

/// The reads the lists of `runs` noted, taken; joined where they touch.
fn reads_of(runs: &[&crate::host::HostList], e: &Extent) -> Vec<(u64, u64)> {
    let taken: Vec<(u64, u64)> = {
        let mut reads = READS.lock().unwrap_or_else(|e| e.into_inner());
        let Some(reads) = reads.as_mut() else { return Vec::new() };
        runs.iter().filter_map(|l| reads.remove(&l.key())).flatten().collect()
    };
    let mut ranges: Vec<(u64, u64)> = taken.into_iter().map(|(a, n)| (a.max(e.start), a.saturating_add(n).min(e.end))).filter(|r| r.0 < r.1).collect();
    ranges.sort_unstable();
    let mut joined: Vec<(u64, u64)> = Vec::new();
    for r in ranges {
        match joined.last_mut() {
            Some(last) if r.0 <= last.1 => last.1 = last.1.max(r.1),
            _ => joined.push(r),
        }
    }
    joined
}

/// A copy other than `B` over memory of the buffer (an exact copy of a view's
/// bytes, `crate::shadow::exact`) is asked to be current for `list`: its
/// bytes are copied from `B` on the card at this place of the list (once a
/// list), what the title's memory does not have (shader writes) included.
/// False: not the buffer's memory, or `B` not made; the caller goes on.
pub(crate) fn from_owned(copy: &Arc<Shadow>, list: &crate::host::HostList, address: u64, len: u64) -> bool {
    if !inside(address, 1) {
        return false;
    }
    let (Some(o), Some(host)) = (OWNED.get(), crate::host::host()) else {
        return false;
    };
    let Some(at) = copy.offset_in(address) else {
        return false;
    };
    let n = len.max(1).min(copy.left(address)).min(o.extent.end - address);
    if !list.refresh_new(copy, address as usize, n as usize) {
        return true;
    }
    list.keep_copy(copy);
    let _ = at;
    // SAFETY: an open list; live buffers (the list keeps the copy, `B` stands
    // for good), both ranges inside them.
    unsafe {
        crate::host::place::wait_for_all(host, &list.list);
        list.list.CopyBufferRegion(&copy.buffer, copy.offset(address), &o.buffer, address - o.extent.start, n);
        crate::host::place::wait_for_all(host, &list.list);
    }
    ASKS[5].fetch_add(1, Relaxed);
    true
}

/// Since the last line: fills of ours out of the buffer past its pool done on
/// the card from `B`, their bytes; such fills left to the CPU (no destination
/// the card can write: they read the title's memory, which lacks what
/// shaders wrote); fills out of the pool (the CPU's, as before).
static FILLS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Whether a fill of `len` bytes at `src` with a destination the card can
/// write (`shared`) is to be done on the card ([`card_fill`]): it reads the
/// buffer past its pool, which shaders write and the title's memory does not
/// show.
pub(crate) fn card_fill_wanted(src: usize, len: usize, shared: bool) -> bool {
    shared && touches(src as u64, len as u64) && src as u64 >= POOL_END.load(Relaxed)
}

/// A fill of upload memory of ours from `[src, src + len)` at a submission
/// (root constants, a table's constant buffer): if it reads the buffer past
/// its pool (memory shaders write, which lives in `B` alone) and the
/// destination `to` (buffer, offset) is one the card can write, the bytes
/// are copied from `B` on the card in the batch ahead of the submission's
/// lists, after its uploads. True if so (the CPU's copy is left out).
pub(crate) fn card_fill(src: usize, len: usize, to: Option<(&ID3D12Resource, u64)>) -> bool {
    if !touches(src as u64, len as u64) {
        return false;
    }
    if (src as u64) < POOL_END.load(Relaxed) {
        FILLS[3].fetch_add(1, Relaxed);
        return false;
    }
    let (Some((buffer, at)), Some(o)) = (to, OWNED.get()) else {
        FILLS[2].fetch_add(1, Relaxed);
        return false;
    };
    let from = src as u64 - o.extent.start;
    let n = (len as u64).min(o.extent.end - src as u64);
    let mut guard = state();
    let Some(st) = guard.as_mut() else { return false };
    st.fills.push((Some(buffer.clone()), at, from, n));
    FILLS[0].fetch_add(1, Relaxed);
    FILLS[1].fetch_add(n, Relaxed);
    true
}

/// `B`'s span past its pool (the fourth and fifth placeholders), once made.
pub(crate) fn past_pool() -> Option<(usize, usize)> {
    let end = SPAN[1].load(Relaxed);
    (end != 0).then(|| (POOL_END.load(Relaxed) as usize, end as usize))
}

/// Since the last line: texture uploads of ours read out of the title's
/// memory of the buffer (it lacks what shaders wrote in `B`), in the pool and
/// past it, and their bytes; the first few named once.
static TEXTURES: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// A texture's host copy is brought up to date from `[at, at + n)` of the
/// title's memory.
pub(crate) fn texture_read(at: usize, n: usize) {
    if !touches(at as u64, n as u64) {
        return;
    }
    let past = at as u64 >= POOL_END.load(Relaxed);
    TEXTURES[usize::from(past)].fetch_add(1, Relaxed);
    TEXTURES[2 + usize::from(past)].fetch_add(n as u64, Relaxed);
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Relaxed) < 16 {
        tracing::warn!(
            at = format_args!("{at:#x}"),
            offset = format_args!("{:#x}", at as u64 - SPAN[0].load(Relaxed)),
            bytes = n,
            "own buffer: a texture of the title's in the owned buffer's memory is read from the title's memory (shader writes in B are not there)"
        );
    }
}

/// A copy of the title's from `src` to `dst` that the layer does at a
/// submission (`Step::Copy`): if both lie in the buffer, it is done on the
/// card from `B` to `B` (through a buffer of ours) in the batch ahead of the
/// submission's lists, in the order of the steps; the CPU's copy (title
/// memory to title memory, which lacks what shaders wrote) is left out. True
/// if so.
pub(crate) fn card_copy(dst: usize, src: usize, len: usize) -> bool {
    if len == 0 || !inside(src as u64, len as u64) || !inside(dst as u64, len as u64) {
        return false;
    }
    let Some(o) = OWNED.get() else { return false };
    let mut guard = state();
    let Some(st) = guard.as_mut() else { return false };
    st.fills.push((None, dst as u64 - o.extent.start, src as u64 - o.extent.start, len as u64));
    COPIES.fetch_add(1, Relaxed);
    true
}

/// Since the last line: copies from `B` to `B` done on the card.
static COPIES: AtomicU64 = AtomicU64::new(0);

/// Whether the copy numbered `id` is `B`'s: its refresh is left out.
#[inline]
pub(crate) fn is_owned(id: u64) -> bool {
    let owned = OWNED_ID.load(Relaxed);
    owned != 0 && owned == id && {
        ASKS[2].fetch_add(1, Relaxed);
        true
    }
}

/// The layer made an exact copy of a range (`crate::shadow::exact`): counted
/// when it lies in `B`, whose shader writes such a copy does not see.
pub(crate) fn exact_asked(address: u64, len: u64) {
    if inside(address, len) {
        ASKS[3].fetch_add(1, Relaxed);
    }
}

#[inline]
fn inside(address: u64, len: u64) -> bool {
    let end = SPAN[1].load(Relaxed);
    end != 0 && address >= SPAN[0].load(Relaxed) && address.saturating_add(len.max(1)) <= end
}

#[inline]
fn touches(address: u64, len: u64) -> bool {
    let end = SPAN[1].load(Relaxed);
    end != 0 && address < end && address.saturating_add(len.max(1)) > SPAN[0].load(Relaxed)
}

/// A CPU copy of ours from `src` to `dst` was done at submission (a title
/// copy the layer does on the CPU): into the buffer, it is told.
pub(crate) fn cpu_copied(dst: usize, src: usize, len: usize) {
    if touches(src as u64, len as u64) {
        ASKS[4].fetch_add(1, Relaxed);
    }
    if touches(dst as u64, len as u64) {
        tell(dst as u64, len as u64, Kind::Ours);
    }
}

/// We stored `len` bytes at `at` for the title (a bottom-of-pipe write when
/// its list had run): into the buffer, it is told.
pub(crate) fn cpu_wrote(at: usize, len: usize) {
    if touches(at as u64, len as u64) {
        tell(at as u64, len as u64, Kind::Ours);
    }
}

/// What else of ours reads or writes the title's memory of the buffer beside
/// `B` (counted and the first few named; nothing is changed by the counting).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Beside {
    /// A title copy at its place in a list whose source lies in the buffer:
    /// its bytes are taken from the title's memory at the submission
    /// (`crate::host::place`), which lacks what shaders wrote in `B`.
    PlacedOut = 0,
    /// A title copy whose destination lies in the buffer: done on the CPU at
    /// the submission and told.
    PlacedIn = 1,
    /// A title copy done on the CPU at the submission out of the buffer.
    CopyOut = 2,
    /// Shader writes declared on another copy than `B` over the buffer's
    /// memory (a view's own bytes): they land in the title's memory, not `B`.
    WritesBeside = 3,
    /// A landing of shader writes into the title's memory of the buffer.
    Landing = 4,
    /// `CopyMemoryToMemoryX` into the buffer done on the CPU at submission
    /// and not told.
    MemoryIn = 5,
}

const BESIDES: usize = 6;
const BESIDE_NAMES: [&str; BESIDES] = [
    "title copies at their place out of the buffer (source read from the title's memory)",
    "title copies into the buffer (done on the CPU, told)",
    "title copies out of the buffer done on the CPU",
    "shader writes declared on another copy over the buffer's memory",
    "landings of shader writes into the buffer's title memory",
    "CopyMemory into the buffer on the CPU (not told)",
];
/// Since the last line, by kind: how many, their bytes, how many past the
/// pool.
static BESIDE: [[AtomicU64; 3]; BESIDES] = [const { [const { AtomicU64::new(0) }; 3] }; BESIDES];
/// The first few of each kind since the start: where in the buffer, the
/// other side's address, bytes.
static BESIDE_FIRST: Mutex<Vec<(Beside, u64, u64, u64)>> = Mutex::new(Vec::new());
static BESIDE_NAMED: [AtomicU64; BESIDES] = [const { AtomicU64::new(0) }; BESIDES];

/// Counts one of [`Beside`] if `[at, at + len)` touches the buffer (`other`:
/// the other side's address, 0 if none).
pub(crate) fn beside(what: Beside, at: u64, other: u64, len: u64) {
    if !touches(at, len) {
        return;
    }
    let k = what as usize;
    BESIDE[k][0].fetch_add(1, Relaxed);
    BESIDE[k][1].fetch_add(len, Relaxed);
    BESIDE[k][2].fetch_add(u64::from(at >= POOL_END.load(Relaxed)), Relaxed);
    if BESIDE_NAMED[k].fetch_add(1, Relaxed) < 24 {
        BESIDE_FIRST.lock().unwrap_or_else(|e| e.into_inner()).push((what, at.wrapping_sub(SPAN[0].load(Relaxed)), other, len));
    }
}

/// The write watch was asked about `[start, end)` (by whoever): its bytes in
/// `B`'s span are counted (the check's own askings apart).
pub(crate) fn watch_asked(start: usize, end: usize) {
    let (lo, hi) = (SPAN[0].load(Relaxed) as usize, SPAN[1].load(Relaxed) as usize);
    if hi == 0 || end <= lo || start >= hi {
        return;
    }
    let bytes = (end.min(hi) - start.max(lo)) as u64;
    if CHECKING.with(std::cell::Cell::get) {
        WATCH[1].fetch_add(bytes, Relaxed);
    } else {
        WATCH[0].fetch_add(bytes, Relaxed);
    }
}

thread_local! {
    /// The check is asking the watch on this thread.
    static CHECKING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Since the last line: bytes of `B`'s span the watch was asked about by
/// others, and by the check.
static WATCH: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Who told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A give-back (title+0x24749d0 or +0x1f75eb0).
    GiveBack = 0,
    /// The bulk write-back of arenas 1-3 and the slab tail (title+0x2678250).
    Bulk = 1,
    /// Any other write-back (title+0x4e4b670 from elsewhere).
    WriteBack = 2,
    /// Arenas compared at a submission.
    AtSubmit = 3,
    /// Our CPU's copies and writes into the buffer.
    Ours = 4,
    /// The whole buffer when `B` was made.
    Made = 5,
    /// The material heap compared at a submission.
    Heap = 6,
    /// What the submitted lists read, at their submission.
    Read = 7,
}

const KINDS: usize = 8;
const KIND_NAMES: [&str; KINDS] = [
    "give-backs",
    "bulk write-back",
    "other write-backs",
    "arenas at submission",
    "our CPU's copies and writes",
    "B made",
    "the material heap at submission",
    "what the submitted lists read",
];

/// Since the last line, by kind: tellings, bytes looked at, bytes sent,
/// copies, nanoseconds.
static TOLD: [[AtomicU64; 5]; KINDS] = [const { [const { AtomicU64::new(0) }; 5] }; KINDS];
/// Tellings dropped: `B` not made yet.
static DROPPED: AtomicU64 = AtomicU64::new(0);

/// A piece of upload memory of ours, mapped.
struct Chunk {
    buffer: ID3D12Resource,
    data: *mut u8,
}

/// A copy of a batch: bytes `[at, at + len)` of its chunk `chunk` into `B`
/// at `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Piece {
    pub(crate) chunk: usize,
    pub(crate) at: usize,
    pub(crate) to: u64,
    pub(crate) len: usize,
}

/// What was told since the last submission.
#[derive(Default)]
struct Pending {
    chunks: Vec<Chunk>,
    /// Bytes used of the last chunk.
    used: usize,
    pieces: Vec<Piece>,
    bytes: u64,
}

/// A batch sent, until the card has passed its fence.
struct Flying {
    fence: u64,
    chunks: Vec<Chunk>,
    list: (ID3D12CommandAllocator, ID3D12GraphicsCommandList),
    #[allow(dead_code)]
    kept: Vec<ID3D12Resource>,
}

struct State {
    /// The processor's side as last told, a byte for each of the buffer's.
    mirror: Vec<u8>,
    pending: Pending,
    free: Vec<Chunk>,
    flying: VecDeque<Flying>,
    lists: Vec<(ID3D12CommandAllocator, ID3D12GraphicsCommandList)>,
    /// Title bytes read for a compare.
    scratch: Vec<u8>,
    /// Chunks made since the start.
    made: u64,
    /// Fills and copies to do on the card from `B` ahead of the next
    /// submission's lists, in the order the submission's steps name them:
    /// the destination buffer (`None`: `B` itself), the offset in it, the
    /// offset in `B`, bytes.
    fills: Vec<(Option<ID3D12Resource>, u64, u64, u64)>,
    /// A buffer of ours in the card's memory for copies from `B` to `B`, and
    /// its bytes.
    between: Option<(ID3D12Resource, u64)>,
}

// SAFETY: D3D12 objects are free-threaded; the chunks' memory is ours and
// only touched under the state's lock.
unsafe impl Send for State {}

impl State {
    fn new(bytes: usize) -> State {
        State {
            mirror: vec![0; bytes],
            pending: Pending::default(),
            free: Vec::new(),
            flying: VecDeque::new(),
            lists: Vec::new(),
            scratch: vec![0; STEP],
            made: 0,
            fills: Vec::new(),
            between: None,
        }
    }

    /// Copies `mirror[off..off + len)` into upload memory and notes the copy
    /// into `B` at `off`. False if no upload memory could be had.
    fn put(&mut self, off: usize, len: usize) -> bool {
        let mut done = 0;
        while done < len {
            if self.pending.chunks.is_empty() || self.pending.used == CHUNK {
                let Some(chunk) = self.free.pop().or_else(|| {
                    let (buffer, data) = crate::host::host()?.upload_buffer(CHUNK as u64)?;
                    crate::host::name(&buffer, || "upload memory of the owned buffer".to_owned());
                    self.made += 1;
                    Some(Chunk { buffer, data })
                }) else {
                    return false;
                };
                self.pending.chunks.push(chunk);
                self.pending.used = 0;
            }
            let n = (len - done).min(CHUNK - self.pending.used);
            let chunk = self.pending.chunks.len() - 1;
            // SAFETY: the chunk's mapped memory holds CHUNK bytes, `used + n`
            // of them at most; the mirror holds the range.
            unsafe {
                std::ptr::copy_nonoverlapping(self.mirror.as_ptr().add(off + done), self.pending.chunks[chunk].data.add(self.pending.used), n);
            }
            self.pending.pieces.push(Piece { chunk, at: self.pending.used, to: (off + done) as u64, len: n });
            self.pending.used += n;
            done += n;
        }
        self.pending.bytes += len as u64;
        true
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The runs of lines of `now` that differ from `mirror` (the same length,
/// whole lines but perhaps the last), as `(offset from base, bytes)`, runs
/// nearer than `gap` bytes joined; the mirror takes the lines that differ.
pub(crate) fn changed_runs(now: &[u8], mirror: &mut [u8], base: usize, unit: usize, gap: usize, out: &mut Vec<(usize, usize)>) {
    debug_assert_eq!(now.len(), mirror.len());
    let unit = unit.clamp(1, LINE);
    let mut at = 0;
    while at < now.len() {
        let n = LINE.min(now.len() - at);
        if now[at..at + n] != mirror[at..at + n] {
            // The units of the line that differ.
            let mut k = 0;
            while k < n {
                let m = unit.min(n - k);
                let (a, b) = (at + k, at + k + m);
                if now[a..b] != mirror[a..b] {
                    mirror[a..b].copy_from_slice(&now[a..b]);
                    match out.last_mut() {
                        Some(last) if last.0 + last.1 + gap >= base + a => last.1 = base + b - last.0,
                        _ => out.push((base + a, m)),
                    }
                }
                k += m;
            }
        }
        at += n;
    }
}

/// The unit a telling sends at `off` of the buffer: in its write-combined
/// parts (the pool and the fourth placeholder: protection 0x8404 and 0x2404,
/// read in title+0x1e86440) the processor's stores reach memory as they are,
/// so only the dwords that differ go up, and a shader's bytes beside them in
/// the same line stay; in the fifth (cached, written back by `clwb` a whole
/// line at a time) the line.
fn unit_at(off: u64, e: &Extent) -> usize {
    if off < e.p5 - e.start { 4 } else { LINE }
}

/// The title's bytes `[at, at + len)` are the card's now: what of them
/// differs from what was last told goes up ahead of the next submission.
/// The bytes looked at, the bytes sent.
pub(crate) fn tell(at: u64, len: u64, kind: Kind) -> (u64, u64) {
    tell_all(&[(at, at.saturating_add(len))], kind)
}

/// [`tell`] of several ranges (from, to) as one telling: one taking of the
/// lock for all of them.
pub(crate) fn tell_all(ranges: &[(u64, u64)], kind: Kind) -> (u64, u64) {
    let Some(o) = OWNED.get() else {
        if on() {
            DROPPED.fetch_add(1, Relaxed);
        }
        return (0, 0);
    };
    let e = o.extent;
    if !ranges.iter().any(|&(at, end)| at.max(e.start) < end.min(e.end)) {
        return (0, 0);
    }
    let began = std::time::Instant::now();
    let mut guard = state();
    let Some(st) = guard.as_mut() else {
        return (0, 0);
    };
    let mut runs = Vec::new();
    let mut looked = 0;
    for &(at, end) in ranges {
        let (from, to) = (at.max(e.start), end.min(e.end));
        if from >= to {
            continue;
        }
        // From the line the range begins in to the line it ends in.
        let (first, last) = (((from - e.start) as usize) & !(LINE - 1), ((to - e.start) as usize).next_multiple_of(LINE).min(e.len() as usize));
        looked += last - first;
        let mut off = first;
        while off < last {
            let n = (STEP - off % STEP).min(last - off);
            let State { mirror, scratch, .. } = &mut *st;
            // SAFETY: title memory of the buffer into a scratch vector of ours
            // that holds `n`; a page that is not there fails the copy.
            let read = crate::safecopy::on() && unsafe { crate::safecopy::copy(scratch.as_mut_ptr(), (e.start as usize + off) as *const u8, n) };
            if read {
                changed_runs(&scratch[..n], &mut mirror[off..off + n], off, unit_at(off as u64, &e), gap(), &mut runs);
            } else {
                UNREAD.fetch_add(n as u64, Relaxed);
            }
            off += n;
        }
    }
    let mut sent = 0;
    let mut copies = 0;
    for &(off, n) in &runs {
        if !st.put(off, n) {
            NO_MEMORY.fetch_add(n as u64, Relaxed);
            continue;
        }
        sent += n as u64;
        copies += 1;
    }
    drop(guard);
    let t = &TOLD[kind as usize];
    t[0].fetch_add(1, Relaxed);
    t[1].fetch_add(looked as u64, Relaxed);
    t[2].fetch_add(sent, Relaxed);
    t[3].fetch_add(copies, Relaxed);
    t[4].fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
    (looked as u64, sent)
}

/// Bytes that could not be read for a compare, or not put in upload memory.
static UNREAD: AtomicU64 = AtomicU64::new(0);
static NO_MEMORY: AtomicU64 = AtomicU64::new(0);

/// The copies of `pieces` (in the order they were told) that a list must
/// make so that each byte of `B` gets what its last telling put up: later
/// ones win, none of those left overlaps another (copies in one list are not
/// ordered), sorted by where they go.
pub(crate) fn last_told(pieces: &[Piece]) -> Vec<Piece> {
    // By where it starts in `B`: (end, source chunk, source offset).
    let mut map: BTreeMap<u64, (u64, usize, usize)> = BTreeMap::new();
    for p in pieces {
        let (from, to) = (p.to, p.to + p.len as u64);
        // What lies under the new piece is cut away.
        let under: Vec<(u64, (u64, usize, usize))> = map.range(..to).rev().take_while(|(_, v)| v.0 > from).map(|(k, v)| (*k, *v)).collect();
        for (start, (end, chunk, at)) in under {
            map.remove(&start);
            if start < from {
                map.insert(start, (from, chunk, at));
            }
            if end > to {
                map.insert(to, (end, chunk, at + (to - start) as usize));
            }
        }
        map.insert(from, (to, p.chunk, p.at));
    }
    map.into_iter().map(|(to, (end, chunk, at))| Piece { chunk, at, to, len: (end - to) as usize }).collect()
}

/// What each arena had handed out at the last two submissions: its slice's
/// base, then (bottom, top) at the one before last and at the last.
static HANDED: Mutex<[(u64, [(u64, u64); 2]); 6]> = Mutex::new([(0, [(0, 0); 2]); 6]);

/// The ranges of an arena to compare at a submission: what it handed out
/// since the submission before the last one (a range handed out just before
/// the last submission may be written only after it), the whole of what it
/// handed out when its slice changed; and what to keep.
pub(crate) fn since(a: &Arena, kept: (u64, [(u64, u64); 2])) -> ([(u64, u64); 2], (u64, [(u64, u64); 2])) {
    let [(from, to), (top, end)] = a.handed_out();
    if from == 0 && to == 0 && top == 0 && end == 0 {
        return ([(0, 0); 2], kept);
    }
    let (bottom, top_now) = (a.bottom, a.top);
    let (base, [older, last]) = kept;
    let (was_bottom, was_top) = if base == a.current && older.0 <= bottom && older.1 >= top_now { older } else { (0, a.bytes) };
    let ranges = [(a.current + was_bottom, a.current + bottom), (a.current + top_now, a.current + was_top)];
    let last = if base == a.current { last } else { (0, a.bytes) };
    (ranges, (a.current, [last, (bottom, top_now)]))
}

/// The arenas and the slab tail compared at a submission ([`at_submit`]).
fn at_submission() {
    let which = at_submit();
    if which == 0 {
        return;
    }
    if which & 0x3f != 0
        && let Some(all) = arenas_now()
    {
        let mut handed = HANDED.lock().unwrap_or_else(|e| e.into_inner());
        for (i, a) in all.iter().enumerate() {
            if which >> i & 1 == 0 {
                continue;
            }
            let (ranges, keep) = since(a, handed[i]);
            handed[i] = keep;
            // Arenas 1-3: all of what the slice has handed out (see
            // [`arenas_whole`]).
            let ranges = if (1..=3).contains(&i) && arenas_whole() { a.handed_out() } else { ranges };
            for (from, to) in ranges {
                if from < to {
                    tell(from, to - from, Kind::AtSubmit);
                }
            }
        }
    }
    if which & 1 << 6 != 0
        && let Some((tail, bytes)) = tail_now()
        && tail != 0
        && bytes <= 1 << 30
    {
        tell(tail, bytes, Kind::AtSubmit);
    }
    // Slabs outside the tail (the second one lies in the fourth
    // placeholder: read by the card, written back by nobody).
    if which & 1 << 7 != 0 {
        // (Slabs in the tail go up with its write-backs, or with it here.)
        let tail = tail_now().unwrap_or((0, 0));
        for (from, to) in slabs_now() {
            if tail.0 != 0 && from >= tail.0 && to <= tail.0 + tail.1 {
                continue;
            }
            tell(from, to - from, Kind::AtSubmit);
        }
    }
    // The material heap: the processor stores into its blocks at any time and
    // nothing of the title's says so (write-combined memory).
    if which & 1 << 8 != 0 {
        match heap_now() {
            Some((base, bytes)) => {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| {
                    let start = SPAN[0].load(Relaxed);
                    tracing::warn!(
                        base = format_args!("{base:#x}"),
                        bytes,
                        offset = format_args!("{:#x}", base.wrapping_sub(start)),
                        "own buffer: the material heap (constant blocks and texture slot numbers of materials, written by the processor, written back by nobody) is compared at each submission"
                    );
                });
                // Over the units its bitmap says are taken; whole, if the
                // bitmap is not as read.
                match heap_taken((base, bytes)) {
                    Some(taken) => {
                        tell_all(&taken, Kind::Heap);
                    }
                    None => {
                        NO_HEAP.fetch_add(1 << 32, Relaxed);
                        tell(base, bytes, Kind::Heap);
                    }
                }
            }
            None => {
                NO_HEAP.fetch_add(1, Relaxed);
            }
        }
    }
}

/// Submissions at which the material heap's globals were not set or did not
/// agree (it was not compared), since the last line; in the high dword those
/// at which its bitmap was not as read (it was compared whole).
static NO_HEAP: AtomicU64 = AtomicU64::new(0);

/// A batch of copies into `B` for one submission.
pub(crate) struct Batch {
    pub(crate) list: ID3D12GraphicsCommandList,
    allocator: ID3D12CommandAllocator,
    chunks: Vec<Chunk>,
    /// The fills' destinations, alive until the card has run the batch.
    kept: Vec<ID3D12Resource>,
}

// SAFETY: D3D12 objects are free-threaded; the chunks are ours.
unsafe impl Send for Batch {}

/// Since the last line: batches, copies in them, bytes, bytes told twice
/// before a submission (left out: a later telling put them up), nanoseconds
/// of the submitting thread; submissions.
static BATCHES: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// For a submission about to go to the host queue (`completed`: the host
/// fence's value the card has passed): the arenas compared at submission,
/// the check, then one closed list of every copy told since the last, if
/// any. The caller executes it ahead of the submission's lists and says
/// with [`sent`] which fence value follows it.
pub(crate) fn take_batch(device: &ID3D12Device, completed: u64, runs: &[&crate::host::HostList]) -> Option<Batch> {
    if !on() {
        return None;
    }
    BATCHES[5].fetch_add(1, Relaxed);
    SUBMISSIONS_IN_FRAME.fetch_add(1, Relaxed);
    let o = owned()?;
    let began = std::time::Instant::now();
    at_submission();
    // What the submitted lists read of `B`: with the check counted first
    // (what every telling so far had missed), then told.
    let read = reads_of(runs, &o.extent);
    #[cfg(feature = "diagnostics")]
    if check() {
        checking::compare(o, read.iter().map(|&(from, to)| (from, to - from)).collect(), false);
        // The fills and copies done on the card from `B` just below read it
        // too, without a refresh the lists could note: their sources. (Run
        // `ownbuf-check4-fills` had 2,500 such fills a frame out of the
        // material heap, which nothing told of then, and a silent tripwire.)
        let fills: Vec<(u64, u64)> =
            state().as_ref().map(|st| st.fills.iter().map(|f| (o.extent.start + f.2, f.3)).collect()).unwrap_or_default();
        checking::compare(o, fills, true);
        checking::now(o, false);
    }
    if reads_told() && !read.is_empty() {
        tell_all(&read, Kind::Read);
    }
    let mut guard = state();
    let st = guard.as_mut()?;
    while st.flying.front().is_some_and(|f| f.fence <= completed) {
        let Some(f) = st.flying.pop_front() else { break };
        st.lists.push(f.list);
        for chunk in f.chunks {
            if st.free.len() < KEEP_CHUNKS {
                st.free.push(chunk);
            }
        }
    }
    if st.pending.pieces.is_empty() && st.fills.is_empty() {
        return None;
    }
    let pending = std::mem::take(&mut st.pending);
    let fills = std::mem::take(&mut st.fills);
    // Room for the largest copy from `B` to `B`.
    let most = fills.iter().filter(|f| f.0.is_none()).map(|f| f.3).max().unwrap_or(0);
    if most > st.between.as_ref().map_or(0, |b| b.1) {
        let bytes = most.next_multiple_of(1 << 20);
        st.between = crate::host::host().and_then(|h| h.uav_buffer(bytes)).map(|b| (b, bytes));
        if let Some((b, _)) = &st.between {
            crate::host::name(b, || "copies within the owned buffer".to_owned());
        }
    }
    let between = st.between.clone();
    let pieces = last_told(&pending.pieces);
    let (allocator, list) = match st.lists.pop() {
        Some(l) => l,
        None => {
            // SAFETY: plain object creation.
            let made = unsafe {
                (|| -> windows::core::Result<(ID3D12CommandAllocator, ID3D12GraphicsCommandList)> {
                    let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                    let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                    list.Close()?;
                    Ok((allocator, list))
                })()
            };
            match made {
                Ok(l) => l,
                Err(e) => {
                    crate::host::fail(format_args!("own buffer: no list for the copies into the title's buffer ({e})"));
                }
            }
        }
    };
    // SAFETY: a list and allocator of ours whose last batch the card has
    // passed (or new); live buffers; every copy inside both.
    let recorded = unsafe {
        (|| -> windows::core::Result<()> {
            allocator.Reset()?;
            list.Reset(&allocator, None)?;
            for p in &pieces {
                list.CopyBufferRegion(&o.buffer, p.to, &pending.chunks[p.chunk].buffer, p.at as u64, p.len as u64);
            }
            // `B`'s state in the list (`None`: common, promoted by its first
            // use), and the between buffer's.
            let mut b = (!pieces.is_empty()).then_some(D3D12_RESOURCE_STATE_COPY_DEST);
            let mut w: Option<D3D12_RESOURCE_STATES> = None;
            let to = |list: &ID3D12GraphicsCommandList, r: &ID3D12Resource, now: &mut Option<D3D12_RESOURCE_STATES>, want: D3D12_RESOURCE_STATES| {
                match *now {
                    Some(s) if s != want => list.ResourceBarrier(&[crate::host::transition(r, s, want)]),
                    _ => {}
                }
                *now = Some(want);
            };
            for (dest, at, from, n) in &fills {
                to(&list, &o.buffer, &mut b, D3D12_RESOURCE_STATE_COPY_SOURCE);
                match dest {
                    Some(buffer) => list.CopyBufferRegion(buffer, *at, &o.buffer, *from, *n),
                    None => {
                        let Some((between, _)) = &between else { continue };
                        to(&list, between, &mut w, D3D12_RESOURCE_STATE_COPY_DEST);
                        list.CopyBufferRegion(between, 0, &o.buffer, *from, *n);
                        to(&list, between, &mut w, D3D12_RESOURCE_STATE_COPY_SOURCE);
                        to(&list, &o.buffer, &mut b, D3D12_RESOURCE_STATE_COPY_DEST);
                        list.CopyBufferRegion(&o.buffer, *at, between, 0, *n);
                    }
                }
            }
            list.Close()
        })()
    };
    if let Err(e) = recorded {
        crate::host::fail(format_args!("own buffer: the copies into the title's buffer could not be recorded ({e})"));
    }
    BATCHES[0].fetch_add(1, Relaxed);
    BATCHES[1].fetch_add(pieces.len() as u64, Relaxed);
    BATCHES[2].fetch_add(pieces.iter().map(|p| p.len as u64).sum(), Relaxed);
    BATCHES[3].fetch_add(pending.bytes.saturating_sub(pieces.iter().map(|p| p.len as u64).sum()), Relaxed);
    BATCHES[4].fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
    Some(Batch { list, allocator, chunks: pending.chunks, kept: fills.into_iter().filter_map(|f| f.0).chain(between.map(|b| b.0)).collect() })
}

/// The batch went to the host queue; the card has run it when the host
/// fence has passed `fence`.
pub(crate) fn sent(batch: Batch, fence: u64) {
    let mut guard = state();
    if let Some(st) = guard.as_mut() {
        st.flying.push_back(Flying { fence, chunks: batch.chunks, list: (batch.allocator, batch.list), kept: batch.kept });
    }
}

/// Reads the title's record of a block at `at`, if it is one of the pool's
/// records: its index and the record.
fn record_at(pool: &crate::port_alloc::Pool, at: usize) -> Option<(usize, crate::port_alloc::Record)> {
    const SIZE: usize = size_of::<crate::port_alloc::Record>();
    let off = at.checked_sub(pool.records)?;
    if off % SIZE != 0 || off / SIZE >= pool.blocks {
        return None;
    }
    let mut record = crate::port_alloc::Record::default();
    // SAFETY: a record of the title's array into one of ours.
    let read = crate::safecopy::on() && unsafe { crate::safecopy::copy((&raw mut record).cast(), at as *const u8, SIZE) };
    (read && record.memory == pool.base + off / SIZE * pool.block_bytes).then_some((off / SIZE, record))
}

/// Since the last line: give-backs, of them the other one; blocks held,
/// retired; retired blocks the other give-back freed at once; records that
/// were not the pool's.
static GIVEN: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

extern "system" fn give_back(kept: *const [usize; 15], _stack: usize) {
    given_back(kept, false);
}

extern "system" fn give_back_2(kept: *const [usize; 15], _stack: usize) {
    given_back(kept, true);
}

/// A list's blocks are given back (rdx: those still held, linked by +0x30;
/// r8: those retired, by +0x38): each block goes up as it stands.
fn given_back(kept: *const [usize; 15], other: bool) {
    if !on() {
        return;
    }
    // SAFETY: the stub's kept registers.
    let kept = unsafe { *kept };
    let (held, retired) = (kept[12], kept[11]);
    GIVEN[0].fetch_add(1, Relaxed);
    GIVEN[1].fetch_add(u64::from(other), Relaxed);
    if OWNED.get().is_none() {
        DROPPED.fetch_add(1, Relaxed);
        return;
    }
    let Some(pool) = crate::port_alloc::pool() else {
        GIVEN[5].fetch_add(1, Relaxed);
        return;
    };
    for (first, next, is_retired) in [(held, 0, false), (retired, 1, true)] {
        let mut at = first;
        let mut n = 0;
        while at != 0 && n <= pool.blocks {
            let Some((_, record)) = record_at(&pool, at) else {
                GIVEN[5].fetch_add(1, Relaxed);
                break;
            };
            GIVEN[if is_retired { 3 } else { 2 }].fetch_add(1, Relaxed);
            if other && is_retired && record.flags & 1 == 0 {
                GIVEN[4].fetch_add(1, Relaxed);
            }
            tell(record.memory as u64, pool.block_bytes as u64, Kind::GiveBack);
            at = record.next[next];
            n += 1;
        }
    }
}

/// Since the last line: write-backs outside the buffer and their bytes.
static OUTSIDE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Of those, by the place they were called from (image offset): calls,
/// bytes (the first 64 places).
static OUTSIDE_BY: Mutex<Vec<(usize, u64, u64)>> = Mutex::new(Vec::new());

/// The image offsets of the bulk write-back routine
/// (`victory_loader::own_buffer::BULK`).
const BULK: std::ops::Range<usize> = 0x2678250..0x26782a9;

extern "system" fn write_back(kept: *const [usize; 15], stack: usize) {
    if !on() {
        return;
    }
    // SAFETY: the stub's kept registers, and the stack at the routine's
    // first instruction (its first word the return address).
    let (kept, back) = unsafe { (*kept, *(stack as *const usize)) };
    let (at, len) = (kept[13] as u64, kept[12] as u64);
    let from = crate::callers::in_title(back);
    let bulk = from.is_some_and(|f| BULK.contains(&f));
    let span = SPAN[1].load(Relaxed);
    let inside = span != 0 && at < span && at.saturating_add(len) > SPAN[0].load(Relaxed);
    if inside {
        if bulk {
            bulk_now();
        }
        tell(at, len, if bulk { Kind::Bulk } else { Kind::WriteBack });
        return;
    }
    if span == 0 && OWNED.get().is_none() {
        DROPPED.fetch_add(1, Relaxed);
        return;
    }
    OUTSIDE[0].fetch_add(1, Relaxed);
    OUTSIDE[1].fetch_add(len, Relaxed);
    let place = from.unwrap_or(back);
    let mut by = OUTSIDE_BY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(e) = by.iter_mut().find(|e| e.0 == place) {
        e.1 += 1;
        e.2 += len;
    } else if by.len() < 64 {
        by.push((place, 1, len));
    }
}

/// Submissions since the last present; the first bulk write-back's place
/// among them this frame (0: none yet, else 1 + submissions before it).
static SUBMISSIONS_IN_FRAME: AtomicU64 = AtomicU64::new(0);
static BULK_AT: AtomicU64 = AtomicU64::new(0);
/// Since the last line: frames, frames with a bulk write-back, of them with
/// it before any submission, the submissions before it, the submissions in
/// those frames.
static ORDER: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

fn bulk_now() {
    let _ = BULK_AT.compare_exchange(0, SUBMISSIONS_IN_FRAME.load(Relaxed) + 1, Relaxed, Relaxed);
}

/// A present ended (diagnostics builds: `crate::queue`): the order of the
/// frame's bulk write-back against its submissions; with the check, the
/// buffer compared once more.
pub(crate) fn frame() {
    if !on() {
        return;
    }
    let submissions = SUBMISSIONS_IN_FRAME.swap(0, Relaxed);
    let bulk = BULK_AT.swap(0, Relaxed);
    ORDER[0].fetch_add(1, Relaxed);
    if bulk != 0 {
        ORDER[1].fetch_add(1, Relaxed);
        ORDER[2].fetch_add(u64::from(bulk == 1), Relaxed);
        ORDER[3].fetch_add(bulk - 1, Relaxed);
        ORDER[4].fetch_add(submissions, Relaxed);
    }
    #[cfg(feature = "diagnostics")]
    if check()
        && let Some(o) = OWNED.get()
    {
        checking::now(o, true);
    }
    look();
}

/// `VICTORY_OWN_BUFFER_LOOK=<seconds>` (0 or unset: off): every so many
/// seconds, at a present, the title's memory of the whole buffer is compared
/// with what was told (the mirror; nothing is sent or taken), and the bytes
/// that differ are logged by the MiB of the buffer they lie in. Bytes of a
/// part that is told lag by what was written since its last telling; bytes of
/// a part nothing tells of add up for good, which is what this is for: memory
/// the processor (the title's, or the layer's landings and copies) writes and
/// the card never gets.
fn look() {
    static EVERY: OnceLock<u64> = OnceLock::new();
    let every = *EVERY.get_or_init(|| std::env::var("VICTORY_OWN_BUFFER_LOOK").ok().and_then(|v| v.trim().parse::<f64>().ok()).map_or(0, |s| (s * 1000.0) as u64));
    if every == 0 {
        return;
    }
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::coarse_ms();
    let last = LAST.load(Relaxed);
    if now < last + every || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let Some(o) = OWNED.get() else { return };
    let e = o.extent;
    let began = std::time::Instant::now();
    const MIB: usize = 1 << 20;
    let mut by = vec![0u64; (e.len() as usize).div_ceil(MIB)];
    let mut read = vec![0u8; STEP];
    let mut unread = 0u64;
    let mut off = 0usize;
    // Where something tells (the pool's give-backs, the arenas, the heap, the
    // slabs and the tail): bytes that differ there lag only. Elsewhere they
    // were never told: the first runs of them are named, once each.
    let told: Vec<(u64, u64)> = {
        let arenas = arenas_now().unwrap_or_default();
        let mut told = vec![(e.start, e.p4)];
        for a in &arenas {
            told.extend(a.slices.iter().take(a.count.min(3) as usize).filter(|&&s| s != 0).map(|&s| (s, s + a.bytes)));
        }
        told.extend(heap_now().map(|(base, bytes)| (base, base + bytes)));
        told.extend(tail_now().filter(|t| t.0 != 0).map(|(base, bytes)| (base, base + bytes)));
        told.extend(slabs_now());
        told
    };
    let mut named: Vec<(u64, usize, [u8; 16], [u8; 16])> = Vec::new();
    static NAMED: Mutex<Vec<u64>> = Mutex::new(Vec::new());
    while off < e.len() as usize {
        let n = STEP.min(e.len() as usize - off);
        // SAFETY: title memory of the buffer into a vector of ours that holds
        // `n`; a page that is not there fails the copy.
        if crate::safecopy::on() && unsafe { crate::safecopy::copy(read.as_mut_ptr(), (e.start as usize + off) as *const u8, n) } {
            // (The lock a piece at a time: tellings go on between.)
            let guard = state();
            if let Some(st) = guard.as_ref() {
                let mirror = &st.mirror[off..off + n];
                if read[..n] != *mirror {
                    by[off / MIB] += read[..n].iter().zip(mirror).filter(|(a, b)| a != b).count() as u64;
                    let here = e.start + off as u64;
                    if !told.iter().any(|&(from, to)| here < to && here + n as u64 > from) {
                        let mut known = NAMED.lock().unwrap_or_else(|e| e.into_inner());
                        let mut i = 0;
                        while i < n && known.len() < 96 {
                            if read[i] == mirror[i] {
                                i += 1;
                                continue;
                            }
                            // A run: to the first 16 equal bytes in a row.
                            let mut end = i + 1;
                            let mut same = 0;
                            while end < n && same < 16 {
                                same = if read[end] == mirror[end] { same + 1 } else { 0 };
                                end += 1;
                            }
                            let end = end - same;
                            if !known.contains(&(here + i as u64)) {
                                known.push(here + i as u64);
                                let take = |from: &[u8]| {
                                    let mut bytes = [0u8; 16];
                                    let k = (end - i).min(16);
                                    bytes[..k].copy_from_slice(&from[i..i + k]);
                                    bytes
                                };
                                named.push((here + i as u64, end - i, take(&read[..n]), take(mirror)));
                            }
                            i = end + same;
                        }
                    }
                }
            }
        } else {
            unread += n as u64;
        }
        off += n;
    }
    for (at, len, title, mirror) in named {
        tracing::info!(
            at = format_args!("{at:#x}"),
            offset = format_args!("{:#x}", at - e.start),
            len,
            title = format_args!("{title:02x?}"),
            told = format_args!("{mirror:02x?}"),
            "own buffer look: bytes of the title's memory that differ from what was told, where nothing tells (their first 16; a run ends at 16 equal bytes)"
        );
    }
    let arenas = arenas_now().unwrap_or_default();
    let tail = tail_now().unwrap_or((0, 0));
    let heap = heap_now().unwrap_or((0, 0));
    let slabs = slabs_now();
    let area = |mib: usize| -> String {
        let at = e.start + (mib * MIB) as u64;
        let mid = at + (MIB as u64) / 2;
        if mid < e.p4 {
            return "pool".to_owned();
        }
        if let Some(i) = arenas.iter().position(|a| a.holds(at) || a.holds(mid)) {
            return format!("arena {i}");
        }
        if heap.0 != 0 && mid >= heap.0 && mid - heap.0 < heap.1 {
            return "material heap".to_owned();
        }
        if tail.0 != 0 && mid >= tail.0 && mid - tail.0 < tail.1 {
            return "slab tail".to_owned();
        }
        if slabs.iter().any(|&(from, to)| mid >= from && mid < to) {
            return "slab".to_owned();
        }
        if mid < e.p5 { "P4".to_owned() } else { "P5".to_owned() }
    };
    let total: u64 = by.iter().sum();
    let mut top: Vec<(usize, u64)> = by.iter().copied().enumerate().filter(|&(_, b)| b != 0).collect();
    top.sort_unstable_by_key(|&(_, b)| std::cmp::Reverse(b));
    let text: Vec<String> = top.iter().take(40).map(|&(mib, b)| format!("+{:#x} ({}): {:.1} KB", mib * MIB, area(mib), b as f64 / 1024.0)).collect();
    let parts: Vec<String> = arenas
        .iter()
        .enumerate()
        .map(|(i, a)| format!("arena {i}: {} slices of {:#x} from +{:#x}", a.count, a.bytes, a.slices[0].wrapping_sub(e.start)))
        .chain([
            format!("material heap +{:#x}+{:#x}", heap.0.wrapping_sub(e.start), heap.1),
            format!("slab tail +{:#x}+{:#x}", tail.0.wrapping_sub(e.start), tail.1),
            format!("P4 +{:#x}, P5 +{:#x}", e.p4 - e.start, e.p5 - e.start),
        ])
        .collect();
    tracing::info!(
        "own buffer look (VICTORY_OWN_BUFFER_LOOK): {:.1} KB of the title's memory of the buffer differ from what was told ({:.0} KB unread), by MiB: [{}]; parts: [{}]; {} ms",
        total as f64 / 1024.0,
        unread as f64 / 1024.0,
        text.join(", "),
        parts.join("; "),
        began.elapsed().as_millis()
    );
}

/// A write fault of the title's at `at` by the instruction at `ip` (the
/// watch's handler): with the check, kept for the 64 KiB block.
#[cfg(feature = "diagnostics")]
pub(crate) fn faulted(at: usize, ip: usize) {
    if check() && inside(at as u64, 1) {
        checking::faulted(at, ip);
    }
}

#[cfg(feature = "diagnostics")]
mod checking {
    use super::*;
    use std::collections::HashMap;

    /// Where a byte the title wrote and nobody told lies.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub(super) enum Where {
        /// A pool block a context holds: told when its list is given back.
        PoolHeld = 0,
        /// A pool block given back (waiting for its fence, or free): a write
        /// after the give-back that named it.
        PoolGivenBack = 1,
        /// Arena `i`'s slices (2 + i).
        Arena0 = 2,
        Arena1 = 3,
        Arena2 = 4,
        Arena3 = 5,
        Arena4 = 6,
        Arena5 = 7,
        /// The slab tail (written back with the bulk).
        Tail = 8,
        /// The fourth placeholder, outside arenas 4 and 5.
        P4 = 9,
        /// The fifth, outside arenas 0-3 and the tail.
        P5 = 10,
    }

    pub(super) const WHERE: usize = 11;

    /// Since the last line: reads compared, bytes compared, (unused); bytes
    /// read that no telling had brought up, by where they lie; the first 32
    /// such runs (address, bytes, where).
    pub(super) static READ: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
    /// Of the reads compared, the sources of fills and copies done on the
    /// card from `B`, and their bytes found untold.
    pub(super) static READ_FILLS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    pub(super) static READ_UNTOLD: [AtomicU64; WHERE] = [const { AtomicU64::new(0) }; WHERE];
    static READ_FIRST: Mutex<Vec<(u64, u64, Where)>> = Mutex::new(Vec::new());

    /// The bytes of `taken` (address, bytes) that differ from the mirror are
    /// counted by where they lie; `fills`: they are sources of fills and
    /// copies done on the card.
    pub(super) fn compare(o: &Owned, taken: Vec<(u64, u64)>, fills: bool) {
        let e = o.extent;
        if taken.is_empty() {
            return;
        }
        if fills {
            READ_FILLS[0].fetch_add(taken.len() as u64, Relaxed);
        }
        let mut ranges: Vec<(u64, u64)> =
            taken.into_iter().map(|(a, n)| (a.max(e.start), a.saturating_add(n).min(e.end))).filter(|r| r.0 < r.1).collect();
        ranges.sort_unstable();
        let mut joined: Vec<(u64, u64)> = Vec::new();
        for r in ranges {
            match joined.last_mut() {
                Some(last) if r.0 <= last.1 => last.1 = last.1.max(r.1),
                _ => joined.push(r),
            }
        }
        let pool = crate::port_alloc::pool();
        let arenas = arenas_now().unwrap_or_default();
        let tail = tail_now().unwrap_or((0, 0));
        let mut found: Vec<(u64, u64)> = Vec::new();
        {
            let mut guard = state();
            let Some(st) = guard.as_mut() else { return };
            for &(from, to) in &joined {
                let mut at = from;
                while at < to {
                    let n = ((to - at) as usize).min(STEP);
                    let off = (at - e.start) as usize;
                    let State { mirror, scratch, .. } = &mut *st;
                    READ[0].fetch_add(1, Relaxed);
                    READ[1].fetch_add(n as u64, Relaxed);
                    // SAFETY: title memory into a scratch vector that holds `n`.
                    if unsafe { crate::safecopy::copy(scratch.as_mut_ptr(), at as *const u8, n) } {
                        let mut run: Option<(u64, u64)> = None;
                        for (i, (a, b)) in scratch[..n].iter().zip(&mirror[off..off + n]).enumerate() {
                            if a == b {
                                continue;
                            }
                            let here = at + i as u64;
                            match run.as_mut() {
                                Some(r) if r.0 + r.1 == here => r.1 += 1,
                                _ => {
                                    if let Some(r) = run.take() {
                                        found.push(r);
                                    }
                                    run = Some((here, 1));
                                }
                            }
                        }
                        if let Some(r) = run {
                            found.push(r);
                        }
                    }
                    at += n as u64;
                }
            }
        }
        let mut first = READ_FIRST.lock().unwrap_or_else(|e| e.into_inner());
        for (at, bytes) in found {
            let w = place(at, &e, pool.as_ref(), &arenas, tail);
            READ_UNTOLD[w as usize].fetch_add(bytes, Relaxed);
            if fills {
                READ_FILLS[1].fetch_add(bytes, Relaxed);
            }
            if first.len() < 32 {
                first.push((at, bytes, w));
            }
        }
    }
    const WHERE_NAMES: [&str; WHERE] = [
        "pool, a block held (not given back yet)",
        "pool, a block given back (a late write)",
        "arena 0",
        "arena 1",
        "arena 2",
        "arena 3",
        "arena 4",
        "arena 5",
        "the slab tail",
        "the fourth placeholder, outside arenas 4-5",
        "the fifth placeholder, outside arenas 0-3 and the tail",
    ];

    /// Since the last line, at submissions and at presents: bytes untold by
    /// where they lie; checks made; blocks compared; blocks the watch could
    /// not be asked about.
    pub(super) static UNTOLD: [[AtomicU64; WHERE]; 2] = [const { [const { AtomicU64::new(0) }; WHERE] }; 2];
    pub(super) static CHECKS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

    struct Book {
        /// The asking the last check stood at (0: none yet).
        asked: u64,
        /// By 64 KiB block: the instruction that last faulted on it.
        ips: HashMap<usize, usize>,
        /// By (where, instruction): bytes untold, at submissions.
        by_site: HashMap<(Where, usize), u64>,
        /// Distinct blocks with a late write since the last line.
        late_blocks: std::collections::HashSet<usize>,
    }

    static BOOK: Mutex<Option<Book>> = Mutex::new(None);

    fn book() -> std::sync::MutexGuard<'static, Option<Book>> {
        BOOK.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn faulted(at: usize, ip: usize) {
        let mut b = book();
        let b = b.get_or_insert_with(|| Book { asked: 0, ips: HashMap::new(), by_site: HashMap::new(), late_blocks: Default::default() });
        if b.ips.len() < 1 << 16 {
            b.ips.insert(at / crate::watch::PAGE, ip);
        }
    }

    /// Where `at` lies.
    fn place(at: u64, e: &Extent, pool: Option<&crate::port_alloc::Pool>, arenas: &[Arena; 6], tail: (u64, u64)) -> Where {
        if at < e.p4 {
            let held = pool.and_then(|p| {
                let block = ((at - e.start) as usize) / p.block_bytes;
                record_at(p, p.records + block * size_of::<crate::port_alloc::Record>())
            });
            return match held {
                // Held: taken (an owner, set at the take before the state
                // is), or retired and not given back yet (still in use).
                Some((_, r)) if r.state == crate::port_alloc::IN_USE || r.owner != 0 => Where::PoolHeld,
                _ => Where::PoolGivenBack,
            };
        }
        if let Some(i) = arenas.iter().position(|a| a.holds(at)) {
            return [Where::Arena0, Where::Arena1, Where::Arena2, Where::Arena3, Where::Arena4, Where::Arena5][i];
        }
        if tail.0 != 0 && at >= tail.0 && at - tail.0 < tail.1 {
            return Where::Tail;
        }
        if at < e.p5 { Where::P4 } else { Where::P5 }
    }

    /// Asks the watch what of the buffer was written since the last check,
    /// and compares those blocks with the mirror.
    pub(super) fn now(o: &Owned, present: bool) {
        let e = o.extent;
        CHECKING.with(|c| c.set(true));
        let asked = crate::watch::writes(e.start as usize, e.end as usize, true);
        CHECKING.with(|c| c.set(false));
        let Some((now, pages)) = asked else {
            CHECKS[3].fetch_add(1, Relaxed);
            return;
        };
        let was = {
            let mut b = book();
            let b = b.get_or_insert_with(|| Book { asked: 0, ips: HashMap::new(), by_site: HashMap::new(), late_blocks: Default::default() });
            std::mem::replace(&mut b.asked, now)
        };
        CHECKS[0].fetch_add(1, Relaxed);
        if was == 0 {
            // The first asking says what was written since tracking began.
            return;
        }
        let pool = crate::port_alloc::pool();
        let arenas = arenas_now().unwrap_or_default();
        let tail = tail_now().unwrap_or((0, 0));
        let fresh: Vec<usize> = pages.iter().filter(|p| p.1 > was).map(|p| p.0).collect();
        let mut found: Vec<(u64, usize, usize)> = Vec::new();
        {
            let mut guard = state();
            let Some(st) = guard.as_mut() else { return };
            for page in fresh {
                let (from, to) = (((page * crate::watch::PAGE) as u64).max(e.start), (((page + 1) * crate::watch::PAGE) as u64).min(e.end));
                if from >= to {
                    continue;
                }
                CHECKS[1].fetch_add(1, Relaxed);
                let (off, n) = ((from - e.start) as usize, (to - from) as usize);
                let State { mirror, scratch, .. } = &mut *st;
                // SAFETY: title memory into a scratch vector that holds `n`.
                if !unsafe { crate::safecopy::copy(scratch.as_mut_ptr(), from as *const u8, n) } {
                    continue;
                }
                let mut line = 0;
                while line < n {
                    let k = LINE.min(n - line);
                    if scratch[line..line + k] != mirror[off + line..off + line + k] {
                        let differ = scratch[line..line + k].iter().zip(&mirror[off + line..off + line + k]).filter(|(a, b)| a != b).count();
                        found.push((from + line as u64, differ, page));
                    }
                    line += k;
                }
            }
        }
        let side = usize::from(present);
        let mut b = book();
        let Some(b) = b.as_mut() else { return };
        for (at, bytes, page) in found {
            let w = place(at, &e, pool.as_ref(), &arenas, tail);
            UNTOLD[side][w as usize].fetch_add(bytes as u64, Relaxed);
            if w == Where::PoolGivenBack {
                b.late_blocks.insert(page);
            }
            if !present && b.by_site.len() < 4096 {
                let ip = b.ips.get(&page).copied().unwrap_or(0);
                *b.by_site.entry((w, ip)).or_insert(0) += bytes as u64;
            }
        }
    }

    /// For the frame-rate line.
    pub(super) fn log(frames: f64) {
        let mut read: Vec<u64> = READ.iter().map(|c| c.swap(0, Relaxed)).collect();
        read[2] = READS_CUT.swap(0, Relaxed);
        let read_untold: Vec<u64> = READ_UNTOLD.iter().map(|c| c.swap(0, Relaxed)).collect();
        let first = std::mem::take(&mut *READ_FIRST.lock().unwrap_or_else(|e| e.into_inner()));
        {
            let kb = |v: u64| v as f64 / 1024.0 / frames.max(1e-9);
            let by: Vec<String> =
                read_untold.iter().enumerate().filter(|(_, b)| **b != 0).map(|(i, b)| format!("{}: {:.3} KB", WHERE_NAMES[i], kb(*b))).collect();
            let fills = [READ_FILLS[0].swap(0, Relaxed), READ_FILLS[1].swap(0, Relaxed)];
            tracing::warn!(
                "own buffer check, the tripwire, per frame: {:.0} stretches of B read by the submitted lists compared ({:.1} MB, {:.1} reads cut to 64 KiB); bytes they read that the title wrote and no telling had brought up (counted before the reads' own telling, VICTORY_OWN_BUFFER_READS): {:.3} KB [{}];                  among the reads the sources of {:.0} fills and copies done on the card from B, {:.3} KB of them untold",
                read[0] as f64 / frames.max(1e-9),
                read[1] as f64 / (1 << 20) as f64 / frames.max(1e-9),
                read[2] as f64 / frames.max(1e-9),
                kb(read_untold.iter().sum()),
                by.join(", "),
                fills[0] as f64 / frames.max(1e-9),
                kb(fills[1]),
            );
            for (at, bytes, w) in first.iter().take(8) {
                tracing::warn!(
                    "own buffer check: a submitted list read {bytes} bytes at {at:#x} (buffer+{:#x}, {}) that no telling had brought up",
                    at - SPAN[0].load(Relaxed),
                    WHERE_NAMES[*w as usize]
                );
            }
        }
        let checks: Vec<u64> = CHECKS.iter().map(|c| c.swap(0, Relaxed)).collect();
        let at: [Vec<u64>; 2] = [0, 1].map(|s| UNTOLD[s].iter().map(|c| c.swap(0, Relaxed)).collect());
        let (sites, late) = {
            let mut b = book();
            match b.as_mut() {
                Some(b) => (std::mem::take(&mut b.by_site), std::mem::take(&mut b.late_blocks).len()),
                None => (HashMap::new(), 0),
            }
        };
        let kb = |v: u64| v as f64 / 1024.0 / frames.max(1e-9);
        let list = |v: &[u64]| {
            v.iter().enumerate().filter(|(_, b)| **b != 0).map(|(i, b)| format!("{}: {:.1} KB", WHERE_NAMES[i], kb(*b))).collect::<Vec<_>>().join(", ")
        };
        let misses: u64 = at[0].iter().enumerate().filter(|(i, _)| ![Where::PoolHeld as usize, Where::Arena0 as usize].contains(i)).map(|(_, b)| *b).sum();
        tracing::warn!(
            "own buffer check (VICTORY_OWN_BUFFER_CHECK) per frame: {:.1} checks, {:.1} blocks of 64 KiB compared, {:.1} askings the watch refused; bytes the title wrote that \
             no telling brought up, at the submissions: [{}] ({:.1} KB outside held pool blocks and arena 0); at the presents: [{}]; {} pool blocks written after their give-back",
            checks[0] as f64 / frames.max(1e-9),
            checks[1] as f64 / frames.max(1e-9),
            checks[3] as f64 / frames.max(1e-9),
            list(&at[0]),
            kb(misses),
            list(&at[1]),
            late,
        );
        let mut sites: Vec<((Where, usize), u64)> = sites.into_iter().filter(|((w, _), _)| *w != Where::PoolHeld).collect();
        sites.sort_unstable_by_key(|s| std::cmp::Reverse(s.1));
        for ((w, ip), bytes) in sites.into_iter().take(12) {
            let site = match crate::callers::in_title(ip) {
                Some(off) => format!("title+{off:#x}"),
                None if ip == 0 => "no fault noted".to_owned(),
                None => format!("{ip:#x}"),
            };
            tracing::warn!("own buffer check: {:.2} KB a frame untold at submissions in {} first written by {site}", kb(bytes), WHERE_NAMES[w as usize]);
        }
    }
}

/// For the frame-rate line.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let f = frames.max(1e-9);
    let told: Vec<[u64; 5]> = TOLD.iter().map(|t| [0, 1, 2, 3, 4].map(|i| t[i].swap(0, Relaxed))).collect();
    let given: Vec<u64> = GIVEN.iter().map(|c| c.swap(0, Relaxed)).collect();
    let batches: Vec<u64> = BATCHES.iter().map(|c| c.swap(0, Relaxed)).collect();
    let asks: Vec<u64> = ASKS.iter().map(|c| c.swap(0, Relaxed)).collect();
    let lookups: u64 = LOOKUPS.iter().map(|c| c.0.swap(0, Relaxed)).sum();
    let outside = [OUTSIDE[0].swap(0, Relaxed), OUTSIDE[1].swap(0, Relaxed)];
    let watch = [WATCH[0].swap(0, Relaxed), WATCH[1].swap(0, Relaxed)];
    let order: Vec<u64> = ORDER.iter().map(|c| c.swap(0, Relaxed)).collect();
    let (dropped, unread, no_memory) = (DROPPED.swap(0, Relaxed), UNREAD.swap(0, Relaxed), NO_MEMORY.swap(0, Relaxed));
    let mb = |v: u64| v as f64 / (1 << 20) as f64 / f;
    let by_kind = told
        .iter()
        .enumerate()
        .filter(|(_, t)| t[0] != 0)
        .map(|(i, t)| {
            format!(
                "{}: {:.1} tellings, {:.2} MB looked at, {:.2} MB sent in {:.0} pieces, {:.2} ms",
                KIND_NAMES[i],
                t[0] as f64 / f,
                mb(t[1]),
                mb(t[2]),
                t[3] as f64 / f,
                t[4] as f64 / 1e6 / f
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    let (made, chunks) = {
        let guard = state();
        guard.as_ref().map_or((0, 0), |s| (s.made, s.free.len() + s.flying.iter().map(|f| f.chunks.len()).sum::<usize>() + s.pending.chunks.len()))
    };
    tracing::info!(
        "own buffer (VICTORY_OWN_BUFFER) per frame: {:.0} lookups answered by B, {:.0} refreshes of B left out, {:.1} asks across its end, {:.1} asks before it was made; \
         told [{by_kind}]; {:.1} give-backs ({:.1} the other one) naming {:.1} held and {:.1} retired blocks ({:.1} freed at once), {:.2} records not the pool's; \
         {:.1} batches of {:.0} copies, {:.2} MB, {:.2} MB told twice before a submission (sent once), {:.2} ms on the submitting thread, {:.1} submissions; \
         write-backs outside the buffer {:.1} ({:.2} MB); the write watch asked about {:.2} MB of the buffer (and {:.2} MB by the check); {:.2} exact copies ({:.1} of them taken from B on the card) \
         and {:.2} CPU copies out of its memory; tellings dropped before B {:.1}, unread {:.1} KB, no upload memory {:.1} KB; upload pieces made {made}, held {chunks}",
        lookups as f64 / f,
        asks[2] as f64 / f,
        asks[0] as f64 / f,
        asks[1] as f64 / f,
        given[0] as f64 / f,
        given[1] as f64 / f,
        given[2] as f64 / f,
        given[3] as f64 / f,
        given[4] as f64 / f,
        given[5] as f64 / f,
        batches[0] as f64 / f,
        batches[1] as f64 / f,
        mb(batches[2]),
        mb(batches[3]),
        batches[4] as f64 / 1e6 / f,
        batches[5] as f64 / f,
        outside[0] as f64 / f,
        mb(outside[1]),
        mb(watch[0]),
        mb(watch[1]),
        asks[3] as f64 / f,
        asks[5] as f64 / f,
        asks[4] as f64 / f,
        dropped as f64 / f,
        unread as f64 / 1024.0 / f,
        no_memory as f64 / 1024.0 / f,
    );
    let beside: Vec<[u64; 3]> = BESIDE.iter().map(|b| [0, 1, 2].map(|i| b[i].swap(0, Relaxed))).collect();
    if beside.iter().any(|b| b[0] != 0) {
        let text = beside
            .iter()
            .enumerate()
            .filter(|(_, b)| b[0] != 0)
            .map(|(i, b)| format!("{}: {:.2} ({:.1} KB, {:.2} past the pool)", BESIDE_NAMES[i], b[0] as f64 / f, b[1] as f64 / 1024.0 / f, b[2] as f64 / f))
            .collect::<Vec<_>>()
            .join("; ");
        tracing::info!("own buffer: beside B per frame: {text}");
    }
    for (what, offset, other, len) in std::mem::take(&mut *BESIDE_FIRST.lock().unwrap_or_else(|e| e.into_inner())) {
        tracing::info!(
            what = BESIDE_NAMES[what as usize],
            offset = format_args!("{offset:#x}"),
            other = format_args!("{other:#x}"),
            len,
            "own buffer: beside B (one of the first)"
        );
    }
    let no_heap = NO_HEAP.swap(0, Relaxed);
    if no_heap != 0 {
        tracing::info!(
            "own buffer: the material heap was not compared at {:.1} submissions a frame (its globals not set, or not agreeing) and compared whole at {:.1} (its bitmap not as read)",
            (no_heap & 0xffff_ffff) as f64 / f,
            (no_heap >> 32) as f64 / f
        );
    }
    let textures: Vec<u64> = TEXTURES.iter().map(|c| c.swap(0, Relaxed)).collect();
    if textures.iter().any(|&v| v != 0) {
        tracing::warn!(
            "own buffer: texture uploads read out of the title's memory of the buffer per frame: {:.1} in the pool ({:.1} KB), {:.1} past it ({:.1} KB)",
            textures[0] as f64 / f,
            textures[2] as f64 / 1024.0 / f,
            textures[1] as f64 / f,
            textures[3] as f64 / 1024.0 / f,
        );
    }
    let fills: Vec<u64> = FILLS.iter().map(|c| c.swap(0, Relaxed)).collect();
    let copies = COPIES.swap(0, Relaxed);
    if fills.iter().any(|&v| v != 0) || copies != 0 {
        tracing::info!(
            "own buffer: fills out of the buffer past its pool done on the card from B per frame: {:.1} ({:.1} KB); left to the CPU (no destination the card writes): {:.1}; fills out of the pool (the CPU's): {:.1}; title copies within the buffer done on the card: {:.1}",
            fills[0] as f64 / f,
            fills[1] as f64 / 1024.0 / f,
            fills[2] as f64 / f,
            fills[3] as f64 / f,
            copies as f64 / f,
        );
    }
    if order[0] != 0 {
        tracing::info!(
            "own buffer: the bulk write-back came in {} of {} frames, before any submission of the frame in {}, after {:.1} of the frame's {:.1} submissions on average",
            order[1],
            order[0],
            order[2],
            order[3] as f64 / order[1].max(1) as f64,
            order[4] as f64 / order[1].max(1) as f64,
        );
    }
    let mut by = OUTSIDE_BY.lock().unwrap_or_else(|e| e.into_inner());
    if !by.is_empty() {
        by.sort_unstable_by_key(|e| std::cmp::Reverse(e.2));
        let top: Vec<String> = by.iter().take(8).map(|(p, n, b)| format!("{p:#x}: {:.1} calls, {:.1} KB", *n as f64 / f, *b as f64 / 1024.0 / f)).collect();
        tracing::info!("own buffer: write-backs outside the buffer by the place that called (title offsets): {}", top.join(", "));
        by.clear();
    }
    drop(by);
    #[cfg(feature = "diagnostics")]
    if check() {
        checking::log(frames);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The buffer as the title's globals say: pool, P4, P5 in a row.
    #[test]
    fn only_the_buffer_is_believed_and_an_address_is_its_offset() {
        // As run faults-census1 had it: the pool at 0x398e0000, 0xae00000 in all.
        let e = plausible(0x398e_0000, 0x1b0_0000, 0x3b3e_0000, 0x200_0000, 0x3d3e_0000, 0x730_0000).unwrap();
        assert_eq!(e.len(), 0xae0_0000);
        assert_eq!(e.offset(0x398e_0000, 16), Some(0));
        assert_eq!(e.offset(0x398e_0000 + 0x5b2_0000, 0), Some(0x5b2_0000), "a root view's ask without a length");
        assert_eq!(e.offset(0x398e_0000 + 0xae0_0000 - 16, 16), Some(0xae0_0000 - 16));
        assert_eq!(e.offset(0x398e_0000 + 0xae0_0000 - 16, 17), None, "across its end");
        assert_eq!(e.offset(0x398d_fff0, 32), None, "across its start");
        assert_eq!(e.offset(u64::MAX - 4, 16), None);
        // Not the buffer: a gap, a part off 64 KiB, nothing set, above 4 GiB.
        assert!(plausible(0x398e_0000, 0x1b0_0000, 0x3b3f_0000, 0x200_0000, 0x3d3f_0000, 0x730_0000).is_none());
        assert!(plausible(0x398e_0000, 0x1b0_0100, 0x3b3e_0100, 0x200_0000, 0x3d3e_0100, 0x730_0000).is_none());
        assert!(plausible(0, 0, 0, 0, 0, 0).is_none());
        assert!(plausible(0xf000_0000, 0x1000_0000, 0x1_0000_0000, 0x10000, 0x1_0001_0000, 0x10000).is_none());
    }

    /// An arena hands out from both ends of its current slice.
    #[test]
    fn an_arena_has_handed_out_its_bottom_and_its_top() {
        let a = Arena { slices: [0x4000_0000, 0x4100_0000, 0], count: 2, bytes: 0x100_0000, current: 0x4100_0000, bottom: 0x1000, top: 0xff_0000 };
        assert_eq!(a.handed_out(), [(0x4100_0000, 0x4100_1000), (0x41ff_0000, 0x4200_0000)]);
        assert!(a.holds(0x4000_0010) && a.holds(0x41ff_ffff) && !a.holds(0x4200_0000));
        // Words not plausible: nothing.
        assert_eq!(Arena { bottom: 0xff_0001, ..a }.handed_out(), [(0, 0); 2]);
        assert_eq!(Arena { current: 0, ..a }.handed_out(), [(0, 0); 2]);
        // A third slice past the count is not the arena's.
        assert!(!Arena { slices: [0x4000_0000, 0x4100_0000, 0x5000_0000], ..a }.holds(0x5000_0000));
    }

    /// At each submission an arena is compared over what it handed out
    /// since the submission before the last; all of it when its slice
    /// changed.
    #[test]
    fn an_arena_is_compared_over_what_it_handed_out_lately() {
        let a = |current, bottom, top| Arena { slices: [0x100_0000, 0x200_0000, 0], count: 2, bytes: 0x10_0000, current, bottom, top };
        let kept = (0, [(0, 0); 2]);
        // First look: everything handed out.
        let (r, kept) = since(&a(0x100_0000, 0x1000, 0xf_0000), kept);
        assert_eq!(r, [(0x100_0000, 0x100_1000), (0x10f_0000, 0x110_0000)]);
        // Next: from the first look's start (two submissions back: the start).
        let (r, kept) = since(&a(0x100_0000, 0x3000, 0xe_0000), kept);
        assert_eq!(r, [(0x100_0000, 0x100_3000), (0x10e_0000, 0x110_0000)]);
        // Next: from what was handed out at the first look.
        let (r, kept) = since(&a(0x100_0000, 0x5000, 0xe_0000), kept);
        assert_eq!(r, [(0x100_1000, 0x100_5000), (0x10e_0000, 0x10f_0000)]);
        // The slice moved on: all of the new one, from its start.
        let (r, kept) = since(&a(0x200_0000, 0x800, 0x10_0000), kept);
        assert_eq!(r, [(0x200_0000, 0x200_0800), (0x210_0000, 0x210_0000)]);
        let (r, _) = since(&a(0x200_0000, 0x900, 0x10_0000), kept);
        assert_eq!(r[0], (0x200_0000, 0x200_0900), "two submissions back is still the slice's start");
        // Words not plausible: nothing, and what was kept stays.
        let (r, k) = since(&a(0x200_0000, 0x20_0000, 0x10_0000), (5, [(1, 2); 2]));
        assert_eq!((r, k), ([(0, 0); 2], (5, [(1, 2); 2])));
    }

    #[test]
    fn the_arenas_compared_at_submission_are_the_ones_named() {
        assert_eq!(arenas_named(None), 0b1_1011_1110);
        assert_eq!(arenas_named(Some("heap, 4")), 0b1_0001_0000);
        assert_eq!(arenas_named(Some("slabs")), 0b1000_0000);
        assert_eq!(arenas_named(Some("4,5")), 0b11_0000);
        assert_eq!(arenas_named(Some("1, tail")), 0b100_0010);
        assert_eq!(arenas_named(Some("none")), 0);
        assert_eq!(arenas_named(Some("0")), 0);
        assert_eq!(arenas_named(Some("1, 2,3")), 0b1110);
        assert_eq!(arenas_named(Some("4,5,9")), 0b11_0000);
    }

    /// The material heap is compared where its bitmap has a taken unit (a
    /// clear bit), free dwords between taken ones up to the gap with them.
    #[test]
    fn the_heap_is_compared_where_units_are_taken() {
        const FREE: u32 = u32::MAX;
        // All free: nothing.
        assert!(taken_runs(&[FREE; 8], 256, 2).is_empty());
        // One unit taken in dword 1, one in dword 3: one run with a gap of 1,
        // two without.
        let words = [FREE, FREE & !1, FREE, FREE & !(1 << 31), FREE, FREE, FREE, 0];
        assert_eq!(taken_runs(&words, 256, 0), [(1, 1), (3, 1), (7, 1)]);
        assert_eq!(taken_runs(&words, 256, 1), [(1, 3), (7, 1)]);
        assert_eq!(taken_runs(&words, 256, 3), [(1, 7)]);
        // Bits past the units count as free (the title's set-up clears them),
        // and dwords past them are not looked at.
        assert_eq!(taken_runs(&[FREE, 0x0000_00ff], 40, 0), []);
        assert_eq!(taken_runs(&[FREE, 0x0000_00fe], 40, 0), [(1, 1)]);
        assert_eq!(taken_runs(&[FREE, 0, 0], 32, 0), []);
    }

    /// Only lines that differ go up, and the mirror takes them.
    #[test]
    fn only_the_lines_that_differ_go_up() {
        let mut mirror = vec![0u8; 4 * LINE + 10];
        let mut now = mirror.clone();
        now[3] = 1; // line 0
        now[LINE + 5] = 2; // line 1
        now[3 * LINE] = 3; // line 3
        now[4 * LINE + 9] = 4; // the short last line
        let mut runs = Vec::new();
        changed_runs(&now, &mut mirror, 0x1000, LINE, 0, &mut runs);
        assert_eq!(runs, [(0x1000, 2 * LINE), (0x1000 + 3 * LINE, LINE + 10)]);
        assert_eq!(mirror, now);
        // Told again with nothing changed: nothing goes up (written back
        // twice in a frame, the second time is free).
        runs.clear();
        changed_runs(&now, &mut mirror, 0x1000, LINE, 0, &mut runs);
        assert!(runs.is_empty());
        // With a gap of a line two runs are one.
        now[0] = 9;
        now[2 * LINE] = 9;
        changed_runs(&now, &mut mirror, 0, LINE, LINE, &mut runs);
        assert_eq!(runs, [(0, 3 * LINE)]);
        // By dwords (write-combined memory): only the dwords that differ.
        let mut mirror = vec![0u8; 2 * LINE];
        let mut now = mirror.clone();
        now[5] = 1;
        now[6] = 1;
        now[60] = 2;
        now[64] = 3;
        runs.clear();
        changed_runs(&now, &mut mirror, 0, 4, 0, &mut runs);
        assert_eq!(runs, [(4, 4), (60, 8)]);
        assert_eq!(mirror, now);
    }

    fn p(chunk: usize, at: usize, to: u64, len: usize) -> Piece {
        Piece { chunk, at, to, len }
    }

    /// A range told twice before a submission: the later telling's bytes win
    /// wherever they overlap, and no two copies overlap.
    #[test]
    fn a_range_told_twice_goes_up_as_the_second_telling_has_it() {
        // [100, 200) told, then [150, 250) told again from elsewhere.
        let out = last_told(&[p(0, 0, 100, 100), p(1, 0, 150, 100)]);
        assert_eq!(out, [p(0, 0, 100, 50), p(1, 0, 150, 100)]);
        // A later piece inside an earlier one: the earlier is cut in two.
        let out = last_told(&[p(0, 1000, 0, 300), p(2, 0, 100, 50)]);
        assert_eq!(out, [p(0, 1000, 0, 100), p(2, 0, 100, 50), p(0, 1150, 150, 150)]);
        // The same range twice: only the second.
        let out = last_told(&[p(0, 0, 64, 64), p(0, 64, 64, 64)]);
        assert_eq!(out, [p(0, 64, 64, 64)]);
        // One covering several: they are gone.
        let out = last_told(&[p(0, 0, 0, 10), p(0, 10, 20, 10), p(0, 20, 40, 10), p(1, 0, 5, 40)]);
        assert_eq!(out, [p(0, 0, 0, 5), p(1, 0, 5, 40), p(0, 25, 45, 5)]);
        // Disjoint ones as they were, by where they go.
        let out = last_told(&[p(0, 0, 500, 10), p(0, 10, 0, 10)]);
        assert_eq!(out, [p(0, 10, 0, 10), p(0, 0, 500, 10)]);
        for w in out.windows(2) {
            assert!(w[0].to + w[0].len as u64 <= w[1].to);
        }
    }

    /// What the ordering rests on, as a model: what is told before a
    /// submission is taken by it and runs ahead of its lists; what is told
    /// after goes with the next; a block given back, taken again and given
    /// back again goes up twice, the second time with what changed.
    #[test]
    fn what_is_told_goes_up_ahead_of_the_next_submission() {
        // A model of `B`, the mirror, the queue of the host: tellings and
        // submissions in the order they happen.
        struct Model {
            title: Vec<u8>,
            mirror: Vec<u8>,
            pending: Vec<(usize, Vec<u8>)>,
            card: Vec<u8>,
            queue: Vec<String>,
        }
        impl Model {
            fn tell(&mut self, at: usize, len: usize) {
                let mut runs = Vec::new();
                changed_runs(&self.title[at..at + len], &mut self.mirror[at..at + len], at, LINE, 0, &mut runs);
                for (off, n) in runs {
                    self.pending.push((off, self.mirror[off..off + n].to_vec()));
                }
            }
            fn submit(&mut self, list: &str) {
                let batch = std::mem::take(&mut self.pending);
                if !batch.is_empty() {
                    self.queue.push(format!("copies({})", batch.len()));
                }
                for (off, bytes) in batch {
                    self.card[off..off + bytes.len()].copy_from_slice(&bytes);
                }
                self.queue.push(list.to_owned());
            }
        }
        let block = 4 * LINE;
        let mut m = Model { title: vec![0; 2 * block], mirror: vec![0; 2 * block], pending: Vec::new(), card: vec![0; 2 * block], queue: Vec::new() };
        // A context writes block 0 for list A; list A is given back, then submitted.
        m.title[..LINE].fill(1);
        m.tell(0, block);
        m.submit("A");
        assert_eq!(&m.card[..LINE], &[1; LINE][..], "the card reads it when A runs");
        // Written for list B, which is not given back before C is submitted:
        // C does not see it (on the console it would not need to).
        m.title[LINE..2 * LINE].fill(2);
        m.submit("C");
        assert_eq!(&m.card[LINE..2 * LINE], &[0; LINE][..]);
        m.tell(0, block);
        m.submit("B");
        assert_eq!(&m.card[LINE..2 * LINE], &[2; LINE][..]);
        // The block is taken again after its fence and written anew: given
        // back again, only what changed goes up.
        m.title[..LINE].fill(3);
        m.tell(0, block);
        assert_eq!(m.pending.len(), 1);
        assert_eq!(m.pending[0].1.len(), LINE);
        m.submit("D");
        assert_eq!(&m.card[..2 * LINE], [vec![3; LINE], vec![2; LINE]].concat());
        assert_eq!(m.queue, ["copies(1)", "A", "C", "copies(1)", "B", "copies(1)", "D"]);
        // An arena range written back twice before a submission: the second
        // telling sends only what changed after the first.
        m.title[block..block + LINE].fill(4);
        m.tell(block, block);
        m.title[block + LINE..block + 2 * LINE].fill(5);
        m.tell(block, block);
        assert_eq!(m.pending.iter().map(|p| p.1.len()).sum::<usize>(), 2 * LINE);
        m.submit("E");
        assert_eq!(&m.card[block..block + 2 * LINE], [vec![4; LINE], vec![5; LINE]].concat());
    }
}
