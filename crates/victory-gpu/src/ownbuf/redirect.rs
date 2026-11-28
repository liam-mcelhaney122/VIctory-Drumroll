//! `VICTORY_OWN_BUFFER_REDIRECT`: the title's graphics reservation moved, so
//! that the memory the title writes its graphics buffer into IS `B`'s mapping
//! in card memory. An experiment (off unless set; needs `VICTORY_OWN_BUFFER=1`
//! and `VICTORY_OWN_BUFFER_MAPPED=1` for `1`).
//!
//! What the title does (read, the decompiled C and the disassembly of
//! title+0x1e86440, build 1.0.2.1): one `XMemVirtualAlloc(0, the five sizes
//! added, 0x42000, 7)` (flags 7: graphics memory for 32-bit addresses), split
//! in five by `VirtualFree(.., 0x8002)`, each part made graphics memory
//! (`XMemVirtualAlloc(part, size, 0x20406000, 0x27)`), one
//! `XMemAllocatePhysicalPages` and five `XMemMapPhysicalPages`. Every pointer
//! the title keeps into it is worked out from what that first call returns:
//! the reservation's start `[title+0x75df188]`, the third part's start
//! `[title+0x75df140]` (the processor's base, handed to title+0x247ac20 as
//! the pool's base `[title+0x75df1b8]`) and `[title+0x75df138]` (the card's
//! base), the fourth `[title+0x75df148]` and the fifth `[title+0x75df150]`
//! (copied to `[title+0x77aeb08]` and `[title+0x77aeb10]`). The view heap is
//! `[title+0x75df188]` for the first two parts' bytes and the pool's
//! (title+0x2478440: `FUN_145cabb00(DAT_1475df188, DAT_1475df190 +
//! DAT_1475df168)`), so the pool's records are heap slots counted from the
//! reservation's start.
//!
//! What is done: the layer answers that first call itself. It makes `B` in
//! card memory the processor maps, finds where its mapping `M` lies, puts a
//! placeholder of the first two parts' bytes directly below it, and returns
//! `M - (first two parts)`. The title's own arithmetic then puts the pool,
//! the fourth and the fifth placeholder on the mapping, and the first two
//! parts (descriptor slots, ordinary memory as before) directly below it, so
//! the view heap is one range as on the console. **Nothing of the title is
//! patched but the entry of title+0x1e86440, which tells the five sizes**
//! (`victory_loader::own_buffer::MAKE`); no pointer of the title's is
//! rewritten, so none can be missed.
//!
//! What this is not: the processor's base and the card's base stay one
//! address (as on the console, and as the layer assumes wherever it reads the
//! title's memory at an address the title gave the card). The end state has
//! them apart (the card's addresses those of a resource of ours); this
//! experiment measures what reads the mapping when the title writes it
//! directly, with every reader still working.
//!
//! What it leans on, and what shows when it does not hold:
//! - the title asks for this memory below 4 GiB (flags 7) and gets it far
//!   above: a pointer or a card address kept in 32 bits is cut. `high` moves
//!   the reservation above 4 GiB as ordinary memory, everything else as
//!   before: the same question without the mapping. In both, the places a
//!   cut pointer would name ([`tripwires`]) are reserved without access where
//!   they are free, so a use of one faults at its instruction;
//! - a mapping cannot be placed: `ID3D12Resource::Map` has no address
//!   argument and returned 0x1581e2e0000, 0x1eb69ef0000, 0x2603f7b0000 and
//!   0x279d7400000 in four runs here (measured). What can be chosen is what
//!   lies beside it: [`place`] tries until the bytes below a mapping are
//!   free, keeping the mappings that did not fit so the next lies elsewhere;
//! - pages of a mapping cannot be protected or watched: the view heap's
//!   watch covers the first two parts only ([`watched_len`]); the pool's
//!   records are known by the title's patched stores alone (renderer port 2).
//!
//! With the mapping in place nothing of the mirror runs (`super`: no
//! telling, no compare, no batch of copies into `B`, no hook of the title's
//! does anything). What the layer still reads of the mapping is counted here
//! ([`bus_begin`], `super::records`), and where the processor's threads are
//! while a register of theirs points into the mapping is sampled
//! ([`sampler`], `VICTORY_OWN_BUFFER_SAMPLE=<ms>`).

use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::ID3D12Device;

const K64: usize = 64 << 10;

/// Where the reservation is asked for with `high`: above every address a
/// mapping of `B` has had here (measured, four runs), so a pointer cut to
/// 32, 40 or 41 bits shows there as it would with the mapping.
const HIGH_FLOOR: usize = 0x300_0000_0000;

/// Tries of [`place`] before it gives up.
const TRIES: usize = 8;

/// 0: off; 1: the mapping; 2: `high`.
pub(super) fn mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    *MODE.get_or_init(|| {
        // Read once, here: the switch of the redirect.
        let mode = mode_of(&std::env::var("VICTORY_OWN_BUFFER_REDIRECT").unwrap_or_default());
        match mode {
            1 if !super::on() => {
                tracing::warn!("own buffer: VICTORY_OWN_BUFFER_REDIRECT=1 needs VICTORY_OWN_BUFFER=1; nothing is moved");
                0
            }
            1 => {
                tracing::warn!(
                    "own buffer (VICTORY_OWN_BUFFER_REDIRECT=1): the title's graphics reservation is asked to lie on B's mapping in card memory; \
                     the title then writes B itself and nothing of the mirror runs"
                );
                1
            }
            2 => {
                tracing::warn!(
                    "own buffer (VICTORY_OWN_BUFFER_REDIRECT=high): the title's graphics reservation is made above {HIGH_FLOOR:#x}, ordinary memory, \
                     everything else as before (does anything keep an address of it in 32 bits?)"
                );
                2
            }
            _ => 0,
        }
    })
}

pub(crate) fn mode_of(text: &str) -> u8 {
    match text.trim() {
        "1" => 1,
        t if t.eq_ignore_ascii_case("high") => 2,
        _ => 0,
    }
}

/// Told by the launcher: the entry of title+0x1e86440 tells its sizes.
static HOOKED: AtomicBool = AtomicBool::new(false);

