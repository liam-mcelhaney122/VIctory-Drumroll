//! A table's constant buffer bound where the title wrote it (`VICTORY_CONSTANTS_IN_PLACE=1`; off
//! by default; acts only with the redirect, `VICTORY_OWN_BUFFER_REDIRECT=1`), and a copy only as
//! long as the program reads (`VICTORY_CONSTANTS_READ_LENGTH=1`; off by default).
//!
//! Under the redirect (`crate::ownbuf`, `re_notes/ownbuffer.md` 27) the title's graphics
//! reservation lies on the mapping of a buffer of ours in card memory, `B`: a byte the title's
//! processor stores there is in card memory, at `B`'s card address plus the byte's offset. The
//! title's frame allocator lies there. So a constant buffer a draw's table names in that memory
//! needs no copy and no fill: the root view is bound at the card address of its first byte
//! ([`decide`]), and nothing is kept for it (`B` stands for good).
//!
//! Which view can name it. A root view is an address on the card; the debug layer validates of
//! it (Direct3D 12 documentation, "Indirect Drawing", of the addresses of root views; found by a
//! search of learn.microsoft.com on 2026-11-28, the page not read in full here): a constant
//! buffer view's "must be a multiple of 256 bytes", a raw view's "a multiple of 4 bytes", a
//! structured view's a multiple of its stride. `D3D12_CONSTANT_BUFFER_DATA_PLACEMENT_ALIGNMENT`
//! is 256 in this PC's `d3d12.h` (read). The title's constants lie on 16 bytes
//! (run 23: 115 of 1,203 pool constants a frame on 256, none off 16). So only a translation that
//! reads a table's constant buffer as raw bytes can be bound in place:
//! `VICTORY_ROOT_CONSTANTS=2`, or the fixed layouts' `VICTORY_TITLE_ROOTS_CBV=1`; the two are one
//! lowering (`victory_shader::emit::table_constants_form` 2) and one bind
//! (`crate::draw::State::table_constant`), so the switch serves both. With form 1 nothing can be
//! bound in place, and the line says so (`the translation's form`).
//!
//! What it costs on the card (measured, `re_notes/rootlayout.md` 13.5 and `re_notes/rootcb.md` 7):
//! a raw read is not folded as a constant buffer's is (32 reads of one place 3.3-3.6 ms against
//! 0.72 ms for 268 million threads); by the replay of one frame form 2 costs the card what the
//! heap's constant buffers cost and form 1 about 1 ms a frame less.
//!
//! The copies that stay. Run 23 has at least 94 % of the copied bytes outside the reservation
//! (`re_notes/rootlayout.md` 15.3). A copy was as long as the title's view says the buffer is;
//! a program reads at most `TableCbv::bytes` of a buffer it reads at offsets its code names.
//! `VICTORY_CONSTANTS_READ_LENGTH=1` makes the copy that long and no longer ([`copy_length`]):
//! never longer than the title's view; a buffer read at an offset the program computes keeps
//! the view's length and is counted apart. The switch may change while the title runs: a copy
//! of either length holds every byte its program reads, and the list's own key of a copy
//! holds the length.
//!
//! What stays a copy is counted by where its bytes lie ([`Region`]) and why ([`Why`]), by the
//! kind of bind ([`Kind`]), with the copies made, their bytes, and how many of those bytes the
//! programs read at most: the line `constants in place per frame`. Every 32nd line the largest
//! places of the four largest regions are written out with the title buffer object that holds
//! them (how the title made it: `crate::port_classes::way_at`) or the allocation they lie in:
//! `constants left as copies, the largest places`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// `B` as far as a bind needs it: the title memory it is (the pool's start, where the fourth
/// and the fifth placeholder begin, the end) and the card's address of the first byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Buffer {
    pub(crate) start: u64,
    pub(crate) p4: u64,
    pub(crate) p5: u64,
    pub(crate) end: u64,
    pub(crate) gpu: u64,
}

/// Where a constant buffer's bytes lie. The classes are the owned buffer's account's
/// (`ownbuf/account.rs` of `fast/ownbuffer`: what the general heaps and the transient pool are
/// is told there, not read here), with the title's image and the threads' stacks taken out of
/// "below 4 GiB" and "elsewhere".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Region {
    /// `B`: the pool of the frame allocator's blocks.
    Pool = 0,
    /// `B`: the fourth placeholder.
    Fourth = 1,
    /// `B`: the fifth placeholder.
    Fifth = 2,
    /// The reservation's first two parts: ordinary memory ahead of the mapping.
    Low = 3,
    /// The tiled heap's processor side (`crate::ownres::side_of`: known only while owned
    /// resources work).
    TilesProcessor = 4,
    /// The tiled heap's card side: loaded chunks lie there (told, `re_notes/ownbuffer.md` 32).
    TilesCard = 5,
    /// The title's image: its own data.
    Image = 6,
    /// A thread's stack (between its limit and its base when the stacks were last looked at).
    Stack = 7,
    /// `0x9........`, the general heaps (told).
    Heaps9 = 8,
    /// `0xa........`, the transient pool (told).
    PoolA = 9,
    /// Below 4 GiB and none of the above.
    Below4G = 10,
    /// Anything else.
    Elsewhere = 11,
    /// The buffer of ours the title's constants tables are made over (`crate::consttable`):
    /// card memory the processor maps. A copy out of it is a view that module refused.
    Table = 12,
}

const REGIONS: usize = 13;
const REGION_NAMES: [&str; REGIONS] = [
    "res-pool",
    "res-p4",
    "res-p5",
    "res-low",
    "tiled-cpu",
    "tiled-card",
    "image",
    "stack",
    "heaps-9",
    "pool-a",
    "below-4g",
    "elsewhere",
    "own-table",
];

