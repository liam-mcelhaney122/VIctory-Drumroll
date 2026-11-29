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

#[path = "ownbuf/redirect.rs"]
mod redirect;

#[path = "ownbuf/records.rs"]
mod records;
#[path = "ownbuf/twin.rs"]
mod twin;
#[path = "ownbuf/account.rs"]
pub(crate) mod account;

pub(crate) use records::{Run as RecordsRun, copy_source as records_copy_source, from_side as records_from_side, run as records_run, run_check as records_run_check, words as record_words};
pub use redirect::Reserved;
pub(crate) use redirect::{Bus, bus_begin, bus_end, redirected, watched_len};

/// `VICTORY_OWN_BUFFER_REDIRECT=1` (with the owned buffer): the reservation
/// is to lie on `B`'s mapping in card memory.
pub fn redirect_mapped() -> bool {
    redirect::mode() == 1
}

/// What becomes of a refresh the heap pass found for a list
/// (`HostList::take_coming`).
pub(crate) enum Coming {
    /// A refresh step, as ever (no redirect, or not the buffer's memory).
    Refresh,
    /// Nothing: the copy is `B`, which the title writes itself.
    Nothing,
    /// [`card_refresh`] at the submission: a copy beside `B`.
    Card,
}

/// Since the last line: refreshes of the heap pass left out for `B`; copies
/// beside `B` given their bytes from `B` on the card, and the bytes; copies
/// read whole out of the mapping all the same, and the bytes.
static BESIDE_B: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// The heap pass asks for `[from, to)` of `copy` to be current for a list.
///
/// The pass's refreshes do not go through `Shadow::refresh`, where `B` is
/// left out and a copy beside it is taken from `B` on the card
/// ([`from_owned`]). With the title's buffer on `B`'s mapping they would
/// read the mapping whole on the processor (no write watch answers there):
/// 5.6 MB and 203 ms a frame in run 22, six copies of views off their
/// elements at the top of the fifth placeholder (`crate::shadow::exact`).
pub(crate) fn coming(copy: &Arc<Shadow>, from: u64, to: u64) -> Coming {
    if !redirected() || from >= to {
        return Coming::Refresh;
    }
    if is_owned(copy.id()) {
        BESIDE_B[0].fetch_add(1, Relaxed);
        return Coming::Nothing;
    }
    if !inside(from, to - from) || copy.offset_in(from).is_none() {
        return Coming::Refresh;
    }
    Coming::Card
}

/// At a submission, in the order of its steps: `[from, to)` of `copy`, a
/// copy beside `B` over the buffer's memory, gets its bytes from `B` on the
/// card, in the list of ours that runs ahead of the submission's lists (the
/// fills' list, [`card_fill`]). Nothing is read on the processor. What the
/// card copies is what `B` holds when it runs the copy, as a draw that named
/// `B` there would read it.
pub(crate) fn card_refresh(copy: &Arc<Shadow>, from: u64, to: u64) {
    let Some(o) = OWNED.get() else { return };
    let n = (to - from).min(copy.left(from)).min(o.extent.end.saturating_sub(from));
    if n == 0 {
        return;
    }
    let mut guard = state();
    let Some(st) = guard.as_mut() else { return };
    st.fills.push((Some(copy.buffer.clone()), copy.offset(from), from - o.extent.start, n));
    drop(guard);
    BESIDE_B[1].fetch_add(1, Relaxed);
    BESIDE_B[2].fetch_add(n, Relaxed);
    beside_named(copy, from, n, "the heap pass (views shaders pick by index): from B on the card");
}

/// `[from, to)` of `copy` is about to be copied whole out of title memory
/// that is not watched (`Shadow::update_free`): if that is the mapping, a
/// read through the bus that nothing above took away; counted and named.
pub(crate) fn whole_read(copy: &Shadow, from: usize, to: usize) {
    if !redirect::in_mapping(from) {
        return;
    }
    BESIDE_B[3].fetch_add(1, Relaxed);
    BESIDE_B[4].fetch_add((to - from) as u64, Relaxed);
    beside_named(copy, from as u64, (to - from) as u64, "a refresh step: READ WHOLE out of the mapping on the processor");
}

/// Each copy beside `B` (its start, its length, how it gets its bytes) is
/// written out once, the first 64 of them.
fn beside_named(copy: &Shadow, from: u64, n: u64, how: &'static str) {
    static NAMED: Mutex<Option<std::collections::HashSet<(u64, u64, usize)>>> = Mutex::new(None);
    let (start, len) = copy.span();
    {
        let mut named = NAMED.lock().unwrap_or_else(|e| e.into_inner());
        let named = named.get_or_insert_with(Default::default);
        if named.len() >= 64 || !named.insert((start, len, how.as_ptr() as usize)) {
            return;
        }
    }
    let part = match OWNED.get() {
        Some(o) if start >= o.extent.p5 => format!("the fifth placeholder +{:#x}", start - o.extent.p5),
        Some(o) if start >= o.extent.p4 => format!("the fourth placeholder +{:#x}", start - o.extent.p4),
        Some(o) if start >= o.extent.start => format!("the pool +{:#x}", start - o.extent.start),
        _ => "not in the buffer".to_owned(),
    };
    tracing::warn!(
        copy = format_args!("{start:#x}+{len:#x}"),
        id = copy.id(),
        part = %part,
        asked = format_args!("{from:#x}+{n:#x}"),
        how,
        thread = std::thread::current().name().unwrap_or("?"),
        "own buffer redirect: a host copy beside B over the buffer's memory"
    );
}

/// Whether a title copy at its place whose source `[src, src + len)` lies
/// on the mapping leaves the destination's title memory to the landing
/// (`VICTORY_OWN_BUFFER_REDIRECT_PLACED`, on with the redirect; `0`: off, the
/// source is read on the processor at the submission as in run 23: 24 reads,
/// 142 KB, 4.65 ms a frame there). The card has copied `B` into the
/// destination's host copy at the copy's place in the list; the bytes are
/// declared a shader's write, so they land in title memory before the title
/// is told of the submission, as any shader's do.
pub(crate) fn placed_lands(src: usize, len: usize) -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    len > 0
        && redirect::in_mapping(src)
        && redirect::in_mapping(src + len - 1)
        && *ON.get_or_init(|| std::env::var("VICTORY_OWN_BUFFER_REDIRECT_PLACED").ok().is_none_or(|v| v.trim() != "0"))
}

/// Since the last line: such copies left to the landing and their bytes;
/// those read on the processor all the same (a step of the submission reads
/// the destination on the processor) and their bytes.
static PLACED_LANDS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// One such copy of `len` bytes: left to the landing, or not.
pub(crate) fn placed_counted(len: usize, lands: bool) {
    let k = if lands { 0 } else { 2 };
    PLACED_LANDS[k].fetch_add(1, Relaxed);
    PLACED_LANDS[k + 1].fetch_add(len as u64, Relaxed);
}

/// For the frame-rate line (with the redirect's).
fn beside_log(frames: f64) {
    let f = frames.max(1e-9);
    let v: Vec<u64> = BESIDE_B.iter().map(|c| c.swap(0, Relaxed)).collect();
    let p: Vec<u64> = PLACED_LANDS.iter().map(|c| c.swap(0, Relaxed)).collect();
    tracing::info!(
        "own buffer redirect, title copies at their place out of the mapping per frame (VICTORY_OWN_BUFFER_REDIRECT_PLACED): {:.1} left to the landing, {:.1} KB (nothing read on the processor);          {:.1} read on the processor all the same (a step of the submission reads the destination), {:.1} KB",
        p[0] as f64 / f,
        p[1] as f64 / 1024.0 / f,
        p[2] as f64 / f,
        p[3] as f64 / 1024.0 / f,
    );
    tracing::info!(
        "own buffer redirect, copies beside B per frame: {:.1} refreshes of the heap pass left out (B itself); {:.1} copies given their bytes from B on the card, {:.1} KB (nothing read on the processor);          {:.1} refreshes READ WHOLE out of the mapping, {:.1} KB (each copy is named once above)",
        v[0] as f64 / f,
        v[1] as f64 / f,
        v[2] as f64 / 1024.0 / f,
        v[3] as f64 / f,
        v[4] as f64 / 1024.0 / f,
    );
}

/// `VICTORY_OWN_BUFFER_REDIRECT` (`1`, or `high`): the title's graphics
/// reservation is moved ([`redirect`]).
pub fn redirect_wanted() -> bool {
    redirect::mode() != 0
}

/// The hook of the routine that makes the buffer, for
/// `victory_loader::own_buffer::apply` with `MAKE`.
pub fn making_hook() -> usize {
    redirect::making as *const () as usize
}

/// Told by the launcher: whether that routine tells its sizes.
pub fn redirect_hooked(done: bool) {
    redirect::hooked(done);
}

/// Whether the title's allocator routines that read bookkeeping in the
/// buffer are to count their calls (`VICTORY_OWN_BUFFER_ALLOC_COUNT=1`, with
/// the reservation on a mapping).
pub fn alloc_counts_wanted() -> bool {
    redirect::mode() == 1 && crate::switch::on("VICTORY_OWN_BUFFER_ALLOC_COUNT")
}

/// Their hooks, in the order of `victory_loader::own_buffer::ALLOC_READERS`.
pub fn alloc_reader_hooks() -> [usize; 5] {
    redirect::alloc_reader_hooks()
}

/// Told by the launcher: which of them are in place.
pub fn alloc_readers_hooked(placed: &[bool]) {
    redirect::alloc_readers_hooked(placed);
}

/// Whether the title's record arrays are to be answered with ordinary
/// memory beside the fifth part (`VICTORY_OWN_BUFFER_TWIN=1`, or named in
/// `VICTORY_AB`; with the reservation on a mapping).
pub fn twin_wanted() -> bool {
    twin::wanted()
}

/// Their hooks, in the order of `victory_loader::own_buffer::RECORDS_MADE`.
pub fn twin_hooks() -> [usize; 3] {
    twin::hooks()
}

/// Told by the launcher: whether the three places are patched.
pub fn twin_hooked(done: bool) {
    twin::hooked(done);
}

/// For `xmem`: the title asks for a reservation of `size` bytes at an
/// address of the layer's choice.
pub fn redirect_reservation(size: usize) -> Option<Reserved> {
    redirect::reservation(size)
}

/// For `xmem`: the reservation asked for with [`Reserved::High`] lies at
/// `base`.
pub fn redirect_reserved_high(base: usize, size: usize) {
    redirect::reserved_high(base, size);
}

/// For `crate::descriptor`: the title's graphics reservation where the
/// redirect moved it (start, end; zeros: nothing is moved).
#[inline]
pub(crate) fn redirect_moved() -> (usize, usize) {
    redirect::moved()
}

/// For `crate::chainsample`: the part of the moved reservation holding `at`
/// (0 to 3; atomics only, no lock).
#[cfg(feature = "diagnostics")]
#[inline]
pub(crate) fn redirect_part(at: usize) -> Option<usize> {
    redirect::part(at)
}

/// For `xmem`: whether `at` lies in the mapping the title's buffer is.
pub fn redirect_in_mapping(at: usize) -> bool {
    redirect::in_mapping(at)
}

/// For `xmem`: where the mapping starts (0: nothing lies on one).
pub fn redirect_low_end() -> usize {
    redirect::low_end()
}

/// The reservation's first two parts, which are ordinary memory ahead of the
/// mapping: `[start, end)`; `None`: nothing lies on a mapping
/// (`crate::constplace` counts what lies there).
pub(crate) fn redirect_low() -> Option<(usize, usize)> {
    let end = redirect::low_end();
    (end != 0).then(|| (redirect::low_start(), end))
}

/// For `xmem`: a call of the title's on memory of the mapping was answered
/// as done (0 `VirtualFree`, 1 `VirtualProtect`, 2 `XMemMapPhysicalPages`).
pub fn redirect_answered(which: usize, at: usize, len: usize, kind: u32) {
    redirect::answered(which, at, len, kind);
}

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
        let asked = std::env::var("VICTORY_OWN_BUFFER_CHECK").is_ok_and(|v| matches!(v.trim(), "1" | "reads"));
        if asked && !cfg!(feature = "diagnostics") {
            tracing::warn!("own buffer: VICTORY_OWN_BUFFER_CHECK needs a build with diagnostics; not checked");
        }
        asked && cfg!(feature = "diagnostics")
    })
}

/// Whether the check's census runs too (`VICTORY_OWN_BUFFER_CHECK=1`): the
/// write watch over the whole buffer, asked at each submission and present.
/// `VICTORY_OWN_BUFFER_CHECK=reads` is the tripwire alone (what the submitted
/// lists read against the mirror): no watch, no guard on the title's writes,
/// so the frame is not slowed by faults.
fn census() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| check() && std::env::var("VICTORY_OWN_BUFFER_CHECK").is_ok_and(|v| v.trim() == "1"))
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
pub fn heap_writer_hook() -> usize {
    heap_writer as *const () as usize
}

/// Whether the material heap's four writers are to be patched: the switch is
/// set, or named among those that change while the title runs.
pub fn heap_hooks_wanted() -> bool {
    const NAME: &str = "VICTORY_OWN_BUFFER_HEAP_HOOKS";
    on() && (crate::switch::on(NAME) || std::env::var("VICTORY_AB").is_ok_and(|v| v.contains(NAME)))
}

/// Told by the launcher: how many of the heap's four writers tell the layer.
pub fn heap_hooked(placed: usize) {
    HEAP_HOOKED.store(placed == 4, Relaxed);
    tracing::info!(placed, "own buffer: the material heap's writers tell the layer (all four are needed)");
}

/// All four writers of the material heap are patched.
static HEAP_HOOKED: AtomicBool = AtomicBool::new(false);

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
#[cfg(test)]
pub(crate) fn plausible(pool: u64, pool_size: u64, p4: u64, p4_size: u64, p5: u64, p5_size: u64) -> Option<Extent> {
    plausible_below(pool, pool_size, p4, p4_size, p5, p5_size, 1 << 32)
}

