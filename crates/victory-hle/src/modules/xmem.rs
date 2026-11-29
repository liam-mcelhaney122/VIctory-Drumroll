//! `xmem.dll`: console memory, served from host memory. The GPU side works
//! from CPU addresses (unified memory), so memory types and bandwidth
//! classes change nothing here; what constrains addresses (alignment,
//! 2 MiB pages, address-bit limits) is honoured.
#![allow(non_snake_case)]
// Title code calls these through its import table, passing pointers the real
// API would trust.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::alloc::{Layout, alloc, dealloc};
use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_COMMITMENT_LIMIT, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, MEM_ADDRESS_REQUIREMENTS, MEM_COMMIT, MEM_EXTENDED_PARAMETER,
    MEM_PRESERVE_PLACEHOLDER, MEM_RELEASE, MEM_REPLACE_PLACEHOLDER, MEM_RESERVE,
    MEM_RESERVE_PLACEHOLDER, MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile3,
    MemExtendedParameterAddressRequirements, PAGE_NOACCESS, PAGE_READWRITE, SEC_COMMIT,
    SEC_RESERVE, UnmapViewOfFile2, VirtualAlloc, VirtualAlloc2, VirtualFree, VirtualQueryEx,
};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetPerformanceInfo, K32GetProcessMemoryInfo, PERFORMANCE_INFORMATION,
    PROCESS_MEMORY_COUNTERS,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::core::BOOL;

use crate::{HleModule, hle_export};

const MIB: usize = 1 << 20;

/// Whether we run under Wine (its ntdll exports `wine_get_version`).
pub(crate) fn on_wine() -> bool {
    static WINE: LazyLock<bool> = LazyLock::new(|| {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
        // SAFETY: plain lookups in ntdll, always loaded.
        unsafe {
            let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
            !ntdll.is_null() && GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_some()
        }
    });
    *WINE
}

/// Standard memory the title has handed to the system.
static TRANSFERRED: AtomicUsize = AtomicUsize::new(0);

// Console additions to the host's flags.
/// 2 MiB pages; the host reads this bit as large pages, which need a
/// privilege.
const PAGES_2M: u32 = 0x2000_0000;
/// With `PAGES_2M`: 64 KiB pages; the host reads it as AWE memory.
const PAGES_64K_BIT: u32 = 0x40_0000;
const PAGES_64K: u32 = PAGES_2M | PAGES_64K_BIT;
/// The host's protection constants and `PAGE_GUARD`. Above them the console
/// adds GPU access bits (0x800-0x40000). Write-combining and uncached are
/// dropped too: our GPU side reads this memory through the CPU.
const HOST_PROTECTION: u32 = 0x1ff;
/// XMem flags of memory both processors reach: all of ours.
const GRAPHICS: u64 = 3;
/// XMem flag bit of 32-bit graphics memory.
const ADDRESS_32BIT: u64 = 4;
/// The host's write watching (not in windows-sys' memory module).
const MEM_WRITE_WATCH: u32 = 0x20_0000;
/// The console's protection bits of GPU access (`PAGE_GRAPHICS_*`, 0x800 to
/// 0x40000; the kit's `xmem.h` names 0x40000 at line 32, its documentation
/// the rest).
const GRAPHICS_PROTECTION: u32 = 0x7_f800;

/// Whether memory the title asks for with XMem flags `flags` and protection
/// `protect` can never be reached by the card: the flags' low two bits say
/// `XMEM_CPU` (1; `XMEM_GRAPHICS` is 3, `XMEM_GRAPHICS_32BIT_ADDRESS` 7: the
/// kit's `xmem.h` lines 59-61) and no GPU protection bit is asked. Such memory
/// is never a host copy's, so the write watch is never asked about it for one;
/// GPU protection is only allowed on memory allocated as graphics memory (the
/// kit's documentation of `XMemVirtualAlloc`), so it stays so.
fn processor_only(flags: u64, protect: u32) -> bool {
    flags & GRAPHICS == 1 && protect & GRAPHICS_PROTECTION == 0
}

/// `VICTORY_UNWATCHED_CPU=1` (off by default): processor-only memory
/// ([`processor_only`]) is allocated without the write watch. An asking of it
/// is the tripwire's (`victory_gpu::title_memory_unwatched`): counted on the
/// port line, named in the log, answered "every page written".
fn unwatched_cpu() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_UNWATCHED_CPU").is_ok_and(|v| v.trim() == "1"))
}

/// The addresses XMem `flags` allow, first and last: the low 4 GiB for
/// 32-bit memory; else from 4 GiB (kept for 32-bit requests, which the
/// title's big pools would otherwise crowd out) up to 46 down to 40 bits
/// from the field at bit 12, or 40 bits without one: the console keeps
/// title memory there, and its ray-tracing structures must be (
/// the title's BVH builder refuses one above; the title asks for its GPU heap
/// with no field). Decision 0001.
fn address_range(flags: u64) -> (usize, usize) {
    let bits = match (flags & ADDRESS_32BIT, flags >> 12 & 7) {
        (0, 0) => 40,
        (0, field) => 47 - field,
        _ => return (0, u32::MAX as usize),
    };
    (1 << 32, (1 << bits) - 1)
}

/// `VICTORY_WORKING_SET_MAX_MB`: a hard ceiling on the process's working set
/// (unset or 0: none), set once, when the title first asks for memory.
/// Ported from the perf line (`ef42072b7`), where 12000 held the title at
/// 11.8 GB resident (peak 12,002 MB) against 14.6 GB without it.
///
/// What Windows does with it: the working set never grows past the ceiling;
/// to take in a page beyond it, Windows first takes out the pages the
/// process used least lately. Nothing is lost and nothing is charged
/// differently: a page taken out goes to the standby list (to the modified
/// list first if written), and touching it again is a soft fault while it is
/// still in memory, a read from the page file once the system reused it.
///
/// What it cannot take out: pages locked into memory, which count against
/// the ceiling all the same. In this tree that is the in-place heaps
/// (`VICTORY_INPLACE`, off by default; opening one locks every page of it,
/// at most `VICTORY_INPLACE_MB`, 4096 by default): keep the ceiling well
/// above what is in place. Nothing else here locks pages (no `VirtualLock`,
/// no large pages, no `MEM_RESET`); the driver's own locked memory is not
/// in the process's working set.
fn limit_working_set() {
    use windows_sys::Win32::System::Memory::{
        GetProcessWorkingSetSizeEx, QUOTA_LIMITS_HARDWS_MAX_ENABLE, QUOTA_LIMITS_HARDWS_MIN_DISABLE,
        SetProcessWorkingSetSizeEx,
    };
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let Some(max) = working_set_max() else {
            return;
        };
        let (mut min, mut was, mut flags) = (0, 0, 0);
        // SAFETY: our own process; plain out values.
        unsafe { GetProcessWorkingSetSizeEx(GetCurrentProcess(), &mut min, &mut was, &mut flags) };
        let min = min.min(max / 2);
        // SAFETY: as above.
        let set = unsafe {
            SetProcessWorkingSetSizeEx(
                GetCurrentProcess(),
                min,
                max,
                QUOTA_LIMITS_HARDWS_MAX_ENABLE | QUOTA_LIMITS_HARDWS_MIN_DISABLE,
            )
        } != 0;
        if set {
            tracing::info!(max_mb = max >> 20, min_mb = min >> 20, "working set held under a hard ceiling");
        } else {
            let error = std::io::Error::last_os_error();
            tracing::warn!(max_mb = max >> 20, %error, "the working set's hard ceiling was refused");
        }
    });
}

/// [`limit_working_set`]'s ceiling in bytes, if one is asked for.
fn working_set_max() -> Option<usize> {
    ceiling_of(std::env::var("VICTORY_WORKING_SET_MAX_MB").ok().as_deref())
}

/// A ceiling in megabytes as the switch gives it, in bytes; none for 0 or
/// anything that is not a number.
fn ceiling_of(value: Option<&str>) -> Option<usize> {
    let mb = value.and_then(|v| v.trim().parse::<usize>().ok());
    mb.filter(|&mb| mb > 0).and_then(|mb| mb.checked_mul(MIB))
}

pub extern "system" fn XMemVirtualAlloc(
    base: *mut c_void,
    size: usize,
    kind: u32,
    flags: u64,
    protect: u32,
) -> *mut c_void {
    limit_working_set();
    // The title's graphics reservation moved
    // (`VICTORY_OWN_BUFFER_REDIRECT`, `victory_gpu::ownbuf`): made by the GPU
    // side, its last three parts on the owned buffer's mapping in card
    // memory, the first two a placeholder directly below; or asked for above
    // 4 GiB, everything else as below.
    let mut moved_high = None;
    if base.is_null() {
        match victory_gpu::ownbuf::redirect_reservation(size) {
            Some(victory_gpu::ownbuf::Reserved::Mapped { base: at, low }) => {
                // (Its placeholder takes physical pages like any other; the
                // mapping never does: `XMemMapPhysicalPages`.)
                PAGE_RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner()).push((at, low));
                note_protection(protect, kind, flags, at, size);
                return at as *mut c_void;
            }
            Some(victory_gpu::ownbuf::Reserved::High { lowest }) => moved_high = Some(lowest),
            None => {}
        }
    }
    let (lowest, highest) = match moved_high {
        Some(lowest) => (lowest, (1 << 46) - 1),
        None => address_range(flags),
    };
    let mut requirements = MEM_ADDRESS_REQUIREMENTS {
        LowestStartingAddress: lowest as *mut c_void,
        HighestEndingAddress: highest as *mut c_void,
        Alignment: if kind & (PAGES_2M | PAGES_64K_BIT) == PAGES_2M {
            2 * MIB
        } else {
            0
        },
    };
    let asked = protect;
    let mut protect = match protect & HOST_PROTECTION {
        0 => PAGE_NOACCESS,
        p => p,
    };
    // A reservation of 64 KiB pages takes physical pages later
    // (`XMemMapPhysicalPages`); on the host only a placeholder can.
    // shortcut: committing part of such a reservation later would fail
    // (the title's 23 calls never do); replace that part of the
    // placeholder then.
    let placeholder = kind & PAGES_64K == PAGES_64K && kind & MEM_COMMIT == 0;
    if placeholder {
        if kind & MEM_REPLACE_PLACEHOLDER != 0 {
            // Part of a placeholder the title split: it stays one.
            return base;
        }
        protect = PAGE_NOACCESS;
    }
    let mut kind = kind & !(PAGES_2M | PAGES_64K_BIT);
    if placeholder {
        kind |= MEM_RESERVE | MEM_RESERVE_PLACEHOLDER;
    }
    let mut parameter = MEM_EXTENDED_PARAMETER::default();
    parameter.Anonymous1._bitfield = MemExtendedParameterAddressRequirements as u64;
    parameter.Anonymous2.Pointer = (&raw mut requirements).cast();
    // Address requirements apply to reservations at an address of our choice.
    let constrained = base.is_null();
    let mut unwatched = false;
    if constrained {
        kind |= MEM_RESERVE;
        // The GPU side copies only the pages the title wrote since its last
        // copy (`victory_gpu`, decision 0007); placeholders cannot be
        // watched (their physical-page views are copied whole). Memory the
        // card never reaches need not be (`VICTORY_UNWATCHED_CPU`).
        if kind & MEM_RESERVE_PLACEHOLDER == 0 {
            if unwatched_cpu() && processor_only(flags, asked) {
                unwatched = true;
            } else {
                kind |= MEM_WRITE_WATCH;
            }
        }
    }
    // SAFETY: the title's own arguments, cleaned of console bits; the
    // parameter points at `requirements`, which outlives the call.
    let at = unsafe {
        VirtualAlloc2(
            GetCurrentProcess(),
            base,
            size,
            kind,
            protect,
            if constrained {
                &mut parameter
            } else {
                std::ptr::null_mut()
            },
            constrained.into(),
        )
    };
    if at.is_null() {
        let error = std::io::Error::last_os_error();
        if kind & MEM_COMMIT != 0 {
            commit_refused(size, "virtual memory", error);
        } else {
            tracing::warn!(
                size,
                kind = format_args!("{kind:#x}"),
                flags = format_args!("{flags:#x}"),
                %error,
                "XMemVirtualAlloc refused"
            );
        }
    }
    if base.is_null() {
        tracing::debug!(
            size,
            kind = format_args!("{kind:#x}"),
            flags = format_args!("{flags:#x}"),
            at = format_args!("{at:p}"),
            "XMemVirtualAlloc"
        );
    }
    if !at.is_null() && !placeholder {
        victory_gpu::title_memory_allocated(at as usize, size);
    }
    if !at.is_null() && unwatched {
        victory_gpu::title_memory_unwatched(at as usize, size);
        tracing::info!(
            at = format_args!("{at:p}"),
            size,
            flags = format_args!("{flags:#x}"),
            protect = format_args!("{asked:#x}"),
            "processor-only title memory allocated without the write watch (VICTORY_UNWATCHED_CPU)"
        );
    }
    // (Grand Theft Auto VI asks for its 32-bit heap with kind 0x42000,
    // without the 64 KiB page bits: not `placeholder` above, though the host
    // makes a placeholder of it all the same.)
    if !at.is_null() && constrained && kind & MEM_COMMIT == 0 && flags & ADDRESS_32BIT != 0 && moved_high.is_none() {
        LOW_RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner()).push((at as usize, size));
    }
    if !at.is_null() && moved_high.is_some() {
        victory_gpu::ownbuf::redirect_reserved_high(at as usize, size);
    }
    if !at.is_null() && constrained && kind & MEM_RESERVE_PLACEHOLDER != 0 {
        PAGE_RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner()).push((at as usize, size));
    }
    // Write-combined: memory the title's CPU writes and does not read.
    if !at.is_null() && asked & 0x400 != 0 {
        victory_gpu::title_memory_write_combined(at as usize, size);
    }
    // Every region as the title declared it (the account's rows, `victory_gpu::declared`).
    if !at.is_null() {
        victory_gpu::title_memory_declared(at as usize, size, flags, asked);
    }
    note_protection(asked, kind, flags, at as usize, size);
    at
}

/// What the title asks its memory to be (the console's protection, with the
/// bits that say how each processor reaches it: 0x200 uncached, 0x400
/// write-combined, 0x800 and on the GPU's): said for the 1st, 2nd, 4th.. time of
/// each, with how much so far. (For placing it: memory the CPU reaches
/// uncached or write-combined is memory it does not read.)
fn note_protection(protect: u32, kind: u32, flags: u64, at: usize, size: usize) {
    type Seen = std::collections::HashMap<(u32, u32, u64), (u64, usize)>;
    static SEEN: std::sync::Mutex<Option<Seen>> = std::sync::Mutex::new(None);
    let (n, bytes) = {
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        let e = seen.get_or_insert_with(Default::default).entry((protect, kind, flags)).or_default();
        *e = (e.0 + 1, e.1 + size);
        *e
    };
    if n.is_power_of_two() {
        tracing::info!(
            "title memory asked for as protection {protect:#x}, kind {kind:#x}, flags {flags:#x}: {n} times, {} MB, last {at:#x}+{size:#x}",
            bytes >> 20
        );
    }
}

/// `MEMORY_BASIC_INFORMATION` (the console's first 0x30 bytes are the
/// same), then the XMem flags and tag.
#[repr(C)]
pub struct BasicInformation {
    host: MEMORY_BASIC_INFORMATION,
    flags: u64,
    tag_code: u32,
    tag: [u8; 4],
}

// shortcut: every committed page reports graphics memory and no tag, since
// all of it is GPU-reachable here (the title's BVH builder, the
// only caller, wants graphics memory); remember the flags of
// `XMemVirtualAlloc` regions if a title tells CPU-only memory apart.
pub extern "system" fn XMemVirtualQuery(
    process: HANDLE,
    address: *const c_void,
    out: *mut BasicInformation,
) -> BOOL {
    let size = size_of::<MEMORY_BASIC_INFORMATION>();
    // SAFETY: the title passes room for the whole structure; the host
    // fails on a null one.
    unsafe {
        if VirtualQueryEx(process, address, out.cast(), size) == 0 {
            return 0;
        }
        let info = &mut *out;
        info.flags = if info.host.State == MEM_COMMIT {
            GRAPHICS
        } else {
            0
        };
        info.tag_code = 0;
        info.tag = [0; 4];
    }
    1
}

// `XMemAlloc` attributes: alignment as log2 (5 bits at 24, 4 bytes and up
// from 2), then the memory type, then bit 33: a 32-bit address.
const ALIGNMENT_SHIFT: u64 = 24;
const ALLOC_32BIT: u64 = 1 << 33;
/// Our block header: the block's size and alignment, just below the
/// pointer handed out.
const HEADER: usize = 2 * size_of::<usize>();

fn layout(size: usize, attributes: u64) -> Option<Layout> {
    // An alignment of at least 16 leaves room for the header.
    let align = 1usize << (attributes >> ALIGNMENT_SHIFT & 0x1f).max(4);
    Layout::from_size_align(size.checked_add(align)?, align).ok()
}

type AllocRoutine = extern "system" fn(usize, u64) -> *mut c_void;
type FreeRoutine = extern "system" fn(*mut c_void, u64);

/// The allocation and free routines the title's exe exports as
/// `__XMemAllocationHooks__` (the title does): `XMemAlloc` and
/// `XMemFree` call them, for the title's own calls and its middleware's;
/// the `…Default` exports do not.
fn hooks() -> [usize; 2] {
    static AT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let at = match AT.get() {
        Some(&at) => at,
        // Looked up once the title is mapped, which is before it runs.
        None => match crate::runtime::main_image() {
            Some(base) => *AT.get_or_init(|| {
                use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
                // SAFETY: a mapped image and a NUL-terminated name.
                let at = unsafe {
                    GetProcAddress(base as _, c"__XMemAllocationHooks__".as_ptr().cast())
                }
                .map_or(0, |f| f as usize);
                tracing::info!(found = at != 0, "xmem allocation hooks");
                at
            }),
            None => 0,
        },
    };
    if at == 0 {
        return [0; 2];
    }
    // SAFETY: the export is two routine pointers.
    unsafe { (at as *const [usize; 2]).read() }
}

/// The title's general allocator, for middleware too: its hook if it has
/// one, else [`XMemAllocDefault`].
pub extern "system" fn XMemAlloc(size: usize, attributes: u64) -> *mut c_void {
    match hooks()[0] {
        0 => XMemAllocDefault(size, attributes),
        hook => {
            // SAFETY: the title's own routine of this type.
            let alloc: AllocRoutine = unsafe { std::mem::transmute(hook) };
            alloc(size, attributes)
        }
    }
}

/// See [`XMemAlloc`].
pub extern "system" fn XMemFree(address: *mut c_void, attributes: u64) {
    match hooks()[1] {
        0 => XMemFreeDefault(address, attributes),
        hook => {
            // SAFETY: the title's own routine of this type.
            let free: FreeRoutine = unsafe { std::mem::transmute(hook) };
            free(address, attributes)
        }
    }
}

/// The system allocator behind [`XMemAlloc`].
pub extern "system" fn XMemAllocDefault(size: usize, attributes: u64) -> *mut c_void {
    if attributes & ALLOC_32BIT != 0 {
        return XMemVirtualAlloc(
            std::ptr::null_mut(),
            size,
            MEM_RESERVE | MEM_COMMIT,
            GRAPHICS | ADDRESS_32BIT,
            PAGE_READWRITE,
        );
    }
    let Some(layout) = layout(size, attributes) else {
        return std::ptr::null_mut();
    };
    // shortcut: the host heap's addresses lie above 2^40, unlike the
    // console's; nothing seen builds ray-tracing structures in this memory
    // (the title uses its GPU heap). Sub-allocate from a
    // reservation below 2^40 if one does.
    // SAFETY: the layout has a non-zero size.
    let block = unsafe { alloc(layout) };
    if block.is_null() {
        tracing::warn!(size, "XMemAllocDefault: the host heap is out of memory");
        return block.cast();
    }
    // SAFETY: the block holds the alignment (at least the header) and then
    // `size` bytes.
    unsafe {
        let user = block.add(layout.align());
        user.sub(HEADER)
            .cast::<[usize; 2]>()
            .write([layout.size(), layout.align()]);
        user.cast()
    }
}

/// Frees what [`XMemAllocDefault`] returned, given the same attributes.
pub extern "system" fn XMemFreeDefault(address: *mut c_void, attributes: u64) {
    if address.is_null() {
        return;
    }
    // SAFETY: the address came from `XMemAlloc` with these attributes: a
    // whole reservation, or a header-prefixed block.
    unsafe {
        if attributes & ALLOC_32BIT != 0 {
            VirtualFree(address, 0, MEM_RELEASE);
            return;
        }
        let user = address.cast::<u8>();
        let [size, align] = user.sub(HEADER).cast::<[usize; 2]>().read();
        dealloc(
            user.sub(align),
            Layout::from_size_align_unchecked(size, align),
        );
    }
}

/// A retail console has no tools memory.
pub extern "system" fn XMemIsToolsMemAvailable() -> BOOL {
    0
}

// Physical pages: on the console, 64 KiB frames a title maps into its own
// reservations, at more than one address if it likes. Here each allocation
// is a pagefile-backed section, its pages are 64 KiB slices of it, and a
// mapping is a view of consecutive slices in place of a host placeholder.

const PAGE: usize = 64 << 10;

struct Section {
    handle: HANDLE,
    pages: usize,
    /// A view of the whole section, kept ([`Section::window`]); 0 if the
    /// host gave none.
    window: std::sync::OnceLock<usize>,
    /// A bit per page: committed, as far as [`Section::window`] asked.
    committed: Box<[std::sync::atomic::AtomicU64]>,
    /// Made with `SEC_COMMIT` (all its pages committed from the start).
    made_committed: bool,
    /// Committed pages of it the title has freed; they stay committed (and
    /// charged) while the section lives.
    freed: AtomicUsize,
    /// Bytes written through [`Section::window`] since its pages last left
    /// the working set, and the span they went to ([`Section::wrote`]).
    unlock_due: AtomicUsize,
    due_from: AtomicUsize,
    due_to: AtomicUsize,
}

impl Section {
    /// Where bytes of `n` pages from page `index` on can be written,
    /// whether or not the pages are mapped anywhere, committed.
    ///
    /// Every DirectStorage write mapped a view of its pages, committed it,
    /// faulted each of its 4 KiB pages in and unmapped it again, all of it
    /// under the process's one address-space lock, with 24 workers, the
    /// title's own mapping calls (about 100,000 views of one page) and our
    /// guards asking for the same lock. One view of the section, kept,
    /// costs that once per page.
    /// `VICTORY_SECTION_WINDOW=0`: a view for each write, as before.
    fn window(&self, index: usize, n: usize) -> Option<usize> {
        use std::sync::atomic::Ordering;
        use windows_sys::Win32::System::Memory::{FILE_MAP_WRITE, MapViewOfFile};
        static ON: LazyLock<bool> =
            LazyLock::new(|| std::env::var_os("VICTORY_SECTION_WINDOW").is_none_or(|v| v != "0"));
        if !*ON || index + n > self.pages {
            return None;
        }
        let base = *self.window.get_or_init(|| {
            // SAFETY: the whole of a section we own.
            unsafe { MapViewOfFile(self.handle, FILE_MAP_WRITE, 0, 0, self.pages * PAGE) }.Value as usize
        });
        if base == 0 {
            return None;
        }
        let missing = |page: usize| self.committed[page / 64].load(Ordering::Acquire) >> (page % 64) & 1 == 0;
        let mut page = index;
        while page < index + n {
            if !missing(page) {
                page += 1;
                continue;
            }
            let run = (page..index + n).take_while(|&p| missing(p)).count();
            if run == 0 {
                continue; // another worker committed it meanwhile
            }
            if !commit(base + page * PAGE, run * PAGE) {
                return None;
            }
            for p in page..page + run {
                self.mark(p);
            }
            page += run;
        }
        Some(base + index * PAGE)
    }
}

impl Section {
    /// Where page `index` can be read whatever the title maps where: in the
    /// kept view of the section ([`Section::window`]), which the GPU side's
    /// table is told of (`victory_gpu::tiletable`). `None` if there is no
    /// such view (then the page is mapped as ever).
    fn noted_at(&self, index: usize) -> Option<usize> {
        let at = self.window(index, 1)?;
        victory_gpu::tiletable::window(at - index * PAGE, self.pages * PAGE, self.handle as usize).then_some(at)
    }

