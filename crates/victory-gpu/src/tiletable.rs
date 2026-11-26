//! A page table of our own for title memory that shows physical pages
//! without a view of them (`VICTORY_TILES_TABLE=1`; off by default).
//!
//! The title streams texture tiles into 64 KiB physical pages and shows each
//! at two addresses: a processor-side one (`XMemMapPhysicalPagesScatter`) and
//! the card's (`CopyPageMappingsBatchX`, `crate::queue`). On the console the
//! second only edits the card's page tables. The layer kept a real view for
//! every page at every address, a kernel unmap and map a page, and its own
//! readers stood behind those calls (`crate::maps`).
//!
//! Here a page of title address space can be the table's: the runtime notes
//! what it shows ([`hold`], [`Held::put`]) and maps nothing. The entry holds
//! where the page's bytes can be read: in the runtime's kept view of the whole
//! section the page lies in (`xmem.rs` `Section::window`, registered with
//! [`window`]), which is mapped for as long as the section lives, whatever the
//! title maps where.
//!
//! - **Readers go through the table.** [`touches`], [`for_pieces`],
//!   [`copy_out`], [`straight`]: the layer's reads of title memory
//!   (`crate::host` `read`, `copy_mapped`; the texture refresh) resolve an
//!   address page by page and read the section's view.
//! - **The address itself has no view, and a touch of it cannot go wrong.**
//!   Any access, the title's or ours, faults; [`fault`] (first in
//!   `crate::watch`'s handler) maps that one page from the table then and
//!   there, notes the instruction, tells the guards, and the instruction runs
//!   again. From then on the page is a view like any other until the runtime
//!   changes what it shows (it unmaps the view first: [`Held::real`]). The
//!   kernel does not fault into the handler, so what the runtime knows the
//!   kernel is about to write is mapped ahead ([`map_all`], from
//!   `crate::watch::writing`).
//! - **To the guards a page without a view is read-only** (`crate::watch`
//!   `protect_here`, `protect_alias`): nothing can write through it without
//!   the fault above, which opens it. So a texture placed over such pages is
//!   told of writes through the page's other views exactly as before, and of
//!   a change of what the page shows by the runtime's word
//!   (`crate::title_memory_unmapping`), in the title's call.
//!
//! What is not covered: a system call of the title's own, not one the runtime
//! implements, that hands the kernel an address in such a page (the call
//! fails where it worked before). Nothing seen does; the card's side of the
//! tiled heap is memory the title's processor code may not touch on the
//! console at all (it reserves it with no access for the processor).

use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{OnceLock, RwLock, RwLockReadGuard};

/// Bytes per page of the table: the console's.
pub const PAGE: usize = 64 << 10;

/// An entry: 0, a page that is not the table's (plain memory, as ever);
/// else [`TABLED`], the address its bytes are read at (a multiple of
/// [`PAGE`]), [`REAL`] if a view is mapped at the page's own address, and
/// [`BUSY`] while one thread changes it.
const TABLED: u64 = 1;
const REAL: u64 = 2;
const BUSY: u64 = 4;
const FLAGS: u64 = PAGE as u64 - 1;

/// Pages an allocated piece of the table holds (1 GiB of addresses), and the
/// pieces: addresses below 2^40, where the title's memory lies.
const PIECE_PAGES: usize = 1 << 14;
const PIECES: usize = 1 << 10;

struct Piece([AtomicU64; PIECE_PAGES]);

static TOP: [AtomicPtr<Piece>; PIECES] = [const { AtomicPtr::new(std::ptr::null_mut()) }; PIECES];

/// Whether any page was ever the table's, and the addresses they lay
/// between: what every reader asks first.
static ANY: AtomicBool = AtomicBool::new(false);
static LOW: AtomicUsize = AtomicUsize::new(usize::MAX);
static HIGH: AtomicUsize = AtomicUsize::new(0);

/// Whether the card's page-mapping copies are noted here instead of mapped
/// (`VICTORY_TILES_TABLE=1`).
pub fn on() -> bool {
    // Diagnostics: on and off by turns (`VICTORY_AB=<s>,VICTORY_TILES_TABLE`).
    // While off, mappings are made as ever; pages noted before stay noted
    // until the title changes them.
    #[cfg(feature = "diagnostics")]
    if let Some(on) = crate::ab::pick("VICTORY_TILES_TABLE") {
        if on {
            crate::watch::install();
        }
        return on;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("VICTORY_TILES_TABLE").is_ok_and(|v| v.trim() == "1");
        if on {
            // The fallback is a fault taken by the handler.
            crate::watch::install();
            tracing::info!(
                scatter = scatter(),
                "page mappings of the card are noted in a table of ours and mapped on a touch only (VICTORY_TILES_TABLE=1)"
            );
        }
        on
    })
}

