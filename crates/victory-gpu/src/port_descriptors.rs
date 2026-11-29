//! Renderer port #2: the title's writes of descriptor records into its
//! shader-visible heap say which slots they wrote, and the per-frame look at
//! every changed heap page goes (`VICTORY_PORT_DESCRIPTORS=1`, off by
//! default; read in [`on`]).
//!
//! What the title does (game_scarlett_master.exe; `victory-loader`'s
//! `descriptor_sites` has the code): its placed shader-visible view heap is
//! the memory of its frame allocator (image +0x4d9f400), which hands out the
//! draws' and dispatches' descriptor tables and much else (constants, list
//! nodes). The tables are filled one 32-byte record at a time by six stores
//! in two functions (+0x4d9efd0, +0x4eec8e0); views made by our calls
//! (`Create*View`, `CopyDescriptors*`) are mirrored where they are made
//! (`descriptor::mirror`). What the layer did before: the write watch's
//! changed 64 KiB pages of the heap, every slot on them read and compared
//! with the one last seen (~290 pages, ~600,000 slots, 15-16 ms a frame of
//! the heap-sync thread, 5-7 of it asking the watch, run port1-3).
//!
//! What is done here: the six stores are patched (`descriptor_sites`) to set
//! a byte per slot and per 128 slots in maps of ours ([`MARKS`]), and our own
//! mirroring marks too; `descriptor::sync_heaps` takes the marked slots
//! ([`take`]) in place of the changed pages, and compares and makes only
//! those, as before.
//!
//! Correctness first, the fallback: once a frame a few of the pages the
//! write watch says were written ([`check_budget`], every
//! [`check_every`] frames asked) are looked at whole, as before; a slot found
//! with a new view record that no mark told of is made (so it is right from
//! then on) and counted, with the place in the title's code that last
//! faulted on its 64 KiB block when the guards saw one ([`faulted`]): a writer
//! the patches miss shows in the log. Records that are not views (the
//! allocator's other data) are made as before and counted apart.
//!
//! Assumption: a slot whose view record the title overwrote with other data
//! (not a view) and no mark told of keeps showing its old view on the host
//! until the fallback looks at its page; nothing reads such a slot as a
//! descriptor (the title wrote no descriptor there).

use std::sync::atomic::{AtomicPtr, AtomicU8, AtomicU64, AtomicUsize, Ordering::{AcqRel, Acquire, Relaxed, Release}};

/// Whether renderer port #2 is on.
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // Read once, here: the switch of renderer port #2.
    *ON.get_or_init(|| std::env::var("VICTORY_PORT_DESCRIPTORS").is_ok_and(|v| v.trim() == "1"))
}

/// What the patched stores read (`victory_loader::descriptor_sites`,
/// `MARKS_LEN` bytes): the heap's first byte, its length (0: none), the map
/// of slots, the map of chunks of [`CHUNK`] slots. Behind them
/// (`MARKS_SIDE_LEN`, read only by stubs made with the side store): the side
/// store of the heap's records ([`side_at`]), null if there is none.
#[repr(C)]
pub struct Marks {
    start: AtomicU64,
    len: AtomicU64,
    slots: AtomicPtr<AtomicU8>,
    chunks: AtomicPtr<AtomicU8>,
    side: AtomicPtr<u8>,
}

const _: () = assert!(size_of::<Marks>() == 40);

pub static MARKS: Marks = Marks {
    start: AtomicU64::new(0),
    len: AtomicU64::new(0),
    slots: AtomicPtr::new(std::ptr::null_mut()),
    chunks: AtomicPtr::new(std::ptr::null_mut()),
    side: AtomicPtr::new(std::ptr::null_mut()),
};

/// Whether the heap's records are kept in a side store too: the title's
/// graphics reservation is to lie on card memory the processor maps
/// (`VICTORY_OWN_BUFFER_REDIRECT=1`), where a record read back costs a
/// microsecond and more. The launcher asks the same before it makes the
/// stubs (`descriptor_sites::apply_with`).
pub fn side_wanted() -> bool {
    on() && crate::ownbuf::redirect_mapped()
}