/// [`plausible`] with the address it ends below at the latest given (the
/// reservation moved, `VICTORY_OWN_BUFFER_REDIRECT`: anywhere a processor's
/// pointer reaches).
pub(crate) fn plausible_below(pool: u64, pool_size: u64, p4: u64, p4_size: u64, p5: u64, p5_size: u64, top: u64) -> Option<Extent> {
    const K64: u64 = 64 << 10;
    let parts = [pool, pool_size, p4, p4_size, p5, p5_size];
    let end = p5.checked_add(p5_size)?;
    let fits = parts.iter().all(|&v| v != 0 && v % K64 == 0)
        && pool.checked_add(pool_size) == Some(p4)
        && p4.checked_add(p4_size) == Some(p5)
        && end <= top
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
    let top = if redirect::mode() == 0 { 1 << 32 } else { 1 << 47 };
    plausible_below(word(g.pool_base), word(g.pool_size), word(g.p4_base), word(g.p4_size), word(g.p5_base), word(g.p5_size), top)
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
    /// Where the processor writes `B`, if it lies in card memory it maps
    /// ([`mapped_wanted`]); 0: it does not.
    mapped: usize,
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
/// Where the fifth placeholder starts in it.
static P5_START: AtomicU64 = AtomicU64::new(0);
/// Since the last line: asks with a length that lie across the pool's end or
/// the fifth placeholder's start; the longest such ask since the start.
static ACROSS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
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
    // (The reservation moved onto `B`'s mapping: the buffer is known from the
    // reservation's sizes, before the title has set a global.)
    let extent = match redirect::extent() {
        Some(extent) => extent,
        None => {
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
            extent
        }
    };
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
    // (The title's memory of the buffer is `B`'s mapping: no mirror.)
    let moved = redirected();
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(State::new(if moved { 0 } else { extent.len() as usize }));
    OWNED_ID.store(owned.shadow.id(), Relaxed);
    let _ = OWNED.set(owned);
    let o = OWNED.get()?;
    // The span first: a write-back of the title's that comes while the whole
    // buffer is compared just below is then taken as one of the buffer's and
    // told behind that compare (it waits for the lock). Set behind it, such a
    // write-back counted as one outside the buffer and was lost: the identity
    // matrices and the set-up's other ranges, 2.9 KB that never went up
    // (measured, run `ownbuf-8-heap`, the look).
    MADE_AT.store(crate::host::coarse_ms(), Relaxed);
    POOL_END.store(extent.p4, Relaxed);
    P5_START.store(extent.p5, Relaxed);
    SPAN[0].store(extent.start, Relaxed);
    SPAN[1].store(extent.end, Relaxed);
    if moved {
        tracing::warn!(
            start = format_args!("{:#x}", extent.start),
            bytes = extent.len(),
            pool = extent.p4 - extent.start,
            p4 = extent.p5 - extent.p4,
            p5 = extent.end - extent.p5,
            "own buffer (VICTORY_OWN_BUFFER_REDIRECT): the title's graphics buffer is B's mapping in card memory: the title writes B itself; no mirror, no telling, no compare"
        );
        return Some(o);
    }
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
    // Made ahead, with the title's reservation put on its mapping
    // (`VICTORY_OWN_BUFFER_REDIRECT`): that one, or none.
    match redirect::take(extent.start, bytes) {
        Ok(Some(premade)) => return Some(owned_of(premade.made, extent)),
        Ok(None) => {}
        Err(()) => return None,
    }
    // In card memory the processor maps, if asked for and there
    // ([`mapped_wanted`]); else, and if that is refused, in the card's own.
    let made = mapped_wanted().then(|| make_as(device, extent, bytes, true)).flatten();
    let was_refused = mapped_wanted() && made.is_none();
    if was_refused {
        tracing::warn!("own buffer: VICTORY_OWN_BUFFER_MAPPED asked for, but no buffer in card memory the processor maps could be made; the buffer lies in the card's own memory");
    }
    made.or_else(|| make_as(device, extent, bytes, false))
}

/// Whether `B` is to lie in card memory the processor maps
/// (`VICTORY_OWN_BUFFER_MAPPED=1`, read once, when `B` is made; off:
/// `D3D12_HEAP_TYPE_GPU_UPLOAD`, which needs a resizable BAR and a system
/// and driver that offer it). The card reads and writes it as its own
/// memory; the processor writes it through the bus and should not read it.
/// With it a telling can write `B` itself ([`direct`]).
fn mapped_wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_OWN_BUFFER_MAPPED") && crate::host::host().is_some_and(|h| h.mapped_card_memory()))
}

/// Whether a telling writes what changed straight into `B`'s mapping
/// (`VICTORY_OWN_BUFFER_DIRECT=1`, with [`mapped_wanted`]; off: into upload
/// memory, copied into `B` on the card ahead of the next submission's lists).
///
/// No upload memory, no copy commands, no batch for them. What changes
/// beside the cost: the bytes are in `B` when they are told, not behind the
/// lists already sent to the card. That is what the console has (the
/// processor's store is the card's at once) and what the card reading the
/// title's pages in place has; the title's own rules keep it right there (a
/// pool block is not taken again before its fence, an arena's slice comes
/// round frames later).
fn direct() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_DIRECT")
}

/// Since the last line: bytes tellings wrote straight into `B`'s mapping.
static DIRECT: AtomicU64 = AtomicU64::new(0);

/// [`make`] in card memory the processor maps (`mapped`), or the card's own.
fn make_as(device: &ID3D12Device, extent: Extent, bytes: u64, mapped: bool) -> Option<Owned> {
    Some(owned_of(make_buffer(device, bytes, mapped)?, extent))
}

/// A heap of ours, a buffer of `bytes` bytes placed at its start, and where
/// the processor writes it (0: it does not map it).
pub(crate) struct Made {
    heap: ID3D12Heap,
    buffer: ID3D12Resource,
    pub(crate) mapped: usize,
}

/// `B` for the title's buffer at `extent`, of what [`make_buffer`] made.
fn owned_of(made: Made, extent: Extent) -> Owned {
    let Made { heap, buffer, mapped } = made;
    crate::host::name(&buffer, || format!("the title's graphics buffer {:#x}+{:#x}, ours", extent.start, extent.len()));
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    let placed = crate::inplace::Placed { buffer: buffer.clone(), heap, gpu, bias: 0 };
    let shadow = Arc::new(Shadow::owned(placed, extent.start, extent.len()));
    Owned { extent, buffer, shadow, mapped }
}

/// The heap and the buffer of [`make_as`], before it is known what title
/// memory it stands for.
fn make_buffer(device: &ID3D12Device, bytes: u64, mapped: bool) -> Option<Made> {
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: bytes,
        Properties: D3D12_HEAP_PROPERTIES { Type: if mapped { D3D12_HEAP_TYPE_GPU_UPLOAD } else { D3D12_HEAP_TYPE_DEFAULT }, ..Default::default() },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    if let Err(e) = unsafe { device.CreateHeap(&desc, &mut heap) } {
        tracing::warn!(error = %e, bytes, mapped, "own buffer: no heap of ours for the title's buffer");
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
        tracing::warn!(error = %e, bytes, mapped, "own buffer: no buffer of ours for the title's buffer");
        return None;
    }
    let buffer = buffer?;
    // Where the processor writes it, if it lies in memory it maps.
    let mut data = std::ptr::null_mut();
    if mapped {
        // SAFETY: a live buffer in a heap the processor maps; the mapping
        // stays for the buffer's life (it is never unmapped).
        if let Err(e) = unsafe { buffer.Map(0, None, Some(&mut data)) } {
            tracing::warn!(error = %e, bytes, "own buffer: the buffer in card memory could not be mapped");
            return None;
        }
        if data.is_null() {
            return None;
        }
        tracing::warn!(
            bytes,
            at = format_args!("{:#x}", data as usize),
            "own buffer (VICTORY_OWN_BUFFER_MAPPED): B lies in card memory the processor maps; with VICTORY_OWN_BUFFER_DIRECT a telling writes it there"
        );
    }
    Some(Made { heap, buffer, mapped: data as usize })
}

/// For card tests of what binds into `B` (`crate::rootlayout`'s raw root views): a buffer made
/// as `B` is made for `extent`, in the card's own memory or in card memory the processor maps,
/// and the copy that stands for it. It is nobody's `B`: nothing here knows of it.
#[cfg(test)]
pub(crate) fn made_for_test(device: &ID3D12Device, extent: Extent, mapped: bool) -> Option<(ID3D12Resource, Arc<Shadow>)> {
    let made = make_as(device, extent, extent.len().next_multiple_of(64 << 10), mapped)?;
    Some((made.buffer, made.shadow))
}

/// `B`'s parts, once it is made: for those that bind into it and count what
/// lies in it by part (`crate::constplace`).
pub(crate) fn extent() -> Option<Extent> {
    OWNED.get().map(|o| o.extent)
}

/// A buffer of ours in card memory the processor maps, beside `B` and made as `B` is
/// ([`make_buffer`]: its line in the log speaks of `B`), for title buffers whose memory the
/// layer answers itself (`crate::consttable`): the buffer, where the processor writes it, and
/// the card's address of its first byte. `bytes` rounded up to 64 KiB, all zero. It and its
/// heap stay for the run. `None` without a host, without card memory the processor maps, or
/// if the host refuses.
pub(crate) fn mapped_beside(bytes: u64) -> Option<(ID3D12Resource, usize, u64)> {
    let host = crate::host::host()?;
    if bytes == 0 || !host.mapped_card_memory() {
        return None;
    }
    let bytes = bytes.next_multiple_of(64 << 10);
    let made = make_buffer(&host.device, bytes, true)?;
    // SAFETY: the mapping covers the buffer (`make_buffer` mapped all of it).
    unsafe { std::ptr::write_bytes(made.mapped as *mut u8, 0, bytes as usize) };
    // SAFETY: a live buffer.
    let gpu = unsafe { made.buffer.GetGPUVirtualAddress() };
    let out = (made.buffer.clone(), made.mapped, gpu);
    // (The heap is to outlive the buffer placed in it: neither is let go.)
    std::mem::forget(made);
    Some(out)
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
        // An ask with a length (a view) that lies across the pool's end or
        // the fifth placeholder's start: one resource has to hold both sides.
        if len > 1 {
            let (p4, p5) = (POOL_END.load(Relaxed), P5_START.load(Relaxed));
            if (address < p4 && last > p4) || (address < p5 && last > p5) {
                ACROSS[0].fetch_add(1, Relaxed);
                ACROSS[1].fetch_max(len, Relaxed);
            }
        }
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
    // (The title's memory is `B`: what a list reads is there.)
    if redirected() || !(reads_told() || check()) {
        return;
    }
    // (An ask without a length, a root view's, runs to the buffer's end:
    // its first 64 KiB whatever the switch says.)
    let most = if len > 1 && reads_full() { MOST_READ_FULL } else { MOST_READ };
    let len = if len > most {
        READS_CUT.fetch_add(1, Relaxed);
        most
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

/// The most bytes of one read with a length told with
/// `VICTORY_OWN_BUFFER_READS_FULL` (a pool block is 128 KiB).
const MOST_READ_FULL: u64 = 1 << 20;

/// Whether a read with a length is told over its first 1 MiB, not its first
/// 64 KiB (`VICTORY_OWN_BUFFER_READS_FULL=1`; off: a test for the one-frame
/// stray geometry, what a list reads past 64 KiB of a view).
fn reads_full() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_READS_FULL")
}

/// Whether a telling of the title's is only noted where it is made and done
/// at the next submission, on the thread that submits, as one telling of
/// everything noted, joined (`VICTORY_OWN_BUFFER_MARKS=1`; off until a run
/// has shown its picture: each telling compares and copies where it is made,
/// as in runs `ownbuf-8-heap` to `ownbuf-10-reads-ab`).
///
/// Why: 3,300 tellings a frame each took the one lock, compared and copied
/// on the title's threads: 75 ms a frame in give-backs on its submitting
/// threads and 171 ms summed over its job threads in write-backs, most of it
/// waiting for one another (measured, run `ownbuf-9-check`). A note is a
/// push into a list of the thread's own part; the bytes are read once, when
/// a submission is about to need them, which is the title's own contract
/// (what a list reads is written when it is submitted) and never earlier
/// than the telling.
fn marks() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_MARKS")
}

/// Whether the pool is compared and sent by 64-byte lines, changed runs
/// nearer than [`pool_gap`] joined (`VICTORY_OWN_BUFFER_POOL_LINES=1`; off
/// until a run has shown its picture: by dwords, never joined, as since run
/// `ownbuf-6-dwords`).
///
/// Dwords were a test (do whole lines overwrite a shader's bytes beside a
/// processor's store?) that changed nothing in the picture, and no shader
/// writes the pool (measured, run `pools-map-2`: 0 of its blocks in 60
/// frames, `crate::pool_cpu`). They made 89,000 copies a frame of 17 bytes
/// each out of 1.5 MB (measured, run `ownbuf-9-check`), 100 ms a frame of
/// recording on the submitting thread.
fn pool_lines() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_POOL_LINES")
}

/// With [`pool_lines`]: changed runs of the pool nearer than this many bytes
/// go up as one copy (`VICTORY_OWN_BUFFER_POOL_GAP`, 256 unless set). The
/// bytes between are the processor's own, equal on both sides.
fn pool_gap() -> usize {
    static GAP: OnceLock<usize> = OnceLock::new();
    *GAP.get_or_init(|| std::env::var("VICTORY_OWN_BUFFER_POOL_GAP").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(256))
}

/// Whether the whole pool is compared at each submission, behind every other
/// telling (`VICTORY_OWN_BUFFER_POOL_WHOLE=1`; off: a test, 27 MB a
/// submission). What it sends is what the give-backs and the reads' telling
/// had not brought up by then.
fn pool_whole() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_POOL_WHOLE")
}