/// Whether the title's scattered mappings of single pages
/// (`XMemMapPhysicalPagesScatter`) are noted here too, and mapped when first
/// touched (`VICTORY_TILES_TABLE_SCATTER=1`, with [`on`]).
///
/// NOT FOR USE as it stands. In the one run with it (`tiles-ab-s`,
/// 2026-11-26) the title died in loading, six seconds after it came on: the
/// layer's own decompression into an address destination of a streaming
/// request (`dstorage::into_destination`) wrote to a page of the
/// processor-side range that showed nothing; eight earlier touches by the
/// same code had been mapped. Not understood. And it has little to gain: the
/// title reads files and decompresses into those pages itself (in those six
/// seconds 2,793 of 5,992 noted pages were mapped again, by what is mapped
/// ahead of the kernel and by write faults of a decoder of the title's at
/// `+0x2157654`), so nearly every page noted is mapped soon after.
pub fn scatter() -> bool {
    #[cfg(feature = "diagnostics")]
    if let Some(scatter) = crate::ab::pick("VICTORY_TILES_TABLE_SCATTER") {
        return scatter && on();
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_TILES_TABLE_SCATTER").is_ok_and(|v| v.trim() == "1")) && on()
}

/// Whether the table is in use in this run, now or by turns: its calls are
/// counted for the line.
pub fn counted() -> bool {
    #[cfg(feature = "diagnostics")]
    if crate::ab::bit("VICTORY_TILES_TABLE").is_some() {
        return true;
    }
    on()
}

/// Whether what the table says a page shows is compared with what the
/// runtime told of its views (`crate::inplace`), for every page read through
/// the table by a texture's refresh (`VICTORY_TILES_TABLE_CHECK=1`). The two
/// are kept by different hands (the entry by the runtime's noting, the views
/// by its telling the GPU side): a page that is noted and unknown as a view
/// reads as "not mapped" to whoever asks how much of a texture is there.
pub(crate) fn checking() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_TILES_TABLE_CHECK").is_ok_and(|v| v.trim() == "1"))
}

/// The section and the offset in it that the table says the byte at `at`
/// shows; `None` if its page is not the table's.
pub fn noted(at: usize) -> Option<(usize, u64)> {
    let _held = reading();
    shown(at).and_then(|bytes| window_of(bytes as usize))
}

/// The section and the offset in it that the byte at `at` shows by the views
/// the runtime told the GPU side of (mapped or noted); `None` if none.
pub fn told(at: usize) -> Option<(usize, u64)> {
    crate::inplace::view_of(at)
}

/// [`checking`]: the pages of `[at, at + len)` that are the table's and that
/// the views tell otherwise of (or not at all) are counted, and the first
/// ones said.
pub(crate) fn check(at: usize, len: usize) {
    for page in at / PAGE..at.saturating_add(len).div_ceil(PAGE) {
        let page = page * PAGE;
        let Some(by_table) = noted(page) else {
            continue;
        };
        STATS[CHECKED].fetch_add(1, Relaxed);
        let by_views = told(page);
        if by_views != Some(by_table) && STATS[DIFFER].fetch_add(1, Relaxed) < 32 {
            tracing::warn!(
                page = format_args!("{page:#x}"),
                table = ?by_table,
                views = ?by_views,
                "tile table check: a page the table shows is told otherwise by the views (section, offset)"
            );
        }
    }
}

fn entry(at: usize) -> Option<&'static AtomicU64> {
    let piece = TOP.get(at >> 30)?.load(Acquire);
    // SAFETY: a piece, once made, lives for the run.
    unsafe { piece.as_ref() }.map(|p| &p.0[(at >> 16) & (PIECE_PAGES - 1)])
}

fn entry_made(at: usize) -> Option<&'static AtomicU64> {
    let top = TOP.get(at >> 30)?;
    if top.load(Acquire).is_null() {
        let layout = std::alloc::Layout::new::<Piece>();
        // SAFETY: a layout of non-zero size; zeros are valid entries.
        let made = unsafe { std::alloc::alloc_zeroed(layout) }.cast::<Piece>();
        if made.is_null() {
            return None;
        }
        if top.compare_exchange(std::ptr::null_mut(), made, AcqRel, Acquire).is_err() {
            // SAFETY: ours, and nobody saw it.
            unsafe { std::alloc::dealloc(made.cast(), layout) };
        }
    }
    entry(at)
}

/// An entry held by one thread ([`hold`]): nothing else reads or changes it
/// until this is put, cleared or dropped (dropped: as it was).
pub struct Held {
    entry: &'static AtomicU64,
    was: u64,
    at: usize,
}

/// Holds the entry of the page at `at` (a multiple of [`PAGE`]) to change
/// it. `None`: an address the table cannot hold (then the page is mapped as
/// ever). For a moment only, and with no access to the page meanwhile: a
/// fault at it waits for this.
pub fn hold(at: usize) -> Option<Held> {
    debug_assert!(at.is_multiple_of(PAGE));
    let entry = entry_made(at)?;
    Some(Held { entry, was: lock(entry), at })
}

fn lock(entry: &AtomicU64) -> u64 {
    loop {
        let now = entry.load(Acquire);
        if now & BUSY == 0 && entry.compare_exchange_weak(now, now | BUSY, AcqRel, Acquire).is_ok() {
            return now;
        }
        std::hint::spin_loop();
    }
}

impl Held {
    /// The page is the table's now.
    pub fn tabled(&self) -> bool {
        self.was & TABLED != 0
    }

    /// A view is mapped at the page's own address (after a touch): the
    /// caller unmaps it before it puts or clears the entry.
    pub fn real(&self) -> bool {
        self.was & REAL != 0
    }