/// The side store's bytes for `[at, at + n)` of the marked heap, if it has
/// one and they lie in it.
///
/// What it holds: every record one of the title's patched stores wrote (the
/// stub puts the 32 bytes at the slot's offset, after the heap's), every
/// record our device's calls wrote ([`side_put`], [`side_copied`]), the
/// bytes of the title's `memcpy`/`memmove` into the heap and of the layer's
/// copies of title memory into it. What it does not hold: what any other
/// code of the title's stores into the heap (the frame allocator's other
/// data, and writers of records nobody has found yet). Zero where nothing
/// of the above wrote (assumed equal to the heap's fresh memory; the
/// readers' compare says, `crate::ownbuf::records`).
#[inline]
pub(crate) fn side_at(at: u64, n: u64) -> Option<*mut u8> {
    let len = MARKS.len.load(Acquire);
    let off = at.wrapping_sub(MARKS.start.load(Relaxed));
    if off >= len || n > len - off {
        return None;
    }
    let side = MARKS.side.load(Relaxed);
    // SAFETY: the side store holds the heap's length (and is never freed).
    (!side.is_null()).then(|| unsafe { side.add(off as usize) })
}

/// Since the last line: records our calls put into the side store, bytes
/// copies put into it.
static SIDE_FED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// What [`SIDE_FED`] counted since it was last asked.
pub(crate) fn side_fed() -> [u64; 2] {
    [0, 1].map(|i| SIDE_FED[i].swap(0, Relaxed))
}

/// Our own call wrote `bytes` at `handle` (a record's words): into the side
/// store too.
#[inline]
pub(crate) fn side_put(handle: u64, bytes: &[u8]) {
    if let Some(side) = side_at(handle, bytes.len() as u64) {
        // SAFETY: inside the side store (`side_at`).
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), side, bytes.len()) };
        SIDE_FED[0].fetch_add(1, Relaxed);
    }
}

/// Whether the side store forgets the slots of a pool block when the title
/// takes the block (`VICTORY_OWN_BUFFER_REDIRECT_FORGET`, on with the side
/// store; `0`: off).
///
/// Why (measured, run 23, `re_notes/ownbuffer.md` section 31): the pool part
/// of the view heap is the title's frame allocator's memory. A block that
/// held tables is taken again and filled with other data by stores nothing
/// here sees; the side store then kept the old records, and the pass over
/// the heap's slots made views of them (about 3,000 slots a frame) where the
/// heap itself held no record. The block's take is the one moment its memory
/// is given out again (read: the allocator only moves forward inside a block,
/// and title+0x5c280, which picks the block, is called by the two takes
/// alone), so the side store's part for the block is zeroed there: no record,
/// as the heap's other data reads.
pub fn forget_wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| side_wanted() && std::env::var("VICTORY_OWN_BUFFER_REDIRECT_FORGET").ok().is_none_or(|v| v.trim() != "0"))
}

/// The hook of both places of `victory_loader::own_buffer::BLOCK_TAKEN`.
pub fn block_taken_hook() -> usize {
    block_taken as *const () as usize
}

/// Told by the launcher: whether both takes tell.
pub fn forget_hooked(done: bool) {
    FORGET_HOOKED.store(done, Relaxed);
    if done {
        tracing::info!("own buffer redirect: the side store forgets a pool block's slots when the title takes the block (both takes tell; VICTORY_OWN_BUFFER_REDIRECT_FORGET)");
    } else {
        tracing::warn!("own buffer redirect: the pool blocks' takes do NOT tell: the side store keeps the records of blocks taken again, as in run 23");
    }
}

static FORGET_HOOKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Since the last line: blocks forgotten, their bytes, the nanoseconds;
/// takes left alone (no size, or not all in the side store).
static FORGOT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// [`FORGOT`], taken, and whether the takes tell.
pub(crate) fn forgot() -> ([u64; 4], bool) {
    ([0, 1, 2, 3].map(|i| FORGOT[i].swap(0, Relaxed)), FORGET_HOOKED.load(Relaxed))
}

/// The stub's kept registers at the place: `rax` the taken block's base,
/// `r15` the pool's block size (`mov r15d, [title+0x75df1cc]` just before).
extern "system" fn block_taken(kept: *const [usize; 15], _stack: usize) {
    // SAFETY: the stub's kept registers.
    let (base, size) = unsafe { ((*kept)[14] as u64, (*kept)[0] as u64) };
    forget(base, size);
}

/// The side store holds no record in `[base, base + size)` from here on.
/// `false` (and nothing done) if that is not all inside it.
pub(crate) fn forget(base: u64, size: u64) -> bool {
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let side = if size == 0 { None } else { side_at(base, size) };
    let Some(side) = side else {
        FORGOT[3].fetch_add(1, Relaxed);
        return false;
    };
    let began = std::time::Instant::now();
    // SAFETY: inside the side store (`side_at`), which holds bytes only.
    unsafe { std::ptr::write_bytes(side, 0, size as usize) };
    // (A table of the second filler in the block: what our device noted of
    // its slots is gone with the side store's records.)
    crate::bindholders::forgotten(base, size);
    FORGOT[0].fetch_add(1, Relaxed);
    FORGOT[1].fetch_add(size, Relaxed);
    FORGOT[2].fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
    if !SAID.swap(true, Relaxed) {
        tracing::info!(base = format_args!("{base:#x}"), size = format_args!("{size:#x}"), "own buffer redirect: the first pool block taken, its slots forgotten in the side store (the block size is the title's, read at the take)");
    }
    true
}