/// Whether a range the processor is known to have just written goes up
/// whatever the mirror holds (`VICTORY_OWN_BUFFER_FORCE=1`; off: a test):
/// the ranges the title writes back one by one right after writing them
/// (every write-back but the bulk one), and what an arena has handed out
/// since the last submission.
///
/// What it is for: a telling sends what differs from the mirror, the
/// processor's side as last told. Where a shader wrote `B` since and the
/// processor now stores the very bytes the mirror holds, the title's memory
/// does not change, nothing goes up and `B` keeps the shader's bytes; on the
/// console the store lands over them. That can happen only where both write
/// the same addresses over time: not in the pool (no shader writes it), not
/// in the material heap; in the arenas' top ends it can (arena 1's are
/// written by both, `re_notes/writers-buffer.md` 4), a slice coming round
/// again every second or third frame with much the same bytes.
///
/// Shown: this is the one-frame stray geometry. With it no stray frame in
/// 9,621 frames (one uncertain), without it 19-21 in 3,571 (runs
/// `ownbuf-18-p5-dwords-force` to `ownbuf-21-pool-reads-no-net`); it sends
/// 7.5 MB a frame in place of 3.2 and costs nothing that shows with
/// [`direct`]. A set that is to draw right has it on.
fn forced() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_FORCE")
}

/// Whether the slice an arena has just left is compared whole at the first
/// submission behind the change (`VICTORY_OWN_BUFFER_ARENAS_LEFT=1`; off: a
/// test). The title's processor moves on to the next slice while lists that
/// read the one it left are still to be submitted; what it handed out of
/// that slice after the last submission that looked is told only by the bulk
/// write-back, a job nothing waits for (the tripwire's arena 3: 1.0-1.6 KB a
/// frame read untold, run `ownbuf-10-reads-ab`).
fn arenas_left() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_ARENAS_LEFT")
}

/// Whether the material heap is told by its four writers
/// (`VICTORY_OWN_BUFFER_HEAP_HOOKS=1`; off: compared over its taken units at
/// each submission): each writer (title+0x4f966a0, +0x4f96890, +0x4f669b0,
/// +0x249a790) notes its material at its entry, and the blocks of the
/// materials noted since the submission before the last are compared at a
/// submission; a sixteenth of the heap's taken units, another one each
/// submission, is compared besides ([`Kind::HeapNet`]): what that net sends
/// is a store none of the four made.
fn heap_hooks() -> bool {
    HEAP_HOOKED.load(Relaxed) && crate::opted!("VICTORY_OWN_BUFFER_HEAP_HOOKS")
}

/// A range noted for the next submission's telling ([`marks`]); `force`: it
/// goes up whatever the mirror holds ([`forced`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) from: u64,
    pub(crate) to: u64,
    pub(crate) force: bool,
}

/// The notes, in parts by thread (the title's job threads write back 3,000
/// ranges a frame: no shared lock).
static MARKS: [Mutex<Vec<Mark>>; 16] = [const { Mutex::new(Vec::new()) }; 16];

/// A telling of the title's: noted for the next submission ([`marks`]), or
/// done here.
fn told(at: u64, len: u64, kind: Kind, force: bool) {
    if redirected() {
        return;
    }
    let to = at.saturating_add(len);
    if marks() {
        let mut noted = MARKS[part()].lock().unwrap_or_else(|e| e.into_inner());
        // (No submission for a long while: told here, the list stays short.)
        if noted.len() < 1 << 18 {
            noted.push(Mark { from: at, to, force });
            drop(noted);
            named(kind, len);
            return;
        }
    }
    tell_all(&[(at, to)], kind, force);
}

/// A telling of `kind` named `len` bytes (its compare is part of a joined
/// telling, [`Kind::Joined`]).
fn named(kind: Kind, len: u64) {
    let t = &TOLD[kind as usize];
    t[0].fetch_add(1, Relaxed);
    t[1].fetch_add(len, Relaxed);
}

/// `ranges` sorted, those that touch or overlap made one.
pub(crate) fn joined(mut ranges: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    ranges.retain(|r| r.0 < r.1);
    ranges.sort_unstable();
    let mut out: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
    for r in ranges {
        match out.last_mut() {
            Some(last) if r.0 <= last.1 => last.1 = last.1.max(r.1),
            _ => out.push(r),
        }
    }
    out
}

/// `ranges` without what `cut` covers (both as [`joined`] gives them).
pub(crate) fn without(ranges: &[(u64, u64)], cut: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mut out = Vec::with_capacity(ranges.len());
    let mut k = 0;
    for &(mut from, to) in ranges {
        while k < cut.len() && cut[k].1 <= from {
            k += 1;
        }
        let mut j = k;
        while from < to {
            match cut.get(j) {
                Some(&(a, b)) if a < to => {
                    if a > from {
                        out.push((from, a));
                    }
                    from = from.max(b);
                    j += 1;
                }
                _ => {
                    out.push((from, to));
                    break;
                }
            }
        }
    }
    out
}

/// The reads the lists of `runs` noted, taken; joined where they touch.
fn reads_of(runs: &[&crate::host::HostList], e: &Extent) -> Vec<(u64, u64)> {
    let taken: Vec<(u64, u64)> = {
        let mut reads = READS.lock().unwrap_or_else(|e| e.into_inner());
        let Some(reads) = reads.as_mut() else { return Vec::new() };
        runs.iter().filter_map(|l| reads.remove(&l.key())).flatten().collect()
    };
    let read = joined(taken.into_iter().map(|(a, n)| (a.max(e.start), a.saturating_add(n).min(e.end))).collect());
    // By the part of the buffer each stretch begins in: what the card reads.
    if !read.is_empty() {
        let parts = Parts::now(e);
        for &(from, to) in &read {
            let p = parts.of(from);
            READ_PARTS[p][0].fetch_add(1, Relaxed);
            READ_PARTS[p][1].fetch_add(to - from, Relaxed);
        }
    }
    read
}

/// The parts of the buffer, for counts by part.
const PARTS: usize = 12;
const PART_NAMES: [&str; PARTS] =
    ["pool", "arena 0", "arena 1", "arena 2", "arena 3", "arena 4", "arena 5", "material heap", "slab tail", "second slab", "rest of the fourth placeholder", "rest of the fifth"];
/// Since the last line, by part: stretches the submitted lists read, their
/// bytes.
static READ_PARTS: [[AtomicU64; 2]; PARTS] = [const { [const { AtomicU64::new(0) }; 2] }; PARTS];

/// Where the buffer's parts lie now.
struct Parts {
    extent: Extent,
    arenas: [Arena; 6],
    heap: (u64, u64),
    tail: (u64, u64),
    slabs: Vec<(u64, u64)>,
}

impl Parts {
    fn now(e: &Extent) -> Parts {
        Parts { extent: *e, arenas: arenas_now().unwrap_or_default(), heap: heap_now().unwrap_or((0, 0)), tail: tail_now().unwrap_or((0, 0)), slabs: slabs_now() }
    }

    /// The part `at` lies in (an index into [`PART_NAMES`]).
    fn of(&self, at: u64) -> usize {
        if at < self.extent.p4 {
            return 0;
        }
        if let Some(i) = self.arenas.iter().position(|a| a.holds(at)) {
            return 1 + i;
        }
        if self.heap.0 != 0 && at >= self.heap.0 && at - self.heap.0 < self.heap.1 {
            return 7;
        }
        if self.tail.0 != 0 && at >= self.tail.0 && at - self.tail.0 < self.tail.1 {
            return 8;
        }
        if self.slabs.iter().any(|&(from, to)| at >= from && at < to) {
            return 9;
        }
        if at < self.extent.p5 { 10 } else { 11 }
    }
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
    let touches = touches(src as u64, len as u64);
    let pool = (src as u64) < POOL_END.load(Relaxed);
    if touches && pool {
        // (The only caller is `HostList::root_constants_held`: a table's
        // constant buffer bound as a root view, one count for each copy.)
        POOL_ROOT[0].fetch_add(1, Relaxed);
        POOL_ROOT[1].fetch_add(len as u64, Relaxed);
        POOL_ROOT[2].fetch_add(u64::from(src % 256 == 0), Relaxed);
        POOL_ROOT[3].fetch_add(u64::from(src % 16 != 0), Relaxed);
    }
    shared && touches && (!pool || fills_card())
}

/// Since the last line: root constants' copies whose source lies in the pool
/// (asked at the recording), their bytes, those that start on 256 bytes (a
/// root constant buffer view could name them in `B` as they lie), those that
/// start off 16 bytes (the title's allocator is read to give 16).
static POOL_ROOT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Whether the fills out of the pool are done on the card from `B` too
/// (`VICTORY_OWN_BUFFER_FILLS_CARD=1`; off: on the processor from the
/// title's memory, as ever).
///
/// The fills are the constant buffers the layer binds as root views: a copy
/// of each into upload memory of the list, 690-1,900 a frame out of the pool
/// (measured, run `ownbuf-10-reads-ab`, 10th to 90th percentile of its
/// lines) of 136-381 KB a frame (measured by `VICTORY_POOL_EARLY`'s count in
/// the runs `p1-census` and `next-all` of 27 Nov; the line of this module
/// has the bytes now). Once the title writes the buffer straight into card
/// memory each of those would be read back through the bus (7 us for 256
/// bytes on this PC). On the card it is a copy from `B`, whose bytes of the
/// source are told at the submission just before the batch is recorded
/// (`take_batch`; the tripwire compares the fills' sources ahead of that:
/// `VICTORY_OWN_BUFFER_CHECK`).
fn fills_card() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_FILLS_CARD")
}

/// Whether the material heap is told by what the submitted lists read of it
/// (`VICTORY_OWN_BUFFER_HEAP_READS=1`; off: all it has handed out is compared
/// at every submission, or its four writers' notes with
/// `VICTORY_OWN_BUFFER_HEAP_HOOKS`; with both, the writers' notes are told
/// as well). With `VICTORY_AB` on and off while the title runs.
///
/// What the card reads of the heap, it reads as the source of a fill done on
/// the card from `B` (a material's constant block bound as a root view) or
/// through a view a list names; the first is told here at the fill's
/// submission ([`take_batch`]), the second by the reads' telling
/// ([`reads_told`]), and a net over a sixteenth of the heap a submission is
/// behind both for what is read another way.
///
/// Why: the compare of everything the heap has handed out was 79 MB and 21 ms
/// a frame on the submitting thread (run `ownbuf-13-mapped-direct`, the set
/// with direct tellings), and the writers' hooks, which made it 0.03 MB, miss
/// writes: stray frames were 8 in 1,000 with them against 2 in 1,000 without
/// (runs `ownbuf-13-mapped-direct` and `ownbuf-14-cost-hooks-fills`).
fn heap_reads() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_HEAP_READS")
}

/// Whether the net under the heap told by reads is left out
/// (`VICTORY_OWN_BUFFER_NO_NET=1`, with [`heap_reads`] and without the
/// hooks; off). With `VICTORY_AB` on and off while the title runs.
///
/// Why: under the hooks the net showed writes they missed. Under the reads
/// it compares a sixteenth of the heap a submission (5-8 MB and 1.1-1.5 ms a
/// frame in run `ownbuf-19-force-writes-forget`) to send bytes no list has
/// read; what a list reads is told at its submission whatever the net does.
/// Run `ownbuf-21-pool-reads-no-net`: nothing wrong in 887 frames with it.
fn no_net() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_NO_NET")
}

/// Whether the pool's blocks are not told when their list is given back
/// (`VICTORY_OWN_BUFFER_POOL_READS=1`; acts only with [`fills_card`] and
/// [`reads_told`]; off). With `VICTORY_AB` on and off while the title runs.
///
/// What the card reads of the pool it reads as the source of a fill done on
/// the card from `B` (a table's constant buffer bound as a root view), told
/// at the fill's submission, or through a view a list names, told by the
/// reads' telling over its first 64 KiB. The tables' records are read by the
/// layer's processor in the title's memory, not in `B`. The give-backs
/// named 23-24 MB a frame of the 52-54 MB the joined telling compared (run
/// `ownbuf-19-force-writes-forget`), a block of 128 KiB whole each.
///
/// Assumed: that nothing reads the pool another way (a view longer than
/// 64 KiB into it, a shader indexing it by address). **The assumption is
/// wrong**: run `ownbuf-21-pool-reads-no-net` lost walls and bodies for whole
/// shots in its phases. Kept as a test of what else reads the pool; never
/// part of a set that is to draw right.
fn pool_reads() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_POOL_READS")
}

/// Since the last line: blocks given back and not told ([`pool_reads`]).
static NOT_GIVEN: AtomicU64 = AtomicU64::new(0);

/// Since the last line: fills' sources past the pool told at their
/// submission ([`heap_reads`]), their bytes.
static FILL_SOURCES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Whether a title copy whose source lies in the buffer is done on the card
/// from `B` at its place in the list (`VICTORY_OWN_BUFFER_COPIES_CARD=1`; off:
/// its source is taken from the title's memory on the processor at the
/// submission, `crate::host::place`): 32-46 copies a frame, 250-420 KB, all
/// out of the pool (measured, run `ownbuf-8-heap`).
pub(crate) fn copies_card(src: u64, len: u64) -> bool {
    inside(src, len) && crate::opted!("VICTORY_OWN_BUFFER_COPIES_CARD") && {
        COPIES_CARD.fetch_add(1, Relaxed);
        true
    }
}

/// Since the last line: title copies out of the buffer done on the card from
/// `B` ([`copies_card`]); fills out of the pool left to the processor, their
/// bytes.
static COPIES_CARD: AtomicU64 = AtomicU64::new(0);
static POOL_FILL_BYTES: AtomicU64 = AtomicU64::new(0);

/// The window of the bus probe, in milliseconds since `B` was made
/// (`VICTORY_OWN_BUFFER_BUS_PROBE=<from>-<to>`, seconds; unset: none).
fn bus_probe_window() -> Option<(u64, u64)> {
    static WINDOW: OnceLock<Option<(u64, u64)>> = OnceLock::new();
    *WINDOW.get_or_init(|| probe_window(&std::env::var("VICTORY_OWN_BUFFER_BUS_PROBE").ok()?))
}

/// `<from>-<to>` in seconds as milliseconds, if both are numbers, neither is
/// negative and the second is the later.
fn probe_window(text: &str) -> Option<(u64, u64)> {
    let (from, to) = text.trim().split_once('-')?;
    let (from, to) = (from.trim().parse::<f64>().ok()?, to.trim().parse::<f64>().ok()?);
    (from.is_finite() && to.is_finite() && from >= 0.0 && to > from).then_some(((from * 1000.0) as u64, (to * 1000.0) as u64))
}

