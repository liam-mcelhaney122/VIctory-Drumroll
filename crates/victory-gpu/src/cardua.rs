//! Unordered-access buffers the title never reads back, in card memory of
//! ours (`VICTORY_CARD_UA`, off by default; nothing changes when it is off).
//! The places and the patches are `victory_loader::card_ua`; the reading
//! behind it `re_notes/ownres.md` 11.5, 16 and 18.
//!
//! What it ends: small buffers of the title's general heaps that shaders
//! write (usage bit 0x80) share their 64 KiB blocks, and mostly their 4 KiB
//! pages, with other allocations, so card-only cannot close them and what
//! shaders write there is landed into title memory every time
//! (`ownres-units`: about 83 landings and 660 KB a frame, class "unknown").
//!
//! With the switch, the title's buffer creation (title+0x6dc20) asks the
//! layer for the object's memory at its allocation (title+0x6dce2), and the
//! layer gives memory of one pool of its own: a heap in card memory the
//! processor maps (`D3D12_HEAP_TYPE_GPU_UPLOAD`, as the owned buffer's `B`)
//! with one buffer placed over all of it. Title memory there *is* the card's
//! memory: every ask of the layer's inside the pool is answered with one copy
//! in place ([`lookup`]: `Shadow::owned`), so nothing refreshes, watches,
//! guards or lands anything for it, and what shaders write stays where it is.
//! The title's free of such memory (title+0x1086b0) gives it back to the pool
//! after the submissions sent until then have run.
//!
//! **Which buffers.** Decided at the allocation from what the title's code
//! says ([`decide`]), never from watching memory:
//! - the usage word has unordered access (0x80): shaders may write it;
//! - no row of the loader's table names its place read back or dynamic;
//! - the title's way of making it (`crate::port_classes::Made`: the factory,
//!   the place, usage, memory flags, initialiser, the object's class) has
//!   never had a buffer the title locked: the title reads shader-written
//!   memory through its lock (title+0x524dab0 and the lock it goes through,
//!   `re_notes/readers.md` 4), and a way it locked is one it reads;
//! - and at least [`after`] buffers of that way have already ended, every one
//!   without a lock in its whole life. The title's read-back buffers are made
//!   once and kept (three generations, read every frame), so they never come
//!   here; buffers made and ended again and again with no lock do.
//! - not bigger than [`most`] (default 1 MiB) and while the pool has room.
//!
//! **The memory: mapped, not a range that faults.** The title's processor
//! does touch these bytes, at least at their making: the creation copies an
//! initialiser's bytes in (title+0x6dd0b), and the layer's own processor
//! paths (fills, copies done on the processor) write title memory by
//! address. Card memory the processor maps takes all of that as it is, a
//! read included (slowly, 0.8-3.4 us a load on this PC): a touch is never
//! wrong, only slow, and it is counted ([`locked`] for the title's own lock;
//! the check, `VICTORY_CARD_UA=check`, for any other).
//!
//! **The check** (`check`, diagnostics builds): the pool's pages are made
//! inaccessible after every frame; the first access to a 64 KiB block of it
//! in a frame, by anyone, faults, is counted by the instruction that made it
//! (the creation's copy of its initialiser among them), and opens that block
//! for the rest of the frame ([`fault`]). If Windows will not change the
//! protection of the mapping, the check says so and counts locks only.
//!
//! Seam with the owned buffer's file (`crate::shadow`): `peek` and `lookup`
//! ask [`lookup`] right after `crate::ownbuf::lookup`; `Shadow::refresh`
//! returns at once for the pool's copy; `Shadow::gpu_writes` counts the
//! writes declared on it. Nothing else of that file changes.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

use crate::port_classes::{Class, UNORDERED, WaySoFar};
use crate::shadow::Shadow;

/// The unit of the check's protection (the watch's block).
const BLOCK: usize = 64 << 10;
/// What a buffer of the pool is aligned to (any view's offset rule, and a
/// constant buffer's).
const ALIGN: u64 = 256;

/// What `VICTORY_CARD_UA` asks: 0 nothing, 1 on, 2 on with the check.
fn mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    *MODE.get_or_init(|| mode_of(&std::env::var("VICTORY_CARD_UA").unwrap_or_default()))
}

