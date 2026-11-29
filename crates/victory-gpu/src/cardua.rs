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
//!   had no buffer the title locked in this run: the title reads
//!   shader-written memory through its lock (title+0x524dab0 and the lock it
//!   goes through, `re_notes/readers.md` 4), and a way it locked is one it
//!   reads; this holds for every rule below;
//! - and one of three rules ([`Rule`]):
//!   - the maker table of earlier census runs lists the way ([`Makers`]: no
//!     buffer of it locked or read by the processor through whole films,
//!     `VICTORY_CARD_UA_CENSUS`); the buffers made at load and kept come only
//!     this way;
//!   - its buffers lie in memory the title asked for write-combined;
//!   - at least [`after`] buffers of the way have already ended in this run.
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

// The check, the census and the line run from diagnostics paths only.
#![cfg_attr(not(feature = "diagnostics"), allow(dead_code))]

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

/// The pool's size with the heap's switch (`VICTORY_OWN_HEAP`,
/// `crate::ownheap`), when it also takes the buffers only the title's
/// processor writes: `VICTORY_OWN_HEAP_MB` (512; 64 to 4095).
fn heap_pool_bytes() -> u64 {
    static N: OnceLock<u64> = OnceLock::new();
    *N.get_or_init(|| number("VICTORY_OWN_HEAP_MB", 512).clamp(64, 4095) << 20)
}

/// The biggest buffer without unordered access the pool takes with the heap's
/// switch: `VICTORY_OWN_HEAP_MOST` in KiB (16384).
pub(crate) fn heap_most() -> u64 {
    static N: OnceLock<u64> = OnceLock::new();
    *N.get_or_init(|| number("VICTORY_OWN_HEAP_MOST", 16 << 10) << 10)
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

/// Whether the launcher is to put in the buffer creation's and the lock's
/// hooks (`crate::port_classes`, `crate::port_locks`): with the switch, or
/// for a census.
pub fn wanted() -> bool {
    mode() != 0 || census() || crate::ownheap::wanted() || crate::uaheap::wanted()
}

/// Whether the launcher is to patch the allocation and the free.
pub fn patch_wanted() -> bool {
    mode() != 0 || crate::ownheap::wanted() || crate::uaheap::wanted()
}

/// `VICTORY_CARD_UA_CENSUS=1` (diagnostics builds): the census. Nothing is
/// placed by it (with `VICTORY_CARD_UA` unset); every ten seconds the maker
/// table in the cache folder is written anew: what it held at the start
/// plus what this run saw so far. A census run also wants
/// `VICTORY_READ_SITES=written` with windows over the film
/// (`VICTORY_READ_SITES_AT`), so that reads by the title's processor are
/// seen, not only its locks.
pub(crate) fn census() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    cfg!(feature = "diagnostics") && *ON.get_or_init(|| crate::switch::on("VICTORY_CARD_UA_CENSUS"))
}

/// The seconds of film the censuses together must have watched for a maker
/// to be listed: `VICTORY_CARD_UA_CENSUS_SECONDS` (200; the film is about
/// 240).
fn census_seconds() -> u64 {
    static N: OnceLock<u64> = OnceLock::new();
    *N.get_or_init(|| number("VICTORY_CARD_UA_CENSUS_SECONDS", 200))
}

static FOLDER: OnceLock<std::path::PathBuf> = OnceLock::new();

/// Told by the launcher: the cache folder's place for the maker table.
pub fn use_folder(dir: std::path::PathBuf) {
    let _ = FOLDER.set(dir);
}

fn makers_file() -> Option<std::path::PathBuf> {
    FOLDER.get().map(|d| d.join("makers.txt"))
}

/// The title image's TimeDateStamp and SizeOfImage, from its mapped header.
fn identity() -> Option<(u32, u32)> {
    let (base, size) = crate::callers::title()?;
    if size < 0x400 {
        return None;
    }
    // SAFETY: the first page of the mapped image, always readable.
    let header = unsafe { std::slice::from_raw_parts(base as *const u8, 0x400) };
    let word = |at: usize| header.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let pe = word(0x3c)? as usize;
    (header.get(pe..pe + 4)? == b"PE\0\0").then_some(())?;
    Some((word(pe + 8)?, word(pe + 0x18 + 0x38)?))
}

/// The maker table read at the first ask, if there is one of this build.
fn makers() -> Option<&'static Makers> {
    static TABLE: OnceLock<Option<Makers>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let (stamp, image) = identity()?;
            let text = std::fs::read_to_string(makers_file()?).ok()?;
            let m = Makers::parse(&text, stamp, image);
            match &m {
                Some(m) => tracing::warn!(
                    makers = m.rows.len(),
                    listed = m.rows.keys().filter(|w| m.listed(w, census_seconds())).count(),
                    seconds = m.seconds,
                    runs = m.runs,
                    "card UA buffers: the maker table of earlier censuses is read (makers.txt)"
                ),
                None => tracing::warn!("card UA buffers: makers.txt is not of this build, or does not read; nothing is listed"),
            }
            m
        })
        .as_ref()
}