/// `n` bytes were copied from `src` to `dst` (after the copy): what of the
/// destination lies in the marked heap is put into the side store too. The
/// bytes are taken from `src`, or, where `src` itself lies in the heap's part
/// on the mapping, from the side store (reading them there is what the side
/// store is for).
///
/// # Safety
/// `src` is readable for `n` bytes (the copy just read it).
#[inline]
pub(crate) unsafe fn side_copied(dst: u64, src: *const u8, n: usize) {
    // SAFETY: by the caller.
    unsafe { side_copied_as(dst, src, src as u64, n) }
}

/// [`side_copied`] where the bytes copied are at `bytes` (a copy the caller
/// holds of what lay at the title address `src`).
///
/// # Safety
/// `bytes` is readable for `n` bytes.
#[inline]
pub(crate) unsafe fn side_copied_as(dst: u64, bytes: *const u8, src: u64, n: usize) {
    let side = MARKS.side.load(Relaxed);
    let len = MARKS.len.load(Acquire);
    if side.is_null() || len == 0 {
        return;
    }
    let start = MARKS.start.load(Relaxed);
    let (lo, hi) = (dst.max(start), dst.saturating_add(n as u64).min(start + len));
    if lo >= hi {
        return;
    }
    let (from, m) = (src + (lo - dst), (hi - lo) as usize);
    let in_heap = from >= start && from + m as u64 <= start + len;
    // SAFETY: both ranges inside the side store, or the bytes the copy read.
    unsafe {
        let source =
            if in_heap && crate::ownbuf::redirect_in_mapping(from as usize) { side.add((from - start) as usize).cast_const() } else { bytes.add((lo - dst) as usize) };
        std::ptr::copy(source, side.add((lo - start) as usize), m);
    }
    SIDE_FED[1].fetch_add(m as u64, Relaxed);
}

/// Slots a byte of the map of chunks stands for (4 KiB of records).
const CHUNK: usize = 128;

/// Where the stores' cells are, for `descriptor_sites::apply`.
pub fn marks_address() -> usize {
    std::ptr::from_ref(&MARKS) as usize
}

/// The title's image (base, size) and how many of its stores were patched.
static IMAGE: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

/// Told by the launcher: `patched` of the title's record stores in the image
/// at `base` (`size` bytes) mark their slots.
pub fn hooked(base: usize, size: usize, patched: usize) {
    IMAGE[0].store(base, Relaxed);
    IMAGE[1].store(size, Relaxed);
    IMAGE[2].store(patched, Relaxed);
}

/// Whether [`take`] stands for the heap's changed pages: the switch is on and
/// the stores were patched.
fn working() -> bool {
    on() && IMAGE[2].load(Relaxed) > 0
}

/// The heap whose slots are marked: its slots, and the places in the title's
/// code that last faulted on each of its 64 KiB blocks.
struct Adopted {
    start: u64,
    count: usize,
    slots: &'static [AtomicU8],
    chunks: &'static [AtomicU8],
    writers: &'static [AtomicUsize],
}

static ADOPTED: std::sync::RwLock<Option<Adopted>> = std::sync::RwLock::new(None);

/// A placed shader-visible view heap of `count` records at `start`: the
/// first such is the one whose slots are marked. Whether it is.
pub(crate) fn adopt(start: u64, count: u32) -> bool {
    working() && adopt_now(start, count)
}

