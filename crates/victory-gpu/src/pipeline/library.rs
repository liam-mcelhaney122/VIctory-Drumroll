//! Compiled host pipelines kept on disk, and the title pipelines worth
//! starting early (decision 0007, "Pipeline cache").
//!
//! 1. Every host pipeline goes into the host's pipeline library, named by
//!    a hash of all that its host description holds (the translated
//!    shaders' code, which changes when a translation does, our root
//!    signature, the graphics state). The library is saved under the cache
//!    folder; the host refuses a library of another adapter or driver, and
//!    an entry whose description differs, so neither is ever used.
//! 2. The title pipelines a run drew or dispatched with are listed by a key
//!    known when the title creates them (their shader containers and
//!    graphics state); the next run hands those to the workers at
//!    creation, during loading.
//!
//! Library calls overlap: the host documents the library as safe to use
//! from several threads ("The pipeline library is thread-safe to use, and
//! will internally synchronize as necessary", `CreatePipelineLibrary`,
//! Thread Safety), with one exception kept here: two loads of the same
//! pipeline are made one after the other ([`same_name`]). Under one lock of
//! ours for every call, the eight workers made pipelines one at a time:
//! 87 to 96 of 110 looks at each worker found it waiting for that lock
//! (run 49), and an earlier run's 2,300 pipelines, all in the library, were
//! still being loaded 46 s into the opening cutscene.
//! `VICTORY_LIBRARY_LOCK=1`: one call at a time, as before.
//!
//! The library's file is mapped, not read into memory ([`Blob`]): the host
//! keeps pointing into the bytes it was made from for as long as it lives,
//! and read into a buffer they were 1,352 MB of the process's own memory
//! for the whole run (run 60), all of it in physical memory. Mapped, the
//! pages are the file's: only those the host reads are in memory, and the
//! system can drop them without writing them anywhere. A save writes the
//! new library through a mapping of the new file in the same way (a buffer
//! of the library's size was made, filled and written out at each save).
//! `VICTORY_LIBRARY_MAP=0`: read and written through buffers, as before.
//!
//! The mapped file's handle stays open for as long as the mapping lives
//! ([`holds`]). A save renames the new library over the file this run has
//! mapped, and with the handle closed Windows then gives up the old file's
//! contents: every page of the mapping that is not in memory at that
//! moment, or leaves memory later (the trim below, or Windows taking pages
//! back), reads as zeros from then on. The host's library reads such pages
//! as stored pipelines; the driver, handed a pipeline of zeros, removes the
//! device with DXGI_ERROR_DRIVER_INTERNAL_ERROR (runs 72, 73 and 82, each
//! within 5 ms of the first library call after a save and a trim; and the
//! library run 77 saved from such pages was refused by run 78). Measured
//! with a 64 MB file written past the system's cache, mapped and replaced:
//! 16,352 of 16,384 pages read zeros with the handle closed, none with it
//! open (the test below). `VICTORY_LIBRARY_HANDLE=0`: closed, as before.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, RwLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{HSTRING, Interface, PCWSTR};

static DIR: OnceLock<PathBuf> = OnceLock::new();

/// Keeps the pipeline library and the early list in `dir` from now on.
pub fn use_pipeline_cache(dir: PathBuf) {
    let _ = DIR.set(dir);
}

/// The folder the library is kept in.
pub(super) fn folder() -> Option<PathBuf> {
    DIR.get().cloned()
}

/// Host pipelines created, loaded from the library, and title pipelines
/// started at creation, since the start.
pub(crate) static MADE: AtomicU64 = AtomicU64::new(0);
pub(crate) static LOADED: AtomicU64 = AtomicU64::new(0);
pub(crate) static EARLY: AtomicU64 = AtomicU64::new(0);
/// Loads from the library that took [`SLOW_LOAD_MS`] or more, and their
/// total milliseconds. A load that finds the driver's binary takes a few
/// milliseconds; one that takes long had the driver compile the shaders
/// again inside `LoadPipeline` (re_notes/drivercomp.md: the runs whose
/// driver threads then compiled for the whole run added ~1,000 new entries
/// to the driver's own cache while loading, the others ~10).
pub(crate) static SLOW_LOADS: AtomicU64 = AtomicU64::new(0);
pub(crate) static SLOW_LOADS_MS: AtomicU64 = AtomicU64::new(0);
const SLOW_LOAD_MS: u64 = 100;
/// For the memory lines: the bytes of the library's file, kept in memory
/// while the library lives, and the bytes the last save wrote (a buffer of
/// that size is made, filled and written every time pipelines were added,
/// at most every 20 s).
pub(crate) static BLOB: AtomicU64 = AtomicU64::new(0);
pub(crate) static SAVED: AtomicU64 = AtomicU64::new(0);

/// Whether the library's file is mapped ([`Blob`]) and saved through a
/// mapping. On by default; `VICTORY_LIBRARY_MAP=0` uses buffers, as before.
fn mapped() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_LIBRARY_MAP").is_none_or(|v| v != "0"))
}

/// Whether the mapped library file's handle is kept open while it is
/// mapped (see the module's notes: without it a save in the same run turns
/// the mapping's pages into zeros as they leave memory). On by default;
/// `VICTORY_LIBRARY_HANDLE=0` closes it after mapping, as before.
fn holds() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_LIBRARY_HANDLE").is_none_or(|v| v != "0"))
}

/// A whole file mapped into memory: read-only (the library's file) or
/// writable (the file a save fills). Unmapped when dropped.
struct Mapped {
    at: windows_sys::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
    /// The file, for a mapping made by [`Mapped::open`] ([`holds`]): open
    /// until after the view is unmapped, so that the file a rename took
    /// the name from keeps its contents for the view.
    _file: Option<std::fs::File>,
}

impl Mapped {
    /// Maps `file` (`len` bytes, not zero) for reading, or for reading and
    /// writing.
    fn map(file: &std::fs::File, len: usize, write: bool) -> Option<Mapped> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Memory::{
            CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MapViewOfFile, PAGE_READONLY, PAGE_READWRITE,
        };
        if len == 0 {
            return None;
        }
        // SAFETY: a file we hold open; the view keeps the file's pages
        // after the mapping object and the file are closed.
        let at = unsafe {
            let mapping = CreateFileMappingW(
                file.as_raw_handle(),
                std::ptr::null(),
                if write { PAGE_READWRITE } else { PAGE_READONLY },
                0,
                0,
                std::ptr::null(),
            );
            if mapping.is_null() {
                return None;
            }
            let at = MapViewOfFile(mapping, if write { FILE_MAP_WRITE } else { FILE_MAP_READ }, 0, 0, 0);
            CloseHandle(mapping);
            at
        };
        (!at.Value.is_null()).then_some(Mapped { at, len, _file: None })
    }

    /// The file at `path`, mapped for reading; `None` if it is not there,
    /// is empty or cannot be mapped.
    fn open(path: &std::path::Path) -> Option<Mapped> {
        Mapped::open_holding(path, holds())
    }

    /// As [`Mapped::open`]; `hold` says whether the file stays open with
    /// the mapping.
    fn open_holding(path: &std::path::Path, hold: bool) -> Option<Mapped> {
        // Opened as the standard library opens a file to read: others may
        // read, write, rename and delete it meanwhile, so a save still
        // renames the new library over this one.
        let file = std::fs::File::open(path).ok()?;
        let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
        let mut mapped = Mapped::map(&file, len, false)?;
        if hold {
            mapped._file = Some(file);
        }
        Some(mapped)
    }

    /// A new file of `len` bytes at `path` (replacing what is there),
    /// mapped for writing.
    fn create(path: &std::path::Path, len: usize) -> Option<Mapped> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
            .ok()?;
        file.set_len(len as u64).ok()?;
        Mapped::map(&file, len, true)
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: the view holds `len` readable bytes until dropped.
        unsafe { std::slice::from_raw_parts(self.at.Value.cast(), self.len) }
    }

    /// Only for a view made by [`Mapped::create`].
    fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: a writable view of `len` bytes, ours alone.
        unsafe { std::slice::from_raw_parts_mut(self.at.Value.cast(), self.len) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: our view.
        unsafe { windows_sys::Win32::System::Memory::UnmapViewOfFile(self.at) };
    }
}