pub(super) fn hooked(done: bool) {
    HOOKED.store(done, Relaxed);
    if !done && mode() != 0 {
        tracing::warn!("own buffer: VICTORY_OWN_BUFFER_REDIRECT asked for, but the routine that makes the buffer is not patched (another build?); nothing is moved");
    }
}

/// The five sizes title+0x1e86440 was called with, until the reservation
/// that follows is asked for.
static SIZES: Mutex<Option<[usize; 5]>> = Mutex::new(None);

/// The five sizes, if they are what the routine can have been given: each a
/// multiple of 64 KiB and not 0, 1 GiB at most together.
pub(crate) fn sizes_plausible(sizes: [usize; 5]) -> bool {
    sizes.iter().all(|&s| s != 0 && s % K64 == 0) && sizes.iter().try_fold(0usize, |sum, &s| sum.checked_add(s)).is_some_and(|sum| sum <= 1 << 30)
}

/// The entry of title+0x1e86440 (`rcx`, `rdx`, `r8`, `r9`, and the fifth
/// argument above the return address and the four home places).
pub(super) extern "system" fn making(kept: *const [usize; 15], stack: usize) {
    if mode() == 0 {
        return;
    }
    // SAFETY: the stub's kept registers, and the stack at the routine's
    // first instruction: its sixth word is the fifth argument.
    let sizes = unsafe {
        let k = *kept;
        [k[13], k[12], k[11], k[10], ((stack + 0x28) as *const usize).read()]
    };
    if !sizes_plausible(sizes) {
        tracing::warn!(?sizes, "own buffer: the routine that makes the buffer was called with sizes that are not five parts of 64 KiB pages; nothing is moved");
        return;
    }
    tracing::warn!(
        "own buffer: the title makes its graphics reservation: parts of {:#x}, {:#x}, {:#x} (the pool), {:#x} and {:#x} bytes",
        sizes[0],
        sizes[1],
        sizes[2],
        sizes[3],
        sizes[4]
    );
    *SIZES.lock().unwrap_or_else(|e| e.into_inner()) = Some(sizes);
}

/// What `xmem` is to do with the reservation the title asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reserved {
    /// Reserve as ever, but no lower than this.
    High { lowest: usize },
    /// It is reserved: `base` is what the title gets; `[base, base + low)` is
    /// a placeholder of the layer's for the first two parts, the mapping
    /// follows it.
    Mapped { base: usize, low: usize },
}

/// The low placeholder's start, the mapping's start and its end (0 until
/// the reservation is made on a mapping).
static PLACE: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
/// Where the fourth and the fifth placeholder start in the mapping.
static PARTS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

/// The buffer on the mapping, as the reservation's sizes give it (the
/// title's globals say the same once the title has set them: [`agree`]).
pub(super) fn extent() -> Option<super::Extent> {
    let end = PLACE[2].load(Relaxed);
    (end != 0).then(|| super::Extent { start: PLACE[1].load(Relaxed) as u64, p4: PARTS[0].load(Relaxed) as u64, p5: PARTS[1].load(Relaxed) as u64, end: end as u64 })
}

/// Once, when the title's globals name a buffer (`now`): whether it is the
/// one the reservation was moved for. If not, the title has worked its
/// pointers out another way than read, and nothing here can be believed.
pub(super) fn agree(now: Option<super::Extent>) {
    static SAID: AtomicBool = AtomicBool::new(false);
    let (Some(now), Some(moved)) = (now, extent()) else { return };
    if SAID.swap(true, Relaxed) {
        return;
    }
    if now == moved {
        tracing::warn!(?now, "own buffer redirect: the title's globals name the buffer where the reservation was moved to (pool, fourth and fifth placeholder on B's mapping)");
    } else {
        tracing::error!(?now, ?moved, "own buffer redirect: the title's globals name ANOTHER buffer than the one the reservation was moved for; what this run draws and measures is not the redirect");
    }
}

/// Whether the title's buffer is `B`'s mapping.
#[inline]
pub(crate) fn redirected() -> bool {
    PLACE[2].load(Relaxed) != 0
}

/// The reservation as it was moved: the low placeholder's start and the
/// mapping's end (zeros: nothing is moved). For `crate::descriptor`: a view
/// of placed memory in it is named by its offset from the start.
#[inline]
pub(crate) fn moved() -> (usize, usize) {
    let end = PLACE[2].load(Relaxed);
    if end == 0 { (0, 0) } else { (PLACE[0].load(Relaxed), end) }
}

/// Whether `at` lies in the mapping the title's buffer is.
#[inline]
pub(crate) fn in_mapping(at: usize) -> bool {
    let end = PLACE[2].load(Relaxed);
    end != 0 && at < end && at >= PLACE[1].load(Relaxed)
}

/// Which part of the moved reservation `at` lies in: 0 its first two parts
/// (ordinary memory below the mapping), 1 the pool, 2 the fourth and 3 the
/// fifth placeholder (on the mapping).
#[inline]
pub(crate) fn part(at: usize) -> Option<usize> {
    let end = PLACE[2].load(Relaxed);
    if end == 0 || at >= end || at < PLACE[0].load(Relaxed) {
        return None;
    }
    Some(if at < PLACE[1].load(Relaxed) {
        0
    } else if at < PARTS[0].load(Relaxed) {
        1
    } else if at < PARTS[1].load(Relaxed) {
        2
    } else {
        3
    })
}

/// Where the mapping starts (the first two parts end there); 0: nothing is
/// moved onto a mapping.
pub(crate) fn low_end() -> usize {
    if redirected() { PLACE[1].load(Relaxed) } else { 0 }
}

/// Where the reservation's first two parts begin (ordinary memory, up to
/// [`low_end`]); 0: nothing is moved onto a mapping.
pub(crate) fn low_start() -> usize {
    if redirected() { PLACE[0].load(Relaxed) } else { 0 }
}

/// `B` made ahead, until [`super::owned`] takes it.
pub(super) struct Premade {
    pub(super) made: super::Made,
    pub(super) bytes: u64,
}

// SAFETY: D3D12 objects are free-threaded; the mapping is an address.
unsafe impl Send for Premade {}

static PREMADE: Mutex<Option<Premade>> = Mutex::new(None);