fn adopt_now(start: u64, count: u32) -> bool {
    let mut adopted = ADOPTED.write().unwrap_or_else(|e| e.into_inner());
    if adopted.is_some() {
        tracing::info!(start = format_args!("{start:#x}"), count, "renderer port 2: another placed view heap, looked at by its pages as before");
        return false;
    }
    let count = count as usize;
    let leak = |n: usize| -> &'static [AtomicU8] { Box::leak((0..n).map(|_| AtomicU8::new(0)).collect()) };
    // (Never freed: a store of the title's may be marking while the heap
    // goes; a few MB at most.)
    let slots = leak(count);
    let chunks = leak(count.div_ceil(CHUNK));
    let writers: &'static [AtomicUsize] = Box::leak((0..(count * 32).div_ceil(1 << 16)).map(|_| AtomicUsize::new(0)).collect());
    MARKS.slots.store(slots.as_ptr().cast_mut(), Release);
    MARKS.chunks.store(chunks.as_ptr().cast_mut(), Release);
    // The side store (never freed, as the maps; a record's 32 bytes more, for
    // a store at the heap's last bytes).
    if side_wanted() {
        let side: &'static mut [u8] = Box::leak(vec![0u8; count * 32 + 32].into_boxed_slice());
        MARKS.side.store(side.as_mut_ptr(), Release);
        tracing::warn!(
            start = format_args!("{start:#x}"),
            mb = (count * 32) >> 20,
            "renderer port 2: the view heap's records are kept in a side store too (the title's patched stores, our device's calls, copies into the heap); who reads it is VICTORY_OWN_BUFFER_REDIRECT_RECORDS's"
        );
    }
    MARKS.start.store(start, Release);
    // Last: a store that sees a length sees the rest.
    MARKS.len.store(count as u64 * 32, Release);
    *adopted = Some(Adopted { start, count, slots, chunks, writers });
    tracing::info!(
        start = format_args!("{start:#x}"),
        count,
        stores = IMAGE[2].load(Relaxed),
        "renderer port 2: the title's view heap's slots are told by its record stores and our calls, not looked for on its pages (VICTORY_PORT_DESCRIPTORS)"
    );
    true
}

/// The heap at `start` goes: nothing more is marked for it.
pub(crate) fn let_go(start: u64) {
    let mut adopted = ADOPTED.write().unwrap_or_else(|e| e.into_inner());
    if adopted.as_ref().is_some_and(|a| a.start == start) {
        MARKS.len.store(0, Release);
        *adopted = None;
        tracing::info!(start = format_args!("{start:#x}"), "renderer port 2: the marked view heap went");
    }
}

/// The heap whose slots are marked, once there is one: its first byte and
/// its length in bytes.
pub(crate) fn marked_heap() -> Option<(u64, u64)> {
    let len = MARKS.len.load(Acquire);
    (len != 0).then(|| (MARKS.start.load(Relaxed), len))
}

/// Whether the heap at `start` is the one whose slots are marked.
pub(crate) fn adopted(start: u64) -> bool {
    ADOPTED.read().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|a| a.start == start)
}

/// Marks the slot at `handle` (a record our own calls wrote), if it is in the
/// marked heap.
#[inline]
pub(crate) fn mark(handle: u64) {
    let len = MARKS.len.load(Acquire);
    if len == 0 {
        return;
    }
    let at = handle.wrapping_sub(MARKS.start.load(Relaxed));
    if at >= len {
        return;
    }
    let slot = (at / 32) as usize;
    // SAFETY: the maps are leaked, as long as the length says.
    unsafe {
        (*MARKS.slots.load(Relaxed).add(slot)).store(1, Release);
        (*MARKS.chunks.load(Relaxed).add(slot / CHUNK)).store(1, Release);
    }
    MARKED_BY_US.fetch_add(1, Relaxed);
}

/// The `n` slots from `handle` on are not to be looked at by the heaps' sync:
/// their marks are cleared (`crate::bindholders`: a table kept as a run).
/// A store that marks one of them later marks it again.
pub(crate) fn unmark(handle: u64, n: u32) {
    let len = MARKS.len.load(Acquire);
    let at = handle.wrapping_sub(MARKS.start.load(Relaxed));
    if len == 0 || at >= len || at % 32 != 0 {
        return;
    }
    let first = (at / 32) as usize;
    let last = (first + n as usize).min((len / 32) as usize);
    // SAFETY: the maps are leaked, as long as the length says.
    unsafe {
        let slots = MARKS.slots.load(Relaxed);
        for slot in first..last {
            (*slots.add(slot)).store(0, Release);
        }
    }
}

/// Whether slot `index`'s mark is set (told, not yet taken).
fn marked(a: &Adopted, index: u32) -> bool {
    a.slots.get(index as usize).is_some_and(|s| s.load(Acquire) != 0)
}