/// What is known of an address besides `B`: the side of the tiled heap (1 the processor's,
/// 2 the card's, 0 neither or not known), whether it lies in the reservation's first two
/// parts, in the title's image, in a thread's stack, in the buffer of ours the constants
/// tables are made over.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Lies {
    pub(crate) side: u8,
    pub(crate) low: bool,
    pub(crate) image: bool,
    pub(crate) stack: bool,
    pub(crate) table: bool,
}

/// Where the byte at `address` lies: in `b` by its part; else as `lies` says; else by its
/// address.
pub(crate) fn region(b: Option<&Buffer>, lies: Lies, address: u64) -> Region {
    if let Some(b) = b
        && address >= b.start
        && address < b.end
    {
        return if address >= b.p5 {
            Region::Fifth
        } else if address >= b.p4 {
            Region::Fourth
        } else {
            Region::Pool
        };
    }
    if lies.table {
        return Region::Table;
    }
    if lies.low {
        return Region::Low;
    }
    match lies.side {
        1 => return Region::TilesProcessor,
        2 => return Region::TilesCard,
        _ => {}
    }
    if lies.image {
        return Region::Image;
    }
    if lies.stack {
        return Region::Stack;
    }
    if address < 1 << 32 {
        return Region::Below4G;
    }
    match address >> 32 {
        9 => Region::Heaps9,
        0xa => Region::PoolA,
        _ => Region::Elsewhere,
    }
}

/// Whether `address` lies in one of `stacks` (`[limit, base)` each, sorted by limit, apart).
pub(crate) fn in_stacks(stacks: &[(u64, u64)], address: u64) -> bool {
    let after = stacks.partition_point(|&(limit, _)| limit <= address);
    after > 0 && address < stacks[after - 1].1
}

/// The kind of bind a copy is made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Kind {
    /// A root view: the program reads at offsets its code names.
    Root = 0,
    /// A slot of the table of views, read at offsets the code names (it found no room as a
    /// root view).
    Table = 1,
    /// A slot of the table of views, also read at an offset the program computes: nothing
    /// bounds what it reads but the view.
    Computed = 2,
}

const KINDS: usize = 3;
const KIND_NAMES: [&str; KINDS] = ["root", "table", "computed"];

/// Why a constant buffer is not bound in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Why {
    /// No constant buffer in the table there: the copy is zeros.
    Empty = 0,
    /// The translation reads it through a constant buffer view (form 1), whose address must
    /// lie on 256 bytes.
    Form = 1,
    /// Its bytes do not lie wholly in `B` (or there is no `B`).
    Elsewhere = 2,
    /// The program reads further than the title's view says the buffer is long: the copy has
    /// zeros there, the memory behind the title's bytes has not.
    Past = 3,
    /// In `B`, at a card address off 4 bytes.
    Off4 = 4,
}

const WHYS: usize = 5;
/// The name of the reason at `why`'s place.
pub(crate) fn why_name(why: usize) -> &'static str {
    WHY_NAMES[why]
}

const WHY_NAMES: [&str; WHYS] = ["no constant buffer there", "the translation's form (a constant buffer view: 256 bytes)", "elsewhere", "read past the title's view", "off 4 bytes"];

/// Where a root view of a table's constant buffer is bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// At this address of the card's: the title's own bytes in `B`. Nothing is copied, no fill
    /// is queued, nothing is kept.
    Card(u64),
    /// At a copy made for the list, as before.
    Copy(Why),
}

/// Where the root view of the `size` bytes of title memory at `address` (the title's view of a
/// constant buffer), of which the program reads `reads`, is bound: in `b` at the card address
/// of its first byte if the translation reads raw bytes (`raw`), all of the view lies in `b`,
/// the program stays inside the view and the address is on 4 bytes.
pub(crate) fn decide(b: Option<&Buffer>, address: u64, size: u32, reads: u32, raw: bool) -> Place {
    if size == 0 {
        return Place::Copy(Why::Empty);
    }
    if !raw {
        return Place::Copy(Why::Form);
    }
    let Some(at) = b.and_then(|b| crate::rootlayout::within((b.start, b.end - b.start, b.gpu), address, u64::from(size))) else {
        return Place::Copy(Why::Elsewhere);
    };
    if reads > size {
        return Place::Copy(Why::Past);
    }
    if !at.is_multiple_of(4) {
        return Place::Copy(Why::Off4);
    }
    Place::Card(at)
}

/// The bytes of title memory a copy takes of a constant buffer whose title view is `size`
/// bytes and of which the program reads `reads` at most: all of the view as before; with
/// `short` (`VICTORY_CONSTANTS_READ_LENGTH`) no more than the program reads, if its reads are
/// `bounded` (all at offsets its code names) and the bound is not nothing. Never more than the
/// view: past it the copy holds zeros, as before.
pub(crate) fn copy_length(size: u32, reads: u32, bounded: bool, short: bool) -> u32 {
    if short && bounded && reads != 0 { size.min(reads) } else { size }
}

/// `VICTORY_CONSTANTS_READ_LENGTH=1` (with `VICTORY_AB` on and off while the title runs).
pub(crate) fn read_length() -> bool {
    crate::opted!("VICTORY_CONSTANTS_READ_LENGTH")
}