/// The title asks for a reservation of `size` bytes at an address of the
/// layer's choice: what to do, if it is the graphics reservation (the sizes
/// the hook told add up to it) and the redirect is on.
pub(super) fn reservation(size: usize) -> Option<Reserved> {
    if mode() == 0 || !HOOKED.load(Relaxed) {
        return None;
    }
    let sizes = {
        let mut told = SIZES.lock().unwrap_or_else(|e| e.into_inner());
        let sizes = (*told)?;
        if sizes.iter().sum::<usize>() != size {
            return None;
        }
        *told = None;
        sizes
    };
    let (low, len) = (sizes[0] + sizes[1], sizes[2] + sizes[3] + sizes[4]);
    if mode() == 2 {
        tracing::warn!("own buffer (VICTORY_OWN_BUFFER_REDIRECT=high): the graphics reservation of {size:#x} bytes is asked for at {HIGH_FLOOR:#x} or above");
        return Some(Reserved::High { lowest: HIGH_FLOOR });
    }
    let Some(host) = crate::host::host() else {
        tracing::error!("own buffer: VICTORY_OWN_BUFFER_REDIRECT=1, but there is no host device yet when the title makes its graphics reservation; nothing is moved");
        return None;
    };
    if !host.mapped_card_memory() {
        tracing::error!("own buffer: VICTORY_OWN_BUFFER_REDIRECT=1, but this system has no card memory the processor maps; nothing is moved");
        return None;
    }
    let began = std::time::Instant::now();
    let Some((made, tries)) = place(&host.device, low, len as u64) else {
        tracing::error!(tries = TRIES, "own buffer: VICTORY_OWN_BUFFER_REDIRECT=1, but no mapping of B had {low:#x} free bytes directly below it; nothing is moved");
        return None;
    };
    let m = made.mapped;
    let base = m - low;
    tracing::warn!(
        "own buffer (VICTORY_OWN_BUFFER_REDIRECT=1): the title's graphics reservation is {base:#x}+{size:#x}: its first two parts {base:#x}+{low:#x} in ordinary memory, \
         the pool, the fourth and the fifth placeholder on B's mapping {m:#x}+{len:#x} in card memory ({tries} tries, {} ms)",
        began.elapsed().as_millis()
    );
    *PREMADE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Premade { made, bytes: len as u64 });
    PARTS[0].store(m + sizes[2], Relaxed);
    PARTS[1].store(m + sizes[2] + sizes[3], Relaxed);
    PLACE[0].store(base, Relaxed);
    PLACE[1].store(m, Relaxed);
    PLACE[2].store(m + len, Relaxed);
    tripwires(base, size);
    MADE.store(crate::host::coarse_ms().max(1), Relaxed);
    // `B` stands for the buffer from now on: nothing is to take the mapping
    // for ordinary title memory in between (a copy of it made, its pages
    // asked about).
    super::TRIED.store(0, Relaxed);
    if super::owned().is_none() {
        tracing::error!("own buffer redirect: the reservation lies on B's mapping, but B could not be made the buffer's copy at once (the hooks, the globals?); the layer treats the mapping as title memory until it can");
    }
    sampler::start();
    Some(Reserved::Mapped { base, low })
}

/// `high`: the reservation was made at `base` (told by `xmem`).
pub(super) fn reserved_high(base: usize, size: usize) {
    tracing::warn!("own buffer (VICTORY_OWN_BUFFER_REDIRECT=high): the title's graphics reservation is {base:#x}+{size:#x}, ordinary memory");
    tripwires(base, size);
}

/// `B` made ahead, for the buffer whose pool starts at `start` and is
/// `bytes` long; `Err` if one was made ahead and it is not that buffer's.
pub(super) fn take(start: u64, bytes: u64) -> Result<Option<Premade>, ()> {
    let mut premade = PREMADE.lock().unwrap_or_else(|e| e.into_inner());
    match premade.as_ref() {
        None => Ok(None),
        Some(p) if p.made.mapped as u64 == start && p.bytes == bytes => Ok(premade.take()),
        Some(p) => {
            tracing::error!(
                "own buffer: the title's globals name a buffer at {start:#x}+{bytes:#x}, the reservation was moved for one at {:#x}+{:#x}; not owned",
                p.made.mapped,
                p.bytes
            );
            Err(())
        }
    }
}

/// When the reservation was moved ([`crate::host::coarse_ms`]).
static MADE: AtomicU64 = AtomicU64::new(0);

/// A placeholder of `low` bytes that ends where `m` starts, if those bytes
/// are free.
fn below(m: usize, low: usize) -> bool {
    use windows_sys::Win32::System::Memory::{MEM_RESERVE, MEM_RESERVE_PLACEHOLDER, PAGE_NOACCESS, VirtualAlloc2};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    if m % K64 != 0 || m <= low {
        return false;
    }
    // SAFETY: a reservation at an address of ours; it fails if any of it is
    // taken.
    let at = unsafe { VirtualAlloc2(GetCurrentProcess(), (m - low) as *const _, low, MEM_RESERVE | MEM_RESERVE_PLACEHOLDER, PAGE_NOACCESS, std::ptr::null_mut(), 0) };
    at as usize == m - low
}

/// A hole of `low + len` bytes, its first `low` reserved as a placeholder:
/// where it starts. (The next mapping may be put right behind it.)
fn hole(low: usize, len: usize) -> Option<usize> {
    use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc, VirtualFree};
    // SAFETY: a reservation of ours, freed at once; then its first bytes
    // again, as a placeholder.
    unsafe {
        let at = VirtualAlloc(std::ptr::null(), low + len + K64, MEM_RESERVE, PAGE_NOACCESS) as usize;
        if at == 0 {
            return None;
        }
        VirtualFree(at as *mut _, 0, MEM_RELEASE);
        below(at + low, low).then_some(at)
    }
}

fn release(at: usize) {
    use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
    // SAFETY: a placeholder of ours that nothing uses.
    unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
}