/// When `B` was made ([`crate::host::coarse_ms`]).
static MADE_AT: AtomicU64 = AtomicU64::new(0);
/// Since the last line: reads the probe made through `B`'s mapping, their
/// bytes, their nanoseconds, the bytes that were not what the title's
/// memory held.
static PROBE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The bus probe (`VICTORY_OWN_BUFFER_BUS_PROBE`, with a mapped `B`): the
/// layer is about to read `[src, src + len)` of the buffer from the title's
/// memory on the processor (a fill, a copy's source). Inside the window the
/// same bytes are read once more **through `B`'s mapping**, timed, compared
/// with the title's and thrown away: what that read would cost if the
/// title's memory were the mapping, with nothing of the picture depending on
/// it. (A difference is a byte `B` did not hold yet at that moment, or one a
/// shader wrote.)
pub(crate) fn bus_probe(src: usize, len: usize) {
    // (With the title's memory on the mapping the read itself is that read.)
    if redirected() {
        return;
    }
    let Some((from, to)) = bus_probe_window() else { return };
    let Some(o) = OWNED.get() else { return };
    if o.mapped == 0 || len == 0 || !inside(src as u64, len as u64) {
        return;
    }
    let now = crate::host::coarse_ms().saturating_sub(MADE_AT.load(Relaxed));
    if now < from || now >= to {
        return;
    }
    thread_local! {
        static READ: std::cell::RefCell<(Vec<u8>, Vec<u8>)> = const { std::cell::RefCell::new((Vec::new(), Vec::new())) };
    }
    let _ = READ.try_with(|read| {
        let mut read = read.borrow_mut();
        let (mapped, title) = &mut *read;
        mapped.resize(len, 0);
        title.resize(len, 0);
        let began = std::time::Instant::now();
        // SAFETY: inside `B`'s mapping, which stays mapped, into a vector of
        // ours of that length.
        unsafe { std::ptr::copy_nonoverlapping((o.mapped + (src - o.extent.start as usize)) as *const u8, mapped.as_mut_ptr(), len) };
        let took = began.elapsed().as_nanos() as u64;
        let differ = if read_title(src as u64, title) { mapped.iter().zip(title.iter()).filter(|(a, b)| a != b).count() as u64 } else { 0 };
        PROBE[0].fetch_add(1, Relaxed);
        PROBE[1].fetch_add(len as u64, Relaxed);
        PROBE[2].fetch_add(took, Relaxed);
        PROBE[3].fetch_add(differ, Relaxed);
    });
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
    let pool = (src as u64) < POOL_END.load(Relaxed);
    if pool && !(fills_card() && to.is_some()) {
        FILLS[3].fetch_add(1, Relaxed);
        POOL_FILL_BYTES.fetch_add(len as u64, Relaxed);
        bus_probe(src, len);
        return false;
    }
    let (Some((buffer, at)), Some(o)) = (to, OWNED.get()) else {
        FILLS[2].fetch_add(1, Relaxed);
        bus_probe(src, len);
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

/// `B`'s span past its pool (the fourth and fifth placeholders), once made,
/// for the read diagnostic (`VICTORY_READ_SITES=owned`); with
/// `VICTORY_OWN_BUFFER_READ_SITES_POOL=1` the pool too: which code of the
/// title's, and how much of the layer's own, reads the pool on the processor
/// (what would read card memory through the bus if the title wrote the
/// buffer there directly).
pub(crate) fn past_pool() -> Option<(usize, usize)> {
    static POOL_TOO: OnceLock<bool> = OnceLock::new();
    let end = SPAN[1].load(Relaxed);
    let from = if *POOL_TOO.get_or_init(|| crate::switch::on("VICTORY_OWN_BUFFER_READ_SITES_POOL")) { SPAN[0].load(Relaxed) } else { POOL_END.load(Relaxed) };
    (end != 0).then(|| (from as usize, end as usize))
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

/// For `crate::ownheap`: `B` and the offset in it of `[at, at + len)`, if all of the range
/// lies in the buffer (where the card finds bytes a title copy takes out of it).
pub(crate) fn card_place(at: u64, len: u64) -> Option<(ID3D12Resource, u64)> {
    if !inside(at, len) {
        return None;
    }
    let o = OWNED.get()?;
    Some((o.buffer.clone(), at - o.extent.start))
}

/// Whether the copy numbered `id` is `B`'s: its refresh is left out.
#[inline]
pub(crate) fn is_owned(id: u64) -> bool {
    let owned = OWNED_ID.load(Relaxed);
    owned != 0 && owned == id && {
        ASKS[2].fetch_add(1, Relaxed);
        true
    }
}

/// Whether a list whose shaders write `B` takes the other copies of the
/// buffer's memory from `B` again when they are next asked for
/// (`VICTORY_OWN_BUFFER_WRITES_FORGET=1`; off: a test, with `VICTORY_AB` on
/// and off while the title runs).
///
/// What it is for: a view off its copy's element size reads a copy of its
/// own bytes (`crate::shadow::exact`), which [`from_owned`] takes from `B`
/// at the view's place in the list, once a list. A shader of the same list
/// that writes `B` behind that place leaves the copy with the bytes from
/// before: `Shadow::gpu_writes` does nothing for a buffer in place, and with
/// `VICTORY_READS_ONCE` a draw does not even ask again until the list writes
/// title memory. Read in the code; 365 such copies were asked for a frame
/// and 120 taken in run `ownbuf-14-cost-hooks-fills`. Run
/// `ownbuf-19-force-writes-forget`: the case occurs (100-157 shader writes
/// declared on `B` a frame, at 1.4-11.3 of them the list had such copies),
/// and forgetting them removes no stray frame (11 in 887 frames with it).
fn writes_forget() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_WRITES_FORGET")
}

/// Since the last line: shader writes declared on `B`, and those at which
/// the list had copies of the buffer's memory to forget ([`writes_forget`]).
static SHADER_WRITES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Shaders of `list` write the copy numbered `id` in place: if it is `B`,
/// counted, and with [`writes_forget`] the list forgets the copies of the
/// buffer's memory it took before.
pub(crate) fn shader_writes(id: u64, list: &crate::host::HostList) {
    let owned = OWNED_ID.load(Relaxed);
    if owned == 0 || owned != id {
        return;
    }
    SHADER_WRITES[0].fetch_add(1, Relaxed);
    if writes_forget() && list.owned_written(SPAN[0].load(Relaxed) as usize, SPAN[1].load(Relaxed) as usize) {
        SHADER_WRITES[1].fetch_add(1, Relaxed);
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
        bus_probe(src, len);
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
    /// Everything noted and everything compared at a submission, joined, as
    /// one telling ([`marks`]).
    Joined = 8,
    /// The net under the heap's writers ([`heap_hooks`]): a sixteenth of its
    /// taken units.
    HeapNet = 9,
    /// The whole pool ([`pool_whole`]).
    PoolWhole = 10,
    /// The slice an arena has left ([`arenas_left`]).
    Left = 11,
}

const KINDS: usize = 12;
const KIND_NAMES: [&str; KINDS] = [
    "give-backs",
    "bulk write-back",
    "other write-backs",
    "arenas at submission",
    "our CPU's copies and writes",
    "B made",
    "the material heap at submission",
    "what the submitted lists read",
    "everything noted, joined, at submission",
    "the net under the heap's writers",
    "the whole pool at submission",
    "the slices the arenas left",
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
    verify: Option<Verify>,
}

/// Whether `B` is read back and compared (`VICTORY_OWN_BUFFER_VERIFY=1`; off:
/// a check, for the one-frame stray geometry). Behind each batch's uploads
/// and ahead of the submission's lists the card copies the stretches those
/// lists read (up to [`VERIFY_MOST`] a submission, [`VERIFY_STRETCH`] a
/// stretch) out of `B` into a buffer of ours; when the card has run the
/// batch they are compared with what the mirror held when the batch was
/// recorded. Bytes that differ are bytes of `B` that are not the processor's
/// side as told: a shader's (expected where shaders write: arenas 4 and 5,
/// the arenas' top ends), or an upload that did not arrive or arrived out of
/// order (never expected, and in the pool and the material heap, which no
/// shader writes, the only reading). Counted by part; the first runs named.
fn verify_on() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_VERIFY")
}

/// The most bytes read back for a submission, and of one stretch.
const VERIFY_MOST: usize = 4 << 20;
const VERIFY_STRETCH: usize = 256 << 10;

/// What a batch reads back of `B`.
struct Verify {
    buffer: ID3D12Resource,
    data: usize,
    /// The stretches: where in `B`, where in the buffer, bytes.
    stretches: Vec<(u64, usize, usize)>,
    /// What the mirror held of them, one behind the other.
    expect: Vec<u8>,
    frame: u64,
}

/// Since the last line, by part: bytes read back and compared, bytes that
/// differed from the mirror; the first runs that differed since the start
/// (how many were named).
static VERIFIED: [[AtomicU64; 2]; PARTS] = [const { [const { AtomicU64::new(0) }; 2] }; PARTS];
static VERIFY_NAMED: AtomicU64 = AtomicU64::new(0);

/// The stretches of `read` (title addresses, joined) to read back, within the
/// limits: (offset in `B`, offset in the read-back buffer, bytes).
pub(crate) fn verify_plan(read: &[(u64, u64)], start: u64, most: usize, stretch: usize) -> Vec<(u64, usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    for &(from, to) in read {
        let n = ((to - from) as usize).min(stretch).min(most - at);
        if n == 0 {
            break;
        }
        out.push((from - start, at, n));
        at += n;
    }
    out
}

/// The card has run the batch: what it read back against what was expected.
fn verified(v: &Verify, e: &Extent) {
    let parts = Parts::now(e);
    // SAFETY: the read-back buffer's mapping, `VERIFY_MOST` bytes; the card
    // has passed the batch that wrote it.
    let got = unsafe { std::slice::from_raw_parts(v.data as *const u8, VERIFY_MOST) };
    let mut at = 0;
    for &(off, place, n) in &v.stretches {
        let (b, m) = (&got[place..place + n], &v.expect[at..at + n]);
        at += n;
        let part = parts.of(e.start + off);
        VERIFIED[part][0].fetch_add(n as u64, Relaxed);
        if b == m {
            continue;
        }
        let differ = b.iter().zip(m).filter(|(x, y)| x != y).count();
        VERIFIED[part][1].fetch_add(differ as u64, Relaxed);
        // Where shaders write, a difference is theirs: not named.
        let processors = matches!(part, 0 | 7);
        if processors && VERIFY_NAMED.fetch_add(1, Relaxed) < 48 {
            let first = b.iter().zip(m).position(|(x, y)| x != y).unwrap_or(0);
            let end = (first + 16).min(n);
            tracing::warn!(
                part = PART_NAMES[part],
                offset = format_args!("{:#x}", off + first as u64),
                stretch = n,
                differ,
                card = format_args!("{:02x?}", &b[first..end]),
                told = format_args!("{:02x?}", &m[first..end]),
                recorded_in_frame = v.frame,
                now_frame = crate::frame::current(),
                "own buffer verify: B on the card differs from what was told, where only the processor writes"
            );
        }
    }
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
    /// Read-back buffers of [`VERIFY_MOST`] bytes not in the air, and where
    /// each is mapped.
    verify_free: Vec<(ID3D12Resource, usize)>,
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
            verify_free: Vec::new(),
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
///
/// `force`: all of it goes up whatever the mirror holds; the bytes of the
/// lines that were equal (which a compare would have left) are returned.
pub(crate) fn changed_runs(now: &[u8], mirror: &mut [u8], base: usize, unit: usize, gap: usize, force: bool, out: &mut Vec<(usize, usize)>) -> usize {
    debug_assert_eq!(now.len(), mirror.len());
    if force {
        let same: usize = now.chunks(LINE).zip(mirror.chunks(LINE)).filter(|(a, b)| a == b).map(|(a, _)| a.len()).sum();
        mirror.copy_from_slice(now);
        // (Joined only to a run that begins at or before this one: the
        // ranges of one telling need not come in the order of their
        // addresses, and a run behind this one would get a length below
        // zero. Run `ownbuf-12-cost-stray` ended on that.)
        match out.last_mut() {
            Some(last) if last.0 <= base && last.0 + last.1 >= base => last.1 = last.1.max(base + now.len() - last.0),
            _ => out.push((base, now.len())),
        }
        return same;
    }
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
                        Some(last) if last.0 <= base + a && last.0 + last.1 + gap >= base + a => last.1 = last.1.max(base + b - last.0),
                        _ => out.push((base + a, m)),
                    }
                }
                k += m;
            }
        }
        at += n;
    }
    0
}

/// The unit a telling sends at `off` of the buffer, and how near two changed
/// runs are joined. In the fourth placeholder (write-combined, protection
/// 0x2404, read in title+0x1e86440; shaders write most of it) the
/// processor's stores reach memory as they are, so only the dwords that
/// differ go up, and a shader's bytes beside them in the same line stay; in
/// the fifth (cached, written back by `clwb` a whole line at a time) the
/// line; in the pool (write-combined too, but no shader writes it) the line,
/// near runs joined ([`pool_lines`]), or the dword.
fn unit_at(off: u64, e: &Extent) -> (usize, usize) {
    if off < e.p4 - e.start {
        if pool_lines() { (LINE, pool_gap()) } else { (4, gap()) }
    } else if off < e.p5 - e.start {
        (4, gap())
    } else {
        (if p5_dwords() { 4 } else { LINE }, gap())
    }
}