/// `B`, once it is made (asked for once; `B` stands for good). `address`, `size`: what is
/// being bound, which lets the owned buffer make `B` if it has not yet.
pub(crate) fn buffer(address: u64, size: u64) -> Option<&'static Buffer> {
    static B: OnceLock<Buffer> = OnceLock::new();
    if let Some(b) = B.get() {
        return Some(b);
    }
    if !crate::ownbuf::on() {
        return None;
    }
    let extent = match crate::ownbuf::extent() {
        Some(extent) => extent,
        None => {
            crate::ownbuf::lookup(address, size)?;
            crate::ownbuf::extent()?
        }
    };
    let copy = crate::ownbuf::lookup(extent.start, 1)?;
    Some(B.get_or_init(|| {
        let b = Buffer { start: extent.start, p4: extent.p4, p5: extent.p5, end: extent.end, gpu: copy.gpu(extent.start) };
        tracing::info!(
            start = format_args!("{:#x}", b.start),
            bytes = b.end - b.start,
            redirected = crate::ownbuf::redirected(),
            "constant buffers of tables: the owned buffer is there; a raw root view of bytes in it can be bound in it (VICTORY_CONSTANTS_IN_PLACE with the redirect, VICTORY_TITLE_ROOTS_CBV_OWN without)"
        );
        b
    }))
}

/// `B` itself and the offset in it of the `size` bytes at `address`, for a view written into
/// a slot (the table of views, `crate::draw::State::table_constants_rest`); `None` as
/// [`decide`] says, or without the switch.
pub(crate) fn slot_source(address: u64, size: u32, reads: u32, raw: bool) -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Resource, u64)> {
    if !on() {
        return None;
    }
    let b = buffer(address, u64::from(size))?;
    let Place::Card(_) = decide(Some(b), address, size, reads, raw) else {
        return None;
    };
    // (`HostHeap::raw_at` asks for an offset on 16 bytes: its own rule, taken as it stands.
    // The title's constants lie on 16 bytes.)
    let offset = address - b.start;
    if !offset.is_multiple_of(16) {
        return None;
    }
    let copy = crate::ownbuf::lookup(address, u64::from(size))?;
    Some((copy.buffer.clone(), offset))
}

/// Whether a switch of this module was asked for (`VICTORY_CONSTANTS_IN_PLACE` or
/// `VICTORY_CONSTANTS_READ_LENGTH`, or `VICTORY_AB` naming one): the counts run, whatever else
/// is missing. Says once what is missing.
pub(crate) fn asked() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| {
        let ab = std::env::var("VICTORY_AB").unwrap_or_default();
        let named = |switch: &str| ab.split([',', '+']).any(|s| s.trim() == switch);
        let place = crate::switch::on("VICTORY_CONSTANTS_IN_PLACE") || named("VICTORY_CONSTANTS_IN_PLACE");
        let short = crate::switch::on("VICTORY_CONSTANTS_READ_LENGTH") || named("VICTORY_CONSTANTS_READ_LENGTH");
        if place {
            let raw = victory_shader::emit::table_constants_raw() || crate::rootlayout::table_views();
            if !crate::ownbuf::redirect_mapped() {
                tracing::warn!(
                    "VICTORY_CONSTANTS_IN_PLACE needs VICTORY_OWN_BUFFER_REDIRECT=1 (the title's reservation on the mapping of a buffer of ours): nothing is bound in place; the counts by region run"
                );
            } else if !raw {
                tracing::warn!(
                    "VICTORY_CONSTANTS_IN_PLACE needs a translation that reads tables' constant buffers as raw bytes (VICTORY_ROOT_CONSTANTS=2, or VICTORY_TITLE_ROOTS=1 with VICTORY_TITLE_ROOTS_CBV=1): a constant buffer view's address must lie on 256 bytes and the title's lie on 16; nothing is bound in place; the counts by region run"
                );
            } else {
                tracing::warn!(
                    "constants in place (VICTORY_CONSTANTS_IN_PLACE): a table's constant buffer whose bytes lie in the title's graphics buffer on the card's mapping is bound at the card address of its first byte; nothing is copied or filled for it"
                );
            }
        }
        if short {
            tracing::warn!(
                "constants' copies by what is read (VICTORY_CONSTANTS_READ_LENGTH): a copy of a table's constant buffer takes no more bytes than its program reads at offsets its code names, and never more than the title's view; one read at a computed offset keeps the view's length"
            );
        }
        place || short
    })
}

/// Whether binds go in place now: the switch (with `VICTORY_AB` on and off while the title
/// runs), and the title's buffer on `B`'s mapping.
pub(crate) fn on() -> bool {
    asked() && crate::opted!("VICTORY_CONSTANTS_IN_PLACE") && crate::ownbuf::redirected()
}

// ---- The threads' stacks ----------------------------------------------------------------------

/// The stacks of the process's threads as last looked at (`[limit, base)`, sorted), and how
/// often they were looked at.
static STACKS: RwLock<Option<Arc<Vec<(u64, u64)>>>> = RwLock::new(None);
static STACKS_LOOKED: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// This thread's hold of [`STACKS`], and the look it is of.
    static MY_STACKS: RefCell<(u64, Option<Arc<Vec<(u64, u64)>>>)> = const { RefCell::new((0, None)) };
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationThread(thread: *mut std::ffi::c_void, class: i32, out: *mut std::ffi::c_void, len: u32, returned: *mut u32) -> i32;
}