/// `B` of `len` bytes in card memory the processor maps, with a placeholder
/// of `low` bytes directly below its mapping; and how many tries it took.
/// The mappings that did not fit are kept until one does (the next then
/// lies elsewhere) and let go then.
pub(super) fn place(device: &ID3D12Device, low: usize, len: u64) -> Option<(super::Made, usize)> {
    let bytes = len.next_multiple_of(K64 as u64);
    let mut kept: Vec<super::Made> = Vec::new();
    for attempt in 0..TRIES {
        // After the first: a hole for both is looked for and its low end
        // reserved ahead, in case the system puts the mapping right behind.
        let ahead = if attempt == 0 { None } else { hole(low, bytes as usize) };
        let Some(made) = super::make_buffer(device, bytes, true) else {
            if let Some(at) = ahead {
                release(at);
            }
            return None;
        };
        let m = made.mapped;
        let fits = match ahead {
            Some(at) if at + low == m => true,
            Some(at) => {
                release(at);
                below(m, low)
            }
            None => below(m, low),
        };
        tracing::info!(attempt, at = format_args!("{m:#x}"), fits, ahead = format_args!("{:#x}", ahead.unwrap_or(0)), "own buffer: a mapping of B and the bytes below it");
        if fits {
            return Some((made, attempt + 1));
        }
        kept.push(made);
    }
    None
}

/// Since the start: bytes reserved without access where an address of the
/// reservation cut to 32 and to 40 bits would lie, and bytes of those places
/// that were taken already.
static TRIPPED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Reserves, without access, the addresses `[base, base + size)` would be if
/// cut to 32 or to 40 bits, where they are free: a use of a cut pointer then
/// faults at its instruction instead of reading or writing other memory.
fn tripwires(base: usize, size: usize) {
    use windows_sys::Win32::System::Memory::{MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc};
    for (i, bits) in [32u32, 40].into_iter().enumerate() {
        let cut = base & ((1usize << bits) - 1);
        if cut == base || cut < K64 {
            continue;
        }
        let (mut got, mut taken) = (0u64, 0u64);
        let mut at = cut & !(K64 - 1);
        let end = (cut + size).min(1usize << bits);
        while at < end {
            // SAFETY: a reservation at an address of ours, 64 KiB; it fails
            // if any of it is taken.
            if unsafe { VirtualAlloc(at as *const _, K64, MEM_RESERVE, PAGE_NOACCESS) }.is_null() {
                taken += K64 as u64;
            } else {
                got += K64 as u64;
            }
            at += K64;
        }
        TRIPPED[i * 2].store(got, Relaxed);
        TRIPPED[i * 2 + 1].store(taken, Relaxed);
        tracing::warn!(
            "own buffer: an address of the graphics reservation cut to {bits} bits would lie in {cut:#x}+{size:#x}: {} KB of that are reserved without access now \
             (a fault there names the instruction that used a cut address), {} KB were taken already (a cut address there reads or writes other memory)",
            got >> 10,
            taken >> 10
        );
    }
}

/// How much of `[start, start + len)` the write watch can be asked about:
/// what lies below the mapping, if the range runs onto it (the view heap,
/// whose last part is the pool).
pub(crate) fn watched_len(start: usize, len: usize) -> usize {
    let m = low_end();
    if m == 0 || start >= m || start + len <= m {
        return len;
    }
    tracing::warn!(
        "own buffer: the write watch of {start:#x}+{len:#x} covers {:#x} bytes, up to B's mapping at {m:#x} (pages of a mapping cannot be watched; what is written there is known by the title's patched stores alone)",
        m - start
    );
    m - start
}

/// Since the last line: calls of the title's on memory of the mapping that
/// the layer answered without doing anything (`VirtualFree`,
/// `VirtualProtect`, `XMemMapPhysicalPages`).
static ANSWERED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// A call of the title's (`which`: 0 `VirtualFree`, 1 `VirtualProtect`, 2
/// `XMemMapPhysicalPages`) names memory of the mapping: answered as done.
pub(super) fn answered(which: usize, at: usize, len: usize, kind: u32) {
    const NAMES: [&str; 3] = ["VirtualFree", "VirtualProtect", "XMemMapPhysicalPages"];
    let n = ANSWERED[which.min(2)].fetch_add(1, Relaxed);
    if n < 8 {
        tracing::info!(
            "own buffer: the title's {}({at:#x}, {len:#x}, {kind:#x}) names B's mapping; answered as done, nothing is changed",
            NAMES[which.min(2)]
        );
    }
}

/// What of the layer reads the mapping on the processor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bus {
    /// A constant fill done when the draw is recorded.
    EarlyFill = 0,
    /// A constant fill done at the submission.
    Fill = 1,
    /// A title copy done on the processor at the submission.
    Copy = 2,
    /// A title copy at its place in a list, its source taken on the
    /// processor.
    Placed = 3,
    /// A descriptor record read where the title wrote it
    /// (`crate::descriptor::record_at`, `view`).
    Record = 4,
    /// Every copy out of the mapping through the layer's copy of title
    /// memory (`crate::host::copy_mapped`): the four first among them, and
    /// the refreshes of copies of the buffer's memory other than `B`.
    Copied = 5,
    /// The view heap's records read where they lie and compared with the
    /// ones last seen (`crate::descriptor::sync_heaps`: the slots the
    /// title's patched stores marked, renderer port 2): one read for a run
    /// of slots, 32 bytes a slot.
    Sync = 6,
}

const BUSES: usize = 7;
const BUS_NAMES: [&str; BUSES] = [
    "fills at the recording",
    "fills at the submission",
    "title copies at the submission",
    "title copies at their place",
    "descriptor records (every reading site, see the records' line)",
    "every copy of title memory out of it (the first four among them)",
    "the view heap's records compared where they lie (runs of marked slots)",
];

/// Since the last line, for each [`Bus`]: reads, bytes, nanoseconds (of the
/// records: of every sixteenth, times sixteen).
static BUS: [[super::Padded; 3]; BUSES] = [const { [const { super::Padded(AtomicU64::new(0)) }; 3] }; BUSES];
/// The same since the start.
static BUS_ALL: [[AtomicU64; 3]; BUSES] = [const { [const { AtomicU64::new(0) }; 3] }; BUSES];

/// The layer is about to read title memory at `src` on the processor: the
/// time now, if that is the mapping.
#[inline]
pub(crate) fn bus_begin(src: usize) -> Option<std::time::Instant> {
    in_mapping(src).then(std::time::Instant::now)
}