/// The marked slots of the heap at `start`, each mark cleared, as runs of
/// slots `(first, count)`; `None` if it is not the marked heap.
pub(crate) fn take(start: u64) -> Option<Vec<(u32, u32)>> {
    let began = std::time::Instant::now();
    let adopted = ADOPTED.read().unwrap_or_else(|e| e.into_inner());
    let a = adopted.as_ref().filter(|a| a.start == start)?;
    let mut runs: Vec<(u32, u32)> = Vec::new();
    let mut n = 0u64;
    for (c, chunk) in a.chunks.iter().enumerate() {
        if chunk.load(Relaxed) == 0 {
            continue;
        }
        // Cleared before its slots are read: a mark set meanwhile sets it again.
        chunk.swap(0, AcqRel);
        let first = c * CHUNK;
        for (i, slot) in a.slots[first..(first + CHUNK).min(a.count)].iter().enumerate() {
            if slot.load(Relaxed) == 0 || slot.swap(0, AcqRel) == 0 {
                continue;
            }
            let index = (first + i) as u32;
            n += 1;
            match runs.last_mut() {
                Some((at, len)) if *at + *len == index => *len += 1,
                _ => runs.push((index, 1)),
            }
        }
    }
    TAKEN[0].fetch_add(n, Relaxed);
    TAKEN[1].fetch_add(1, Relaxed);
    TAKEN[2].fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
    Some(runs)
}

/// A write fault of the title's at `at` (from its instruction at `rip`),
/// if in the marked heap: who wrote its block last, for [`missed`].
pub(crate) fn faulted(at: usize, rip: usize) {
    if MARKS.len.load(Relaxed) == 0 {
        return;
    }
    let Ok(adopted) = ADOPTED.try_read() else { return };
    if let Some(a) = adopted.as_ref() {
        let off = (at as u64).wrapping_sub(a.start);
        if let Some(w) = a.writers.get((off >> 16) as usize) {
            w.store(rip, Relaxed);
        }
    }
}

/// Frames between askings of the write watch for the fallback
/// (`VICTORY_PORT_DESCRIPTORS_EVERY=<frames>`, 8 if not given).
fn check_every() -> u64 {
    static N: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("VICTORY_PORT_DESCRIPTORS_EVERY").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(8u64).max(1))
}

/// Pages the fallback looks at a frame (`VICTORY_PORT_DESCRIPTORS_CHECK=<pages>`,
/// 16 if not given; 0: none).
fn check_budget() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("VICTORY_PORT_DESCRIPTORS_CHECK").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(16usize))
}

/// The fallback's pages: those the watch said were written, not looked at yet;
/// the frame it last asked in, and the frame it last looked in.
struct Fallback {
    pages: std::collections::BTreeSet<usize>,
    asked: u64,
    looked: u64,
    /// The page it goes on from (round the heap).
    next: usize,
}

static FALLBACK: std::sync::Mutex<Fallback> = std::sync::Mutex::new(Fallback { pages: std::collections::BTreeSet::new(), asked: 0, looked: 0, next: 0 });

/// Whether to ask the write watch of the marked heap this frame.
pub(crate) fn ask_due(frame: u64) -> bool {
    let mut f = FALLBACK.lock().unwrap_or_else(|e| e.into_inner());
    if check_budget() == 0 || f.asked != 0 && frame < f.asked + check_every() {
        return false;
    }
    f.asked = frame.max(1);
    true
}

/// What the watch said was written (byte ranges), for later.
pub(crate) fn asked(ranges: &[(usize, usize)]) {
    let mut f = FALLBACK.lock().unwrap_or_else(|e| e.into_inner());
    for &(from, to) in ranges {
        let mut page = from & !(crate::watch::PAGE - 1);
        while page < to {
            f.pages.insert(page);
            page += crate::watch::PAGE;
        }
    }
}

/// The pages to look at whole this frame (once a frame; none after).
pub(crate) fn to_check(frame: u64) -> Vec<usize> {
    let mut f = FALLBACK.lock().unwrap_or_else(|e| e.into_inner());
    if f.looked == frame {
        return Vec::new();
    }
    f.looked = frame;
    let mut out = Vec::new();
    while out.len() < check_budget() {
        let from = f.next;
        let Some(&page) = f.pages.range(from..).next().or_else(|| f.pages.iter().next()) else {
            break;
        };
        f.pages.remove(&page);
        f.next = page + crate::watch::PAGE;
        out.push(page);
    }
    CHECKED[0].fetch_add(out.len() as u64, Relaxed);
    out
}