/// The stacks of the process's threads, each from its limit (the lowest address in use) to
/// its base, as the thread's `NT_TIB` says (`StackBase` at 8, `StackLimit` at 16: `winnt.h`).
/// A thread that ended meanwhile is left out.
fn look_at_stacks() -> Vec<(u64, u64)> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next};
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, OpenThread, THREAD_QUERY_INFORMATION};
    /// `ThreadBasicInformation`: exit status, the thread's block, ids, affinity, priorities.
    const BASIC: i32 = 0;
    let mut stacks = Vec::new();
    if !crate::safecopy::on() {
        return stacks;
    }
    // SAFETY: a snapshot of our own walked with a sized entry; handles opened here are closed;
    // a thread's block is read through the copy that survives memory that is not there.
    unsafe {
        let own = GetCurrentProcessId();
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return stacks;
        }
        let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
        let mut more = Thread32First(snapshot, &mut entry) != 0;
        while more {
            if entry.th32OwnerProcessID == own {
                let thread = OpenThread(THREAD_QUERY_INFORMATION, 0, entry.th32ThreadID);
                if !thread.is_null() {
                    let mut basic = [0usize; 6];
                    let status = NtQueryInformationThread(thread, BASIC, basic.as_mut_ptr().cast(), 48, std::ptr::null_mut());
                    CloseHandle(thread);
                    let block = basic[1];
                    let mut tib = [0u64; 2];
                    if status >= 0 && block != 0 && crate::safecopy::copy(tib.as_mut_ptr().cast(), (block + 8) as *const u8, 16) {
                        let (base, limit) = (tib[0], tib[1]);
                        if limit != 0 && limit < base && base - limit <= 1 << 32 {
                            stacks.push((limit, base));
                        }
                    }
                }
            }
            more = Thread32Next(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    stacks.sort_unstable();
    stacks
}

fn stacks_looked_at() {
    let stacks = Arc::new(look_at_stacks());
    *STACKS.write().unwrap_or_else(|e| e.into_inner()) = Some(stacks);
    STACKS_LOOKED.fetch_add(1, Relaxed);
}

/// Whether `address` lay in a thread's stack when the stacks were last looked at.
fn in_a_stack(address: u64) -> bool {
    let looked = STACKS_LOOKED.load(Relaxed);
    if looked == 0 {
        return false;
    }
    MY_STACKS.with(|mine| {
        let mut mine = mine.borrow_mut();
        if mine.0 != looked {
            *mine = (looked, STACKS.read().unwrap_or_else(|e| e.into_inner()).clone());
        }
        mine.1.as_deref().is_some_and(|stacks| in_stacks(stacks, address))
    })
}

/// What is known of `address` now.
fn lies(address: u64) -> Lies {
    let at = address as usize;
    Lies {
        side: crate::ownres::side_of(at),
        low: crate::ownbuf::redirect_low().is_some_and(|(start, end)| at >= start && at < end),
        image: crate::callers::in_title(at).is_some(),
        stack: in_a_stack(address),
        table: crate::consttable::holds(address),
    }
}

// ---- Counts ----------------------------------------------------------------------------------

/// A count's place: views bound in place by part (binds, bytes named); copies by region and
/// kind of bind as binds, copies made, bytes copied, bytes of them the programs read at most;
/// reasons.
const IN_PLACE: usize = 0;
const COPIES: usize = IN_PLACE + 3 * 2;
/// The counts of a region and kind.
const EACH: usize = 4;
const REASONS: usize = COPIES + REGIONS * KINDS * EACH;
const COUNTS: usize = REASONS + WHYS;

static COUNTED: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// A place a copy was made of since the samples were last written out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sample {
    pub(crate) region: Region,
    pub(crate) kind: Kind,
    /// The most a program read of it.
    pub(crate) reads: u32,
    /// Copies made, and the bytes they took.
    pub(crate) copies: u32,
    pub(crate) bytes: u64,
}

/// The places (title address, bytes of the title's view) copies were made of.
type Samples = HashMap<(u64, u32), Sample>;

/// The most places a thread holds before it hands them over, and the most held for all.
const SAMPLES_MINE: usize = 512;
const SAMPLES_ALL: usize = 16_384;

static SAMPLED: Mutex<Option<Samples>> = Mutex::new(None);

thread_local! {
    static LOCAL: [Cell<u64>; COUNTS] = const { [const { Cell::new(0) }; COUNTS] };
    static ASKS: Cell<u32> = const { Cell::new(0) };
    static MY_SAMPLES: RefCell<Samples> = RefCell::new(HashMap::new());
}

fn add(at: usize, n: u64) {
    LOCAL.with(|l| l[at].set(l[at].get() + n));
}

/// Adds `more` to `all`; over `most` places, the half that took the fewest bytes goes.
pub(crate) fn merge_samples(all: &mut Samples, more: impl IntoIterator<Item = ((u64, u32), Sample)>, most: usize) {
    for (place, s) in more {
        all.entry(place)
            .and_modify(|have| {
                have.reads = have.reads.max(s.reads);
                have.copies += s.copies;
                have.bytes += s.bytes;
            })
            .or_insert(s);
    }
    if all.len() > most {
        let mut bytes: Vec<u64> = all.values().map(|s| s.bytes).collect();
        let keep = bytes.len() - most / 2;
        let (_, &mut least, _) = bytes.select_nth_unstable(keep);
        all.retain(|_, s| s.bytes >= least);
    }
}

/// Hands a thread's counts and places over every 1,024 binds.
fn bind_counted() {
    let asks = ASKS.get() + 1;
    if asks < 1024 {
        ASKS.set(asks);
        return;
    }
    ASKS.set(0);
    LOCAL.with(|l| {
        for (total, mine) in COUNTED.iter().zip(l) {
            let n = mine.replace(0);
            if n != 0 {
                total.fetch_add(n, Relaxed);
            }
        }
    });
    MY_SAMPLES.with(|mine| {
        let mut mine = mine.borrow_mut();
        if !mine.is_empty() {
            let mut all = SAMPLED.lock().unwrap_or_else(|e| e.into_inner());
            merge_samples(all.get_or_insert_with(HashMap::new), mine.drain(), SAMPLES_ALL);
        }
    });
}