/// The read begun at `began` is done: `len` bytes.
#[inline]
pub(crate) fn bus_end(what: Bus, len: usize, began: Option<std::time::Instant>) {
    let Some(began) = began else { return };
    let cells = &BUS[what as usize];
    cells[0].0.fetch_add(1, Relaxed);
    cells[1].0.fetch_add(len as u64, Relaxed);
    cells[2].0.fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
}

/// `reads` descriptor records were read out of the mapping, in `ns`
/// nanoseconds (of every sixteenth, times sixteen): `super::records` adds a
/// thread's counts up now and then.
pub(super) fn records_read(reads: u64, ns: u64) {
    let cells = &BUS[Bus::Record as usize];
    cells[0].0.fetch_add(reads, Relaxed);
    cells[1].0.fetch_add(reads * 12, Relaxed);
    cells[2].0.fetch_add(ns, Relaxed);
}

/// Since the last line: calls of the title's hooks that did nothing
/// (give-backs, write-backs, heap writers), submissions without a telling.
pub(super) static IDLE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Since the last line: calls of the title's allocator routines that read
/// bookkeeping lying in the buffer (`victory_loader::own_buffer::
/// ALLOC_READERS`, in its order), and the fixed-size pool takes whose pool
/// has its elements in the mapping.
static ALLOC: [super::Padded; 6] = [const { super::Padded(AtomicU64::new(0)) }; 6];
/// Which of the five are patched.
static ALLOC_PLACED: [AtomicBool; 5] = [const { AtomicBool::new(false) }; 5];

extern "system" fn slab_pop(_kept: *const [usize; 15], _stack: usize) {
    ALLOC[0].0.fetch_add(1, Relaxed);
}

extern "system" fn slab_2_pop(_kept: *const [usize; 15], _stack: usize) {
    ALLOC[1].0.fetch_add(1, Relaxed);
}

extern "system" fn block_take(_kept: *const [usize; 15], _stack: usize) {
    ALLOC[2].0.fetch_add(1, Relaxed);
}

extern "system" fn block_take_2(_kept: *const [usize; 15], _stack: usize) {
    ALLOC[3].0.fetch_add(1, Relaxed);
}

/// The pool object in `rcx`: its elements' base at +0x10 (read,
/// `re_notes/gfxalloc.md`: the class of title+0x58f4f40).
extern "system" fn pool_take(kept: *const [usize; 15], _stack: usize) {
    ALLOC[4].0.fetch_add(1, Relaxed);
    // SAFETY: the stub's kept registers; the object the routine itself
    // reads at its first instruction.
    let base = unsafe {
        let pool = (*kept)[13];
        if pool < 0x1_0000 {
            return;
        }
        ((pool + 0x10) as *const usize).read_unaligned()
    };
    if in_mapping(base) {
        ALLOC[5].0.fetch_add(1, Relaxed);
    }
}

pub(super) fn alloc_reader_hooks() -> [usize; 5] {
    [slab_pop as *const () as usize, slab_2_pop as *const () as usize, block_take as *const () as usize, block_take_2 as *const () as usize, pool_take as *const () as usize]
}

pub(super) fn alloc_readers_hooked(placed: &[bool]) {
    for (cell, &done) in ALLOC_PLACED.iter().zip(placed) {
        cell.store(done, Relaxed);
    }
    tracing::info!(?placed, "own buffer redirect: the title's allocator routines that read bookkeeping in the buffer count their calls (slab pop, second slab's pop, two block takes, fixed-size pool take)");
}

/// For the frame-rate line.
pub(super) fn log(frames: f64) {
    if mode() == 0 {
        return;
    }
    let f = frames.max(1e-9);
    if !redirected() {
        if mode() == 1 {
            tracing::warn!("own buffer (VICTORY_OWN_BUFFER_REDIRECT=1): the reservation is NOT on B's mapping (see the lines above); everything runs as without the switch");
        }
        return;
    }
    let mut parts = Vec::new();
    let mut sum = [0u64; 3];
    for (i, cells) in BUS.iter().enumerate() {
        let v = [0, 1, 2].map(|k| cells[k].0.swap(0, Relaxed));
        for k in 0..3 {
            BUS_ALL[i][k].fetch_add(v[k], Relaxed);
            // (The records and every copy: the first four are among the
            // copies.)
            if i >= Bus::Record as usize {
                sum[k] += v[k];
            }
        }
        if v[0] != 0 {
            parts.push(format!(
                "{}: {:.0} reads of {:.1} KB, {:.2} ms ({:.2} us a read)",
                BUS_NAMES[i],
                v[0] as f64 / f,
                v[1] as f64 / 1024.0 / f,
                v[2] as f64 / 1e6 / f,
                v[2] as f64 / 1e3 / v[0] as f64
            ));
        }
    }
    agree(super::extent_now());
    let idle: Vec<u64> = IDLE.iter().map(|c| c.swap(0, Relaxed)).collect();
    let answered: Vec<u64> = ANSWERED.iter().map(|c| c.swap(0, Relaxed)).collect();
    if ALLOC_PLACED.iter().any(|p| p.load(Relaxed)) {
        let a: Vec<u64> = ALLOC.iter().map(|c| c.0.swap(0, Relaxed)).collect();
        let placed: Vec<bool> = ALLOC_PLACED.iter().map(|p| p.load(Relaxed)).collect();
        tracing::info!(
            "own buffer redirect (VICTORY_OWN_BUFFER_ALLOC_COUNT) per frame, calls of the title's routines that read allocator bookkeeping in the buffer              (each reads the mapping on the processor; a routine not patched counts 0: patched {placed:?}): slab pops {:.1} and {:.1} of the second slab;              pool-block takes {:.1} and {:.1}; fixed-size pool takes {:.1}, of them {:.1} from a pool whose elements lie in the mapping",
            a[0] as f64 / f,
            a[1] as f64 / f,
            a[2] as f64 / f,
            a[3] as f64 / f,
            a[4] as f64 / f,
            a[5] as f64 / f,
        );
    }
    tracing::info!(
        "own buffer redirect (VICTORY_OWN_BUFFER_REDIRECT) per frame: the layer's own reads of B's mapping on the processor, as far as they are counted: \
         {:.0} reads of {:.1} KB, {:.2} ms [{}]; hooks of the title's that did nothing: {:.1} give-backs, {:.1} write-backs, {:.1} heap writers; {:.1} submissions without a telling; \
         the title's calls on the mapping answered as done since the last line: {} VirtualFree, {} VirtualProtect, {} XMemMapPhysicalPages",
        sum[0] as f64 / f,
        sum[1] as f64 / 1024.0 / f,
        sum[2] as f64 / 1e6 / f,
        parts.join("; "),
        idle[0] as f64 / f,
        idle[1] as f64 / f,
        idle[2] as f64 / f,
        idle[3] as f64 / f,
        answered[0],
        answered[1],
        answered[2],
    );
    super::records::log(frames);
    super::beside_log(frames);
    sampler::log();
}