/// The bytes a library is made from: the host reads them for as long as
/// the library lives, so they are kept beside it.
enum Blob {
    /// No file (an empty library).
    None,
    /// The file read into memory (`VICTORY_LIBRARY_MAP=0`, tests, or a file
    /// that could not be mapped).
    Held(Vec<u8>),
    /// The file itself, mapped.
    Mapped(Mapped),
}

impl Blob {
    /// The library file in `dir`: a library a save left beside it
    /// ([`NEXT_FILE`]) takes its place first.
    fn of(dir: &std::path::Path) -> Blob {
        let path = dir.join(LIBRARY_FILE);
        let next = dir.join(NEXT_FILE);
        if next.exists() && std::fs::rename(&next, &path).is_err() {
            tracing::warn!("the host pipeline library saved last could not take the old one's place");
        }
        Blob::at(&path)
    }

    /// The file at `path`, mapped or read as the library's file is.
    fn at(path: &std::path::Path) -> Blob {
        if mapped()
            && let Some(file) = Mapped::open(path)
        {
            return Blob::Mapped(file);
        }
        match std::fs::read(path) {
            Ok(bytes) if !bytes.is_empty() => Blob::Held(bytes),
            _ => Blob::None,
        }
    }

    fn bytes(&self) -> &[u8] {
        match self {
            Blob::None => &[],
            Blob::Held(bytes) => bytes,
            Blob::Mapped(file) => file.bytes(),
        }
    }
}