/// The fallback found slot `index` (at `handle`) with a new record: a view
/// record that no mark told of is counted and said.
pub(crate) fn missed(index: u32, handle: u64, view: bool, tabled: bool) {
    if !view {
        CHECKED[2].fetch_add(1, Relaxed);
        return;
    }
    if tabled {
        // A draw read it through a table lately: the draw makes it anyway.
        CHECKED[5].fetch_add(1, Relaxed);
    }
    let adopted = ADOPTED.read().unwrap_or_else(|e| e.into_inner());
    let Some(a) = adopted.as_ref() else { return };
    if marked(a, index) {
        // Told, not taken yet.
        CHECKED[3].fetch_add(1, Relaxed);
        return;
    }
    let n = CHECKED[1].fetch_add(1, Relaxed);
    MISSED_ALL.fetch_add(1, Relaxed);
    // (No table that reads the slot is bound as filled or written until it is
    // written again: `crate::tablesrest`.)
    crate::tablesrest::slot_missed(index);
    let rip = a.writers.get(((handle - a.start) >> 16) as usize).map_or(0, |w| w.load(Relaxed));
    let (base, size) = (IMAGE[0].load(Relaxed), IMAGE[1].load(Relaxed));
    let writer = if rip >= base && rip < base + size { format!("title+{:#x}", rip - base) } else if rip != 0 { format!("{rip:#x} (not the title's)") } else { "not known (no fault on its block)".into() };
    {
        let mut by = WRITERS.lock().unwrap_or_else(|e| e.into_inner());
        *by.entry(writer.clone()).or_default() += 1;
    }
    if n < 20 || n.is_power_of_two() {
        tracing::warn!(
            slot = index,
            handle = format_args!("{handle:#x}"),
            %writer,
            "renderer port 2: a view record in the title's heap that no store told of (found by the fallback; made now)"
        );
    }
}

/// The runtime's own `memcpy` and `memmove` ([`import`]).
static REAL: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

/// Since the last line: the title's copies into the marked heap, records they marked.
static COPIES: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// What the title's import of `name` (bound to `address`) is bound to: with
/// the switch, its `memcpy` and `memmove` mark the view records they copy
/// into the heap (the fallback of run port2-2 found ~250 view records a
/// frame on 16 pages that the six stores had not told of, the last writers
/// of their blocks the runtime's `memcpy` among them).
pub fn import(name: &str, address: usize) -> usize {
    let (which, ours) = match name {
        "memcpy" => (0, copy as *const () as usize),
        "memmove" => (1, shift as *const () as usize),
        _ => return address,
    };
    if !on() {
        return address;
    }
    REAL[which].store(address, Relaxed);
    ours
}

type Copy = unsafe extern "system-unwind" fn(*mut u8, *const u8, usize) -> *mut u8;

unsafe extern "system-unwind" fn copy(to: *mut u8, from: *const u8, n: usize) -> *mut u8 {
    // SAFETY: the title's copy, by the function it asked for.
    unsafe { copied(to, from, n, REAL[0].load(Relaxed)) }
}

unsafe extern "system-unwind" fn shift(to: *mut u8, from: *const u8, n: usize) -> *mut u8 {
    // SAFETY: as above.
    unsafe { copied(to, from, n, REAL[1].load(Relaxed)) }
}

/// # Safety
/// `real` copies as `memcpy` does; the rest are the title's.
#[inline]
unsafe fn copied(to: *mut u8, from: *const u8, n: usize, real: usize) -> *mut u8 {
    // SAFETY: the host's function, noted by `import` before the title ran.
    let real: Copy = unsafe { std::mem::transmute(real) };
    // What shaders wrote and the layer left on the card comes back first
    // (`crate::landread`; two loads when nothing is left).
    #[cfg(windows)]
    crate::landread::title_copies(from as usize, n);
    // Out of the heap form's buffers in card memory (`crate::uaheap`): with
    // streaming loads; counted, and with its check compared with the landings.
    // SAFETY: by the caller.
    #[cfg(windows)]
    let done = unsafe { crate::uaheap::copy_out(to, from, n) };
    #[cfg(not(windows))]
    let done = false;
    // SAFETY: by the caller.
    let out = if done { to } else { unsafe { real(to, from, n) } };
    let len = MARKS.len.load(Acquire);
    if len != 0 && n >= 4 {
        let start = MARKS.start.load(Relaxed);
        let (lo, hi) = ((to as u64).max(start), (to as u64 + n as u64).min(start + len));
        if lo < hi {
            COPIES[0].fetch_add(1, Relaxed);
            // (The side store gets the bytes, and the words are looked at
            // there: not read back out of the heap.)
            // SAFETY: the copy just read `from`.
            unsafe { side_copied(to as u64, from, n) };
            let side = MARKS.side.load(Relaxed);
            // Outside the pool (the view heap's slots below the frame
            // allocator's ring, `crate::tablesfill::pool_first_slot`): every
            // slot the copy touches, whatever it holds now. A copy that
            // writes part of a record (not its first word) or turns a record
            // into something else changes what the slot shows too; such
            // copies are few there (the pool is where the title's constants
            // are copied), and the heaps' sync compares and makes only what
            // changed. In the pool, as before: slots whose first word the
            // copy wrote and is a view's.
            let pool = crate::tablesfill::pool_first_slot().map_or(u64::MAX, |p| start + u64::from(p) * 32);
            if lo < pool {
                let below = hi.min(pool);
                let (first, last) = ((lo - start) / 32, (below - 1 - start) / 32);
                for slot in first..=last {
                    mark_slot(slot as usize);
                }
                COPIES[2].fetch_add(last - first + 1, Relaxed);
                #[cfg(feature = "diagnostics")]
                copier(to as u64, n);
            }
            // Each slot whose first word now lies in the copy and is a view's.
            let mut slot = (lo.max(pool).min(hi) - start).div_ceil(32);
            let mut marked = 0;
            while start + slot * 32 + 4 <= hi {
                let at = if side.is_null() { start + slot * 32 } else { side as u64 + slot * 32 };
                // SAFETY: just written by the copy, inside the heap (or the
                // same bytes in the side store).
                if unsafe { (at as *const u32).read_unaligned() } == crate::descriptor::VIEW_TAG {
                    mark_slot(slot as usize);
                    marked += 1;
                }
                slot += 1;
            }
            COPIES[1].fetch_add(marked, Relaxed);
        }
    }
    out
}