    /// From now on the page shows the bytes at `bytes` (a multiple of
    /// [`PAGE`], inside a [`window`]), with no view at its own address.
    pub fn put(self, bytes: usize) {
        debug_assert!(bytes != 0 && bytes.is_multiple_of(PAGE));
        if self.was & TABLED == 0 {
            NOTED.fetch_add(1, Relaxed);
        }
        if self.was & REAL != 0 {
            MAPPED.fetch_sub(1, Relaxed);
        }
        LOW.fetch_min(self.at, Relaxed);
        HIGH.fetch_max(self.at + PAGE, Relaxed);
        ANY.store(true, Release);
        STATS[PUT].fetch_add(1, Relaxed);
        self.entry.store(bytes as u64 | TABLED, Release);
        std::mem::forget(self);
    }

    /// The page is the table's no more: plain memory (nothing there, or what
    /// the caller maps there next).
    pub fn clear(self) {
        if self.was & TABLED != 0 {
            NOTED.fetch_sub(1, Relaxed);
            STATS[CLEARED].fetch_add(1, Relaxed);
        }
        if self.was & REAL != 0 {
            MAPPED.fetch_sub(1, Relaxed);
        }
        self.entry.store(0, Release);
        std::mem::forget(self);
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.entry.store(self.was, Release);
    }
}

/// The entry of the page holding `at`, when nobody changes it.
fn settled(at: usize) -> u64 {
    let Some(entry) = entry(at) else {
        return 0;
    };
    loop {
        let now = entry.load(Acquire);
        if now & BUSY == 0 {
            return now;
        }
        std::hint::spin_loop();
    }
}

/// Whether any page was ever the table's (one load: what the readers ask
/// before anything else).
#[inline]
pub(crate) fn any() -> bool {
    ANY.load(Relaxed)
}

/// Whether the page holding `at` is the table's.
pub fn tabled(at: usize) -> bool {
    any() && settled(at) & TABLED != 0
}

/// Whether the page holding `at` is the table's and has no view at its own
/// address: an access to it faults (to the guards: read-only).
pub(crate) fn lazy(at: usize) -> bool {
    any() && settled(at) & (TABLED | REAL) == TABLED
}

/// Where the byte at `at` is read, if its page is the table's.
#[inline]
fn shown(at: usize) -> Option<*const u8> {
    let e = settled(at);
    (e & TABLED != 0).then(|| ((e & !FLAGS) as usize + (at & (PAGE - 1))) as *const u8)
}

/// Whether a page of `[at, at + len)` is the table's.
pub(crate) fn touches(at: usize, len: usize) -> bool {
    if !any() || len == 0 {
        return false;
    }
    let end = at.saturating_add(len);
    if end <= LOW.load(Relaxed) || at >= HIGH.load(Relaxed) {
        return false;
    }
    (at / PAGE..end.div_ceil(PAGE)).any(|page| settled(page * PAGE) & TABLED != 0)
}

/// `[at, at + len)` in pieces, in order: `f(offset, bytes, where)`, `where`
/// the address the piece is read at if its pages are the table's (pages that
/// follow each other there are one piece), `None` for a stretch of pages that
/// are not (read at their own address, as ever). The caller holds
/// [`reading`] for as long as it uses the addresses.
pub(crate) fn for_pieces(at: usize, len: usize, mut f: impl FnMut(usize, usize, Option<*const u8>)) {
    let end = at.saturating_add(len);
    let mut run: Option<(usize, usize, Option<*const u8>)> = None;
    let mut p = at;
    while p < end {
        let n = ((p / PAGE + 1) * PAGE).min(end) - p;
        let here = shown(p);
        run = match run {
            Some((from, bytes, was))
                if match (was, here) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a.wrapping_add(bytes) == b,
                    _ => false,
                } =>
            {
                Some((from, bytes + n, was))
            }
            Some((from, bytes, was)) => {
                f(from - at, bytes, was);
                Some((p, n, here))
            }
            None => Some((p, n, here)),
        };
        p += n;
    }
    if let Some((from, bytes, was)) = run {
        f(from - at, bytes, was);
    }
}

/// The views the table's bytes are read in ([`window`]): base, bytes and the
/// section's handle. A handful (the title makes its pool in one piece).
struct Window {
    base: AtomicUsize,
    len: AtomicUsize,
    section: AtomicUsize,
}

static WINDOWS: [Window; 64] =
    [const { Window { base: AtomicUsize::new(0), len: AtomicUsize::new(0), section: AtomicUsize::new(0) } }; 64];

/// Held shared by who reads the table's bytes, alone by [`window_gone`].
static READING: RwLock<()> = RwLock::new(());