/// The census's start, and the table it began with.
static CENSUS_START: OnceLock<(std::time::Instant, Makers)> = OnceLock::new();

/// The census writes the table: what it began with plus this run so far.
fn census_write() {
    let Some((stamp, image)) = identity() else {
        return;
    };
    let Some(file) = makers_file() else {
        return;
    };
    let (began, start) = CENSUS_START.get_or_init(|| {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        (std::time::Instant::now(), Makers::parse(&text, stamp, image).unwrap_or_else(|| Makers::new(stamp, image)))
    });
    let now = start.with_run(&crate::port_classes::ways_unordered(), began.elapsed().as_secs());
    let next = file.with_extension("next");
    if std::fs::write(&next, now.text()).is_ok() {
        let _ = std::fs::rename(&next, &file);
    }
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
    /// Without unordered access, and the title asks its other allocator for
    /// the memory (not the write-combined heap's): [`decide_written`].
    OtherAllocator = 7,
    /// With unordered access, and this module's own switch is off.
    UnorderedOff = 8,
    /// With unordered access, the heap form's check (`crate::uaheap`,
    /// `VICTORY_CARD_UA_HEAP=check`): left to the title and counted there.
    HeapCheck = 9,
}

const REFUSALS: usize = 10;
const REFUSAL_NAMES: [&str; REFUSALS] = [
    "no unordered access",
    "a row names it read back or dynamic",
    "the title locked one made this way",
    "too few of its way ended yet",
    "size",
    "pool full",
    "creation not told or no pool",
    "the title's other allocator",
    "unordered access with VICTORY_CARD_UA off",
    "the heap form's check (VICTORY_CARD_UA_HEAP=check)",
];

/// The creation's allocator argument (`dl` at title+0x6dce2, bits 0-1 of the
/// object's byte `+0x10`) below which the title's allocation routine
/// title+0x2474690 takes the memory from its write-combined general heap
/// (`re_notes/ownheap.md` 1); 2 and 3 go to title+0x24746d0, which takes from
/// the title's general heap (its pool 0, the coherent graphics region of the
/// logs: `re_notes/ownheap.md` 10). The free compares the same way
/// (title+0x1086b0).
const HEAP_KINDS: u8 = 2;
/// [`HEAP_KINDS`] for `crate::uaheap`.
pub(crate) const HEAP_KINDS_PUB: u8 = HEAP_KINDS;

/// Whether a buffer of `bytes` bytes with the usage word `usage`, made the
/// way `way` says, is ours. Pure.
pub(crate) fn decide(usage: u16, bytes: u64, way: Option<&WaySoFar>, listed: bool, after: u64, most: u64) -> Result<Rule, Refusal> {
    if usage & UNORDERED == 0 {
        return Err(Refusal::NotUnordered);
    }
    let Some(way) = way else {
        return Err(Refusal::NotTold);
    };
    if matches!(way.class, Class::ReadBack | Class::Dynamic) {
        return Err(Refusal::Row);
    }
    // A way the title locked in this run is never ours again, whatever rule
    // took its earlier buffers (run `ownres-check-ua-split`: a buffer of a
    // write-combined way locked every frame).
    if way.locks != 0 {
        return Err(Refusal::Locked);
    }
    if bytes == 0 || bytes > most {
        return Err(Refusal::Size);
    }
    // A maker the census listed: no buffer of it locked or read by the
    // processor through whole films ([`Makers::listed`]). The buffers made
    // at load and kept come only this way.
    if listed {
        return Ok(Rule::Listed);
    }
    // Memory the title asked for write-combined: its processor reads there
    // are slow on the console too (and none was locked so far).
    if way.write_combined {
        return Ok(Rule::WriteCombined);
    }
    if !way.known || way.ended < after {
        return Err(Refusal::NotYet);
    }
    Ok(Rule::Ended)
}