/// Who copies into the view heap outside the pool, by the title's caller of
/// the copy (`VICTORY_PORT_DESCRIPTORS_COPIERS=1`, diagnostics builds, read
/// once): calls and bytes, since the start, named at the port's line. The
/// fallback names only the last writer that faulted on a block, and a block
/// that faulted once is open to every writer after it: this names the copies
/// themselves, by call.
#[cfg(feature = "diagnostics")]
fn copier(to: u64, n: usize) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| crate::switch::on("VICTORY_PORT_DESCRIPTORS_COPIERS")) {
        return;
    }
    let _ = to;
    let [caller] = crate::callers::outside::<1>();
    let mut by = COPIERS.lock().unwrap_or_else(|e| e.into_inner());
    let e = by.entry(caller).or_default();
    e.0 += 1;
    e.1 += n as u64;
}

#[cfg(feature = "diagnostics")]
static COPIERS: std::sync::Mutex<std::collections::BTreeMap<usize, (u64, u64)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// The copiers of [`copier`], most calls first (diagnostics).
#[cfg(feature = "diagnostics")]
pub(crate) fn copiers_text() -> Option<String> {
    let by = COPIERS.lock().unwrap_or_else(|e| e.into_inner());
    if by.is_empty() {
        return None;
    }
    let mut all: Vec<(usize, (u64, u64))> = by.iter().map(|(&k, &v)| (k, v)).collect();
    all.sort_unstable_by(|a, b| b.1.0.cmp(&a.1.0));
    Some(all.iter().take(12).map(|(at, (calls, bytes))| format!("{} {calls} calls {bytes} bytes", crate::callers::name(*at))).collect::<Vec<_>>().join("; "))
}

/// Marks slot `slot` of the marked heap (in it: checked by the caller).
#[inline]
fn mark_slot(slot: usize) {
    // SAFETY: the maps are leaked, as long as the length says.
    unsafe {
        (*MARKS.slots.load(Relaxed).add(slot)).store(1, Release);
        (*MARKS.chunks.load(Relaxed).add(slot / CHUNK)).store(1, Release);
    }
}