fn mode_of(text: &str) -> u8 {
    match text.trim() {
        "1" => 1,
        t if t.eq_ignore_ascii_case("check") => {
            if cfg!(feature = "diagnostics") {
                2
            } else {
                1
            }
        }
        _ => 0,
    }
}

fn number(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(default)
}

/// The pool's size, `VICTORY_CARD_UA_MB` (64).
fn pool_bytes() -> u64 {
    static N: OnceLock<u64> = OnceLock::new();
    *N.get_or_init(|| number("VICTORY_CARD_UA_MB", 64).clamp(1, 1024) << 20)
}

/// Buffers of a way that must have ended, none locked, before the way's next
/// one is ours: `VICTORY_CARD_UA_AFTER` (3).
pub(crate) fn after() -> u64 {
    static N: OnceLock<u64> = OnceLock::new();
    *N.get_or_init(|| number("VICTORY_CARD_UA_AFTER", 3))
}

/// The biggest buffer the pool takes: `VICTORY_CARD_UA_MOST` in KiB (1024).
pub(crate) fn most() -> u64 {
    static N: OnceLock<u64> = OnceLock::new();
    *N.get_or_init(|| number("VICTORY_CARD_UA_MOST", 1024) << 10)
}

/// Whether the launcher is to patch the allocation and the free (and the
/// buffer creation's hooks of `crate::port_classes`, which say the way).
pub fn wanted() -> bool {
    mode() != 0
}

fn checking() -> bool {
    mode() == 2
}

/// Why a buffer is not ours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Refusal {
    /// No unordered access: shaders cannot write it.
    NotUnordered = 0,
    /// A row of the table names its place read back or dynamic.
    Row = 1,
    /// The title locked a buffer made this way.
    Locked = 2,
    /// Fewer than [`after`] buffers of the way have ended.
    NotYet = 3,
    /// Bigger than [`most`], or none.
    Size = 4,
    /// The pool has no room.
    Full = 5,
    /// The creation's beginning was not told on this thread, or no pool.
    NotTold = 6,
}

const REFUSALS: usize = 7;
const REFUSAL_NAMES: [&str; REFUSALS] =
    ["no unordered access", "a row names it read back or dynamic", "the title locked one made this way", "too few of its way ended yet", "size", "pool full", "creation not told or no pool"];

/// Whether a buffer of `bytes` bytes with the usage word `usage`, made the
/// way `way` says, is ours. Pure.
pub(crate) fn decide(usage: u16, bytes: u64, way: Option<&WaySoFar>, after: u64, most: u64) -> Result<(), Refusal> {
    if usage & UNORDERED == 0 {
        return Err(Refusal::NotUnordered);
    }
    let Some(way) = way else {
        return Err(Refusal::NotTold);
    };
    if matches!(way.class, Class::ReadBack | Class::Dynamic) {
        return Err(Refusal::Row);
    }
    // Memory the title asked for write-combined: its processor reads there
    // are slow on the console too, so card memory it maps costs it what the
    // title planned for, locked or not.
    if !way.write_combined {
        if way.locks != 0 {
            return Err(Refusal::Locked);
        }
        if !way.known || way.ended < after {
            return Err(Refusal::NotYet);
        }
    }
    if bytes == 0 || bytes > most {
        return Err(Refusal::Size);
    }
    Ok(())
}

/// The pool's bookkeeping: free ranges by offset (joined), and the buffers
/// given, by offset, with their lengths. Pure.
#[derive(Debug)]
pub(crate) struct Pool {
    free: BTreeMap<u64, u64>,
    given: HashMap<u64, u64>,
    pub(crate) used: u64,
}

impl Pool {
    pub(crate) fn new(len: u64) -> Pool {
        Pool { free: BTreeMap::from([(0, len)]), given: HashMap::new(), used: 0 }
    }

    /// The offset of `bytes` (rounded up to [`ALIGN`]) of free room, the
    /// first that fits; `None` if none does.
    pub(crate) fn take(&mut self, bytes: u64) -> Option<u64> {
        let len = bytes.max(1).next_multiple_of(ALIGN);
        let (&at, &room) = self.free.iter().find(|&(_, &room)| room >= len)?;
        self.free.remove(&at);
        if room > len {
            self.free.insert(at + len, room - len);
        }
        self.given.insert(at, len);
        self.used += len;
        Some(at)
    }