/// Whether a buffer of `bytes` bytes **without unordered access** (usage word
/// `usage`), made the way `way` says, is the pool's with the heap's switch
/// (`VICTORY_OWN_HEAP`, `crate::ownheap`). Pure.
///
/// Shaders cannot write such a buffer: every byte of it is one the title's
/// processor stored. In card memory the processor maps, the card reads what
/// the title wrote with nothing in between, and a read by the title's
/// processor gets its own bytes back (through the bus: slow, never wrong). So
/// neither a lock of the title's (its way of writing a buffer) nor a row that
/// names the place dynamic keeps it out; only the size does, a creation the
/// layer was not told of, and the allocator the title asks.
///
/// `kind` is the creation's allocator argument. Only memory the title would
/// take from its write-combined heap is taken ([`HEAP_KINDS`]): there its own
/// reads are slow on the console too, so it does not read in volume. What it
/// asks of its other allocator lies in its general heap, memory it reads
/// cached; nothing here knows of such a buffer that the title does not read
/// it, so it stays the title's, counted ([`OTHER`]).
pub(crate) fn decide_written(usage: u16, bytes: u64, kind: u8, way: Option<&WaySoFar>, most: u64) -> Result<Rule, Refusal> {
    if usage & UNORDERED != 0 {
        return Err(Refusal::NotUnordered);
    }
    if kind >= HEAP_KINDS {
        return Err(Refusal::OtherAllocator);
    }
    if way.is_none() {
        return Err(Refusal::NotTold);
    }
    if bytes == 0 || bytes > most {
        return Err(Refusal::Size);
    }
    Ok(Rule::Written)
}

/// Which rule made a buffer ours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Rule {
    /// The maker table of a census lists its way.
    Listed = 0,
    /// Its way's buffers lie in memory the title asked for write-combined.
    WriteCombined = 1,
    /// Buffers of its way ended, none locked, in this run.
    Ended = 2,
    /// No unordered access: only the title's processor writes it
    /// ([`decide_written`], with the heap's switch).
    Written = 3,
    /// Unordered access, asked of the write-combined heap: the heap form
    /// (`crate::uaheap::decide`, `VICTORY_CARD_UA_HEAP=1`), whatever the title
    /// does with the buffer.
    Heap = 4,
}

/// What a census learned of the title's ways of making buffers with
/// unordered access, kept in the cache folder (`makers.txt`) for later runs
/// of the same build (TimeDateStamp and SizeOfImage of the image, in its
/// first line): buffers made, buffers the title locked, reads by its
/// processor that `crate::readsites` saw, and the seconds of film the
/// censuses watched in all. Pure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Makers {
    pub(crate) stamp: u32,
    pub(crate) image: u32,
    pub(crate) seconds: u64,
    pub(crate) runs: u64,
    pub(crate) rows: HashMap<Way, [u64; 3]>,
}

/// The way of making as `crate::port_classes::Made` keys it.
type Way = crate::port_classes::Made;

const MAKERS_HEAD: &str = "# card-ua makers 1";

impl Makers {
    pub(crate) fn new(stamp: u32, image: u32) -> Makers {
        Makers { stamp, image, ..Makers::default() }
    }

    /// The table in `text` if it is of the build `(stamp, image)`; `None` if
    /// it is of another build or does not read.
    pub(crate) fn parse(text: &str, stamp: u32, image: u32) -> Option<Makers> {
        let mut lines = text.lines();
        let head: Vec<&str> = lines.next()?.strip_prefix(MAKERS_HEAD)?.split_whitespace().collect();
        let [b, s, i, sec, n, r, n_runs] = head.as_slice() else {
            return None;
        };
        let hex = |t: &str| u64::from_str_radix(t, 16).ok();
        if *b != "build" || *sec != "seconds" || *r != "runs" || hex(s)? != u64::from(stamp) || hex(i)? != u64::from(image) {
            return None;
        }
        let mut m = Makers { stamp, image, seconds: n.parse().ok()?, runs: n_runs.parse().ok()?, rows: HashMap::new() };
        for line in lines {
            let f: Vec<&str> = line.split_whitespace().collect();
            let [path, place, usage, flags, init, table, made, locks, reads] = f.as_slice() else {
                return None;
            };
            let way = Way {
                path: hex(path)? as u32,
                place: hex(place)? as u32,
                usage: hex(usage)? as u16,
                flags: hex(flags)? as u16,
                init: hex(init)? as u8,
                table: hex(table)? as u32,
            };
            m.rows.insert(way, [made.parse().ok()?, locks.parse().ok()?, reads.parse().ok()?]);
        }
        Some(m)
    }

    pub(crate) fn text(&self) -> String {
        let mut rows: Vec<_> = self.rows.iter().collect();
        rows.sort_by_key(|(w, _)| (w.path, w.place, w.usage, w.flags, w.init, w.table));
        let mut out = format!("{MAKERS_HEAD} build {:08x} {:08x} seconds {} runs {}\n", self.stamp, self.image, self.seconds, self.runs);
        for (w, [made, locks, reads]) in rows {
            out += &format!("{:x} {:x} {:x} {:x} {:x} {:x} {made} {locks} {reads}\n", w.path, w.place, w.usage, w.flags, w.init, w.table);
        }
        out
    }

    /// This table with one more census added: `rows` (way, made, locks,
    /// reads) over `seconds` of it.
    pub(crate) fn with_run(&self, rows: &[(Way, u64, u64, u64)], seconds: u64) -> Makers {
        let mut m = self.clone();
        m.seconds += seconds;
        m.runs += 1;
        for &(way, made, locks, reads) in rows {
            let r = m.rows.entry(way).or_default();
            r[0] += made;
            r[1] += locks;
            r[2] += reads;
        }
        m
    }