/// The mapped library file's view (address, bytes; 0: not mapped), when a
/// pipeline was last loaded from the library (`crate::host::now_ms`), and
/// whether the view's pages were let go since ([`trim`]).
static VIEW: [std::sync::atomic::AtomicUsize; 2] = [const { std::sync::atomic::AtomicUsize::new(0) }; 2];
static LOADED_AT: AtomicU64 = AtomicU64::new(0);
static TRIMMED: AtomicBool = AtomicBool::new(false);
/// The bytes of the view let go so far, for the memory line.
pub(crate) static TRIMMED_BYTES: AtomicU64 = AtomicU64::new(0);
/// When the view's pages were last let go (`crate::host::now_ms`), and how
/// often and when a save of this run last renamed a new library over the
/// mapped file: for [`removal_note`].
static TRIMMED_AT: AtomicU64 = AtomicU64::new(0);
static REPLACED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The library calls running now: thread, what (load, make, store,
/// serialise), the pipeline, and since when (`crate::host::now_us`).
static CALLS: Mutex<Vec<(u32, &'static str, String, u64)>> = Mutex::new(Vec::new());

thread_local! {
    /// The pipeline this thread is making (its shaders), for [`CALLS`].
    static LABEL: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    /// Whether the pipeline this thread makes has static samplers
    /// ([`with_static_samplers`]).
    static STATIC_SAMPLERS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The pipelines this thread makes while the guard lives have static
/// samplers (`samplers`): they are made, never loaded from or stored in the
/// library, if `VICTORY_LIBRARY_STATIC_SAMPLERS=0` ([`static_samplers_kept`]).
///
/// Why: the card's driver (NVIDIA, 4070 SUPER) keeps static samplers in a
/// table of its own and puts their places in that table into the compiled
/// pipeline. A pipeline loaded from the library in another process keeps the
/// places of the process that stored it; where that process made other
/// static samplers first, they are other samplers. Measured
/// (`examples/lut3d_probe.rs`): a pipeline whose root signature has a point,
/// a linear and a trilinear sampler, stored, then loaded in a process that
/// made ten other static samplers before its own, sampled a 3D table
/// through the linear one unfiltered (every result a table entry); made in
/// that process instead, filtered. In the title, PS_CompositeNMB loaded so
/// read its colour-grading tables unfiltered: posterized light in steps of
/// 0.44 stops with green and magenta fringes (2026-11-26 runs; made in the
/// run, the image was smooth). Every loaded pipeline with static samplers
/// may read through another one's: other filters, address modes, levels
/// and comparisons.
/// shortcut: they are compiled every run (the driver's own cache on disk
/// makes that quick); a fixed order of static samplers made before any
/// pipeline would let the library keep them again.
pub(crate) fn with_static_samplers(samplers: bool) -> StaticSamplers {
    StaticSamplers(STATIC_SAMPLERS.replace(samplers && !static_samplers_kept()))
}

/// While it lives, the pipelines this thread makes skip the library if they
/// have static samplers ([`with_static_samplers`]); the setting before it
/// comes back when it is dropped.
pub(crate) struct StaticSamplers(bool);

impl Drop for StaticSamplers {
    fn drop(&mut self) {
        STATIC_SAMPLERS.set(self.0);
    }
}

/// Pipelines with static samplers are loaded from and stored in the library
/// too, as before, unless `VICTORY_LIBRARY_STATIC_SAMPLERS=0`.
///
/// Off here by default (unlike the fork this comes from, foxhound 7fa0e958e):
/// with the skip, such pipelines are compiled in every run, and a timed run
/// here needs every pipeline in the library before it starts (the warm step).
/// Whether this PC's driver shows the posterized light at all is not known.
fn static_samplers_kept() -> bool {
    #[cfg(test)]
    return false;
    #[cfg(not(test))]
    {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("VICTORY_LIBRARY_STATIC_SAMPLERS").is_none_or(|v| v != "0"))
    }
}

thread_local! {
    /// Whether this thread compiled a pipeline the library did not have since [`take_made`].
    static MADE_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// What [`pipeline`] came to on this thread since [`take_seen`] (the `SEEN_*` bits).
    static SEEN: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

// The bits of `take_seen`. A pipeline of the title can ask `pipeline` more than once (a form the
// host refuses, then another), so they add up.

/// Loaded from the library's file.
pub(crate) const SEEN_LOADED: u8 = 1;
/// Loaded from a warm worker's part ([`use_parts`]) and stored in the library.
pub(crate) const SEEN_PART: u8 = 2;
/// Compiled and stored in the library.
pub(crate) const SEEN_MADE: u8 = 4;
/// Not in the library, and not compiled because only loads were asked for ([`probe_only`]).
pub(crate) const SEEN_MISSING: u8 = 8;
/// Never kept in the library: static samplers under `VICTORY_LIBRARY_STATIC_SAMPLERS=0`, or
/// (not when only loads were asked for) no library at all.
pub(crate) const SEEN_UNKEPT: u8 = 16;

fn seen(bit: u8) {
    SEEN.set(SEEN.get() | bit);
}

/// What [`pipeline`] came to on this thread since the last asking, as `SEEN_*` bits: for
/// `victory warm`, which asks before and after each pipeline it makes.
pub(crate) fn take_seen() -> u8 {
    SEEN.replace(0)
}

/// Only loads from now on, in this process: [`pipeline`] gives what the library's file holds and
/// refuses what it does not, without compiling or storing anything. For `victory warm`'s check
/// of a library against what a run of this build would ask it for (`VICTORY_WARM_VERIFY=1`).
static PROBE: AtomicBool = AtomicBool::new(false);

pub(crate) fn probe_only() {
    PROBE.store(true, Ordering::Relaxed);
}

/// Microseconds and counts of this process's library work since its start, for `victory warm`'s
/// timing lines ([`spent`]); the places are the `SPENT_*` numbers.
static SPENT: [AtomicU64; 12] = [const { AtomicU64::new(0) }; 12];
const SPENT_NAMES: [&str; 12] = [
    "open_us",
    "load_us",
    "loads",
    "part_load_us",
    "part_loads",
    "create_us",
    "creates",
    "store_us",
    "stores",
    "serialise_us",
    "serialised_bytes",
    "missing",
];
const SPENT_OPEN_US: usize = 0;
const SPENT_LOAD_US: usize = 1;
const SPENT_LOADS: usize = 2;
const SPENT_PART_LOAD_US: usize = 3;
const SPENT_PART_LOADS: usize = 4;
const SPENT_CREATE_US: usize = 5;
const SPENT_CREATES: usize = 6;
const SPENT_STORE_US: usize = 7;
const SPENT_STORES: usize = 8;
const SPENT_SERIALISE_US: usize = 9;
const SPENT_SERIALISED_BYTES: usize = 10;
const SPENT_MISSING: usize = 11;

fn spend(what: usize, since: std::time::Instant) {
    SPENT[what].fetch_add(since.elapsed().as_micros() as u64, Ordering::Relaxed);
}

fn count(what: usize, by: u64) {
    SPENT[what].fetch_add(by, Ordering::Relaxed);
}

/// The library work of this process so far, by name: opening the library's file (`open_us`),
/// loads asked of it (`load_us`, `loads`: every asking, found or not), loads from warm parts
/// that found the pipeline, compiles in the driver (`create_us`, `creates`: also those of
/// pipelines never kept), stores, and writing a library or a part out (`serialise_us`,
/// `serialised_bytes`); `missing` counts what a load-only process did not find.
pub(crate) fn spent() -> Vec<(&'static str, u64)> {
    SPENT_NAMES.iter().zip(&SPENT).map(|(name, n)| (*name, n.load(Ordering::Relaxed))).collect()
}

/// Whether this thread compiled a pipeline the library did not load since the last asking.
pub(crate) fn take_made() -> bool {
    MADE_HERE.replace(false)
}

/// The early list as this run found it (keys earlier runs drew with), for telling a pipeline
/// first drawn in this run from one the library should have had.
static LISTED: OnceLock<HashSet<String>> = OnceLock::new();

/// Whether the title pipeline with `key` was in the early list when the run began.
pub(crate) fn listed_early(key: &str) -> bool {
    drop(used());
    LISTED.get().is_some_and(|l| l.contains(key))
}

/// Names the pipeline this thread makes next.
pub(crate) fn label(text: String) {
    LABEL.with(|l| *l.borrow_mut() = text);
}

/// A library call of this thread, listed in [`CALLS`] until dropped.
struct Call(u32, u64);

fn call(what: &'static str, name: &str) -> Call {
    let (thread, since) = (crate::host::thread_id(), crate::host::now_us());
    let label = LABEL.with(|l| l.borrow().clone());
    CALLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((thread, what, format!("{name} {label}"), since));
    Call(thread, since)
}

impl Drop for Call {
    fn drop(&mut self) {
        CALLS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|c| (c.0, c.3) != (self.0, self.1));
    }
}

/// For the report when the host device is removed: the library calls
/// running at that moment, whether this run replaced the mapped file and
/// let its pages go, and how many pages of the mapping read as zeros now.
/// A library holds no page of zeros (the 259 MB one of run 83 has no run of
/// 2,048 zero bytes): each such page is one whose contents were lost (see
/// the module's notes), and a pipeline stored there is what the driver was
/// handed.
pub(crate) fn removal_note() -> String {
    use std::fmt::Write;
    let now = crate::host::now_us();
    let mut text = String::from("pipeline library: ");
    {
        let calls = CALLS.lock().unwrap_or_else(|e| e.into_inner());
        if calls.is_empty() {
            text.push_str("no call running");
        }
        for (i, (thread, what, name, since)) in calls.iter().enumerate() {
            let _ = write!(
                text,
                "{}{what} of {name} running for {:.1} ms on thread {thread}",
                if i == 0 { "" } else { ", " },
                now.saturating_sub(*since) as f64 / 1000.0
            );
        }
    }
    let (at, len) = (VIEW[0].load(Ordering::Relaxed), VIEW[1].load(Ordering::Relaxed));
    if at == 0 {
        text.push_str("; its file is not mapped");
        return text;
    }
    let ago = |ms: u64| crate::host::now_ms().saturating_sub(ms) as f64 / 1000.0;
    let _ = write!(
        text,
        "; its file is mapped ({len} bytes), the handle {}",
        if holds() { "kept open" } else { "closed (VICTORY_LIBRARY_HANDLE=0)" }
    );
    match REPLACED[0].load(Ordering::Relaxed) {
        0 => text.push_str("; this run has not replaced the file"),
        n => {
            let _ = write!(
                text,
                "; this run replaced the file under the mapping {n} times, last {:.1} s ago",
                ago(REPLACED[1].load(Ordering::Relaxed))
            );
        }
    }
    if TRIMMED_BYTES.load(Ordering::Relaxed) > 0 {
        let _ = write!(text, "; its pages were last let go {:.1} s ago", ago(TRIMMED_AT.load(Ordering::Relaxed)));
    }
    // Within two seconds: pages not in memory come from the disk.
    let started = std::time::Instant::now();
    // SAFETY: the view lives as long as the library, which is never dropped.
    let bytes = unsafe { std::slice::from_raw_parts(at as *const u8, len) };
    let (mut zero, mut looked, mut first) = (0u64, 0u64, None);
    for (n, page) in bytes.chunks(4096).enumerate() {
        if n % 4096 == 0 && started.elapsed() > std::time::Duration::from_secs(2) {
            break;
        }
        looked += 1;
        if page.iter().all(|&b| b == 0) {
            zero += 1;
            if first.is_none() {
                first = Some(n);
            }
        }
    }
    let _ = write!(text, "; {zero} of the {looked} pages looked at read as zeros now");
    if let Some(first) = first {
        let _ = write!(text, " (the first is page {first}): the library's contents were lost there");
    }
    text
}

/// Lets the mapped library file's pages go from the process's memory once
/// no pipeline has been loaded for ten seconds. The host reads nearly the
/// whole file while the early pipelines load (run 65: all 1,490 MB of it
/// were in the process's memory a minute in, and 1,300 MB still at the
/// end, on a PC with 2 GB free); after that it reads the file again only
/// when a new pipeline loads. Pages let go stay in Windows' file cache
/// while nothing else wants the memory, and come back on the next read.
/// Called once a second by the sweep; does its work on a thread of its own
/// (hundreds of thousands of pages), once after each burst of loads.
/// `VICTORY_LIBRARY_TRIM=0`: the pages stay until Windows takes them.
pub(crate) fn trim() {
    static ON: OnceLock<bool> = OnceLock::new();
    let (at, len) = (VIEW[0].load(Ordering::Relaxed), VIEW[1].load(Ordering::Relaxed));
    if at == 0
        || TRIMMED.load(Ordering::Relaxed)
        || !*ON.get_or_init(|| std::env::var_os("VICTORY_LIBRARY_TRIM").is_none_or(|v| v != "0"))
    {
        return;
    }
    let quiet_ms = crate::host::system_ram_idle_ms();
    if crate::host::now_ms() < LOADED_AT.load(Ordering::Relaxed) + quiet_ms
        || TRIMMED.swap(true, Ordering::Relaxed)
    {
        return;
    }
    let work = move || {
        // SAFETY: the view lives as long as the library, which is never
        // dropped. Unlocking pages that are not locked fails, as expected,
        // and takes them out of the working set: the documented way to let
        // pages of a mapped file go.
        unsafe { windows_sys::Win32::System::Memory::VirtualUnlock(at as *const _, len) };
        TRIMMED_BYTES.fetch_add(len as u64, Ordering::Relaxed);
        TRIMMED_AT.store(crate::host::now_ms(), Ordering::Relaxed);
        crate::host::trail(|| format!("pipeline library: the mapped file's pages let go from memory ({len} bytes)"));
    };
    if std::thread::Builder::new().name("victory-library-trim".into()).spawn(work).is_err() {
        TRIMMED.store(false, Ordering::Relaxed);
    }
}

struct Library {
    library: ID3D12PipelineLibrary1,
    /// The blob the library was made from: it must outlive the library.
    _blob: Blob,
    /// Pipelines stored since the last save.
    added: AtomicU64,
    /// Stores share it and a save takes it alone: the size the library
    /// asks for must still be its size when it is written out.
    saving: RwLock<()>,
}

// SAFETY: D3D12 objects are free-threaded, and the library synchronises
// its own calls (see the module's notes); what it does not, two loads of
// one name, is serialised by `same_name`.
unsafe impl Send for Library {}
// SAFETY: as above; the other fields are an atomic and a lock.
unsafe impl Sync for Library {}

/// Held by a load of the pipeline named `name`: loads of the same name
/// wait for each other (the host's one exception to the library's thread
/// safety: such a load may change that pipeline's entry). Names share 64
/// locks, so two different names seldom wait.
fn same_name(name: &str) -> MutexGuard<'static, ()> {
    static LOADING: [Mutex<()>; 64] = [const { Mutex::new(()) }; 64];
    let at = name.bytes().fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(usize::from(b)));
    LOADING[at % LOADING.len()].lock().unwrap_or_else(|e| e.into_inner())
}