    /// The buffer given at `at` comes back; its length, or `None` if no
    /// buffer was given there.
    pub(crate) fn give(&mut self, at: u64) -> Option<u64> {
        let len = self.given.remove(&at)?;
        self.used -= len;
        let (mut start, mut end) = (at, at + len);
        if let Some((&before, &n)) = self.free.range(..start).next_back()
            && before + n == start
        {
            self.free.remove(&before);
            start = before;
        }
        if let Some(&n) = self.free.get(&end) {
            self.free.remove(&end);
            end += n;
        }
        self.free.insert(start, end - start);
        Some(len)
    }

    pub(crate) fn holds(&self, at: u64) -> bool {
        self.given.contains_key(&at)
    }
}

/// The pool's memory: heap, buffer, where the processor maps it, and the
/// copy in place that stands for it.
struct Made {
    _heap: ID3D12Heap,
    _buffer: ID3D12Resource,
    mapped: usize,
    len: u64,
    shadow: Arc<Shadow>,
}

// SAFETY: the interfaces are free-threaded; nothing else is shared.
unsafe impl Send for Made {}
// SAFETY: as above.
unsafe impl Sync for Made {}

static MADE: OnceLock<Option<Made>> = OnceLock::new();
static POOL: Mutex<Option<Pool>> = Mutex::new(None);
/// The pool's range as the title addresses it, `[lo, hi)`: read by the
/// free's thunk (`hi == 0`: nothing is ours). `lo` is written first.
#[repr(C, align(16))]
pub(crate) struct Cell(pub(crate) [AtomicU64; 2]);
static RANGE: Cell = Cell([AtomicU64::new(0), AtomicU64::new(0)]);
/// The copy's number (`Shadow::id`), 0 before it is made.
static SHADOW_ID: AtomicU64 = AtomicU64::new(0);
static HOOKED: AtomicBool = AtomicBool::new(false);

/// The pool, made at the first buffer that is to be ours (the device is there
/// by then); `None` if it cannot be.
fn made() -> Option<&'static Made> {
    MADE.get_or_init(|| {
        let made = make(pool_bytes());
        match &made {
            Some(m) => {
                *POOL.lock().unwrap_or_else(|e| e.into_inner()) = Some(Pool::new(m.len));
                RANGE.0[0].store(m.mapped as u64, Relaxed);
                RANGE.0[1].store(m.mapped as u64 + m.len, Relaxed);
                SHADOW_ID.store(m.shadow.id(), Relaxed);
                tracing::warn!(
                    at = format_args!("{:#x}", m.mapped),
                    mb = m.len >> 20,
                    after = after(),
                    most_kb = most() >> 10,
                    "card UA buffers (VICTORY_CARD_UA): the pool lies in card memory the processor maps; unordered-access buffers of ways the title never locked, whose earlier buffers ended, are made in it"
                );
                if checking() {
                    close_all(m);
                }
            }
            None => tracing::warn!("card UA buffers (VICTORY_CARD_UA): no pool in card memory the processor maps could be made (no resizable BAR, or refused); every buffer is the title's as before"),
        }
        made
    })
    .as_ref()
}

fn make(bytes: u64) -> Option<Made> {
    let host = crate::host::host()?;
    if !host.mapped_card_memory() {
        return None;
    }
    let device = &host.device;
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: bytes,
        Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_GPU_UPLOAD, ..Default::default() },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    if let Err(e) = unsafe { device.CreateHeap(&desc, &mut heap) } {
        tracing::warn!(error = %e, bytes, "card UA buffers: no heap");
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
        tracing::warn!(error = %e, bytes, "card UA buffers: no buffer");
        return None;
    }
    let buffer = buffer?;
    let mut data = std::ptr::null_mut();
    // SAFETY: a live buffer in a heap the processor maps; never unmapped.
    if unsafe { buffer.Map(0, None, Some(&mut data)) }.is_err() || data.is_null() {
        tracing::warn!(bytes, "card UA buffers: the pool could not be mapped");
        return None;
    }
    let mapped = data as usize;
    crate::host::name(&buffer, || format!("card UA pool {mapped:#x}+{bytes:#x}, ours"));
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    let placed = crate::inplace::Placed { buffer: buffer.clone(), heap: heap.clone(), gpu, bias: 0 };
    let shadow = Arc::new(Shadow::owned(placed, mapped as u64, bytes));
    Some(Made { _heap: heap, _buffer: buffer, mapped, len: bytes, shadow })
}