/// A root view (or a slot of the table of views) was bound in `B` at the title's `size` bytes
/// at `address`.
pub(crate) fn bound(address: u64, size: u32) {
    if !asked() {
        return;
    }
    let part = (region(buffer(address, u64::from(size)), Lies::default(), address) as usize).min(2);
    add(IN_PLACE + part * 2, 1);
    add(IN_PLACE + part * 2 + 1, u64::from(size));
    bind_counted();
}

/// A bind of the title's `size` bytes at `address`, of which the program reads `reads`, took
/// a copy (`fresh`: made for this bind, of `copied` bytes of the title's; else one the list
/// had).
pub(crate) fn copied(address: u64, size: u32, reads: u32, raw: bool, kind: Kind, fresh: bool, copied: u32) {
    if !asked() {
        return;
    }
    let b = buffer(address, u64::from(size));
    let why = match decide(b, address, size, reads, raw) {
        Place::Copy(why) => Some(why),
        // (In `B` and bindable, but the switch is off now, or `B` came a moment ago.)
        Place::Card(_) => None,
    };
    if let Some(why) = why {
        add(REASONS + why as usize, 1);
        if why == Why::Empty {
            bind_counted();
            return;
        }
    }
    let region = region(b, lies(address), address);
    // (A view read at an offset the program computes is read whole, for all that is known.)
    let read = if kind == Kind::Computed || reads == 0 { size } else { size.min(reads) };
    let at = COPIES + (region as usize * KINDS + kind as usize) * EACH;
    add(at, 1);
    if fresh {
        add(at + 1, 1);
        add(at + 2, u64::from(copied));
        add(at + 3, u64::from(read));
        MY_SAMPLES.with(|mine| {
            let mut mine = mine.borrow_mut();
            if let Some(have) = mine.get_mut(&(address, size)) {
                have.reads = have.reads.max(read);
                have.copies += 1;
                have.bytes += u64::from(copied);
            } else if mine.len() < SAMPLES_MINE {
                mine.insert((address, size), Sample { region, kind, reads: read, copies: 1, bytes: u64::from(copied) });
            }
        });
    }
    bind_counted();
}

/// The copies' part of the line from the counts `c` (a frame): by region and kind of bind as
/// `binds/copies made/KB copied/KB of them the programs read at most`; kinds and regions
/// without a bind left out.
pub(crate) fn copies_text(c: &[f64]) -> String {
    let mut out = Vec::new();
    for r in 0..REGIONS {
        let at = |kind: usize, k: usize| c[COPIES + (r * KINDS + kind) * EACH + k];
        let kinds: Vec<String> = (0..KINDS)
            .filter(|&kind| at(kind, 0) != 0.0)
            .map(|kind| format!("{} {:.0}/{:.0}/{:.1}/{:.1}", KIND_NAMES[kind], at(kind, 0), at(kind, 1), at(kind, 2) / 1024.0, at(kind, 3) / 1024.0))
            .collect();
        if !kinds.is_empty() {
            out.push(format!("{}: {}", REGION_NAMES[r], kinds.join(", ")));
        }
    }
    if out.is_empty() { "none".to_owned() } else { out.join("; ") }
}

/// The largest places of the `regions` largest regions among `samples`, `places` of each, by
/// the bytes their copies took: per region its number, its places and bytes in all, and the
/// largest places as (address, view's bytes, sample).
pub(crate) fn largest(samples: &Samples, regions: usize, places: usize) -> Vec<(Region, usize, u64, Vec<(u64, u32, Sample)>)> {
    let mut by: HashMap<usize, Vec<(u64, u32, Sample)>> = HashMap::new();
    for (&(address, size), &s) in samples {
        by.entry(s.region as usize).or_default().push((address, size, s));
    }
    let mut all: Vec<(Region, usize, u64, Vec<(u64, u32, Sample)>)> = by
        .into_values()
        .map(|mut of| {
            of.sort_unstable_by_key(|&(address, size, s)| (std::cmp::Reverse(s.bytes), address, size));
            let bytes = of.iter().map(|(_, _, s)| s.bytes).sum();
            let n = of.len();
            of.truncate(places);
            (of[0].2.region, n, bytes, of)
        })
        .collect();
    all.sort_unstable_by_key(|&(region, _, bytes, _)| (std::cmp::Reverse(bytes), region as usize));
    all.truncate(regions);
    all
}