    /// Commits the pages from `index` on that a view at `base` shows, unless
    /// all of them are ([`lean`]): committed for one view is for all.
    fn commit_shown(&self, index: usize, base: usize, len: usize) -> bool {
        use std::sync::atomic::Ordering;
        let pages = index..(index + len / PAGE).min(self.pages);
        let bit = |p: usize| (&self.committed[p / 64], 1 << (p % 64));
        let done = || {
            pages.clone().all(|p| {
                let (word, bit) = bit(p);
                word.load(Ordering::Acquire) & bit != 0
            })
        };
        if lean() && done() {
            return true;
        }
        if !counted(Call::Commit, || commit(base, len)) {
            return false;
        }
        for p in pages {
            self.mark(p);
        }
        true
    }

    fn new(handle: HANDLE, pages: usize, committed: bool) -> Section {
        let section = Section {
            handle,
            pages,
            window: std::sync::OnceLock::new(),
            committed: (0..pages.div_ceil(64)).map(|_| AtomicU64::new(0)).collect(),
            made_committed: committed,
            freed: AtomicUsize::new(0),
            unlock_due: AtomicUsize::new(0),
            due_from: AtomicUsize::new(usize::MAX),
            due_to: AtomicUsize::new(0),
        };
        STATS.allocated.fetch_add(pages * PAGE, Ordering::Relaxed);
        if committed {
            (0..pages).for_each(|p| section.mark(p));
        }
        section
    }

    /// Notes page `p` committed (counted once, for the diagnostics line).
    fn mark(&self, p: usize) {
        let bit = 1u64 << (p % 64);
        if self.committed[p / 64].fetch_or(bit, Ordering::AcqRel) & bit == 0 {
            STATS.committed.fetch_add(PAGE, Ordering::Relaxed);
        }
    }

    fn is_committed(&self, p: usize) -> bool {
        p < self.pages && self.committed[p / 64].load(Ordering::Acquire) >> (p % 64) & 1 != 0
    }

    fn committed_pages(&self) -> usize {
        self.committed.iter().map(|w| w.load(Ordering::Relaxed).count_ones() as usize).sum()
    }

    /// We wrote `[at, at + len)` of [`Section::window`]. The working set
    /// counts a page once per address it is touched at (measured on the
    /// perf line, `section_view_facts`: 128 MB written through one view and
    /// read through another counted 256 MB), so the pages written here would
    /// be counted a second time beside the title's views, and under a
    /// working-set ceiling crowd out others. They leave it again
    /// (`VirtualUnlock` of pages never locked: contents kept) by the span
    /// written, every 32 MB of writes: 0.044 ms per MiB resident and
    /// 0.0006 ms per MiB of nothing to walk past (measured there), where a
    /// call per write cost what an unmap did. Ported from `6acc0a877`.
    fn wrote(&self, at: usize, len: usize) {
        use windows_sys::Win32::System::Memory::VirtualUnlock;
        const TRIM_EVERY: usize = 32 * MIB;
        let Some(&base) = self.window.get().filter(|&&b| b != 0) else { return };
        if len == 0 || at < base {
            return;
        }
        self.due_from.fetch_min(at - base, Ordering::Relaxed);
        self.due_to.fetch_max(at - base + len, Ordering::Relaxed);
        if self.unlock_due.fetch_add(len, Ordering::Relaxed) + len >= TRIM_EVERY
            && self.unlock_due.swap(0, Ordering::Relaxed) >= TRIM_EVERY
        {
            // Writes ending meanwhile widen the next span instead.
            let from = self.due_from.swap(usize::MAX, Ordering::Relaxed);
            let to = self.due_to.swap(0, Ordering::Relaxed);
            if from < to {
                // SAFETY: part of our kept view; a write of another thread's
                // under way only faults its pages back in.
                unsafe { VirtualUnlock((base + from) as *const c_void, to - from) };
            }
        }
    }
}

/// What the physical pages cost, for the diagnostics line ([`report`]).
struct Stats {
    /// Bytes of physical pages in sections alive.
    allocated: AtomicUsize,
    /// Of them committed (charged to the PC's commit, not to private bytes).
    committed: AtomicUsize,
    /// Of the committed ones, those the title has freed, still held.
    freed_held: AtomicUsize,
}

static STATS: Stats = Stats {
    allocated: AtomicUsize::new(0),
    committed: AtomicUsize::new(0),
    freed_held: AtomicUsize::new(0),
};

/// The diagnostics line of the title's physical pages (printed with the GPU
/// side's memory lines; `tools/bench/bench.py` reads it). Committed pages of
/// a section are charged to the PC's commit but not to the process's private
/// bytes, and the memory map counts a page once per view that shows it:
/// this is the charge itself. Ported from `d974be060`.
fn report() -> String {
    // Not waited for: the title's mapping calls hold it for their length.
    let views = VIEWS.try_read().ok().map(|views| (views.len(), views.values().map(|(len, _)| len).sum::<usize>()));
    let (views, bytes) =
        views.map_or(("?".to_string(), "?".to_string()), |(n, b)| (n.to_string(), (b >> 20).to_string()));
    let mb = |a: &AtomicUsize| a.load(Ordering::Relaxed) >> 20;
    format!(
        "title physical pages: {} MB allocated, {} MB of them committed (charged to the PC's commit, \
         not to private bytes), {} MB of those freed by the title and still held; {} views show {} MB",
        mb(&STATS.allocated),
        mb(&STATS.committed),
        mb(&STATS.freed_held),
        views,
        bytes,
    )
}

// SAFETY: a section handle may be used from any thread.
unsafe impl Send for Section {}
// SAFETY: as above.
unsafe impl Sync for Section {}

impl Drop for Section {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Memory::UnmapViewOfFile;
        if let Some(&base) = self.window.get()
            && base != 0
        {
            // (No reader of the GPU side's table is in it: no page is noted
            // there any more, each held the section.)
            victory_gpu::tiletable::window_gone(base);
            // SAFETY: our view; whoever writes through it holds the section.
            unsafe {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: base as *mut c_void,
                })
            };
        }
        victory_gpu::title_memory_section_gone(self.handle as usize);
        STATS.allocated.fetch_sub(self.pages * PAGE, Ordering::Relaxed);
        STATS.committed.fetch_sub(self.committed_pages() * PAGE, Ordering::Relaxed);
        STATS.freed_held.fetch_sub(self.freed.load(Ordering::Relaxed) * PAGE, Ordering::Relaxed);
        // SAFETY: our handle; views keep the section alive on their own.
        unsafe { CloseHandle(self.handle) };
    }
}

/// Where a page lives, or what a view starts with: a section and a page
/// index in it.
#[derive(Clone)]
struct Slice {
    section: Arc<Section>,
    index: usize,
}

#[derive(Default)]
struct Physical {
    /// Placeholders that are some view's own, left by its unmapping: address
    /// and length. The title may have joined one with others since.
    holes: HashMap<usize, usize>,
}

impl Physical {
    /// What the page at `at` shows.
    fn slice_at(&self, at: usize) -> Option<Slice> {
        slice_in(&views(), at)
    }
}

/// Mapped views by address: their length and what they show. Changed only
/// with [`PHYSICAL`] held, and only for the moment of the change; read
/// without it where a lookup must not wait for the host calls made under it
/// ([`aliases_later`]; such a reader may find a page that is being changed
/// absent for that moment, never showing another page).
type Views = BTreeMap<usize, (usize, Slice)>;

static VIEWS: LazyLock<RwLock<Views>> = LazyLock::new(Default::default);

fn views() -> RwLockReadGuard<'static, Views> {
    VIEWS.read().unwrap_or_else(|e| e.into_inner())
}

/// With [`PHYSICAL`] held; not with [`views`] held by this thread.
fn views_mut() -> RwLockWriteGuard<'static, Views> {
    VIEWS.write().unwrap_or_else(|e| e.into_inner())
}

/// What the page at `at` shows, by `views`.
fn slice_in(views: &Views, at: usize) -> Option<Slice> {
    views
        .range(..=at)
        .next_back()
        .filter(|(base, (size, _))| at < *base + size)
        .map(|(base, (_, s))| Slice { index: s.index + (at - base) / PAGE, section: s.section.clone() })
}

/// The title's pages by number.
struct Pages {
    next_page: usize,
    pages: HashMap<usize, Slice>,
}

/// Where the title sees its pages: [`Physical::views`] the other way.
/// Locked apart from them, and only for a moment ([`PAGES`]).
#[derive(Default)]
struct Shown {
    /// The addresses that show a page, by the page's section and index.
    /// Views of more than [`SHORT`] pages are in `long`.
    pages: HashMap<(usize, usize), Vec<usize>>,
    /// Address, bytes, section, first page.
    long: Vec<(usize, usize, usize, usize)>,
}

/// Pages of a view noted page by page in [`Shown::pages`].
const SHORT: usize = 64;

/// Taken after [`PHYSICAL`] where both are.
static SHOWN: LazyLock<RwLock<Shown>> = LazyLock::new(Default::default);

fn shown_mut() -> RwLockWriteGuard<'static, Shown> {
    SHOWN.write().unwrap_or_else(|e| e.into_inner())
}

impl Shown {
    fn note(&mut self, base: usize, len: usize, slice: &Slice) {
        let section = Arc::as_ptr(&slice.section) as usize;
        if len / PAGE > SHORT {
            self.long.push((base, len, section, slice.index));
            return;
        }
        for k in 0..len / PAGE {
            self.pages.entry((section, slice.index + k)).or_default().push(base + k * PAGE);
        }
    }

    fn forget(&mut self, base: usize, len: usize, slice: &Slice) {
        if len / PAGE > SHORT {
            self.long.retain(|view| view.0 != base);
            return;
        }
        let section = Arc::as_ptr(&slice.section) as usize;
        for k in 0..len / PAGE {
            let key = (section, slice.index + k);
            if let Some(at) = self.pages.get_mut(&key) {
                at.retain(|&at| at != base + k * PAGE);
                if at.is_empty() {
                    self.pages.remove(&key);
                }
            }
        }
    }

    /// Where the title sees the page at `slice`: addresses and bytes.
    fn at(&self, slice: &Slice) -> Vec<(usize, usize)> {
        let section = Arc::as_ptr(&slice.section) as usize;
        let mut out: Vec<(usize, usize)> =
            self.pages.get(&(section, slice.index)).into_iter().flatten().map(|&at| (at, PAGE)).collect();
        for &(base, len, of, index) in &self.long {
            if of == section && (index..index + len / PAGE).contains(&slice.index) {
                out.push((base + (slice.index - index) * PAGE, PAGE));
            }
        }
        out
    }
}

/// See [`pages_written`].
pub(crate) fn stream_notice() -> bool {
    static ON: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("VICTORY_STREAM_NOTICE").is_none_or(|v| v != "0"));
    *ON
}

/// The views, changed by the title's mapping calls; held for as long as
/// those take (the host maps, commits and unmaps under it).
static PHYSICAL: LazyLock<Mutex<Physical>> = LazyLock::new(Default::default);

fn physical() -> MutexGuard<'static, Physical> {
    PHYSICAL.lock().unwrap_or_else(|e| e.into_inner())
}

/// The title's pages. Apart from the views: DirectStorage looks pages up at
/// every request, from 24 workers, and used to wait there for the title's
/// mapping calls (12,000 waits of 1 to 170 ms in a load of 90 s). Written
/// only where the title allocates or frees pages. Taken after [`PHYSICAL`]
/// where both are.
static PAGES: LazyLock<RwLock<Pages>> = LazyLock::new(|| {
    RwLock::new(Pages {
        // Page numbers are opaque to titles; 0 stays unused.
        next_page: 0x10_0000,
        pages: HashMap::new(),
    })
});

fn page_table() -> RwLockReadGuard<'static, Pages> {
    PAGES.read().unwrap_or_else(|e| e.into_inner())
}

fn page_table_mut() -> RwLockWriteGuard<'static, Pages> {
    PAGES.write().unwrap_or_else(|e| e.into_inner())
}

/// `count` is in and out (pages wanted, pages given); all or nothing here.
pub extern "system" fn XMemAllocatePhysicalPages(
    flags: u64,
    count: *mut usize,
    pages: *mut usize,
) -> BOOL {
    limit_working_set();
    if count.is_null() || pages.is_null() {
        return 0;
    }
    // SAFETY: checked non-null.
    let n = unsafe { *count };
    let Some(size) = n.checked_mul(PAGE).filter(|&s| s > 0) else {
        return 0;
    };
    // A pagefile-backed section of `size` bytes, its pages committed when
    // first mapped or written (`commit`): the title asks for 6.1
    // GiB at once, which a busy host often cannot commit (error 1450).
    // SAFETY: plain section creation.
    let create = |kind: u32| unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            std::ptr::null(),
            PAGE_READWRITE | kind,
            (size as u64 >> 32) as u32,
            size as u32,
            std::ptr::null(),
        )
    };
    // Under Wine a committed section is a sparse file, free until touched,
    // and committing a reserved one page by page costs a wineserver request
    // each that scans every range committed so far: commit it whole there.
    // `VICTORY_POOL_SECTIONS=committed` asks for it here too
    // ([`committed_sections`]), and falls back to a reserved one if the PC
    // cannot commit it now.
    let mut committed = on_wine() || committed_sections();
    let mut handle = create(if committed { SEC_COMMIT } else { SEC_RESERVE });
    if handle.is_null() && committed && !on_wine() {
        let error = std::io::Error::last_os_error();
        tracing::warn!(n, %error, "a committed section of physical pages was refused: a reserved one instead");
        committed = false;
        handle = create(SEC_RESERVE);
    }
    if handle.is_null() {
        let error = std::io::Error::last_os_error();
        tracing::warn!(n, %error, "XMemAllocatePhysicalPages failed");
        // SAFETY: checked non-null.
        unsafe { count.write(0) };
        return 0;
    }
    tracing::debug!(
        n,
        flags = format_args!("{flags:#x}"),
        "XMemAllocatePhysicalPages"
    );
    // For the GPU side's in-place census: only a committed section can be
    // opened as a host heap.
    victory_gpu::title_memory_section(handle as usize, size as u64, committed);
    let section = Arc::new(Section::new(handle, n, committed));
    let mut table = page_table_mut();
    let first = table.next_page;
    table.next_page += n * FRAMES;
    for index in 0..n {
        let slice = Slice {
            section: section.clone(),
            index,
        };
        table.pages.insert(first + index * FRAMES, slice);
    }
    // Title memory is touched without our locks: a fault there may wait for
    // a mapping call, which takes them.
    drop(table);
    for index in 0..n {
        // SAFETY: the title passes room for `n` page numbers.
        unsafe { pages.add(index).write(first + index * FRAMES) };
    }
    1
}

/// Whether physical pages are made as committed sections
/// (`VICTORY_POOL_SECTIONS=committed`; default reserved, as before). Only a
/// committed section opens as a host heap in place
/// (`OpenExistingHeapFromFileMapping` refuses a reserved one on the RTX 3080
/// Ti's driver 621.14, per the perf line's in-place probe). Cost: the
/// whole allocation is charged to the PC's commit at once instead of page by
/// page; on the perf line the title had 7,090 of its 7,131 MB committed
/// anyway ("title physical pages"), so about 41 MB more, charged at the
/// start. Ported from `0455c88e2`.
fn committed_sections() -> bool {
    static ON: LazyLock<bool> =
        LazyLock::new(|| std::env::var("VICTORY_POOL_SECTIONS").is_ok_and(|v| v.trim() == "committed"));
    *ON
}

/// The section and the byte offset in it that title address `at` shows,
/// the bytes of that view from `at` on, and whether the section was made
/// committed (only such a one opens as a heap): for heaps in place. The
/// handle stays valid while a view of the section is mapped (duplicate it to
/// keep it longer); `None` if `at` is not in a view of physical pages.
pub fn section_at(at: usize) -> Option<(HANDLE, u64, usize, bool)> {
    let _physical = physical();
    let views = views();
    let (base, (len, slice)) = views.range(..=at).next_back().filter(|(base, (len, _))| at < *base + len)?;
    let offset = (slice.index * PAGE + (at - base)) as u64;
    Some((slice.section.handle, offset, base + len - at, slice.section.made_committed))
}

/// Page numbers count 4 KiB frames, so a 64 KiB page's is a multiple of
/// 16: the title keeps them as 21-bit `number >> 4` and rebuilds
/// them with `<< 4` (128 GiB of pages at most).
const FRAMES: usize = PAGE >> 12;

/// Pages still mapped stay readable through their views until unmapped.
pub extern "system" fn XMemFreePhysicalPages(n: usize, pages: *const usize) -> BOOL {
    if pages.is_null() {
        return 0;
    }
    // SAFETY: the title passes `n` page numbers.
    let numbers = unsafe { std::slice::from_raw_parts(pages, n) }.to_vec();
    let mut table = page_table_mut();
    // Dropped without the lock: the last page of a section unmaps its window.
    let gone: Vec<Slice> = numbers.iter().filter_map(|number| table.pages.remove(number)).collect();
    drop(table);
    for slice in gone.iter().filter(|s| s.section.is_committed(s.index)) {
        // Committed, it stays so until the section's last page or view goes.
        slice.section.freed.fetch_add(1, Ordering::Relaxed);
        STATS.freed_held.fetch_add(PAGE, Ordering::Relaxed);
    }
    drop(gone);
    1
}

/// A view of our own on consecutive slices of one section, committed and
/// writable, unmapped when dropped.
struct View {
    at: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
}

impl View {
    /// Maps `n` slices from `slice` on.
    fn map(slice: &Slice, n: usize) -> Option<View> {
        use windows_sys::Win32::System::Memory::{FILE_MAP_WRITE, MapViewOfFile};
        let (offset, len) = ((slice.index * PAGE) as u64, n * PAGE);
        // SAFETY: slices of a section we own; the view is ours until dropped.
        let at = unsafe {
            MapViewOfFile(
                slice.section.handle,
                FILE_MAP_WRITE,
                (offset >> 32) as u32,
                offset as u32,
                len,
            )
        };
        if at.Value.is_null() {
            tracing::warn!(error = %std::io::Error::last_os_error(), n, "physical pages not mapped for a write");
            return None;
        }
        let view = View { at, len };
        if !commit(at.Value as usize, len) {
            tracing::warn!(error = %std::io::Error::last_os_error(), n, "physical pages not committed for a write");
            return None;
        }
        Some(view)
    }

    fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: the view holds `len` committed read-write bytes, ours
        // alone while `self` lives (other views of the slices only alias
        // them, as the console's do).
        unsafe { std::slice::from_raw_parts_mut(self.at.Value.cast(), self.len) }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Memory::UnmapViewOfFile;
        // SAFETY: our view.
        unsafe { UnmapViewOfFile(self.at) };
    }
}

/// The pages behind bytes `[offset, offset + len)` of `pages` (64 KiB
/// each), as runs of consecutive slices of one section: each run's first
/// slice and its length in pages. One look at the page table. `None`
/// if a page is unknown or `pages` ends early.
fn runs(pages: &[usize], offset: usize, len: usize) -> Option<Vec<(Slice, usize)>> {
    let end = offset.checked_add(len)?;
    let pages = pages.get(offset / PAGE..end.div_ceil(PAGE))?;
    let table = page_table();
    let mut runs: Vec<(Slice, usize)> = Vec::new();
    for page in pages {
        let Some(slice) = table.pages.get(page) else {
            tracing::warn!(page, offset, len, "a physical page the title does not own (any more)");
            return None;
        };
        match runs.last_mut() {
            Some((first, n))
                if Arc::ptr_eq(&first.section, &slice.section)
                    && slice.index == first.index + *n =>
            {
                *n += 1;
            }
            _ => runs.push((slice.clone(), 1)),
        }
    }
    Some(runs)
}

/// Whether the title owns every page under bytes `[offset, offset + len)`.
pub(crate) fn pages_known(pages: &[usize], offset: usize, len: usize) -> bool {
    let table = page_table();
    pages
        .get(offset / PAGE..(offset + len).div_ceil(PAGE))
        .is_some_and(|pages| pages.iter().all(|page| table.pages.contains_key(page)))
}

/// Where the title sees the pages under bytes `[offset, offset + len)` now,
/// in order (for the streaming trace: whether that changed while a request
/// wrote them).
pub(crate) fn pages_shown(pages: &[usize], offset: usize, len: usize) -> Vec<(usize, usize)> {
    let numbers = pages.get(offset / PAGE..(offset + len).div_ceil(PAGE)).unwrap_or_default();
    let slices: Vec<Slice> = {
        let table = page_table();
        numbers.iter().filter_map(|n| table.pages.get(n)).cloned().collect()
    };
    let shown = SHOWN.read().unwrap_or_else(|e| e.into_inner());
    let mut at: Vec<(usize, usize)> = slices.iter().flat_map(|slice| shown.at(slice)).collect();
    at.sort_unstable();
    at
}

/// Copies `data` into physical pages, from `offset` bytes into the first,
/// whether or not they are mapped anywhere (DirectStorage destinations).
/// One view per run of consecutive pages, not one per page: each view
/// costs a map, a commit and an unmap (which flushes every core's TLB).
/// False if a page is unknown or the host fails.
pub(crate) fn write_physical(pages: &[usize], offset: usize, data: &[u8]) -> bool {
    let Some(runs) = runs(pages, offset, data.len()) else {
        return false;
    };
    let (mut within, mut done) = (offset % PAGE, 0);
    for (slice, n) in &runs {
        let k = (n * PAGE - within).min(data.len() - done);
        if let Some(at) = slice.section.window(slice.index, *n) {
            // SAFETY: committed bytes of the section's view, which `runs`
            // holds; the title's other uses of them race as on the console.
            unsafe { std::ptr::copy_nonoverlapping(data[done..].as_ptr(), (at + within) as *mut u8, k) };
            slice.section.wrote(at + within, k);
        } else {
            let Some(mut view) = View::map(slice, *n) else {
                return false;
            };
            view.bytes()[within..within + k].copy_from_slice(&data[done..done + k]);
        }
        (within, done) = (0, done + k);
    }
    true
}

/// Bytes `[offset, offset + len)` of physical pages, writable in place
/// until dropped: DirectStorage decodes into it instead of a buffer it
/// would then copy.
pub(crate) struct PageWindow {
    view: Window,
    within: usize,
    len: usize,
}

enum Window {
    /// In the section's own view, which the section holds.
    Kept(usize, Arc<Section>),
    Own(View),
}

impl Drop for PageWindow {
    fn drop(&mut self) {
        if let Window::Kept(at, section) = &self.view {
            section.wrote(*at + self.within, self.len);
        }
    }
}

impl PageWindow {
    pub(crate) fn bytes(&mut self) -> &mut [u8] {
        let (within, len) = (self.within, self.len);
        match &mut self.view {
            // SAFETY: committed bytes of the section's view, ours alone as
            // far as the runtime goes (other views alias them, as the
            // console's do).
            Window::Kept(at, _) => unsafe { std::slice::from_raw_parts_mut((*at + within) as *mut u8, len) },
            Window::Own(view) => &mut view.bytes()[within..within + len],
        }
    }
}

/// A window on bytes `[offset, offset + len)` of `pages` when they are
/// consecutive pages of one allocation (how titles usually hand them out);
/// `None` otherwise (pages of several allocations, out of order, or
/// unknown, or a host failure), which `write_physical` then handles or
/// reports.
pub(crate) fn page_window(pages: &[usize], offset: usize, len: usize) -> Option<PageWindow> {
    let runs = runs(pages, offset, len)?;
    let [(slice, n)] = runs.as_slice() else {
        return None;
    };
    let view = match slice.section.window(slice.index, *n) {
        Some(at) => Window::Kept(at, slice.section.clone()),
        None => Window::Own(View::map(slice, *n)?),
    };
    Some(PageWindow {
        view,
        within: offset % PAGE,
        len,
    })
}

/// The title addresses that show bytes `[offset, offset + len)` of `pages`
/// now, byte for byte, as runs (address, bytes) in address order: a write
/// to the pages through a view of our own ([`page_window`],
/// [`write_physical`]) lands there too, and nothing that watches those
/// addresses sees it. Empty if no view shows them. Byte for byte, not by
/// whole pages: the title packs several small textures into one page and
/// fills each with a request of its own.
pub(crate) fn shown_at(pages: &[usize], offset: usize, len: usize) -> Vec<(usize, usize)> {
    let Some(end) = offset.checked_add(len) else {
        return Vec::new();
    };
    let first = offset / PAGE;
    let Some(touched) = pages.get(first..end.div_ceil(PAGE)) else {
        return Vec::new();
    };
    let slices: Vec<Option<Slice>> = {
        let table = page_table();
        touched.iter().map(|page| table.pages.get(page).cloned()).collect()
    };
    let mut pieces: Vec<(usize, usize)> = Vec::new();
    {
        let shown = SHOWN.read().unwrap_or_else(|e| e.into_inner());
        for (i, slice) in slices.iter().enumerate() {
            let Some(slice) = slice else { continue };
            // The bytes of this page that the write covers.
            let lo = if i == 0 { offset % PAGE } else { 0 };
            let hi = (end - (first + i) * PAGE).min(PAGE);
            pieces.extend(shown.at(slice).into_iter().map(|(at, _)| (at + lo, hi - lo)));
        }
    }
    pieces.sort_unstable();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (at, bytes) in pieces {
        match runs.last_mut() {
            Some((start, n)) if *start + *n == at => *n += bytes,
            _ => runs.push((at, bytes)),
        }
    }
    runs
}