/// Since the last line: buffers made in the pool and their bytes; given back
/// and their bytes; the title's locks of pool buffers; shader writes declared
/// on the pool (each one a landing before) and their bytes; refusals by
/// reason; buffers asked about.
static MADE_N: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static GIVEN_BACK: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static LOCKS: AtomicU64 = AtomicU64::new(0);
static WRITES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static REFUSED: [AtomicU64; REFUSALS] = [const { AtomicU64::new(0) }; REFUSALS];
static ASKED: AtomicU64 = AtomicU64::new(0);
/// Since the last line: of those made, by the write-combined rule.
static MADE_WC: AtomicU64 = AtomicU64::new(0);
/// Since the start: frees of pool memory that was not a buffer's start.
static STRAY_FREES: AtomicU64 = AtomicU64::new(0);

/// The registers the loader's stub keeps (`victory_loader::buffer_hook::KEPT`).
const RSI: usize = 5;
const RBP: usize = 6;
const R8: usize = 11;
const RDX: usize = 12;
const RAX: usize = 14;

/// Where the hooks are, for `victory_loader::card_ua::apply`: the allocation,
/// the free, and the range cell.
pub fn hook_addresses() -> [usize; 3] {
    [allocating as *const () as usize, freeing as *const () as usize, RANGE.0.as_ptr() as usize]
}

/// Told by the launcher: whether both places tell the layer.
pub fn hooked(done: bool) {
    HOOKED.store(done, Relaxed);
    if wanted() && !done {
        tracing::warn!("card UA buffers (VICTORY_CARD_UA): not working, the title's allocation and free were not patched");
    }
}

/// The creation's allocation (title+0x6dce2): `rsi` the object, `ebp` its
/// usage word, `r8d` the bytes. Writes the memory into the kept `rax`, or 0
/// for the title's allocator.
pub extern "system" fn allocating(kept: *const [usize; 15], _stack: usize) {
    if kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack; the stub
    // puts them back from there.
    let kept = unsafe { &mut *(kept as *mut [usize; 15]) };
    kept[RAX] = 0;
    if !HOOKED.load(Relaxed) {
        return;
    }
    ASKED.fetch_add(1, Relaxed);
    let (object, usage, bytes) = (kept[RSI], kept[RBP] as u16, (kept[R8] & 0xffff_ffff) as u64);
    let way = (usage & UNORDERED != 0).then(|| crate::port_classes::way_so_far(object)).flatten();
    if let Err(why) = decide(usage, bytes, way.as_ref(), after(), most()) {
        REFUSED[why as usize].fetch_add(1, Relaxed);
        return;
    }
    let Some(m) = made() else {
        REFUSED[Refusal::NotTold as usize].fetch_add(1, Relaxed);
        return;
    };
    let offset = POOL.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|p| p.take(bytes));
    let Some(offset) = offset else {
        REFUSED[Refusal::Full as usize].fetch_add(1, Relaxed);
        return;
    };
    MADE_N[0].fetch_add(1, Relaxed);
    MADE_N[1].fetch_add(bytes, Relaxed);
    if way.is_some_and(|w| w.write_combined) {
        MADE_WC.fetch_add(1, Relaxed);
    }
    kept[RAX] = m.mapped + offset as usize;
}

/// A buffer's room, given back to the pool when dropped: after the
/// submissions sent before its free have run (`host::retire_after_submissions`).
struct Returning(u64);

impl Drop for Returning {
    fn drop(&mut self) {
        if let Some(pool) = POOL.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
            && let Some(len) = pool.give(self.0)
        {
            GIVEN_BACK[0].fetch_add(1, Relaxed);
            GIVEN_BACK[1].fetch_add(len, Relaxed);
        }
    }
}