/// What a reader of the table's bytes holds ([`reading`]).
pub(crate) struct Reading(#[allow(dead_code)] RwLockReadGuard<'static, ()>);

/// For reading at the addresses the table gives: until what it returns is
/// dropped no view they lie in is unmapped. Not to be taken twice by one
/// thread.
pub(crate) fn reading() -> Reading {
    Reading(READING.read().unwrap_or_else(|e| e.into_inner()))
}

/// The runtime keeps a view of all of `section` (its handle) at
/// `[base, base + len)`: entries may name addresses in it. False if there is
/// no room to note it (then its pages are mapped as ever).
pub fn window(base: usize, len: usize, section: usize) -> bool {
    if base == 0 {
        return false;
    }
    if WINDOWS.iter().any(|w| w.base.load(Acquire) == base) {
        return true;
    }
    static REGISTER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = REGISTER.lock().unwrap_or_else(|e| e.into_inner());
    if WINDOWS.iter().any(|w| w.base.load(Acquire) == base) {
        return true;
    }
    for w in &WINDOWS {
        if w.base.load(Acquire) == 0 {
            w.len.store(len, Release);
            w.section.store(section, Release);
            w.base.store(base, Release);
            return true;
        }
    }
    false
}

/// The runtime is about to unmap the view at `base` ([`window`]); no entry
/// names an address in it any more. Returns when no reader is in it.
pub fn window_gone(base: usize) {
    if base == 0 || !WINDOWS.iter().any(|w| w.base.load(Acquire) == base) {
        return;
    }
    let _alone = READING.write().unwrap_or_else(|e| e.into_inner());
    for w in &WINDOWS {
        if w.base.load(Acquire) == base {
            w.base.store(0, Release);
        }
    }
}

/// The section and the offset in it of the bytes at `bytes`.
fn window_of(bytes: usize) -> Option<(usize, u64)> {
    WINDOWS.iter().find_map(|w| {
        let base = w.base.load(Acquire);
        (base != 0 && bytes >= base && bytes - base < w.len.load(Acquire)).then(|| (w.section.load(Acquire), (bytes - base) as u64))
    })
}

/// Copies `n` bytes of the table's from `from` (an address [`for_pieces`]
/// gave) to `to`; false if they could not be read (a view that went).
///
/// # Safety
/// `to` is `n` writable bytes of the caller's, or title memory (a fault there
/// fails the copy when [`crate::safecopy`] is on).
pub(crate) unsafe fn copy(to: *mut u8, from: *const u8, n: usize, stream: bool) -> bool {
    STATS[READ].fetch_add(n as u64, Relaxed);
    if !crate::safecopy::on() {
        // SAFETY: the caller's; the source is a view held by [`reading`].
        unsafe { std::ptr::copy(from, to, n) };
        return true;
    }
    // SAFETY: the caller's; a fault leaves through the copy's failing exit.
    unsafe {
        if stream {
            crate::safecopy::copy_streaming(to, from, n)
        } else {
            crate::safecopy::copy(to, from, n)
        }
    }
}

/// Copies `n` bytes from `from` into the table's bytes at `to` (an address
/// [`for_pieces`] gave): a write to the page the table shows, with no view
/// at the page's own address. False if it could not be written.
///
/// # Safety
/// `from` is `n` readable bytes (title memory fails the copy when
/// [`crate::safecopy`] is on); the caller holds [`reading`].
pub(crate) unsafe fn put_in(to: *mut u8, from: *const u8, n: usize) -> bool {
    STATS[WRITTEN].fetch_add(n as u64, Relaxed);
    if !crate::safecopy::on() {
        // SAFETY: the caller's; the destination is a view held by [`reading`].
        unsafe { std::ptr::copy(from, to, n) };
        return true;
    }
    // SAFETY: the caller's; a fault leaves through the copy's failing exit.
    unsafe { crate::safecopy::copy(to, from, n) }
}

/// Copies title memory `[at, at + len)` to `dst`, the table's pages from
/// where the table reads them, the others with `plain(source, destination,
/// bytes)`. False as soon as a piece cannot be read (then some may have been
/// copied): what a read at the addresses themselves, all of them mapped,
/// would have done.
///
/// # Safety
/// `dst` is as [`copy`]'s `to`, `len` bytes.
pub(crate) unsafe fn copy_out(dst: *mut u8, at: usize, len: usize, mut plain: impl FnMut(*const u8, *mut u8, usize) -> bool) -> bool {
    let _held = reading();
    let mut all = true;
    for_pieces(at, len, |offset, n, bytes| {
        if !all {
            return;
        }
        let to = dst.wrapping_add(offset);
        all = match bytes {
            // SAFETY: the caller's.
            Some(from) => unsafe { copy(to, from, n, false) },
            None => plain((at + offset) as *const u8, to, n),
        };
    });
    all
}

/// All of `[at, at + len)` where it can be read in one piece: every page of
/// it is the table's, and their bytes follow each other. With what keeps
/// the address good.
pub(crate) fn straight(at: usize, len: usize) -> Option<(Reading, *const u8)> {
    if len == 0 || !touches(at, 1) {
        return None;
    }
    let held = reading();
    let mut whole = None;
    let mut pieces = 0;
    for_pieces(at, len, |_, _, bytes| {
        pieces += 1;
        whole = bytes;
    });
    let from = whole.filter(|_| pieces == 1)?;
    STATS[READ].fetch_add(len as u64, Relaxed);
    STATS[STRAIGHT].fetch_add(len as u64, Relaxed);
    Some((held, from))
}

/// Maps a view of the table's bytes at the page's own address. With the
/// entry held.
fn map_view(at: usize, bytes: usize) -> bool {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_PRESERVE_PLACEHOLDER, MEM_RELEASE, MEM_REPLACE_PLACEHOLDER, MapViewOfFile3, PAGE_READWRITE,
        UnmapViewOfFile2, VirtualAlloc, VirtualFree,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let Some((section, offset)) = window_of(bytes) else {
        return false;
    };
    let map = || {
        // SAFETY: maps the section over a placeholder of title address space
        // that the runtime keeps free for this page; acts only on one.
        unsafe {
            MapViewOfFile3(
                section as _,
                GetCurrentProcess(),
                at as *const _,
                offset,
                PAGE,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            )
        }
    };
    let mut view = map();
    if view.Value as usize != at {
        // Not a placeholder of the page's own yet: cut out of the larger one.
        // SAFETY: acts only on a placeholder.
        unsafe { VirtualFree(at as *mut _, PAGE, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER) };
        view = map();
    }
    if view.Value as usize != at {
        return false;
    }
    // (A page of a reserved section is committed when first shown; one that
    // is committed already takes this as nothing.)
    // SAFETY: the view just mapped.
    if unsafe { VirtualAlloc(at as *const _, PAGE, MEM_COMMIT, PAGE_READWRITE) }.is_null() {
        // SAFETY: the view just mapped, back to a placeholder.
        unsafe { UnmapViewOfFile2(GetCurrentProcess(), view, MEM_PRESERVE_PLACEHOLDER) };
        return false;
    }
    true
}

/// What became of a page that was to be mapped.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Touch {
    /// Not the table's.
    Plain,
    /// Mapped now.
    Mapped,
    /// A view was there already.
    Real,
    /// The host refused.
    Failed,
}