/// Where the process's threads are while a register of theirs points into
/// the mapping (`VICTORY_OWN_BUFFER_SAMPLE=<ms>`: every thread looked at
/// that often; unset or 0: off; builds with diagnostics).
///
/// Pages of a mapping cannot be guarded, so the title's reads of it cannot be
/// counted one by one. A load through the bus takes 0.8-3.4 us here
/// (measured, `re_notes/ownbuffer.md`), a thousand times a load of ordinary
/// memory: a thread that reads the mapping is found AT its loads. Each look
/// stops a thread, takes its instruction pointer and general registers and
/// lets it go; nothing is locked or allocated while it is stopped. A look is
/// counted for its instruction if a general register holds an address of the
/// mapping (the base of the load, most likely), by the part of the buffer
/// that address lies in. **Derived, not exact**: a thread that only holds
/// such an address and does something else counts too, and a load whose
/// address is worked out from registers outside the mapping does not. One
/// look stands for the period's time of that thread.
#[cfg(all(windows, feature = "diagnostics"))]
mod sampler {
    use super::*;
    use std::collections::HashMap;

    fn period_ms() -> u64 {
        static MS: OnceLock<u64> = OnceLock::new();
        *MS.get_or_init(|| std::env::var("VICTORY_OWN_BUFFER_SAMPLE").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0).min(1000))
    }

    #[derive(Default)]
    struct Seen {
        /// By instruction and part (0 pool, 1 the fourth, 2 the fifth
        /// placeholder): looks.
        sites: HashMap<(usize, u8), u32>,
        /// Looks: all; with the instruction in the title's image; in the
        /// runtime's own; of those two, with a register in the mapping.
        looks: [u64; 5],
        /// Passes over the threads, their nanoseconds, threads at the last.
        passes: [u64; 3],
    }

    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    static STARTED: AtomicBool = AtomicBool::new(false);

    pub(super) fn start() {
        if period_ms() == 0 || STARTED.swap(true, Relaxed) {
            return;
        }
        tracing::warn!(
            "own buffer redirect: every thread is looked at every {} ms (VICTORY_OWN_BUFFER_SAMPLE): where it is while a register of its points into B's mapping",
            period_ms()
        );
        let _ = std::thread::Builder::new().name("victory own-buffer sampler".into()).spawn(run);
    }

    /// The process's threads but this one.
    fn threads() -> Vec<u32> {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next};
        use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
        let mut out = Vec::new();
        // SAFETY: a snapshot of ours, walked with a sized entry and closed.
        unsafe {
            let (process, me) = (GetCurrentProcessId(), GetCurrentThreadId());
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
            let mut more = Thread32First(snapshot, &mut entry) != 0;
            while more {
                if entry.th32OwnerProcessID == process && entry.th32ThreadID != me {
                    out.push(entry.th32ThreadID);
                }
                more = Thread32Next(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
        }
        out
    }

    fn run() {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, CONTEXT_CONTROL_AMD64, CONTEXT_INTEGER_AMD64, GetThreadContext};
        use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT, THREAD_SUSPEND_RESUME};
        /// `GetThreadContext` wants a 16-byte aligned context.
        #[repr(C, align(16))]
        struct Aligned(CONTEXT);
        let period = std::time::Duration::from_millis(period_ms());
        let own = crate::callers::own();
        let (from, p4, p5, to) = (PLACE[1].load(Relaxed), PARTS[0].load(Relaxed), PARTS[1].load(Relaxed), PLACE[2].load(Relaxed));
        let mut open: HashMap<u32, usize> = HashMap::new();
        let mut ids: Vec<u32> = Vec::new();
        let mut listed = std::time::Instant::now() - std::time::Duration::from_secs(10);
        let mut found: Vec<(usize, u8, bool)> = Vec::new();
        loop {
            let began = std::time::Instant::now();
            if listed.elapsed() > std::time::Duration::from_millis(500) {
                ids = threads();
                listed = std::time::Instant::now();
                // Handles of threads that ended are let go.
                open.retain(|id, handle| {
                    let stays = ids.contains(id);
                    if !stays && *handle != 0 {
                        // SAFETY: opened below.
                        unsafe { CloseHandle(*handle as *mut _) };
                    }
                    stays
                });
            }
            found.clear();
            let mut looks = [0u64; 5];
            for &id in &ids {
                let thread = *open.entry(id).or_insert_with(|| {
                    // SAFETY: a thread of our own process.
                    unsafe { OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT, 0, id) as usize }
                });
                if thread == 0 {
                    continue;
                }
                // SAFETY: zeroed is a valid CONTEXT; the thread is another
                // one of this process and runs on before anything here
                // allocates or locks.
                let (known, context) = unsafe {
                    let mut context = Aligned(std::mem::zeroed());
                    context.0.ContextFlags = CONTEXT_CONTROL_AMD64 | CONTEXT_INTEGER_AMD64;
                    if SuspendThread(thread as *mut _) == u32::MAX {
                        continue;
                    }
                    let known = GetThreadContext(thread as *mut _, &mut context.0) != 0;
                    ResumeThread(thread as *mut _);
                    (known, context)
                };
                if !known {
                    continue;
                }
                let c = &context.0;
                let at = c.Rip as usize;
                let title = crate::callers::in_title(at).is_some();
                let ours = at >= own.0 && at < own.1;
                looks[0] += 1;
                looks[1] += u64::from(title);
                looks[2] += u64::from(ours);
                if !(title || ours) {
                    continue;
                }
                let registers = [c.Rax, c.Rcx, c.Rdx, c.Rbx, c.Rbp, c.Rsi, c.Rdi, c.R8, c.R9, c.R10, c.R11, c.R12, c.R13, c.R14, c.R15];
                let Some(&named) = registers.iter().find(|&&r| (r as usize) >= from && (r as usize) < to) else {
                    continue;
                };
                looks[3 + usize::from(ours)] += 1;
                let part = if (named as usize) < p4 {
                    0
                } else if (named as usize) < p5 {
                    1
                } else {
                    2
                };
                found.push((at, part, ours));
            }
            {
                let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
                let seen = seen.get_or_insert_with(Seen::default);
                for (k, v) in looks.iter().enumerate() {
                    seen.looks[k] += v;
                }
                for &(at, part, _) in &found {
                    *seen.sites.entry((at, part)).or_default() += 1;
                }
                seen.passes[0] += 1;
                seen.passes[1] += began.elapsed().as_nanos() as u64;
                seen.passes[2] = ids.len() as u64;
            }
            std::thread::sleep(period.saturating_sub(began.elapsed()));
        }
    }

    /// The places since the start, the most looked-at first: every 30 s.
    pub(super) fn log() {
        if period_ms() == 0 || !STARTED.load(Relaxed) {
            return;
        }
        static LAST: AtomicU64 = AtomicU64::new(0);
        let now = crate::host::coarse_ms();
        let last = LAST.load(Relaxed);
        if now < last + 30_000 || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
            return;
        }
        let (mut sites, looks, passes): (Vec<((usize, u8), u32)>, [u64; 5], [u64; 3]) = {
            let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
            let Some(seen) = seen.as_ref() else { return };
            (seen.sites.iter().map(|(k, v)| (*k, *v)).collect(), seen.looks, seen.passes)
        };
        if passes[0] == 0 {
            return;
        }
        sites.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        // By function of ours and by 256 bytes of the title's code as well:
        // a loop's loads lie at several instructions.
        const PARTS: [&str; 3] = ["pool", "P4", "P5"];
        let seconds = now.saturating_sub(MADE.load(Relaxed)) as f64 / 1000.0;
        let ms_a_look = period_ms() as f64;
        let named: Vec<String> = sites
            .iter()
            .take(48)
            .map(|&((at, part), n)| {
                let name = match crate::callers::in_title(at) {
                    Some(offset) => format!("title+{offset:#x}"),
                    None => crate::timeline::name_of(at),
                };
                format!("{name} [{}] {n} ({:.2} ms/s)", PARTS[part as usize], n as f64 * ms_a_look / seconds.max(1e-9))
            })
            .collect();
        let by_part = [0u8, 1, 2].map(|p| sites.iter().filter(|s| s.0.1 == p).map(|s| u64::from(s.1)).sum::<u64>());
        // Every place, for `tools/bench/ownbuf/sampler.py` (which adds up
        // the title's by routine): beside the captured frames, written anew
        // each time. A place of the runtime's seen once is not named (the
        // symbol library is slow).
        if let Some(folder) = std::env::var_os("VICTORY_CAPTURE") {
            use std::fmt::Write;
            let mut text = format!("# seconds\t{seconds:.1}\n# ms a look\t{ms_a_look}\n# passes\t{}\n# looks\t{}\t{}\t{}\t{}\t{}\n", passes[0], looks[0], looks[1], looks[2], looks[3], looks[4]);
            for &((at, part), n) in &sites {
                let _ = match crate::callers::in_title(at) {
                    Some(offset) => writeln!(text, "title\t{offset:#x}\t\t{}\t{n}", PARTS[part as usize]),
                    None => writeln!(text, "ours\t{at:#x}\t{}\t{}\t{n}", if n > 1 { crate::timeline::name_of(at) } else { String::new() }, PARTS[part as usize]),
                };
            }
            let _ = std::fs::write(std::path::Path::new(&folder).join("redirect-sites.tsv"), text);
        }
        tracing::info!(
            "own buffer redirect, the sampler since the reservation was moved ({seconds:.0} s, {} passes over {} threads, {:.2} ms a pass, one look stands for {ms_a_look} ms of its thread): \
             {} looks, {} in the title's code and {} in the runtime's; with a register in B's mapping: {} in the title's code, {} in the runtime's \
             (pool {}, P4 {}, P5 {}); {} places; the first {}: {}",
            passes[0],
            passes[2],
            passes[1] as f64 / 1e6 / passes[0] as f64,
            looks[0],
            looks[1],
            looks[2],
            looks[3],
            looks[4],
            by_part[0],
            by_part[1],
            by_part[2],
            sites.len(),
            named.len(),
            named.join("; ")
        );
    }
}