/// The title frees memory in the pool (title+0x1086b0, `rdx`; the thunk
/// calls this only inside the range).
pub extern "system" fn freeing(kept: *const [usize; 15], _stack: usize) {
    if kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers.
    let at = unsafe { (*kept)[RDX] } as u64;
    let lo = RANGE.0[0].load(Relaxed);
    let offset = at - lo;
    let held = POOL.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|p| p.holds(offset));
    if !held {
        if STRAY_FREES.fetch_add(1, Relaxed) < 4 {
            tracing::warn!(at = format_args!("{at:#x}"), "card UA buffers: the title frees pool memory that is no buffer's start; left as it is");
        }
        return;
    }
    crate::host::retire_after_submissions(Returning(offset));
}

/// Whether `[address, address + len)` lies in the pool.
#[inline]
fn inside(address: u64, len: u64) -> bool {
    let hi = RANGE.0[1].load(Relaxed);
    hi != 0 && address >= RANGE.0[0].load(Relaxed) && address.saturating_add(len.max(1)) <= hi
}

/// The copy for `[address, address + len)` if it lies in the pool: the pool
/// in place. `None` leaves the caller to do what it did.
#[inline]
pub(crate) fn lookup(address: u64, len: u64) -> Option<Arc<Shadow>> {
    if !inside(address, len) {
        return None;
    }
    MADE.get().and_then(Option::as_ref).map(|m| m.shadow.clone())
}

/// Whether the copy numbered `id` is the pool's.
#[inline]
pub(crate) fn is_pool(id: u64) -> bool {
    let ours = SHADOW_ID.load(Relaxed);
    ours != 0 && ours == id
}

/// Shaders of a list are declared to write `len` bytes of the copy numbered
/// `id`: counted if it is the pool (each was landed before).
#[inline]
pub(crate) fn shader_wrote(id: u64, len: u64) {
    if is_pool(id) {
        WRITES[0].fetch_add(1, Relaxed);
        WRITES[1].fetch_add(len, Relaxed);
    }
}

/// The title locked `len` bytes at `at` (its own lock): counted, and said the
/// first times, if it is pool memory (its processor then reads card memory
/// through the bus; the way is never ours again, [`decide`]).
pub(crate) fn locked(at: usize, len: usize) {
    if !inside(at as u64, len as u64) {
        return;
    }
    static SAID: AtomicU64 = AtomicU64::new(0);
    LOCKS.fetch_add(1, Relaxed);
    if SAID.fetch_add(1, Relaxed) < 8 {
        // The way's name is the diagnostics build's (`port_classes::way_at` is there only).
        #[cfg(feature = "diagnostics")]
        let way = crate::port_classes::way_at(at as u64).map(|w| w.0);
        #[cfg(not(feature = "diagnostics"))]
        let way: Option<String> = None;
        tracing::warn!(
            buffer = format_args!("{at:#x}+{len:#x}"),
            way = ?way,
            "card UA buffers: the title locks a buffer of the pool (its processor reads card memory through the bus; no more buffers of its way go to the pool)"
        );
    }
}

/// The check's blocks of the pool opened in this frame.
static OPENED: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// Whether the check could protect the pool.
static GUARDING: AtomicBool = AtomicBool::new(false);
/// Since the last line: the check's faults; by instruction since the start.
static FAULTS: AtomicU64 = AtomicU64::new(0);
static BY_SITE: Mutex<Option<HashMap<usize, u64>>> = Mutex::new(None);

fn protect(at: usize, len: usize, open: bool) -> bool {
    use windows_sys::Win32::System::Memory::{PAGE_NOACCESS, PAGE_READWRITE, VirtualProtect};
    let mut old = 0;
    // SAFETY: memory of our own mapping.
    unsafe { VirtualProtect(at as *const _, len, if open { PAGE_READWRITE } else { PAGE_NOACCESS }, &mut old) != 0 }
}

fn close_all(m: &Made) {
    let done = protect(m.mapped, m.len as usize, false);
    GUARDING.store(done, Relaxed);
    if !done {
        tracing::warn!(
            error = std::io::Error::last_os_error().raw_os_error(),
            "card UA buffers (VICTORY_CARD_UA=check): Windows will not change the protection of the pool's mapping; only the title's locks are counted as touches"
        );
    }
}