fn touch(at: usize) -> Touch {
    let page = at & !(PAGE - 1);
    let Some(entry) = entry(page) else {
        return Touch::Plain;
    };
    if entry.load(Acquire) & (TABLED | BUSY) == 0 {
        return Touch::Plain;
    }
    let was = lock(entry);
    let (now, done) = if was & TABLED == 0 {
        (was, Touch::Plain)
    } else if was & REAL != 0 {
        (was, Touch::Real)
    } else if map_view(page, (was & !FLAGS) as usize) {
        MAPPED.fetch_add(1, Relaxed);
        (was | REAL, Touch::Mapped)
    } else {
        REFUSED.fetch_add(1, Relaxed);
        (was, Touch::Failed)
    };
    entry.store(now, Release);
    done
}

/// From the exception handler of `crate::watch`, first: whether the
/// exception is an access to a page of the table's, taken here (the page is
/// mapped; the caller lets the instruction run again). `information`: the
/// exception's (0: a read, 1: a write; the address); `instruction`: where.
pub(crate) fn fault(code: i32, parameters: u32, information: &[usize], instruction: usize) -> bool {
    const ACCESS_VIOLATION: i32 = 0xC000_0005_u32 as i32;
    if !any() || code != ACCESS_VIOLATION || parameters < 2 || information[0] > 1 {
        return false;
    }
    let (write, at) = (information[0] == 1, information[1]);
    match touch(at) {
        Touch::Plain | Touch::Failed => false,
        Touch::Mapped => {
            STATS[FAULTS].fetch_add(1, Relaxed);
            STATS[WRITES].fetch_add(u64::from(write), Relaxed);
            site(instruction);
            // It can be written without a fault from now on.
            crate::watch::tabled_page_mapped(at & !(PAGE - 1));
            true
        }
        // Another thread mapped it since this one faulted: again. (A view
        // that is there and read-only is the guards' to open.)
        Touch::Real => accessible(at, write),
    }
}

/// Whether `at` is in a committed view that can be read (`write`: written).
fn accessible(at: usize, write: bool) -> bool {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_READONLY, PAGE_READWRITE, VirtualQuery};
    // SAFETY: plain data filled in by the query.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out pointer of the right size.
    let n = unsafe { VirtualQuery(at as *const _, &mut info, size_of_val(&info)) };
    n != 0 && info.State == MEM_COMMIT && (info.Protect == PAGE_READWRITE || !write && info.Protect == PAGE_READONLY)
}

/// Maps the table's pages of `[at, at + len)` at their own addresses: the
/// kernel is about to read or write there, which does not fault into the
/// handler. The caller tells the guards (it is `crate::watch`).
pub(crate) fn map_all(at: usize, len: usize) {
    if !touches(at, len) {
        return;
    }
    for page in at / PAGE..at.saturating_add(len).div_ceil(PAGE) {
        if touch(page * PAGE) == Touch::Mapped {
            STATS[KERNEL].fetch_add(1, Relaxed);
            crate::watch::tabled_page_mapped(page * PAGE);
        }
    }
}

/// Reads title memory `[at, at + out.len())` as the layer's readers do: the
/// table's pages where the table reads them, the others at their own
/// addresses. False if a page of it is not there (then some of `out` may be
/// written). For the runtime's tests of what a noted page shows.
pub fn read(at: usize, out: &mut [u8]) -> bool {
    crate::host::read_into(at as *const u8, out)
}

/// The handler that maps a page when it is touched is in place (as it is
/// once [`on`] was asked with the switch set).
pub fn ready() {
    crate::watch::install();
}