/// DirectStorage has put bytes `[offset, offset + len)` of `pages` into
/// memory, through a view of our own: the GPU side is told where the title
/// sees them, so that what it copied there before they arrived (a texture
/// uploaded when its view was written holds whatever the pages held then)
/// is copied again. Call when the bytes are there.
/// `VICTORY_STREAM_NOTICE=0`: not told; what is then done is
/// `VICTORY_PAGE_WRITES`' to say (`victory_gpu::title_memory_written`).
pub(crate) fn pages_written(pages: &[usize], offset: usize, len: usize) {
    if len == 0 {
        return;
    }
    for (at, bytes) in shown_at(pages, offset, len) {
        if stream_notice() {
            // (A notice, not a write at `at`: a page noted there and not
            // mapped stays so, `victory_gpu::tiletable`.)
            victory_gpu::title_memory_filled(at, bytes);
        } else {
            victory_gpu::title_memory_written(at, bytes, true);
        }
    }
}

/// What the title's mapping calls cost since the last asking, for the
/// streaming log, counted only while that log is on: calls, pages,
/// milliseconds in all, the longest one's and waiting for the lock; the same
/// of the GPU's page-mapping copies ([`map_alias`]; calls and milliseconds);
/// and by system call (unmap, split, map, commit, then join) how many and
/// their milliseconds; last, the pages left as they were because they showed
/// what was asked already ([`map_runs`]).
static MAPPING: [std::sync::atomic::AtomicU64; 18] = [const { std::sync::atomic::AtomicU64::new(0) }; 18];

pub(crate) fn map_costs() -> Option<String> {
    let n: [u64; 18] = std::array::from_fn(|i| MAPPING[i].swap(0, Ordering::Relaxed));
    let time = |i: usize| matches!(i, 2 | 3 | 4 | 6 | 8 | 10 | 12 | 14 | 16);
    (n[0] + n[5] > 0).then(|| {
        let all: Vec<String> = n
            .iter()
            .enumerate()
            .map(|(i, &n)| if time(i) { n / 1_000_000 } else { n })
            .map(|n| n.to_string())
            .collect();
        all.join("\t")
    })
}

/// The system calls that change a mapping, as [`MAPPING`] counts them.
#[derive(Clone, Copy)]
enum Call {
    Unmap = 7,
    Split = 9,
    Map = 11,
    Commit = 13,
    Join = 15,
}

#[cfg(test)]
thread_local! {
    /// The system calls of this thread by [`Call`] (unmap, split, map,
    /// commit, join), for the tests that count them.
    static CALLS: std::cell::Cell<[u64; 5]> = const { std::cell::Cell::new([0; 5]) };
}

/// Runs `f`, a system call, and counts it while the streaming log is on.
fn counted<T>(call: Call, f: impl FnOnce() -> T) -> T {
    #[cfg(test)]
    CALLS.with(|c| {
        let mut n = c.get();
        n[(call as usize - 7) / 2] += 1;
        c.set(n);
    });
    if !super::dstorage::stream_log::on() {
        return f();
    }
    let started = std::time::Instant::now();
    let done = f();
    MAPPING[call as usize].fetch_add(1, Ordering::Relaxed);
    MAPPING[call as usize + 1].fetch_add(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
    done
}

/// Counts a mapping call when dropped.
struct Costed {
    started: std::time::Instant,
    /// `None`: a copy of mappings.
    pages: Option<usize>,
    waited: u64,
}

impl Costed {
    fn begin(pages: Option<usize>) -> Option<Costed> {
        super::dstorage::stream_log::on().then(|| Costed { started: std::time::Instant::now(), pages, waited: 0 })
    }
}

impl Drop for Costed {
    fn drop(&mut self) {
        let ns = self.started.elapsed().as_nanos() as u64;
        let Some(pages) = self.pages else {
            MAPPING[5].fetch_add(1, Ordering::Relaxed);
            MAPPING[6].fetch_add(ns, Ordering::Relaxed);
            return;
        };
        for (i, n) in [1, pages as u64, ns].into_iter().enumerate() {
            MAPPING[i].fetch_add(n, Ordering::Relaxed);
        }
        MAPPING[3].fetch_max(ns, Ordering::Relaxed);
        MAPPING[4].fetch_add(self.waited, Ordering::Relaxed);
    }
}

/// Whether a mapping change asks the host only for what it needs: no split
/// of a placeholder that is already the view's own, no commit of section
/// pages that are committed (`VICTORY_MAP_LEAN=0`: both every time, as
/// before).
///
/// All of the title's streaming goes through one thread, which maps the
/// pages of a batch and then submits it. Each call waits for the process's
/// one address-space lock, behind the guards' and the driver's: 200 to 400
/// us a page in the world against 10 in a menu, 2 to 4 s of every 5 s of
/// that thread (runs stream-1 and -2; all six stacks taken of it in the
/// opening were in these calls), so that models came as fast as their pages
/// could be mapped. A page took up to four calls (unmap, split, map,
/// commit), twice: the title maps a page into its pool and then has the GPU
/// map it into its tiled heap.
fn lean() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os("VICTORY_MAP_LEAN").is_none_or(|v| v != "0"));
    *ON
}

/// The title's streaming thread runs below normal priority, as do sixteen
/// workers of ours when pipelines are made; on the console nothing else
/// wants its core. Called where that thread maps and submits: lifts a
/// thread that is below normal to above it (`VICTORY_STREAM_PRIORITY=0`:
/// left as the title set it).
pub(crate) fn lift_thread() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
    };
    static ON: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("VICTORY_STREAM_PRIORITY").is_none_or(|v| v != "0"));
    if !*ON {
        return;
    }
    // SAFETY: plain calls on this thread.
    unsafe {
        let thread = GetCurrentThread();
        if matches!(GetThreadPriority(thread), -2..0) {
            SetThreadPriority(thread, THREAD_PRIORITY_ABOVE_NORMAL);
        }
    }
}

/// Renderer port 1 (`VICTORY_PORT_CONSTANTS=1`; the GPU side's half is
/// `victory_gpu`'s `port`): read here for xmem's part, [`arrange`].
fn port_on() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| std::env::var("VICTORY_PORT_CONSTANTS").is_ok_and(|v| v.trim() == "1"));
    *ON
}

/// The title's reservations of 64 KiB pages for 32-bit graphics memory:
/// base and bytes (one, of 185 MB, in Grand Theft Auto VI).
static LOW_RESERVATIONS: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

/// The title's reservations that take physical pages (placeholders): base
/// and bytes. A few hundred at most; looked at when [`TILE_SIDE`] is learnt.
static PAGE_RESERVATIONS: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

/// The reservation in which the title shows its tile pages to the processor
/// (start and end; 0: not known yet): the only addresses whose scattered
/// mappings are noted and not mapped (`VICTORY_TILES_TABLE_SCATTER`).
///
/// The title maps every streamed tile page twice, at the card's address by
/// the queue's page-mapping copy and at a processor-side address by
/// `XMemMapPhysicalPagesScatter` just before (`re_notes/tiles.md`). It maps
/// scattered pages elsewhere too, and memory of other kinds may be handed to
/// the kernel, which does not fault into the handler that maps a noted page
/// when it is touched. So the reservation is learnt from what the title does,
/// not from an address written here: at a page-mapping copy that is noted,
/// the page's other address that is neither the copy's source nor its
/// destination names it.
static TILE_SIDE: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

/// Whether `[at, at + PAGE)` lies in [`TILE_SIDE`].
fn tile_side(at: usize) -> bool {
    let (start, end) = (TILE_SIDE[0].load(Ordering::Relaxed), TILE_SIDE[1].load(Ordering::Relaxed));
    start != 0 && at >= start && at + PAGE <= end
}

/// Learns [`TILE_SIDE`] from a page-mapping copy: `slice` is shown at `to`
/// from now on, mapped from `from`.
fn learn_tile_side(slice: &Slice, to: usize, from: usize) {
    if TILE_SIDE[0].load(Ordering::Relaxed) != 0 {
        return;
    }
    let others: Vec<usize> = {
        let shown = SHOWN.read().unwrap_or_else(|e| e.into_inner());
        shown.at(slice).into_iter().map(|(at, _)| at).filter(|&at| at != to && at != from).collect()
    };
    let reservations = PAGE_RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
    let holding = |at: usize| reservations.iter().copied().find(|&(base, bytes)| at >= base && at - base < bytes);
    // Not the reservation of the source (the pool) or of the destination.
    let (pool, card) = (holding(from), holding(to));
    let Some((base, bytes)) = others.iter().filter_map(|&at| holding(at)).find(|r| Some(*r) != pool && Some(*r) != card) else {
        return;
    };
    TILE_SIDE[1].store(base + bytes, Ordering::Relaxed);
    TILE_SIDE[0].store(base, Ordering::Relaxed);
    tracing::info!(
        "the title's tile pages: shown to the card in {:#x}+{:#x}, to the processor in {base:#x}+{bytes:#x} (learnt from a page-mapping copy: \
         {to:#x} shows the page that {:#x} shows); scattered mappings there are noted, not mapped (VICTORY_TILES_TABLE_SCATTER)",
        card.map_or(0, |r| r.0),
        card.map_or(0, |r| r.1),
        others.first().copied().unwrap_or(0)
    );
}

/// Pages given another place in their section so far by [`arrange`], and
/// the times it found a page that was not fresh.
static ARRANGED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Before `pages` are mapped at `base`: if `base` lies in a 32-bit graphics
/// reservation ([`LOW_RESERVATIONS`]) whose pages are all one section of
/// the same size, the page numbers are given the slices of that section in
/// the reservation's address order (each page at its offset in the
/// reservation), so that the reservation becomes one stretch of the section
/// and the GPU side can open it as one heap.
///
/// Grand Theft Auto VI takes all the pages of its 185 MB heap in one call
/// and maps its five pieces in another order than their addresses (run
/// port1-1: "Scattered"). Only fresh slices are exchanged: never mapped,
/// never written (no commit bit), so every page still reads as zeros and
/// which slice a number names is not observable by the title.
fn arrange(base: usize, pages: &[usize]) {
    let Some((first, bytes)) = LOW_RESERVATIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .copied()
        .find(|&(at, len)| at <= base && base + pages.len() * PAGE <= at + len)
    else {
        return;
    };
    let mut table = page_table_mut();
    let Some(section) = pages.first().and_then(|p| table.pages.get(p)).map(|s| s.section.clone()) else {
        return;
    };
    if section.pages * PAGE < bytes
        || !pages.iter().all(|p| table.pages.get(p).is_some_and(|s| Arc::ptr_eq(&s.section, &section)))
    {
        static SAID: AtomicU64 = AtomicU64::new(0);
        if SAID.fetch_add(1, Ordering::Relaxed) < 4 {
            tracing::warn!(
                at = format_args!("{base:#x}"),
                pages = pages.len(),
                section_pages = section.pages,
                reservation = bytes / PAGE,
                "renderer port 1: pages mapped into the 32-bit heap are not of one section as big as it: left where they are"
            );
        }
        return;
    }
    let fresh = |index: usize| section.committed[index / 64].load(Ordering::Acquire) >> (index % 64) & 1 == 0;
    // Which number has which slice of the section.
    let mut owner: HashMap<usize, usize> = table
        .pages
        .iter()
        .filter(|(_, s)| Arc::ptr_eq(&s.section, &section))
        .map(|(&number, s)| (s.index, number))
        .collect();
    let mut moved = 0u64;
    for (i, number) in pages.iter().enumerate() {
        let want = (base - first) / PAGE + i;
        let Some(have) = table.pages.get(number).map(|s| s.index) else {
            continue;
        };
        if have == want {
            continue;
        }
        if !fresh(have) || !fresh(want) {
            ARRANGED[1].fetch_add(1, Ordering::Relaxed);
            continue;
        }
        if let Some(other) = owner.get(&want).copied()
            && let Some(slice) = table.pages.get_mut(&other)
        {
            slice.index = have;
            owner.insert(have, other);
        }
        if let Some(slice) = table.pages.get_mut(number) {
            slice.index = want;
        }
        owner.insert(want, *number);
        moved += 1;
    }
    if moved > 0 {
        let all = ARRANGED[0].fetch_add(moved, Ordering::Relaxed) + moved;
        tracing::info!(
            at = format_args!("{base:#x}"),
            pages = pages.len(),
            moved,
            all,
            not_fresh = ARRANGED[1].load(Ordering::Relaxed),
            "renderer port 1: the title's 32-bit graphics pages given their section's slices in address order"
        );
    }
}

/// Maps `n` pages at `address`, in place of what is mapped there; null
/// `pages` unmaps. Returns `address`, or null if a page or the host fails.
pub extern "system" fn XMemMapPhysicalPages(
    address: *mut c_void,
    n: usize,
    pages: *const usize,
) -> *mut c_void {
    let base = address as usize;
    // Memory of the mapping the title's graphics buffer is
    // (`VICTORY_OWN_BUFFER_REDIRECT`): it is card memory already; no page of
    // the title's is shown there, and none is taken away.
    if victory_gpu::ownbuf::redirect_in_mapping(base) {
        victory_gpu::ownbuf::redirect_answered(2, base, n.saturating_mul(PAGE), u32::from(!pages.is_null()));
        return address;
    }
    // Read before any lock is taken: a fault in title memory may wait for
    // the mapping call that holds them.
    // SAFETY: the title passes `n` page numbers, or null.
    let pages = (!pages.is_null()).then(|| unsafe { std::slice::from_raw_parts(pages, n) }.to_vec());
    // After the GPU's mappings put aside over the range ([`aliases_later`]).
    victory_gpu::maps::clear(base, n.saturating_mul(PAGE));
    if port_on()
        && let Some(pages) = &pages
    {
        arrange(base, pages);
    }
    let mut costed = Costed::begin(Some(n));
    let _called = victory_gpu::timeline::span("the title's XMemMapPhysicalPages");
    let _busy = Busy::begin();
    let mut physical = physical();
    if let Some(costed) = &mut costed {
        costed.waited = costed.started.elapsed().as_nanos() as u64;
    }
    // Until the pages are mapped again: `unmap` takes whole views away and
    // maps what stays of them again, and a mapped view is a reservation
    // until it is committed. A read of title memory in place must not fall
    // into that gap (`victory_gpu::title_memory_remapping`).
    let _changing = victory_gpu::title_memory_remapping();
    unmap(&mut physical, base, n * PAGE);
    let Some(pages) = pages else {
        return address;
    };
    let slices: Vec<Option<Slice>> = {
        let table = page_table();
        pages.iter().map(|page| table.pages.get(page).cloned()).collect()
    };
    let mut i = 0;
    while i < n {
        let Some(first) = slices[i].clone() else {
            tracing::warn!(page = pages[i], "XMemMapPhysicalPages: unknown page");
            return std::ptr::null_mut();
        };
        // One view per run of consecutive slices of one section.
        let run = 1 + slices[i + 1..]
            .iter()
            .zip(1..)
            .take_while(|&(slice, k)| {
                slice.as_ref().is_some_and(|s| {
                    Arc::ptr_eq(&s.section, &first.section) && s.index == first.index + k
                })
            })
            .count();
        if !map(&mut physical, base + i * PAGE, run * PAGE, first) {
            return std::ptr::null_mut();
        }
        i += run;
    }
    address
}

/// One page at each address; null `pages`, or a page number 0, unmaps
/// (the title passes 0 for addresses to clear).
pub extern "system" fn XMemMapPhysicalPagesScatter(
    addresses: *const *mut c_void,
    n: usize,
    pages: *const usize,
) -> BOOL {
    if !victory_gpu::tiletable::counted() {
        return scatter_call(addresses, n, pages);
    }
    // Counted for the table's line, mapped or noted.
    let began = std::time::Instant::now();
    let done = scatter_call(addresses, n, pages);
    victory_gpu::tiletable::called(true, n, began.elapsed().as_nanos() as u64);
    done
}

/// [`XMemMapPhysicalPagesScatter`].
fn scatter_call(addresses: *const *mut c_void, n: usize, pages: *const usize) -> BOOL {
    if addresses.is_null() {
        return 0;
    }
    lift_thread();
    // After the GPU's mappings put aside over the addresses ([`aliases_later`]).
    if n > 0 {
        // SAFETY: the title passes `n` addresses.
        let all = unsafe { std::slice::from_raw_parts(addresses, n) };
        let pages: Vec<(usize, usize)> = all.iter().map(|&a| (a as usize, (a as usize).saturating_add(PAGE))).collect();
        victory_gpu::maps::clear_all(&pages);
    }
    if victory_gpu::tiletable::scatter() && n > 0 {
        // Read before any lock is taken, as in `XMemMapPhysicalPages`.
        let wanted: Vec<(usize, usize)> = (0..n)
            // SAFETY: the title passes `n` addresses and, unless null, `n` pages.
            .map(|i| unsafe { (*addresses.add(i) as usize, if pages.is_null() { 0 } else { *pages.add(i) }) })
            .collect();
        // Noted, not mapped (`victory_gpu::tiletable`), where the title
        // shows its tile pages to the processor ([`TILE_SIDE`]): such a page
        // is mapped when something touches it. Any other call as ever.
        if wanted.iter().all(|w| tile_side(w.0)) {
            let _called = victory_gpu::timeline::span("the title's XMemMapPhysicalPages");
            return scatter_noted(&wanted).into();
        }
    }
    if side_by_side() > 1 && n > 1 {
        // Read before any lock is taken, as in `XMemMapPhysicalPages`.
        let wanted: Vec<(usize, usize)> = (0..n)
            // SAFETY: the title passes `n` addresses and, unless null, `n` pages.
            .map(|i| unsafe { (*addresses.add(i) as usize, if pages.is_null() { 0 } else { *pages.add(i) }) })
            .collect();
        if wanted.iter().all(|w| w.0 % PAGE == 0) {
            return scatter(&wanted).into();
        }
    }
    if map_runs() != Runs::Off && n > 0 {
        let wanted: Vec<(usize, usize)> = (0..n)
            // SAFETY: the title passes `n` addresses and, unless null, `n` pages.
            .map(|i| unsafe { (*addresses.add(i) as usize, if pages.is_null() { 0 } else { *pages.add(i) }) })
            .collect();
        return scatter_runs(&wanted, map_runs()).into();
    }
    scatter_paged(addresses, n, pages)
}

/// [`XMemMapPhysicalPagesScatter`] one page after the other (as with
/// `VICTORY_MAP_RUNS=0`).
fn scatter_paged(addresses: *const *mut c_void, n: usize, pages: *const usize) -> BOOL {
    for i in 0..n {
        // SAFETY: the title passes `n` addresses and, unless null, `n` pages.
        let (address, page) = unsafe {
            (
                *addresses.add(i),
                if pages.is_null() || *pages.add(i) == 0 {
                    std::ptr::null()
                } else {
                    pages.add(i)
                },
            )
        };
        if XMemMapPhysicalPages(address, 1, page).is_null() {
            return 0;
        }
    }
    1
}

/// Maps the physical pages shown at `[from, from + len)` at `to` as well,
/// in place of what `to` shows; `from` 0 unmaps. The GPU's page-mapping
/// copies (`victory_gpu`, queue `CopyPageMappingsBatchX`):
/// the title maps pages into a pool view, then has the GPU map them into its tiled
/// heap. Page by page; false if a source page is not mapped physical memory.
pub fn map_alias(to: u64, from: u64, len: u64) -> bool {
    alias_with(to as usize, from as usize, len as usize, map_runs())
}

/// [`map_alias`], in runs ([`map_runs`]) or page by page.
fn alias_with(to: usize, from: usize, len: usize, runs: Runs) -> bool {
    let _costed = Costed::begin(None);
    let _busy = Busy::begin();
    let mut physical = physical();
    let whole = |a: usize| a.is_multiple_of(PAGE);
    let overlap = from != 0 && from < to.saturating_add(len) && to < from.saturating_add(len);
    if runs != Runs::Off && whole(to) && whole(from) && whole(len) && !overlap {
        // What the source shows, looked at before anything changes (it does
        // not overlap the destination, so the old order sees the same); a
        // page of it not mapped: page by page, which fails as before.
        let wanted: Option<Vec<Option<Slice>>> = (0..len / PAGE)
            .map(|k| if from == 0 { Some(None) } else { physical.slice_at(from + k * PAGE).map(Some) })
            .collect();
        if let Some(wanted) = wanted {
            return apply(&mut physical, to, &wanted, runs == Runs::Join);
        }
    }
    alias_paged(&mut physical, to, from, len)
}

/// [`map_alias`] page by page (`VICTORY_MAP_RUNS=0`): the range is unmapped,
/// then each page mapped on its own.
fn alias_paged(physical: &mut Physical, to: usize, from: usize, len: usize) -> bool {
    // As in `XMemMapPhysicalPages`: no read in place meets the gap.
    let _changing = victory_gpu::title_memory_remapping();
    unmap(physical, to, len);
    for k in (0..len).step_by(PAGE) {
        if from == 0 {
            break;
        }
        let at = from + k;
        let Some(slice) = physical.slice_at(at) else {
            return false;
        };
        if !map(physical, to + k, PAGE, slice) {
            return false;
        }
    }
    true
}

/// How the GPU's page-mapping copies and the title's scattered pages are
/// changed on the calling thread (`VICTORY_MAP_RUNS`):
/// - `1` (default): only the pages that show something else than asked are
///   unmapped (by runs) and mapped (a view per page, as before); a page that
///   shows the asked page already is left alone, its guards with it
///   (nothing it shows changed);
/// - `join`: as `1`, and a run of consecutive pages of one section becomes
///   one view, the placeholders it covers joined first: 2 calls for a run
///   instead of one per page, but a later change of part of the view costs
///   up to 5 (it is unmapped whole and the rest mapped again);
/// - `0`: page by page, as before.
///
/// What the address space shows afterwards is the same in all three
/// (`runs_leave_what_pages_leave`, which also counts the calls of each).
/// The title's streaming maps and unmaps a view per page, each a call into
/// the kernel under the address-space lock that every page fault of the
/// process takes too (7,000-13,000 a frame on the fast line): 16 of 172
/// running samples of the title's threads were in those calls, under
/// `CopyPageMappings` (speed round two's stacks, `VICTORY_MAP_THREADS=1`).
fn map_runs() -> Runs {
    static RUNS: LazyLock<Runs> = LazyLock::new(|| match std::env::var("VICTORY_MAP_RUNS").as_deref().map(str::trim) {
        Ok("0") => Runs::Off,
        Ok("join") => Runs::Join,
        _ => Runs::Pages,
    });
    *RUNS
}

/// See [`map_runs`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Runs {
    Off,
    Pages,
    Join,
}

/// Whether two slices are the same page.
fn same_page(a: Option<&Slice>, b: Option<&Slice>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(&a.section, &b.section) && a.index == b.index,
        _ => false,
    }
}

/// Makes the pages from `to` on show `wanted` (`None`: nothing): the pages
/// that show something else now are unmapped by runs and mapped again, with
/// `join` each run of consecutive slices of one section as one view. With
/// [`PHYSICAL`] held; false if the host refuses a mapping.
fn apply(physical: &mut Physical, to: usize, wanted: &[Option<Slice>], join: bool) -> bool {
    let changed: Vec<bool> = wanted
        .iter()
        .enumerate()
        .map(|(k, w)| !same_page(w.as_ref(), physical.slice_at(to + k * PAGE).as_ref()))
        .collect();
    let kept = changed.iter().filter(|&&c| !c).count();
    if kept > 0 && super::dstorage::stream_log::on() {
        MAPPING[17].fetch_add(kept as u64, Ordering::Relaxed);
    }
    if kept == wanted.len() {
        return true;
    }
    let _changing = victory_gpu::title_memory_remapping();
    let mut k = 0;
    while k < wanted.len() {
        if !changed[k] {
            k += 1;
            continue;
        }
        let start = k;
        while k < wanted.len() && changed[k] {
            k += 1;
        }
        unmap(physical, to + start * PAGE, (k - start) * PAGE);
        let mut i = start;
        while i < k {
            let Some(first) = wanted[i].clone() else {
                i += 1;
                continue;
            };
            let run = if !join {
                1
            } else {
                1 + wanted[i + 1..k]
                    .iter()
                    .zip(1..)
                    .take_while(|&(w, n)| {
                        w.as_ref().is_some_and(|w| Arc::ptr_eq(&w.section, &first.section) && w.index == first.index + n)
                    })
                    .count()
            };
            if !map_run(physical, to + i * PAGE, run, first) {
                return false;
            }
            i += run;
        }
    }
    true
}