/// The check: an access to the pool faulted at `information[1]` by the
/// instruction at `instruction`. Counted, and its block opened for the rest
/// of the frame. Whether it was the pool's.
pub(crate) fn fault(code: i32, parameters: u32, information: &[usize], instruction: usize) -> bool {
    const ACCESS_VIOLATION: i32 = 0xC000_0005_u32 as i32;
    if !GUARDING.load(Relaxed) || code != ACCESS_VIOLATION || parameters < 2 {
        return false;
    }
    let at = information[1];
    if !inside(at as u64, 1) {
        return false;
    }
    let lo = RANGE.0[0].load(Relaxed) as usize;
    let block = lo + (at - lo) / BLOCK * BLOCK;
    let hi = RANGE.0[1].load(Relaxed) as usize;
    let len = BLOCK.min(hi - block);
    if !protect(block, len, true) {
        return false;
    }
    OPENED.lock().unwrap_or_else(|e| e.into_inner()).push(block);
    FAULTS.fetch_add(1, Relaxed);
    *BY_SITE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).entry(instruction).or_default() += 1;
    true
}

static FRAMES: AtomicUsize = AtomicUsize::new(0);
static LAST: AtomicU64 = AtomicU64::new(0);

/// The frame ends: the check closes what it opened; a line a second.
pub(crate) fn frame() {
    if !HOOKED.load(Relaxed) {
        return;
    }
    if GUARDING.load(Relaxed) {
        let opened = std::mem::take(&mut *OPENED.lock().unwrap_or_else(|e| e.into_inner()));
        let hi = RANGE.0[1].load(Relaxed) as usize;
        for block in opened {
            protect(block, BLOCK.min(hi - block), false);
        }
    }
    let frames = FRAMES.fetch_add(1, Relaxed) + 1;
    let now = crate::host::now_ms();
    let last = LAST.load(Relaxed);
    if now < last + 1000 || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    FRAMES.store(0, Relaxed);
    say(frames.max(1) as f64);
}