/// What holds `address`, for the samples' line: the title buffer object (how the title made
/// it, its class, where the address lies in it), else the place in the title's image, else
/// the allocation as the system says it.
fn holder(address: u64) -> String {
    #[cfg(feature = "diagnostics")]
    if let Some((made, class, start, len)) = crate::port_classes::way_at(address) {
        return format!("buffer object {start:#x}+{len:#x} ({:#x} into it), class {class}, made {made}", address - start);
    }
    if let Some(offset) = crate::callers::in_title(address as usize) {
        return format!("title+{offset:#x}");
    }
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    // SAFETY: plain data the query fills in, about an address of this process.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: as above; nothing is read at the address.
    if unsafe { VirtualQuery(address as *const std::ffi::c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
        return "no buffer object; the system knows no memory there".to_owned();
    }
    format!(
        "no buffer object; allocation {:#x} ({:#x} into it), this part {:#x}+{:#x}, type {:#x}, protection {:#x}",
        info.AllocationBase as usize,
        address as usize - info.AllocationBase as usize,
        info.BaseAddress as usize,
        info.RegionSize,
        info.Type,
        info.Protect
    )
}

/// The lines since the start, for what is done every so many.
static LINES: AtomicU64 = AtomicU64::new(0);
/// The samples are written out every so many lines; the stacks looked at.
const SAMPLES_EVERY: u64 = 32;
const STACKS_EVERY: u64 = 8;

/// With the frame lines: constants in place over `frames`.
pub(crate) fn line(frames: f64) {
    // (The constants tables' own line, with its own switch.)
    crate::consttable::line(frames);
    if !asked() {
        return;
    }
    let lines = LINES.fetch_add(1, Relaxed);
    if lines % STACKS_EVERY == 0 {
        stacks_looked_at();
    }
    let c: Vec<f64> = COUNTED.iter().map(|t| t.swap(0, Relaxed) as f64 / frames.max(1e-9)).collect();
    let part = |p: usize, k: usize| c[IN_PLACE + p * 2 + k];
    let binds: f64 = (0..3).map(|p| part(p, 0)).sum();
    let named: f64 = (0..3).map(|p| part(p, 1)).sum();
    let copies = |k: usize| -> f64 { (0..REGIONS * KINDS).map(|i| c[COPIES + i * EACH + k]).sum() };
    let reasons: Vec<String> = (0..WHYS).filter(|&w| c[REASONS + w] != 0.0).map(|w| format!("{} {:.0}", WHY_NAMES[w], c[REASONS + w])).collect();
    tracing::info!(
        "constants in place per frame (VICTORY_CONSTANTS_IN_PLACE now {}, VICTORY_CONSTANTS_READ_LENGTH now {}): {:.0} views bound in the buffer where the title wrote them ({:.0} in the pool, \
         {:.0} in the fourth placeholder, {:.0} in the fifth; {:.1} KB named, none copied, no fill); left as copies: {:.0} binds, {:.0} copies made, {:.1} KB copied, {:.1} KB of them read by \
         the programs at most; by where the bytes lie (binds/copies made/KB copied/KB read at most): [{}]; why not in place: [{}]",
        if on() { "on" } else if crate::ownbuf::redirected() { "off" } else { "off: no redirect" },
        if read_length() { "on" } else { "off" },
        binds,
        part(0, 0),
        part(1, 0),
        part(2, 0),
        named / 1024.0,
        copies(0),
        copies(1),
        copies(2) / 1024.0,
        copies(3) / 1024.0,
        copies_text(&c),
        reasons.join(", "),
    );
    if lines % SAMPLES_EVERY != SAMPLES_EVERY - 1 {
        return;
    }
    let Some(samples) = SAMPLED.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    for (region, places, bytes, of) in largest(&samples, 4, 8) {
        let text: Vec<String> = of
            .iter()
            .map(|&(address, size, s)| {
                format!(
                    "{address:#x}+{size:#x} ({}, read {:#x} at most, {} copies, {:.1} KB): {}",
                    KIND_NAMES[s.kind as usize],
                    s.reads,
                    s.copies,
                    s.bytes as f64 / 1024.0,
                    holder(address)
                )
            })
            .collect();
        tracing::info!(
            "constants left as copies, the largest places since the last such line: {}: {} places, {:.1} KB copied in all; [{}]",
            REGION_NAMES[region as usize],
            places,
            bytes as f64 / 1024.0,
            text.join(" | "),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A buffer as the redirect gives it: above 4 GiB, the pool, then the two placeholders.
    fn b() -> Buffer {
        Buffer { start: 0x169_cf04_0000, p4: 0x169_d0b4_0000, p5: 0x169_d2b4_0000, end: 0x169_d9e4_0000, gpu: 0x7_1000_0000 }
    }

    /// The switch's rule: a constant buffer in the redirected buffer is bound at the card
    /// address of its first byte (the decision is the whole of the in-place path: the caller
    /// returns that address before any copy or fill is asked for); anything else is a copy,
    /// with its reason.
    #[test]
    fn a_constant_buffer_in_the_buffer_is_bound_at_the_card_address_of_its_first_byte() {
        let b = b();
        // In each part, on 16 bytes and not on 256: the card's address of that byte.
        for (address, part) in [(b.start + 0x350, Region::Pool), (b.p4 + 0x1_2350, Region::Fourth), (b.p5 + 0x54a_ee80, Region::Fifth)] {
            assert_eq!(decide(Some(&b), address, 0x120, 0x120, true), Place::Card(b.gpu + (address - b.start)));
            assert_eq!(region(Some(&b), Lies::default(), address), part);
            assert_ne!((b.gpu + (address - b.start)) % 256, 0);
        }
        // The buffer's first and last bytes.
        assert_eq!(decide(Some(&b), b.start, 16, 16, true), Place::Card(b.gpu));
        assert_eq!(decide(Some(&b), b.end - 64, 64, 48, true), Place::Card(b.gpu + (b.end - b.start) - 64));
        // Across its end, across its start, before it: elsewhere.
        assert_eq!(decide(Some(&b), b.end - 64, 80, 16, true), Place::Copy(Why::Elsewhere));
        assert_eq!(decide(Some(&b), b.start - 16, 64, 16, true), Place::Copy(Why::Elsewhere));
        assert_eq!(decide(Some(&b), 0x9123_4560, 64, 64, true), Place::Copy(Why::Elsewhere));
        assert_eq!(decide(Some(&b), u64::MAX - 8, 64, 64, true), Place::Copy(Why::Elsewhere));
        // No buffer (no redirect, or not made yet): elsewhere.
        assert_eq!(decide(None, b.start + 0x350, 0x120, 0x120, true), Place::Copy(Why::Elsewhere));
        // A constant buffer view cannot name it (form 1), wherever it lies.
        assert_eq!(decide(Some(&b), b.start + 0x350, 0x120, 0x120, false), Place::Copy(Why::Form));
        assert_eq!(decide(Some(&b), b.start + 0x400, 0x100, 0x100, false), Place::Copy(Why::Form));
        // The program reads past the title's view: the copy's zeros are wanted.
        assert_eq!(decide(Some(&b), b.start + 0x350, 0x120, 0x130, true), Place::Copy(Why::Past));
        // Off 4 bytes; no constant buffer there.
        assert_eq!(decide(Some(&b), b.start + 0x352, 0x120, 0x120, true), Place::Copy(Why::Off4));
        assert_eq!(decide(Some(&b), 0, 0, 16, true), Place::Copy(Why::Empty));
        assert_eq!(decide(Some(&b), b.start + 0x350, 0, 16, true), Place::Copy(Why::Empty));
    }

    /// `VICTORY_CONSTANTS_READ_LENGTH`: a copy as long as the program reads at most and never
    /// longer than the title's view; all of the view where nothing bounds the reads, where the
    /// bound is nothing, and without the switch.
    #[test]
    fn a_copy_is_as_long_as_the_program_reads_and_never_longer_than_the_view() {
        // A long view of which the program reads little: what it reads.
        assert_eq!(copy_length(0x1_0000, 0x120, true, true), 0x120);
        assert_eq!(copy_length(0x2b00, 0x10, true, true), 0x10);
        // The program reads all of it, or more than there is: the view (zeros follow, as before).
        assert_eq!(copy_length(0x120, 0x120, true, true), 0x120);
        assert_eq!(copy_length(0x100, 0x120, true, true), 0x100);
        assert_eq!(copy_length(1, u32::MAX, true, true), 1);
        // Read at an offset the program computes: the view, whatever its code names.
        assert_eq!(copy_length(0x1_0000, 0x120, false, true), 0x1_0000);
        // A bound of nothing is no bound.
        assert_eq!(copy_length(0x1_0000, 0, true, true), 0x1_0000);
        // No constant buffer there.
        assert_eq!(copy_length(0, 0x120, true, true), 0);
        // Without the switch: the view, in every case.
        for (size, reads, bounded) in [(0x1_0000, 0x120, true), (0x120, 0x120, true), (0x100, 0x120, true), (0x1_0000, 0x120, false), (0, 0x120, true), (0x40, 0, false)] {
            assert_eq!(copy_length(size, reads, bounded, false), size);
            // And with it never more than the view, never more than is read where that is known.
            let short = copy_length(size, reads, bounded, true);
            assert!(short <= size);
            assert!(!(bounded && reads != 0) || short <= reads);
        }
    }

    #[test]
    fn what_is_left_is_told_by_where_its_bytes_lie() {
        let b = b();
        let none = Lies::default();
        assert_eq!(region(Some(&b), none, b.start), Region::Pool);
        assert_eq!(region(Some(&b), none, b.p4 - 1), Region::Pool);
        assert_eq!(region(Some(&b), none, b.p4), Region::Fourth);
        assert_eq!(region(Some(&b), none, b.p5), Region::Fifth);
        assert_eq!(region(Some(&b), none, b.end - 1), Region::Fifth);
        // The buffer comes first, whatever else is said of the address.
        assert_eq!(region(Some(&b), Lies { side: 1, low: true, image: true, stack: true, table: true }, b.start + 16), Region::Pool);
        // The buffer of ours for the constants tables: before everything else that is said.
        assert_eq!(region(Some(&b), Lies { table: true, low: true, image: true, ..none }, 0x1eb_69ef_0000), Region::Table);
        // Outside it: the reservation's first two parts, the tiled heap's sides, the image, a
        // stack, in that order; then the address.
        assert_eq!(region(Some(&b), Lies { low: true, ..none }, b.start - 0x10_0000), Region::Low);
        assert_eq!(region(Some(&b), Lies { side: 1, ..none }, 0x4_2000_0000), Region::TilesProcessor);
        assert_eq!(region(Some(&b), Lies { side: 2, ..none }, 0x9_2000_0000), Region::TilesCard);
        assert_eq!(region(Some(&b), Lies { image: true, stack: true, ..none }, 0x1_4000_1000), Region::Image);
        assert_eq!(region(Some(&b), Lies { stack: true, ..none }, 0x9_1234_5670), Region::Stack);
        assert_eq!(region(Some(&b), none, 0x9_1234_5670), Region::Heaps9);
        assert_eq!(region(Some(&b), none, 0xa_0000_0000), Region::PoolA);
        assert_eq!(region(Some(&b), none, 0x9123_4560), Region::Below4G);
        assert_eq!(region(Some(&b), none, 0xffff_fff0), Region::Below4G);
        assert_eq!(region(Some(&b), none, 0x1_0000_0000), Region::Elsewhere);
        assert_eq!(region(Some(&b), none, b.end), Region::Elsewhere);
        assert_eq!(region(None, none, b.start + 16), Region::Elsewhere, "without the buffer its memory is only an address");
        // Every region has a place of its own in the counts and a name.
        let all = [
            Region::Pool,
            Region::Fourth,
            Region::Fifth,
            Region::Low,
            Region::TilesProcessor,
            Region::TilesCard,
            Region::Image,
            Region::Stack,
            Region::Heaps9,
            Region::PoolA,
            Region::Below4G,
            Region::Elsewhere,
            Region::Table,
        ];
        for (n, r) in all.iter().enumerate() {
            assert_eq!(*r as usize, n);
        }
        assert_eq!(all.len(), REGIONS);
        assert_eq!(REGION_NAMES[Region::Heaps9 as usize], "heaps-9");
        assert_eq!(REGION_NAMES[Region::Elsewhere as usize], "elsewhere");
        assert_eq!(REGION_NAMES[Region::Table as usize], "own-table");
    }

    #[test]
    fn an_address_is_in_a_stack_between_its_limit_and_its_base() {
        let stacks = [(0x1000, 0x3000), (0x8000, 0x9000), (0x20_0000, 0x30_0000)];
        for inside in [0x1000, 0x2fff, 0x8000, 0x8fff, 0x20_0000, 0x2f_ffff] {
            assert!(in_stacks(&stacks, inside), "{inside:#x}");
        }
        for outside in [0, 0xfff, 0x3000, 0x7fff, 0x9000, 0x1f_ffff, 0x30_0000, u64::MAX] {
            assert!(!in_stacks(&stacks, outside), "{outside:#x}");
        }
        assert!(!in_stacks(&[], 0x2000));
    }

    /// The stacks as the system has them hold this thread's own, with a local of it.
    #[test]
    fn this_threads_stack_is_among_the_stacks() {
        if !crate::safecopy::on() {
            eprintln!("copies are not made here; skipped");
            return;
        }
        let here = 0u64;
        let at = std::ptr::from_ref(&here) as u64;
        let stacks = look_at_stacks();
        assert!(!stacks.is_empty());
        assert!(stacks.windows(2).all(|w| w[0].1 <= w[1].0), "apart and sorted: {stacks:x?}");
        assert!(in_stacks(&stacks, at), "{at:#x} in none of {stacks:x?}");
        let (mut low, mut high) = (0usize, 0usize);
        // SAFETY: plain data the call fills in.
        unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadStackLimits(&mut low, &mut high) };
        assert!(stacks.iter().any(|&(limit, base)| base == high as u64 && limit >= low as u64), "this thread's base {high:#x} in {stacks:x?}");
    }

    #[test]
    fn the_line_lists_the_copies_by_region_and_kind() {
        let mut c = vec![0.0; COUNTS];
        assert_eq!(copies_text(&c), "none");
        let at = |r: Region, kind: Kind| COPIES + (r as usize * KINDS + kind as usize) * EACH;
        c[at(Region::Heaps9, Kind::Root)] = 1200.0;
        c[at(Region::Heaps9, Kind::Root) + 1] = 800.0;
        c[at(Region::Heaps9, Kind::Root) + 2] = 8192.0 * 1024.0;
        c[at(Region::Heaps9, Kind::Root) + 3] = 256.5 * 1024.0;
        c[at(Region::Heaps9, Kind::Computed)] = 3.0;
        c[at(Region::Heaps9, Kind::Computed) + 1] = 3.0;
        c[at(Region::Heaps9, Kind::Computed) + 2] = 96.0 * 1024.0;
        c[at(Region::Heaps9, Kind::Computed) + 3] = 96.0 * 1024.0;
        c[at(Region::Fifth, Kind::Table)] = 40.0;
        c[at(Region::Fifth, Kind::Table) + 1] = 40.0;
        c[at(Region::Fifth, Kind::Table) + 2] = 20.0 * 1024.0;
        c[at(Region::Fifth, Kind::Table) + 3] = 20.0 * 1024.0;
        assert_eq!(copies_text(&c), "res-p5: table 40/40/20.0/20.0; heaps-9: root 1200/800/8192.0/256.5, computed 3/3/96.0/96.0");
        assert_eq!(COUNTS, 6 + REGIONS * KINDS * EACH + WHYS);
    }

    #[test]
    fn the_largest_places_of_the_largest_regions_are_written_out() {
        let s = |region, copies, bytes| Sample { region, kind: Kind::Root, reads: 0x40, copies, bytes };
        let mut all = Samples::new();
        merge_samples(&mut all, [((0x9_0000_1000, 0x2b00), s(Region::Heaps9, 1, 0x2b00)), ((0x9_0000_8000, 0x100), s(Region::Heaps9, 1, 0x100))], 16);
        // The same place again adds up; the most read stays.
        merge_samples(&mut all, [((0x9_0000_1000, 0x2b00), Sample { reads: 0x80, ..s(Region::Heaps9, 2, 0x5600) })], 16);
        merge_samples(&mut all, [((0x1_4000_2000, 0x40), s(Region::Image, 5, 0x140)), ((0x7000, 0x10), s(Region::Stack, 1, 0x10))], 16);
        assert_eq!(all[&(0x9_0000_1000, 0x2b00)], Sample { reads: 0x80, ..s(Region::Heaps9, 3, 0x8100) });
        let top = largest(&all, 2, 1);
        assert_eq!(top.len(), 2);
        assert_eq!((top[0].0, top[0].1, top[0].2), (Region::Heaps9, 2, 0x8200));
        assert_eq!(top[0].3, vec![(0x9_0000_1000, 0x2b00, Sample { reads: 0x80, ..s(Region::Heaps9, 3, 0x8100) })]);
        assert_eq!((top[1].0, top[1].1, top[1].2), (Region::Image, 1, 0x140));
        // Over the most that are held, the half that took the fewest bytes goes.
        let mut many = Samples::new();
        merge_samples(&mut many, (0..10u64).map(|n| ((0x1000 * n, 16), s(Region::PoolA, 1, n))), 8);
        assert_eq!(many.len(), 4);
        assert!(many.values().all(|s| s.bytes >= 6));
    }

    /// Without a switch nothing is asked of anyone: no counts, no bind in place, the copy as
    /// long as the view.
    #[test]
    fn without_the_switches_nothing_changes() {
        assert!(!asked());
        assert!(!on());
        assert!(!read_length());
        assert!(slot_source(0x169_cf04_0350, 0x120, 0x120, true).is_none());
        assert_eq!(copy_length(0x1_0000, 0x120, true, read_length()), 0x1_0000);
    }
}