/// With `VICTORY_LIBRARY_LOCK=1`: held by every library call, as before.
fn one_call() -> Option<MutexGuard<'static, ()>> {
    static ON: OnceLock<bool> = OnceLock::new();
    static CALLING: Mutex<()> = Mutex::new(());
    ON.get_or_init(|| std::env::var_os("VICTORY_LIBRARY_LOCK").is_some_and(|v| v == "1"))
        .then(|| CALLING.lock().unwrap_or_else(|e| e.into_inner()))
}

const LIBRARY_FILE: &str = "host-pipelines.bin";
/// A saved library that could not replace [`LIBRARY_FILE`] while this run
/// had it mapped (a system that refuses to replace a mapped file): the next
/// start renames it over the library first ([`Blob::of`]).
const NEXT_FILE: &str = "host-pipelines.next";
const EARLY_FILE: &str = "early-pipelines.txt";
/// Title pipelines listed for an early start, at most.
const EARLY_MAX: usize = 100_000;

fn library() -> Option<&'static Library> {
    static LIBRARY: OnceLock<Option<Library>> = OnceLock::new();
    LIBRARY
        .get_or_init(|| {
            let _opening = crate::timeline::span("pipeline: open the host pipeline library");
            let device = crate::host::host()?.device.cast::<ID3D12Device1>().ok()?;
            let began = std::time::Instant::now();
            let blob = DIR.get().map_or(Blob::None, |d| Blob::of(d));
            let library = open(&device, blob);
            spend(SPENT_OPEN_US, began);
            if library.is_none() {
                tracing::warn!("no host pipeline library: pipelines are not kept");
            }
            library
        })
        .as_ref()
}

/// The library in `blob`, or an empty one if the host rejects the blob (an
/// adapter or driver change, damage).
fn open(device: &ID3D12Device1, blob: Blob) -> Option<Library> {
    let make = |bytes: &[u8]| -> windows::core::Result<ID3D12PipelineLibrary1> {
        // SAFETY: the bytes outlive the library (kept beside it).
        unsafe {
            device.CreatePipelineLibrary::<ID3D12PipelineLibrary>(bytes)?.cast()
        }
    };
    if !blob.bytes().is_empty() {
        match make(blob.bytes()) {
            Ok(library) => {
                let bytes = blob.bytes().len();
                BLOB.store(bytes as u64, Ordering::Relaxed);
                tracing::info!(bytes, mapped = matches!(blob, Blob::Mapped(_)), "host pipeline library loaded");
                if let Blob::Mapped(file) = &blob {
                    VIEW[1].store(file.len, Ordering::Relaxed);
                    VIEW[0].store(file.at.Value as usize, Ordering::Relaxed);
                    LOADED_AT.store(crate::host::now_ms(), Ordering::Relaxed);
                }
                return Some(Library {
                    library,
                    _blob: blob,
                    added: AtomicU64::new(0),
                    saving: RwLock::new(()),
                });
            }
            Err(e) => tracing::info!(error = %e, "host pipeline library rejected; starting an empty one"),
        }
    } else {
        tracing::info!("no host pipeline library yet; starting an empty one");
    }
    // The rejected bytes are let go (a mapped file is unmapped) before the
    // empty library is made: nothing reads them any more.
    drop(blob);
    let library = make(&[]).ok()?;
    Some(Library {
        library,
        _blob: Blob::None,
        added: AtomicU64::new(0),
        saving: RwLock::new(()),
    })
}

/// A pipeline's name in the library: the hash of what its host
/// description holds.
pub(crate) fn name(kind: &str, root: &[u8], code: &[&[u8]], state: &str) -> String {
    let mut h = blake3::Hasher::new();
    for part in [kind.as_bytes(), root].into_iter().chain(code.iter().copied()).chain([state.as_bytes()]) {
        h.update(&(part.len() as u64).to_le_bytes());
        h.update(part);
    }
    h.finalize().to_hex()[..32].to_owned()
}

/// The pipeline named `name`: loaded from the library by `load` if it is
/// there with the same description, else made by `create` and stored.
///
/// `load` may be asked twice: of the library, then of a warm worker's part ([`use_parts`]).
/// With [`probe_only`] nothing is made: what the library does not load is an error.
pub(crate) fn pipeline(
    name: &str,
    load: impl Fn(&ID3D12PipelineLibrary1, PCWSTR) -> windows::core::Result<ID3D12PipelineState>,
    create: impl FnOnce() -> windows::core::Result<ID3D12PipelineState>,
) -> windows::core::Result<ID3D12PipelineState> {
    let create = || {
        let _creating = crate::timeline::span("pipeline: create a PSO in the driver");
        let began = std::time::Instant::now();
        let made = create();
        spend(SPENT_CREATE_US, began);
        count(SPENT_CREATES, 1);
        made
    };
    let wide = HSTRING::from(name);
    let probing = PROBE.load(Ordering::Relaxed);
    let Some(library) = library().filter(|_| !STATIC_SAMPLERS.get()) else {
        if probing {
            // Without a library nothing can be said to be in it: missing, so that it is made.
            seen(if STATIC_SAMPLERS.get() { SEEN_UNKEPT } else { SEEN_MISSING });
            return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL));
        }
        seen(SEEN_UNKEPT);
        MADE.fetch_add(1, Ordering::Relaxed);
        return create();
    };
    let began = std::time::Instant::now();
    let loaded = {
        let mut loading = crate::timeline::span("pipeline: acquire library load guards");
        let _all = one_call();
        let _one = same_name(name);
        let _call = call("load", name);
        loading.next("pipeline: load a PSO from the driver library");
        load(&library.library, PCWSTR(wide.as_ptr()))
    };
    spend(SPENT_LOAD_US, began);
    count(SPENT_LOADS, 1);
    // The load read the library's file (see `trim`).
    LOADED_AT.store(crate::host::now_ms(), Ordering::Relaxed);
    TRIMMED.store(false, Ordering::Relaxed);
    let refused = match loaded {
        Ok(pso) => {
            seen(SEEN_LOADED);
            LOADED.fetch_add(1, Ordering::Relaxed);
            let ms = began.elapsed().as_millis() as u64;
            if ms >= SLOW_LOAD_MS {
                SLOW_LOADS.fetch_add(1, Ordering::Relaxed);
                SLOW_LOADS_MS.fetch_add(ms, Ordering::Relaxed);
            }
            crate::host::trail(|| {
                let label = LABEL.with(|l| l.borrow().clone());
                format!("pipeline library: loaded {label} in {:.1} ms", began.elapsed().as_secs_f64() * 1e3)
            });
            return Ok(pso);
        }
        Err(e) => e,
    };
    if probing {
        seen(SEEN_MISSING);
        count(SPENT_MISSING, 1);
        return Err(refused);
    }
    // What a warm worker compiled and kept as a part is loaded from there and stored, not
    // compiled again (`VICTORY_WARM_ONCE=1`; no parts otherwise).
    if let Some(pso) = from_part(name, &wide, &load) {
        seen(SEEN_PART);
        store(library, name, &wide, &pso);
        return Ok(pso);
    }
    // Compiled outside any lock: compiles take up to seconds.
    let pso = {
        let _call = call("make", name);
        create()?
    };
    seen(SEEN_MADE);
    MADE.fetch_add(1, Ordering::Relaxed);
    MADE_HERE.set(true);
    crate::host::trail(|| {
        let label = LABEL.with(|l| l.borrow().clone());
        format!(
            "pipeline library: made {label} in {:.1} ms (the library did not load it: {refused})",
            began.elapsed().as_secs_f64() * 1e3
        )
    });
    store(library, name, &wide, &pso);
    Ok(pso)
}