fn say(n: f64) {
    let per = |a: &AtomicU64| a.swap(0, Relaxed) as f64 / n;
    let refused: Vec<String> = REFUSED.iter().zip(REFUSAL_NAMES).map(|(r, name)| format!("{name} {:.1}", per(r))).collect();
    let used = POOL.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or(0, |p| p.used);
    let sites = if checking() {
        let by = BY_SITE.lock().unwrap_or_else(|e| e.into_inner());
        let mut all: Vec<(usize, u64)> = by.as_ref().map(|m| m.iter().map(|(&k, &v)| (k, v)).collect()).unwrap_or_default();
        all.sort_by_key(|&(_, v)| std::cmp::Reverse(v));
        all.iter().take(6).map(|&(ip, v)| format!("{}={v}", crate::cardonly::name_of(ip))).collect::<Vec<_>>().join(", ")
    } else {
        String::new()
    };
    tracing::info!(
        made = format_args!("{:.1}", per(&MADE_N[0])),
        made_kb = format_args!("{:.1}", per(&MADE_N[1]) / 1024.0),
        made_write_combined = format_args!("{:.1}", per(&MADE_WC)),
        given_back = format_args!("{:.1}", per(&GIVEN_BACK[0])),
        given_back_kb = format_args!("{:.1}", per(&GIVEN_BACK[1]) / 1024.0),
        pool_used_kb = used >> 10,
        shader_writes = format_args!("{:.1}", per(&WRITES[0])),
        shader_writes_kb = format_args!("{:.1}", per(&WRITES[1]) / 1024.0),
        touches_locks = format_args!("{:.2}", per(&LOCKS)),
        touches_check = if checking() { format!("{:.2}", per(&FAULTS)) } else { "-".into() },
        check_guarding = GUARDING.load(Relaxed),
        asked = format_args!("{:.1}", per(&ASKED)),
        refused = refused.join(", "),
        stray_frees = STRAY_FREES.load(Relaxed),
        touch_sites = sites,
        "card UA buffers a frame (VICTORY_CARD_UA): made in the pool, given back, shader writes declared on them (each landed before), touches by the processor (must be 0)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port_classes::Made as Way;

    fn way(ended: u64, locks: u64, class: Class) -> WaySoFar {
        WaySoFar { made: Way::default(), known: true, ended, locks, class, write_combined: false }
    }

    #[test]
    fn the_decision_reads_only_what_the_title_says() {
        let ok = way(3, 0, Class::Unknown);
        assert_eq!(decide(0x88, 4096, Some(&ok), 3, 1 << 20), Ok(()));
        assert_eq!(decide(0x08, 4096, Some(&ok), 3, 1 << 20), Err(Refusal::NotUnordered));
        assert_eq!(decide(0x80, 4096, None, 3, 1 << 20), Err(Refusal::NotTold));
        assert_eq!(decide(0x80, 4096, Some(&way(3, 0, Class::ReadBack)), 3, 1 << 20), Err(Refusal::Row));
        assert_eq!(decide(0x80, 4096, Some(&way(3, 0, Class::Dynamic)), 3, 1 << 20), Err(Refusal::Row));
        assert_eq!(decide(0x80, 4096, Some(&way(9, 1, Class::Unknown)), 3, 1 << 20), Err(Refusal::Locked));
        assert_eq!(decide(0x80, 4096, Some(&way(2, 0, Class::Unknown)), 3, 1 << 20), Err(Refusal::NotYet));
        let new = WaySoFar { known: false, ..ok };
        assert_eq!(decide(0x80, 4096, Some(&new), 0, 1 << 20), Err(Refusal::NotYet), "a way never seen is not ours");
        assert_eq!(decide(0x80, (1 << 20) + 1, Some(&ok), 3, 1 << 20), Err(Refusal::Size));
        assert_eq!(decide(0x80, 0, Some(&ok), 3, 1 << 20), Err(Refusal::Size));
        // A card-only row is no bar: shaders write it and the processor does not read it.
        assert_eq!(decide(0x88, 64, Some(&way(3, 0, Class::CardOnly)), 3, 1 << 20), Ok(()));
        // Write-combined memory (the title's own PAGE_WRITECOMBINE): ours from its second
        // buffer on, locked or not; still never a read-back row, nor too big.
        let wc = WaySoFar { write_combined: true, ..way(0, 2, Class::Unknown) };
        assert_eq!(decide(0x80, 4096, Some(&wc), 3, 1 << 20), Ok(()));
        assert_eq!(decide(0x80, 4096, Some(&WaySoFar { class: Class::ReadBack, ..wc }), 3, 1 << 20), Err(Refusal::Row));
        assert_eq!(decide(0x80, 2 << 20, Some(&wc), 3, 1 << 20), Err(Refusal::Size));
    }

    #[test]
    fn the_pool_gives_aligned_room_and_joins_what_comes_back() {
        let mut p = Pool::new(4096);
        let a = p.take(10).unwrap();
        let b = p.take(300).unwrap();
        let c = p.take(256).unwrap();
        assert_eq!((a, b, c), (0, 256, 768));
        assert_eq!(p.used, 256 + 512 + 256);
        assert_eq!(p.take(4096), None, "no room");
        assert_eq!(p.give(b), Some(512));
        assert_eq!(p.give(b), None, "given back once");
        assert_eq!(p.give(5), None, "not a buffer's start");
        assert_eq!(p.take(512), Some(256), "the hole is used again");
        assert_eq!(p.give(256), Some(512));
        assert_eq!(p.give(a), Some(256));
        assert_eq!(p.give(c), Some(256));
        assert_eq!(p.used, 0);
        assert_eq!(p.free.len(), 1, "all joined");
        assert_eq!(p.take(4096), Some(0));
    }

    #[test]
    fn the_switch_reads() {
        assert_eq!(mode_of(""), 0);
        assert_eq!(mode_of("0"), 0);
        assert_eq!(mode_of("1"), 1);
        assert_eq!(mode_of("CHECK"), if cfg!(feature = "diagnostics") { 2 } else { 1 });
    }

    #[test]
    fn nothing_is_inside_before_the_pool() {
        assert!(lookup(0x1234, 16).is_none());
        assert!(!is_pool(0));
    }
}