    /// Whether `way` is listed: made at least once, never locked, never seen
    /// read, in censuses that watched at least `min_seconds` in all.
    pub(crate) fn listed(&self, way: &Way, min_seconds: u64) -> bool {
        self.seconds >= min_seconds && self.rows.get(way).is_some_and(|&[made, locks, reads]| made > 0 && locks == 0 && reads == 0)
    }
}

/// The pool's bookkeeping: free ranges by offset (joined), and the buffers
/// given, by offset, with their lengths. Pure.
#[derive(Debug)]
pub(crate) struct Pool {
    free: BTreeMap<u64, u64>,
    given: HashMap<u64, u64>,
    pub(crate) used: u64,
    /// Of the buffers given, those only the title's processor writes
    /// ([`Rule::Written`]), by offset, with their lengths; and their bytes.
    written: BTreeMap<u64, u64>,
    pub(crate) written_used: u64,
    /// Of the buffers given, those of the heap form ([`Rule::Heap`]), by
    /// offset, with their lengths; and their bytes.
    heap: BTreeMap<u64, u64>,
    pub(crate) heap_used: u64,
}

impl Pool {
    pub(crate) fn new(len: u64) -> Pool {
        Pool {
            free: BTreeMap::from([(0, len)]),
            given: HashMap::new(),
            used: 0,
            written: BTreeMap::new(),
            written_used: 0,
            heap: BTreeMap::new(),
            heap_used: 0,
        }
    }

    /// The buffer given at `at` is one of the heap form's.
    pub(crate) fn note_heap(&mut self, at: u64) {
        if let Some(&len) = self.given.get(&at)
            && self.heap.insert(at, len).is_none()
        {
            self.heap_used += len;
        }
    }

    /// Whether `at` lies in a buffer of the heap form's.
    pub(crate) fn in_heap(&self, at: u64) -> bool {
        self.heap.range(..=at).next_back().is_some_and(|(&start, &len)| at < start + len)
    }

    /// The buffer given at `at` is one only the title's processor writes.
    pub(crate) fn note_written(&mut self, at: u64) {
        if let Some(&len) = self.given.get(&at)
            && self.written.insert(at, len).is_none()
        {
            self.written_used += len;
        }
    }