/// Stores `pso` in the library under `name`.
fn store(library: &Library, name: &str, wide: &HSTRING, pso: &ID3D12PipelineState) {
    let began = std::time::Instant::now();
    let mut storing = crate::timeline::span("pipeline: acquire library store guards");
    let _all = one_call();
    let _stores = library.saving.read().unwrap_or_else(|e| e.into_inner());
    let _call = call("store", name);
    storing.next("pipeline: store a PSO in the driver library");
    // SAFETY: a live pipeline; a name already stored (a description that
    // differs) is refused, which leaves the library as it was.
    if unsafe { library.library.StorePipeline(PCWSTR(wide.as_ptr()), pso) }.is_ok() {
        library.added.fetch_add(1, Ordering::Relaxed);
        count(SPENT_STORES, 1);
        if let Some(names) = STORED.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            names.push(name.to_owned());
        }
    }
    spend(SPENT_STORE_US, began);
}

/// A library a `victory warm` worker serialised ([`save_part`]): the pipelines it compiled.
struct Part {
    library: ID3D12PipelineLibrary1,
    /// The bytes the library was made from: they must outlive it.
    _blob: Blob,
}

// SAFETY: as for `Library`: D3D12 objects are free-threaded, and loads of one name are
// serialised by `same_name`.
unsafe impl Send for Part {}
// SAFETY: as above.
unsafe impl Sync for Part {}

/// The parts this process loads from ([`use_parts`]) and, by pipeline name, which holds it.
struct Parts {
    parts: Vec<Part>,
    by_name: std::collections::HashMap<String, usize>,
}

static PARTS: OnceLock<Parts> = OnceLock::new();
/// The names stored in the library since [`record_stored`]; `None`: not kept.
static STORED: Mutex<Option<Vec<String>>> = Mutex::new(None);

const PART_EXTENSION: &str = "part";
const NAMES_EXTENSION: &str = "names";

/// Opens every part in `dir` (`*.part` with its `*.names`, both written by [`save_part`]) so that
/// [`pipeline`] loads from them what the library does not hold, instead of compiling it. Once
/// per process; how many parts the host took (one of another driver or adapter is left out, and
/// its pipelines are compiled as without parts).
pub(crate) fn use_parts(dir: &std::path::Path) -> usize {
    let parts = PARTS.get_or_init(|| {
        let mut all = Parts { parts: Vec::new(), by_name: std::collections::HashMap::new() };
        let Some(device) = crate::host::host().and_then(|h| h.device.cast::<ID3D12Device1>().ok()) else {
            return all;
        };
        let Ok(entries) = std::fs::read_dir(dir) else { return all };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == PART_EXTENSION))
            .collect();
        files.sort();
        for path in files {
            // (The names are written first: a part without them is one being written.)
            let Ok(names) = std::fs::read_to_string(path.with_extension(NAMES_EXTENSION)) else { continue };
            let blob = Blob::at(&path);
            if blob.bytes().is_empty() {
                continue;
            }
            // SAFETY: the bytes outlive the library (kept beside it, and never dropped).
            let made: windows::core::Result<ID3D12PipelineLibrary1> =
                unsafe { device.CreatePipelineLibrary::<ID3D12PipelineLibrary>(blob.bytes()) }.and_then(|l| l.cast());
            let Ok(library) = made else {
                tracing::info!(part = %path.display(), "a warm part the host rejects is left out");
                continue;
            };
            let at = all.parts.len();
            for name in names.lines().filter(|l| !l.is_empty()) {
                all.by_name.insert(name.to_owned(), at);
            }
            all.parts.push(Part { library, _blob: blob });
        }
        tracing::info!(parts = all.parts.len(), pipelines = all.by_name.len(), "warm parts opened");
        all
    });
    parts.parts.len()
}

/// The pipeline `name` from the part that holds it, if one does and the host loads it there
/// (the same description, driver and adapter).
fn from_part(
    name: &str,
    wide: &HSTRING,
    load: &impl Fn(&ID3D12PipelineLibrary1, PCWSTR) -> windows::core::Result<ID3D12PipelineState>,
) -> Option<ID3D12PipelineState> {
    let parts = PARTS.get()?;
    let part = parts.parts.get(*parts.by_name.get(name)?)?;
    let began = std::time::Instant::now();
    let _one = same_name(name);
    let _call = call("load from a part", name);
    let loaded = load(&part.library, PCWSTR(wide.as_ptr())).ok();
    spend(SPENT_PART_LOAD_US, began);
    if loaded.is_some() {
        count(SPENT_PART_LOADS, 1);
    }
    loaded
}

/// From now on the names of the pipelines stored in this process's library are kept, for
/// [`save_part`].
pub(crate) fn record_stored() {
    *STORED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Vec::new());
}

/// Writes this process's library out as a part at `path` (`*.part`), with the names stored since
/// [`record_stored`] beside it (`*.names`): what a `victory warm` worker compiled, for the
/// library process to load and store instead of compiling it again. Nothing is written when
/// nothing was stored. False when there is no library or the files could not be written; the
/// part's name appears only once it is whole.
pub(crate) fn save_part(path: &std::path::Path) -> bool {
    let Some(library) = library() else { return false };
    // No store between asking the size and writing.
    let _alone = library.saving.write().unwrap_or_else(|e| e.into_inner());
    let names = STORED.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    if names.is_empty() {
        return true;
    }
    if let Some(dir) = path.parent()
        && let Err(e) = std::fs::create_dir_all(dir)
    {
        tracing::warn!(error = %e, "warm part not saved");
        return false;
    }
    let tmp = path.with_extension("tmp");
    // SAFETY: a plain query.
    let size = unsafe { library.library.GetSerializedSize() };
    let began = std::time::Instant::now();
    let _call = call("serialise", "a warm part");
    let written = serialise(&library.library, &tmp, size)
        .and_then(|()| write_atomically(&path.with_extension(NAMES_EXTENSION), names.join("\n").as_bytes()))
        .and_then(|()| std::fs::rename(&tmp, path));
    spend(SPENT_SERIALISE_US, began);
    match written {
        Ok(()) => {
            count(SPENT_SERIALISED_BYTES, size as u64);
            true
        }
        Err(e) => {
            tracing::warn!(error = %e, "warm part not saved");
            let _ = std::fs::remove_file(&tmp);
            false
        }
    }
}

/// What a save now would write: host pipelines added to the library since its
/// last save, and whether the early list has keys it does not hold on disk.
pub(crate) fn pending() -> (u64, bool) {
    let added = library().map_or(0, |l| l.added.load(Ordering::Relaxed));
    (added, USED_CHANGED.load(Ordering::Relaxed))
}

/// Keys in the early list now (this run's and the earlier runs').
pub(crate) fn early_count() -> usize {
    used().as_ref().map_or(0, HashSet::len)
}