/// Maps `n` slices from `first` on at `base`, all placeholders now: as one
/// view, the placeholders the views unmapped there left joined first (one
/// call for any number); page by page if the host will not.
fn map_run(physical: &mut Physical, base: usize, n: usize, first: Slice) -> bool {
    let len = n * PAGE;
    if n == 1 {
        return map(physical, base, len, first);
    }
    join(physical, base, len);
    if map(physical, base, len, first.clone()) {
        return true;
    }
    (0..n).all(|k| {
        let slice = Slice { index: first.index + k, section: first.section.clone() };
        map(physical, base + k * PAGE, PAGE, slice)
    })
}

/// Joins the placeholders views left in `[base, base + len)` into one when
/// they cover it exactly (one call), noted as the next view's own. Else
/// nothing: [`map`] cuts the range out of a larger placeholder.
fn join(physical: &mut Physical, base: usize, len: usize) {
    const MEM_COALESCE_PLACEHOLDERS: u32 = 1;
    let mut at = base;
    let mut tiles = Vec::new();
    while at < base + len {
        match physical.holes.get(&at) {
            Some(&n) if at + n <= base + len => {
                tiles.push(at);
                at += n;
            }
            _ => return,
        }
    }
    if tiles.len() < 2 {
        return;
    }
    // SAFETY: placeholders of views of ours, nothing mapped in them.
    let joined = counted(Call::Join, || unsafe {
        VirtualFree(base as *mut c_void, len, MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS)
    });
    if joined != 0 {
        for at in tiles {
            physical.holes.remove(&at);
        }
        physical.holes.insert(base, len);
    }
}

/// Maps or unmaps (page number 0) one page at each address, with the result
/// of [`scatter_paged`], by runs of consecutive addresses ([`apply`]). A run
/// with a page the title does not own, or not on a page boundary: page by
/// page, which fails where the old order did.
fn scatter_runs(wanted: &[(usize, usize)], runs: Runs) -> bool {
    let mut at = 0;
    while at < wanted.len() {
        // Consecutive pages, each address once.
        let mut end = at + 1;
        while end < wanted.len() && wanted[end].0 == wanted[end - 1].0.wrapping_add(PAGE) {
            end += 1;
        }
        let part = &wanted[at..end];
        at = end;
        let base = part[0].0;
        let slices: Option<Vec<Option<Slice>>> = {
            let table = page_table();
            part.iter()
                .map(|&(_, page)| if page == 0 { Some(None) } else { table.pages.get(&page).cloned().map(Some) })
                .collect()
        };
        let done = match slices {
            Some(slices) if base.is_multiple_of(PAGE) => {
                let mut costed = Costed::begin(Some(part.len()));
                let _called = victory_gpu::timeline::span("the title's XMemMapPhysicalPages");
                let _busy = Busy::begin();
                let mut physical = physical();
                if let Some(costed) = &mut costed {
                    costed.waited = costed.started.elapsed().as_nanos() as u64;
                }
                apply(&mut physical, base, &slices, runs == Runs::Join)
            }
            _ => {
                let (addresses, pages): (Vec<*mut c_void>, Vec<usize>) =
                    part.iter().map(|&(a, p)| (a as *mut c_void, p)).unzip();
                scatter_paged(addresses.as_ptr(), part.len(), pages.as_ptr()) != 0
            }
        };
        if !done {
            return false;
        }
    }
    true
}

/// [`map_alias`] of many ranges, in order.
pub fn map_aliases(ranges: &[(u64, u64, u64)]) -> bool {
    let _costed = Costed::begin(None);
    lift_thread();
    if side_by_side() <= 1 {
        return aliases_serial(ranges, map_runs());
    }
    // By the page: the address, and the one whose page it is to show.
    let pages: Vec<(usize, Option<usize>)> = ranges
        .iter()
        .flat_map(|&(to, from, len)| {
            (0..len as usize).step_by(PAGE).map(move |k| (to as usize + k, (from != 0).then_some(from as usize + k)))
        })
        .collect();
    if pages.iter().any(|p| p.0 % PAGE != 0 || p.1.is_some_and(|from| from % PAGE != 0)) {
        return ranges.iter().all(|&(to, from, len)| map_alias(to, from, len));
    }
    let mut ok = true;
    let mut at = 0;
    while at < pages.len() {
        let _busy = Busy::begin();
        let mut physical = physical();
        let mut ops: Vec<Op> = Vec::new();
        let mut touched = std::collections::HashSet::new();
        for &(to, from) in &pages[at..] {
            // A page the group changes already, or one it would be mapped
            // from: after it.
            if ops.len() == GROUP || touched.contains(&to) || from.is_some_and(|from| touched.contains(&from)) {
                break;
            }
            let slice = from.map(|from| physical.slice_at(from));
            ok &= !matches!(slice, Some(None));
            touched.insert(to);
            at += 1;
            // Showing it already ([`map_runs`]).
            if map_runs() != Runs::Off && same_page(slice.clone().flatten().as_ref(), physical.slice_at(to).as_ref()) {
                continue;
            }
            ops.push(Op::new(to, slice.flatten()));
        }
        let _changing = victory_gpu::title_memory_remapping();
        ok &= change(&mut physical, ops);
    }
    ok
}

/// [`map_aliases`] on the calling thread. With [`map_runs`], ranges whose
/// destinations follow each other (`CopyPageMappings` gathers a range of one
/// constant page as a range per page) are one [`apply`], unless a source
/// overlaps the destinations (then a later range could read what an earlier
/// one mapped) or a source page is not mapped (then each range on its own,
/// which fails where the old order did).
fn aliases_serial(ranges: &[(u64, u64, u64)], runs: Runs) -> bool {
    let one = |&(to, from, len): &(u64, u64, u64)| alias_with(to as usize, from as usize, len as usize, runs);
    if runs == Runs::Off {
        return ranges.iter().all(one);
    }
    let whole = |a: u64| a.is_multiple_of(PAGE as u64);
    let mut i = 0;
    while i < ranges.len() {
        let first = i;
        let (to, _, mut len) = ranges[i];
        i += 1;
        while let Some(&(next, _, n)) = ranges.get(i) {
            if next != to + len {
                break;
            }
            len += n;
            i += 1;
        }
        let group = &ranges[first..i];
        let fits = group.iter().all(|&(t, f, n)| {
            whole(t) && whole(f) && whole(n) && (f == 0 || f >= to + len || f + n <= to)
        });
        if group.len() == 1 || !fits {
            if !group.iter().all(one) {
                return false;
            }
            continue;
        }
        let _costed = Costed::begin(None);
        let _busy = Busy::begin();
        let mut physical = physical();
        let wanted: Option<Vec<Option<Slice>>> = group
            .iter()
            .flat_map(|&(_, from, n)| (0..n as usize / PAGE).map(move |k| (from as usize, k)))
            .map(|(from, k)| if from == 0 { Some(None) } else { physical.slice_at(from + k * PAGE).map(Some) })
            .collect();
        let done = match wanted {
            Some(wanted) => apply(&mut physical, to as usize, &wanted, runs == Runs::Join),
            None => {
                drop(physical);
                group.iter().all(one)
            }
        };
        if !done {
            return false;
        }
    }
    true
}

/// [`map_aliases`] to be done later by the GPU side's mapper
/// (`VICTORY_MAPS_ASIDE`, `victory_gpu::maps`): what each source page shows
/// is looked up now, under the views' lock and with no system call; the
/// returned work changes the destinations as [`aliases_serial`] does, run by
/// run of consecutive addresses ([`apply`], or page by page with
/// `VICTORY_MAP_RUNS=0`), and stops at the first the host refuses, as that
/// does.
///
/// `None`, for the caller to map them now: a range not on page boundaries, a
/// source that overlaps a destination of the batch (a later range would read
/// what an earlier one mapped), or a source page not mapped (it fails there,
/// after what comes before it, as before). A source that a batch put aside
/// earlier still changes is looked up after it.
pub fn aliases_later(ranges: &[(u64, u64, u64)]) -> Option<victory_gpu::maps::Apply> {
    let whole = |a: u64| a.is_multiple_of(PAGE as u64);
    if ranges.iter().any(|&(t, f, n)| !whole(t) || !whole(f) || !whole(n)) {
        return None;
    }
    let mut destinations: Vec<(usize, usize)> =
        ranges.iter().filter(|r| r.2 > 0).map(|&(t, _, n)| (t as usize, (t + n) as usize)).collect();
    destinations.sort_unstable();
    let mut joined: Vec<(usize, usize)> = Vec::with_capacity(destinations.len());
    for (a, b) in destinations {
        match joined.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => joined.push((a, b)),
        }
    }
    let sources = || ranges.iter().filter(|r| r.1 != 0 && r.2 > 0).map(|&(_, f, n)| (f as usize, (f + n) as usize));
    if sources().any(|(a, b)| victory_gpu::maps::meets(&joined, a, b)) {
        return None;
    }
    for (a, b) in sources() {
        victory_gpu::maps::clear(a, b - a);
    }
    // Not under [`PHYSICAL`], which the mapper holds through the host calls
    // of a run (a page being changed reads as absent: mapped by the caller).
    let wanted: Vec<(usize, Option<Slice>)> = {
        let views = views();
        ranges
            .iter()
            .flat_map(|&(to, from, n)| (0..n as usize / PAGE).map(move |k| (to as usize + k * PAGE, from as usize, k)))
            .map(|(to, from, k)| match from {
                0 => Some((to, None)),
                _ => slice_in(&views, from + k * PAGE).map(|slice| (to, Some(slice))),
            })
            .collect::<Option<_>>()?
    };
    let runs = map_runs();
    Some(Box::new(move || aliases_now(&wanted, runs)))
}

/// What [`aliases_later`] returns does: each run of consecutive addresses
/// made to show what was looked up.
fn aliases_now(wanted: &[(usize, Option<Slice>)], runs: Runs) -> bool {
    let _costed = Costed::begin(None);
    let _busy = Busy::begin();
    let mut i = 0;
    while i < wanted.len() {
        let start = i;
        i += 1;
        while i < wanted.len() && wanted[i].0 == wanted[i - 1].0 + PAGE {
            i += 1;
        }
        let base = wanted[start].0;
        let slices: Vec<Option<Slice>> = wanted[start..i].iter().map(|w| w.1.clone()).collect();
        let mut physical = physical();
        let done = if runs == Runs::Off {
            // As [`alias_paged`]: the run unmapped, then each page mapped.
            let _changing = victory_gpu::title_memory_remapping();
            unmap(&mut physical, base, slices.len() * PAGE);
            slices.iter().enumerate().all(|(k, slice)| {
                slice.as_ref().is_none_or(|slice| map(&mut physical, base + k * PAGE, PAGE, slice.clone()))
            })
        } else {
            apply(&mut physical, base, &slices, runs == Runs::Join)
        };
        if !done {
            return false;
        }
    }
    true
}

/// Unmaps the view the GPU side's table mapped at its page `at` when the
/// page was touched (`victory_gpu::tiletable::fault`). With the page's entry
/// held, [`PHYSICAL`] and the change of mapping
/// (`victory_gpu::title_memory_remapping`).
fn unmap_touched(physical: &mut Physical, at: usize) {
    // SAFETY: a view the table mapped; it becomes a placeholder again.
    let gone = counted(Call::Unmap, || unsafe {
        UnmapViewOfFile2(GetCurrentProcess(), MEMORY_MAPPED_VIEW_ADDRESS { Value: at as *mut c_void }, MEM_PRESERVE_PLACEHOLDER)
    });
    if gone != 0 {
        physical.holes.insert(at, PAGE);
    }
    victory_gpu::tiletable::unmapped_again();
}

/// Makes the pages from `to` on show `wanted` (`None`: nothing) with no view
/// of them (`VICTORY_TILES_TABLE`): what each shows is noted here as a view
/// of one page ([`VIEWS`], [`SHOWN`]: who asks what an address shows, or
/// where a page is seen, is answered as for a mapped one) and in the GPU
/// side's table (`victory_gpu::tiletable`), which reads the page's bytes in
/// the section's kept view and maps the page at its own address if anything
/// touches it there. No call into the host, but for a page that was touched
/// (its view goes first) and for one whose section has no kept view (mapped
/// as ever). The GPU side is told once for each run of pages that change
/// (`title_memory_unmapping`: what was there is gone, what is there is new),
/// and of the views there now. Pages that show what is asked already are
/// left as they are, mapped or noted. With [`PHYSICAL`] held; false if the
/// host refuses a mapping.
fn note_pages(physical: &mut Physical, to: usize, wanted: &[Option<Slice>]) -> bool {
    let now: Vec<Option<Slice>> = {
        let views = views();
        (0..wanted.len()).map(|k| slice_in(&views, to + k * PAGE)).collect()
    };
    let same = |k: usize| same_page(wanted[k].as_ref(), now[k].as_ref());
    let mut ok = true;
    let mut k = 0;
    while k < wanted.len() {
        if same(k) {
            k += 1;
            continue;
        }
        let start = k;
        while k < wanted.len() && !same(k) {
            k += 1;
        }
        ok &= note_run(physical, to + start * PAGE, &wanted[start..k]);
    }
    ok
}

/// [`note_pages`] for a run of pages that all change.
fn note_run(physical: &mut Physical, base: usize, wanted: &[Option<Slice>]) -> bool {
    use victory_gpu::tiletable;
    let len = wanted.len() * PAGE;
    // The views there now.
    let mut old: Vec<(usize, usize)> = {
        let views = views();
        let first = views.range(..=base).next_back().filter(|(at, (size, _))| *at + size > base).map(|(at, (size, _))| (*at, *size));
        first.into_iter().chain(views.range(base + 1..base + len).map(|(at, (size, _))| (*at, *size))).collect()
    };
    // Held from the first call into the host on: no read in place meets a
    // page while its view is away. Taken before an entry is held (a reader
    // in place that touches the page waits for the entry).
    let mut changing = None;
    if old.iter().any(|&(at, size)| size != PAGE || !tiletable::tabled(at)) {
        // Views mapped the old way: they go as ever (and the noted ones with them).
        changing = Some(victory_gpu::title_memory_remapping());
        unmap(physical, base, len);
        old.clear();
    }
    // Page by page, each in one step: what it shows changes with no moment
    // in which it shows nothing.
    let mut noted: Vec<(usize, &Slice)> = Vec::new();
    let mut mapped: Vec<(usize, &Slice)> = Vec::new();
    for (i, want) in wanted.iter().enumerate() {
        let at = base + i * PAGE;
        let bytes = want.as_ref().and_then(|slice| slice.section.noted_at(slice.index));
        if bytes.is_none() && !tiletable::tabled(at) {
            mapped.extend(want.as_ref().map(|slice| (at, slice)));
            continue;
        }
        let Some(mut held) = tiletable::hold(at) else {
            mapped.extend(want.as_ref().map(|slice| (at, slice)));
            continue;
        };
        if held.real() && changing.is_none() {
            drop(held);
            changing = Some(victory_gpu::title_memory_remapping());
            match tiletable::hold(at) {
                Some(again) => held = again,
                None => continue,
            }
        }
        if held.real() {
            unmap_touched(physical, at);
        }
        match (bytes, want) {
            (Some(bytes), Some(slice)) => {
                held.put(bytes);
                noted.push((at, slice));
            }
            _ => {
                held.clear();
                mapped.extend(want.as_ref().map(|slice| (at, slice)));
            }
        }
    }
    // What was noted there before: forgotten. (Dropped last: a section may
    // go with its last view.)
    let gone: Vec<(usize, Slice)> = {
        let mut views = views_mut();
        old.iter().filter_map(|&(at, _)| views.remove(&at).map(|(_, slice)| (at, slice))).collect()
    };
    {
        let mut shown = shown_mut();
        for (at, slice) in &gone {
            shown.forget(*at, PAGE, slice);
        }
        // Noted before the GPU side is told, as in `map`.
        for &(at, slice) in &noted {
            shown.note(at, PAGE, slice);
        }
    }
    // What the run showed is gone, what it shows is new: its guards, the
    // textures placed there and the census are told, once.
    victory_gpu::title_memory_unmapping(base, len);
    // A view a page, as they are noted here: the GPU side forgets a view
    // whole when a part of it changes (`victory_gpu::title_memory_unmapping`),
    // and is told again only of what changed.
    for &(at, slice) in &noted {
        victory_gpu::title_memory_view(at, PAGE, slice.section.handle as usize, (slice.index * PAGE) as u64);
    }
    {
        let mut views = views_mut();
        for &(at, slice) in &noted {
            views.insert(at, (PAGE, slice.clone()));
        }
    }
    drop(gone);
    // A page that could not be noted: mapped.
    let mut ok = true;
    for (at, slice) in mapped {
        changing.get_or_insert_with(victory_gpu::title_memory_remapping);
        ok &= map(physical, at, PAGE, slice.clone());
    }
    ok
}

/// [`map_aliases`] with nothing mapped (`VICTORY_TILES_TABLE`,
/// `victory_gpu::tiletable`): what each destination page shows is noted
/// ([`note_pages`]), in the title's call, at once. Batches the old way would
/// not take whole (a range off page boundaries, a source that overlaps a
/// destination, a source page that is not mapped) go the old way, which fails
/// where it did.
pub fn aliases_noted(ranges: &[(u64, u64, u64)]) -> bool {
    let whole = |a: u64| a.is_multiple_of(PAGE as u64);
    if ranges.iter().any(|&(t, f, n)| !whole(t) || !whole(f) || !whole(n)) {
        return map_aliases(ranges);
    }
    let mut destinations: Vec<(usize, usize)> =
        ranges.iter().filter(|r| r.2 > 0).map(|&(t, _, n)| (t as usize, (t + n) as usize)).collect();
    destinations.sort_unstable();
    let mut joined: Vec<(usize, usize)> = Vec::with_capacity(destinations.len());
    for (a, b) in destinations {
        match joined.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => joined.push((a, b)),
        }
    }
    if ranges.iter().any(|&(_, f, n)| f != 0 && n > 0 && victory_gpu::maps::meets(&joined, f as usize, (f + n) as usize)) {
        return map_aliases(ranges);
    }
    let _costed = Costed::begin(None);
    lift_thread();
    let mut physical = physical();
    // What each source page shows, with the views held still.
    let wanted: Option<Vec<(usize, Option<Slice>)>> = {
        let views = views();
        ranges
            .iter()
            .flat_map(|&(to, from, n)| (0..n as usize / PAGE).map(move |k| (to as usize + k * PAGE, from as usize, k)))
            .map(|(to, from, k)| match from {
                0 => Some((to, None)),
                _ => slice_in(&views, from + k * PAGE).map(|slice| (to, Some(slice))),
            })
            .collect()
    };
    let Some(wanted) = wanted else {
        drop(physical);
        return map_aliases(ranges);
    };
    let mut ok = true;
    let mut i = 0;
    while i < wanted.len() {
        let start = i;
        i += 1;
        while i < wanted.len() && wanted[i].0 == wanted[i - 1].0 + PAGE {
            i += 1;
        }
        let slices: Vec<Option<Slice>> = wanted[start..i].iter().map(|w| w.1.clone()).collect();
        ok &= note_pages(&mut physical, wanted[start].0, &slices);
    }
    drop(physical);
    if TILE_SIDE[0].load(Ordering::Relaxed) == 0 {
        // Where the title shows these pages to the processor ([`TILE_SIDE`]).
        let sources = ranges.iter().flat_map(|&(_, from, n)| (0..n as usize / PAGE).map(move |k| if from == 0 { 0 } else { from as usize + k * PAGE }));
        for ((to, slice), from) in wanted.iter().zip(sources).take(64) {
            if let Some(slice) = slice {
                learn_tile_side(slice, *to, from);
            }
        }
    }
    ok
}

/// [`scatter_runs`] with nothing mapped (`VICTORY_TILES_TABLE_SCATTER`): by
/// runs of consecutive addresses, what each page shows is noted
/// ([`note_pages`]). A run with a page the title does not own, or not on a
/// page boundary: page by page, the old way, which fails where it did.
fn scatter_noted(wanted: &[(usize, usize)]) -> bool {
    let mut at = 0;
    while at < wanted.len() {
        let mut end = at + 1;
        while end < wanted.len() && wanted[end].0 == wanted[end - 1].0.wrapping_add(PAGE) {
            end += 1;
        }
        let part = &wanted[at..end];
        at = end;
        let base = part[0].0;
        let slices: Option<Vec<Option<Slice>>> = {
            let table = page_table();
            part.iter()
                .map(|&(_, page)| if page == 0 { Some(None) } else { table.pages.get(&page).cloned().map(Some) })
                .collect()
        };
        let done = match slices {
            Some(slices) if base.is_multiple_of(PAGE) => {
                let mut costed = Costed::begin(Some(part.len()));
                let mut physical = physical();
                if let Some(costed) = &mut costed {
                    costed.waited = costed.started.elapsed().as_nanos() as u64;
                }
                note_pages(&mut physical, base, &slices)
            }
            _ => {
                let (addresses, pages): (Vec<*mut c_void>, Vec<usize>) = part.iter().map(|&(a, p)| (a as *mut c_void, p)).unzip();
                scatter_paged(addresses.as_ptr(), part.len(), pages.as_ptr()) != 0
            }
        };
        if !done {
            return false;
        }
    }
    true
}

/// Maps (page number not 0) or unmaps each address; false if a page is not
/// the title's or the host refuses one.
fn scatter(wanted: &[(usize, usize)]) -> bool {
    let mut ok = true;
    let mut at = 0;
    while at < wanted.len() {
        let _busy = Busy::begin();
        let mut costed = Costed::begin(None);
        let mut ops: Vec<Op> = Vec::new();
        let mut physical = physical();
        if let Some(costed) = &mut costed {
            costed.waited = costed.started.elapsed().as_nanos() as u64;
        }
        {
            let table = page_table();
            let mut touched = std::collections::HashSet::new();
            for &(to, page) in &wanted[at..] {
                if ops.len() == GROUP || !touched.insert(to) {
                    break;
                }
                let slice = table.pages.get(&page).cloned();
                if page != 0 && slice.is_none() {
                    tracing::warn!(page, "XMemMapPhysicalPagesScatter: unknown page");
                    ok = false;
                }
                at += 1;
                // Showing it already ([`map_runs`]).
                if map_runs() != Runs::Off && same_page(slice.as_ref(), physical.slice_at(to).as_ref()) {
                    continue;
                }
                ops.push(Op::new(to, slice));
            }
        }
        if let Some(costed) = &mut costed {
            costed.pages = Some(ops.len());
        }
        let _changing = victory_gpu::title_memory_remapping();
        ok &= change(&mut physical, ops);
    }
    ok
}

/// Pages changed under the locks at once.
const GROUP: usize = 64;

/// How many threads map a group of pages side by side (`VICTORY_MAP_THREADS`;
/// 8 unless set; 1: the caller alone, a page after the other; `auto`: 1 while
/// mapping takes little of the time, [`WIDE`] while the title streams as fast
/// as its pages are mapped, [`Busy`]).
///
/// shortcut: `auto` is not the default. The intro's diner was there in time
/// with it (one run, textures-d3), but in the dorm, where each call takes 0.3
/// ms of something that only one at a time gets (until a step of the mission,
/// after which it takes 0.01), 16 threads map no more pages than one, and the
/// groups hold the mapping lock: 260 ms a frame against 125 (textures-d4, -d2).
///
/// Mapping and unmapping a view wait for a lock that every protection change
/// of a view takes too, and our guards make 100,000 of those a second, from
/// many threads, in the world: 0.2 to 4 ms a page. One thread stands in that
/// queue once at a time. In a bench (60,000 views, five threads changing
/// protections) one thread mapped 1,500 pages a second, eight 30,000.
fn side_by_side() -> usize {
    // Diagnostics: 1 and 8 by turns.
    #[cfg(all(windows, feature = "diagnostics"))]
    if let Some(on) = victory_gpu::switched("VICTORY_MAP_THREADS") {
        return if on { 8 } else { 1 };
    }
    match asked_threads() {
        Some(n) => n,
        None if BUSY.2.load(Ordering::Relaxed) => wide(),
        None => 1,
    }
}

/// Threads while the title streams fast: they stand in the host's queue side
/// by side, each for a millisecond or two a page in the world's first seconds.
/// Two thirds of the logical processors, 4 to 16: the 16 this was tuned
/// with on 24, 8 on a 6-core PC with 12.
fn wide() -> usize {
    wide_of(std::thread::available_parallelism().map_or(16, |n| n.get()))
}

fn wide_of(processors: usize) -> usize {
    (processors * 2 / 3).clamp(4, 16)
}