    /// Whether `at` lies in a buffer only the title's processor writes.
    pub(crate) fn in_written(&self, at: u64) -> bool {
        self.written.range(..=at).next_back().is_some_and(|(&start, &len)| at < start + len)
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
        if self.written.remove(&at).is_some() {
            self.written_used -= len;
        }
        if self.heap.remove(&at).is_some() {
            self.heap_used -= len;
        }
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
    buffer: ID3D12Resource,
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
        // With the heap's switch the pool is the larger one, if the card's
        // budget holds it beside the rest of the run (`crate::ownheap::pool_size`
        // says why not, once); else the pool of this module's own switch, or
        // none.
        let bytes = match crate::ownheap::pool_size(heap_pool_bytes()) {
            Some(bytes) => bytes,
            None if mode() != 0 => pool_bytes(),
            None => return None,
        };
        let made = make(bytes);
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
    Some(Made { _heap: heap, buffer, mapped, len: bytes, shadow })
}

/// Since the last line: buffers made in the pool and their bytes; given back
/// and their bytes; the title's locks of pool buffers; shader writes declared
/// on the pool (each one a landing before) and their bytes; refusals by
/// reason; buffers asked about.
static MADE_N: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static GIVEN_BACK: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static LOCKS: AtomicU64 = AtomicU64::new(0);
/// Since the last line: the title's locks of pool buffers only its processor
/// writes ([`Rule::Written`]).
static LOCKS_WRITTEN: AtomicU64 = AtomicU64::new(0);
/// Since the last line: the title's locks of pool buffers of the heap form
/// ([`Rule::Heap`]): its way of writing and reading them, through the bus.
static LOCKS_HEAP: AtomicU64 = AtomicU64::new(0);
static WRITES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static REFUSED: [AtomicU64; REFUSALS] = [const { AtomicU64::new(0) }; REFUSALS];
static ASKED: AtomicU64 = AtomicU64::new(0);
/// Since the last line: of those made, by rule ([`Rule`]).
static MADE_BY: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
/// Since the start: frees of pool memory that was not a buffer's start.
static STRAY_FREES: AtomicU64 = AtomicU64::new(0);
/// Since the start, with the heap's switch: the buffers without unordered
/// access the creation asked memory for, and their bytes, by the allocator
/// the title asks (`[0..2]` its write-combined heap's, `[2..4]` its other).
/// The second pair sizes what the heap's rule leaves out.
static OTHER: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The registers the loader's stub keeps (`victory_loader::buffer_hook::KEPT`).
/// (`RDX` at the allocation: `dl` is which allocator, `victory_loader::card_ua`.)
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

/// Since the start: buffers refused, and their bytes, by reason. (The line's
/// means per frame print 0.0 for one buffer in a second of thirty frames: a
/// single big buffer refused for its size at load was not to be seen in run 6.)
static REFUSED_SINCE: [[AtomicU64; 2]; REFUSALS] = [const { [const { AtomicU64::new(0) }; 2] }; REFUSALS];
/// Since the start: buffers made in the pool, and their bytes.
static MADE_SINCE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

fn refuse(why: Refusal, bytes: u64) {
    REFUSED[why as usize].fetch_add(1, Relaxed);
    REFUSED_SINCE[why as usize][0].fetch_add(1, Relaxed);
    REFUSED_SINCE[why as usize][1].fetch_add(bytes, Relaxed);
    // (By maker, for the table of what the pool did not take: `crate::ownheap`.)
    crate::ownheap::refused(REFUSAL_NAMES[why as usize], bytes);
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
    // With the heap's switch (`VICTORY_OWN_HEAP`) the buffers without
    // unordered access are asked about too ([`decide_written`]); those with
    // it as ever, and only with this module's own switch.
    let written = usage & UNORDERED == 0;
    let heap = crate::ownheap::wanted();
    // (The whole byte, as the title's routine compares it.)
    let kind = kept[RDX] as u8;
    // (Whose creation asks, should it be refused: `crate::ownheap`'s table by maker.)
    crate::ownheap::asking(object);
    if written && heap {
        let pair = if kind < HEAP_KINDS { 0 } else { 2 };
        OTHER[pair].fetch_add(1, Relaxed);
        OTHER[pair + 1].fetch_add(bytes, Relaxed);
    }
    let way = (if written { heap && kind < HEAP_KINDS } else { mode() != 0 || crate::uaheap::wanted() })
        .then(|| crate::port_classes::way_so_far(object))
        .flatten();
    let decided = if written {
        if heap { decide_written(usage, bytes, kind, way.as_ref(), heap_most()) } else { Err(Refusal::NotUnordered) }
    } else {
        // This module's own rule first; the heap form (`crate::uaheap`) takes
        // what it refuses (a locked way, a read-back or dynamic row, the size)
        // and books what it takes in the heap, so both can be on in one run.
        let old = if mode() != 0 {
            let listed = way.as_ref().is_some_and(|w| makers().is_some_and(|m| m.listed(&w.made, census_seconds())));
            decide(usage, bytes, way.as_ref(), listed, after(), most())
        } else {
            // (Run 6 counted these as "creation not told": a reason of their own.)
            Err(Refusal::UnorderedOff)
        };
        match old {
            Ok(rule) => {
                crate::uaheap::taken_by_card_ua(object, usage, kind, way.as_ref());
                Ok(rule)
            }
            Err(why) => match crate::uaheap::asking(object, usage, bytes, kind, way.as_ref()) {
                Some(true) => Ok(Rule::Heap),
                Some(false) => Err(Refusal::HeapCheck),
                None => Err(why),
            },
        }
    };
    let rule = match decided {
        Ok(rule) => rule,
        Err(why) => {
            refuse(why, bytes);
            return;
        }
    };
    let Some(m) = made() else {
        // (Whichever rule took it: the heap form's table keeps it as the title's.)
        crate::uaheap::not_placed();
        refuse(Refusal::NotTold, bytes);
        return;
    };
    let offset = POOL.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|p| {
        let at = p.take(bytes)?;
        if rule == Rule::Written {
            p.note_written(at);
        }
        if rule == Rule::Heap {
            p.note_heap(at);
        }
        Some(at)
    });
    let Some(offset) = offset else {
        crate::uaheap::not_placed();
        refuse(Refusal::Full, bytes);
        return;
    };
    MADE_N[0].fetch_add(1, Relaxed);
    MADE_N[1].fetch_add(bytes, Relaxed);
    MADE_SINCE[0].fetch_add(1, Relaxed);
    MADE_SINCE[1].fetch_add(bytes, Relaxed);
    MADE_BY[rule as usize].fetch_add(1, Relaxed);
    if rule == Rule::Heap {
        crate::portline::add(crate::portline::Fig::UaHeapMadeKib, bytes >> 10);
    }
    kept[RAX] = m.mapped + offset as usize;
    // (The check of the live read, `crate::ownheap`: whose room this was.)
    crate::ownheap::made((m.mapped + offset as usize) as u64, bytes);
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
    crate::ownheap::freed(at);
    crate::host::retire_after_submissions(Returning(offset));
}