#[cfg(not(all(windows, feature = "diagnostics")))]
mod sampler {
    pub(super) fn start() {}
    pub(super) fn log() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_one_of_two_words() {
        assert_eq!(mode_of(""), 0);
        assert_eq!(mode_of("0"), 0);
        assert_eq!(mode_of(" 1 "), 1);
        assert_eq!(mode_of("high"), 2);
        assert_eq!(mode_of("HIGH"), 2);
        assert_eq!(mode_of("2"), 0);
    }

    #[test]
    fn the_sizes_are_five_parts_of_whole_pages() {
        let k = K64;
        assert!(sizes_plausible([k, 2 * k, 432 * k, 100 * k, 2000 * k]));
        assert!(!sizes_plausible([0, k, k, k, k]), "a part of nothing");
        assert!(!sizes_plausible([k, k + 4096, k, k, k]), "not whole 64 KiB pages");
        assert!(!sizes_plausible([1 << 30, k, k, k, k]), "more than 1 GiB together");
        assert!(!sizes_plausible([usize::MAX & !(k - 1), k, k, k, k]), "the sum overflows");
    }

    /// Nothing is moved: no address is in a mapping, and a range is watched
    /// whole.
    #[test]
    fn without_the_reservation_nothing_is_in_a_mapping() {
        assert!(!redirected());
        assert!(!in_mapping(0x1eb_69ef_0000));
        assert_eq!(low_end(), 0);
        assert_eq!(watched_len(0x1000_0000, 0x260_0000), 0x260_0000);
        assert!(bus_begin(0x1eb_69ef_0000).is_none());
    }