#[cfg(test)]
mod wide_tests {
    #[test]
    fn side_by_side_mappers_follow_the_machine() {
        assert_eq!(super::wide_of(24), 16, "as tuned");
        assert_eq!(super::wide_of(12), 8);
        assert_eq!(super::wide_of(4), 4);
    }
}

/// `VICTORY_MAP_THREADS` as a number; `None`: by how much there is to map.
fn asked_threads() -> Option<usize> {
    static ASKED: LazyLock<Option<usize>> = LazyLock::new(|| {
        match std::env::var("VICTORY_MAP_THREADS") {
            Ok(v) if v.trim() == "auto" => None,
            v => Some(v.ok().and_then(|v| v.trim().parse().ok()).unwrap_or(8).clamp(1, 32)),
        }
    });
    *ASKED
}

/// Of the window under way: when it began, the nanoseconds spent mapping in
/// it; and whether the last one was busy.
static BUSY: (Mutex<Option<std::time::Instant>>, AtomicU64, std::sync::atomic::AtomicBool) =
    (Mutex::new(None), AtomicU64::new(0), std::sync::atomic::AtomicBool::new(false));

/// Counts the time a mapping call of the title's takes, as long as it lives.
/// More than a quarter of a window, and the calls are what loading waits for
/// (one thread of the title's makes them); less than a twentieth, they are
/// not any more.
struct Busy(std::time::Instant);

impl Busy {
    fn begin() -> Busy {
        Busy(std::time::Instant::now())
    }
}

/// Whether mapping is busy after a window of `window` with `spent` in it.
fn busy_after(was: bool, spent: std::time::Duration, window: std::time::Duration) -> bool {
    spent * if was { 20 } else { 4 } > window
}

impl Drop for Busy {
    fn drop(&mut self) {
        const WINDOW: std::time::Duration = std::time::Duration::from_millis(250);
        let now = std::time::Instant::now();
        let all = BUSY.1.fetch_add((now - self.0).as_nanos() as u64, Ordering::Relaxed) + (now - self.0).as_nanos() as u64;
        let mut began = BUSY.0.lock().unwrap_or_else(|e| e.into_inner());
        let window = now - *began.get_or_insert(self.0);
        if window < WINDOW {
            return;
        }
        *began = Some(now);
        BUSY.1.store(0, Ordering::Relaxed);
        let was = BUSY.2.load(Ordering::Relaxed);
        let is = busy_after(was, std::time::Duration::from_nanos(all), window);
        if was != is {
            BUSY.2.store(is, Ordering::Relaxed);
            static SAID: AtomicU64 = AtomicU64::new(0);
            if asked_threads().is_none() && SAID.fetch_add(1, Ordering::Relaxed) < 200 {
                tracing::info!(
                    "title pages are mapped by {} (VICTORY_MAP_THREADS): {:.0} ms of the last {:.0} ms went into mapping calls",
                    if is { "several threads" } else { "the caller alone" },
                    all as f64 / 1e6,
                    window.as_secs_f64() * 1e3
                );
            }
        }
    }
}

/// A page of address space to unmap and, with a slice, map anew.
struct Op {
    at: usize,
    slice: Option<Slice>,
    /// A view of this page alone is there, to be unmapped.
    had: bool,
    /// The placeholder is the page's own (or will be, after the unmapping).
    own: bool,
}

impl Op {
    fn new(at: usize, slice: Option<Slice>) -> Op {
        Op { at, slice, had: false, own: false }
    }

    /// The system calls; whether the host did as asked.
    fn run(&self) -> bool {
        if self.had {
            // SAFETY: a view we mapped; it becomes a placeholder again.
            let gone = counted(Call::Unmap, || unsafe {
                UnmapViewOfFile2(
                    GetCurrentProcess(),
                    MEMORY_MAPPED_VIEW_ADDRESS { Value: self.at as *mut c_void },
                    MEM_PRESERVE_PLACEHOLDER,
                )
            });
            if gone == 0 {
                return false;
            }
        }
        let Some(slice) = &self.slice else {
            return true;
        };
        show(self.at, PAGE, slice, self.own)
    }
}

/// Does `ops`, each of another page, side by side: first what is noted of
/// the pages goes, then the system calls, then what is there now is noted.
/// With [`PHYSICAL`] and the change of mapping (`title_memory_remapping`)
/// held.
fn change(physical: &mut Physical, mut ops: Vec<Op>) -> bool {
    for op in &mut ops {
        if victory_gpu::tiletable::tabled(op.at) {
            // Noted, not mapped ([`note_pages`]): let go as any view is.
            unmap(physical, op.at, PAGE);
        }
        let there = views()
            .range(..=op.at)
            .next_back()
            .filter(|(base, view)| op.at < **base + view.0)
            .map(|(base, view)| (*base, view.0));
        match there {
            Some((base, PAGE)) if base == op.at => {
                let gone = views_mut().remove(&op.at);
                if let Some((size, slice)) = gone {
                    shown_mut().forget(op.at, size, &slice);
                }
                victory_gpu::title_memory_unmapping(op.at, PAGE);
                physical.holes.remove(&op.at);
                (op.had, op.own) = (true, lean());
            }
            // Part of a larger view.
            Some(_) => {
                unmap(physical, op.at, PAGE);
            }
            None => {}
        }
        if op.had {
            continue;
        }
        op.own = physical.holes.remove(&op.at) == Some(PAGE) && lean();
        if op.slice.is_some() && !op.own {
            // Cut out of a larger placeholder here, not side by side: a
            // thread that maps a piece while others cut the same one can
            // fail.
            split(op.at, PAGE);
            op.own = true;
        }
    }
    let done = pool::all(ops);
    let mut ok = true;
    for (op, done) in done {
        match op.slice {
            Some(slice) if done => {
                // As in `map`.
                shown_mut().note(op.at, PAGE, &slice);
                victory_gpu::title_memory_remapped(op.at, PAGE);
                victory_gpu::title_memory_view(op.at, PAGE, slice.section.handle as usize, (slice.index * PAGE) as u64);
                views_mut().insert(op.at, (PAGE, slice));
            }
            None if op.had && done => {
                physical.holes.insert(op.at, PAGE);
            }
            _ => ok &= done,
        }
    }
    ok
}

/// The threads that do the system calls of [`change`].
mod pool {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex, OnceLock};

    use super::{Op, side_by_side};

    struct Batch {
        ops: Vec<(Op, AtomicBool)>,
        next: AtomicUsize,
        /// Ops not done yet.
        left: AtomicUsize,
        over: (Mutex<bool>, Condvar),
    }

    impl Batch {
        /// Does ops until none is left to begin.
        fn work(&self) {
            loop {
                let i = self.next.fetch_add(1, Ordering::Relaxed);
                let Some((op, done)) = self.ops.get(i) else {
                    return;
                };
                done.store(op.run(), Ordering::Release);
                if self.left.fetch_sub(1, Ordering::AcqRel) == 1 {
                    *self.over.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
                    self.over.1.notify_all();
                }
            }
        }
    }

    struct Pool {
        batches: Mutex<VecDeque<Arc<Batch>>>,
        more: Condvar,
    }

    fn pool() -> &'static Pool {
        static POOL: OnceLock<Pool> = OnceLock::new();
        static STARTED: std::sync::Once = std::sync::Once::new();
        let pool = POOL.get_or_init(|| Pool { batches: Mutex::default(), more: Condvar::new() });
        STARTED.call_once(|| {
            let started = (1..super::asked_threads().unwrap_or_else(super::wide).max(side_by_side()))
                .filter(|i| std::thread::Builder::new().name(format!("mapping {i}")).spawn(|| serve(pool)).is_ok())
                .count();
            tracing::info!(started, "threads that map pages side by side (VICTORY_MAP_THREADS=1: none)");
        });
        pool
    }

    fn serve(pool: &Pool) {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
        };
        // SAFETY: a plain call on our own thread.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
        let mut batches = pool.batches.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let Some(batch) = batches.front().cloned() else {
                batches = pool.more.wait(batches).unwrap_or_else(|e| e.into_inner());
                continue;
            };
            if batch.next.load(Ordering::Relaxed) >= batch.ops.len() {
                // All begun: nobody needs to see it any more.
                if batches.front().is_some_and(|b| Arc::ptr_eq(b, &batch)) {
                    batches.pop_front();
                }
                continue;
            }
            drop(batches);
            batch.work();
            batches = pool.batches.lock().unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Runs `ops`; each with whether the host did it.
    pub(super) fn all(ops: Vec<Op>) -> Vec<(Op, bool)> {
        // Waking the others takes longer than a few quick calls.
        if ops.len() < 3 {
            return ops
                .into_iter()
                .map(|op| {
                    let done = op.run();
                    (op, done)
                })
                .collect();
        }
        let n = ops.len();
        let batch = Arc::new(Batch {
            ops: ops.into_iter().map(|op| (op, AtomicBool::new(false))).collect(),
            next: AtomicUsize::new(0),
            left: AtomicUsize::new(n),
            over: Default::default(),
        });
        let pool = pool();
        pool.batches.lock().unwrap_or_else(|e| e.into_inner()).push_back(batch.clone());
        if n > side_by_side() {
            pool.more.notify_all();
        } else {
            (1..n).for_each(|_| pool.more.notify_one());
        }
        batch.work();
        let mut over = batch.over.0.lock().unwrap_or_else(|e| e.into_inner());
        while !*over {
            over = batch.over.1.wait(over).unwrap_or_else(|e| e.into_inner());
        }
        drop(over);
        // No worker changes it any more (one may still hold it for a moment).
        batch
            .ops
            .iter()
            .map(|(op, done)| {
                let op = Op { at: op.at, slice: op.slice.clone(), had: op.had, own: op.own };
                (op, done.load(Ordering::Acquire))
            })
            .collect()
    }
}

/// Maps `slice` and the slices after it over `[base, base + len)`, which
/// must lie in one placeholder.
fn map(physical: &mut Physical, base: usize, len: usize, slice: Slice) -> bool {
    let own = physical.holes.remove(&base) == Some(len) && lean();
    if !show(base, len, &slice, own) {
        return false;
    }
    // Noted before the GPU side is told: bytes DirectStorage put in earlier,
    // without notice at these addresses ([`pages_written`]), are there by
    // the time the copies of them go.
    shown_mut().note(base, len, &slice);
    // New contents, read-write: the GPU side's copies no longer guard it.
    victory_gpu::title_memory_remapped(base, len);
    // What the range shows now, for the GPU side's in-place census.
    victory_gpu::title_memory_view(base, len, slice.section.handle as usize, (slice.index * PAGE) as u64);
    views_mut().insert(base, (len, slice));
    true
}

/// Cuts `[base, base + len)` out of the placeholder it is in (which fails
/// harmlessly when the range is the whole placeholder).
fn split(base: usize, len: usize) {
    // SAFETY: acts only on a placeholder.
    counted(Call::Split, || unsafe {
        VirtualFree(
            base as *mut c_void,
            len,
            MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER,
        )
    });
}

/// The system calls of [`map`]; `own`: the placeholder at `base` is `len`
/// long already.
fn show(base: usize, len: usize, slice: &Slice, own: bool) -> bool {
    let map_view = || {
        // SAFETY: maps the section over a placeholder; acts only on one.
        counted(Call::Map, || unsafe {
            MapViewOfFile3(
                slice.section.handle,
                GetCurrentProcess(),
                base as *const c_void,
                (slice.index * PAGE) as u64,
                len,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            )
        })
    };
    let mut view = if own { map_view() } else { MEMORY_MAPPED_VIEW_ADDRESS { Value: std::ptr::null_mut() } };
    if view.Value as usize != base {
        split(base, len);
        view = map_view();
    }
    if view.Value as usize != base {
        tracing::warn!(
            address = format_args!("{base:#x}"),
            len,
            error = %std::io::Error::last_os_error(),
            "mapping physical pages failed (not a placeholder?)"
        );
        return false;
    }
    if !slice.section.commit_shown(slice.index, base, len) {
        // SAFETY: the view just mapped, back to a placeholder.
        unsafe { UnmapViewOfFile2(GetCurrentProcess(), view, MEM_PRESERVE_PLACEHOLDER) };
        return false;
    }
    true
}

/// Commits the section pages a view shows (once per page, whichever view).
fn commit(base: usize, len: usize) -> bool {
    if on_wine() {
        return true; // sections are committed whole there
    }
    // SAFETY: `[base, base + len)` is a view of a reserved section.
    if !unsafe { VirtualAlloc(base as *const c_void, len, MEM_COMMIT, PAGE_READWRITE) }.is_null() {
        return true;
    }
    commit_refused(len, "physical pages", std::io::Error::last_os_error());
    false
}

/// Reports memory the host would not give: at the Windows commit limit to
/// `crashes.log`, since the title usually faults soon after on the null it
/// gets; otherwise as a warning.
fn commit_refused(len: usize, what: &str, error: std::io::Error) {
    if error.raw_os_error() == Some(ERROR_COMMITMENT_LIMIT as i32) {
        let mut info = PERFORMANCE_INFORMATION {
            cb: size_of::<PERFORMANCE_INFORMATION>() as u32,
            ..Default::default()
        };
        // SAFETY: the buffer and size describe a writable PERFORMANCE_INFORMATION.
        let queried = unsafe { K32GetPerformanceInfo(&mut info, info.cb) } != 0;
        victory_loader::log_crash(&commit_limit_message(
            len,
            what,
            &error,
            queried.then_some(&info),
        ));
    } else {
        tracing::warn!(len, %error, "committing {what} failed");
    }
}

fn commit_limit_message(
    len: usize,
    what: &str,
    error: &std::io::Error,
    info: Option<&PERFORMANCE_INFORMATION>,
) -> String {
    let mut message = format!(
        "VIctory: Windows commit limit reached while committing {len} bytes of {what}: {error}.\n"
    );
    if let Some(info) = info {
        use std::fmt::Write;

        let committed = info.CommitTotal * info.PageSize / MIB;
        let limit = info.CommitLimit * info.PageSize / MIB;
        let _ = writeln!(
            message,
            "System commit: {committed} MiB of {limit} MiB in use."
        );
    }
    message.push_str(
        "Close other applications or increase the Windows paging file size, then retry.\n",
    );
    message
}

/// Returns `[base, base + len)` to placeholders; views reaching past it
/// are mapped again outside it.
fn unmap(physical: &mut Physical, base: usize, len: usize) {
    // No bytes: no view to return. The search below would still find the
    // view holding `base` and cut it in two there, and its range of views
    // starting inside would run backwards (which `BTreeMap` panics on).
    if len == 0 {
        return;
    }
    let end = base + len;
    // Views do not overlap: the one holding `base`, then those starting
    // inside (the GPU's page mappings make one view per page).
    let hit: Vec<usize> = {
        let views = views();
        let first =
            views.range(..=base).next_back().filter(|(at, (size, _))| *at + size > base).map(|(at, _)| *at);
        first.into_iter().chain(views.range(base + 1..end).map(|(at, _)| *at)).collect()
    };
    for at in hit {
        let gone = views_mut().remove(&at);
        let Some((size, slice)) = gone else {
            continue;
        };
        shown_mut().forget(at, size, &slice);
        // A page the GPU side's table shows with no view of it
        // ([`note_pages`]): nothing to unmap, unless it was touched since.
        if size == PAGE
            && victory_gpu::tiletable::tabled(at)
            && let Some(held) = victory_gpu::tiletable::hold(at)
        {
            if held.real() {
                unmap_touched(physical, at);
            }
            held.clear();
            victory_gpu::title_memory_unmapping(at, size);
            continue;
        }
        if at < base || at + size > end {
            // Parts of it stay, and are mapped again below.
            victory_gpu::title_memory_splitting(at, size);
        }
        victory_gpu::title_memory_unmapping(at, size);
        // SAFETY: a view we mapped; it becomes a placeholder again.
        let gone = counted(Call::Unmap, || unsafe {
            UnmapViewOfFile2(
                GetCurrentProcess(),
                MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: at as *mut c_void,
                },
                MEM_PRESERVE_PLACEHOLDER,
            )
        });
        if gone != 0 && at >= base && at + size <= end {
            physical.holes.insert(at, size);
        }
        if at < base {
            map(physical, at, base - at, slice.clone());
        }
        if at + size > end {
            let index = slice.index + (end - at) / PAGE;
            map(physical, end, at + size - end, Slice { index, ..slice });
        }
    }
}

/// The oldest layout we know; newer titles pass other flag values (Minecraft
/// 0x20000001) and read the same leading fields.
#[repr(C)]
#[derive(Debug, Default)]
pub struct WorkingSet {
    pub title_limit: usize,
    pub title_used: usize,
    pub tools_limit: usize,
    pub tools_used: usize,
    pub stack_used: u32,
    pub physical_pages: u32,
    pub gpu_optimal_limit: usize,
    pub gpu_optimal_used: usize,
    pub tools_gpu_optimal_limit: usize,
    pub tools_gpu_optimal_used: usize,
    pub kernel_pool_used: u32,
    pub kernel_pool_limit: u32,
}

/// The title's budget and our process's commit as what it uses. No tools
/// memory: a retail console.
// shortcut: all fields are filled whatever the flags ask for, and use is
// not split by bandwidth class (GPU-optimal use reads 0); track
// allocations per class if a title budgets from that field.
pub extern "system" fn XMemGetWorkingSetStatistics(_which: u32, out: *mut WorkingSet) -> BOOL {
    if out.is_null() {
        return 0;
    }
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: our own process and a sized structure.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    let (gpu_optimal, standard) = victory_gpu::console::current().title_memory();
    let stats = WorkingSet {
        title_limit: gpu_optimal + standard - TRANSFERRED.load(Ordering::Relaxed),
        title_used: counters.PagefileUsage,
        gpu_optimal_limit: gpu_optimal,
        ..Default::default()
    };
    // What the title is told, logged at the first asking and at every
    // 1,024th: "used" is all the process has committed, the layer's own
    // memory and the card's included (27 GB in run 60's gameplay against a
    // limit of 13.5 GB). A title that budgets its streaming from these two
    // figures believes it is far over its limit.
    // shortcut: the figure is not yet the title's own memory alone (its
    // heaps and the pages it mapped); count those if this line shows the
    // title asking.
    static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let asked = ASKED.fetch_add(1, Ordering::Relaxed);
    if asked.is_multiple_of(1024) {
        tracing::info!(
            asked = asked + 1,
            which = _which,
            limit_mb = stats.title_limit >> 20,
            used_mb = stats.title_used >> 20,
            "the title asks how much memory it uses"
        );
    }
    // SAFETY: checked non-null; the title passes room for the structure.
    unsafe { out.write(stats) };
    1
}

/// Hands title memory (standard, in 2 MiB pages) to the system. The other
/// transfers involve tools memory, which a retail console has none of.
pub extern "system" fn XMemTransferMemory(kind: u32, size: usize) -> BOOL {
    const TITLE_TO_SYSTEM: u32 = 0;
    tracing::info!(kind, size, "XMemTransferMemory");
    if size == 0 {
        return 1;
    }
    let Some(size) = size.checked_next_multiple_of(2 * MIB) else {
        return 0;
    };
    let standard = victory_gpu::console::current().title_memory().1;
    let moved = kind == TITLE_TO_SYSTEM
        && TRANSFERRED
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |t| {
                t.checked_add(size).filter(|&t| t <= standard)
            })
            .is_ok();
    moved.into()
}

/// The title's own `VirtualFree`. What the GPU side noted of the memory goes
/// first: the address may be other memory's the moment it is free.
extern "system" fn title_virtual_free(address: *mut c_void, size: usize, kind: u32) -> BOOL {
    const MEM_COALESCE_PLACEHOLDERS: u32 = 1;
    // Memory of the mapping the title's graphics buffer is
    // (`VICTORY_OWN_BUFFER_REDIRECT`): nothing of it is split, joined or
    // freed (the title splits its reservation in five and frees the parts at
    // its end; the mapping is the layer's and stays).
    if victory_gpu::ownbuf::redirect_in_mapping(address as usize) {
        victory_gpu::ownbuf::redirect_answered(0, address as usize, size, kind);
        return 1;
    }
    // Splitting and joining placeholders changes nothing they show.
    if kind & (MEM_PRESERVE_PLACEHOLDER | MEM_COALESCE_PLACEHOLDERS) == 0 {
        victory_gpu::title_memory_freed(address as usize, size);
    }
    // SAFETY: the title's own arguments.
    let done = unsafe { VirtualFree(address, size, kind) };
    // The second of the two parts below that mapping: the title cuts it off
    // what follows, and here nothing of the placeholder follows it (the
    // mapping does), so it is whole already and the cut is refused.
    if done == 0 && kind & MEM_PRESERVE_PLACEHOLDER != 0 && size != 0 && address as usize + size == victory_gpu::ownbuf::redirect_low_end() {
        return 1;
    }
    done
}

/// The title's own `VirtualProtect`. A copy of the GPU side whose title
/// memory there is closed (card-only, `victory_gpu::title_memory_protecting`)
/// gives its bytes back and is opened first: the title's protection is then
/// the one that stands, over the bytes it expects.
extern "system" fn title_virtual_protect(address: *const c_void, size: usize, protect: u32, old: *mut u32) -> BOOL {
    // Memory of the mapping the title's graphics buffer is
    // (`VICTORY_OWN_BUFFER_REDIRECT`): its protection cannot be changed.
    if victory_gpu::ownbuf::redirect_in_mapping(address as usize) {
        victory_gpu::ownbuf::redirect_answered(1, address as usize, size, protect);
        if !old.is_null() {
            // SAFETY: the title's own out value.
            unsafe { old.write(PAGE_READWRITE) };
        }
        return 1;
    }
    victory_gpu::title_memory_protecting(address as usize, size);
    // SAFETY: the title's own arguments.
    unsafe { windows_sys::Win32::System::Memory::VirtualProtect(address, size, protect, old) }
}