/// A placeholder of `bytes` below 2^40, where the title's memory lies and
/// the table reaches.
#[cfg(test)]
pub(crate) fn placeholder_low(bytes: usize) -> usize {
    use windows_sys::Win32::System::Memory::{
        MEM_ADDRESS_REQUIREMENTS, MEM_EXTENDED_PARAMETER, MEM_RESERVE, MEM_RESERVE_PLACEHOLDER, MemExtendedParameterAddressRequirements,
        PAGE_NOACCESS, VirtualAlloc2,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut requirements = MEM_ADDRESS_REQUIREMENTS {
        LowestStartingAddress: (1usize << 32) as *mut _,
        HighestEndingAddress: ((1usize << 40) - 1) as *mut _,
        Alignment: 0,
    };
    let mut parameter = MEM_EXTENDED_PARAMETER::default();
    parameter.Anonymous1._bitfield = MemExtendedParameterAddressRequirements as u64;
    parameter.Anonymous2.Pointer = (&raw mut requirements).cast();
    // SAFETY: a reservation of the test's own; the parameter outlives the call.
    let at = unsafe {
        VirtualAlloc2(GetCurrentProcess(), std::ptr::null(), bytes, MEM_RESERVE | MEM_RESERVE_PLACEHOLDER, PAGE_NOACCESS, &mut parameter, 1)
    } as usize;
    assert_ne!(at, 0);
    at
}

/// The runtime took the view at the table's page `at` away again (it is
/// about to change what the page shows): counted.
pub fn unmapped_again() {
    STATS[UNMAPPED].fetch_add(1, Relaxed);
}

/// The title's thread spent `ns` in a call of `pages` pages that the table
/// took (`scatter`: `XMemMapPhysicalPagesScatter`; else the card's copies).
pub fn called(scatter: bool, pages: usize, ns: u64) {
    let base = if scatter { SCATTERS } else { COPIES };
    STATS[base].fetch_add(1, Relaxed);
    STATS[base + 1].fetch_add(pages as u64, Relaxed);
    STATS[base + 2].fetch_add(ns, Relaxed);
}

/// Pages that are the table's now, and of them those with a view (touched).
static NOTED: AtomicU64 = AtomicU64::new(0);
static MAPPED: AtomicU64 = AtomicU64::new(0);
/// Touches of a page of the table's that the host would not map, since the
/// start (the access then goes on as it would without the table: it fails).
static REFUSED: AtomicU64 = AtomicU64::new(0);

/// Pages that are the table's now, and of them those mapped after a touch.
pub fn pages() -> (u64, u64) {
    (NOTED.load(Relaxed), MAPPED.load(Relaxed))
}

/// Since the last frame-rate line: entries put and cleared; pages mapped on
/// a fault, of them by a write, pages mapped ahead of the kernel, views
/// unmapped again in the title's calls; bytes read through the table, of
/// them in place; then calls, pages and nanoseconds of the card's copies and
/// of the scattered mappings; last, bytes written through the table.
static STATS: [AtomicU64; 17] = [const { AtomicU64::new(0) }; 17];
const PUT: usize = 0;
const CLEARED: usize = 1;
const FAULTS: usize = 2;
const WRITES: usize = 3;
const KERNEL: usize = 4;
const UNMAPPED: usize = 5;
const READ: usize = 6;
const STRAIGHT: usize = 7;
const COPIES: usize = 8;
const SCATTERS: usize = 11;
const WRITTEN: usize = 14;
/// Pages compared with the views ([`check`]), and those that differed: since
/// the start (not taken by the line).
const CHECKED: usize = 15;
const DIFFER: usize = 16;

/// The instructions that touched a page of the table's: address, touches
/// since the start, and of them those the line has said.
static SITES: [(AtomicUsize, AtomicU64, AtomicU64); 128] =
    [const { (AtomicUsize::new(0), AtomicU64::new(0), AtomicU64::new(0)) }; 128];

/// Notes a touch by `instruction`. From the handler: no lock, no allocation.
fn site(instruction: usize) {
    let start = (instruction >> 2) % SITES.len();
    for k in 0..SITES.len() {
        let slot = &SITES[(start + k) % SITES.len()];
        let there = slot.0.load(Acquire);
        let mine = there == instruction
            || there == 0
                && match slot.0.compare_exchange(0, instruction, AcqRel, Acquire) {
                    Ok(_) => true,
                    Err(now) => now == instruction,
                };
        if mine {
            slot.1.fetch_add(1, Relaxed);
            return;
        }
    }
}

/// `<module file>+<offset>` of an instruction.
fn name_of(at: usize) -> String {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
        GetModuleHandleExW,
    };
    let mut module = std::ptr::null_mut();
    // SAFETY: looks up the module holding the address, without a reference.
    let found = unsafe {
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, at as *const u16, &mut module)
    };
    if found == 0 {
        return format!("{at:#x} (no module)");
    }
    let mut path = [0u16; 512];
    // SAFETY: a module handle just found and a buffer of its length.
    let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
    let path = String::from_utf16_lossy(&path[..n]);
    let file = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_owned();
    format!("{file}+{:#x}", at - module as usize)
}

/// The instructions that touched since the line last said them, most
/// touches first: `(instruction, touches since, touches in all)`.
fn sites_since() -> Vec<(usize, u64, u64)> {
    let mut out: Vec<(usize, u64, u64)> = SITES
        .iter()
        .filter_map(|(at, all, said)| {
            let (at, all) = (at.load(Acquire), all.load(Relaxed));
            let since = all - said.swap(all, Relaxed).min(all);
            (at != 0 && since != 0).then_some((at, since, all))
        })
        .collect();
    out.sort_by_key(|s| std::cmp::Reverse(s.1));
    out
}