/// Writes the library and the early list if pipelines were added since the
/// last save and `SAVE_EVERY` has passed (or `now`). False when there is no
/// library or folder, or what was to be written was not: `victory warm`'s
/// library processes count what they made as kept only on true.
pub(crate) fn save(now: bool) -> bool {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    const SAVE_EVERY: std::time::Duration = std::time::Duration::from_secs(20);
    let (Some(dir), Some(library)) = (DIR.get(), library()) else { return false };
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if !now && last.is_some_and(|t| t.elapsed() < SAVE_EVERY) {
            return true;
        }
        *last = Some(std::time::Instant::now());
    }
    let _saving = crate::timeline::span("pipeline: save the library and early list");
    if let Err(e) = std::fs::create_dir_all(dir) {
        tracing::warn!(error = %e, "host pipeline library not saved");
        return false;
    }
    let tmp = dir.join(LIBRARY_FILE).with_extension("tmp");
    // The bytes of the library written to `tmp`; 0 when no pipeline was
    // added: the library on disk is then what it was, and only the early
    // list is written (a title pipeline first drawn with wrote all 1,352 MB
    // of the library again: run 60's second save).
    let bytes = {
        let _all = one_call();
        // No store between asking the size and writing; loads go on.
        let _alone = library.saving.write().unwrap_or_else(|e| e.into_inner());
        let added = library.added.load(Ordering::Relaxed);
        if !USED_CHANGED.swap(false, Ordering::Relaxed) && added == 0 {
            return true;
        }
        if added == 0 {
            0
        } else {
            // SAFETY: a plain query.
            let size = unsafe { library.library.GetSerializedSize() };
            let _call = call("serialise", "the whole library");
            let _writing = crate::timeline::span("pipeline: serialize the library to disk");
            let began = std::time::Instant::now();
            let serialised = serialise(&library.library, &tmp, size);
            spend(SPENT_SERIALISE_US, began);
            if let Err(e) = serialised {
                tracing::warn!(error = %e, "host pipeline library not serialised");
                let _ = std::fs::remove_file(&tmp);
                return false;
            }
            count(SPENT_SERIALISED_BYTES, size as u64);
            library.added.store(0, Ordering::Relaxed);
            SAVED.store(size as u64, Ordering::Relaxed);
            size
        }
    };
    // Through `used`: a process that asked for none yet (`victory shaders`)
    // must not write the earlier runs' list over with nothing.
    let used: Vec<String> = used().iter().flatten().cloned().collect();
    let library_written = if bytes > 0 { replace_library(dir, &tmp) } else { Ok(()) };
    if bytes > 0 && library_written.is_ok() {
        // In place unless the system refused and the new one waits beside it.
        let in_place = !dir.join(NEXT_FILE).exists();
        if in_place && VIEW[0].load(Ordering::Relaxed) != 0 {
            REPLACED[1].store(crate::host::now_ms(), Ordering::Relaxed);
            REPLACED[0].fetch_add(1, Ordering::Relaxed);
        }
        crate::host::trail(|| {
            format!(
                "pipeline library: saved {bytes} bytes, {}",
                if in_place { "renamed over the library's file" } else { "left beside the library's file for the next start" }
            )
        });
    }
    let slow: Vec<String> = slow_ones().iter().flatten().map(|(key, ms)| format!("{key} {ms}")).collect();
    let written = library_written
        .and_then(|()| write_atomically(&dir.join(SLOW_FILE), slow.join("\n").as_bytes()))
        .and_then(|()| write_atomically(&dir.join(EARLY_FILE), used.join("\n").as_bytes()));
    match written {
        Ok(()) => {
            tracing::info!(
                bytes,
                early = used.len(),
                made = MADE.load(Ordering::Relaxed),
                loaded = LOADED.load(Ordering::Relaxed),
                started_early = EARLY.load(Ordering::Relaxed),
                slow_loads = SLOW_LOADS.load(Ordering::Relaxed),
                slow_loads_ms = SLOW_LOADS_MS.load(Ordering::Relaxed),
                "host pipeline library saved"
            );
            true
        }
        Err(e) => {
            tracing::warn!(error = %e, "host pipeline library not saved");
            false
        }
    }
}

/// Writes the library's `size` serialised bytes to the file `tmp`: through
/// a mapping of that file, so that the bytes are the file's pages and not
/// 1.3 GB more of the process's own memory for the seconds a save takes;
/// through a buffer where the file cannot be mapped (and with
/// `VICTORY_LIBRARY_MAP=0`).
fn serialise(library: &ID3D12PipelineLibrary1, tmp: &std::path::Path, size: usize) -> std::io::Result<()> {
    let failed = |e: windows::core::Error| std::io::Error::other(e.to_string());
    if mapped()
        && let Some(mut file) = Mapped::create(tmp, size)
    {
        // SAFETY: a buffer of the size the library asks for.
        return unsafe { library.Serialize(file.bytes_mut()) }.map_err(failed);
    }
    let mut bytes = vec![0u8; size];
    // SAFETY: a buffer of the size the library asks for.
    unsafe { library.Serialize(&mut bytes) }.map_err(failed)?;
    std::fs::write(tmp, &bytes)
}

/// Renames the written library `tmp` over the library's file in `dir`. This
/// run may have that file mapped: Windows 11 replaces a mapped file, and
/// the mapping goes on reading the old one for as long as a handle on it
/// is open ([`holds`]; with none, only the pages in memory at that moment
/// stay: the rest read as zeros). Where a system refuses, the new library
/// is left beside it as [`NEXT_FILE`] for the next start.
fn replace_library(dir: &std::path::Path, tmp: &std::path::Path) -> std::io::Result<()> {
    std::fs::rename(tmp, dir.join(LIBRARY_FILE)).or_else(|_| std::fs::rename(tmp, dir.join(NEXT_FILE)))
}

/// Writes `bytes` to a temporary file beside `path`, then renames it over
/// `path`: a reader never sees a part. Serialised so concurrent worker and
/// shutdown saves do not race on the same staging file or target rename.
fn write_atomically(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::sync::atomic::AtomicU64;
    static WRITING: Mutex<()> = Mutex::new(());
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let _guard = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".tmp-{}-{n}", std::process::id()));
    let tmp = path.with_file_name(name);
    let res = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// How long each title pipeline that took long to make took, in ms (beside
/// the early list; a key may be there more than once).
const SLOW_FILE: &str = "slow-pipelines.txt";
/// A pipeline that takes this long is one ([`slow`]).
pub(crate) const SLOW_MS: u64 = 1000;
static SLOW: Mutex<Option<std::collections::HashMap<String, u64>>> = Mutex::new(None);

fn slow_ones() -> std::sync::MutexGuard<'static, Option<std::collections::HashMap<String, u64>>> {
    let mut slow = SLOW.lock().unwrap_or_else(|e| e.into_inner());
    if slow.is_none() {
        let listed = DIR.get().and_then(|d| std::fs::read_to_string(d.join(SLOW_FILE)).ok()).unwrap_or_default();
        *slow = Some(
            listed
                .lines()
                .filter_map(|l| l.split_once(' '))
                .filter_map(|(key, ms)| Some((key.to_owned(), ms.parse().ok()?)))
                .collect(),
        );
    }
    slow
}

/// Whether making the title pipeline with `key` took [`SLOW_MS`] in this or
/// an earlier run.
pub(crate) fn slow(key: &str) -> bool {
    slow_ones().as_ref().is_some_and(|s| s.contains_key(key))
}

/// The title pipeline with `key` took `ms` to make.
pub(crate) fn note_time(key: &str, ms: u64) {
    if ms < SLOW_MS {
        return;
    }
    let mut slow = slow_ones();
    let known = slow.get_or_insert_default().entry(key.to_owned()).or_insert(0);
    if ms > *known {
        *known = ms;
        // With the next save of the early list.
        USED_CHANGED.store(true, Ordering::Relaxed);
    }
}

/// Title pipeline keys requested by draws or dispatches (this run and the last).
static USED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static USED_CHANGED: AtomicBool = AtomicBool::new(false);

fn used() -> std::sync::MutexGuard<'static, Option<HashSet<String>>> {
    let mut used = USED.lock().unwrap_or_else(|e| e.into_inner());
    if used.is_none() {
        let listed = DIR
            .get()
            .and_then(|d| std::fs::read_to_string(d.join(EARLY_FILE)).ok())
            .unwrap_or_default();
        let set: HashSet<String> = listed.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect();
        tracing::info!(pipelines = set.len(), "title pipelines to start early");
        if crate::rootlayout::on() {
            let _ = LISTED.set(set.clone());
        }
        *used = Some(set);
    }
    used
}