/// Our own calls' marks since the last line.
static MARKED_BY_US: AtomicU64 = AtomicU64::new(0);
/// Since the last line: slots taken, takings, nanoseconds taking.
static TAKEN: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// Since the last line, of the fallback: pages looked at whole, view records
/// no mark told of, other records changed (not views), view records told and
/// not taken yet; nanoseconds.
/// and of the view records no mark told of, those of draws' tables.
pub(crate) static CHECKED: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
/// Since the start: view records the fallback found that no mark told of.
static MISSED_ALL: AtomicU64 = AtomicU64::new(0);
/// Since the start: the missed records by the place that last faulted on their block.
static WRITERS: std::sync::Mutex<std::collections::BTreeMap<String, u64>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
/// Since the start: slots taken, of them marked by our calls; pages checked.
static ALL: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// With the frame line: what port #2 did per frame over `frames`.
pub(crate) fn line(frames: f64) {
    if !on() {
        return;
    }
    let [taken, takings, ns] = [0, 1, 2].map(|i| TAKEN[i].swap(0, Relaxed));
    let ours = MARKED_BY_US.swap(0, Relaxed);
    let [pages, missed, other, pending, check_ns, tabled] = [0, 1, 2, 3, 4, 5].map(|i| CHECKED[i].swap(0, Relaxed));
    let copies = [0, 1].map(|i| COPIES[i].swap(0, Relaxed));
    ALL[0].fetch_add(taken, Relaxed);
    ALL[1].fetch_add(ours, Relaxed);
    ALL[2].fetch_add(pages, Relaxed);
    if !working() {
        tracing::info!("renderer port 2 (VICTORY_PORT_DESCRIPTORS=1): not working, no store of the title's was patched");
        return;
    }
    let writers = {
        let by = WRITERS.lock().unwrap_or_else(|e| e.into_inner());
        let mut v: Vec<(&String, &u64)> = by.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        v.iter().take(6).map(|(w, n)| format!("{w} {n}")).collect::<Vec<_>>().join(", ")
    };
    tracing::info!(
        "renderer port 2 (VICTORY_PORT_DESCRIPTORS=1) per frame: {:.0} slots told (of them {:.0} marked by our calls, the rest by the title's {} patched stores) in {:.1} takings, {:.3} ms taking; \
         of the title's memcpy/memmove calls into the heap {:.0}, {:.0} records they marked; fallback: {:.1} pages looked at whole, {:.2} view records no store told of ({:.2} of them of draws' tables), {:.0} other records changed, {:.1} told and not taken yet, {:.2} ms; \
         since the start: {} slots told ({} by our calls), {} pages looked at, {} view records missed; their writers: {}",
        taken as f64 / frames,
        ours as f64 / frames,
        IMAGE[2].load(Relaxed),
        takings as f64 / frames,
        ns as f64 / 1e6 / frames,
        copies[0] as f64 / frames,
        copies[1] as f64 / frames,
        pages as f64 / frames,
        missed as f64 / frames,
        tabled as f64 / frames,
        other as f64 / frames,
        pending as f64 / frames,
        check_ns as f64 / 1e6 / frames,
        ALL[0].load(Relaxed),
        ALL[1].load(Relaxed),
        ALL[2].load(Relaxed),
        MISSED_ALL.load(Relaxed),
        if writers.is_empty() { "none".into() } else { writers }
    );
    let outside = COPIES[2].swap(0, Relaxed);
    #[cfg(feature = "diagnostics")]
    let copiers = copiers_text();
    #[cfg(not(feature = "diagnostics"))]
    let copiers: Option<String> = None;
    if outside > 0 || copiers.is_some() {
        tracing::info!(
            "renderer port 2 per frame: {:.0} slots outside the pool marked because the title's memcpy/memmove wrote any of their bytes (not only a view's first word); \
             the fallback's writers are the last to fault on a block, which a fault leaves open to all writers after it; copies into the heap outside the pool by the title's caller since the start: {}",
            outside as f64 / frames,
            copiers.unwrap_or_else(|| "not counted (VICTORY_PORT_DESCRIPTORS_COPIERS=1, diagnostics)".into()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_layout_is_what_the_stores_read() {
        assert_eq!(size_of::<Marks>(), victory_loader_marks_len().1);
        assert_eq!(std::mem::offset_of!(Marks, start), 0);
        assert_eq!(std::mem::offset_of!(Marks, len), 8);
        assert_eq!(std::mem::offset_of!(Marks, slots), 16);
        assert_eq!(std::mem::offset_of!(Marks, chunks), 24);
        assert_eq!(std::mem::offset_of!(Marks, side), victory_loader_marks_len().0);
    }

    /// `victory_loader::descriptor_sites::MARKS_LEN` and `MARKS_SIDE_LEN` (no
    /// dependency on the loader).
    fn victory_loader_marks_len() -> (usize, usize) {
        (32, 40)
    }

    /// Slots marked as the stores mark them, and by our calls, come out once
    /// each, as runs; outside the heap nothing is marked.
    #[test]
    fn marked_slots_are_taken_once_as_runs() {
        let start = 0x1000_0000u64;
        assert!(adopt_now(start, 1000));
        assert!(adopted(start) && !adopted(start + 32));
        let store = |slot: usize| {
            let a = ADOPTED.read().unwrap();
            let a = a.as_ref().unwrap();
            a.slots[slot].store(1, Release);
            a.chunks[slot / CHUNK].store(1, Release);
        };
        store(5);
        mark(start + 6 * 32 + 7);
        mark(start + 300 * 32);
        store(999);
        mark(start - 32);
        mark(start + 1000 * 32);
        assert_eq!(take(start).unwrap(), [(5, 2), (300, 1), (999, 1)]);
        assert_eq!(take(start).unwrap(), []);
        assert!(take(start + 32).is_none());
        let_go(start);
        mark(start + 5 * 32);
        assert!(take(start).is_none());
        assert_eq!(MARKS.len.load(Relaxed), 0);
    }
}