    /// A placeholder can be put directly below a reservation of ours, and not
    /// below one whose bytes below are taken.
    #[test]
    fn the_bytes_below_are_reserved_only_if_free() {
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc, VirtualFree};
        let (low, len) = (11 * 16 * K64, 64 * K64);
        // SAFETY: reservations of ours, freed below.
        unsafe {
            // A stretch for both; its upper part stands for a mapping.
            let whole = VirtualAlloc(std::ptr::null(), low + len, MEM_RESERVE, PAGE_NOACCESS) as usize;
            assert_ne!(whole, 0);
            VirtualFree(whole as *mut _, 0, MEM_RELEASE);
            let m = VirtualAlloc((whole + low) as *const _, len, MEM_RESERVE, PAGE_NOACCESS) as usize;
            assert_eq!(m, whole + low, "the upper part again");
            assert!(below(m, low), "free below: reserved");
            assert!(!below(m, low), "taken now: refused");
            release(m - low);
            // Not on 64 KiB: refused.
            assert!(!below(m + 4096, low));
            VirtualFree(m as *mut _, 0, MEM_RELEASE);
        }
    }

    /// A measurement on this PC's card, not a test (ignored; run with
    /// `--ignored --nocapture`): `B` of the title's size in card memory the
    /// processor maps with the first two parts' bytes directly below its
    /// mapping ([`place`]), three times: where it lands, in how many tries,
    /// what the system says the mapping is, and what the title's calls would
    /// do to it if they reached it (they do not: `xmem` answers them).
    #[test]
    #[ignore]
    fn the_mapping_gets_its_low_part_below_it() {
        use windows_sys::Win32::System::Memory::{
            MEM_PRESERVE_PLACEHOLDER, MEM_RELEASE, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_READONLY, PAGE_READWRITE, VirtualFree, VirtualProtect, VirtualQuery,
        };
        let Some(host) = crate::host::host() else {
            println!("no host device");
            return;
        };
        if !host.mapped_card_memory() {
            println!("no card memory the processor maps on this system");
            return;
        }
        // The sizes of run `ownbuf-20-candidate-whole`'s buffer (measured):
        // 11 MiB below the pool, 182,452,224 bytes from the pool on.
        const LOW: usize = 11 << 20;
        const LEN: u64 = 182_452_224;
        let query = |at: usize| {
            // SAFETY: plain data the query fills in.
            let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: a query of our own address space.
            let n = unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
            (n != 0).then_some(info)
        };
        let mut held = Vec::new();
        for round in 0..3 {
            let began = std::time::Instant::now();
            let Some((made, tries)) = place(&host.device, LOW, LEN) else {
                println!("round {round}: no mapping with {LOW:#x} free bytes below it in {TRIES} tries");
                continue;
            };
            let m = made.mapped;
            println!("round {round}: B mapped at {m:#x} with a placeholder at {:#x}+{LOW:#x} directly below, {tries} tries, {:.1} ms", m - LOW, began.elapsed().as_secs_f64() * 1000.0);
            for (what, at) in [("the mapping's first page", m), ("its last page", m + LEN as usize - 4096), ("the placeholder below", m - LOW), ("the page before the placeholder", m - LOW - 4096)] {
                match query(at) {
                    Some(i) => println!(
                        "  {what} {at:#x}: allocation base {:#x}, region {:#x}+{:#x}, state {:#x}, protection {:#x}, type {:#x}",
                        i.AllocationBase as usize, i.BaseAddress as usize, i.RegionSize, i.State, i.Protect, i.Type
                    ),
                    None => println!("  {what} {at:#x}: no answer"),
                }
            }
            // SAFETY: the mapping of a live buffer, and a placeholder of
            // ours; what each call answers is what is asked.
            unsafe {
                // What the processor writes at both ends of the mapping it
                // reads back.
                let (first, last) = (m as *mut u64, (m + LEN as usize - 8) as *mut u64);
                first.write_volatile(0x1122_3344_5566_7788);
                last.write_volatile(0x8877_6655_4433_2211);
                println!("  written and read back at both ends: {}", first.read_volatile() == 0x1122_3344_5566_7788 && last.read_volatile() == 0x8877_6655_4433_2211);
                let mut old = 0u32;
                let read_only = VirtualProtect(m as *const _, 65536, PAGE_READONLY, &mut old);
                let error = std::io::Error::last_os_error();
                println!("  VirtualProtect(the mapping's first 64 KiB, read-only): {read_only} (old {old:#x}; error if 0: {error})");
                if read_only != 0 {
                    VirtualProtect(m as *const _, 65536, PAGE_READWRITE, &mut old);
                }
                let guard = VirtualProtect(m as *const _, 4096, PAGE_READWRITE | PAGE_GUARD, &mut old);
                let error = std::io::Error::last_os_error();
                println!("  VirtualProtect(its first page, guard): {guard} (error if 0: {error})");
                if guard != 0 {
                    VirtualProtect(m as *const _, 4096, PAGE_READWRITE, &mut old);
                }
                // The title's two splits of what lies below (the sizes are
                // stand-ins: 1 MiB and the rest).
                let first_part = 1usize << 20;
                let split = VirtualFree((m - LOW) as *mut _, first_part, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER);
                let second = VirtualFree((m - LOW + first_part) as *mut _, LOW - first_part, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER);
                let error = std::io::Error::last_os_error();
                println!("  the placeholder split at 1 MiB: {split}; the rest cut off again (it is whole): {second} (error if 0: {error})");
                // The next round's mapping lands elsewhere while this stands.
                held.push((made, m - LOW, first_part));
            }
        }
        for (made, low, first_part) in held {
            // SAFETY: the two placeholders made above.
            unsafe {
                VirtualFree(low as *mut _, 0, MEM_RELEASE);
                VirtualFree((low + first_part) as *mut _, 0, MEM_RELEASE);
            }
            drop(made);
        }
    }
}