/// For the frame-rate line: said when the table is in use.
pub(crate) fn line(frames: f64) {
    if !counted() {
        return;
    }
    let s: [u64; 15] = std::array::from_fn(|i| STATS[i].swap(0, Relaxed));
    let (noted, mapped) = pages();
    if s.iter().all(|&n| n == 0) && noted == 0 {
        return;
    }
    let checked = if checking() {
        format!(
            "; checked against the views since the start: {} pages, {} differed",
            STATS[CHECKED].load(Relaxed),
            STATS[DIFFER].load(Relaxed)
        )
    } else {
        String::new()
    };
    let refused = REFUSED.load(Relaxed);
    let checked = if refused != 0 { format!("{checked}; {refused} TOUCHES THE HOST WOULD NOT MAP") } else { checked };
    let per = |i: usize| s[i] as f64 / frames;
    let ms = |i: usize| s[i] as f64 / 1e6 / frames;
    let sites: Vec<String> = sites_since().iter().take(16).map(|&(at, since, all)| format!("{} {since} ({all} in all)", name_of(at))).collect();
    tracing::info!(
        "tile table per frame (VICTORY_TILES_TABLE {}, scattered mappings {}): the card's copies {:.1} calls, {:.0} pages asked, {:.3} ms of the \
         title's thread; scattered mappings {:.1} calls, {:.0} pages, {:.3} ms; {:.0} pages noted, {:.0} let go; {:.1} pages mapped on a fault \
         ({:.1} by a write), {:.1} ahead of the kernel, {:.1} views unmapped again in the calls; {:.2} MB read through the table ({:.2} in place), \
         {:.2} MB written through it; now {noted} pages noted, {mapped} of them mapped{checked}; touched by: {}",
        if on() { "on" } else { "off now" },
        if scatter() { "noted too" } else { "mapped as ever" },
        per(COPIES),
        per(COPIES + 1),
        ms(COPIES + 2),
        per(SCATTERS),
        per(SCATTERS + 1),
        ms(SCATTERS + 2),
        per(PUT),
        per(CLEARED),
        per(FAULTS),
        per(WRITES),
        per(KERNEL),
        per(UNMAPPED),
        per(READ) / 1048576.0,
        per(STRAIGHT) / 1048576.0,
        per(WRITTEN) / 1048576.0,
        if sites.is_empty() { "nothing".to_owned() } else { sites.join("; ") }
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_WRITE, MEM_RELEASE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile,
        UnmapViewOfFile2, VirtualFree,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    /// A section of `pages` pages with a view of all of it, registered, and a
    /// placeholder of as many pages below 2^40.
    struct World {
        section: usize,
        window: usize,
        heap: usize,
        pages: usize,
    }

    impl World {
        fn new(pages: usize) -> World {
            let size = pages * PAGE;
            // SAFETY: (all of it) plain calls on memory of the test's own.
            unsafe {
                let section = CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE, 0, size as u32, std::ptr::null());
                assert!(!section.is_null());
                let view = MapViewOfFile(section, FILE_MAP_WRITE, 0, 0, size).Value as usize;
                assert_ne!(view, 0);
                for p in 0..pages {
                    std::slice::from_raw_parts_mut((view + p * PAGE) as *mut u8, PAGE).fill(p as u8 + 1);
                }
                let heap = placeholder_low(size);
                assert!(window(view, size, section as usize));
                World { section: section as usize, window: view, heap, pages }
            }
        }

        fn at(&self, page: usize) -> usize {
            self.heap + page * PAGE
        }

        fn bytes(&self, page: usize) -> usize {
            self.window + page * PAGE
        }

        /// As the runtime changes an entry: the view, if one is there,
        /// unmapped first.
        fn show(&self, page: usize, source: Option<usize>) {
            let held = hold(self.at(page)).expect("below 2^40");
            if held.real() {
                // SAFETY: a view the table mapped.
                unsafe {
                    UnmapViewOfFile2(
                        GetCurrentProcess(),
                        MEMORY_MAPPED_VIEW_ADDRESS { Value: self.at(page) as *mut _ },
                        windows_sys::Win32::System::Memory::MEM_PRESERVE_PLACEHOLDER,
                    )
                };
            }
            match source {
                Some(source) => held.put(self.bytes(source)),
                None => held.clear(),
            }
        }
    }

    impl Drop for World {
        fn drop(&mut self) {
            for page in 0..self.pages {
                self.show(page, None);
            }
            window_gone(self.window);
            // SAFETY: the test's own view, section and placeholders.
            unsafe {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.window as *mut _ });
                CloseHandle(self.section as _);
                for page in 0..self.pages {
                    VirtualFree(self.at(page) as *mut _, 0, MEM_RELEASE);
                }
                VirtualFree(self.heap as *mut _, 0, MEM_RELEASE);
            }
        }
    }

    #[inline(never)]
    fn read_at(at: usize) -> u8 {
        // SAFETY: an address the handler maps a page at.
        unsafe { std::ptr::read_volatile(at as *const u8) }
    }

    #[inline(never)]
    fn write_at(at: usize, v: u8) {
        // SAFETY: as above.
        unsafe { std::ptr::write_volatile(at as *mut u8, v) }
    }

    /// Pieces follow the table: pages that follow each other where they are
    /// read are one piece, plain pages between them another.
    #[test]
    fn pieces_follow_the_table() {
        let w = World::new(8);
        w.show(0, Some(3));
        w.show(1, Some(4));
        w.show(2, Some(6));
        w.show(4, Some(0));
        let mut seen = Vec::new();
        for_pieces(w.at(0) + 100, 5 * PAGE, |offset, n, bytes| seen.push((offset, n, bytes.map(|b| b as usize))));
        assert_eq!(
            seen,
            [
                (0, 2 * PAGE - 100, Some(w.bytes(3) + 100)),
                (2 * PAGE - 100, PAGE, Some(w.bytes(6))),
                (3 * PAGE - 100, PAGE, None),
                (4 * PAGE - 100, PAGE, Some(w.bytes(0))),
                (5 * PAGE - 100, 100, None),
            ]
        );
        assert!(touches(w.at(3) - 1, 2) && !touches(w.at(3), PAGE) && touches(w.at(3), PAGE + 1));
        assert!(lazy(w.at(1) + 5) && !lazy(w.at(3)) && tabled(w.at(4)) && !tabled(w.at(5)));
        // In one piece only where the bytes follow each other.
        assert_eq!(straight(w.at(0) + 7, 2 * PAGE - 7).map(|s| s.1 as usize), Some(w.bytes(3) + 7));
        assert!(straight(w.at(0), 3 * PAGE).is_none() && straight(w.at(3), 10).is_none());
    }

    /// A read through the table gives the bytes of the pages shown, fails
    /// where a plain page between them is not there, and a touch of the
    /// address itself maps the page: the same bytes, and a write through it
    /// lands in the page that is shown. A change of what the page shows after
    /// the touch shows the new page, both ways.
    #[test]
    fn reads_and_touches_see_what_the_table_shows() {
        crate::watch::install();
        assert!(crate::safecopy::on());
        let w = World::new(6);
        w.show(0, Some(5));
        w.show(1, Some(2));
        let mut out = vec![0u8; 2 * PAGE];
        let plain = |from: *const u8, to: *mut u8, n: usize| unsafe { crate::safecopy::copy(to, from, n) };
        // SAFETY: (here and below) the vector's bytes.
        assert!(unsafe { copy_out(out.as_mut_ptr(), w.at(0), 2 * PAGE, plain) });
        assert!(out[..PAGE].iter().all(|&b| b == 6) && out[PAGE..].iter().all(|&b| b == 3));
        // A page that is not the table's, and not mapped, fails the read.
        assert!(!unsafe { copy_out(out.as_mut_ptr(), w.at(1), 2 * PAGE, plain) });
        // The touch: mapped, noted, the same bytes.
        let before = STATS[FAULTS].load(Relaxed);
        assert_eq!(read_at(w.at(1) + 77), 3);
        assert!(STATS[FAULTS].load(Relaxed) > before && !lazy(w.at(1)) && tabled(w.at(1)));
        assert_eq!(read_at(w.at(1) + PAGE - 1), 3);
        // A write through the address, never touched before: in the page shown.
        write_at(w.at(0) + 9, 0xab);
        assert_eq!(read_at(w.bytes(5) + 9), 0xab);
        assert!(unsafe { copy_out(out.as_mut_ptr(), w.at(0), PAGE, plain) });
        assert_eq!(out[9], 0xab);
        // Changed after the touch: the view goes first, and both ways show
        // the new page; unmapped, the address faults for good.
        w.show(1, Some(4));
        assert!(lazy(w.at(1)));
        assert!(unsafe { copy_out(out.as_mut_ptr(), w.at(1), PAGE, plain) });
        assert!(out[..PAGE].iter().all(|&b| b == 5));
        assert_eq!(read_at(w.at(1) + 3), 5);
        w.show(1, None);
        assert!(!tabled(w.at(1)));
        assert!(!unsafe { copy_out(out.as_mut_ptr(), w.at(1), 16, plain) });
        // Ahead of the kernel: mapped without a fault.
        w.show(2, Some(1));
        map_all(w.at(2) + 5, 10);
        assert!(tabled(w.at(2)) && !lazy(w.at(2)));
        assert!(sites_since().iter().any(|s| s.1 >= 1));
    }

    /// Threads that touch the same pages while another changes what they
    /// show never see a page that was not shown at some moment, and every
    /// page ends as the table says.
    #[test]
    fn touches_beside_changes_see_a_page_that_was_shown() {
        crate::watch::install();
        let w = std::sync::Arc::new(World::new(8));
        for page in 0..4 {
            w.show(page, Some(4 + page));
        }
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let reads = std::sync::Arc::new(AtomicU64::new(0));
        let readers: Vec<_> = (0..3)
            .map(|_| {
                let (w, stop, reads) = (w.clone(), stop.clone(), reads.clone());
                std::thread::spawn(move || {
                    let mut seen = 0u64;
                    while !stop.load(Relaxed) {
                        for page in 0..4 {
                            let mut byte = [0u8];
                            // SAFETY: our byte; the source fails or is read.
                            if unsafe { crate::safecopy::copy(byte.as_mut_ptr(), (w.at(page) + 11) as *const u8, 1) } {
                                // One of the two pages it is ever shown as.
                                assert!(byte[0] as usize == 4 + page + 1 || byte[0] as usize == page + 1, "page {page} read {}", byte[0]);
                                seen += 1;
                                reads.fetch_add(1, Relaxed);
                            }
                        }
                    }
                    seen
                })
            })
            .collect();
        // Until the readers have met many changes (an even number of rounds:
        // the last one shows the pages they began with).
        let began = std::time::Instant::now();
        let mut round = 0;
        while round < 300 || reads.load(Relaxed) < 20_000 && began.elapsed().as_secs() < 20 || round % 2 == 1 {
            for page in 0..4 {
                w.show(page, Some(if round % 2 == 0 { page } else { 4 + page }));
            }
            round += 1;
        }
        stop.store(true, Relaxed);
        let seen: u64 = readers.into_iter().map(|r| r.join().unwrap()).sum();
        assert!(seen > 0);
        for page in 0..4 {
            assert_eq!(read_at(w.at(page) + 1), 4 + page as u8 + 1);
        }
    }
}