/// Whether `[address, address + len)` lies in the pool.
#[inline]
pub(crate) fn inside(address: u64, len: u64) -> bool {
    let hi = RANGE.0[1].load(Relaxed);
    hi != 0 && address >= RANGE.0[0].load(Relaxed) && address.saturating_add(len.max(1)) <= hi
}

/// The pool's range as the title addresses it (`[lo, hi)`; zeros: none yet).
#[inline]
pub(crate) fn span() -> (u64, u64) {
    (RANGE.0[0].load(Relaxed), RANGE.0[1].load(Relaxed))
}

/// For `crate::ownheap`: the pool's buffer and the offset in it of
/// `[address, address + len)`, if all of it lies in the pool (where the card
/// finds the bytes the title's processor wrote there).
pub(crate) fn place(address: u64, len: u64) -> Option<(ID3D12Resource, u64)> {
    if !inside(address, len) {
        return None;
    }
    let m = MADE.get()?.as_ref()?;
    Some((m.buffer.clone(), address - m.mapped as u64))
}

/// For `crate::ownheap`'s check: whether `address` lies in a pool buffer only the title's
/// processor writes ([`Rule::Written`]). False for a buffer shaders may write (every other
/// rule), and outside the pool.
pub(crate) fn only_processor_writes(address: u64) -> bool {
    if !inside(address, 1) {
        return false;
    }
    let offset = address - RANGE.0[0].load(Relaxed);
    POOL.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|p| p.in_written(offset))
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
    // A buffer only the title's processor writes ([`Rule::Written`]): the lock
    // is its way of writing it, and what it reads there are its own bytes.
    // Counted apart, and not a touch.
    let offset = at as u64 - RANGE.0[0].load(Relaxed);
    let (in_written, in_heap) =
        POOL.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or((false, false), |p| (p.in_written(offset), p.in_heap(offset)));
    if in_written {
        LOCKS_WRITTEN.fetch_add(1, Relaxed);
        return;
    }
    // A buffer of the heap form ([`Rule::Heap`]): taken knowing the title
    // locks such buffers; counted apart (`crate::uaheap` counts it by kind).
    if in_heap {
        LOCKS_HEAP.fetch_add(1, Relaxed);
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
    if census() {
        static LAST_WRITE: AtomicU64 = AtomicU64::new(0);
        let now = crate::host::now_ms();
        let last = LAST_WRITE.load(Relaxed);
        if now >= last + 10_000 && LAST_WRITE.compare_exchange(last, now, Relaxed, Relaxed).is_ok() {
            census_write();
        }
    }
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
    crate::uaheap::log(frames.max(1) as f64);
}