/// Whether the title pipeline with `key` was requested in this or an earlier run.
///
/// `VICTORY_EARLY_ALL=1`: every title pipeline is started at creation,
/// requested before or not, so that the driver's own cache holds it for
/// later runs.
pub(crate) fn wanted_early(key: &str) -> bool {
    static ALL: OnceLock<bool> = OnceLock::new();
    if *ALL.get_or_init(|| std::env::var_os("VICTORY_EARLY_ALL").is_some_and(|v| v == "1")) {
        return true;
    }
    used().as_ref().is_some_and(|s| s.contains(key))
}

/// A draw or dispatch requested the title pipeline with `key`.
pub(crate) fn note_used(key: &str) {
    let mut used = used();
    let set = used.get_or_insert_with(HashSet::new);
    if set.len() < EARLY_MAX && set.insert(key.to_owned()) {
        USED_CHANGED.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_change_with_what_goes_into_the_pipeline() {
        let a = name("graphics", b"root", &[b"vs", b"ps"], "state");
        assert_eq!(a, name("graphics", b"root", &[b"vs", b"ps"], "state"));
        assert_ne!(a, name("graphics", b"root", &[b"vs", b"ps2"], "state"));
        assert_ne!(a, name("graphics", b"root", &[b"vs", b"ps"], "state2"));
        assert_ne!(a, name("graphics", b"root2", &[b"vs", b"ps"], "state"));
        assert_ne!(a, name("mesh", b"root", &[b"vs", b"ps"], "state"));
        // Parts do not run into each other.
        assert_ne!(a, name("graphics", b"root", &[b"vsp", b"s"], "state"));
    }

    /// A pipeline with static samplers is made, not looked up in the library
    /// (with or without a host); the guard gives the setting back.
    #[test]
    fn pipelines_with_static_samplers_skip_the_library() {
        let looked = std::cell::Cell::new(false);
        {
            let _guard = with_static_samplers(true);
            let made = pipeline(
                "with static samplers",
                |_, _| {
                    looked.set(true);
                    Err(windows::core::Error::empty())
                },
                || Err(windows::core::Error::empty()),
            );
            assert!(made.is_err());
            assert!(!looked.get(), "the library was asked");
            {
                let _inner = with_static_samplers(false);
                assert!(!STATIC_SAMPLERS.get());
            }
            assert!(STATIC_SAMPLERS.get());
        }
        assert!(!STATIC_SAMPLERS.get());
    }

    #[test]
    fn a_rejected_blob_gives_an_empty_library() {
        let Some(device) = crate::host::host().and_then(|h| h.device.cast::<ID3D12Device1>().ok()) else {
            return; // no host GPU here
        };
        let library = open(&device, Blob::Held(b"not a pipeline library".repeat(16))).expect("an empty library");
        // SAFETY: a plain query on a live library.
        assert!(unsafe { library.library.GetSerializedSize() } > 0);
        assert!(matches!(library._blob, Blob::None));
    }

    /// A mapped file reads as the file's bytes, a file written through a
    /// mapping holds what was written, and the library's file can be
    /// replaced while it is mapped (or the new one waits as the next).
    #[test]
    fn the_library_file_is_mapped_and_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(LIBRARY_FILE);
        assert!(matches!(Blob::of(dir.path()), Blob::None), "no file yet");
        std::fs::write(&path, b"").unwrap();
        assert!(matches!(Blob::of(dir.path()), Blob::None), "an empty file");
        let old: Vec<u8> = (0..200_000u32).map(|i| i as u8).collect();
        std::fs::write(&path, &old).unwrap();
        let blob = Blob::of(dir.path());
        assert!(matches!(blob, Blob::Mapped(_)) || !mapped());
        assert_eq!(blob.bytes(), &old[..]);
        // A save while the old file is mapped.
        let tmp = path.with_extension("tmp");
        let new: Vec<u8> = (0..300_000u32).map(|i| (i * 7) as u8).collect();
        {
            let mut file = Mapped::create(&tmp, new.len()).expect("a new file, mapped");
            file.bytes_mut().copy_from_slice(&new);
        }
        assert_eq!(std::fs::read(&tmp).unwrap(), new);
        replace_library(dir.path(), &tmp).unwrap();
        assert!(!tmp.exists());
        // The mapping still reads the old library.
        assert_eq!(blob.bytes(), &old[..]);
        drop(blob);
        // The next start reads the new one, wherever the save left it.
        assert_eq!(Blob::of(dir.path()).bytes(), &new[..]);
        assert!(!dir.path().join(NEXT_FILE).exists());
    }

    /// The bytes at `at` of the pattern the test below writes.
    fn pattern(at: usize, out: &mut [u8]) {
        for (i, word) in out.chunks_exact_mut(4).enumerate() {
            let v = ((at / 4 + i) as u32).wrapping_mul(2_654_435_761).wrapping_add(1);
            word.copy_from_slice(&v.to_le_bytes());
        }
    }

    /// A file of `len` bytes (whole MiB) of [`pattern`], written past the
    /// system's cache: none of its pages is in memory afterwards. False
    /// where the folder's file system does not take such writes.
    fn write_uncached(path: &std::path::Path, len: usize) -> bool {
        use std::io::Write;
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH
        const UNCACHED: u32 = 0x2000_0000 | 0x8000_0000;
        const CHUNK: usize = 1 << 20;
        let Ok(mut file) = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .custom_flags(UNCACHED)
            .open(path)
        else {
            return false;
        };
        // Such writes want a buffer on a sector boundary.
        let mut store = vec![0u8; CHUNK + 4096];
        let start = store.as_ptr().align_offset(4096);
        for at in (0..len).step_by(CHUNK) {
            let chunk = &mut store[start..start + CHUNK];
            pattern(at, chunk);
            if file.write_all(chunk).is_err() {
                return false;
            }
        }
        true
    }

    /// The device loss of runs 72, 73 and 82: the library's file is
    /// replaced while it is mapped, and pages of the mapping that were not
    /// in memory then are read afterwards (in the runs: pages the trim let
    /// go and Windows gave to something else). With the file's handle kept
    /// open they still read as the old file. (With it closed, as before,
    /// all but the first few read as zeros on the PC this was found on.)
    #[test]
    fn a_replaced_library_file_still_reads_from_the_disk() {
        const LEN: usize = 8 << 20;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(LIBRARY_FILE);
        if !write_uncached(&path, LEN) {
            return; // no uncached writes here: nothing to show
        }
        let mapped = Mapped::open_holding(&path, true).expect("the file, mapped");
        // A save: the new library, renamed over the mapped one.
        let tmp = path.with_extension("tmp");
        {
            let mut file = Mapped::create(&tmp, LEN).expect("a new file, mapped");
            file.bytes_mut().fill(0xEE);
        }
        replace_library(dir.path(), &tmp).unwrap();
        // Every page of the old mapping, read for the first time now.
        let mut expected = vec![0u8; 4096];
        for (page, bytes) in mapped.bytes().chunks(4096).enumerate() {
            pattern(page * 4096, &mut expected);
            assert!(bytes == &expected[..], "page {page} of the replaced library no longer reads as the old file");
        }
    }

    /// What `victory warm`'s library processes do, and what a run then
    /// finds: a pipeline stored in a library, saved as a save writes it
    /// (serialised into a new file, renamed over the library's file), is
    /// loaded from the file by the next start, as the library a run opens.
    #[test]
    fn a_stored_pipeline_is_loaded_from_the_saved_file() {
        let Some(device) = crate::host::host().and_then(|h| h.device.cast::<ID3D12Device1>().ok()) else {
            return; // no host GPU here
        };
        let dxc = match std::env::var_os("VICTORY_PC_DXC") {
            Some(p) => PathBuf::from(p),
            None => match victory_shader::emit::validator::Validator::default_path() {
                Some(v) => v.with_file_name("dxc.exe"),
                None => return,
            },
        };
        if !dxc.exists() {
            eprintln!("no PC dxc.exe; skipped");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let (hlsl, out) = (dir.path().join("cs.hlsl"), dir.path().join("cs.dxil"));
        std::fs::write(&hlsl, "RWByteAddressBuffer o : register(u0);\n[RootSignature(\"DescriptorTable(UAV(u0))\")]\n[numthreads(8, 1, 1)] void main(uint i : SV_DispatchThreadID) { o.Store(i * 4, i); }\n").unwrap();
        let built = std::process::Command::new(&dxc)
            .args(["-nologo", "-T", "cs_6_0", "-E", "main", "-Fo"])
            .arg(&out)
            .arg(&hlsl)
            .status()
            .unwrap();
        assert!(built.success(), "dxc failed");
        let code = std::fs::read(&out).unwrap();
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        let name = HSTRING::from(name("compute", b"", &[&code], ""));
        let library = open(&device, Blob::None).expect("an empty library");
        // SAFETY: the description points at live data.
        let pso: ID3D12PipelineState = unsafe { device.CreateComputePipelineState(&desc) }.expect("made");
        // SAFETY: a live pipeline and library.
        unsafe { library.library.StorePipeline(PCWSTR(name.as_ptr()), &pso) }.expect("stored");
        // SAFETY: a plain query.
        let size = unsafe { library.library.GetSerializedSize() };
        let tmp = dir.path().join(LIBRARY_FILE).with_extension("tmp");
        serialise(&library.library, &tmp, size).unwrap();
        replace_library(dir.path(), &tmp).unwrap();
        drop(library);
        let reopened = open(&device, Blob::of(dir.path())).expect("the saved library");
        assert!(!matches!(reopened._blob, Blob::None), "the host refused the saved file");
        // SAFETY: as above.
        let loaded: windows::core::Result<ID3D12PipelineState> =
            unsafe { reopened.library.LoadComputePipeline(PCWSTR(name.as_ptr()), &desc) };
        assert!(loaded.is_ok(), "the saved pipeline did not load: {loaded:?}");
        // A name never stored does not load: the load above came from the file.
        let other = HSTRING::from("not stored");
        // SAFETY: as above.
        let missing: windows::core::Result<ID3D12PipelineState> =
            unsafe { reopened.library.LoadComputePipeline(PCWSTR(other.as_ptr()), &desc) };
        assert!(missing.is_err());
    }

    /// What `VICTORY_WARM_ONCE=1` rests on: a pipeline a worker compiled and serialised in its
    /// own library (a part) is loaded from that part by another library's owner, stored there,
    /// and loads from that library's saved file. (Two libraries of one device here; the warm
    /// step's are in two processes, which only a warm run shows.)
    #[test]
    fn a_pipeline_goes_from_a_part_into_the_library() {
        let Some(device) = crate::host::host().and_then(|h| h.device.cast::<ID3D12Device1>().ok()) else {
            return; // no host GPU here
        };
        let dxc = match std::env::var_os("VICTORY_PC_DXC") {
            Some(p) => PathBuf::from(p),
            None => match victory_shader::emit::validator::Validator::default_path() {
                Some(v) => v.with_file_name("dxc.exe"),
                None => return,
            },
        };
        if !dxc.exists() {
            eprintln!("no PC dxc.exe; skipped");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let (hlsl, out) = (dir.path().join("cs.hlsl"), dir.path().join("cs.dxil"));
        std::fs::write(&hlsl, "RWByteAddressBuffer o : register(u0);\n[RootSignature(\"DescriptorTable(UAV(u0))\")]\n[numthreads(4, 1, 1)] void main(uint i : SV_DispatchThreadID) { o.Store(i * 4, i + 7); }\n").unwrap();
        let built = std::process::Command::new(&dxc)
            .args(["-nologo", "-T", "cs_6_0", "-E", "main", "-Fo"])
            .arg(&out)
            .arg(&hlsl)
            .status()
            .unwrap();
        assert!(built.success(), "dxc failed");
        let code = std::fs::read(&out).unwrap();
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        let name = HSTRING::from(name("compute", b"", &[&code], "part"));
        // The worker: compiled, stored in its own library, serialised as a part.
        let part_file = dir.path().join("1-0.part");
        {
            let worker = open(&device, Blob::None).expect("an empty library");
            // SAFETY: the description points at live data.
            let pso: ID3D12PipelineState = unsafe { device.CreateComputePipelineState(&desc) }.expect("made");
            // SAFETY: a live pipeline and library.
            unsafe { worker.library.StorePipeline(PCWSTR(name.as_ptr()), &pso) }.expect("stored");
            // SAFETY: a plain query.
            let size = unsafe { worker.library.GetSerializedSize() };
            serialise(&worker.library, &part_file, size).unwrap();
        }
        // The library process: loaded from the part, stored in the library, saved.
        {
            let part = open(&device, Blob::at(&part_file)).expect("the part");
            assert!(!matches!(part._blob, Blob::None), "the host refused the part");
            // SAFETY: as above.
            let loaded: ID3D12PipelineState =
                unsafe { part.library.LoadComputePipeline(PCWSTR(name.as_ptr()), &desc) }.expect("loaded from the part");
            let library = open(&device, Blob::None).expect("an empty library");
            // SAFETY: as above.
            unsafe { library.library.StorePipeline(PCWSTR(name.as_ptr()), &loaded) }
                .expect("a pipeline loaded from a part is stored in another library");
            // SAFETY: a plain query.
            let size = unsafe { library.library.GetSerializedSize() };
            let tmp = dir.path().join(LIBRARY_FILE).with_extension("tmp");
            serialise(&library.library, &tmp, size).unwrap();
            replace_library(dir.path(), &tmp).unwrap();
        }
        // A run: the library's file alone.
        let reopened = open(&device, Blob::of(dir.path())).expect("the saved library");
        assert!(!matches!(reopened._blob, Blob::None), "the host refused the saved file");
        // SAFETY: as above.
        let loaded: windows::core::Result<ID3D12PipelineState> =
            unsafe { reopened.library.LoadComputePipeline(PCWSTR(name.as_ptr()), &desc) };
        assert!(loaded.is_ok(), "the pipeline did not load from the library: {loaded:?}");
    }

    /// The bits a thread's library calls leave are taken once.
    #[test]
    fn what_a_thread_saw_is_taken_once() {
        let _ = take_seen();
        seen(SEEN_LOADED);
        seen(SEEN_MISSING);
        assert_eq!(take_seen(), SEEN_LOADED | SEEN_MISSING);
        assert_eq!(take_seen(), 0);
        // A pipeline with static samplers that skips the library is one never kept.
        let _guard = with_static_samplers(true);
        let _ = pipeline("never kept", |_, _| Err(windows::core::Error::empty()), || Err(windows::core::Error::empty()));
        assert_eq!(take_seen(), SEEN_UNKEPT);
    }

    #[test]
    fn the_work_counted_has_a_name_each() {
        let all = spent();
        assert_eq!(all.len(), SPENT.len());
        assert_eq!(all[SPENT_SERIALISED_BYTES].0, "serialised_bytes");
        assert_eq!(all[SPENT_MISSING].0, "missing");
        assert_eq!(all[SPENT_OPEN_US].0, "open_us");
        assert_eq!(all[SPENT_PART_LOAD_US].0, "part_load_us");
        assert_eq!(all[SPENT_PART_LOADS].0, "part_loads");
        assert_eq!((all[SPENT_LOAD_US].0, all[SPENT_LOADS].0), ("load_us", "loads"));
        assert_eq!((all[SPENT_CREATE_US].0, all[SPENT_CREATES].0), ("create_us", "creates"));
        assert_eq!((all[SPENT_STORE_US].0, all[SPENT_STORES].0), ("store_us", "stores"));
        assert_eq!(all[SPENT_SERIALISE_US].0, "serialise_us");
    }

    #[test]
    fn concurrent_write_atomically_never_fails_or_truncates() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("host-pipelines.bin");
        let threads: Vec<_> = (0..4)
            .map(|t| {
                let target = target.clone();
                std::thread::spawn(move || {
                    let payload = vec![b'a' + t as u8; 4096];
                    for _ in 0..30 {
                        write_atomically(&target, &payload).unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let final_bytes = std::fs::read(&target).unwrap();
        assert_eq!(final_bytes.len(), 4096);
        assert!(final_bytes.iter().all(|&b| b == final_bytes[0]));
    }
}