/// Whether a telling in the fifth placeholder sends only the dwords that
/// differ (`VICTORY_OWN_BUFFER_P5_DWORDS=1`; off: the 64-byte lines they lie
/// in, as the console's `clwb` writes back). A test, with `VICTORY_AB` on
/// and off while the title runs.
///
/// What it is for: a whole line goes up from the mirror, the processor's
/// side. If a shader wrote other bytes of that line in `B` (arena 1's top
/// ends are written by both, `re_notes/writers-buffer.md` 4), the upload
/// puts the processor's old bytes over them; on the console both are the
/// same memory and the shader's bytes stay. Stray frames stayed with the
/// pool, the heap, the arenas' slices and the reads' first megabyte all
/// compared at every submission (runs `ownbuf-12c`, `ownbuf-15-heap-reads`,
/// `ownbuf-16-wide-arenas-left`), so what is missing may be not a telling
/// but bytes a telling takes away. Run `ownbuf-18-p5-dwords-force`: it is
/// not this (3-4 strays in 821 frames with it; 30,800 pieces a frame).
fn p5_dwords() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_P5_DWORDS")
}

/// The title's bytes `[at, at + len)` are the card's now: what of them
/// differs from what was last told goes up ahead of the next submission.
/// The bytes looked at, the bytes sent.
pub(crate) fn tell(at: u64, len: u64, kind: Kind) -> (u64, u64) {
    tell_all(&[(at, at.saturating_add(len))], kind, false)
}

/// Since the last line: bytes sent by forced tellings ([`forced`]) in lines
/// the mirror held already (a compare would have left them).
static FORCED_SAME: AtomicU64 = AtomicU64::new(0);

/// Whether a telling that looks at [`WIDE_LEAST`] bytes or more reads and
/// compares them on the threads kept for wide work (`crate::shadow::wide_each`)
/// as well as on the calling one (`VICTORY_OWN_BUFFER_WIDE=1`; off: the
/// calling thread alone). With `VICTORY_AB` on and off while the title runs.
///
/// Why: with the heap's compare gone, the joined telling at a submission
/// still looked at 50 MB a frame to send 3.8 MB, 13 ms of the submitting
/// thread (run `ownbuf-14-cost-hooks-fills`, the set with hooks and fills),
/// while the threads kept for wide work stand idle at that point.
fn wide_tell() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_WIDE")
}

/// The least a telling looks at before it is spread ([`wide_tell`]), and the
/// bytes one part of it takes.
const WIDE_LEAST: usize = 1 << 20;
const WIDE_PART: usize = 512 << 10;

/// Since the last line: tellings spread over threads ([`wide_tell`]), the
/// bytes they looked at, their parts.
static WIDE_TOLD: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// The steps of a telling spread over threads: `ranges` (offsets from the
/// buffer's start, from and to, each a whole number of lines or ending at
/// `len`) sorted, joined where they meet or lie over one another, and cut
/// where a multiple of [`STEP`] lies, as (offset, bytes); and the parts, as
/// ranges of steps, each of [`WIDE_PART`] bytes or more but the last. No two
/// steps share a byte, so the parts may write the mirror side by side.
pub(crate) fn wide_steps(mut ranges: Vec<(usize, usize)>, len: usize) -> (Vec<(usize, usize)>, Vec<(usize, usize)>) {
    ranges.retain(|r| r.0 < r.1 && r.1 <= len);
    ranges.sort_unstable();
    let mut joined: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (from, to) in ranges {
        match joined.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => joined.push((from, to)),
        }
    }
    let mut steps = Vec::new();
    for (from, to) in joined {
        let mut off = from;
        while off < to {
            let n = (STEP - off % STEP).min(to - off);
            steps.push((off, n));
            off += n;
        }
    }
    let mut parts = Vec::new();
    let (mut first, mut bytes) = (0, 0);
    for (i, step) in steps.iter().enumerate() {
        bytes += step.1;
        if bytes >= WIDE_PART {
            parts.push((first, i + 1));
            (first, bytes) = (i + 1, 0);
        }
    }
    if first < steps.len() {
        parts.push((first, steps.len()));
    }
    (steps, parts)
}