pub(crate) fn module() -> HleModule {
    victory_gpu::set_title_memory_report(report);
    HleModule {
        name: "xmem",
        dlls: &["xmem.dll", "kernel32.dll", "kernelbase.dll", "api-ms-win-core-memory-*"],
        exports: vec![
            crate::HleExport { name: "VirtualFree", address: title_virtual_free as *const () as usize },
            crate::HleExport { name: "VirtualProtect", address: title_virtual_protect as *const () as usize },
            hle_export!(XMemAlloc),
            hle_export!(XMemFree),
            hle_export!(XMemAllocDefault),
            hle_export!(XMemFreeDefault),
            hle_export!(XMemIsToolsMemAvailable),
            hle_export!(XMemAllocatePhysicalPages),
            hle_export!(XMemFreePhysicalPages),
            hle_export!(XMemMapPhysicalPages),
            hle_export!(XMemMapPhysicalPagesScatter),
            hle_export!(XMemVirtualAlloc),
            hle_export!(XMemVirtualQuery),
            hle_export!(XMemGetWorkingSetStatistics),
            hle_export!(XMemTransferMemory),
        ],
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_memory_the_card_never_reaches_is_processor_only() {
        use super::processor_only;
        // As run 4's title asked: 0x9b4c00000 and 0xabce50000.
        assert!(processor_only(0x181, 0x4));
        // Graphics memory: 0x900000000, 0x998800000, 0xaaea00000, 0x948a00000.
        assert!(!processor_only(0x183, 0x22004));
        assert!(!processor_only(0x283, 0x2004));
        assert!(!processor_only(0x283, 0x2404));
        // 32-bit graphics memory.
        assert!(!processor_only(0x7, 0x2004));
        // The processor's flags with a GPU protection asked: not trusted.
        assert!(!processor_only(0x1, 0x1004));
        // No XMem flag at all: not known, so watched.
        assert!(!processor_only(0x0, 0x4));
        // A tag in the upper bits changes nothing.
        assert!(processor_only(0x4672_6564_0000_0181, 0x4));
    }

    use super::*;

    fn query(address: *const c_void) -> BasicInformation {
        // SAFETY: plain data; zero is a valid value.
        let mut info: BasicInformation = unsafe { std::mem::zeroed() };
        // SAFETY: a pseudo handle needs no closing.
        let process = unsafe { GetCurrentProcess() };
        assert_eq!(XMemVirtualQuery(process, address, &mut info), 1);
        info
    }

    #[test]
    fn alloc_honours_alignment_and_frees() {
        for (field, align) in [(0, 16), (4, 16), (0xc, 4096), (0x10, 64 * 1024)] {
            let attributes = field << ALIGNMENT_SHIFT | 1 << 29; // a graphics type
            let p = XMemAlloc(100, attributes);
            assert!(!p.is_null());
            assert_eq!(p as usize % align, 0, "field {field:#x}");
            // SAFETY: 100 bytes were allocated.
            unsafe { p.cast::<u8>().write_bytes(0xab, 100) };
            XMemFree(p, attributes);
        }
        let p = XMemAlloc(4096, ALLOC_32BIT);
        assert!(!p.is_null() && (p as usize) < 1 << 32);
        XMemFree(p, ALLOC_32BIT);
    }

    #[test]
    fn virtual_alloc_meets_console_constraints() {
        const GPU_READ_WRITE: u32 = 0x2000;
        let p = XMemVirtualAlloc(
            std::ptr::null_mut(),
            4 * MIB,
            PAGES_2M | MEM_RESERVE | MEM_COMMIT,
            GRAPHICS | 7 << 12, // 40-bit addresses
            PAGE_READWRITE | GPU_READ_WRITE,
        );
        assert!(!p.is_null());
        assert_eq!(p as usize % (2 * MIB), 0);
        assert!((p as usize) < 1 << 40);
        let info = query(p);
        assert_eq!(info.host.State, MEM_COMMIT);
        assert_eq!(info.host.Protect, PAGE_READWRITE);
        assert_eq!(info.flags & GRAPHICS, GRAPHICS);
        // Write-watched, for the GPU side's copies.
        let (mut found, mut count, mut granularity) = ([0usize; 4], 4, 0);
        // SAFETY: room for `count` addresses.
        let watched = unsafe {
            windows_sys::Win32::System::Memory::GetWriteWatch(
                0,
                p,
                4 * MIB,
                found.as_mut_ptr().cast(),
                &mut count,
                &mut granularity,
            )
        };
        assert_eq!(watched, 0);
        // SAFETY: our own reservation.
        assert_ne!(unsafe { VirtualFree(p, 0, MEM_RELEASE) }, 0);
        assert_eq!(query(p).flags, 0);
        // No address field: above the 32-bit range and below 2^40, where
        // the console keeps it.
        let p = XMemVirtualAlloc(
            std::ptr::null_mut(),
            16 << 30,
            MEM_RESERVE,
            GRAPHICS,
            PAGE_NOACCESS,
        );
        assert!(!p.is_null() && (p as usize) >= 1 << 32, "{p:p}");
        assert!((p as usize) + (16 << 30) <= 1 << 40, "{p:p}");
        // SAFETY: our own reservation.
        assert_ne!(unsafe { VirtualFree(p, 0, MEM_RELEASE) }, 0);
    }

    #[test]
    fn transfers_shrink_the_title_budget() {
        let mut before = WorkingSet::default();
        assert_eq!(XMemGetWorkingSetStatistics(0x2000_0001, &mut before), 1);
        assert!(before.title_used > 0);
        assert_eq!(XMemTransferMemory(0, 128 * MIB - 1), 1);
        assert_eq!(XMemTransferMemory(2, MIB), 0, "no tools memory");
        let standard = victory_gpu::console::current().title_memory().1;
        assert_eq!(XMemTransferMemory(0, standard), 0, "over budget");
        let mut after = WorkingSet::default();
        XMemGetWorkingSetStatistics(0x2000_0001, &mut after);
        assert_eq!(before.title_limit - after.title_limit, 128 * MIB);
    }

    #[test]
    fn statistics_have_the_console_layout() {
        assert_eq!(size_of::<WorkingSet>(), 0x50);
        assert_eq!(size_of::<BasicInformation>(), 0x40);
        assert_eq!(std::mem::offset_of!(WorkingSet, gpu_optimal_limit), 0x28);
    }

    #[test]
    fn commit_limit_report_includes_request_and_system_commit() {
        let error = std::io::Error::from_raw_os_error(ERROR_COMMITMENT_LIMIT as i32);
        let info = PERFORMANCE_INFORMATION {
            CommitTotal: 512,
            CommitLimit: 768,
            PageSize: 4096,
            ..Default::default()
        };
        let report = commit_limit_message(4 * MIB, "physical pages", &error, Some(&info));
        assert!(report.contains("4194304 bytes of physical pages"));
        assert!(report.contains("2 MiB of 3 MiB in use"));
        let fallback = commit_limit_message(4 * MIB, "virtual memory", &error, None);
        assert!(fallback.contains("4194304 bytes of virtual memory"));
        for report in [&report, &fallback] {
            assert!(report.contains("os error 1455"));
            assert!(report.contains("Windows paging file size"));
        }
        assert!(!fallback.contains("System commit:"));
    }

    #[test]
    fn the_32_bit_heap_gets_its_slices_in_address_order() {
        // As the title's heap: a 32-bit reservation of 64 KiB pages, all of
        // its pages from one call, mapped piece by piece in another order.
        // The title's own kind: reserve and 0x40000, no 64 KiB page bits.
        let base = XMemVirtualAlloc(std::ptr::null_mut(), 4 * PAGE, MEM_RESERVE | MEM_RESERVE_PLACEHOLDER, GRAPHICS | ADDRESS_32BIT, PAGE_NOACCESS);
        assert!(!base.is_null() && (base as usize) < 1 << 32);
        assert!(LOW_RESERVATIONS.lock().unwrap().iter().any(|r| r.0 == base as usize), "the reservation is known");
        let pages = allocate(4);
        let index = |number: usize| page_table().pages.get(&number).map(|s| s.index);
        let at = |page: usize| base.wrapping_byte_add(page * PAGE);
        // The last two pages' place first, from the array's start.
        arrange(at(2) as usize, &pages[..2]);
        assert_eq!(XMemMapPhysicalPages(at(2), 2, pages.as_ptr()), at(2));
        arrange(base as usize, &pages[2..]);
        assert_eq!(XMemMapPhysicalPages(base, 2, pages[2..].as_ptr()), base);
        assert_eq!([index(pages[0]), index(pages[1]), index(pages[2]), index(pages[3])], [Some(2), Some(3), Some(0), Some(1)]);
        // Mapped already: nothing moves any more.
        arrange(base as usize, &pages[..2]);
        assert_eq!(index(pages[0]), Some(2));
        // SAFETY: mapped read-write.
        unsafe { at(3).cast::<u32>().write(7) };
        assert_eq!(XMemMapPhysicalPages(base, 4, std::ptr::null()), base);
        assert_eq!(XMemFreePhysicalPages(4, pages.as_ptr()), 1);
    }

    #[test]
    fn physical_pages_map_alias_and_unmap() {
        let mut pages = [0usize; 3];
        let mut n = 3;
        assert_eq!(XMemAllocatePhysicalPages(0, &mut n, pages.as_mut_ptr()), 1);
        assert_eq!(n, 3);
        // Packed into 21 bits as `number >> 4`, as the title keeps them.
        for p in pages {
            assert_eq!((p >> 4 & 0x1f_ffff) << 4, p);
        }
        // Reservations of 64 KiB pages, as titles make them for mapping.
        let reserve = || {
            XMemVirtualAlloc(
                std::ptr::null_mut(),
                3 * PAGE,
                MEM_RESERVE | PAGES_64K,
                0,
                PAGE_READWRITE,
            )
        };
        let (a, b) = (reserve(), reserve());
        assert!(!a.is_null() && !b.is_null());
        let at = |p: *mut c_void, page: usize| p.wrapping_byte_add(page * PAGE);
        assert_eq!(XMemMapPhysicalPages(a, 3, pages.as_ptr()), a);

        // The same page at a second address shows the same bytes.
        assert_eq!(
            XMemMapPhysicalPages(at(b, 1), 1, pages[2..].as_ptr()),
            at(b, 1)
        );
        // SAFETY: both pages are mapped read-write.
        unsafe {
            at(a, 2).cast::<u8>().write(7);
            assert_eq!(at(b, 1).cast::<u8>().read(), 7);
            a.cast::<u8>().write(1);
        }
        // Writes into pages (DirectStorage's) show through their views.
        assert!(write_physical(&pages[2..], 1, &[9]));
        // SAFETY: mapped read-write.
        assert_eq!(unsafe { at(b, 1).cast::<u8>().add(1).read() }, 9);

        // Unmapping the middle page keeps its neighbours.
        assert_eq!(
            XMemMapPhysicalPages(at(a, 1), 1, std::ptr::null()),
            at(a, 1)
        );
        assert_eq!(query(at(a, 1)).host.State, MEM_RESERVE);
        assert_eq!(query(a).host.State, MEM_COMMIT);
        assert_eq!(query(at(a, 2)).host.State, MEM_COMMIT);
        // SAFETY: still mapped.
        assert_eq!(unsafe { at(a, 2).cast::<u8>().read() }, 7);

        // A scattered page lands in the hole.
        let addresses = [at(a, 1)];
        assert_eq!(
            XMemMapPhysicalPagesScatter(addresses.as_ptr(), 1, pages.as_ptr()),
            1
        );
        // SAFETY: page 0 is now mapped at both `a` and `a + PAGE`.
        assert_eq!(unsafe { at(a, 1).cast::<u8>().read() }, 1);
        // Page number 0 unmaps.
        assert_eq!(
            XMemMapPhysicalPagesScatter(addresses.as_ptr(), 1, [0usize].as_ptr()),
            1
        );
        assert_eq!(query(at(a, 1)).host.State, MEM_RESERVE);
        // The GPU's page-mapping copy: what `a + 2 pages` shows, at `b`.
        assert!(map_alias(b as u64, at(a, 2) as u64, PAGE as u64));
        // SAFETY: mapped read-write.
        assert_eq!(unsafe { b.cast::<u8>().read() }, 7);
        assert!(map_alias(b as u64, 0, PAGE as u64));
        assert_eq!(query(b).host.State, MEM_RESERVE);
        assert!(!map_alias(b as u64, at(a, 1) as u64, PAGE as u64));
        assert_eq!(XMemFreePhysicalPages(3, pages.as_ptr()), 1);
        assert_eq!(XMemIsToolsMemAvailable(), 0);
    }

    /// A thread that reads a mapped page in place, as the GPU side reads a
    /// texture, never meets the moment in which the runtime has taken the
    /// page's view away to map it again: mapping the same pages at the same
    /// address unmaps the view and maps a new one, and without the lock the
    /// reader faults on a page "reserved, never committed" (the crashes of
    /// runs 71 and 74).
    #[test]
    fn a_read_in_place_never_meets_the_gap_of_a_remapping() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let mut pages = [0usize; 3];
        let mut n = 3;
        assert_eq!(XMemAllocatePhysicalPages(0, &mut n, pages.as_mut_ptr()), 1);
        let a = XMemVirtualAlloc(
            std::ptr::null_mut(),
            3 * PAGE,
            MEM_RESERVE | PAGES_64K,
            0,
            PAGE_READWRITE,
        );
        assert!(!a.is_null());
        assert_eq!(XMemMapPhysicalPages(a, 3, pages.as_ptr()), a);
        // SAFETY: mapped read-write.
        unsafe { a.cast::<u8>().write(1) };
        let first = a as usize;
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let reader = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut reads = 0u64;
                // (Once at least: the mapping thread may be done before this
                // one's first turn.)
                while reads == 0 || !stop.load(Ordering::Relaxed) {
                    let _reading = victory_gpu::title_memory_reading();
                    // SAFETY: the page is mapped whenever no change of
                    // mapping is under way, and none is while `_reading`
                    // is held.
                    assert_eq!(unsafe { (first as *const u8).read_volatile() }, 1);
                    reads += 1;
                }
                reads
            })
        };
        for _ in 0..2000 {
            // The same pages at the same address: the view goes and comes
            // back, with the same bytes.
            assert_eq!(XMemMapPhysicalPages(a, 3, pages.as_ptr()), a);
        }
        stop.store(true, Ordering::Relaxed);
        assert!(reader.join().expect("the reader never faulted") > 0);
        assert_eq!(XMemMapPhysicalPages(a, 3, std::ptr::null()), a);
        assert_eq!(XMemFreePhysicalPages(3, pages.as_ptr()), 1);
    }

    /// A title thread that reads and writes a page of a view while other
    /// pages of the view are unmapped and mapped again, as the console lets
    /// it: the page was never given up.
    #[test]
    fn a_title_thread_goes_on_using_the_rest_of_a_view() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let pages = allocate(4);
        for _ in 0..200 {
            // A new reservation each time: the pieces of a view cut up stay
            // cut up.
            let a = XMemVirtualAlloc(
                std::ptr::null_mut(),
                4 * PAGE,
                MEM_RESERVE | PAGES_64K,
                0,
                PAGE_READWRITE,
            );
            assert!(!a.is_null());
            assert_eq!(XMemMapPhysicalPages(a, 4, pages.as_ptr()), a);
            let (first, stop) = (a as usize, AtomicBool::new(false));
            // SAFETY: mapped read-write.
            unsafe { (first as *mut u64).write_volatile(0) };
            std::thread::scope(|s| {
                let title = s.spawn(|| {
                    let mut n = 0u64;
                    // SAFETY (the block): the first page is the title's all
                    // the time; a fault would end the process.
                    unsafe {
                        while !stop.load(Ordering::Relaxed) {
                            assert_eq!((first as *const u64).read_volatile(), n);
                            n += 1;
                            (first as *mut u64).write_volatile(n);
                        }
                    }
                    n
                });
                // SAFETY: as above.
                while !title.is_finished() && unsafe { (first as *const u64).read_volatile() } < 100 {}
                for page in [3, 2, 1] {
                    let at = a.wrapping_byte_add(page * PAGE);
                    assert_eq!(XMemMapPhysicalPages(at, 1, std::ptr::null()), at);
                    assert_eq!(XMemMapPhysicalPages(at, 1, pages[page..].as_ptr()), at);
                }
                stop.store(true, Ordering::Relaxed);
                assert!(title.join().expect("the title's thread never faulted") > 0);
            });
            assert_eq!(XMemMapPhysicalPages(a, 4, std::ptr::null()), a);
        }
        assert_eq!(XMemFreePhysicalPages(4, pages.as_ptr()), 1);
    }

    /// Many pages in one call: mapped, moved over each other's addresses,
    /// given twice in one list, copied by the GPU's mappings and unmapped.
    #[test]
    fn a_scatter_of_many_pages_is_what_one_after_the_other_is() {
        const N: usize = 200;
        let pages = allocate(N);
        let a = XMemVirtualAlloc(std::ptr::null_mut(), 2 * N * PAGE, MEM_RESERVE | PAGES_64K, 0, PAGE_READWRITE) as usize;
        let at = |k: usize| (a + k * PAGE) as *mut c_void;
        let first = |k: usize| at(k).cast::<u64>();
        for round in 0..4_usize {
            // Every address shows another page each round.
            let to: Vec<*mut c_void> = (0..N).map(|i| at((i + 7 * round) % N)).collect();
            assert_eq!(XMemMapPhysicalPagesScatter(to.as_ptr(), N, pages.as_ptr()), 1);
            for i in 0..N {
                // SAFETY: mapped read-write.
                unsafe {
                    if round > 0 {
                        assert_eq!(first((i + 7 * round) % N).read(), (1000 * (round - 1) + i) as u64);
                    }
                    first((i + 7 * round) % N).write((1000 * round + i) as u64);
                }
            }
        }
        // The GPU's copies of the mappings, in ranges and one by one; a page
        // mapped from one the same call has mapped shows the same.
        let half = (N / 2 * PAGE) as u64;
        let (from, to) = (a as u64, at(N) as u64);
        assert!(map_aliases(&[(to, from, half), (to + half, to, half)]));
        for k in 0..N / 2 {
            // SAFETY: mapped read-write.
            unsafe {
                assert_eq!(first(N + k).read(), first(k).read());
                assert_eq!(first(N + N / 2 + k).read(), first(k).read());
                first(N + k).write(5);
                assert_eq!(first(k).read(), 5);
            }
        }
        // An address twice: the last one counts; page 0 unmaps.
        let to = [at(0), at(1), at(0), at(2), at(3), at(0)];
        let what = [pages[5], pages[6], 0, 0, pages[7], pages[8]];
        assert_eq!(XMemMapPhysicalPagesScatter(to.as_ptr(), 6, what.as_ptr()), 1);
        assert_eq!(query(at(2)).host.State, MEM_RESERVE);
        // SAFETY: mapped read-write; the same page at both.
        unsafe {
            first(0).write(77);
            assert_eq!(XMemMapPhysicalPagesScatter([at(2), at(4), at(6)].as_ptr(), 3, [pages[8]; 3].as_ptr()), 1);
            assert_eq!((first(2).read(), first(4).read(), first(6).read()), (77, 77, 77));
        }
        // A page the title does not own.
        assert_eq!(XMemMapPhysicalPagesScatter([at(0), at(1)].as_ptr(), 2, [pages[0], 1].as_ptr()), 0);
        // All gone, also parts of a larger view.
        assert_eq!(XMemMapPhysicalPages(at(0), 4, std::ptr::null()), at(0));
        // SAFETY: placeholders of ours, nothing mapped in them.
        unsafe { VirtualFree(at(0), 4 * PAGE, MEM_RELEASE | 1 /* MEM_COALESCE_PLACEHOLDERS */) };
        assert_eq!(XMemMapPhysicalPages(at(0), 4, pages.as_ptr()), at(0));
        assert!(map_aliases(&[(a as u64, 0, (2 * N * PAGE) as u64)]));
        assert!((0..2 * N).all(|k| query(at(k)).host.State == MEM_RESERVE));
        assert!(views().range(a..a + 2 * N * PAGE).next().is_none());
        assert_eq!(XMemFreePhysicalPages(N, pages.as_ptr()), 1);
    }

    /// Pages keep what they hold however often they are mapped, moved and
    /// unmapped without a commit or a split of their own.
    #[test]
    fn pages_mapped_again_hold_what_they_held() {
        let pages = allocate(3);
        let a = XMemVirtualAlloc(std::ptr::null_mut(), 8 * PAGE, MEM_RESERVE | PAGES_64K, 0, PAGE_READWRITE);
        assert!(!a.is_null());
        let at = |k: usize| a.wrapping_byte_add(k * PAGE);
        for round in 0..6_usize {
            for (k, page) in pages.iter().enumerate() {
                let to = at((round + 2 * k) % 8);
                assert_eq!(XMemMapPhysicalPages(to, 1, page), to);
                let first = to.cast::<u64>();
                // SAFETY: mapped read-write; the far end of the page too.
                unsafe {
                    if round > 0 {
                        assert_eq!(first.read(), (round * 16 + k - 16) as u64);
                        assert_eq!(first.add(PAGE / 8 - 1).read(), k as u64);
                    }
                    first.write((round * 16 + k) as u64);
                    first.add(PAGE / 8 - 1).write(k as u64);
                }
            }
            for k in 0..pages.len() {
                let to = at((round + 2 * k) % 8);
                assert_eq!(XMemMapPhysicalPages(to, 1, std::ptr::null()), to);
                assert_eq!(query(to).host.State, MEM_RESERVE);
            }
            // The title joins what it unmapped: the next view splits it anew.
            if round == 3 {
                // SAFETY: placeholders of ours, nothing mapped in them.
                unsafe {
                    VirtualFree(a, 8 * PAGE, MEM_RELEASE | 1 /* MEM_COALESCE_PLACEHOLDERS */)
                };
            }
        }
        assert_eq!(XMemFreePhysicalPages(3, pages.as_ptr()), 1);
    }

    #[test]
    fn mapping_no_pages_changes_nothing() {
        let pages = allocate(2);
        let a = XMemVirtualAlloc(
            std::ptr::null_mut(),
            2 * PAGE,
            MEM_RESERVE | PAGES_64K,
            0,
            PAGE_READWRITE,
        );
        assert!(!a.is_null());
        assert_eq!(XMemMapPhysicalPages(a, 2, pages.as_ptr()), a);
        // SAFETY: both pages are mapped read-write.
        unsafe { a.cast::<u8>().write(5) };
        let second = a.wrapping_byte_add(PAGE);

        // A count of 0 at the start of a view, inside it and past it: with
        // pages, without (an unmap), and as the GPU's page-mapping copy.
        for at in [a, second, a.wrapping_byte_add(2 * PAGE)] {
            assert_eq!(XMemMapPhysicalPages(at, 0, pages.as_ptr()), at);
            assert_eq!(XMemMapPhysicalPages(at, 0, std::ptr::null()), at);
            assert!(map_alias(at as u64, a as u64, 0));
            assert!(map_alias(at as u64, 0, 0));
        }

        // The view is still the one view it was.
        let view = views().get(&(a as usize)).map(|v| v.0);
        assert_eq!(view, Some(2 * PAGE));
        assert_eq!(query(a).host.State, MEM_COMMIT);
        assert_eq!(query(second).host.State, MEM_COMMIT);
        // SAFETY: still mapped.
        assert_eq!(unsafe { a.cast::<u8>().read() }, 5);

        // A count of 1 still unmaps that page alone.
        assert_eq!(XMemMapPhysicalPages(second, 1, std::ptr::null()), second);
        assert_eq!(query(second).host.State, MEM_RESERVE);
        assert_eq!(query(a).host.State, MEM_COMMIT);
        assert_eq!(XMemMapPhysicalPages(a, 1, std::ptr::null()), a);
        assert_eq!(XMemFreePhysicalPages(2, pages.as_ptr()), 1);
    }

    /// What a title that maps and unmaps pages all the time costs the
    /// workers that write others: 24 threads look pages up, fill one and
    /// tell of it, as a request does, while one maps.
    /// `cargo test --release -p victory-hle --lib map_bench -- --ignored --nocapture`
    #[test]
    #[ignore = "a benchmark"]
    fn map_bench() {
        use std::sync::atomic::AtomicU64;
        use std::time::{Duration, Instant};
        let pages = allocate(1024);
        let a = XMemVirtualAlloc(std::ptr::null_mut(), 1024 * PAGE, MEM_RESERVE | PAGES_64K, 0, PAGE_READWRITE) as usize;
        for mapping in [false, true] {
            let (done, waited, worst, maps) =
                (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
            let until = Instant::now() + Duration::from_secs(3);
            std::thread::scope(|s| {
                if mapping {
                    s.spawn(|| {
                        let at: Vec<*mut c_void> = (0..256).map(|i| (a + i * PAGE) as *mut c_void).collect();
                        while Instant::now() < until {
                            assert_eq!(XMemMapPhysicalPagesScatter(at.as_ptr(), 256, pages.as_ptr()), 1);
                            assert_eq!(XMemMapPhysicalPagesScatter(at.as_ptr(), 256, std::ptr::null()), 1);
                            maps.fetch_add(512, Ordering::Relaxed);
                        }
                    });
                }
                for t in 0..24 {
                    let (pages, done, waited, worst) = (&pages, &done, &waited, &worst);
                    s.spawn(move || {
                        let mut i = 256 + t * 16;
                        while Instant::now() < until {
                            let page = &pages[i..=i];
                            i = if i == 256 + t * 16 + 15 { 256 + t * 16 } else { i + 1 };
                            let began = Instant::now();
                            assert!(pages_known(page, 0, PAGE));
                            let mut window = page_window(page, 0, PAGE).unwrap();
                            let looked = began.elapsed();
                            window.bytes().fill(t as u8);
                            let began = Instant::now();
                            pages_written(page, 0, PAGE);
                            let took = (looked + began.elapsed()).as_nanos() as u64;
                            waited.fetch_add(took, Ordering::Relaxed);
                            worst.fetch_max(took, Ordering::Relaxed);
                            done.fetch_add(1, Ordering::Relaxed);
                        }
                    });
                }
            });
            let n = done.load(Ordering::Relaxed).max(1);
            println!(
                "mapping {mapping}: {:.0} requests/s, {:.1} us of each on lookups and notices (worst {:.1} ms); {:.0} maps/s",
                n as f64 / 3.0,
                waited.load(Ordering::Relaxed) as f64 / n as f64 / 1e3,
                worst.load(Ordering::Relaxed) as f64 / 1e6,
                maps.load(Ordering::Relaxed) as f64 / 3.0
            );
        }
        assert_eq!(XMemFreePhysicalPages(1024, pages.as_ptr()), 1);
    }

    /// `n` pages of one new allocation.
    fn allocate(n: usize) -> Vec<usize> {
        let (mut pages, mut given) = (vec![0; n], n);
        assert_eq!(
            XMemAllocatePhysicalPages(0, &mut given, pages.as_mut_ptr()),
            1
        );
        assert_eq!(given, n);
        pages
    }

    /// The bytes of one page, through a view of our own.
    fn page_bytes(page: usize) -> Vec<u8> {
        let slice = page_table().pages.get(&page).cloned().expect("known page");
        View::map(&slice, 1).expect("mapped").bytes().to_vec()
    }

    #[test]
    fn runs_group_consecutive_pages_of_one_allocation() {
        let (a, b) = (allocate(3), allocate(1));
        let lengths = |pages: &[usize], offset, len| {
            runs(pages, offset, len).map(|r| r.iter().map(|&(_, n)| n).collect::<Vec<_>>())
        };
        assert_eq!(lengths(&a, 0, 3 * PAGE), Some(vec![3]));
        // Only the pages the bytes reach.
        assert_eq!(lengths(&a, PAGE + 5, 10), Some(vec![1]));
        assert_eq!(lengths(&a, PAGE - 1, 2), Some(vec![2]));
        assert_eq!(lengths(&a, 0, 0), Some(vec![]));
        // Out of order, or across allocations: one run each.
        assert_eq!(
            lengths(&[a[0], a[2], a[1]], 0, 3 * PAGE),
            Some(vec![1, 1, 1])
        );
        assert_eq!(lengths(&[a[1], a[2], b[0]], 0, 3 * PAGE), Some(vec![2, 1]));
        // A slice that follows on in another section starts a run.
        assert_eq!(lengths(&[b[0], a[1]], 0, 2 * PAGE), Some(vec![1, 1]));
        // Too few pages for the bytes, or an unknown one.
        assert_eq!(lengths(&a, 0, 3 * PAGE + 1), None);
        assert_eq!(lengths(&[a[0], 0x10], 0, 2 * PAGE), None);
        assert_eq!(lengths(&a, usize::MAX, 2), None);
        assert_eq!(XMemFreePhysicalPages(3, a.as_ptr()), 1);
        assert_eq!(XMemFreePhysicalPages(1, b.as_ptr()), 1);
    }

    #[test]
    fn writes_cross_runs_and_allocations() {
        let (a, b) = (allocate(2), allocate(1));
        let pages = [a[0], a[1], b[0]];
        let data: Vec<u8> = (0..2 * PAGE + 64).map(|i| (i * 7 % 251) as u8).collect();
        let offset = PAGE - 32;
        // Past the third page: the second run is too short.
        assert!(!write_physical(&pages, offset, &data));
        assert!(write_physical(&pages, offset, &data[..2 * PAGE]));
        let seen: Vec<u8> = pages.iter().flat_map(|&p| page_bytes(p)).collect();
        assert!(seen[..offset].iter().all(|&b| b == 0), "before the offset");
        assert_eq!(seen[offset..offset + 2 * PAGE], data[..2 * PAGE]);
        assert!(seen[offset + 2 * PAGE..].iter().all(|&b| b == 0), "after");
        assert!(
            !write_physical(&[a[0], 0x10], 0, &data[..PAGE + 1]),
            "unknown page"
        );
        assert_eq!(XMemFreePhysicalPages(2, a.as_ptr()), 1);
        assert_eq!(XMemFreePhysicalPages(1, b.as_ptr()), 1);
    }

    /// Pages say where the title has them mapped, byte for byte (after
    /// fork PR #571's test; its runs are whole pages).
    #[test]
    fn pages_say_where_they_are_mapped() {
        let pages = allocate(3);
        let reserve = |n: usize| {
            let at = XMemVirtualAlloc(std::ptr::null_mut(), n * PAGE, MEM_RESERVE | PAGES_64K, 0, PAGE_READWRITE);
            assert!(!at.is_null());
            at
        };
        // `b` keeps a page unmapped at either end, so that no run at `b`
        // ever touches one at `a`, wherever the host puts the two.
        let (a, b) = (reserve(3), reserve(4));
        assert!(shown_at(&pages, 0, 3 * PAGE).is_empty(), "mapped nowhere");
        // All three at `a`; the last two at `b`, from its second page on.
        assert_eq!(XMemMapPhysicalPages(a, 3, pages.as_ptr()), a);
        let second = b.wrapping_byte_add(PAGE);
        assert_eq!(XMemMapPhysicalPages(second, 2, pages[1..].as_ptr()), second);
        let (a, second) = (a as usize, second as usize);
        let sorted = |mut runs: Vec<(usize, usize)>| {
            runs.sort_unstable();
            runs
        };
        assert_eq!(shown_at(&pages, 0, PAGE), vec![(a, PAGE)]);
        // A request for part of a page names those bytes alone.
        assert_eq!(shown_at(&pages, 0x4000, 0x3000), vec![(a + 0x4000, 0x3000)]);
        // Across two pages, shown at two addresses each: one run at each.
        assert_eq!(
            shown_at(&pages, PAGE + 1, PAGE),
            sorted(vec![(a + PAGE + 1, PAGE), (second + 1, PAGE)])
        );
        // A page unmapped in the middle of a view: the rest still shows.
        let middle = (a + PAGE) as *mut c_void;
        assert_eq!(XMemMapPhysicalPages(middle, 1, std::ptr::null()), middle);
        assert_eq!(
            shown_at(&pages, 0, 3 * PAGE),
            sorted(vec![(a, PAGE), (a + 2 * PAGE, PAGE), (second, 2 * PAGE)])
        );
        // Too few pages for the bytes: nothing (the write fails too).
        assert!(shown_at(&pages, 0, 3 * PAGE + 1).is_empty());
        for (at, n) in [(a, 3), (second, 2)] {
            let at = at as *mut c_void;
            assert_eq!(XMemMapPhysicalPages(at, n, std::ptr::null()), at);
        }
        assert!(shown_at(&pages, 0, 3 * PAGE).is_empty());
        assert_eq!(XMemFreePhysicalPages(3, pages.as_ptr()), 1);
    }

    #[test]
    fn mapping_is_busy_from_a_quarter_of_the_time_to_a_twentieth() {
        let ms = std::time::Duration::from_millis;
        assert!(!busy_after(false, ms(60), ms(250)) && busy_after(false, ms(70), ms(250)));
        assert!(busy_after(true, ms(15), ms(250)) && !busy_after(true, ms(12), ms(250)));
        // A window without a call, then one short one.
        assert!(!busy_after(true, ms(5), ms(4000)));
    }

    #[test]
    fn the_working_set_ceiling_reads_megabytes() {
        assert_eq!(ceiling_of(Some("12000")), Some(12000 * MIB));
        assert_eq!(ceiling_of(Some(" 512 ")), Some(512 * MIB));
        assert_eq!(ceiling_of(Some("0")), None);
        assert_eq!(ceiling_of(Some("lots")), None);
        assert_eq!(ceiling_of(None), None);
    }

    /// Each section knows which of its pages are committed (charged), by
    /// mapping or by our writes, and which committed ones the title freed;
    /// the diagnostics line says so in the words the harness reads.
    #[test]
    fn sections_count_committed_and_freed_pages() {
        let pages = allocate(4);
        let section = page_table().pages[&pages[0]].section.clone();
        assert_eq!(section.committed_pages(), if on_wine() || committed_sections() { 4 } else { 0 });
        let a = XMemVirtualAlloc(std::ptr::null_mut(), 4 * PAGE, MEM_RESERVE | PAGES_64K, 0, PAGE_READWRITE);
        assert!(!a.is_null());
        let second = a.wrapping_byte_add(PAGE);
        assert_eq!(XMemMapPhysicalPages(second, 2, pages[1..].as_ptr()), second);
        assert!(section.is_committed(1) && section.is_committed(2));
        // A page shown at a second address is charged once.
        let before = section.committed_pages();
        assert_eq!(XMemMapPhysicalPages(a, 1, &pages[1]), a);
        assert_eq!(section.committed_pages(), before);
        // Our writes commit what they reach.
        assert!(write_physical(&pages[3..], 0, &[1]));
        assert!(section.is_committed(3));
        // Of two pages freed, only a committed one is still held.
        let held = usize::from(section.is_committed(0)) + 1;
        assert_eq!(XMemFreePhysicalPages(2, pages.as_ptr()), 1);
        assert_eq!(section.freed.load(Ordering::Relaxed), held);
        let line = report();
        assert!(line.starts_with("title physical pages: ") && line.contains(" MB of them committed "), "{line}");
        assert_eq!(XMemMapPhysicalPages(a, 4, std::ptr::null()), a);
        assert_eq!(XMemFreePhysicalPages(2, pages[2..].as_ptr()), 1);
    }

    /// A title address in a view names its section and the offset in it.
    #[test]
    fn section_at_names_the_section_and_offset() {
        let pages = allocate(3);
        let a = XMemVirtualAlloc(std::ptr::null_mut(), 2 * PAGE, MEM_RESERVE | PAGES_64K, 0, PAGE_READWRITE);
        assert!(!a.is_null());
        assert_eq!(XMemMapPhysicalPages(a, 2, pages[1..].as_ptr()), a);
        let handle = page_table().pages[&pages[0]].section.handle;
        let (h, offset, bytes, committed) = section_at(a as usize + PAGE + 5).expect("in a view");
        assert_eq!((h, offset, bytes), (handle, (2 * PAGE + 5) as u64, PAGE - 5));
        assert_eq!(committed, committed_sections() || on_wine());
        assert_eq!(XMemMapPhysicalPages(a, 2, std::ptr::null()), a);
        assert!(section_at(a as usize).is_none());
        assert_eq!(XMemFreePhysicalPages(3, pages.as_ptr()), 1);
    }

    /// Writes through the section's kept view leave the working set at its
    /// address every 32 MB, by the span written; the title's view still
    /// shows the bytes.
    #[test]
    fn writes_through_the_kept_view_leave_the_working_set() {
        use windows_sys::Win32::System::ProcessStatus::K32QueryWorkingSetEx;
        let pages = allocate(3);
        let a = XMemVirtualAlloc(std::ptr::null_mut(), 3 * PAGE, MEM_RESERVE | PAGES_64K, 0, PAGE_READWRITE);
        assert!(!a.is_null());
        assert_eq!(XMemMapPhysicalPages(a, 3, pages.as_ptr()), a);
        let section = page_table().pages[&pages[0]].section.clone();
        let at = loop {
            let due = section.unlock_due.load(Ordering::Relaxed);
            let mut window = page_window(&pages, PAGE + 1, PAGE).expect("one run");
            let Window::Kept(base, _) = &window.view else {
                return; // VICTORY_SECTION_WINDOW=0: no kept view to let go
            };
            let base = *base;
            window.bytes().fill(0x3c);
            drop(window);
            if section.unlock_due.load(Ordering::Relaxed) < due {
                break base;
            }
        };
        // SAFETY: mapped read-write.
        unsafe {
            assert_eq!(a.cast::<u8>().add(PAGE).read(), 0);
            assert_eq!(a.cast::<u8>().add(PAGE + 1).read(), 0x3c);
            assert_eq!(a.cast::<u8>().add(2 * PAGE).read(), 0x3c);
        }
        let mut asked: Vec<[usize; 2]> = (0..2 * PAGE).step_by(4096).map(|o| [at + o, 0]).collect();
        // SAFETY: our process; room for the answers.
        let ok = unsafe { K32QueryWorkingSetEx(GetCurrentProcess(), asked.as_mut_ptr().cast(), (asked.len() * 16) as u32) };
        assert_ne!(ok, 0);
        assert!(asked.iter().all(|a| a[1] & 1 == 0), "out of the working set at the kept view's address");
        assert_eq!(XMemMapPhysicalPages(a, 3, std::ptr::null()), a);
        assert_eq!(XMemFreePhysicalPages(3, pages.as_ptr()), 1);
    }

    #[test]
    fn page_windows_cover_one_run_in_place() {
        let (a, b) = (allocate(3), allocate(1));
        let mut window = page_window(&a, PAGE + 3, PAGE).expect("one run");
        assert_eq!(window.bytes().len(), PAGE);
        window.bytes().fill(0x5a);
        drop(window);
        let (second, third) = (page_bytes(a[1]), page_bytes(a[2]));
        assert!(second[..3].iter().all(|&b| b == 0));
        assert!(second[3..].iter().all(|&b| b == 0x5a));
        assert!(third[..3].iter().all(|&b| b == 0x5a));
        assert!(third[3..].iter().all(|&b| b == 0));
        // Several runs, or an unknown page: no window.
        assert!(page_window(&[a[0], b[0]], 0, PAGE + 1).is_none());
        assert!(page_window(&[a[1], a[0]], 0, PAGE + 1).is_none());
        assert!(page_window(&[0x10], 0, 1).is_none());
        // One page of several is still one run.
        assert!(page_window(&[a[0], b[0]], 0, PAGE).is_some());
        assert_eq!(XMemFreePhysicalPages(3, a.as_ptr()), 1);
        assert_eq!(XMemFreePhysicalPages(1, b.as_ptr()), 1);
    }


    /// Mapping in runs ([`map_runs`]) leaves the address space byte for byte
    /// as page by page did, for random scatters, page-mapping copies and
    /// batches of them, over real sections: three reservations, changed the
    /// old way, `1` and `join`, compared page by page after every step (what
    /// each page shows, its state and protection, all its bytes), and the
    /// system calls of each way counted. Two loads: changes of random pieces,
    /// and changes of whole ranges as textures' tiles are (each of six
    /// 8-page ranges mapped from the pool, to one constant page, or unmapped).
    /// `cargo test -p victory-hle --lib runs_leave -- --nocapture` prints the
    /// counts.
    #[test]
    fn runs_leave_what_pages_leave() {
        for whole in [false, true] {
            compare_ways(whole);
        }
    }

    fn compare_ways(whole: bool) {
        const N: usize = 48;
        const POOL: usize = 64;
        const WAYS: [Runs; 3] = [Runs::Off, Runs::Pages, Runs::Join];
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64 ^ whole as u64;
        let mut rand = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let pool_pages = allocate(POOL);
        let other = allocate(16);
        let reserve = |n: usize| {
            let at = XMemVirtualAlloc(std::ptr::null_mut(), n * PAGE, MEM_RESERVE | PAGES_64K, 0, PAGE_READWRITE);
            assert!(!at.is_null());
            at as usize
        };
        let pool = reserve(POOL);
        assert_eq!(XMemMapPhysicalPages(pool as *mut c_void, POOL, pool_pages.as_ptr()) as usize, pool);
        // Every page holds its own number in each word.
        for &p in pool_pages.iter().chain(&other) {
            let bytes: Vec<u8> = (0..PAGE / 8).flat_map(|i| (p as u64 ^ i as u64).to_le_bytes()).collect();
            assert!(write_physical(&[p], 0, &bytes));
        }
        let bases = [reserve(N), reserve(N), reserve(N)];
        let calls = || CALLS.with(|c| c.get());
        let mut counted = [[0u64; 5]; 3];
        let mut timed = [std::time::Duration::ZERO; 3];
        let mut run = |way: usize, f: &mut dyn FnMut() -> bool| {
            let (before, began) = (calls(), std::time::Instant::now());
            let ok = f();
            timed[way] += began.elapsed();
            let after = calls();
            (0..5).for_each(|i| counted[way][i] += after[i] - before[i]);
            ok
        };
        // What one step does, from a reservation's base on.
        enum Step {
            Scatter(Vec<(usize, usize)>),
            Alias(usize, Option<usize>, usize),
            Batch(Vec<(usize, Option<usize>, usize)>),
        }
        for step in 0..500 {
            let todo = if whole {
                let t = rand(N / 8) * 8;
                let s = rand(POOL - 8);
                match rand(6) {
                    0 => Step::Batch(vec![(t, Some(s), 8)]),
                    1 => Step::Batch((0..8).map(|k| (t + k, Some(s), 1)).collect()),
                    2 => Step::Batch(vec![(t, None, 8)]),
                    3 => Step::Scatter((0..8).map(|k| (t + k, pool_pages[s + k])).collect()),
                    4 => Step::Scatter((0..8).map(|k| (t + k, if k < 4 { pool_pages[s] } else { 0 })).collect()),
                    _ => Step::Batch(vec![(t, Some(s), 4), (t + 4, Some(s + 4), 4)]),
                }
            } else {
                match rand(4) {
                    // Mostly consecutive addresses and pages, some repeated
                    // or unmapped, now and then a page not the title's.
                    0 | 1 => {
                        let (mut t, mut p, r) = (rand(N), rand(POOL), rand(10));
                        let mut wanted = Vec::new();
                        for _ in 0..1 + rand(16) {
                            let page = match r {
                                _ if step % 97 == 13 && wanted.len() == 2 => 1,
                                0 => 0,
                                1 => other[p % 16],
                                _ => pool_pages[p % POOL],
                            };
                            wanted.push((t, page));
                            t = if rand(5) == 0 { rand(N) } else { (t + 1) % N };
                            p = if rand(3) == 0 { rand(POOL) } else { p + 1 };
                        }
                        Step::Scatter(wanted)
                    }
                    // From the pool, from the same reservation elsewhere
                    // (`usize::MAX - s`), or unmapping.
                    2 => {
                        let len = 1 + rand(8);
                        let t = rand(N - len + 1);
                        let from = match rand(10) {
                            0 | 1 => None,
                            2 | 3 => Some(usize::MAX - rand(N - len + 1)),
                            _ => Some(rand(POOL - len + 1)),
                        };
                        Step::Alias(t, from, len)
                    }
                    // As `CopyPageMappings` gathers them: ranges that go on
                    // from each other, one constant page repeated, unmappings.
                    _ => {
                        let mut ranges = Vec::new();
                        let (mut t, mut s) = (rand(N), rand(POOL));
                        for _ in 0..1 + rand(8) {
                            let len = (1 + rand(4)).min(N - t).min(POOL - s);
                            match rand(4) {
                                1 => ranges.extend((0..len).map(|k| (t + k, Some(s), 1))),
                                2 => ranges.push((t, None, len)),
                                _ => ranges.push((t, Some(s), len)),
                            }
                            t = if rand(3) == 0 { rand(N) } else { (t + len) % N };
                            s = if rand(3) == 0 { rand(POOL) } else { (s + len) % POOL };
                        }
                        Step::Batch(ranges)
                    }
                }
            };
            let mut results = [false; 3];
            for (way, &base) in bases.iter().enumerate() {
                let runs = WAYS[way];
                let at = |t: usize| base + t * PAGE;
                let source = |s: Option<usize>, n: usize| match s {
                    None => 0,
                    Some(s) if s > usize::MAX / 2 => at(usize::MAX - s),
                    Some(s) => pool + s.min(POOL - n) * PAGE,
                };
                results[way] = match &todo {
                    Step::Scatter(wanted) => {
                        let wanted: Vec<(usize, usize)> = wanted.iter().map(|&(t, p)| (at(t), p)).collect();
                        run(way, &mut || {
                            if runs == Runs::Off {
                                let (addresses, pages): (Vec<*mut c_void>, Vec<usize>) =
                                    wanted.iter().map(|&(t, p)| (t as *mut c_void, p)).unzip();
                                scatter_paged(addresses.as_ptr(), addresses.len(), pages.as_ptr()) != 0
                            } else {
                                scatter_runs(&wanted, runs)
                            }
                        })
                    }
                    &Step::Alias(t, from, len) => {
                        let from = source(from, len);
                        run(way, &mut || alias_with(at(t), from, len * PAGE, runs))
                    }
                    Step::Batch(ranges) => {
                        let ranges: Vec<(u64, u64, u64)> = ranges
                            .iter()
                            .filter(|&&(t, _, n)| t + n <= N)
                            .map(|&(t, s, n)| (at(t) as u64, source(s, n) as u64, (n * PAGE) as u64))
                            .collect();
                        run(way, &mut || aliases_serial(&ranges, runs))
                    }
                };
            }
            assert_eq!(results[0], results[1], "step {step}: the ways succeed alike");
            assert_eq!(results[0], results[2], "step {step}: the ways succeed alike");
            for k in 0..N {
                let page = |way: usize| bases[way] + k * PAGE;
                for way in 1..3 {
                    {
                        let physical = physical();
                        assert!(
                            same_page(physical.slice_at(page(0)).as_ref(), physical.slice_at(page(way)).as_ref()),
                            "step {step}, page {k}, {:?}: what it shows",
                            WAYS[way]
                        );
                    }
                    let (old, new) = (query(page(0) as *const c_void).host, query(page(way) as *const c_void).host);
                    assert_eq!((old.State, old.Protect), (new.State, new.Protect), "step {step}, page {k}");
                    if old.State == MEM_COMMIT {
                        // SAFETY: both committed read-write views.
                        let (old, new) = unsafe {
                            (
                                std::slice::from_raw_parts(page(0) as *const u8, PAGE),
                                std::slice::from_raw_parts(page(way) as *const u8, PAGE),
                            )
                        };
                        assert!(old == new, "step {step}, page {k}: bytes");
                    }
                }
            }
        }
        let names = ["unmap", "split", "map", "commit", "join"];
        let load = if whole { "whole ranges" } else { "random pieces" };
        for way in 0..3 {
            let all: u64 = counted[way].iter().sum();
            let each: Vec<String> = names.iter().zip(counted[way]).map(|(n, c)| format!("{n} {c}")).collect();
            println!("{load}, {:?}: {all} system calls ({}), {:.1} ms", WAYS[way], each.join(", "), timed[way].as_secs_f64() * 1e3);
        }
        // Commits are once per page whichever way maps it first.
        let changes = |way: usize| counted[way][0] + counted[way][1] + counted[way][2] + counted[way][4];
        assert!(changes(1) < changes(0), "{load}: fewer calls in runs");
        for base in bases {
            assert!(map_aliases(&[(base as u64, 0, (N * PAGE) as u64)]));
        }
        assert_eq!(XMemMapPhysicalPages(pool as *mut c_void, POOL, std::ptr::null()) as usize, pool);
        assert_eq!(XMemFreePhysicalPages(POOL, pool_pages.as_ptr()), 1);
        assert_eq!(XMemFreePhysicalPages(16, other.as_ptr()), 1);
    }

    /// `VICTORY_TILES_TABLE`: the same random page-mapping batches and
    /// scattered mappings go to one reservation the old way (views) and to
    /// another noted in the table with nothing mapped ([`aliases_noted`],
    /// [`scatter_noted`]). After every step each page shows the same page
    /// both ways, a read through the table gives the bytes the view holds (or
    /// fails where there is no view), and no page of the second reservation
    /// is mapped that nothing touched. In the first half nothing touches: not
    /// one call into the host that maps, unmaps or splits. In the second half
    /// pages are touched at their own addresses (read, and written): the
    /// touch maps the page, its bytes are the view's, a write through it
    /// lands in the page both show, and a later change of what the page
    /// shows, or its unmapping, is seen at the address as well.
    #[test]
    fn noted_pages_show_what_mapped_pages_show() {
        const N: usize = 96;
        const POOL: usize = 64;
        victory_gpu::tiletable::ready();
        let mut seed = 0x5eed_7ab1_e000_0001u64;
        let mut rand = move |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) % n as u64) as usize
        };
        let pool_pages = allocate(POOL);
        let other = allocate(16);
        let reserve = |n: usize| {
            let at = XMemVirtualAlloc(std::ptr::null_mut(), n * PAGE, MEM_RESERVE | PAGES_64K, 0, PAGE_READWRITE);
            assert!(!at.is_null());
            at as usize
        };
        let pool = reserve(POOL);
        assert_eq!(XMemMapPhysicalPages(pool as *mut c_void, POOL, pool_pages.as_ptr()) as usize, pool);
        for &p in pool_pages.iter().chain(&other) {
            let bytes: Vec<u8> = (0..PAGE / 8).flat_map(|i| (p as u64 ^ i as u64).to_le_bytes()).collect();
            assert!(write_physical(&[p], 0, &bytes));
        }
        // The old way, and noted.
        let (real, noted) = (reserve(N), reserve(N));
        assert!((noted + N * PAGE) >> 40 == 0, "the table reaches the reservation");
        let calls = || CALLS.with(|c| c.get());
        let mut counted = [0u64; 5];
        let mut timed = [std::time::Duration::ZERO; 2];
        // Pages of the noted reservation mapped by a touch and not changed since.
        let mut touched = std::collections::HashSet::new();
        let committed = |at: usize| query(at as *const c_void).host.State == MEM_COMMIT;
        for step in 0..600 {
            let touching = step >= 300;
            enum Step {
                Scatter(Vec<(usize, usize)>),
                Batch(Vec<(usize, Option<usize>, usize)>),
            }
            let todo = match rand(3) {
                0 => {
                    let (mut t, mut p, r) = (rand(N), rand(POOL), rand(10));
                    let mut wanted = Vec::new();
                    for _ in 0..1 + rand(16) {
                        let page = match r {
                            // A page the title does not own: both ways fail alike.
                            _ if step % 97 == 13 && wanted.len() == 2 && touching => 1,
                            0 => 0,
                            1 => other[p % 16],
                            _ => pool_pages[p % POOL],
                        };
                        wanted.push((t, page));
                        t = if rand(5) == 0 { rand(N) } else { (t + 1) % N };
                        p = if rand(3) == 0 { rand(POOL) } else { p + 1 };
                    }
                    Step::Scatter(wanted)
                }
                // As `CopyPageMappings` gathers them: ranges that go on from
                // each other, one constant page repeated, unmappings; now and
                // then from the reservation itself (`usize::MAX - s`).
                _ => {
                    let mut ranges = Vec::new();
                    let (mut t, mut s) = (rand(N), rand(POOL));
                    for _ in 0..1 + rand(8) {
                        let len = (1 + rand(4)).min(N - t).min(POOL - s);
                        match rand(8) {
                            1 | 2 => ranges.extend((0..len).map(|k| (t + k, Some(s), 1))),
                            3 | 4 => ranges.push((t, None, len)),
                            5 if touching => ranges.push((t, Some(usize::MAX - rand(N - len + 1)), len)),
                            _ => ranges.push((t, Some(s), len)),
                        }
                        t = if rand(3) == 0 { rand(N) } else { (t + len) % N };
                        s = if rand(3) == 0 { rand(POOL) } else { (s + len) % POOL };
                    }
                    Step::Batch(ranges)
                }
            };
            let mut results = [false; 2];
            for (way, base) in [real, noted].into_iter().enumerate() {
                let at = |t: usize| base + t * PAGE;
                let source = |s: Option<usize>, n: usize| match s {
                    None => 0,
                    Some(s) if s > usize::MAX / 2 => at(usize::MAX - s),
                    Some(s) => pool + s.min(POOL - n) * PAGE,
                };
                let (before, began) = (calls(), std::time::Instant::now());
                results[way] = match &todo {
                    Step::Scatter(wanted) => {
                        let wanted: Vec<(usize, usize)> = wanted.iter().map(|&(t, p)| (at(t), p)).collect();
                        if way == 0 { scatter_runs(&wanted, Runs::Pages) } else { scatter_noted(&wanted) }
                    }
                    Step::Batch(ranges) => {
                        let ranges: Vec<(u64, u64, u64)> = ranges
                            .iter()
                            .filter(|&&(t, _, n)| t + n <= N)
                            .map(|&(t, s, n)| (at(t) as u64, source(s, n) as u64, (n * PAGE) as u64))
                            .collect();
                        // (The old way: what the queue calls without the switch.)
                        if way == 0 { map_aliases(&ranges) } else { aliases_noted(&ranges) }
                    }
                };
                timed[way] += began.elapsed();
                if way == 1 && !touching {
                    let after = calls();
                    (0..5).for_each(|i| counted[i] += after[i] - before[i]);
                }
            }
            assert_eq!(results[0], results[1], "step {step}: the ways succeed alike");
            // A touched page that the step made show another page lost its
            // view: it is noted, and mapped again only by the next touch.
            let changed: Vec<usize> = match &todo {
                Step::Scatter(wanted) => wanted.iter().map(|w| w.0).collect(),
                Step::Batch(ranges) => ranges.iter().flat_map(|&(t, _, n)| t..(t + n).min(N)).collect(),
            };
            for k in changed {
                if !committed(noted + k * PAGE) {
                    touched.remove(&k);
                }
            }
            let mut page_of_real = vec![0u8; PAGE];
            let mut through = vec![0u8; PAGE];
            for k in 0..N {
                let (old, new) = (real + k * PAGE, noted + k * PAGE);
                {
                    let physical = physical();
                    assert!(same_page(physical.slice_at(old).as_ref(), physical.slice_at(new).as_ref()), "step {step}, page {k}: what it shows");
                }
                // What the GPU side was told of the page's view, and what its
                // table says, are what the page shows: both ways, every step.
                let shows = physical().slice_at(new).map(|s| (s.section.handle as usize, (s.index * PAGE) as u64));
                assert_eq!(victory_gpu::tiletable::told(new), shows, "step {step}, page {k}: the view the GPU side was told of");
                assert_eq!(victory_gpu::tiletable::told(old), shows, "step {step}, page {k}: the view told the old way");
                if victory_gpu::tiletable::tabled(new) {
                    assert_eq!(victory_gpu::tiletable::noted(new), shows, "step {step}, page {k}: what the table says");
                }
                let there = committed(old);
                // A page whose mapping failed half-way the old way is a view
                // there and one here (not noted): as before.
                let lazy = victory_gpu::tiletable::tabled(new);
                if !lazy {
                    touched.remove(&k);
                    assert_eq!(committed(new), there, "step {step}, page {k}: a page that is not noted is mapped as ever");
                } else {
                    assert!(there, "step {step}, page {k}: noted only where the old way maps");
                    assert_eq!(committed(new), touched.contains(&k), "step {step}, page {k}: mapped only if touched since it last changed");
                }
                if !there {
                    assert!(!victory_gpu::tiletable::read(new, &mut through[..16]), "step {step}, page {k}: nothing to read");
                    continue;
                }
                // SAFETY: a committed read-write view.
                page_of_real.copy_from_slice(unsafe { std::slice::from_raw_parts(old as *const u8, PAGE) });
                assert!(victory_gpu::tiletable::read(new, &mut through), "step {step}, page {k}: read through the table");
                assert!(through == page_of_real, "step {step}, page {k}: bytes through the table");
                if touching && rand(5) == 0 {
                    // The address itself: the touch maps the page.
                    // SAFETY: (all of it) the handler maps what the table
                    // shows there; the page is a view from then on.
                    let seen = unsafe { std::slice::from_raw_parts(new as *const u8, PAGE) };
                    assert!(seen == page_of_real.as_slice(), "step {step}, page {k}: bytes at the address");
                    assert!(committed(new));
                    if lazy {
                        touched.insert(k);
                    }
                    // A write through it lands in the page both show, and back.
                    let was = page_of_real[40];
                    unsafe { ((new + 40) as *mut u8).write_volatile(!was) };
                    assert_eq!(unsafe { ((old + 40) as *const u8).read_volatile() }, !was, "step {step}, page {k}: a write through the address");
                    unsafe { ((new + 40) as *mut u8).write_volatile(was) };
                }
            }
        }
        let names = ["unmap", "split", "map", "commit", "join"];
        let each: Vec<String> = names.iter().zip(counted).map(|(n, c)| format!("{n} {c}")).collect();
        println!(
            "noted, 300 steps with nothing touched: {} system calls ({}); 600 steps: the old way {:.1} ms, noted {:.1} ms",
            counted.iter().sum::<u64>(),
            each.join(", "),
            timed[0].as_secs_f64() * 1e3,
            timed[1].as_secs_f64() * 1e3
        );
        assert_eq!(counted[0] + counted[1] + counted[2] + counted[4], 0, "no view is mapped, unmapped, split or joined for a page nothing touched");
        assert!(aliases_noted(&[(noted as u64, 0, (N * PAGE) as u64)]));
        assert!(map_aliases(&[(real as u64, 0, (N * PAGE) as u64)]));
        assert!((0..N).all(|k| !victory_gpu::tiletable::tabled(noted + k * PAGE) && !committed(noted + k * PAGE)));
        assert_eq!(XMemMapPhysicalPages(pool as *mut c_void, POOL, std::ptr::null()) as usize, pool);
        assert_eq!(XMemFreePhysicalPages(POOL, pool_pages.as_ptr()), 1);
        assert_eq!(XMemFreePhysicalPages(16, other.as_ptr()), 1);
    }

    /// `VICTORY_MAPS_ASIDE`: the same random page-mapping batches as
    /// `CopyPageMappings` gathers them go to one reservation now
    /// ([`aliases_serial`], as before) and to another through the GPU side's
    /// mapper ([`aliases_later`], `victory_gpu::maps`), as the queue sends
    /// them: put aside within a random bound, or mapped by the caller after
    /// the batches before it. Between batches the title maps other pages
    /// into the pool the batches read (what was looked up stays what the
    /// batch maps) and its own pages over the destinations (which wait for
    /// the batches over them). Three readers, each given the number of
    /// batches asked after a step, wait for them (`victory_gpu::maps::caught_up`)
    /// and read every page of the second reservation in place: no page may
    /// show what it showed before that step. (Checked where no later batch
    /// is half done: one that maps a page twice shows the first for a moment,
    /// as it does mapped now.) At the end both reservations
    /// are compared page by page (what each shows, state, protection, all
    /// bytes) and so are the batches' results. Counts the system calls on the
    /// title's side and the mapper's and times the title's side;
    /// `cargo test -p victory-hle --lib mappings_put_aside -- --nocapture`
    /// prints them.
    #[test]
    fn mappings_put_aside_leave_what_mappings_now_leave() {
        use std::sync::atomic::{AtomicU64, AtomicUsize};
        use std::sync::mpsc;
        const N: usize = 48;
        const POOL: usize = 64;
        const STEPS: usize = 600;
        let runs = map_runs();
        let mut seed = 0x51ed_2701_8f3a_9c4d_u64;
        let mut rand = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let (pool_pages, spare) = (allocate(POOL), allocate(POOL));
        let reserve = |n: usize| {
            let at = XMemVirtualAlloc(std::ptr::null_mut(), n * PAGE, MEM_RESERVE | PAGES_64K, 0, PAGE_READWRITE);
            assert!(!at.is_null());
            at as usize
        };
        let pool = reserve(POOL);
        assert_eq!(XMemMapPhysicalPages(pool as *mut c_void, POOL, pool_pages.as_ptr()) as usize, pool);
        for &p in pool_pages.iter().chain(&spare) {
            let bytes: Vec<u8> = (0..PAGE / 8).flat_map(|i| (p as u64 ^ ((i as u64) << 40)).to_le_bytes()).collect();
            assert!(write_physical(&[p], 0, &bytes));
        }
        let (now, later) = (reserve(N), reserve(N));
        type Print = Option<(u64, u64)>;
        // What a page shows, by its first and last words; `None`: nothing.
        fn print(at: usize) -> Print {
            let info = query(at as *const c_void).host;
            (info.State == MEM_COMMIT).then(|| {
                // SAFETY: a committed read-write view of ours.
                unsafe { ((at as *const u64).read_volatile(), ((at + PAGE - 8) as *const u64).read_volatile()) }
            })
        }
        let prints = |base: usize| -> Vec<Print> { (0..N).map(|k| print(base + k * PAGE)).collect() };
        // What `now` showed after each step.
        let states: Arc<Mutex<Vec<Vec<Print>>>> = Default::default();
        let (checked, waited, read) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        // A batch of `later` is under way (the mapper's, or the caller's).
        let busy = Arc::new(std::sync::atomic::AtomicBool::new(false));
        type Reader = (mpsc::Sender<(usize, u64)>, std::thread::JoinHandle<()>);
        let readers: Vec<Reader> = (0..3)
            .map(|_| {
                let (tx, rx) = mpsc::channel::<(usize, u64)>();
                let (states, checked, waited, read, busy) =
                    (states.clone(), checked.clone(), waited.clone(), read.clone(), busy.clone());
                let reader = std::thread::spawn(move || {
                    for (step, number) in rx {
                        if victory_gpu::maps::applied() < number {
                            waited.fetch_add(1, Ordering::Relaxed);
                        }
                        victory_gpu::maps::caught_up(number);
                        let seen: Option<Vec<Print>> = {
                            // No batch changes a page while this is held,
                            // nor is one half done if `busy` is not set.
                            let _reading = victory_gpu::title_memory_reading();
                            (!busy.load(Ordering::SeqCst)).then(|| (0..N).map(|k| print(later + k * PAGE)).collect())
                        };
                        read.fetch_add(1, Ordering::Relaxed);
                        let Some(seen) = seen else {
                            // A batch after its step was half done: a page it
                            // maps twice shows what it showed in between.
                            continue;
                        };
                        let states = states.lock().unwrap();
                        for (k, seen) in seen.iter().enumerate() {
                            assert!(
                                states[step..].iter().any(|state| state[k] == *seen),
                                "a reader behind step {step} saw page {k} as it was before that step"
                            );
                        }
                        checked.fetch_add(1, Ordering::Relaxed);
                    }
                });
                (tx, reader)
            })
            .collect();
        // Results by step: now, and later (filled in by the mapper).
        type Results = Arc<Mutex<Vec<(usize, bool, Option<bool>)>>>;
        let results: Results = Default::default();
        let later_result = |results: &Results, step: usize, ok: bool| {
            let mut results = results.lock().unwrap();
            let at = results.iter().position(|r| r.0 == step).expect("the step's result");
            results[at].2 = Some(ok);
        };
        let mapper_calls = Arc::new(Mutex::new([0u64; 5]));
        let calls = || CALLS.with(|c| c.get());
        let (mut now_calls, mut later_calls) = ([0u64; 5], [0u64; 5]);
        let (mut now_time, mut later_time) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
        let (aside, mine) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let mut swapped = [false; POOL];
        // What `now` shows, noted before `later` may show it.
        let note = || states.lock().unwrap().push(prints(now));
        for step in 0..STEPS {
            match rand(10) {
                // The title maps other pages into the pool.
                0 => {
                    let s = rand(POOL - 4);
                    let wanted: Vec<(usize, usize)> = (s..s + 4)
                        .map(|k| {
                            swapped[k] = !swapped[k];
                            (pool + k * PAGE, if swapped[k] { spare[k] } else { pool_pages[k] })
                        })
                        .collect();
                    let (addresses, pages): (Vec<*mut c_void>, Vec<usize>) =
                        wanted.iter().map(|&(a, p)| (a as *mut c_void, p)).unzip();
                    assert_eq!(XMemMapPhysicalPagesScatter(addresses.as_ptr(), 4, pages.as_ptr()), 1);
                    note();
                }
                // The title maps pages of its own over destinations.
                1 => {
                    let t = rand(N - 3);
                    let pages: Vec<usize> = (0..3).map(|k| if k == 1 { 0 } else { spare[rand(POOL)] }).collect();
                    for base in [now, later] {
                        let addresses: Vec<*mut c_void> = (0..3).map(|k| (base + (t + k) * PAGE) as *mut c_void).collect();
                        assert_eq!(XMemMapPhysicalPagesScatter(addresses.as_ptr(), 3, pages.as_ptr()), 1);
                        if base == now {
                            note();
                        }
                    }
                }
                // A batch, as `CopyPageMappings` gathers them: ranges that
                // go on from each other, one constant page repeated,
                // unmappings, now and then a source in the destinations.
                _ => {
                    let mut ranges: Vec<(usize, Option<usize>, usize)> = Vec::new();
                    let (mut t, mut s) = (rand(N), rand(POOL));
                    for _ in 0..1 + rand(10) {
                        let len = (1 + rand(6)).min(N - t).min(POOL - s);
                        match rand(16) {
                            0..=3 => ranges.extend((0..len).map(|k| (t + k, Some(s), 1))),
                            4 | 5 => ranges.push((t, None, len)),
                            6 => ranges.push((t, Some(usize::MAX - rand(N - len + 1)), len)),
                            _ => ranges.push((t, Some(s), len)),
                        }
                        t = if rand(3) == 0 { rand(N) } else { (t + len) % N };
                        s = if rand(3) == 0 { rand(POOL) } else { (s + len) % POOL };
                    }
                    let of = |base: usize| -> Vec<(u64, u64, u64)> {
                        ranges
                            .iter()
                            .filter(|&&(t, _, n)| t + n <= N)
                            .map(|&(t, s, n)| {
                                let from = match s {
                                    None => 0,
                                    Some(s) if s > usize::MAX / 2 => base + (usize::MAX - s) * PAGE,
                                    Some(s) => pool + s.min(POOL - n) * PAGE,
                                };
                                ((base + t * PAGE) as u64, from as u64, (n * PAGE) as u64)
                            })
                            .collect()
                    };
                    let (before, began) = (calls(), std::time::Instant::now());
                    let ok = aliases_serial(&of(now), runs);
                    now_time += began.elapsed();
                    let after = calls();
                    (0..5).for_each(|i| now_calls[i] += after[i] - before[i]);
                    results.lock().unwrap().push((step, ok, None));
                    note();
                    let bound = [8, 40, 400, 4096][rand(4)];
                    let (before, began) = (calls(), std::time::Instant::now());
                    let put = victory_gpu::maps::put(&of(later), bound, |r| {
                        let apply = aliases_later(r)?;
                        let (results, mapper_calls, busy) = (results.clone(), mapper_calls.clone(), busy.clone());
                        Some(Box::new(move || {
                            let before = calls();
                            busy.store(true, Ordering::SeqCst);
                            let ok = apply();
                            busy.store(false, Ordering::SeqCst);
                            let after = calls();
                            let mut counted = mapper_calls.lock().unwrap();
                            (0..5).for_each(|i| counted[i] += after[i] - before[i]);
                            later_result(&results, step, ok);
                            ok
                        }))
                    });
                    if put {
                        aside.fetch_add(1, Ordering::Relaxed);
                    } else {
                        // As the queue does (`victory_gpu::maps::copy`).
                        mine.fetch_add(1, Ordering::Relaxed);
                        victory_gpu::maps::drain();
                        busy.store(true, Ordering::SeqCst);
                        let ok = aliases_serial(&of(later), runs);
                        busy.store(false, Ordering::SeqCst);
                        later_result(&results, step, ok);
                    }
                    later_time += began.elapsed();
                    let after = calls();
                    (0..5).for_each(|i| later_calls[i] += after[i] - before[i]);
                }
            }
            readers[step % 3].0.send((step, victory_gpu::maps::asked())).unwrap();
        }
        for (tx, reader) in readers {
            drop(tx);
            reader.join().expect("no reader saw a page from before its step");
        }
        victory_gpu::maps::drain();
        for (step, now, later) in results.lock().unwrap().iter() {
            assert_eq!(Some(*now), *later, "step {step}: both ways succeed alike");
        }
        for k in 0..N {
            let (a, b) = (now + k * PAGE, later + k * PAGE);
            {
                let physical = physical();
                assert!(same_page(physical.slice_at(a).as_ref(), physical.slice_at(b).as_ref()), "page {k}: what it shows");
            }
            let (old, new) = (query(a as *const c_void).host, query(b as *const c_void).host);
            assert_eq!((old.State, old.Protect), (new.State, new.Protect), "page {k}");
            if old.State == MEM_COMMIT {
                // SAFETY: both committed read-write views.
                let same = unsafe {
                    std::slice::from_raw_parts(a as *const u8, PAGE) == std::slice::from_raw_parts(b as *const u8, PAGE)
                };
                assert!(same, "page {k}: bytes");
            }
        }
        let (aside, mine) = (aside.load(Ordering::Relaxed), mine.load(Ordering::Relaxed));
        let mapper_calls = *mapper_calls.lock().unwrap();
        let sum = |c: [u64; 5]| c.iter().sum::<u64>();
        println!(
            "{runs:?}: now {} system calls on the title's thread ({now_calls:?}: unmap, split, map, commit, join), {:.1} ms; \
             put aside: {aside} batches, {mine} mapped by the caller; on the title's thread {} system calls ({later_calls:?}), \
             {:.1} ms; on the mapper's {} ({mapper_calls:?}); {} reads, {} checked with no batch half done, {} waited for the mapper",
            sum(now_calls),
            now_time.as_secs_f64() * 1e3,
            sum(later_calls),
            later_time.as_secs_f64() * 1e3,
            sum(mapper_calls),
            read.load(Ordering::Relaxed),
            checked.load(Ordering::Relaxed),
            waited.load(Ordering::Relaxed),
        );
        assert!(aside > 0 && mine > 0, "both ways were taken: {aside} put aside, {mine} by the caller");
        assert_eq!(read.load(Ordering::Relaxed), STEPS as u64);
        assert!(checked.load(Ordering::Relaxed) > STEPS as u64 / 4, "most reads checked");
        for base in [now, later] {
            assert!(map_aliases(&[(base as u64, 0, (N * PAGE) as u64)]));
        }
        assert_eq!(XMemMapPhysicalPages(pool as *mut c_void, POOL, std::ptr::null()) as usize, pool);
        assert_eq!(XMemFreePhysicalPages(POOL, pool_pages.as_ptr()), 1);
        assert_eq!(XMemFreePhysicalPages(POOL, spare.as_ptr()), 1);
    }

    /// What the title's thread spends in a `CopyPageMappings` of the size the
    /// title makes (hundreds of pages: ranges of pool pages, one constant page
    /// repeated, unmappings) mapped now and put aside (`VICTORY_MAPS_ASIDE`,
    /// bound 4096), and the system calls on each thread. Readers on two other
    /// threads hold reads in place, as the GPU side's do.
    /// `cargo test -p victory-hle --lib aside_bench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn aside_bench() {
        use std::sync::atomic::AtomicBool;
        const N: usize = 1024;
        const POOL: usize = 256;
        const CALLS_MADE: usize = 40;
        let pool_pages = allocate(POOL);
        let reserve = |n: usize| {
            let at = XMemVirtualAlloc(std::ptr::null_mut(), n * PAGE, MEM_RESERVE | PAGES_64K, 0, PAGE_READWRITE);
            assert!(!at.is_null());
            at as usize
        };
        let pool = reserve(POOL);
        assert_eq!(XMemMapPhysicalPages(pool as *mut c_void, POOL, pool_pages.as_ptr()) as usize, pool);
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut rand = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        // Batches of about 300 pages: 16-page tiles from the pool, a constant
        // page over 16, or 16 unmapped.
        let batches: Vec<Vec<(usize, Option<usize>, usize)>> = (0..CALLS_MADE)
            .map(|_| {
                (0..20)
                    .map(|_| {
                        let t = rand(N / 16) * 16;
                        match rand(5) {
                            0 => (t, None, 16),
                            1 => (t, Some(rand(POOL)), 1),
                            _ => (t, Some(rand(POOL / 16) * 16), 16),
                        }
                    })
                    .collect()
            })
            .collect();
        let stop = Arc::new(AtomicBool::new(false));
        let readers: Vec<_> = (0..2)
            .map(|_| {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let _reading = victory_gpu::title_memory_reading();
                        std::hint::black_box(print_pool(pool));
                    }
                })
            })
            .collect();
        fn print_pool(pool: usize) -> u64 {
            // SAFETY: the pool stays mapped read-write.
            unsafe { (pool as *const u64).read_volatile() }
        }
        let calls = || CALLS.with(|c| c.get());
        let sum = |c: [u64; 5]| c.iter().sum::<u64>();
        for way in ["now", "aside", "aside, paced"] {
            let base = reserve(N);
            let mapper_calls = Arc::new(Mutex::new(0u64));
            let mut times: Vec<f64> = Vec::new();
            let mut mine = 0;
            let before = calls();
            let began = std::time::Instant::now();
            for batch in &batches {
                let pages: usize = batch.iter().map(|r| if r.1.is_some() && r.2 == 1 { 16 } else { r.2 }).sum();
                let ranges: Vec<(u64, u64, u64)> = batch
                    .iter()
                    .flat_map(|&(t, s, n)| {
                        // One constant page over 16: a range per page, as gathered.
                        let k = if s.is_some() && n == 1 { 16 } else { 1 };
                        (0..k).map(move |i| {
                            let len = if k == 16 { 1 } else { n };
                            let from = s.map_or(0, |s| pool + s * PAGE);
                            (((base + (t + i) * PAGE) as u64), from as u64, (len * PAGE) as u64)
                        })
                    })
                    .collect();
                let _ = pages;
                let one = std::time::Instant::now();
                if way == "now" {
                    assert!(aliases_serial(&ranges, map_runs()));
                } else {
                    let mapper_calls = mapper_calls.clone();
                    let put = victory_gpu::maps::put(&ranges, 4096, |r| {
                        let apply = aliases_later(r)?;
                        Some(Box::new(move || {
                            let before = calls();
                            let ok = apply();
                            *mapper_calls.lock().unwrap() += sum(calls()) - sum(before);
                            ok
                        }))
                    });
                    if !put {
                        // Too far behind: as the queue does.
                        mine += 1;
                        victory_gpu::maps::drain();
                        assert!(aliases_serial(&ranges, map_runs()));
                    }
                }
                times.push(one.elapsed().as_secs_f64() * 1e3);
                if way == "aside, paced" {
                    // The title's rate in the world: 2.8 calls in a frame of 35 ms.
                    std::thread::sleep(std::time::Duration::from_millis(12));
                }
            }
            let title_calls = sum(calls()) - sum(before);
            let title_ms = began.elapsed().as_secs_f64() * 1e3;
            victory_gpu::maps::drain();
            let all_ms = began.elapsed().as_secs_f64() * 1e3;
            times.sort_by(f64::total_cmp);
            println!(
                "{way}: {CALLS_MADE} calls of ~300 pages: the title's thread {title_ms:.1} ms in all ({:.3} ms a call, median {:.3}, \
                 longest {:.3}), {title_calls} system calls, {mine} calls mapped by the caller (bound 4096); the mapper's {} system calls; all applied after {all_ms:.1} ms",
                title_ms / CALLS_MADE as f64,
                times[times.len() / 2],
                times[times.len() - 1],
                mapper_calls.lock().unwrap(),
            );
            assert!(map_aliases(&[(base as u64, 0, (N * PAGE) as u64)]));
        }
        stop.store(true, Ordering::Relaxed);
        readers.into_iter().for_each(|r| r.join().unwrap());
        assert_eq!(XMemMapPhysicalPages(pool as *mut c_void, POOL, std::ptr::null()) as usize, pool);
        assert_eq!(XMemFreePhysicalPages(POOL, pool_pages.as_ptr()), 1);
    }
}