fn say(n: f64) {
    let per = |a: &AtomicU64| a.swap(0, Relaxed) as f64 / n;
    let refused: Vec<String> = REFUSED.iter().zip(REFUSAL_NAMES).map(|(r, name)| format!("{name} {:.1}", per(r))).collect();
    let (used, written_used, heap_used) =
        POOL.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or((0, 0, 0), |p| (p.used, p.written_used, p.heap_used));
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
        made_by_rule = format_args!(
            "listed {:.1}, write-combined {:.1}, ended {:.1}, written by the processor only (VICTORY_OWN_HEAP) {:.1}, the heap form (VICTORY_CARD_UA_HEAP) {:.1}",
            per(&MADE_BY[0]),
            per(&MADE_BY[1]),
            per(&MADE_BY[2]),
            per(&MADE_BY[3]),
            per(&MADE_BY[4])
        ),
        given_back = format_args!("{:.1}", per(&GIVEN_BACK[0])),
        given_back_kb = format_args!("{:.1}", per(&GIVEN_BACK[1]) / 1024.0),
        pool_used_kb = used >> 10,
        pool_used_written_kb = written_used >> 10,
        pool_used_heap_form_kb = heap_used >> 10,
        locks_of_written = format_args!("{:.1}", per(&LOCKS_WRITTEN)),
        locks_of_heap_form = format_args!("{:.1}", per(&LOCKS_HEAP)),
        asked_without_unordered_access_since_start = format_args!(
            "the heap's allocator {} ({} KB), the title's other allocator {} ({} KB, left to it)",
            OTHER[0].load(Relaxed),
            OTHER[1].load(Relaxed) >> 10,
            OTHER[2].load(Relaxed),
            OTHER[3].load(Relaxed) >> 10
        ),
        pool_kb = (RANGE.0[1].load(Relaxed) - RANGE.0[0].load(Relaxed)) >> 10,
        shader_writes = format_args!("{:.1}", per(&WRITES[0])),
        shader_writes_kb = format_args!("{:.1}", per(&WRITES[1]) / 1024.0),
        touches_locks = format_args!("{:.2}", per(&LOCKS)),
        touches_check = if checking() { format!("{:.2}", per(&FAULTS)) } else { "-".into() },
        check_guarding = GUARDING.load(Relaxed),
        asked = format_args!("{:.1}", per(&ASKED)),
        refused = refused.join(", "),
        made_since_start = format_args!("{} ({} KB)", MADE_SINCE[0].load(Relaxed), MADE_SINCE[1].load(Relaxed) >> 10),
        refused_since_start = REFUSED_SINCE
            .iter()
            .zip(REFUSAL_NAMES)
            .filter(|(r, _)| r[0].load(Relaxed) != 0)
            .map(|(r, name)| format!("{name} {} ({} KB)", r[0].load(Relaxed), r[1].load(Relaxed) >> 10))
            .collect::<Vec<_>>()
            .join(", "),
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
        let d = |usage, bytes, w: Option<&WaySoFar>, listed, after| decide(usage, bytes, w, listed, after, 1 << 20);
        assert_eq!(d(0x88, 4096, Some(&ok), false, 3), Ok(Rule::Ended));
        assert_eq!(d(0x08, 4096, Some(&ok), true, 3), Err(Refusal::NotUnordered));
        assert_eq!(d(0x80, 4096, None, true, 3), Err(Refusal::NotTold));
        assert_eq!(d(0x80, 4096, Some(&way(3, 0, Class::ReadBack)), true, 3), Err(Refusal::Row));
        assert_eq!(d(0x80, 4096, Some(&way(3, 0, Class::Dynamic)), false, 3), Err(Refusal::Row));
        assert_eq!(d(0x80, 4096, Some(&way(9, 1, Class::Unknown)), false, 3), Err(Refusal::Locked));
        assert_eq!(d(0x80, 4096, Some(&way(2, 0, Class::Unknown)), false, 3), Err(Refusal::NotYet));
        let new = WaySoFar { known: false, ..ok };
        assert_eq!(d(0x80, 4096, Some(&new), false, 0), Err(Refusal::NotYet), "a way never seen is not ours");
        assert_eq!(d(0x80, (1 << 20) + 1, Some(&ok), true, 3), Err(Refusal::Size));
        assert_eq!(d(0x80, 0, Some(&ok), false, 3), Err(Refusal::Size));
        // A card-only row is no bar: shaders write it and the processor does not read it.
        assert_eq!(d(0x88, 64, Some(&way(3, 0, Class::CardOnly)), false, 3), Ok(Rule::Ended));
        // Write-combined memory: ours from its first known buffer on, while none is locked.
        let wc = WaySoFar { write_combined: true, ..way(0, 0, Class::Unknown) };
        assert_eq!(d(0x80, 4096, Some(&wc), false, 3), Ok(Rule::WriteCombined));
        assert_eq!(d(0x80, 4096, Some(&WaySoFar { locks: 1, ..wc }), false, 3), Err(Refusal::Locked), "the lock check is back");
        assert_eq!(d(0x80, 4096, Some(&WaySoFar { class: Class::ReadBack, ..wc }), false, 3), Err(Refusal::Row));
        assert_eq!(d(0x80, 2 << 20, Some(&wc), false, 3), Err(Refusal::Size));
        // A listed maker: ours from its first buffer, made at load or not; a lock in this run still ends it.
        let first = WaySoFar { known: false, ..ok };
        assert_eq!(d(0x80, 4096, Some(&first), true, 3), Ok(Rule::Listed));
        assert_eq!(d(0x80, 4096, Some(&WaySoFar { locks: 1, ..first }), true, 3), Err(Refusal::Locked));
    }

    fn w(path: u32, usage: u16) -> Way {
        Way { path, place: 0x226c559, usage, flags: 0x1c8d, init: 0, table: 0x61e0360 }
    }

    #[test]
    fn the_maker_table_reads_back_what_it_wrote_and_is_keyed_to_the_build() {
        let a = Makers::new(0x6af7_83d4, 0x0b06_d000).with_run(&[(w(0x6ebb35, 0x88), 5, 0, 0), (w(0x1234, 0x80), 2, 1, 0), (w(0x5678, 0x80), 3, 0, 4)], 240);
        let text = a.text();
        assert!(text.starts_with("# card-ua makers 1 build 6af783d4 0b06d000 seconds 240 runs 1\n"));
        assert_eq!(Makers::parse(&text, 0x6af7_83d4, 0x0b06_d000), Some(a.clone()));
        assert_eq!(Makers::parse(&text, 0x6af7_83d5, 0x0b06_d000), None, "another build");
        assert_eq!(Makers::parse(&text, 0x6af7_83d4, 0x0b06_e000), None, "another size");
        assert_eq!(Makers::parse("garbage", 0x6af7_83d4, 0x0b06_d000), None);
        assert_eq!(Makers::parse(&format!("{text}1 2 3\n"), 0x6af7_83d4, 0x0b06_d000), None, "a short row");
        // Listed: made, never locked, never read, over enough film.
        assert!(a.listed(&w(0x6ebb35, 0x88), 200));
        assert!(!a.listed(&w(0x6ebb35, 0x88), 300), "too little film watched");
        assert!(!a.listed(&w(0x1234, 0x80), 200), "locked");
        assert!(!a.listed(&w(0x5678, 0x80), 200), "read");
        assert!(!a.listed(&w(0x9999, 0x80), 200), "never seen");
    }

    #[test]
    fn censuses_add_up_and_a_lock_in_any_of_them_unlists() {
        let one = Makers::new(1, 2).with_run(&[(w(0x10, 0x80), 5, 0, 0)], 120);
        assert!(!one.listed(&w(0x10, 0x80), 200), "one short census is not a whole film");
        let two = one.with_run(&[(w(0x10, 0x80), 4, 0, 0)], 120);
        assert_eq!((two.seconds, two.runs, two.rows[&w(0x10, 0x80)]), (240, 2, [9, 0, 0]));
        assert!(two.listed(&w(0x10, 0x80), 200));
        let three = two.with_run(&[(w(0x10, 0x80), 1, 1, 0)], 240);
        assert!(!three.listed(&w(0x10, 0x80), 200));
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
    fn a_buffer_only_the_processor_writes_is_the_pools_whatever_the_title_locked() {
        const MOST: u64 = 16 << 20;
        // Vertex, index, constant, shader resource and their mixes: taken, also of a way the
        // title locked, of one a row names dynamic, of one new to the table.
        for usage in [0x01u16, 0x02, 0x04, 0x08, 0x09, 0x0c] {
            for kind in [0u8, 1] {
                assert_eq!(decide_written(usage, 4096, kind, Some(&way(0, 0, Class::Unknown)), MOST), Ok(Rule::Written), "{usage:#x}");
                assert_eq!(decide_written(usage, 4096, kind, Some(&way(0, 7, Class::Dynamic)), MOST), Ok(Rule::Written), "{usage:#x}");
            }
        }
        // Unordered access is the other rule's ([`decide`]).
        assert_eq!(decide_written(0x88, 4096, 0, Some(&way(9, 0, Class::Unknown)), MOST), Err(Refusal::NotUnordered));
        assert_eq!(decide_written(0x80, 4096, 0, Some(&way(9, 0, Class::Unknown)), MOST), Err(Refusal::NotUnordered));
        // Memory the title asks of its other allocator stays the title's: nothing says it
        // does not read there.
        for kind in [2u8, 3, 0x82] {
            assert_eq!(decide_written(0x01, 4096, kind, Some(&way(9, 0, Class::Unknown)), MOST), Err(Refusal::OtherAllocator), "{kind}");
        }
        // A creation the layer was not told of; no bytes; too many.
        assert_eq!(decide_written(0x01, 4096, 0, None, MOST), Err(Refusal::NotTold));
        assert_eq!(decide_written(0x01, 0, 0, Some(&way(0, 0, Class::Unknown)), MOST), Err(Refusal::Size));
        assert_eq!(decide_written(0x01, MOST, 1, Some(&way(0, 0, Class::Unknown)), MOST), Ok(Rule::Written));
        assert_eq!(decide_written(0x01, MOST + 1, 0, Some(&way(0, 0, Class::Unknown)), MOST), Err(Refusal::Size));
        // And the first rule still refuses what has no unordered access.
        assert_eq!(decide(0x01, 4096, Some(&way(9, 0, Class::Unknown)), true, 3, MOST), Err(Refusal::NotUnordered));
    }

    #[test]
    fn the_pool_knows_its_buffers_only_the_processor_writes() {
        let mut pool = Pool::new(1 << 20);
        let (a, b, c) = (pool.take(1000).unwrap(), pool.take(300).unwrap(), pool.take(4096).unwrap());
        assert_eq!((a, b, c), (0, 1024, 1536));
        pool.note_written(a);
        pool.note_written(c);
        // (Twice is once; an offset that is no buffer's start is nothing.)
        pool.note_written(c);
        pool.note_written(c + 256);
        assert_eq!(pool.written_used, 1024 + 4096);
        // Anywhere in such a buffer, to its last byte; not in the one between, not behind.
        assert!(pool.in_written(a) && pool.in_written(a + 1023) && pool.in_written(c) && pool.in_written(c + 4095));
        assert!(!pool.in_written(b) && !pool.in_written(b + 511) && !pool.in_written(c + 4096));
        // Given back, it is no longer one; the room is the pool's again.
        assert_eq!(pool.give(a), Some(1024));
        assert!(!pool.in_written(a) && pool.in_written(c));
        assert_eq!((pool.written_used, pool.used), (4096, 512 + 4096));
        assert_eq!(pool.take(1024), Some(0));
        assert!(!pool.in_written(0), "a new buffer where one of them was is not one until noted");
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