/// [`tell`] of several ranges (from, to) as one telling: one taking of the
/// lock for all of them. `force`: they go up whatever the mirror holds.
pub(crate) fn tell_all(ranges: &[(u64, u64)], kind: Kind, force: bool) -> (u64, u64) {
    // The title's memory of the buffer is `B`'s mapping: there is nothing to
    // bring up, and no mirror to compare with.
    if redirected() {
        return (0, 0);
    }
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
    // From the line a range begins in to the line it ends in.
    let lines = |at: u64, end: u64| {
        let (from, to) = (at.max(e.start), end.min(e.end));
        (from < to).then(|| (((from - e.start) as usize) & !(LINE - 1), ((to - e.start) as usize).next_multiple_of(LINE).min(e.len() as usize)))
    };
    let wide = wide_tell() && ranges.iter().filter_map(|&(at, end)| lines(at, end)).map(|(first, last)| last - first).sum::<usize>() >= WIDE_LEAST;
    if wide {
        let (steps, parts) = wide_steps(ranges.iter().filter_map(|&(at, end)| lines(at, end)).collect(), st.mirror.len());
        looked = steps.iter().map(|s| s.1).sum();
        let count = parts.len();
        WIDE_TOLD[0].fetch_add(1, Relaxed);
        WIDE_TOLD[1].fetch_add(looked as u64, Relaxed);
        WIDE_TOLD[2].fetch_add(count as u64, Relaxed);
        let found: std::sync::Arc<Vec<Mutex<Vec<(usize, usize)>>>> = std::sync::Arc::new((0..count).map(|_| Mutex::new(Vec::new())).collect());
        let (mirror, start, into) = (st.mirror.as_mut_ptr() as usize, e.start as usize, found.clone());
        crate::shadow::wide_each(count, move |i| {
            thread_local! {
                static SCRATCH: std::cell::RefCell<Vec<u8>> = std::cell::RefCell::new(vec![0; STEP]);
            }
            SCRATCH.with_borrow_mut(|scratch| {
                let mut runs = Vec::new();
                for &(off, n) in &steps[parts[i].0..parts[i].1] {
                    // SAFETY: title memory of the buffer into a scratch vector
                    // of this thread's that holds `n`; a page that is not
                    // there fails the copy.
                    let read = crate::safecopy::on() && unsafe { crate::safecopy::copy(scratch.as_mut_ptr(), (start + off) as *const u8, n) };
                    if read {
                        let (unit, gap) = unit_at(off as u64, &e);
                        // SAFETY: inside the mirror (`wide_steps` leaves out
                        // what is not); no other step has a byte of it, and
                        // the caller holds the state's lock until every part
                        // is done.
                        let held = unsafe { std::slice::from_raw_parts_mut((mirror + off) as *mut u8, n) };
                        let same = changed_runs(&scratch[..n], held, off, unit, gap, force, &mut runs);
                        if same != 0 {
                            FORCED_SAME.fetch_add(same as u64, Relaxed);
                        }
                    } else {
                        UNREAD.fetch_add(n as u64, Relaxed);
                    }
                }
                *into[i].lock().unwrap_or_else(|e| e.into_inner()) = runs;
            });
        });
        for part in found.iter() {
            runs.append(&mut part.lock().unwrap_or_else(|e| e.into_inner()));
        }
    }
    for &(at, end) in ranges {
        if wide {
            break;
        }
        let Some((first, last)) = lines(at, end) else { continue };
        looked += last - first;
        let mut off = first;
        while off < last {
            let n = (STEP - off % STEP).min(last - off);
            let State { mirror, scratch, .. } = &mut *st;
            // SAFETY: title memory of the buffer into a scratch vector of ours
            // that holds `n`; a page that is not there fails the copy.
            let read = crate::safecopy::on() && unsafe { crate::safecopy::copy(scratch.as_mut_ptr(), (e.start as usize + off) as *const u8, n) };
            if read {
                let (unit, gap) = unit_at(off as u64, &e);
                let same = changed_runs(&scratch[..n], &mut mirror[off..off + n], off, unit, gap, force, &mut runs);
                if same != 0 {
                    FORCED_SAME.fetch_add(same as u64, Relaxed);
                }
            } else {
                UNREAD.fetch_add(n as u64, Relaxed);
            }
            off += n;
        }
    }
    let mut sent = 0;
    let mut copies = 0;
    // Straight into `B`'s mapping ([`direct`]), unless something told
    // earlier still waits for its copy on the card, in what is told and not
    // sent yet or in a batch the card has not run yet (as far as the last
    // submission knew): that copy would come behind this write and put
    // older bytes over it.
    let straight = o.mapped != 0 && direct() && st.pending.pieces.is_empty() && st.flying.iter().all(|f| f.chunks.is_empty());
    for &(off, n) in &runs {
        if straight {
            // SAFETY: inside the mirror and inside `B`'s mapping, which is as
            // long as the mirror or longer and stays mapped.
            unsafe { std::ptr::copy_nonoverlapping(st.mirror.as_ptr().add(off), (o.mapped + off) as *mut u8, n) };
            DIRECT.fetch_add(n as u64, Relaxed);
            sent += n as u64;
            copies += 1;
            continue;
        }
        // (A run is the mirror's by how it is made; one that is not would be
        // read past its end.)
        if off.checked_add(n).is_none_or(|end| end > st.mirror.len()) || !st.put(off, n) {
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

/// What an arena has handed out since the last submission looked (all of
/// what its slice has handed out when the slice is another one): ranges
/// nothing has told of yet.
pub(crate) fn fresh(a: &Arena, kept: (u64, [(u64, u64); 2])) -> [(u64, u64); 2] {
    let [(from, to), (top, end)] = a.handed_out();
    if from == 0 && to == 0 && top == 0 && end == 0 {
        return [(0, 0); 2];
    }
    let (base, [_, last]) = kept;
    let (was_bottom, was_top) = if base == a.current && last.0 <= a.bottom && last.1 >= a.top { last } else { (0, a.bytes) };
    [(a.current + was_bottom, a.current + a.bottom), (a.current + a.top, a.current + was_top)]
}

/// The slice each arena had at the last submission.
static CURRENT: Mutex<[u64; 6]> = Mutex::new([0; 6]);
/// The materials the heap's writers noted, in parts by thread, and those
/// noted before the last submission (told once more: a writer notes at its
/// entry, its stores come behind).
static HEAP_NOTED: [Mutex<Vec<u64>>; 16] = [const { Mutex::new(Vec::new()) }; 16];
static HEAP_CARRY: Mutex<Vec<u64>> = Mutex::new(Vec::new());
/// Submissions so far: which sixteenth the net under the heap's writers
/// looks at.
static NET_TURN: AtomicU64 = AtomicU64::new(0);
/// Since the last line: materials told by the heap's writers, blocks of
/// theirs named, and blocks or materials that did not read as such.
static HEAP_TOLD: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// A writer of the material heap begins (title+0x4f966a0, +0x4f96890,
/// +0x4f669b0, +0x249a790: `rcx` the material): noted.
extern "system" fn heap_writer(kept: *const [usize; 15], _stack: usize) {
    if redirected() {
        redirect::IDLE[2].fetch_add(1, Relaxed);
        return;
    }
    if SPAN[1].load(Relaxed) == 0 {
        return;
    }
    // SAFETY: the stub's kept registers.
    let material = unsafe { (*kept)[13] } as u64;
    if material != 0 {
        let mut noted = HEAP_NOTED[part()].lock().unwrap_or_else(|e| e.into_inner());
        if noted.len() < 1 << 16 {
            noted.push(material);
        }
    }
}

/// The blocks of the material at `material` that lie in the heap, as the
/// title's records say (read in title+0x4f966a0 and +0x4f669b0): the
/// material's first word is its kind's record, whose first word is the
/// shader's; `byte [shader]` constant buffers, their sizes words at
/// `[shader+0x18]`; `byte [kind+0xcfd]` texture slots of 4 bytes in one
/// block more; the blocks 16 bytes each (the pointer first) at
/// `[material+0x30]`. `read` copies title memory and says whether it could.
/// The blocks as (from, to), and how many did not read as blocks.
pub(crate) fn material_blocks(read: &impl Fn(u64, &mut [u8]) -> bool, material: u64, heap: (u64, u64)) -> (Vec<(u64, u64)>, u64) {
    let word = |at: u64| {
        let mut b = [0u8; 8];
        read(at, &mut b).then(|| u64::from_le_bytes(b))
    };
    let small = |at: u64, n: usize| {
        let mut b = [0u8; 2];
        read(at, &mut b[..n]).then(|| u64::from(u16::from_le_bytes(b)))
    };
    let mut out = Vec::new();
    let mut bad = 0;
    let found = (|| {
        let kind = word(material)?;
        let shader = word(kind)?;
        let buffers = small(shader, 1)?;
        let slots = small(kind + 0xcfd, 1)?;
        let blocks = word(material + 0x30)?;
        if blocks == 0 {
            return Some(());
        }
        let sizes = word(shader + 0x18)?;
        let inside = |p: u64, n: u64| n != 0 && p >= heap.0 && p.checked_add(n).is_some_and(|end| end <= heap.0 + heap.1);
        for i in 0..buffers {
            let (p, n) = (word(blocks + i * 16)?, small(sizes + i * 2, 2)?);
            if inside(p, n) {
                out.push((p, p + n));
            } else {
                bad += 1;
            }
        }
        if slots != 0 {
            let p = word(blocks + buffers * 16)?;
            if inside(p, slots * 4) {
                out.push((p, p + slots * 4));
            } else {
                bad += 1;
            }
        }
        Some(())
    })();
    if found.is_none() {
        bad += 1;
    }
    (out, bad)
}

/// Title memory into `to`; false if a page of it is not there.
fn read_title(at: u64, to: &mut [u8]) -> bool {
    // SAFETY: title memory into a slice of ours; a page that is not there
    // fails the copy.
    crate::safecopy::on() && unsafe { crate::safecopy::copy(to.as_mut_ptr(), at as *const u8, to.len()) }
}

/// The part of `ranges` (as [`joined`] gives them) in the sixteenth of
/// `heap` that `turn` names.
pub(crate) fn sixteenth(ranges: &[(u64, u64)], heap: (u64, u64), turn: u64) -> Vec<(u64, u64)> {
    let stripe = heap.1.div_ceil(16).max(1);
    let (from, to) = (heap.0 + (turn % 16) * stripe, (heap.0 + (turn % 16 + 1) * stripe).min(heap.0 + heap.1));
    ranges.iter().map(|&(a, b)| (a.max(from), b.min(to))).filter(|r| r.0 < r.1).collect()
}

/// Everything that is told at a submission: what the title's tellings noted
/// since the last one ([`marks`]), the arenas, the slabs and the material
/// heap as compared at each submission ([`at_submit`]); joined into one
/// telling with the notes, or each by itself without them.
fn at_submission() {
    let which = at_submit();
    // (from, to, who names it, whether it goes up whatever the mirror holds)
    let mut items: Vec<(u64, u64, Kind, bool)> = Vec::new();
    // What was noted is told whatever the switch is now: it may have changed
    // since the note.
    let mut noted = Vec::new();
    for part in &MARKS {
        noted.append(&mut part.lock().unwrap_or_else(|e| e.into_inner()));
    }
    // Told apart, behind the rest (what each sends is what the rest missed).
    let mut left: Vec<(u64, u64)> = Vec::new();
    let mut net: Vec<(u64, u64)> = Vec::new();
    if which & 0x3f != 0
        && let Some(all) = arenas_now()
    {
        let mut handed = HANDED.lock().unwrap_or_else(|e| e.into_inner());
        let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
        for (i, a) in all.iter().enumerate() {
            if which >> i & 1 == 0 {
                continue;
            }
            // The slice it has left, whole, once ([`arenas_left`]).
            if current[i] != a.current {
                if current[i] != 0 && a.count > 1 && a.bytes != 0 && a.bytes <= 1 << 30 && arenas_left() {
                    left.push((current[i], current[i] + a.bytes));
                }
                current[i] = a.current;
            }
            if forced() {
                for (from, to) in fresh(a, handed[i]) {
                    if from < to {
                        items.push((from, to, Kind::AtSubmit, true));
                    }
                }
            }
            let (ranges, keep) = since(a, handed[i]);
            handed[i] = keep;
            // Arenas 1-3: all of what the slice has handed out (see
            // [`arenas_whole`]).
            let ranges = if (1..=3).contains(&i) && arenas_whole() { a.handed_out() } else { ranges };
            for (from, to) in ranges {
                if from < to {
                    items.push((from, to, Kind::AtSubmit, false));
                }
            }
        }
    }
    if which & 1 << 6 != 0
        && let Some((tail, bytes)) = tail_now()
        && tail != 0
        && bytes <= 1 << 30
    {
        items.push((tail, tail + bytes, Kind::AtSubmit, false));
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
            items.push((from, to, Kind::AtSubmit, false));
        }
    }
    // The materials the heap's writers noted (taken whatever the switch is
    // now, so that the lists stay short).
    let mut materials = Vec::new();
    for part in &HEAP_NOTED {
        materials.append(&mut part.lock().unwrap_or_else(|e| e.into_inner()));
    }
    materials.sort_unstable();
    materials.dedup();
    // The material heap: the processor stores into its blocks at any time and
    // nothing of the title's says so (write-combined memory).
    if which & 1 << 8 != 0 && !(heap_reads() && !heap_hooks() && no_net()) {
        match heap_now() {
            Some((base, bytes)) => {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| {
                    let start = SPAN[0].load(Relaxed);
                    tracing::warn!(
                        base = format_args!("{base:#x}"),
                        bytes,
                        offset = format_args!("{:#x}", base.wrapping_sub(start)),
                        "own buffer: the material heap (constant blocks and texture slot numbers of materials, written by the processor, written back by nobody) is told at each submission"
                    );
                });
                // Over the units its bitmap says are taken; whole, if the
                // bitmap is not as read.
                let taken = heap_taken((base, bytes));
                if taken.is_none() {
                    NO_HEAP.fetch_add(1 << 32, Relaxed);
                }
                let taken = taken.unwrap_or_else(|| vec![(base, base + bytes)]);
                if heap_hooks() {
                    // The blocks of the materials noted since the submission
                    // before the last, and the net.
                    let mut carry = HEAP_CARRY.lock().unwrap_or_else(|e| e.into_inner());
                    let mut all = std::mem::replace(&mut *carry, materials.clone());
                    all.extend_from_slice(&materials);
                    all.sort_unstable();
                    all.dedup();
                    HEAP_TOLD[0].fetch_add(all.len() as u64, Relaxed);
                    for material in all {
                        let (blocks, bad) = material_blocks(&read_title, material, (base, bytes));
                        HEAP_TOLD[1].fetch_add(blocks.len() as u64, Relaxed);
                        HEAP_TOLD[2].fetch_add(bad, Relaxed);
                        items.extend(blocks.into_iter().map(|(from, to)| (from, to, Kind::Heap, false)));
                    }
                    net = sixteenth(&taken, (base, bytes), NET_TURN.fetch_add(1, Relaxed));
                } else if heap_reads() {
                    // What the lists read of it is told at their submission
                    // (`take_batch`); here the net alone.
                    net = sixteenth(&taken, (base, bytes), NET_TURN.fetch_add(1, Relaxed));
                } else {
                    items.extend(taken.into_iter().map(|(from, to)| (from, to, Kind::Heap, false)));
                }
            }
            None => {
                NO_HEAP.fetch_add(1, Relaxed);
            }
        }
    }
    if marks() || !noted.is_empty() {
        // One telling of all of it: what is forced first, the rest without it.
        let mut force: Vec<(u64, u64)> = noted.iter().filter(|m| m.force).map(|m| (m.from, m.to)).collect();
        let mut plain: Vec<(u64, u64)> = noted.iter().filter(|m| !m.force).map(|m| (m.from, m.to)).collect();
        for (from, to, kind, f) in items {
            named(kind, to - from);
            if f { force.push((from, to)) } else { plain.push((from, to)) }
        }
        let force = joined(force);
        let plain = without(&joined(plain), &force);
        if !force.is_empty() {
            tell_all(&force, Kind::Joined, true);
        }
        if !plain.is_empty() {
            tell_all(&plain, Kind::Joined, false);
        }
    } else {
        // Each kind by itself, as before the notes: one telling a kind (the
        // heap's taken runs are thousands), what is forced first.
        for f in [true, false] {
            for kind in [Kind::AtSubmit, Kind::Heap] {
                let ranges: Vec<(u64, u64)> = items.iter().filter(|i| i.2 == kind && i.3 == f).map(|i| (i.0, i.1)).collect();
                if !ranges.is_empty() {
                    tell_all(&ranges, kind, f);
                }
            }
        }
    }
    if !net.is_empty() {
        tell_all(&net, Kind::HeapNet, false);
    }
    if !left.is_empty() {
        tell_all(&left, Kind::Left, false);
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
    verify: Option<Verify>,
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
    // The title's memory of the buffer is `B`'s mapping
    // (`VICTORY_OWN_BUFFER_REDIRECT`): nothing is told; what is left is the
    // list of the fills and copies the card does from `B`.
    if redirected() {
        redirect::IDLE[3].fetch_add(1, Relaxed);
        let _part = crate::timeline::span("own buffer: the batch's list");
        return batch_of(device, o, completed, &[], began);
    }
    // The parts of this, for the timeline (they lie in the caller's span).
    let mut part = crate::timeline::span("own buffer: tellings at the submission");
    at_submission();
    // What the submitted lists read of `B`: with the check counted first
    // (what every telling so far had missed), then told.
    part.next("own buffer: what the lists read");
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
        if census() {
            checking::now(o, false);
        }
    }
    if reads_told() && !read.is_empty() {
        tell_all(&read, Kind::Read, false);
    }
    // The sources of the fills out of the pool that the card does from `B`
    // ([`fills_card`]) are read by the card just below: told like the
    // lists' reads (a fill's bytes may lie in a block another context still
    // holds; the processor's fill read them in the title's memory).
    // And those of the fills past the pool ([`heap_reads`]: the material
    // heap's blocks, which nothing else tells of then).
    part.next("own buffer: the fills' sources");
    let (pool_fills, heap_fills) = (fills_card(), heap_reads());
    if pool_fills || heap_fills {
        let p4 = o.extent.p4 - o.extent.start;
        let sources: Vec<(u64, u64)> = state()
            .as_ref()
            .map(|st| {
                st.fills
                    .iter()
                    .filter(|f| f.0.is_some() && if f.2 < p4 { pool_fills } else { heap_fills })
                    .map(|f| (o.extent.start + f.2, o.extent.start + f.2 + f.3))
                    .collect()
            })
            .unwrap_or_default();
        if !sources.is_empty() {
            if heap_fills {
                let past: Vec<&(u64, u64)> = sources.iter().filter(|r| r.0 >= o.extent.p4).collect();
                FILL_SOURCES[0].fetch_add(past.len() as u64, Relaxed);
                FILL_SOURCES[1].fetch_add(past.iter().map(|r| r.1 - r.0).sum(), Relaxed);
            }
            tell_all(&joined(sources), Kind::Read, false);
        }
    }
    if pool_whole() {
        tell_all(&[(o.extent.start, o.extent.p4)], Kind::PoolWhole, false);
    }
    part.next("own buffer: the batch's list");
    batch_of(device, o, completed, &read, began)
}

/// [`take_batch`]'s list: the copies into `B` told since the last, the fills
/// and copies the card does from `B`, and what is read back of `read`
/// ([`verify_on`]).
fn batch_of(device: &ID3D12Device, o: &Owned, completed: u64, read: &[(u64, u64)], began: std::time::Instant) -> Option<Batch> {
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
        if let Some(v) = f.verify {
            verified(&v, &o.extent);
            st.verify_free.push((v.buffer, v.data));
        }
    }
    // What is read back of `B` behind this batch ([`verify_on`]): the
    // stretches the lists read, and what the mirror holds of them now, under
    // the lock the batch's pieces are taken under.
    let verify = (verify_on() && !read.is_empty())
        .then(|| {
            let (buffer, data) = st.verify_free.pop().or_else(|| {
                let (buffer, data) = crate::host::host()?.shared_buffer(VERIFY_MOST as u64)?;
                crate::host::name(&buffer, || "the owned buffer read back".to_owned());
                Some((buffer, data as usize))
            })?;
            let stretches = verify_plan(read, o.extent.start, VERIFY_MOST, VERIFY_STRETCH);
            let mut expect = Vec::with_capacity(stretches.iter().map(|s| s.2).sum());
            for &(off, _, n) in &stretches {
                expect.extend_from_slice(&st.mirror[off as usize..off as usize + n]);
            }
            Some(Verify { buffer, data, stretches, expect, frame: crate::frame::current() })
        })
        .flatten();
    if st.pending.pieces.is_empty() && st.fills.is_empty() && verify.is_none() {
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
            if let Some(v) = &verify {
                to(&list, &o.buffer, &mut b, D3D12_RESOURCE_STATE_COPY_SOURCE);
                for &(off, place, n) in &v.stretches {
                    list.CopyBufferRegion(&v.buffer, place as u64, &o.buffer, off, n as u64);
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
    Some(Batch { list, allocator, chunks: pending.chunks, kept: fills.into_iter().filter_map(|f| f.0).chain(between.map(|b| b.0)).collect(), verify })
}

/// The batch went to the host queue; the card has run it when the host
/// fence has passed `fence`.
pub(crate) fn sent(batch: Batch, fence: u64) {
    let mut guard = state();
    if let Some(st) = guard.as_mut() {
        st.flying.push_back(Flying { fence, chunks: batch.chunks, list: (batch.allocator, batch.list), kept: batch.kept, verify: batch.verify });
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
    // (The title's memory of the buffer is `B`: the blocks are there.)
    if redirected() {
        redirect::IDLE[0].fetch_add(1, Relaxed);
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
            if pool_reads() && fills_card() && reads_told() {
                NOT_GIVEN.fetch_add(1, Relaxed);
            } else {
                told(record.memory as u64, pool.block_bytes as u64, Kind::GiveBack, false);
            }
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
    if redirected() {
        redirect::IDLE[1].fetch_add(1, Relaxed);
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
        // One written back by itself was just written by the processor:
        // with [`forced`] it goes up whatever the mirror holds. The bulk
        // names whole ends of arenas, lines nobody wrote among them.
        told(at, len, if bulk { Kind::Bulk } else { Kind::WriteBack }, !bulk && forced());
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
    if census()
        && let Some(o) = OWNED.get()
    {
        checking::now(o, true);
    }
    records::frame();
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
    // (No mirror to compare with when the title's memory is `B`.)
    if redirected() {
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
    if census() && inside(at as u64, 1) {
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
        let asked = {
            let _caller = crate::askcensus::by(crate::askcensus::Caller::Owned);
            crate::watch::writes(e.start as usize, e.end as usize, true)
        };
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
    redirect::log(frames);
    twin::log(frames);
    account::log(frames);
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
            // (Noted for a joined telling: named only; the compare and what
            // it sent are the joined telling's.)
            if t[2] == 0 && t[4] == 0 {
                return format!("{}: {:.1} tellings naming {:.2} MB", KIND_NAMES[i], t[0] as f64 / f, mb(t[1]));
            }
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
    let parts: Vec<[u64; 2]> = READ_PARTS.iter().map(|p| [p[0].swap(0, Relaxed), p[1].swap(0, Relaxed)]).collect();
    if parts.iter().any(|p| p[0] != 0) {
        let text = parts
            .iter()
            .enumerate()
            .filter(|(_, p)| p[0] != 0)
            .map(|(i, p)| format!("{}: {:.0} stretches, {:.1} KB", PART_NAMES[i], p[0] as f64 / f, p[1] as f64 / 1024.0 / f))
            .collect::<Vec<_>>()
            .join("; ");
        tracing::info!(
            "own buffer: what the submitted lists read of B per frame, by the part a stretch begins in: {text}; asks with a length across the pool's end or the fifth placeholder's start: {:.1} a frame, the longest so far {:.1} MB",
            ACROSS[0].swap(0, Relaxed) as f64 / f,
            ACROSS[1].load(Relaxed) as f64 / (1 << 20) as f64
        );
    }
    let verified: Vec<[u64; 2]> = VERIFIED.iter().map(|p| [p[0].swap(0, Relaxed), p[1].swap(0, Relaxed)]).collect();
    if verified.iter().any(|p| p[0] != 0) {
        let text = verified
            .iter()
            .enumerate()
            .filter(|(_, p)| p[0] != 0)
            .map(|(i, p)| format!("{}: {:.1} KB read back, {:.3} KB differ", PART_NAMES[i], p[0] as f64 / 1024.0 / f, p[1] as f64 / 1024.0 / f))
            .collect::<Vec<_>>()
            .join("; ");
        tracing::warn!(
            "own buffer verify (VICTORY_OWN_BUFFER_VERIFY) per frame, B on the card against what was told, by part (in the pool and the material heap only the processor writes: any difference there is a fault): {text}"
        );
    }
    let heap_told: Vec<u64> = HEAP_TOLD.iter().map(|c| c.swap(0, Relaxed)).collect();
    let forced_same = FORCED_SAME.swap(0, Relaxed);
    tracing::info!(
        "own buffer: switches now: marks {}, pool by lines {} (gap {}), forced {}, heap by its writers {} (patched {}), whole pool {}, reads to 1 MiB {}, left slices {}, B mapped {}, tellings straight into it {}; \
         per frame: {:.1} materials told by the heap's writers, {:.1} blocks of theirs, {:.2} that did not read as such; {:.2} KB sent by forced tellings in lines the mirror held already; {:.1} KB written straight into B",
        marks(),
        pool_lines(),
        pool_gap(),
        forced(),
        heap_hooks(),
        HEAP_HOOKED.load(Relaxed),
        pool_whole(),
        reads_full(),
        arenas_left(),
        OWNED.get().is_some_and(|o| o.mapped != 0),
        direct(),
        heap_told[0] as f64 / f,
        heap_told[1] as f64 / f,
        heap_told[2] as f64 / f,
        forced_same as f64 / 1024.0 / f,
        DIRECT.swap(0, Relaxed) as f64 / 1024.0 / f,
    );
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
            "own buffer: fills out of the buffer done on the card from B per frame (past its pool, and out of it with VICTORY_OWN_BUFFER_FILLS_CARD, now {}): {:.1} ({:.1} KB); left to the CPU (no destination the card writes): {:.1}; fills out of the pool on the processor: {:.1} ({:.1} KB read from the title's memory); title copies within the buffer done on the card: {:.1}; title copies out of it done on the card from B (VICTORY_OWN_BUFFER_COPIES_CARD): {:.1}; root constants' copies asked out of the pool (tables' constant buffers bound as root views; the other fills out of the pool are of other kinds): {:.1} ({:.1} KB), {:.1} of them starting on 256 bytes, {:.1} off 16",
            fills_card(),
            fills[0] as f64 / f,
            fills[1] as f64 / 1024.0 / f,
            fills[2] as f64 / f,
            fills[3] as f64 / f,
            POOL_FILL_BYTES.swap(0, Relaxed) as f64 / 1024.0 / f,
            copies as f64 / f,
            COPIES_CARD.swap(0, Relaxed) as f64 / f,
            POOL_ROOT[0].swap(0, Relaxed) as f64 / f,
            POOL_ROOT[1].swap(0, Relaxed) as f64 / 1024.0 / f,
            POOL_ROOT[2].swap(0, Relaxed) as f64 / f,
            POOL_ROOT[3].swap(0, Relaxed) as f64 / f,
        );
    }
    let sources = [FILL_SOURCES[0].swap(0, Relaxed), FILL_SOURCES[1].swap(0, Relaxed)];
    if sources[0] != 0 {
        tracing::info!(
            "own buffer: the material heap told by what is read of it (VICTORY_OWN_BUFFER_HEAP_READS) per frame: {:.0} fills' sources past the pool told at their submission ({:.1} KB named)",
            sources[0] as f64 / f,
            sources[1] as f64 / 1024.0 / f,
        );
    }
    let not_given = NOT_GIVEN.swap(0, Relaxed);
    if not_given != 0 {
        tracing::info!(
            "own buffer: pool blocks given back and not told (VICTORY_OWN_BUFFER_POOL_READS; their fills' sources and the views the lists name are told at the submission) per frame: {:.1}",
            not_given as f64 / f,
        );
    }
    let wide: Vec<u64> = WIDE_TOLD.iter().map(|c| c.swap(0, Relaxed)).collect();
    if wide[0] != 0 {
        tracing::info!(
            "own buffer: tellings compared on several threads (VICTORY_OWN_BUFFER_WIDE) per frame: {:.1} tellings, {:.2} MB looked at in {:.1} parts",
            wide[0] as f64 / f,
            wide[1] as f64 / (1 << 20) as f64 / f,
            wide[2] as f64 / f,
        );
    }
    let written = [SHADER_WRITES[0].swap(0, Relaxed), SHADER_WRITES[1].swap(0, Relaxed)];
    if written[0] != 0 {
        tracing::info!(
            "own buffer: shader writes declared on B per frame: {:.1}; at {:.1} of them the list forgot copies of the buffer's memory it had taken from B (VICTORY_OWN_BUFFER_WRITES_FORGET, now {})",
            written[0] as f64 / f,
            written[1] as f64 / f,
            writes_forget(),
        );
    }
    let probe: Vec<u64> = PROBE.iter().map(|c| c.swap(0, Relaxed)).collect();
    if probe[0] != 0 {
        tracing::warn!(
            "own buffer bus probe (VICTORY_OWN_BUFFER_BUS_PROBE) per frame: {:.0} reads of the layer's (fills and copies out of the buffer on the processor) made once more through B's mapping: {:.1} KB in {:.2} ms ({:.1} MB/s, {:.2} us a read); {:.1} KB were not what the title's memory held",
            probe[0] as f64 / f,
            probe[1] as f64 / 1024.0 / f,
            probe[2] as f64 / 1e6 / f,
            probe[1] as f64 / (1 << 20) as f64 / (probe[2] as f64 / 1e9).max(1e-9),
            probe[2] as f64 / 1e3 / probe[0] as f64,
            probe[3] as f64 / 1024.0 / f,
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

    /// Ranges are joined where they touch, and one set is cut out of another.
    #[test]
    fn ranges_are_joined_and_cut() {
        assert_eq!(joined(vec![(30, 40), (0, 10), (10, 12), (5, 8), (39, 45), (50, 50)]), [(0, 12), (30, 45)]);
        assert!(joined(vec![]).is_empty());
        let all = [(0, 100), (200, 300), (400, 500)];
        assert_eq!(without(&all, &[]), all);
        assert_eq!(without(&all, &[(10, 20), (90, 210), (290, 450)]), [(0, 10), (20, 90), (210, 290), (450, 500)]);
        assert_eq!(without(&all, &[(0, 100), (150, 600)]), []);
        assert_eq!(without(&[(10, 20)], &[(0, 5), (20, 30)]), [(10, 20)]);
        assert_eq!(without(&[(10, 20), (30, 40)], &[(15, 35)]), [(10, 15), (35, 40)]);
    }

    /// A forced telling sends every byte and says how many a compare would
    /// have left; the mirror takes them.
    #[test]
    fn a_forced_telling_sends_what_the_mirror_holds_already() {
        let mut mirror = vec![7u8; 3 * LINE];
        let mut now = mirror.clone();
        now[LINE + 1] = 9;
        let mut runs = vec![(0x100, 0x40)];
        // Behind the last run: one run with it.
        assert_eq!(changed_runs(&now, &mut mirror, 0x140, LINE, 0, true, &mut runs), 2 * LINE);
        assert_eq!(runs, [(0x100, 0x40 + 3 * LINE)]);
        assert_eq!(mirror, now);
        // Apart from it: a run of its own.
        assert_eq!(changed_runs(&now, &mut mirror, 0x1000, LINE, 0, true, &mut runs), 3 * LINE);
        assert_eq!(runs.last(), Some(&(0x1000, 3 * LINE)));
    }

    /// What an arena handed out since the last submission is what nothing
    /// told of yet: all of it in another slice.
    #[test]
    fn what_an_arena_handed_out_since_the_last_look_is_fresh() {
        let a = |current, bottom, top| Arena { slices: [0x100_0000, 0x200_0000, 0], count: 2, bytes: 0x10_0000, current, bottom, top };
        let kept = (0x100_0000, [(0, 0x10_0000), (0x1000, 0xf_0000)]);
        assert_eq!(fresh(&a(0x100_0000, 0x3000, 0xe_0000), kept), [(0x100_1000, 0x100_3000), (0x10e_0000, 0x10f_0000)]);
        // Nothing handed out since: nothing.
        assert_eq!(fresh(&a(0x100_0000, 0x1000, 0xf_0000), kept), [(0x100_1000, 0x100_1000), (0x10f_0000, 0x10f_0000)]);
        // Another slice: all it has handed out.
        assert_eq!(fresh(&a(0x200_0000, 0x800, 0x10_0000), kept), [(0x200_0000, 0x200_0800), (0x210_0000, 0x210_0000)]);
        // Words not plausible: nothing.
        assert_eq!(fresh(&a(0x200_0000, 0x20_0000, 0x10_0000), kept), [(0, 0); 2]);
    }

    /// A material's blocks are read out of the title's records, and only
    /// those inside the heap are believed.
    #[test]
    fn a_materials_blocks_are_the_ones_its_records_name() {
        use std::collections::HashMap;
        let heap = (0x2000_0000u64, 0x10_0000u64);
        let mut memory: HashMap<u64, Vec<u8>> = HashMap::new();
        let mut put = |at: u64, bytes: &[u8]| {
            memory.insert(at, bytes.to_vec());
        };
        // The material at 0x1000: its kind at 0x2000, the blocks at 0x5000.
        put(0x1000, &0x2000u64.to_le_bytes());
        put(0x1030, &0x5000u64.to_le_bytes());
        // The kind: the shader at 0x3000, 3 texture slots.
        put(0x2000, &0x3000u64.to_le_bytes());
        put(0x2000 + 0xcfd, &[3]);
        // The shader: 2 constant buffers, their sizes at 0x4000 (0x80, 0x30).
        put(0x3000, &[2]);
        put(0x3018, &0x4000u64.to_le_bytes());
        put(0x4000, &0x80u16.to_le_bytes());
        put(0x4002, &0x30u16.to_le_bytes());
        // The blocks: two in the heap, the slot numbers' block outside it.
        put(0x5000, &(heap.0 + 0x100).to_le_bytes());
        put(0x5010, &(heap.0 + 0x400).to_le_bytes());
        put(0x5020, &0x9999_0000u64.to_le_bytes());
        let read = |at: u64, to: &mut [u8]| match memory.get(&at) {
            Some(bytes) if bytes.len() >= to.len() => {
                to.copy_from_slice(&bytes[..to.len()]);
                true
            }
            _ => false,
        };
        let (blocks, bad) = material_blocks(&read, 0x1000, heap);
        assert_eq!(blocks, [(heap.0 + 0x100, heap.0 + 0x180), (heap.0 + 0x400, heap.0 + 0x430)]);
        assert_eq!(bad, 1, "the block outside the heap");
        // A material that cannot be read: nothing, counted.
        assert_eq!(material_blocks(&read, 0x7000, heap), (vec![], 1));
    }

    /// Ranges of one telling out of the order of their addresses (the
    /// arenas' fresh parts in a forced telling): each run stands by itself,
    /// none is joined to one behind it, forced or compared.
    #[test]
    fn the_steps_of_a_wide_telling_share_no_byte_and_leave_none_out() {
        // Two ranges over one another, one that meets them, one far off and
        // one past the end (left out).
        let ranges = vec![(3 * STEP - 128, 3 * STEP + 640), (64, 4 * STEP + 64), (4 * STEP + 64, 5 * STEP), (40 * STEP, 40 * STEP + 64), (99 * STEP, 101 * STEP)];
        let (steps, parts) = wide_steps(ranges, 100 * STEP);
        assert_eq!(steps.first(), Some(&(64, STEP - 64)));
        assert_eq!(steps.last(), Some(&(40 * STEP, 64)));
        assert_eq!(steps.iter().map(|s| s.1).sum::<usize>(), 5 * STEP - 64 + 64);
        // In the order of their addresses, none over the next, none over a
        // multiple of the step.
        assert!(steps.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0));
        assert!(steps.iter().all(|s| s.1 != 0 && s.0 / STEP == (s.0 + s.1 - 1) / STEP));
        // The parts are all the steps, in order, each of the least size but
        // the last.
        assert_eq!(parts.first().map(|p| p.0), Some(0));
        assert_eq!(parts.last().map(|p| p.1), Some(steps.len()));
        assert!(parts.windows(2).all(|w| w[0].1 == w[1].0));
        let bytes = |p: &(usize, usize)| steps[p.0..p.1].iter().map(|s| s.1).sum::<usize>();
        assert!(parts[..parts.len() - 1].iter().all(|p| bytes(p) >= WIDE_PART));
        assert_eq!(wide_steps(Vec::new(), STEP), (Vec::new(), Vec::new()));
    }

    #[test]
    fn runs_out_of_address_order_are_not_joined_backwards() {
        let now = vec![1u8; 2 * LINE];
        let mut mirror = vec![0u8; 2 * LINE];
        let mut out = vec![(100 * LINE, 4 * LINE)];
        assert_eq!(changed_runs(&now, &mut mirror, 10 * LINE, LINE, 256, true, &mut out), 0);
        assert_eq!(out, vec![(100 * LINE, 4 * LINE), (10 * LINE, 2 * LINE)]);
        let mut mirror = vec![0u8; 2 * LINE];
        let mut out = vec![(100 * LINE, 4 * LINE)];
        changed_runs(&now, &mut mirror, 10 * LINE, LINE, 256, false, &mut out);
        assert_eq!(out, vec![(100 * LINE, 4 * LINE), (10 * LINE, 2 * LINE)]);
        // In order and touching: joined, and never made shorter.
        let mut mirror = vec![0u8; 2 * LINE];
        let mut out = vec![(8 * LINE, 6 * LINE)];
        changed_runs(&now, &mut mirror, 10 * LINE, LINE, 0, true, &mut out);
        assert_eq!(out, vec![(8 * LINE, 6 * LINE)]);
        let mut mirror = vec![0u8; 2 * LINE];
        let mut out = vec![(8 * LINE, 2 * LINE)];
        changed_runs(&now, &mut mirror, 10 * LINE, LINE, 0, true, &mut out);
        assert_eq!(out, vec![(8 * LINE, 4 * LINE)]);
    }

    /// The bus probe's window: seconds, from before to, as milliseconds.
    #[test]
    fn the_probe_window_is_two_times_in_order() {
        assert_eq!(super::probe_window("250-262"), Some((250_000, 262_000)));
        assert_eq!(super::probe_window(" 0.5 - 2 "), Some((500, 2_000)));
        assert_eq!(super::probe_window("262-250"), None);
        assert_eq!(super::probe_window("5-5"), None);
        assert_eq!(super::probe_window("250"), None);
        assert_eq!(super::probe_window("a-b"), None);
        assert_eq!(super::probe_window("1-inf"), None);
        assert_eq!(super::probe_window(""), None);
    }

    /// A measurement, not a test (ignored; run with `--ignored --nocapture`):
    /// whether a buffer of the title's write-combined heap's size (0x4fd00000
    /// bytes at 0x948a00000, the run's own `xmem` line) can be made in card
    /// memory the processor maps, where its mapping lies against the 40 bits
    /// the title asks the heap's addresses in (flags 0x283), and what it takes
    /// of the card's memory (`re_notes/submitpath.md` 9).
    #[test]
    #[ignore]
    fn the_heaps_size_in_card_memory_the_processor_maps() {
        let Some(host) = crate::host::host() else {
            println!("no host device");
            return;
        };
        if !host.mapped_card_memory() {
            println!("no card memory the processor maps on this system");
            return;
        }
        const BYTES: u64 = 0x4fd0_0000;
        let used = || host.video_memory().map(|m| m[1] >> 20);
        let before = used();
        for unordered in [true, false] {
            let began = std::time::Instant::now();
            match host.mapped_card_buffer(BYTES, unordered) {
                Some((buffer, data)) => {
                    // SAFETY: a live buffer.
                    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
                    println!(
                        "{BYTES:#x} bytes (unordered access {unordered}): made in {:.1} ms; mapped at {:#x} (below 1 TiB: {}); GPU address {gpu:#x}; card memory in use {:?} MB before, {:?} MB with it",
                        began.elapsed().as_secs_f64() * 1000.0,
                        data as usize,
                        (data as usize) < 1 << 40,
                        before,
                        used()
                    );
                }
                None => println!("{BYTES:#x} bytes (unordered access {unordered}): refused, in {:.1} ms", began.elapsed().as_secs_f64() * 1000.0),
            }
        }
    }

    /// A measurement, not a test (ignored; run with `--ignored --nocapture`):
    /// whether this PC's card offers memory the processor maps
    /// (`D3D12_HEAP_TYPE_GPU_UPLOAD`), whether a buffer of the title's
    /// buffer's size can be made there with unordered access, what the
    /// processor's writes and reads of it cost, and whether the card sees
    /// what the processor wrote (a copy on the card out of it, read back).
    #[test]
    #[ignore]
    fn card_memory_the_processor_maps() {
        use windows::core::Interface;
        let Some(host) = crate::host::host() else {
            println!("no host device");
            return;
        };
        let supported = host.mapped_card_memory();
        println!("GPU upload heap supported: {supported}");
        if !supported {
            return;
        }
        const BYTES: usize = 182_452_224;
        let began = std::time::Instant::now();
        let Some((buffer, data)) = host.mapped_card_buffer(BYTES as u64, true) else {
            println!("a buffer of {BYTES} bytes with unordered access: refused");
            return;
        };
        // SAFETY: a live buffer.
        let (gpu, desc) = unsafe { (buffer.GetGPUVirtualAddress(), buffer.GetDesc()) };
        let mut props = D3D12_HEAP_PROPERTIES::default();
        let mut flags = D3D12_HEAP_FLAGS::default();
        // SAFETY: plain queries into locals.
        let _ = unsafe { buffer.GetHeapProperties(Some(&mut props), Some(&mut flags)) };
        println!(
            "a buffer of {BYTES} bytes with unordered access: made in {:.1} ms; mapped at {:#x} (above 4 GiB: {}), on a 64 KiB border: {}; GPU address {gpu:#x}; flags {:#x}; heap type {} page {} pool {} heap flags {:#x}",
            began.elapsed().as_secs_f64() * 1000.0,
            data as usize,
            data as usize >= 1 << 32,
            (data as usize).is_multiple_of(64 << 10),
            desc.Flags.0,
            props.Type.0,
            props.CPUPageProperty.0,
            props.MemoryPoolPreference.0,
            flags.0,
        );
        // The processor's writes: 64 MiB of a pattern, in pieces of 64 KiB.
        let pattern: Vec<u8> = (0..64usize << 10).map(|i| (i * 31 + 7) as u8).collect();
        let began = std::time::Instant::now();
        for piece in 0..1024usize {
            // SAFETY: inside the mapping.
            unsafe { std::ptr::copy_nonoverlapping(pattern.as_ptr(), data.add(piece * pattern.len()), pattern.len()) };
        }
        let write = began.elapsed().as_secs_f64();
        println!("the processor writes 64 MiB into it in {:.1} ms ({:.0} MB/s)", write * 1000.0, 64.0 / write);
        // The processor's reads: 4 MiB in a row, then 20,000 reads of 8 bytes
        // at scattered places (a free link, a node), against the same of the
        // PC's own memory.
        let mut to = vec![0u8; 4 << 20];
        let began = std::time::Instant::now();
        // SAFETY: inside the mapping.
        unsafe { std::ptr::copy_nonoverlapping(data, to.as_mut_ptr(), to.len()) };
        let read = began.elapsed().as_secs_f64();
        println!("the processor reads 4 MiB of it in a row in {:.1} ms ({:.1} MB/s); what it reads is what it wrote: {}", read * 1000.0, 4.0 / read, to[..pattern.len()] == pattern[..]);
        let began = std::time::Instant::now();
        let mut sum = 0u64;
        for i in 0..20_000usize {
            let at = (i * 2_097_169) % (BYTES - 8) & !7;
            // SAFETY: inside the mapping, aligned.
            sum = sum.wrapping_add(unsafe { data.add(at).cast::<u64>().read_volatile() });
        }
        let mapped = began.elapsed().as_secs_f64();
        let plain = vec![1u8; BYTES];
        let began = std::time::Instant::now();
        for i in 0..20_000usize {
            let at = (i * 2_097_169) % (BYTES - 8) & !7;
            // SAFETY: inside the vector, aligned.
            sum = sum.wrapping_add(unsafe { plain.as_ptr().add(at).cast::<u64>().read_volatile() });
        }
        let own = began.elapsed().as_secs_f64();
        println!(
            "20,000 reads of 8 bytes at scattered places: {:.2} ms from the mapping ({:.2} us each), {:.2} ms from the PC's own memory ({sum:#x})",
            mapped * 1000.0,
            mapped * 1e6 / 20_000.0,
            own * 1000.0
        );
        // A copy of 16 bytes (a block being moved reads its old bytes) x 5,000.
        let began = std::time::Instant::now();
        let mut block = [0u8; 256];
        for i in 0..5_000usize {
            let at = (i * 524_309) % (BYTES - 256) & !15;
            // SAFETY: inside the mapping.
            unsafe { std::ptr::copy_nonoverlapping(data.add(at), block.as_mut_ptr(), 256) };
        }
        println!("5,000 reads of 256 bytes at scattered places: {:.2} ms ({})", began.elapsed().as_secs_f64() * 1000.0, block[0]);
        // Does the card see what the processor wrote? A copy on the card out
        // of the mapped buffer into one the processor reads, on a queue of
        // this test's own.
        let seen = (|| -> windows::core::Result<bool> {
            let (to, back) = host.shared_buffer(1 << 20).ok_or_else(windows::core::Error::empty)?;
            // SAFETY: plain object creation and a copy between live buffers.
            unsafe {
                let queue: ID3D12CommandQueue = host.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })?;
                let allocator: ID3D12CommandAllocator = host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                let list: ID3D12GraphicsCommandList = host.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                list.CopyBufferRegion(&to, 0, &buffer, 0, 1 << 20);
                list.Close()?;
                queue.ExecuteCommandLists(&[Some(list.cast()?)]);
                let fence: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
                queue.Signal(&fence, 1)?;
                let began = std::time::Instant::now();
                while fence.GetCompletedValue() < 1 && began.elapsed().as_secs() < 10 {
                    std::thread::yield_now();
                }
                let got = std::slice::from_raw_parts(back, 1 << 20);
                Ok(fence.GetCompletedValue() >= 1 && got[(64 << 10) + 4096..(64 << 10) + 8192] == pattern[4096..8192])
            }
        })();
        println!("the card copies out of it what the processor wrote: {seen:?}");
        // The card copies into it (as a batch of tellings does), and the
        // processor reads that back through the mapping.
        let into = (|| -> windows::core::Result<bool> {
            let (from, source) = host.shared_buffer(1 << 20).ok_or_else(windows::core::Error::empty)?;
            // SAFETY: plain object creation, the shared buffer's own mapping,
            // and a copy between live buffers.
            unsafe {
                for i in 0..1usize << 20 {
                    source.add(i).write((i * 13 + 5) as u8);
                }
                let queue: ID3D12CommandQueue = host.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })?;
                let allocator: ID3D12CommandAllocator = host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                let list: ID3D12GraphicsCommandList = host.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                list.CopyBufferRegion(&buffer, 96 << 20, &from, 0, 1 << 20);
                list.Close()?;
                queue.ExecuteCommandLists(&[Some(list.cast()?)]);
                let fence: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
                queue.Signal(&fence, 1)?;
                let began = std::time::Instant::now();
                while fence.GetCompletedValue() < 1 && began.elapsed().as_secs() < 10 {
                    std::thread::yield_now();
                }
                let got = std::slice::from_raw_parts(data.add(96 << 20), 1 << 20);
                Ok(fence.GetCompletedValue() >= 1 && got.iter().enumerate().all(|(i, &b)| b == (i * 13 + 5) as u8))
            }
        })();
        println!("the processor reads through the mapping what the card copied into it: {into:?}");
        // Small stores, as the title's: 100,000 of 64 bytes at scattered places
        // (last: they write over what the checks above compare).
        let began = std::time::Instant::now();
        for i in 0..100_000usize {
            let at = (i * 1_048_583) % (BYTES - 64) & !63;
            // SAFETY: inside the mapping.
            unsafe { std::ptr::copy_nonoverlapping(pattern.as_ptr(), data.add(at), 64) };
        }
        println!("100,000 stores of 64 bytes at scattered places: {:.1} ms", began.elapsed().as_secs_f64() * 1000.0);
        drop(buffer);
        // As `B` is made: a heap of that kind and a buffer placed in it.
        let extent = Extent { start: 0x2000_0000, p4: 0x2000_0000 + 0x1b0_0000, p5: 0x2000_0000 + 0x4a0_0000, end: 0x2000_0000 + BYTES as u64 };
        match make_as(&host.device, extent, (BYTES as u64).next_multiple_of(64 << 10), true) {
            Some(o) => println!("a heap of that kind with a buffer placed in it, unordered access, mapped at {:#x}: made", o.mapped),
            None => println!("a heap of that kind with a buffer placed in it: refused"),
        }
    }

    /// What is read back keeps within its limits, in the order read.
    #[test]
    fn what_is_read_back_keeps_within_its_limits() {
        let read = [(0x1000, 0x1100), (0x2000, 0x9000), (0xa000, 0xa010)];
        assert_eq!(verify_plan(&read, 0x1000, 0x10000, 0x4000), [(0, 0, 0x100), (0x1000, 0x100, 0x4000), (0x9000, 0x4100, 0x10)]);
        // The whole is bounded: the last stretch is cut, the rest left out.
        assert_eq!(verify_plan(&read, 0x1000, 0x180, 0x4000), [(0, 0, 0x100), (0x1000, 0x100, 0x80)]);
        assert!(verify_plan(&[], 0, 16, 16).is_empty());
    }

    /// The net looks at one sixteenth of the heap a submission.
    #[test]
    fn the_net_takes_a_sixteenth_in_turn() {
        let heap = (0x1000u64, 0x1600u64);
        let taken = [(0x1000, 0x1200), (0x1500, 0x2600)];
        // Stripes of 0x160: the first, one in the middle, the last.
        assert_eq!(sixteenth(&taken, heap, 0), [(0x1000, 0x1160)]);
        assert_eq!(sixteenth(&taken, heap, 1), [(0x1160, 0x1200)]);
        assert_eq!(sixteenth(&taken, heap, 2), []);
        assert_eq!(sixteenth(&taken, heap, 15 + 16), [(0x1000 + 15 * 0x160, 0x2600)]);
        let all: u64 = (0..16).flat_map(|t| sixteenth(&taken, heap, t)).map(|(a, b)| b - a).sum();
        assert_eq!(all, 0x200 + 0x1100, "all of what is taken in sixteen turns");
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
        changed_runs(&now, &mut mirror, 0x1000, LINE, 0, false, &mut runs);
        assert_eq!(runs, [(0x1000, 2 * LINE), (0x1000 + 3 * LINE, LINE + 10)]);
        assert_eq!(mirror, now);
        // Told again with nothing changed: nothing goes up (written back
        // twice in a frame, the second time is free).
        runs.clear();
        changed_runs(&now, &mut mirror, 0x1000, LINE, 0, false, &mut runs);
        assert!(runs.is_empty());
        // With a gap of a line two runs are one.
        now[0] = 9;
        now[2 * LINE] = 9;
        changed_runs(&now, &mut mirror, 0, LINE, LINE, false, &mut runs);
        assert_eq!(runs, [(0, 3 * LINE)]);
        // By dwords (write-combined memory): only the dwords that differ.
        let mut mirror = vec![0u8; 2 * LINE];
        let mut now = mirror.clone();
        now[5] = 1;
        now[6] = 1;
        now[60] = 2;
        now[64] = 3;
        runs.clear();
        changed_runs(&now, &mut mirror, 0, 4, 0, false, &mut runs);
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
                changed_runs(&self.title[at..at + len], &mut self.mirror[at..at + len], at, LINE, 0, false, &mut runs);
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
