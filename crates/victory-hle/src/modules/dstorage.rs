//! The console's DirectStorage (`XCRDAPI.dll`): a factory that opens files
//! and creates request queues and status arrays the title polls. Its
//! interfaces have grown since 2020 (new interface ids, new slots); the
//! slots here are the ones the title calls, read from its call
//! sites. Slots nobody has needed yet log their offset.
//!
//! A request starts once it is submitted, not before: the title maps the
//! pages a batch is read into, and fills in their page lists, in its own
//! submit (`submit`).
//!
//! Submitted requests of every queue run on one pool of workers, as the
//! console's hardware runs them: in parallel, started in queue order,
//! queues served by weighted round robin over their priorities (about 10x
//! per level, counted in bytes), with at most the staging buffer's worth of
//! compressed source in flight. Each request reads its source (a file or
//! memory), inflates zlib data and/or unpacks BCPack data, and writes the
//! destination (an address, or physical pages). Completion is what stays
//! in order: a status entry is written once every request enqueued before
//! it on its queue has finished, with the first failure (in queue order)
//! since the previous status entry, or success.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::{CStr, c_char, c_void};
use std::os::windows::fs::FileExt;
use std::os::windows::io::FromRawHandle;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};

use victory_formats::bcpack::{self, Tables};

use super::xasync::{E_INVALIDARG, E_NOTIMPL, E_PENDING};
use super::xgameruntime::{Guid, HRESULT, Methods, Object, S_OK, add_ref, missing, put};
use crate::{HleModule, hle_export};

/// The factory interface the title asks for.
const FACTORY: Guid = Guid::new(
    0x6295_9d11,
    0xd45f,
    0x4884,
    [0xa0, 0xa3, 0xf7, 0x86, 0x2e, 0xa2, 0x43, 0xae],
);
const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_HANDLE_EOF)`: the source ends early.
const END_OF_FILE: HRESULT = 0x8007_0026_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_INVALID_DATA)`: a bad compressed stream.
const INVALID_DATA: HRESULT = 0x8007_000D_u32 as i32;

type Out = *mut *mut c_void;

static FACTORY_OBJECT: Object = Object::new("dstorage factory", &FACTORY_VTABLE);

pub extern "system" fn DStorageGetFactory(iid: *const Guid, out: Out) -> HRESULT {
    // SAFETY: the title passes a GUID (null tolerated).
    match unsafe { iid.as_ref() } {
        Some(&iid) if iid == FACTORY => {
            put(out, std::ptr::from_ref(&FACTORY_OBJECT).cast_mut().cast())
        }
        iid => {
            tracing::warn!(iid = ?iid.map(Guid::to_string), "DStorageGetFactory: unknown interface");
            E_NOINTERFACE
        }
    }
}

/// One of our objects with state: the runtime's object header (method
/// table first), a reference count, then `T`.
#[repr(C)]
struct Instance<T> {
    base: Object,
    refs: AtomicU32,
    state: T,
}

impl<T> Instance<T> {
    fn create(base: Object, state: T) -> *mut c_void {
        Box::into_raw(Box::new(Instance {
            base,
            refs: AtomicU32::new(1),
            state,
        }))
        .cast()
    }
}

extern "system" fn add_ref_instance<T>(this: *const Instance<T>) -> u32 {
    // SAFETY: an instance we created and the title still holds.
    unsafe { &*this }.refs.fetch_add(1, Ordering::Relaxed) + 1
}

extern "system" fn release<T>(this: *mut Instance<T>) -> u32 {
    // SAFETY: as above.
    let left = unsafe { &*this }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: the last reference; created by `Instance::create`.
        drop(unsafe { Box::from_raw(this) });
    }
    left
}

fn iid_text(iid: *const Guid) -> String {
    // SAFETY: the title passes a GUID (null tolerated).
    unsafe { iid.as_ref() }.map_or_else(|| "null".into(), Guid::to_string)
}

/// `HRESULT_FROM_WIN32` of a host error.
fn from_win32(error: &std::io::Error) -> HRESULT {
    error
        .raw_os_error()
        .map_or(E_INVALIDARG, |e| (0x8007_0000 | (e as u32 & 0xffff)) as i32)
}

// The factory.

type Factory = *const Object;

/// Opens `path` for reading; the file object owns the handle.
extern "system" fn open_file(_: Factory, path: *const u16, iid: *const Guid, out: Out) -> HRESULT {
    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_SHARE_READ: u32 = 1;
    const OPEN_EXISTING: u32 = 3;
    if path.is_null() {
        return E_INVALIDARG;
    }
    // Goes through `files`, so paths on our virtual drives work too.
    let handle = super::files::CreateFileW(
        path,
        GENERIC_READ,
        FILE_SHARE_READ,
        std::ptr::null(),
        OPEN_EXISTING,
        0,
        std::ptr::null_mut(),
    );
    // SAFETY: the title passes a NUL-terminated path.
    let name = unsafe {
        let len = (0..).take_while(|&i| *path.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(path, len))
    };
    if handle as isize == -1 {
        let error = std::io::Error::last_os_error();
        tracing::warn!(path = name, %error, "dstorage: opening a file failed");
        return from_win32(&error);
    }
    let kept = name.clone();
    tracing::info!(path = name, iid = iid_text(iid), "dstorage: file opened");
    // SAFETY: a handle we just opened and nobody else owns.
    let file = unsafe { std::fs::File::from_raw_handle(handle) };
    let identity = store::identity(&file).map(|(size, modified)| (kept.clone(), size, modified));
    let files = Files::new(file, Io::chosen());
    let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), File { files, identity });
    if stream_log::on() {
        stream_log::line(format_args!("F\t{:x}\t{kept}", file as usize));
    }
    WALLS_FILES.lock().unwrap_or_else(|e| e.into_inner()).push((file as usize, kept));
    put(out, file)
}

/// `(capacity, name, iid, out)`.
extern "system" fn create_status_array(
    _: Factory,
    capacity: u32,
    name: *const c_char,
    iid: *const Guid,
    out: Out,
) -> HRESULT {
    tracing::info!(
        capacity,
        name = text(name),
        iid = iid_text(iid),
        "dstorage: status array"
    );
    let entries = (0..capacity).map(|_| AtomicI32::new(S_OK)).collect();
    let written = (0..capacity).map(|_| AtomicU64::new(0)).collect();
    let array = Instance::create(
        Object::new("dstorage status array", &STATUS_VTABLE),
        StatusArray { entries, written },
    );
    put(out, array)
}

/// The queue's description: as in 2020 (source type, capacity, priority,
/// name), plus a field the title sets to 1.
#[repr(C)]
struct QueueDesc {
    source_type: u64,
    capacity: u16,
    priority: i8,
    name: *const c_char,
    unknown: u64,
}

extern "system" fn create_queue(
    _: Factory,
    desc: *const QueueDesc,
    iid: *const Guid,
    out: Out,
) -> HRESULT {
    // SAFETY: the title passes its description (null tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    let name = text(desc.name);
    tracing::info!(
        source = desc.source_type,
        capacity = desc.capacity,
        priority = desc.priority,
        name,
        unknown = desc.unknown,
        iid = iid_text(iid),
        "dstorage: queue"
    );
    let Some(scheduler) = scheduler() else {
        return E_OUTOFMEMORY;
    };
    let mut lanes = scheduler.lock();
    let id = lanes.next_id;
    lanes.next_id += 1;
    let lane = Lane::new(desc.priority, desc.capacity);
    lanes.lanes.insert(id, lane);
    drop(lanes);
    put(
        out,
        Instance::create(Object::new("dstorage queue", &QUEUE_VTABLE), Queue { id }),
    )
}

/// The title asks for 32 MiB and stops if this fails.
///
/// `VICTORY_DSTORAGE_STAGING_MB=<n>`: at least that much (codec-d/cool_fox
/// 641835a4, which makes it 256 MiB by default, so multi-MB RPF chunks do
/// not starve the other cores); unset: what the title asks for.
extern "system" fn set_staging_buffer_size(_: Factory, size: u32) -> HRESULT {
    static FLOOR_MB: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let floor = *FLOOR_MB.get_or_init(|| {
        std::env::var("VICTORY_DSTORAGE_STAGING_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0)
    }) << 20;
    tracing::info!(size, floor, "dstorage: staging buffer size");
    if let Some(scheduler) = scheduler() {
        scheduler.lock().staging = u64::from(size).max(floor);
    }
    S_OK
}

fn text(name: *const c_char) -> String {
    if name.is_null() {
        return String::new();
    }
    // SAFETY: a NUL-terminated name from the title.
    unsafe { CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned()
}

static FACTORY_VTABLE: Methods<16> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    missing::<3> as *const (),            // 0x18 (2020: queue creation)
    open_file as *const (),               // 0x20
    create_status_array as *const (),     // 0x28
    missing::<6> as *const (),            // 0x30 (2020: CPU affinity)
    missing::<7> as *const (),            // 0x38 (2020: debug flags)
    set_staging_buffer_size as *const (), // 0x40
    missing::<9> as *const (),
    create_queue as *const (), // 0x50
    missing::<11> as *const (),
    missing::<12> as *const (),
    missing::<13> as *const (),
    missing::<14> as *const (),
    missing::<15> as *const (),
]);

// Files.

struct File {
    files: Files,
    /// The title's path of the file, its size and modified time, for the
    /// store's keys (`store::Key`); `None` if they could not be read.
    identity: Option<(String, u64, u64)>,
}

/// How files are read (`VICTORY_DSTORAGE_IO`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Io {
    /// `one`: all workers through the one handle, as before. The host does
    /// the reads of a handle one after the other.
    One,
    /// `handles`: a handle for each worker.
    Handles,
    /// `overlapped`: one handle, whose reads the host does side by side.
    Overlapped,
    /// `direct`: a handle for each worker, past the host's file cache.
    Direct,
}

impl Io {
    fn chosen() -> Io {
        static CHOSEN: OnceLock<Io> = OnceLock::new();
        *CHOSEN.get_or_init(|| {
            let io = match std::env::var("VICTORY_DSTORAGE_IO").as_deref().map(str::trim) {
                Ok("one") => Io::One,
                Ok("handles") => Io::Handles,
                Ok("overlapped") => Io::Overlapped,
                Ok("direct") => Io::Direct,
                _ => Io::DEFAULT,
            };
            tracing::info!(?io, "dstorage: how files are read (VICTORY_DSTORAGE_IO)");
            io
        })
    }

    const DEFAULT: Io = Io::Handles;
}

/// A file as the workers read it: the handle the title opened, and those
/// made from it when a worker first reads.
struct Files {
    first: std::fs::File,
    others: Box<[OnceLock<Option<std::fs::File>>]>,
    /// One for each read-ahead thread (`ahead`; none while that is off).
    ahead: Box<[OnceLock<Option<std::fs::File>>]>,
    io: Io,
}

impl Files {
    fn new(first: std::fs::File, io: Io) -> Files {
        Files::with_ahead(first, io, ahead::threads())
    }

    fn with_ahead(first: std::fs::File, io: Io, ahead: usize) -> Files {
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
        let others = match io {
            Io::One => 0,
            Io::Overlapped => 1,
            Io::Handles | Io::Direct => workers,
        };
        Files {
            first,
            others: (0..others).map(|_| OnceLock::new()).collect(),
            ahead: (0..ahead).map(|_| OnceLock::new()).collect(),
            io,
        }
    }

    #[cfg(test)]
    fn open_for_test(path: &str, io: Io) -> Files {
        Files::new(std::fs::File::open(path).unwrap(), io)
    }

    #[cfg(test)]
    fn open_for_test_ahead(path: &str, io: Io, ahead: usize) -> Files {
        Files::with_ahead(std::fs::File::open(path).unwrap(), io, ahead)
    }

    /// A read for read-ahead thread `k`, through a buffered handle of its
    /// own (a synchronous handle does one read at a time: the workers'
    /// handles are left to them).
    fn read_ahead(&self, k: usize, out: &mut [u8], offset: u64) -> std::io::Result<usize> {
        let Some(slot) = self.ahead.get(k % self.ahead.len().max(1)) else {
            return Err(std::io::Error::other("no read-ahead handle"));
        };
        match slot.get_or_init(|| reopen(&self.first, 0)) {
            Some(file) => file.seek_read(out, offset),
            None => Err(std::io::Error::other("the file could not be opened again")),
        }
    }

    /// Reads at `offset`; as [`FileExt::seek_read`].
    fn read_at(&self, out: &mut [u8], offset: u64) -> std::io::Result<usize> {
        use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_NO_BUFFERING, FILE_FLAG_OVERLAPPED};
        let flags = match self.io {
            Io::One | Io::Handles => 0,
            Io::Overlapped => FILE_FLAG_OVERLAPPED,
            Io::Direct => FILE_FLAG_OVERLAPPED | FILE_FLAG_NO_BUFFERING,
        };
        let other = match self.others.len() {
            0 => None,
            n => self.others[this_thread() % n].get_or_init(|| reopen(&self.first, flags)).as_ref(),
        };
        match (other, self.io) {
            (Some(file), Io::Overlapped) => read_overlapped(file, out, offset),
            (Some(file), Io::Direct) => read_direct(file, out, offset),
            (file, _) => file.unwrap_or(&self.first).seek_read(out, offset),
        }
    }
}

/// A number for this thread: 0 for the first that asks, and so on.
fn this_thread() -> usize {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    thread_local! {
        static NUMBER: usize = NEXT.fetch_add(1, Ordering::Relaxed) as usize;
    }
    NUMBER.with(|n| *n)
}

/// Another handle to `file`, for reading; `None` if the host gives none
/// (then the first one is used).
fn reopen(file: &std::fs::File, flags: u32) -> Option<std::fs::File> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, ReOpenFile};
    // SAFETY: a file we hold open.
    let handle = unsafe { ReOpenFile(file.as_raw_handle(), GENERIC_READ, FILE_SHARE_READ, flags) };
    if handle == INVALID_HANDLE_VALUE {
        tracing::warn!(error = %std::io::Error::last_os_error(), flags, "dstorage: a file could not be opened again");
        return None;
    }
    // SAFETY: a handle just opened, ours alone.
    Some(unsafe { std::fs::File::from_raw_handle(handle) })
}

/// A read through a handle opened for overlapped reads, waited for.
fn read_overlapped(file: &std::fs::File, out: &mut [u8], offset: u64) -> std::io::Result<usize> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_HANDLE_EOF, ERROR_IO_PENDING, HANDLE};
    use windows_sys::Win32::Storage::FileSystem::ReadFile;
    use windows_sys::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Threading::CreateEventW;
    /// Set when this thread's read is done.
    struct Event(HANDLE);
    impl Drop for Event {
        fn drop(&mut self) {
            // SAFETY: our own event.
            unsafe { CloseHandle(self.0) };
        }
    }
    thread_local! {
        static DONE: Event =
            // SAFETY: a plain manual-reset event.
            Event(unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) });
    }
    DONE.with(|done| {
        if done.0.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let mut overlapped = OVERLAPPED { hEvent: done.0, ..Default::default() };
        overlapped.Anonymous.Anonymous.Offset = offset as u32;
        overlapped.Anonymous.Anonymous.OffsetHigh = (offset >> 32) as u32;
        let len = out.len().min(1 << 30) as u32;
        let mut n = 0;
        // SAFETY: `out` and `overlapped` stay until the read is done, which
        // is waited for.
        let mut read = unsafe {
            ReadFile(file.as_raw_handle(), out.as_mut_ptr(), len, std::ptr::null_mut(), &mut overlapped)
        } != 0;
        let mut error = std::io::Error::last_os_error();
        if read || error.raw_os_error() == Some(ERROR_IO_PENDING as i32) {
            // SAFETY: as above.
            read = unsafe { GetOverlappedResult(file.as_raw_handle(), &overlapped, &mut n, 1) } != 0;
            error = std::io::Error::last_os_error();
        }
        match error.raw_os_error() {
            _ if read => Ok(n as usize),
            Some(code) if code == ERROR_HANDLE_EOF as i32 => Ok(0),
            _ => Err(error),
        }
    })
}

/// A read past the file cache: of the whole sectors around the bytes, into
/// a buffer of this thread's, unless `out` takes them as they are.
fn read_direct(file: &std::fs::File, out: &mut [u8], offset: u64) -> std::io::Result<usize> {
    /// Every disk's sectors are at most this; offsets, sizes and addresses
    /// are multiples of it.
    const SECTOR: usize = 4096;
    /// Read at a time.
    const MOST: usize = 1 << 20;
    let sector = SECTOR as u64;
    if offset.is_multiple_of(sector) && out.len().is_multiple_of(SECTOR) && (out.as_ptr() as usize).is_multiple_of(SECTOR) {
        return read_overlapped(file, out, offset);
    }
    thread_local! {
        static BUFFER: std::cell::RefCell<Vec<u8>> = std::cell::RefCell::new(vec![0; MOST + SECTOR]);
    }
    BUFFER.with_borrow_mut(|buffer| {
        let skip = buffer.as_ptr().align_offset(SECTOR);
        let before = (offset % sector) as usize;
        let len = (before + out.len()).next_multiple_of(SECTOR).min(MOST);
        let aligned = &mut buffer[skip..skip + len];
        let read = read_overlapped(file, aligned, offset - before as u64)?;
        let n = read.saturating_sub(before).min(out.len());
        out[..n].copy_from_slice(&aligned[before..before + n]);
        Ok(n)
    })
}

static FILE_VTABLE: Methods<8> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<File> as *const (),
    release::<File> as *const (),
    missing::<3> as *const (),
    missing::<4> as *const (),
    missing::<5> as *const (),
    missing::<6> as *const (),
    missing::<7> as *const (),
]);

// Status arrays.

struct StatusArray {
    entries: Box<[AtomicI32]>,
    /// For the log: when each entry was written ([`stream_log::now`]); 0
    /// once the title has seen it.
    written: Box<[AtomicU64]>,
}

type Array = *mut Instance<StatusArray>;

/// The result of the requests before entry `index`: pending, the first
/// failure, or success.
extern "system" fn status_result(this: Array, index: u32) -> HRESULT {
    // SAFETY: an array we created and the title still holds.
    let entries = &unsafe { &*this }.state.entries;
    entries
        .get(index as usize)
        .map_or(E_INVALIDARG, |e| e.load(Ordering::Acquire))
}

/// The title polls this (entry 0, a `Sleep(1)` loop) and never
/// reads the result itself.
extern "system" fn is_complete(this: Array, index: u32) -> bool {
    let done = status_result(this, index) != E_PENDING;
    if done && (stream_log::on() || lag::on()) {
        // SAFETY: as above.
        let written = &unsafe { &*this }.state.written;
        if let Some(at) = written.get(index as usize).map(|w| w.swap(0, Ordering::Relaxed)).filter(|&at| at != 0) {
            let now = stream_log::now();
            if stream_log::on() {
                stream_log::line(format_args!("P\t{:x}\t{at}\t{now}", this as usize));
            }
            if lag::on() {
                lag::seen(now.saturating_sub(at));
            }
        }
    }
    done
}

static STATUS_VTABLE: Methods<5> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<StatusArray> as *const (),
    release::<StatusArray> as *const (),
    is_complete as *const (),   // 0x18
    status_result as *const (), // 0x20
]);

// Queues.

/// A queue object: its lane in the scheduler.
struct Queue {
    id: u64,
}

impl Drop for Queue {
    fn drop(&mut self) {
        close_lane(self.id);
    }
}

type QueueRef = *const Instance<Queue>;

/// Every queue's requests, run by a pool of workers.
struct Scheduler {
    lanes: Mutex<Lanes>,
    /// Requests to start, or staging space freed.
    work: Condvar,
    /// A request finished (for full queues and `close`).
    finished: Condvar,
}

/// Priority weights per class (low, normal, high and real-time), as the
/// console's: about 10x per level, counted against request sizes.
const COST: [u64; 3] = [100, 10, 1];
/// The console's default staging buffer.
const STAGING: u64 = 32 << 20;

struct Lanes {
    lanes: HashMap<u64, Lane>,
    next_id: u64,
    /// Submission order over all queues.
    next_seq: u64,
    /// Bytes of staging held by running requests, and the limit.
    staged: u64,
    staging: u64,
    /// A start waited for staging space since the last finish.
    starved: bool,
    /// Weighted round robin: each class's virtual time (bytes × cost), and
    /// the time of the last start; within a class, the lane clock of the
    /// last start.
    clock: [u64; 3],
    now: u64,
    lane_now: [u64; 3],
    /// Since the last debug summary: requests, bytes written, time spent
    /// running them.
    done: (u64, u64, std::time::Duration),
    refused: u64,
    /// BCPack bytes written and time spent on them.
    bcpack: (u64, std::time::Duration),
    since: Option<std::time::Instant>,
    /// The joining limits for a batch submitted now, `None` while merged
    /// reads are off ([`merge::now`]; tests set their own).
    merge: fn() -> Option<merge::Limits>,
    /// Joins read and not yet all decoded, by queue and first request: the
    /// staging their buffer holds, and how many requests are left.
    joins: HashMap<(u64, u64), (u64, usize)>,
}

/// A queue's requests in the scheduler.
struct Lane {
    class: usize,
    capacity: usize,
    /// Bytes started, for round robin among the lanes of a class.
    clock: u64,
    /// Enqueued, not yet submitted.
    unsubmitted: Vec<Command>,
    /// Submitted, by sequence number: reads not started, status entries
    /// not written, reads running, and failures not yet reported.
    reads: VecDeque<(u64, Read)>,
    statuses: VecDeque<(u64, Status)>,
    running: BTreeSet<u64>,
    failures: BTreeMap<u64, HRESULT>,
    /// Merged reads ([`merge`]): by the number of a join's first request
    /// (which waits in `reads`), the joined range and the join's other
    /// requests, which start with it; `following` counts those others.
    followers: HashMap<u64, (merge::Span, Vec<(u64, Read)>)>,
    following: usize,
    /// Requests of joins already read, waiting for a worker to decode them
    /// (each as a single request would be); taken before any new read.
    ready: VecDeque<Job>,
    closed: bool,
}

// SAFETY: requests point into title memory and our own objects, which stay
// valid until the title has seen them complete; status arrays count their
// references atomically.
unsafe impl Send for Lane {}

/// A read a worker runs.
struct Job {
    lane: u64,
    seq: u64,
    request: Request,
    note: Note,
    staging: u64,
    /// A join's first request: the range read once for all, and the join's
    /// other requests (their `staging` 0: the first holds the buffer's).
    span: Option<merge::Span>,
    members: Vec<Job>,
    /// A request of a join that has been read: the bytes (or the failed
    /// read) its source comes from, and the join it belongs to.
    joined: Option<std::sync::Arc<merge::Joined>>,
    join: Option<(u64, u64)>,
}

// SAFETY: as for `Lane`.
unsafe impl Send for Job {}

/// The scheduler, with its workers started on first use; `None` if not
/// even one worker could start.
fn scheduler() -> Option<&'static Scheduler> {
    static SCHEDULER: OnceLock<Option<Scheduler>> = OnceLock::new();
    static STARTED: std::sync::Once = std::sync::Once::new();
    let scheduler = SCHEDULER
        .get_or_init(|| {
            Some(Scheduler {
                lanes: Mutex::new(Lanes {
                    lanes: HashMap::new(),
                    next_id: 0,
                    next_seq: 0,
                    staged: 0,
                    staging: STAGING,
                    starved: false,
                    clock: [0; 3],
                    now: 0,
                    lane_now: [0; 3],
                    done: Default::default(),
                    refused: 0,
                    bcpack: Default::default(),
                    since: None,
                    merge: merge::now,
                    joins: HashMap::new(),
                }),
                work: Condvar::new(),
                finished: Condvar::new(),
            })
        })
        .as_ref()?;
    STARTED.call_once(|| {
        let workers = worker_count(
            std::env::var("VICTORY_DSTORAGE_WORKERS").ok().as_deref(),
            std::thread::available_parallelism().map_or(4, |n| n.get()),
        );
        let started = (0..workers)
            .filter(|i| {
                std::thread::Builder::new()
                    .name(format!("dstorage {i}"))
                    .spawn({
                        let i = *i;
                        move || work(scheduler, i)
                    })
                    .is_ok()
            })
            .count();
        tracing::info!(workers = started, "dstorage: workers");
    });
    Some(scheduler)
}

/// Request workers (ported from perf/main c0f26704b):
/// `VICTORY_DSTORAGE_WORKERS=<n>` (1 to 64), else one per logical processor (`processors`, 12 on a 6-core PC with SMT). The
/// title's own threads, the recording and copy work and the driver's
/// shader compiler threads share those processors; the switch lets a run
/// try fewer workers without a rebuild.
fn worker_count(asked: Option<&str>, processors: usize) -> usize {
    asked
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(processors)
        .clamp(1, 64)
}

#[cfg(test)]
mod worker_tests {
    #[test]
    fn workers_follow_the_switch_or_the_processors() {
        use super::worker_count;
        assert_eq!(worker_count(None, 12), 12);
        assert_eq!(worker_count(Some("6"), 12), 6);
        assert_eq!(worker_count(Some(" 4 "), 12), 4);
        assert_eq!(worker_count(Some("0"), 12), 12);
        assert_eq!(worker_count(Some("many"), 12), 12);
        assert_eq!(worker_count(Some("1000"), 12), 64);
    }
}

impl Scheduler {
    fn lock(&self) -> MutexGuard<'_, Lanes> {
        self.lanes.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The walls trace (`VICTORY_WALLS_TRACE`): 0 or unset: off; 1: a line for
/// every read request that fails, with its file; 2: for every request (the
/// list of a launch's reads, by file and offset, is what a launch with the
/// first room's walls and one without are compared by).
fn walls_trace() -> u8 {
    static ON: OnceLock<u8> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("VICTORY_WALLS_TRACE").ok().and_then(|v| v.trim().parse::<u8>().ok()).unwrap_or(0)
    })
}

/// The files opened, by the address of our file object, with their paths
/// (for the walls trace: a request names its file by that address).
static WALLS_FILES: Mutex<Vec<(usize, String)>> = Mutex::new(Vec::new());

/// The walls trace's line for a request that is done.
fn walls_request(request: &Request, result: &Result<(), HRESULT>, started: std::time::Instant) {
    let level = walls_trace();
    if level == 0 || (level == 1 && result.is_ok()) {
        return;
    }
    let file = if request.options & MEMORY_SOURCE != 0 {
        "memory".to_string()
    } else {
        let files = WALLS_FILES.lock().unwrap_or_else(|e| e.into_inner());
        let source = request.source as usize;
        files.iter().find(|f| f.0 == source).map_or_else(|| "?".to_string(), |f| f.1.clone())
    };
    let hr = match result {
        Ok(()) => 0,
        Err(hr) => *hr as u32,
    };
    tracing::info!(
        file,
        offset = request.offset,
        source_size = request.source_size,
        destination_size = request.destination_size,
        to_pages = request.options & PAGE_DESTINATION != 0,
        options = format_args!("{:#x}", request.options),
        ms = started.elapsed().as_millis() as u64,
        ok = result.is_ok(),
        hr = format_args!("{hr:#010x}"),
        "walls trace: a read request is done"
    );
}

/// The streaming log (`VICTORY_DSTORAGE_LOG=<file>`): a line for every
/// request (`R`: queue, number, file, offset, source bytes, destination
/// bytes, options, when enqueued, submitted, started, done, result), every
/// status entry written (`S`: array, number, when enqueued, when written),
/// the title's first look at it after (`P`: array, when written, when
/// seen), every file opened (`F`), and each second what the title's mapping
/// calls cost (`M`, `xmem::map_costs`). Times are milliseconds since the
/// Unix epoch.
pub(crate) mod stream_log {
    use super::*;
    use std::io::Write;

    type Log = Mutex<std::io::BufWriter<std::fs::File>>;

    fn log() -> Option<&'static Log> {
        static LOG: OnceLock<Option<Log>> = OnceLock::new();
        LOG.get_or_init(|| {
            let path = std::env::var_os("VICTORY_DSTORAGE_LOG")?;
            let file = std::fs::File::create(&path).ok()?;
            std::thread::spawn(|| {
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    if let Some(costs) = super::super::xmem::map_costs() {
                        line(format_args!("M\t{}\t{costs}", now()));
                    }
                    if let Some(log) = log() {
                        let _ = log.lock().unwrap_or_else(|e| e.into_inner()).flush();
                    }
                }
            });
            Some(Mutex::new(std::io::BufWriter::with_capacity(1 << 20, file)))
        })
        .as_ref()
    }

    pub(crate) fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("VICTORY_DSTORAGE_LOG").is_some())
    }

    /// Milliseconds since the Unix epoch.
    pub(super) fn now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |t| t.as_millis() as u64)
    }

    pub(super) fn line(text: std::fmt::Arguments) {
        if let Some(log) = log() {
            let _ = writeln!(log.lock().unwrap_or_else(|e| e.into_inner()), "{text}");
        }
    }

    /// The `T` line of a request, after its `R` line: where its destination
    /// went (0 an address, 1 pages in one view, 2 pages written apart), the
    /// zlib output size between the stages, the worker's wall and cycle
    /// count for the whole request, and nanoseconds of each step
    /// ([`super::steps`]).
    pub(super) fn steps(job: &Job, wall: std::time::Duration, cycles: u64, steps: [u64; super::steps::N], path: u8) {
        if !on() {
            return;
        }
        let [read, inflate, bcpack, fill, dest, scatter] = steps;
        line(format_args!(
            "T\t{}\t{}\t{path}\t{}\t{}\t{cycles}\t{read}\t{inflate}\t{bcpack}\t{fill}\t{dest}\t{scatter}",
            job.lane,
            job.seq,
            job.request.intermediate_size,
            wall.as_nanos() as u64,
        ));
    }

    pub(super) fn request(job: &Job, started: std::time::Instant, result: &Result<(), HRESULT>) {
        if !on() {
            return;
        }
        let now = now();
        let ago = |t: Option<std::time::Instant>| now - t.map_or(0, |t| t.elapsed().as_millis() as u64);
        let r = &job.request;
        line(format_args!(
            "R\t{}\t{}\t{:x}\t{}\t{}\t{}\t{:x}\t{}\t{}\t{}\t{now}\t{:x}",
            job.lane,
            job.seq,
            r.source as usize,
            r.offset,
            r.source_size,
            r.destination_size,
            r.options,
            ago(job.note.enqueued),
            ago(job.note.submitted),
            ago(Some(started)),
            result.err().unwrap_or(0)
        ));
    }
}

/// What a worker spent on each step of the request under way, for the
/// streaming log's `T` lines (only timed while the log is on). Steps nest:
/// `FILL` (what produces the destination's bytes) holds the read, inflate
/// or unpack that runs inside it, and `DEST` (all of [`into_destination`])
/// holds `FILL` and `SCATTER`.
mod steps {
    use std::cell::Cell;

    pub(super) const READ: usize = 0;
    pub(super) const INFLATE: usize = 1;
    pub(super) const BCPACK: usize = 2;
    pub(super) const FILL: usize = 3;
    pub(super) const DEST: usize = 4;
    /// [`super::write_scattered`]: the copy into pages not in one view and
    /// the telling of the write watch.
    pub(super) const SCATTER: usize = 5;
    pub(super) const N: usize = 6;

    thread_local! {
        static NS: Cell<[u64; N]> = const { Cell::new([0; N]) };
        static PATH: Cell<u8> = const { Cell::new(0) };
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
        fn GetCurrentThread() -> *mut std::ffi::c_void;
    }

    /// Whether steps are timed: the streaming log or the lag line is on.
    pub(super) fn on() -> bool {
        super::stream_log::on() || super::lag::on()
    }

    /// The calling thread's cycle count (0 unless steps are timed).
    pub(super) fn cycles() -> u64 {
        if !on() {
            return 0;
        }
        thread_cycles()
    }

    /// The calling thread's cycle count.
    pub(super) fn thread_cycles() -> u64 {
        let mut cycles = 0;
        // SAFETY: the pseudo handle of this thread and a place for the count.
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
        cycles
    }

    /// Runs `f`, adding its time to `step` while steps are timed.
    #[inline]
    pub(super) fn timed<R>(step: usize, f: impl FnOnce() -> R) -> R {
        if !on() {
            return f();
        }
        let started = std::time::Instant::now();
        let done = f();
        let ns = started.elapsed().as_nanos() as u64;
        NS.with(|c| {
            let mut v = c.get();
            v[step] += ns;
            c.set(v);
        });
        done
    }

    /// Where the destination went: 0 an address, 1 pages in one view, 2
    /// pages written apart.
    pub(super) fn path(kind: u8) {
        PATH.with(|c| c.set(kind));
    }

    /// The request's times and path, cleared for the next.
    pub(super) fn take() -> ([u64; N], u8) {
        (NS.with(|c| c.replace([0; N])), PATH.with(|c| c.replace(0)))
    }
}

/// A worker: runs the next request of the most deserving queue. With
/// merged reads a join's first start is its read: the range read once, its
/// requests then go back to the scheduler and are decoded by whichever
/// workers come first, each as a single request (`Lanes::joined_read`);
/// `VICTORY_DSTORAGE_MERGE_SERIAL=1` decodes them all on the reading worker
/// instead, as before 2026-11-28 evening (for comparison).
fn work(scheduler: &'static Scheduler, number: usize) {
    let mut lanes = scheduler.lock();
    loop {
        let Some(mut job) = lanes.start() else {
            lanes = scheduler.work.wait(lanes).unwrap_or_else(|e| e.into_inner());
            continue;
        };
        drop(lanes);
        let done: Vec<(Job, Result<(), HRESULT>, std::time::Instant)> = match job.span.take() {
            None => {
                let started = std::time::Instant::now();
                let result = run(&job, number, started);
                vec![(job, result, started)]
            }
            Some(span) => {
                let reading = victory_gpu::timeline::span("streaming: a joined read");
                let joined = merge::read_span(span);
                reading.end();
                if merge::serial() {
                    let members = std::mem::take(&mut job.members);
                    std::iter::once(job)
                        .chain(members)
                        .map(|mut member| {
                            member.joined = Some(joined.clone());
                            let started = std::time::Instant::now();
                            let result = run(&member, number, started);
                            (member, result, started)
                        })
                        .collect()
                } else {
                    lanes = scheduler.lock();
                    lanes.joined_read(job, joined);
                    scheduler.work.notify_all();
                    continue;
                }
            }
        };
        lanes = scheduler.lock();
        for (job, result, started) in &done {
            lanes.finish(job, *result);
            lanes.count(job, *started);
        }
        if std::mem::take(&mut lanes.starved) {
            scheduler.work.notify_all();
        }
        scheduler.finished.notify_all();
    }
}

/// Runs one request on this worker, with its logs and counts; a request of
/// a join has its source served from the join's bytes while it runs.
fn run(job: &Job, number: usize, started: std::time::Instant) -> Result<(), HRESULT> {
    let group = started;
    let joined = job.joined.as_ref().is_some_and(|j| j.read());
    if lag::on() {
        lag::started(job.note.submitted, group);
    }
    let traced = Traced::start(job);
    let cycles = steps::cycles();
    let reading = victory_gpu::timeline::span("streaming: a request");
    let result = merge::serving(job.joined.clone(), || execute(&job.request));
    reading.end();
    if steps::on() {
        let wall = started.elapsed();
        let cycles = steps::cycles().wrapping_sub(cycles);
        let (times, path) = steps::take();
        if stream_log::on() {
            stream_log::request(job, group, &result);
            stream_log::steps(job, wall, cycles, times, path);
        }
        if lag::on() {
            let from_file = job.request.options & MEMORY_SOURCE == 0;
            lag::finished(lag::Finished {
                submitted: job.note.submitted,
                started: group,
                failed: result.is_err(),
                bytes_out: u64::from(job.request.destination_size),
                bytes_in: if from_file { u64::from(job.request.source_size) } else { 0 },
                worker: number,
                wall_ns: wall.as_nanos() as u64,
                cycles,
                steps: [times[steps::READ], times[steps::INFLATE], times[steps::BCPACK]],
                joined,
                in_join: job.joined.is_some(),
            });
        }
    }
    walls_request(&job.request, &result, started);
    if let Some(traced) = traced {
        traced.end(job, &result);
    }
    result
}

impl Lanes {
    /// Counts a finished request; every 5 s a debug line sums them up.
    fn count(&mut self, job: &Job, started: std::time::Instant) {
        let (requests, bytes, busy) = &mut self.done;
        *requests += 1;
        *bytes += u64::from(job.request.destination_size);
        *busy += started.elapsed();
        if job.request.options & BCPACK != 0 {
            self.bcpack.0 += u64::from(job.request.destination_size);
            self.bcpack.1 += started.elapsed();
        }
        LONGEST_REQUEST_NS.fetch_max(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
        let since = *self.since.get_or_insert(started);
        let elapsed = since.elapsed();
        let line = per_second_line();
        if elapsed.as_secs() >= if line { 1 } else { 5 } {
            let waiting: usize = self.lanes.values().map(|l| l.reads.len()).sum();
            let reading = READING.swap(0, Ordering::Relaxed) as f64 / 1e9;
            let longest_ms = LONGEST_REQUEST_NS.swap(0, Ordering::Relaxed) as f64 / 1e6;
            if line {
                tracing::info!(
                    requests = *requests,
                    mb_per_s = format_args!("{:.1}", *bytes as f64 / elapsed.as_secs_f64() / 1e6),
                    busy_workers = format_args!("{:.2}", busy.as_secs_f64() / elapsed.as_secs_f64()),
                    reading_workers = format_args!("{:.2}", reading / elapsed.as_secs_f64()),
                    staging_waits = self.refused,
                    longest_request_ms = format_args!("{longest_ms:.1}"),
                    waiting,
                    "dstorage a second (VICTORY_DSTORAGE_LINE): last {:.1} s",
                    elapsed.as_secs_f64()
                );
            }
            tracing::debug!(
                requests = *requests,
                mb_per_s = format_args!("{:.1}", *bytes as f64 / elapsed.as_secs_f64() / 1e6),
                busy_workers = format_args!("{:.2}", busy.as_secs_f64() / elapsed.as_secs_f64()),
                reading_workers = format_args!("{:.2}", reading / elapsed.as_secs_f64()),
                staging_waits = std::mem::take(&mut self.refused),
                bcpack_mb = self.bcpack.0 / 1_000_000,
                bcpack_workers = format_args!("{:.2}", self.bcpack.1.as_secs_f64() / elapsed.as_secs_f64()),
                waiting,
                "dstorage: last {:.1} s",
                elapsed.as_secs_f64()
            );
            self.done = Default::default();
            self.bcpack = Default::default();
            self.since = None;
        }
    }

    /// Starts the next read of the class with the least virtual time, from
    /// its lane that has started the fewest bytes, if the staging buffer
    /// has room for it (or nothing else holds any).
    fn start(&mut self) -> Option<Job> {
        // Requests of joins already read first: their staging is held, and
        // they are the oldest work there is.
        if let Some(id) = self.lanes.iter().filter_map(|(&id, l)| Some((l.ready.front()?.seq, id))).min().map(|(_, id)| id) {
            return self.lanes.get_mut(&id)?.ready.pop_front();
        }
        let busy = || self.lanes.iter().filter(|(_, l)| !l.reads.is_empty());
        let (_, class) = busy().map(|(_, l)| (self.clock[l.class], l.class)).min()?;
        let (_, _, id) = busy()
            .filter(|(_, l)| l.class == class)
            .filter_map(|(&id, l)| Some((l.clock, l.reads.front()?.0, id)))
            .min()?;
        let lane = self.lanes.get_mut(&id)?;
        let &(seq, Read { request, note }) = lane.reads.front()?;
        // A join holds its buffer, the whole range, while it runs.
        let staging = lane.followers.get(&seq).map_or_else(|| staging_bytes(&request), |(span, _)| span.len);
        if self.staged > 0 && self.staged + staging > self.staging {
            self.starved = true;
            self.refused += 1;
            return None;
        }
        lane.reads.pop_front();
        lane.running.insert(seq);
        self.staged += staging;
        let (span, members) = match lane.followers.remove(&seq) {
            Some((span, followers)) => {
                lane.following -= followers.len();
                let members: Vec<Job> = followers
                    .into_iter()
                    .map(|(seq, Read { request, note })| {
                        lane.running.insert(seq);
                        Job { lane: id, seq, request, note, staging: 0, span: None, members: Vec::new(), joined: None, join: None }
                    })
                    .collect();
                (Some(span), members)
            }
            None => (None, Vec::new()),
        };
        let size = std::iter::once(&request)
            .chain(members.iter().map(|m| &m.request))
            .map(|r| u64::from(r.destination_size.max(r.source_size)).max(1))
            .sum::<u64>();
        self.now = self.clock[class];
        self.clock[class] += size * COST[class];
        self.lane_now[class] = lane.clock;
        lane.clock += size;
        Some(Job {
            lane: id,
            seq,
            request,
            note,
            staging,
            span,
            members,
            joined: None,
            join: None,
        })
    }

    /// A join's range has been read (`joined`: its bytes, or the failed
    /// read): its requests go to the workers one by one, in queue order, as
    /// single requests; the buffer's staging stays held until the last of
    /// them has finished.
    fn joined_read(&mut self, mut job: Job, joined: std::sync::Arc<merge::Joined>) {
        let members = std::mem::take(&mut job.members);
        let key = (job.lane, job.seq);
        self.joins.insert(key, (std::mem::take(&mut job.staging), members.len() + 1));
        job.span = None;
        let Some(lane) = self.lanes.get_mut(&job.lane) else {
            return;
        };
        for mut member in std::iter::once(job).chain(members) {
            member.joined = Some(joined.clone());
            member.join = Some(key);
            lane.ready.push_back(member);
        }
    }

    fn finish(&mut self, job: &Job, result: Result<(), HRESULT>) {
        self.staged -= job.staging;
        if let Some(key) = job.join
            && let Some((staging, left)) = self.joins.get_mut(&key)
        {
            *left -= 1;
            if *left == 0 {
                self.staged -= *staging;
                self.joins.remove(&key);
                self.starved = true; // staging freed: a waiting start may go
            }
        }
        if let Some(lane) = self.lanes.get_mut(&job.lane) {
            lane.running.remove(&job.seq);
            if let Err(hr) = result {
                lane.failures.insert(job.seq, hr);
            }
            lane.flush();
        }
    }

    /// Moves a queue's enqueued commands to the workers; `early` when the
    /// title has not asked for it ([`queue`]).
    fn submit(&mut self, id: u64, early: bool) {
        let Some(class) = self.lanes.get(&id).map(|l| l.class) else {
            return;
        };
        // A class that had nothing waiting starts from now, not from the
        // credit it left behind.
        if !self
            .lanes
            .values()
            .any(|l| l.class == class && !l.reads.is_empty())
        {
            self.clock[class] = self.clock[class].max(self.now);
        }
        let Some(lane) = self.lanes.get_mut(&id) else {
            return;
        };
        if lane.reads.is_empty() {
            lane.clock = lane.clock.max(self.lane_now[class]);
        }
        trace_batch(id, &lane.unsubmitted, early);
        let reads = || {
            lane.unsubmitted.iter().filter_map(|c| match c {
                Command::Read(read) => Some(&read.request),
                Command::Status(_) => None,
            })
        };
        if lag::on() {
            lag::submitted(reads().count() as u64);
        }
        if ahead::threads() > 0 {
            let ranges: Vec<(usize, u64, u32)> = reads()
                .filter(|r| r.options & MEMORY_SOURCE == 0)
                .map(|r| (r.source as usize, r.offset, r.source_size))
                .collect();
            ahead::offer(&ranges);
        }
        let commands = std::mem::take(&mut lane.unsubmitted);
        let limits = (self.merge)();
        let roles = match limits {
            Some(limits) => merge::roles(&commands, limits),
            None => vec![merge::Role::Alone; commands.len()],
        };
        if lag::on() {
            let joins = roles.iter().filter(|r| matches!(r, merge::Role::First(_))).count() as u64;
            let joined = roles.iter().filter(|r| !matches!(r, merge::Role::Alone)).count() as u64;
            let reads = commands.iter().filter(|c| matches!(c, Command::Read(_))).count() as u64;
            lag::merging(limits.is_some(), reads, joins, joined);
        }
        // A command's number is its place on the queue.
        let first_seq = self.next_seq;
        for (command, role) in commands.into_iter().zip(roles) {
            let seq = self.next_seq;
            self.next_seq += 1;
            match command {
                Command::Read(mut read) => {
                    read.note.submitted(&read.request, early);
                    match role {
                        merge::Role::Alone => lane.reads.push_back((seq, read)),
                        merge::Role::First(span) => {
                            lane.followers.insert(seq, (span, Vec::new()));
                            lane.reads.push_back((seq, read));
                        }
                        merge::Role::Other(first) => match lane.followers.get_mut(&(first_seq + first as u64)) {
                            Some((_, followers)) => {
                                followers.push((seq, read));
                                lane.following += 1;
                            }
                            None => lane.reads.push_back((seq, read)),
                        },
                    }
                }
                Command::Status(status) => lane.statuses.push_back((seq, status)),
            }
        }
        lane.flush();
    }
}

impl Lane {
    fn new(priority: i8, capacity: u16) -> Lane {
        Lane {
            class: priority.clamp(-1, 1).wrapping_add(1) as usize,
            capacity: usize::from(capacity),
            clock: 0,
            unsubmitted: Vec::new(),
            reads: VecDeque::new(),
            statuses: VecDeque::new(),
            running: BTreeSet::new(),
            failures: BTreeMap::new(),
            followers: HashMap::new(),
            following: 0,
            ready: VecDeque::new(),
            closed: false,
        }
    }

    /// Requests and status entries held, submitted or not.
    fn entries(&self) -> usize {
        self.unsubmitted.len() + self.reads.len() + self.following + self.statuses.len() + self.running.len()
    }

    /// Writes the status entries whose earlier reads have all finished.
    fn flush(&mut self) {
        while let Some(&(seq, _)) = self.statuses.front() {
            let waiting = self.reads.front().map(|r| r.0);
            if waiting.into_iter().chain(self.running.first().copied()).any(|s| s < seq) {
                return;
            }
            let Some((_, status)) = self.statuses.pop_front() else {
                return;
            };
            let later = self.failures.split_off(&seq);
            let first = std::mem::replace(&mut self.failures, later)
                .into_values()
                .next();
            if stream_log::on() || lag::on() {
                let at = stream_log::now();
                if stream_log::on() {
                    stream_log::line(format_args!("S\t{:x}\t{seq}\t{}\t{at}", status.array as usize, status.enqueued));
                }
                status.written().store(at, Ordering::Relaxed);
            }
            status
                .entry()
                .store(first.unwrap_or(S_OK), Ordering::Release);
        }
    }
}

/// Staging bytes a request holds while it runs: what it buffers between
/// the file and the destination. Raw reads go straight to their
/// destination, memory sources need none (as on the console).
fn staging_bytes(request: &Request) -> u64 {
    let buffered = request.options & (ZLIB | BCPACK | PAGE_DESTINATION) != 0;
    if buffered && request.options & MEMORY_SOURCE == 0 {
        u64::from(request.source_size)
    } else {
        0
    }
}

/// Ends a queue: what was not started is dropped, and this waits for the
/// reads already running (they write title memory).
fn close_lane(id: u64) {
    let Some(scheduler) = scheduler() else {
        return;
    };
    let mut lanes = scheduler.lock();
    let Some(lane) = lanes.lanes.get_mut(&id) else {
        return;
    };
    lane.closed = true;
    lane.unsubmitted.clear();
    if lag::on() {
        lag::dropped((lane.reads.len() + lane.following) as u64);
    }
    lane.reads.clear();
    lane.followers.clear();
    lane.following = 0;
    lane.statuses.clear(); // releases their arrays
    while lanes.lanes.get(&id).is_some_and(|l| !l.running.is_empty()) {
        lanes = scheduler
            .finished
            .wait(lanes)
            .unwrap_or_else(|e| e.into_inner());
    }
    lanes.lanes.remove(&id);
    scheduler.finished.notify_all();
}

/// A read request as the title builds it, 0x48 bytes.
#[repr(C)]
#[derive(Clone, Copy)]
struct Request {
    options: u64,
    /// An address, or with `PAGE_DESTINATION` an array of 64 KiB page
    /// numbers.
    destination: *mut c_void,
    /// With `PAGE_DESTINATION`, the low 16 bits are where in the first page
    /// the destination starts.
    page_offset: u64,
    destination_size: u32,
    /// Our file object, or with `MEMORY_SOURCE` an address.
    source: *const c_void,
    offset: u64,
    source_size: u32,
    /// Compressed size between two decompression stages; unused here.
    intermediate_size: u32,
    /// Matched by cancellation; the title leaves it 0.
    tag: u64,
    name: *const c_char,
}

// Request options.
/// Inflate zlib (RFC 1950) data.
const ZLIB: u64 = 1;
/// Bits 1-4: decode BCPack data of this BC format number (0: none).
const BCPACK: u64 = 0xf << 1;
const PAGE_DESTINATION: u64 = 1 << 21;
const MEMORY_SOURCE: u64 = 1 << 22;
// Bits 5-20 select a further transform, bit 23 a source in physical pages;
// The title's packages need neither, so requests with them fail.

const PAGE: usize = 64 * 1024;

enum Command {
    Read(Read),
    Status(Status),
}

/// An enqueued request, and what the trace knows of it.
#[derive(Clone, Copy)]
struct Read {
    request: Request,
    note: Note,
}

/// The streaming trace (`VICTORY_DSTORAGE_TRACE`): 0 or unset: off; 1: a
/// line for every batch, and for every request whose page list, or whose
/// pages' mapping, changed when it should not have, or whose bytes another
/// running request writes too; 2: a line for every request.
fn trace() -> u8 {
    static ON: OnceLock<u8> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("VICTORY_DSTORAGE_TRACE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0)
    })
}

/// When a request was enqueued and submitted, and what its page list held
/// then (a hash; 0 without a list). Only filled in for the trace, but for
/// `early`.
#[derive(Clone, Copy, Default)]
struct Note {
    enqueued: Option<std::time::Instant>,
    at_enqueue: u64,
    submitted: Option<std::time::Instant>,
    at_submit: u64,
    /// Started before the title's submit.
    early: bool,
}

impl Note {
    fn enqueued(request: &Request) -> Note {
        match trace() {
            0 if stream_log::on() || lag::on() => Note { enqueued: Some(std::time::Instant::now()), ..Note::default() },
            0 => Note::default(),
            _ => Note {
                enqueued: Some(std::time::Instant::now()),
                at_enqueue: list_hash(request),
                ..Note::default()
            },
        }
    }

    fn submitted(&mut self, request: &Request, early: bool) {
        self.early = early;
        if trace() > 0 || stream_log::on() || lag::on() {
            self.submitted = Some(std::time::Instant::now());
        }
        if trace() > 0 {
            self.at_submit = list_hash(request);
        }
    }
}

/// A hash of the page numbers a request's list holds now; 0 without one.
fn list_hash(request: &Request) -> u64 {
    list_of(request).map_or(0, |pages| {
        // FNV-1a; never 0.
        pages.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &p| (h ^ p as u64).wrapping_mul(0x100_0000_01b3)) | 1
    })
}

/// The page numbers a request's list holds now.
fn list_of(request: &Request) -> Option<Vec<usize>> {
    (request.options & PAGE_DESTINATION != 0 && !request.destination.is_null()).then(|| {
        let (offset, len) = Traced::bytes(request);
        read_list(request.destination.cast(), offset, len)
    })
}

/// The trace's line for a batch: how much of it goes to pages, and how many
/// of those lists the title filled in since it enqueued them (its protocol:
/// most of them; a batch started `early` runs on what they held before).
fn trace_batch(queue: u64, commands: &[Command], early: bool) {
    if trace() == 0 {
        return;
    }
    let reads = || {
        commands.iter().filter_map(|c| match c {
            Command::Read(read) => Some(read),
            Command::Status(_) => None,
        })
    };
    let (mut to_pages, mut filled, mut empty) = (0, 0, 0);
    for read in reads().filter(|r| r.request.options & PAGE_DESTINATION != 0) {
        to_pages += 1;
        filled += usize::from(list_hash(&read.request) != read.note.at_enqueue);
        empty += usize::from(list_of(&read.request).is_some_and(|l| l.contains(&0)));
    }
    tracing::info!(
        queue,
        early,
        commands = commands.len(),
        to_pages,
        lists_filled_since_enqueued = filled,
        lists_not_filled = empty,
        oldest_ms = reads().next().and_then(|r| r.note.enqueued).map_or(0, |t| t.elapsed().as_millis() as u64),
        "dstorage trace: a batch"
    );
}

/// The bytes of pages that running requests write, for the trace: by page
/// number, the request and its bytes in the page.
type Writers = HashMap<usize, Vec<(u64, usize, usize)>>;
static WRITERS: Mutex<Option<Writers>> = Mutex::new(None);

/// A running request in the trace.
struct Traced {
    pages: Vec<usize>,
    at_start: u64,
    shown: Vec<(usize, usize)>,
}

impl Traced {
    fn start(job: &Job) -> Option<Traced> {
        if trace() == 0 {
            return None;
        }
        let at_start = list_hash(&job.request);
        let pages = list_of(&job.request).unwrap_or_default();
        let (offset, len) = Traced::bytes(&job.request);
        {
            let mut writers = WRITERS.lock().unwrap_or_else(|e| e.into_inner());
            let writers = writers.get_or_insert_with(Writers::new);
            for (i, &page) in pages.iter().enumerate().filter(|(_, p)| **p != 0) {
                let from = offset.max(i * PAGE) - i * PAGE;
                let to = (offset + len).min((i + 1) * PAGE) - i * PAGE;
                let others = writers.entry(page).or_default();
                for &(other, a, b) in others.iter().filter(|&&(_, a, b)| a < to && from < b) {
                    tracing::warn!(
                        page,
                        from,
                        to,
                        seq = job.seq,
                        other,
                        other_from = a,
                        other_to = b,
                        "dstorage trace: two running requests write the same bytes of a page"
                    );
                }
                others.push((job.seq, from, to));
            }
        }
        let shown = super::xmem::pages_shown(&pages, offset, len);
        Some(Traced { pages, at_start, shown })
    }

    /// Where in its first page a request's destination starts, and its size.
    fn bytes(request: &Request) -> (usize, usize) {
        ((request.page_offset & 0xffff) as usize, request.destination_size as usize)
    }

    fn end(self, job: &Job, result: &Result<(), HRESULT>) {
        let (offset, len) = Traced::bytes(&job.request);
        let at_end = list_hash(&job.request);
        let moved = super::xmem::pages_shown(&self.pages, offset, len) != self.shown;
        {
            let mut writers = WRITERS.lock().unwrap_or_else(|e| e.into_inner());
            let writers = writers.get_or_insert_with(Writers::new);
            for page in &self.pages {
                if let Some(others) = writers.get_mut(page) {
                    others.retain(|w| w.0 != job.seq);
                    if others.is_empty() {
                        writers.remove(page);
                    }
                }
            }
        }
        let note = &job.note;
        // A request of the title's submit: its list is filled in by then,
        // and stays.
        let late = note.at_submit != self.at_start || self.at_start != at_end;
        if trace() < 2 && !late && !moved && !note.early && result.is_ok() {
            return;
        }
        let since = |t: Option<std::time::Instant>| t.map_or(0, |t| t.elapsed().as_millis() as u64);
        tracing::info!(
            seq = job.seq,
            queue = job.lane,
            early = note.early,
            list = format_args!("{:p}", job.request.destination),
            page_offset = job.request.page_offset,
            size = len,
            enqueued_ms_ago = since(note.enqueued),
            submitted_ms_ago = since(note.submitted),
            at_enqueue = format_args!("{:016x}", note.at_enqueue),
            at_submit = format_args!("{:016x}", note.at_submit),
            at_start = format_args!("{:016x}", self.at_start),
            at_end = format_args!("{at_end:016x}"),
            list_changed_late = late,
            mapping_changed = moved,
            first_page = self.pages.first().copied().unwrap_or(0),
            ok = result.is_ok(),
            "dstorage trace: a request"
        );
    }
}

/// A status entry to write, holding a reference on its array.
struct Status {
    array: Array,
    index: u32,
    /// For the log.
    enqueued: u64,
}

impl Drop for Status {
    fn drop(&mut self) {
        release(self.array);
    }
}

impl Status {
    fn entry(&self) -> &AtomicI32 {
        // SAFETY: we hold a reference; the index was checked when enqueued.
        &unsafe { &*self.array }.state.entries[self.index as usize]
    }

    fn written(&self) -> &AtomicU64 {
        // SAFETY: as above.
        &unsafe { &*self.array }.state.written[self.index as usize]
    }
}

extern "system" fn enqueue_request(this: QueueRef, request: *const Request) {
    // SAFETY: the title passes its request (null tolerated).
    let Some(&request) = (unsafe { request.as_ref() }) else {
        return;
    };
    let note = Note::enqueued(&request);
    queue(this, Command::Read(Read { request, note }));
}

extern "system" fn enqueue_status(this: QueueRef, array: Array, index: u32) {
    // SAFETY: the title passes an array we created (null tolerated).
    let Some(entries) = (unsafe { array.as_ref() }).map(|a| &a.state.entries) else {
        return;
    };
    let Some(entry) = entries.get(index as usize) else {
        tracing::warn!(index, "dstorage: status entry out of range");
        return;
    };
    entry.store(E_PENDING, Ordering::Release);
    add_ref_instance(array);
    let enqueued = stream_log::now();
    queue(this, Command::Status(Status { array, index, enqueued }));
}

/// Whether a queue submits itself once half of it is enqueued
/// (`VICTORY_DSTORAGE_HALF=1`), as DirectStorage for the PC does and as ours
/// did. The title's batches (up to 4,095 requests, in queues of 4,159) hold
/// more than half now and then, and it maps the pages they go to and fills
/// in their page lists in its own submit, after it has enqueued them all
/// (image +0xe88f0: the batch's mapping list first, at +0xf2c470, which
/// writes the page lists at +0x55aa6a0; then the status entry; then our
/// submit). So 2,079 requests, three or four times a load, ran on lists of
/// page 0, or, worse, of the pages the addresses had shown before: their
/// data went into whatever those pages belonged to by then, and the pages it
/// was for stayed as they were.
fn half_submits() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_DSTORAGE_HALF").is_some_and(|v| v == "1"))
}

/// Adds a command to the queue; blocks while the queue is full. A queue
/// that is full of commands nobody submitted submits itself, since nothing
/// else could make room.
fn queue(this: QueueRef, command: Command) {
    // SAFETY: a queue we created and the title still holds.
    let id = unsafe { &*this }.state.id;
    let Some(scheduler) = scheduler() else {
        return;
    };
    let mut lanes = scheduler.lock();
    loop {
        let Some(lane) = lanes.lanes.get(&id).filter(|l| !l.closed) else {
            return; // closed: dropped (a status releases its array)
        };
        // One slot stays free, as the console's count of empty slots says.
        if lane.entries() + 1 < lane.capacity.max(2) {
            break;
        }
        if !lane.unsubmitted.is_empty() && lane.reads.is_empty() && lane.running.is_empty() {
            tracing::warn!(
                queue = id,
                commands = lane.unsubmitted.len(),
                "dstorage: a queue full of commands that are not submitted submits itself"
            );
            lanes.submit(id, true);
            scheduler.work.notify_all();
            continue;
        }
        lanes = scheduler
            .finished
            .wait(lanes)
            .unwrap_or_else(|e| e.into_inner());
    }
    let Some(lane) = lanes.lanes.get_mut(&id) else {
        return;
    };
    lane.unsubmitted.push(command);
    if half_submits() && lane.unsubmitted.len() >= (lane.capacity / 2).max(1) {
        lanes.submit(id, true);
        scheduler.work.notify_all();
    }
}

/// The title's submit, where its page lists become valid ([`half_submits`]):
/// the pages are mapped just before, also those under addresses without a
/// list (memory only the CPU sees).
extern "system" fn submit(this: QueueRef) {
    let _called = victory_gpu::timeline::span("the title's DirectStorage Submit");
    // SAFETY: as above.
    let id = unsafe { &*this }.state.id;
    let Some(scheduler) = scheduler() else {
        return;
    };
    let mut lanes = scheduler.lock();
    let pending = lanes.lanes.get(&id).map_or(0, |l| l.unsubmitted.len());
    tracing::debug!(commands = pending, "dstorage: submit");
    lanes.submit(id, false);
    scheduler.work.notify_all();
}

/// Ends the queue whatever its reference count: what was not started never
/// completes, and this returns once the reads already running have
/// finished. The title calls this, not `Release`.
extern "system" fn close(this: QueueRef) {
    // SAFETY: as above.
    close_lane(unsafe { &*this }.state.id);
}

/// Reads, inflates and/or unpacks, and writes one request.
fn execute(request: &Request) -> Result<(), HRESULT> {
    let options = request.options;
    let fail = |hr: HRESULT, why: &str| {
        tracing::warn!(
            options = format_args!("{options:#x}"),
            offset = request.offset,
            source_size = request.source_size,
            destination_size = request.destination_size,
            intermediate_size = request.intermediate_size,
            tag = request.tag,
            name = text(request.name),
            hr = format_args!("{:#010x}", hr as u32),
            "dstorage: request failed: {why}"
        );
        hr
    };
    if options & !(ZLIB | BCPACK | PAGE_DESTINATION | MEMORY_SOURCE) != 0 {
        return Err(fail(E_NOTIMPL, "unsupported options"));
    }
    if request.source.is_null() || request.destination.is_null() {
        return Err(fail(E_INVALIDARG, "no source or destination"));
    }
    let bc = ((options & BCPACK) >> 1) as u8;
    let size = request.destination_size as usize;
    if options & (ZLIB | BCPACK) == 0 {
        if request.source_size > request.destination_size {
            return Err(fail(E_INVALIDARG, "source larger than destination"));
        }
        let size = request.source_size as usize;
        return into_destination(request, size, |out| read_into(request, out).map(|()| size))
            .map_err(|hr| fail(hr, "copying"));
    }
    // The store of unpacked pieces: a piece stored is read straight into
    // the destination, as an uncompressed request is.
    let stored = store::store().filter(|_| store_in_use()).and_then(|store| Some((store, key_of(request)?)));
    if let Some((store, (key, hash))) = &stored
        && let Some(found) = store.find(key, hash)
    {
        if store.check {
            check_piece(request, store, hash, &found);
        }
        let read = into_destination(request, size, |out| steps::timed(steps::READ, || store.read(hash, &found, out)));
        if read.is_ok() {
            return Ok(());
        }
    }
    let offer = |out: &[u8]| {
        if let Some((store, (_, hash))) = &stored {
            store.offer(hash, out);
        }
    };
    let tables = if bc != 0 { Some(bcpack_tables()?) } else { None };
    let from_file = if options & MEMORY_SOURCE == 0 { request.source_size as usize } else { 0 };
    let both = bc != 0 && options & ZLIB != 0;
    with_scratch(Scratch::Source, from_file, |file| {
        let source = read_source(request, file).map_err(|hr| fail(hr, "reading the source"))?;
        // The console's order: zlib first, then BCPack.
        with_scratch(Scratch::Packed, if both { request.intermediate_size as usize } else { 0 }, |packed| {
            let source = if both {
                let n = inflate(source, packed).map_err(|hr| fail(hr, "zlib"))?;
                &packed[..n]
            } else {
                source
            };
            into_destination(request, size, |out| {
                let n = match tables {
                    Some(tables) => steps::timed(steps::BCPACK, || unpack(bc, source, out, tables))
                        .map(|()| out.len())
                        .map_err(|e| fail(INVALID_DATA, &e.to_string())),
                    None => inflate(source, out).map_err(|hr| fail(hr, "zlib")),
                }?;
                offer(&out[..n]);
                Ok(n)
            })
        })
    })?;
    tracing::trace!(
        options = format_args!("{options:#x}"),
        offset = request.offset,
        size,
        "dstorage: request done"
    );
    Ok(())
}

/// Whether the store answers and takes requests now: always when it is
/// open, but in diagnostics builds `VICTORY_AB` naming
/// `VICTORY_UNPACKED_STORE_ON` turns it on and off by phases (off: requests
/// are decoded as without a store, and nothing is written).
fn store_in_use() -> bool {
    #[cfg(feature = "diagnostics")]
    if let Some(on) = victory_gpu::switched("VICTORY_UNPACKED_STORE_ON") {
        return on;
    }
    true
}

/// The store's key of a packed request from a file, and its hash.
fn key_of(request: &Request) -> Option<(store::Key, store::Hash)> {
    if request.options & MEMORY_SOURCE != 0 || request.options & (ZLIB | BCPACK) == 0 {
        return None;
    }
    // SAFETY: a file object we created; the title keeps it open.
    let (path, size, modified) = unsafe { &*request.source.cast::<Instance<File>>() }.state.identity.clone()?;
    let key = store::Key {
        path,
        size,
        modified,
        offset: request.offset,
        packed: request.source_size,
        intermediate: if request.options & ZLIB != 0 && request.options & BCPACK != 0 { request.intermediate_size } else { 0 },
        unpacked: request.destination_size,
        codec: request.options & (ZLIB | BCPACK),
    };
    let hash = key.hash();
    Some((key, hash))
}

/// `VICTORY_UNPACKED_STORE_CHECK=1`: a piece answered from the store is
/// also decoded the old way from the game file, and the two compared.
fn check_piece(request: &Request, store: &store::Store, hash: &store::Hash, found: &(store::Entry, std::sync::Arc<store::Segment>)) {
    let size = request.destination_size as usize;
    let mut piece = vec![0u8; size];
    let Ok(n) = store.read(hash, found, &mut piece) else {
        return;
    };
    let mut source = vec![0u8; request.source_size as usize];
    let decoded = bcpack_tables().and_then(|tables| {
        read_into(request, &mut source)?;
        let mut out = vec![0u8; size];
        let m = unpack_bytes(request.options, request.intermediate_size, &source, &mut out, tables)?;
        out.truncate(m);
        Ok(out)
    });
    let same = decoded.as_ref().is_ok_and(|d| d[..] == piece[..n]);
    let c = &store.counts;
    c.compared.fetch_add(1, Ordering::Relaxed);
    c.compared_bytes.fetch_add(n as u64, Ordering::Relaxed);
    if !same {
        c.differed.fetch_add(1, Ordering::Relaxed);
        tracing::warn!(offset = request.offset, size, "dstorage store check: a stored piece differs from its decode");
    }
}

/// Unpacks `source` by the request options' codec (zlib, BCPack, both, or
/// none) into `out`; the bytes produced. For the store's check and its
/// conditioning.
fn unpack_bytes(options: u64, intermediate: u32, source: &[u8], out: &mut [u8], tables: &Tables) -> Result<usize, HRESULT> {
    let bc = ((options & BCPACK) >> 1) as u8;
    let bcpack = |packed: &[u8], out: &mut [u8]| bcpack::decode(bc, packed, out, tables).map(|()| out.len()).map_err(|_| INVALID_DATA);
    match (options & ZLIB != 0, bc != 0) {
        (true, true) => with_scratch(Scratch::Packed, intermediate as usize, |mid| {
            let n = inflate(source, mid)?;
            bcpack(&mid[..n], out)
        }),
        (false, true) => bcpack(source, out),
        (true, false) => inflate(source, out),
        (false, false) => {
            let n = source.len().min(out.len());
            out[..n].copy_from_slice(&source[..n]);
            Ok(n)
        }
    }
}

/// Inflates a zlib stream into `out`, returning the bytes written. A stream
/// that ends short of `out` passes: the title's chunks fill it exactly, and
/// nothing says that is required.
fn inflate(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    steps::timed(steps::INFLATE, || inflate_with(inflater(), source, out))
}

/// Which inflater [`inflate`] uses (`VICTORY_INFLATE`): `libdeflate`
/// (default) or `zlib-rs` (as before). Both give the same bytes and the same
/// failures (`inflaters_agree`). The console inflates in hardware; here the
/// six DirectStorage workers did it with zlib-rs, 16 of 37 running samples
/// of theirs in `inflate_fast_help` (speed round two). libdeflate inflates a
/// whole buffer of known size in one call, without zlib's window and
/// stream state: `inflate_bench` on this PC measured it faster at every
/// size the title's requests come in.
fn inflater() -> Inflater {
    static WHICH: OnceLock<Inflater> = OnceLock::new();
    *WHICH.get_or_init(|| match std::env::var("VICTORY_INFLATE").as_deref().map(str::trim) {
        Ok("zlib-rs") => Inflater::ZlibRs,
        _ => Inflater::Libdeflate,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Inflater {
    ZlibRs,
    Libdeflate,
}

fn inflate_with(which: Inflater, source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    match which {
        Inflater::ZlibRs => inflate_zlib_rs(source, out),
        Inflater::Libdeflate => inflate_libdeflate(source, out),
    }
}

/// [`inflate`] by libdeflate: one call over the whole stream; a stream that
/// ends short of `out` passes, as with zlib-rs.
fn inflate_libdeflate(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    thread_local! {
        static DECOMPRESSOR: std::cell::RefCell<libdeflater::Decompressor> =
            std::cell::RefCell::new(libdeflater::Decompressor::new());
    }
    DECOMPRESSOR.with_borrow_mut(|d| d.zlib_decompress(source, out)).map_err(|error| {
        tracing::debug!(?error, "dstorage: zlib stream");
        INVALID_DATA
    })
}

fn inflate_zlib_rs(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    thread_local! {
        static INFLATE: std::cell::RefCell<zlib_rs::Inflate> =
            std::cell::RefCell::new(zlib_rs::Inflate::new(true, 15));
    }
    INFLATE.with_borrow_mut(|state| {
        state.reset(true);
        // `Inflate::decompress` cannot distinguish a valid empty stream from
        // an insufficient buffer when `avail_out == 0`, so use a 1-byte scratch
        // destination and verify `written <= out_len` afterward.
        let out_len = out.len();
        let mut scratch = [0u8; 1];
        let dest = if out_len == 0 { &mut scratch[..] } else { out };
        let (mut in_pos, mut out_pos) = (0usize, 0usize);
        let status = loop {
            match state.decompress(
                &source[in_pos..],
                &mut dest[out_pos..],
                zlib_rs::InflateFlush::NoFlush,
            ) {
                Ok(zlib_rs::Status::StreamEnd) => break Ok(zlib_rs::Status::StreamEnd),
                Ok(zlib_rs::Status::Ok) => {
                    let next_in = state.total_in() as usize;
                    let next_out = state.total_out() as usize;
                    if next_in == in_pos && next_out == out_pos {
                        break Ok(zlib_rs::Status::BufError);
                    }
                    in_pos = next_in;
                    out_pos = next_out;
                }
                other => break other,
            }
        };
        let written = state.total_out() as usize;
        match status {
            Ok(zlib_rs::Status::StreamEnd) if written <= out_len => Ok(written),
            other => {
                tracing::debug!(?other, "dstorage: zlib stream");
                Err(INVALID_DATA)
            }
        }
    })
}

/// A switch that is off unless its variable is set and not `0`, read once;
/// in diagnostics builds `VICTORY_AB` can turn it on and off while the title
/// runs (`victory_gpu::switched`).
fn opted(name: &str, once: &'static OnceLock<bool>) -> bool {
    #[cfg(feature = "diagnostics")]
    if let Some(on) = victory_gpu::switched(name) {
        return on;
    }
    *once.get_or_init(|| std::env::var_os(name).is_some_and(|v| v != "0"))
}

/// Which BCPack decoder unpacks (`VICTORY_BCPACK_FAST=1`: `decode_fast`,
/// the same bytes with less work; off by default, and with `VICTORY_AB`).
/// With `VICTORY_DSTORAGE_CHECK=1` both run on every request and their bytes
/// are compared (the one chosen is what the title gets).
fn unpack(bc: u8, source: &[u8], out: &mut [u8], tables: &Tables) -> Result<(), bcpack::Error> {
    static FAST: OnceLock<bool> = OnceLock::new();
    static CHECK: OnceLock<bool> = OnceLock::new();
    let fast = opted("VICTORY_BCPACK_FAST", &FAST);
    if !*CHECK.get_or_init(|| std::env::var_os("VICTORY_DSTORAGE_CHECK").is_some_and(|v| v != "0")) {
        return if fast { bcpack::decode_fast(bc, source, out, tables) } else { bcpack::decode(bc, source, out, tables) };
    }
    let done = if fast { bcpack::decode_fast(bc, source, out, tables) } else { bcpack::decode(bc, source, out, tables) };
    let mut other = vec![0u8; out.len()];
    let again = if fast { bcpack::decode(bc, source, &mut other, tables) } else { bcpack::decode_fast(bc, source, &mut other, tables) };
    check::count(bc, out.len(), done == again && (done.is_err() || other[..] == out[..]));
    done
}

/// The counts of `VICTORY_DSTORAGE_CHECK`: requests and bytes compared and
/// how many differed, a line every 2,000 requests and on every difference.
mod check {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    static COMPARED: AtomicU64 = AtomicU64::new(0);
    static BYTES: AtomicU64 = AtomicU64::new(0);
    static DIFFERED: AtomicU64 = AtomicU64::new(0);

    pub(super) fn count(bc: u8, len: usize, same: bool) {
        let n = COMPARED.fetch_add(1, Relaxed) + 1;
        let bytes = BYTES.fetch_add(len as u64, Relaxed) + len as u64;
        let differed = DIFFERED.fetch_add(u64::from(!same), Relaxed) + u64::from(!same);
        if !same {
            tracing::warn!(bc, len, "dstorage check: the BCPack decoders differ on a request");
        }
        if !same || n.is_multiple_of(2000) {
            tracing::info!(compared = n, bytes, differed, "dstorage check: BCPack decoders compared");
        }
    }
}

/// The BCPack format's constant tables, parsed once for the process. If
/// they do not parse every BCPack request fails: one warning, then debug.
fn bcpack_tables() -> Result<&'static Tables, HRESULT> {
    static TABLES: OnceLock<Result<Tables, String>> = OnceLock::new();
    static WARNED: AtomicBool = AtomicBool::new(false);
    match TABLES.get_or_init(load_bcpack_tables) {
        Ok(tables) => Ok(tables),
        Err(why) if !WARNED.swap(true, Ordering::Relaxed) => {
            tracing::warn!("dstorage: BCPack requests fail: {why} (more at debug)");
            Err(E_NOTIMPL)
        }
        Err(_) => {
            tracing::debug!("dstorage: BCPack request failed: no tables");
            Err(E_NOTIMPL)
        }
    }
}

/// The tables VIctory ships with.
#[cfg(not(test))]
fn load_bcpack_tables() -> Result<Tables, String> {
    Tables::builtin().map_err(|e| format!("the built-in BCPack tables: {e}"))
}

/// Tests decode streams made against tables of their own, from this folder.
#[cfg(test)]
static BCPACK_DIR: OnceLock<std::path::PathBuf> = OnceLock::new();

#[cfg(test)]
fn use_bcpack_tables(dir: std::path::PathBuf) {
    let _ = BCPACK_DIR.set(dir);
}

#[cfg(test)]
fn load_bcpack_tables() -> Result<Tables, String> {
    let Some(dir) = BCPACK_DIR.get() else {
        // The replay of a real log decodes the title's data.
        return Tables::builtin().map_err(|e| format!("the built-in BCPack tables: {e}"));
    };
    let bytes = std::fs::read(dir.join("tables.bin")).map_err(|e| e.to_string())?;
    Tables::parse(&bytes).map_err(|e| e.to_string())
}

/// A compressed request's source: borrowed from memory, or read from the
/// file.
/// The request's source: the title's memory, or read from its file into
/// `file` (the source size).
fn read_source<'a>(request: &Request, file: &'a mut [u8]) -> Result<&'a [u8], HRESULT> {
    let size = request.source_size as usize;
    if request.options & MEMORY_SOURCE != 0 {
        // SAFETY: the title's source holds `size` bytes until completion.
        return Ok(unsafe { std::slice::from_raw_parts(request.source.cast(), size) });
    }
    read_into(request, file)?;
    Ok(file)
}

/// The buffers a worker fills on the way to a request's destination.
#[derive(Clone, Copy)]
enum Scratch {
    /// The source, read from its file.
    Source,
    /// zlib's output on its way to BCPack.
    Packed,
    /// The decoded bytes, for destination pages not all in one view.
    Out,
}

/// Runs `f` on `len` bytes of one of the worker's buffers, kept from request
/// to request up to [`SCRATCH_KEPT`] each: a new one each time was zeroed
/// and faulted in page by page (`alloc_zeroed` in the workers' stacks), and
/// freed after. What it held before is not cleared: each use writes what it
/// reads back.
fn with_scratch<R>(which: Scratch, len: usize, f: impl FnOnce(&mut [u8]) -> R) -> R {
    thread_local! {
        static SCRATCH: [std::cell::RefCell<Vec<u8>>; 3] = Default::default();
    }
    let mut buffer = SCRATCH.with(|s| s[which as usize].take());
    if buffer.len() < len {
        buffer = vec![0; len];
    }
    let done = f(&mut buffer[..len]);
    if buffer.len() <= SCRATCH_KEPT {
        SCRATCH.with(|s| *s[which as usize].borrow_mut() = buffer);
    }
    done
}

/// Bytes of each [`Scratch`] a worker keeps: 6 workers, three each, 18 MiB
/// at most; larger requests take a buffer of their own, as before.
const SCRATCH_KEPT: usize = 1 << 20;

/// Nanoseconds workers spent reading files, for the debug summary.
static READING: AtomicU64 = AtomicU64::new(0);
/// The longest request served since the last line (ns, from its start to its end).
static LONGEST_REQUEST_NS: AtomicU64 = AtomicU64::new(0);

/// `VICTORY_DSTORAGE_LINE=1`: the requests' line once a second at info level (with the longest
/// request and the waiting count), not every 5 s at debug level: whether the title's streaming
/// waits on its reads at a given moment of the film.
fn per_second_line() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_DSTORAGE_LINE").is_ok_and(|v| v.trim() == "1"))
}

/// How often a read the host refuses is tried again (about 0.25 s in all).
const READ_RETRIES: u32 = 8;

/// Fills `out` (the source size) from the request's file or memory.
fn read_into(request: &Request, out: &mut [u8]) -> Result<(), HRESULT> {
    steps::timed(steps::READ, || read_into_now(request, out))
}

fn read_into_now(request: &Request, out: &mut [u8]) -> Result<(), HRESULT> {
    if request.options & MEMORY_SOURCE != 0 {
        // SAFETY: the title's source holds `out.len()` bytes until completion.
        out.copy_from_slice(unsafe { std::slice::from_raw_parts(request.source.cast(), out.len()) });
        return Ok(());
    }
    // Merged reads: the bytes of the joined read this worker holds.
    if merge::serve(request.source as usize, request.offset, out) {
        return Ok(());
    }
    // SAFETY: a file object we created; the title keeps it open.
    let files = &unsafe { &*request.source.cast::<Instance<File>>() }
        .state
        .files;
    let started = std::time::Instant::now();
    let (mut done, mut tries) = (0, 0);
    let result = loop {
        if done == out.len() {
            break Ok(());
        }
        let error = match files.read_at(&mut out[done..], request.offset + done as u64) {
            Ok(0) => break Err(END_OF_FILE),
            Ok(n) => {
                done += n;
                continue;
            }
            Err(error) => error,
        };
        // Title memory the GPU side guards again in the moment between our
        // opening it and the kernel's write fails the read (and a busy host
        // can refuse one): opened again and tried again, since the title
        // never learns of a failed read.
        tracing::warn!(
            %error,
            offset = request.offset,
            size = out.len(),
            done,
            tries,
            "dstorage: a read of the file failed"
        );
        if tries == READ_RETRIES {
            break Err(from_win32(&error));
        }
        std::thread::sleep(std::time::Duration::from_millis(1 << tries));
        tries += 1;
        victory_gpu::kernel_will_write(out.as_ptr() as usize + done, out.len() - done);
    };
    READING.fetch_add(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
    if lag::on() {
        lag::file_read(out.len() as u64, false, started.elapsed(), result.is_ok());
    }
    result
}

/// Runs `fill` on the destination's first `len` bytes; `fill` returns how
/// many it produced. GPU-visible destinations are host memory like the
/// rest (GPU address = CPU address), so an address is written in place;
/// physical pages are too when they are consecutive pages of one
/// allocation, and otherwise go through a buffer.
fn into_destination(
    request: &Request,
    len: usize,
    mut fill: impl FnMut(&mut [u8]) -> Result<usize, HRESULT>,
) -> Result<(), HRESULT> {
    let fill = |out: &mut [u8]| steps::timed(steps::FILL, || fill(out));
    steps::timed(steps::DEST, || into_destination_now(request, len, fill))
}

fn into_destination_now(
    request: &Request,
    len: usize,
    mut fill: impl FnMut(&mut [u8]) -> Result<usize, HRESULT>,
) -> Result<(), HRESULT> {
    if request.options & PAGE_DESTINATION == 0 {
        // (Counted where the destination is the own heap's pool in card memory:
        // `victory_gpu::ownheap`, `VICTORY_OWN_HEAP`.)
        victory_gpu::ownheap::streamed_into(request.destination as usize, len, request.options & (ZLIB | BCPACK) != 0);
        // After the GPU's page mappings put aside over the destination
        // (`victory_gpu::maps`; pool pages are written by page, below).
        victory_gpu::maps::clear(request.destination as usize, len);
        // Raw reads land through the kernel, which does not fault into the
        // GPU side's guard on title buffers; open them first, and until the
        // bytes are there.
        let writing = victory_gpu::kernel_writing(request.destination as usize, len);
        // SAFETY: the title's destination holds `destination_size` bytes, at
        // least `len`, and nothing else writes it until completion.
        let out = unsafe { std::slice::from_raw_parts_mut(request.destination.cast::<u8>(), len) };
        let filled = fill(out).map(drop);
        drop(writing);
        // Again now that the bytes are there: a texture looked at in between
        // was uploaded without them (`xmem::pages_written`).
        if super::xmem::stream_notice() {
            victory_gpu::kernel_will_write(request.destination as usize, len);
        } else {
            victory_gpu::title_memory_written(request.destination as usize, len, false);
        }
        return filled;
    }
    let offset = (request.page_offset & 0xffff) as usize;
    let list = request.destination.cast();
    let mut pages = page_list(list, offset, len);
    // The title sees its destination through the pages its list names: if
    // it names others by the time the data is written, they get it as well.
    // (Said aloud: by the title's protocol a submitted request's list stays
    // as it is.)
    for _ in 0..3 {
        into_pages(&pages, offset, len, &mut fill)?;
        let now = read_list(list, offset, len);
        if now == pages || !super::xmem::pages_known(&now, offset, len) {
            break;
        }
        tracing::warn!(
            list = format_args!("{list:p}"),
            offset,
            len,
            first = pages.first(),
            first_now = now.first(),
            "dstorage: a destination's page list changed during the write; written to its new pages too"
        );
        pages = now;
    }
    Ok(())
}

/// Runs `fill` on `len` bytes of `pages`, from `offset` into the first.
fn into_pages(
    pages: &[usize],
    offset: usize,
    len: usize,
    mut fill: impl FnMut(&mut [u8]) -> Result<usize, HRESULT>,
) -> Result<(), HRESULT> {
    // Consecutive pages of one allocation (the usual case): written in
    // place through one view.
    if let Some(mut window) = super::xmem::page_window(pages, offset, len) {
        steps::path(1);
        let filled = fill(window.bytes()).map(drop);
        super::xmem::pages_written(pages, offset, len);
        return filled;
    }
    steps::path(2);
    with_scratch(Scratch::Out, len, |data| {
        let n = fill(data)?;
        steps::timed(steps::SCATTER, || write_scattered(pages, offset, len, &data[..n]))
    })
}

/// Writes `data` (decoded for bytes `[offset, offset + len)` of `pages`) to
/// pages not all in one view, tried again while the host refuses.
fn write_scattered(pages: &[usize], offset: usize, len: usize, data: &[u8]) -> Result<(), HRESULT> {
    let n = data.len();
    // A page the title has just made, or a view the host refuses for a moment (commit
    // or address space short while a load maps many at once), can come right a little
    // later: tried again before the request fails (`VICTORY_DSTORAGE_RETRIES`, default 12,
    // about 1.5 s in all).
    static RETRIES: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let retries = *RETRIES.get_or_init(|| {
        std::env::var("VICTORY_DSTORAGE_RETRIES").ok().and_then(|v| v.parse().ok()).unwrap_or(12)
    });
    let mut written = super::xmem::write_physical(pages, offset, data);
    let mut tries = 0;
    while !written && tries < retries {
        std::thread::sleep(std::time::Duration::from_millis((2u64 << tries.min(6)).min(128)));
        tries += 1;
        written = super::xmem::write_physical(pages, offset, data);
    }
    if written {
        super::xmem::pages_written(pages, offset, n);
        if tries > 0 {
            tracing::info!(offset, len, tries, "dstorage: a destination's physical pages written after a retry");
        }
        Ok(())
    } else {
        let known = super::xmem::pages_known(pages, offset, len);
        tracing::warn!(known, last_error = std::io::Error::last_os_error().raw_os_error(), "dstorage: retries used up");
        // Said aloud: the title never reads a request's result
        // (it only polls for completion), so a destination left unwritten
        // is a model or texture that silently holds whatever its pages
        // held before.
        tracing::warn!(
            offset,
            len,
            pages = pages.len(),
            "dstorage: a destination's physical pages could not be written (unknown page or a host failure); its request fails"
        );
        Err(E_INVALIDARG)
    }
}

/// The page numbers `list` holds now, one per 64 KiB of destination.
fn read_list(list: *const usize, offset: usize, len: usize) -> Vec<usize> {
    (0..(offset + len).div_ceil(PAGE))
        // SAFETY: the title passes a page number per 64 KiB of
        // destination, which holds at least `len` bytes from `offset`;
        // it may be writing them.
        .map(|i| unsafe { list.add(i).read_volatile() })
        .collect()
}

/// The request's page numbers. A list is the part of the title's own page
/// table (one number per 64 KiB of its address range) that describes the
/// destination, filled in when the title submits the batch, so it is valid
/// here. It is only ever overwritten: an address the title unmapped keeps
/// the number of the page it had, which the title maps elsewhere soon after,
/// so a number the title owns says nothing about whether it is the right
/// one ([`half_submits`]). Page 0 does (an address never mapped yet): a list
/// with a page the title does not own is read again for a while, up to
/// 1.5 s; what it holds then is used as it is.
fn page_list(list: *const usize, offset: usize, len: usize) -> Vec<usize> {
    let mut pages = read_list(list, offset, len);
    if super::xmem::pages_known(&pages, offset, len) {
        return pages;
    }
    // Timed from here: what took long before was the lock on the page table
    // (which the title's mapping calls hold), not the list.
    let started = std::time::Instant::now();
    let mut known = false;
    while !known && started.elapsed().as_millis() < 1500 {
        std::thread::sleep(std::time::Duration::from_millis(1));
        pages = read_list(list, offset, len);
        known = super::xmem::pages_known(&pages, offset, len);
    }
    tracing::warn!(
        ms = started.elapsed().as_millis() as u64,
        known,
        "dstorage: a destination's page list was not filled in yet"
    );
    pages
}

/// Slots by the 2020 order, which the argument shapes at
/// the title's call sites match (0x18, 0x20, 0x30 and 0x40 are called).
static QUEUE_VTABLE: Methods<12> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<Queue> as *const (),
    release::<Queue> as *const (),
    enqueue_request as *const (), // 0x18
    enqueue_status as *const (),  // 0x20
    missing::<5> as *const (),    // 0x28 (2020: fence signal)
    submit as *const (),          // 0x30
    missing::<7> as *const (),    // 0x38 (2020: cancel by tag)
    close as *const (),           // 0x40
    missing::<9> as *const (),    // 0x48 (2020: error event)
    missing::<10> as *const (),   // 0x50 (2020: error record)
    missing::<11> as *const (),   // 0x58 (2020: queue info)
]);

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "dstorage",
        dlls: &["xcrdapi.dll"],
        exports: vec![hle_export!(DStorageGetFactory)],
    }
}

#[cfg(test)]
mod tests {
    use std::os::windows::ffi::OsStrExt;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::modules::xgameruntime::method;

    fn call<F: Copy>(object: *mut c_void, slot: usize) -> F {
        // SAFETY: every object here starts with the runtime header.
        method(unsafe { &*object.cast::<Object>() }, slot)
    }

    fn factory() -> *mut c_void {
        let mut factory = std::ptr::null_mut();
        assert_eq!(DStorageGetFactory(&FACTORY, &mut factory), S_OK);
        factory
    }

    fn open(path: &std::path::Path) -> *mut c_void {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let open: extern "system" fn(*mut c_void, *const u16, *const Guid, Out) -> HRESULT =
            call(factory(), 0x20);
        let mut file = std::ptr::null_mut();
        assert_eq!(
            open(factory(), wide.as_ptr(), std::ptr::null(), &mut file),
            S_OK
        );
        file
    }

    fn status_array(capacity: u32) -> *mut c_void {
        let create: extern "system" fn(
            *mut c_void,
            u32,
            *const c_char,
            *const Guid,
            Out,
        ) -> HRESULT = call(factory(), 0x28);
        let mut array = std::ptr::null_mut();
        let name = c"test".as_ptr();
        assert_eq!(
            create(factory(), capacity, name, std::ptr::null(), &mut array),
            S_OK
        );
        array
    }

    fn new_queue(source_type: u64) -> *mut c_void {
        let create: extern "system" fn(*mut c_void, *const QueueDesc, *const Guid, Out) -> HRESULT =
            call(factory(), 0x50);
        let desc = QueueDesc {
            source_type,
            capacity: 0x80,
            priority: 0,
            name: c"test".as_ptr(),
            unknown: 1,
        };
        let mut queue = std::ptr::null_mut();
        assert_eq!(create(factory(), &desc, std::ptr::null(), &mut queue), S_OK);
        queue
    }

    fn request(
        options: u64,
        destination: *mut c_void,
        destination_size: usize,
        source: *const c_void,
        offset: u64,
        source_size: usize,
    ) -> Request {
        Request {
            options,
            destination,
            page_offset: 0,
            destination_size: destination_size as u32,
            source,
            offset,
            source_size: source_size as u32,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        }
    }

    fn enqueue(queue: *mut c_void, request: &Request) {
        let f: extern "system" fn(*mut c_void, *const Request) = call(queue, 0x18);
        f(queue, request);
    }

    fn enqueue_status(queue: *mut c_void, array: *mut c_void, index: u32) {
        let f: extern "system" fn(*mut c_void, *mut c_void, u32) = call(queue, 0x20);
        f(queue, array, index);
    }

    fn void(object: *mut c_void, slot: usize) {
        let f: extern "system" fn(*mut c_void) = call(object, slot);
        f(object);
    }

    fn result(array: *mut c_void, index: u32) -> HRESULT {
        let f: extern "system" fn(*mut c_void, u32) -> HRESULT = call(array, 0x20);
        f(array, index)
    }

    /// Polls as the title does, then returns the entry's result.
    fn wait(array: *mut c_void, index: u32) -> HRESULT {
        let done: extern "system" fn(*mut c_void, u32) -> bool = call(array, 0x18);
        let start = Instant::now();
        while !done(array, index) {
            assert!(start.elapsed() < Duration::from_secs(10), "never completed");
            std::thread::sleep(Duration::from_millis(1));
        }
        result(array, index)
    }

    fn file_with(bytes: &[u8]) -> (tempfile::TempDir, *mut c_void) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.bin");
        std::fs::write(&path, bytes).unwrap();
        let file = open(&path);
        (dir, file)
    }

    fn pattern(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    #[test]
    fn request_layout_is_the_titles() {
        assert_eq!(size_of::<Request>(), 0x48);
        assert_eq!(std::mem::offset_of!(Request, destination_size), 0x18);
        assert_eq!(std::mem::offset_of!(Request, source), 0x20);
        assert_eq!(std::mem::offset_of!(Request, source_size), 0x30);
        assert_eq!(std::mem::offset_of!(Request, name), 0x40);
        assert_eq!(std::mem::offset_of!(QueueDesc, unknown), 0x18);
    }

    fn compress_zlib(plain: &[u8]) -> Vec<u8> {
        let mut buf = vec![0u8; zlib_rs::compress_bound(plain.len())];
        let (packed, rc) =
            zlib_rs::compress_slice(&mut buf, plain, zlib_rs::DeflateConfig::new(6));
        assert_eq!(rc, zlib_rs::ReturnCode::Ok);
        packed.to_vec()
    }

    #[test]
    fn raw_and_zlib_reads_from_a_file() {
        let plain = pattern(300_000);
        let packed = compress_zlib(&plain);
        let mut contents = plain.clone();
        contents.extend_from_slice(&packed);
        let (_dir, file) = file_with(&contents);
        let (queue, array) = (new_queue(0), status_array(1));

        let mut raw = vec![0u8; 1000];
        let mut inflated = vec![0u8; plain.len()];
        let at = |b: &mut Vec<u8>| b.as_mut_ptr().cast();
        enqueue(queue, &request(0, at(&mut raw), 1000, file, 5000, 1000));
        let offset = plain.len() as u64;
        let zlib = request(
            ZLIB,
            at(&mut inflated),
            plain.len(),
            file,
            offset,
            packed.len(),
        );
        enqueue(queue, &zlib);
        enqueue_status(queue, array, 0);
        assert_eq!(result(array, 0), E_PENDING, "pending until done");
        void(queue, 0x30);
        assert_eq!(wait(array, 0), S_OK);
        assert_eq!(raw, plain[5000..6000]);
        assert_eq!(inflated, plain);
        void(queue, 0x40);
    }

    #[test]
    fn memory_sources_inflate_too() {
        let plain = pattern(70_000);
        let packed = compress_zlib(&plain);
        let (queue, array) = (new_queue(1), status_array(1));
        let mut out = vec![0u8; plain.len()];
        let options = ZLIB | MEMORY_SOURCE;
        let r = request(
            options,
            out.as_mut_ptr().cast(),
            out.len(),
            packed.as_ptr().cast(),
            0,
            packed.len(),
        );
        enqueue(queue, &r);
        enqueue_status(queue, array, 0);
        void(queue, 0x30);
        assert_eq!(wait(array, 0), S_OK);
        assert_eq!(out, plain);
    }

    #[test]
    fn statuses_complete_in_order_with_the_first_failure() {
        let contents = pattern(4096);
        let (_dir, file) = file_with(&contents);
        let (queue, array) = (new_queue(0), status_array(3));
        // Requests in flight together run in any order, so none of them
        // shares a destination (failed ones leave theirs undefined).
        let mut buffers = [[0u8; 16]; 5];
        let [failed, failed_too, out, other, bcpack] = buffers.each_mut().map(|b| b.as_mut_ptr().cast());

        // Segment 0: a read past the end, then a bad stream; the first wins.
        enqueue(queue, &request(0, failed, 16, file, 4090, 16));
        enqueue(queue, &request(ZLIB, failed_too, 16, file, 0, 16));
        enqueue_status(queue, array, 0);
        // Segment 1: two reads.
        enqueue(queue, &request(0, other, 16, file, 0, 16));
        enqueue(queue, &request(0, out, 16, file, 100, 16));
        enqueue_status(queue, array, 1);
        void(queue, 0x30);
        // Segment 2: a BCPack request (BC7) whose stream is empty fails.
        with_test_tables();
        enqueue(queue, &request(7 << 1, bcpack, 16, file, 0, 0));
        enqueue_status(queue, array, 2);
        void(queue, 0x30);

        assert_eq!(wait(array, 2), INVALID_DATA);
        assert_eq!(result(array, 0), END_OF_FILE);
        assert_eq!(result(array, 1), S_OK);
        assert_eq!(buffers[2], contents[100..116]);
        assert_eq!(buffers[3], contents[..16]);
    }

    #[test]
    fn half_a_queue_waits_for_the_submit() {
        use crate::modules::xmem;
        // Two pages the title owns: the one its list still names from
        // earlier, and the one it maps for this batch when it submits.
        let mut pages = [0usize; 2];
        let mut n = 2;
        assert_eq!(xmem::XMemAllocatePhysicalPages(0, &mut n, pages.as_mut_ptr()), 1);
        let [stale, right] = pages;
        let plain = pattern(64);
        let mut list = [stale];
        let (queue, array) = (new_queue(1), status_array(1));
        // More than half of the queue's 128.
        for i in 0..100 {
            let mut r = request(
                PAGE_DESTINATION | MEMORY_SOURCE,
                list.as_mut_ptr().cast(),
                plain.len(),
                plain.as_ptr().cast(),
                0,
                plain.len(),
            );
            r.page_offset = i * 64;
            enqueue(queue, &r);
        }
        std::thread::sleep(Duration::from_millis(50));
        // SAFETY: our own list, which a worker may be reading.
        unsafe { std::ptr::write_volatile(list.as_mut_ptr(), right) };
        enqueue_status(queue, array, 0);
        void(queue, 0x30);
        assert_eq!(wait(array, 0), S_OK);
        let bytes = |page: usize| -> Vec<u8> {
            xmem::page_window(&[page], 0, 6400).unwrap().bytes().to_vec()
        };
        assert!(bytes(stale) == [0; 6400], "written to the page the list named before");
        assert!(bytes(right) == plain.repeat(100), "not written to the page the list names");
    }

    #[test]
    fn a_full_queue_submits_itself() {
        let (_dir, file) = file_with(&pattern(64));
        let create: extern "system" fn(*mut c_void, *const QueueDesc, *const Guid, Out) -> HRESULT =
            call(factory(), 0x50);
        let desc = QueueDesc {
            source_type: 0,
            capacity: 4,
            priority: 1,
            name: c"small".as_ptr(),
            unknown: 1,
        };
        let mut queue = std::ptr::null_mut();
        assert_eq!(create(factory(), &desc, std::ptr::null(), &mut queue), S_OK);
        let array = status_array(1);
        let mut outs = [[0u8; 16]; 4];
        for out in &mut outs[..2] {
            enqueue(queue, &request(0, out.as_mut_ptr().cast(), 16, file, 8, 16));
        }
        enqueue_status(queue, array, 0);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(result(array, 0), E_PENDING, "three of four: not submitted");
        // One more than fits: would wait for good.
        for out in &mut outs[2..] {
            enqueue(queue, &request(0, out.as_mut_ptr().cast(), 16, file, 8, 16));
        }
        assert_eq!(wait(array, 0), S_OK);
        void(queue, 0x40);
        assert!(outs[..2].iter().all(|out| out[..] == pattern(64)[8..24]));
    }

    #[test]
    fn a_list_that_changes_during_the_write_has_its_new_pages_written() {
        use crate::modules::xmem;
        let mut pages = [0usize; 4];
        let mut n = 4;
        assert_eq!(xmem::XMemAllocatePhysicalPages(0, &mut n, pages.as_mut_ptr()), 1);
        // In place (consecutive pages) and through a buffer.
        for old in [[pages[0], pages[1]], [pages[1], pages[0]]] {
            let new = [pages[3], pages[2]];
            let mut list = old;
            let at = list.as_mut_ptr();
            let len = PAGE + 100;
            let r = request(PAGE_DESTINATION, at.cast(), len, std::ptr::null(), 0, len);
            let mut runs = 0;
            let written = into_destination(&r, len, |out| {
                runs += 1;
                out.fill(0xa5);
                // SAFETY: our own list.
                unsafe { at.cast::<[usize; 2]>().write_volatile(new) };
                Ok(out.len())
            });
            assert_eq!((written, runs), (Ok(()), 2));
            assert!(xmem::page_window(&new[..1], 0, PAGE).unwrap().bytes().iter().all(|&b| b == 0xa5));
            assert!(xmem::page_window(&new[1..], 0, 100).unwrap().bytes().iter().all(|&b| b == 0xa5));
            for page in new {
                xmem::page_window(&[page], 0, PAGE).unwrap().bytes().fill(0);
            }
        }
    }

    #[test]
    fn a_read_into_memory_guarded_for_a_moment_is_tried_again() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, PAGE_READONLY, VirtualAlloc, VirtualProtect,
        };
        let plain = pattern(3 * 4096);
        let (_dir, file) = file_with(&plain);
        // SAFETY: a fresh allocation; its middle page is read-only until the
        // thread opens it, as a guard of the GPU side's would be.
        let at = unsafe {
            VirtualAlloc(std::ptr::null(), plain.len(), MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE)
        } as usize;
        assert_ne!(at, 0);
        let protect = move |to| {
            let mut old = 0;
            // SAFETY: as above.
            unsafe { VirtualProtect((at + 4096) as *const _, 4096, to, &mut old) }
        };
        assert_ne!(protect(PAGE_READONLY), 0);
        let opener = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            protect(PAGE_READWRITE)
        });
        let r = request(0, at as *mut c_void, plain.len(), file, 0, plain.len());
        assert_eq!(execute(&r), Ok(()));
        assert_ne!(opener.join().unwrap(), 0);
        // SAFETY: as above, all of it readable.
        assert_eq!(unsafe { std::slice::from_raw_parts(at as *const u8, plain.len()) }, plain);
    }

    /// What ways of reading a file give, at `VICTORY_BENCH_FILE` (a file of
    /// the title's, only read): 24 threads, requests of 48 KiB at random,
    /// first from places nobody read lately, then the same once more.
    /// `VICTORY_BENCH_FILE=... cargo test --release -p victory-hle --lib
    /// read_bench -- --ignored --nocapture`
    #[test]
    #[ignore = "a benchmark"]
    fn read_bench() {
        const THREADS: usize = 24;
        const SIZE: usize = 48 << 10;
        const READS: usize = 12_000;
        let path = std::env::var("VICTORY_BENCH_FILE").expect("VICTORY_BENCH_FILE");
        let len = std::fs::metadata(&path).unwrap().len();
        let mut seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64 | 1;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..2 {
            for mode in [Io::One, Io::Handles, Io::Overlapped, Io::Direct] {
                let file = Files::open_for_test(&path, mode);
                let at: Vec<u64> = (0..READS).map(|_| (random() % (len - SIZE as u64)) & !15).collect();
                for pass in ["cold", "again"] {
                    let next = std::sync::atomic::AtomicUsize::new(0);
                    let busy = AtomicU64::new(0);
                    let start = Instant::now();
                    std::thread::scope(|s| {
                        for _ in 0..THREADS {
                            s.spawn(|| {
                                let mut out = vec![0u8; SIZE];
                                while let Some(&at) = at.get(next.fetch_add(1, Ordering::Relaxed)) {
                                    let began = Instant::now();
                                    let mut done = 0;
                                    while done < SIZE {
                                        done += file.read_at(&mut out[done..], at + done as u64).unwrap();
                                    }
                                    busy.fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
                                }
                            });
                        }
                    });
                    let took = start.elapsed().as_secs_f64();
                    println!(
                        "{round} {mode:?} {pass}: {:.0} MB/s, {:.2} ms a read",
                        (READS * SIZE) as f64 / took / 1e6,
                        busy.load(Ordering::Relaxed) as f64 / READS as f64 / 1e3
                    );
                }
            }
        }
    }

    /// Every way of reading a file gives its bytes, also past its end.
    #[test]
    fn every_way_of_reading_gives_the_same_bytes() {
        let plain = pattern(300_001);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.bin");
        std::fs::write(&path, &plain).unwrap();
        for mode in [Io::One, Io::Handles, Io::Overlapped, Io::Direct] {
            let file = Files::open_for_test(path.to_str().unwrap(), mode);
            for (at, len) in [(0, 4096), (1, 100), (4095, 2), (8192, 200_000), (12_345, 250_000), (299_990, 11), (300_000, 1)] {
                let mut out = vec![0u8; len];
                let mut done = 0;
                while done < len {
                    let n = file.read_at(&mut out[done..], (at + done) as u64).unwrap();
                    assert_ne!(n, 0, "{mode:?} {at} {len}");
                    done += n;
                }
                assert!(out == plain[at..at + len], "{mode:?} {at} {len}");
            }
            let mut out = [0u8; 16];
            assert_eq!(file.read_at(&mut out, 299_999).unwrap(), 2, "{mode:?}");
            assert_eq!(file.read_at(&mut out, 300_001).unwrap(), 0, "{mode:?}");
            assert_eq!(file.read_at(&mut out, 400_000).unwrap(), 0, "{mode:?}");
        }
    }

    /// Lanes without workers: what `start` picks, and when statuses land.
    fn lanes(staging: u64) -> Lanes {
        Lanes {
            lanes: HashMap::new(),
            next_id: 0,
            next_seq: 0,
            staged: 0,
            staging,
            starved: false,
            clock: [0; 3],
            now: 0,
            lane_now: [0; 3],
            done: Default::default(),
            refused: 0,
            bcpack: Default::default(),
            since: None,
            merge: || None,
            joins: HashMap::new(),
        }
    }

    fn read(lanes: &mut Lanes, id: u64, options: u64, size: u32) {
        let mut r = request(options, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0);
        (r.destination_size, r.source_size) = (size, size);
        let lane = lanes.lanes.get_mut(&id).unwrap();
        let note = Note::default();
        lane.unsubmitted.push(Command::Read(Read { request: r, note }));
    }

    #[test]
    fn priorities_share_by_bytes_about_tenfold() {
        let mut l = lanes(STAGING);
        l.lanes.insert(0, Lane::new(0, 4096));
        l.lanes.insert(1, Lane::new(1, 4096));
        l.lanes.insert(2, Lane::new(2, 4096)); // real-time: as high
        for _ in 0..400 {
            for id in 0..3 {
                read(&mut l, id, 0, 4096);
            }
        }
        (0..3).for_each(|id| l.submit(id, false));
        let mut started = [0u32; 3];
        for _ in 0..330 {
            let job = l.start().unwrap();
            started[job.lane as usize] += 1;
            l.finish(&job, Ok(()));
        }
        // Normal gets about a tenth of what high and real-time get together.
        assert_eq!(started[1] + started[2], 300, "{started:?}");
        assert_eq!(started[0], 30, "{started:?}");
        assert!(started[1].abs_diff(started[2]) <= 1, "{started:?}");
    }

    #[test]
    fn staging_bounds_compressed_bytes_in_flight() {
        let mut l = lanes(100);
        l.lanes.insert(0, Lane::new(0, 64));
        read(&mut l, 0, ZLIB, 60);
        read(&mut l, 0, ZLIB, 60);
        read(&mut l, 0, 0, 1000); // raw: straight to its destination
        l.submit(0, false);
        let first = l.start().unwrap();
        assert!(l.start().is_none(), "60 + 60 > 100");
        l.finish(&first, Ok(()));
        let second = l.start().unwrap();
        let raw = l.start().unwrap();
        assert_eq!((second.staging, raw.staging), (60, 0));
        // Alone, a request larger than the buffer still runs.
        read(&mut l, 0, ZLIB, 500);
        l.submit(0, false);
        assert!(l.start().is_none());
        l.finish(&second, Ok(()));
        assert!(l.start().is_some());
    }

    #[test]
    fn a_status_waits_for_every_earlier_read() {
        let mut l = lanes(STAGING);
        l.lanes.insert(0, Lane::new(0, 64));
        let array = status_array(2).cast::<Instance<StatusArray>>();
        let status = |index| {
            add_ref_instance(array);
            Command::Status(Status { array, index, enqueued: 0 })
        };
        read(&mut l, 0, 0, 16);
        read(&mut l, 0, 0, 16);
        l.lanes.get_mut(&0).unwrap().unsubmitted.push(status(0));
        read(&mut l, 0, 0, 16);
        l.lanes.get_mut(&0).unwrap().unsubmitted.push(status(1));
        // SAFETY: an array we created.
        for entry in unsafe { &(*array).state.entries }.iter() {
            entry.store(E_PENDING, Ordering::Release);
        }
        l.submit(0, false);
        let jobs: Vec<Job> = (0..3).map(|_| l.start().unwrap()).collect();
        // The last read and the first finish; the second then fails.
        l.finish(&jobs[2], Ok(()));
        l.finish(&jobs[0], Ok(()));
        let results = || (result(array.cast(), 0), result(array.cast(), 1));
        assert_eq!(results(), (E_PENDING, E_PENDING));
        l.finish(&jobs[1], Err(INVALID_DATA));
        assert_eq!(results(), (INVALID_DATA, S_OK));
    }

    fn read_from(lanes: &mut Lanes, id: u64, options: u64, file: usize, offset: u64, size: u32) {
        let mut r = request(options, 0x1000 as *mut c_void, size as usize, file as *const c_void, offset, size as usize);
        r.intermediate_size = 0;
        let lane = lanes.lanes.get_mut(&id).unwrap();
        lane.unsubmitted.push(Command::Read(Read { request: r, note: Note::default() }));
    }

    #[test]
    fn merged_reads_start_a_join_together_and_statuses_wait_for_all_of_it() {
        let mut l = lanes(STAGING);
        l.merge = || Some(merge::Limits { gap: 64 << 10, most: 1 << 20 });
        l.lanes.insert(0, Lane::new(0, 64));
        let array = status_array(2).cast::<Instance<StatusArray>>();
        let status = |index| {
            add_ref_instance(array);
            Command::Status(Status { array, index, enqueued: 0 })
        };
        let (a, b) = (0x10_0000, 0x20_0000);
        read_from(&mut l, 0, ZLIB, a, 200, 100); // seq 0: joins with 1 (first in queue order)
        read_from(&mut l, 0, 0, a, 0, 100); // seq 1
        read_from(&mut l, 0, ZLIB, b, 0, 100); // seq 2: alone (another file)
        l.lanes.get_mut(&0).unwrap().unsubmitted.push(status(0)); // seq 3
        read_from(&mut l, 0, 0, a, 300, 100); // seq 4: after the status, so not with 0 and 1
        read_from(&mut l, 0, MEMORY_SOURCE, a, 400, 100); // seq 5: from memory, never joined
        l.lanes.get_mut(&0).unwrap().unsubmitted.push(status(1)); // seq 6
        // SAFETY: an array we created.
        for entry in unsafe { &(*array).state.entries }.iter() {
            entry.store(E_PENDING, Ordering::Release);
        }
        l.submit(0, false);
        let lane = &l.lanes[&0];
        assert_eq!((lane.reads.len(), lane.following, lane.entries()), (4, 1, 7), "a follower still holds its place on the queue");

        let join = l.start().unwrap();
        let span = join.span.unwrap();
        assert_eq!((join.seq, span.file, span.offset, span.len), (0, a, 0, 300));
        assert_eq!(join.members.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![1]);
        assert_eq!((join.staging, join.members[0].staging), (300, 0), "the join holds its buffer once");
        let alone: Vec<Job> = (0..3).map(|_| l.start().unwrap()).collect();
        assert_eq!(alone.iter().map(|j| (j.seq, j.span.is_some())).collect::<Vec<_>>(), vec![(2, false), (4, false), (5, false)]);
        assert!(l.start().is_none());
        assert_eq!(l.staged, 400, "the join's 300 and the compressed single read's 100");

        // The join's read is done: its two requests come back as single
        // jobs, before any new read, each served from the shared bytes.
        l.joined_read(join, merge::Joined::for_test(a, 0, vec![7; 300]));
        let first = l.start().unwrap();
        let second = l.start().unwrap();
        assert!(l.start().is_none());
        assert_eq!((first.seq, second.seq), (0, 1));
        assert!(first.span.is_none() && first.members.is_empty() && first.joined.as_ref().is_some_and(|j| j.read()));
        assert_eq!((first.staging, second.staging, l.staged), (0, 0, 400), "the buffer's staging stays with the join");

        let results = || (result(array.cast(), 0), result(array.cast(), 1));
        l.finish(&alone[0], Ok(()));
        l.finish(&alone[1], Ok(()));
        l.finish(&alone[2], Ok(()));
        assert_eq!(results(), (E_PENDING, E_PENDING), "both wait for the join (every earlier read)");
        // Its requests finish in either order, on any worker.
        l.finish(&second, Err(INVALID_DATA));
        assert_eq!(results(), (E_PENDING, E_PENDING), "the join's first request still runs");
        assert_eq!(l.staged, 300);
        l.finish(&first, Ok(()));
        assert_eq!(results(), (INVALID_DATA, S_OK));
        assert_eq!((l.staged, l.lanes[&0].entries(), l.joins.len()), (0, 0, 0), "the last request frees the buffer's staging");
    }

    #[test]
    fn merged_reads_off_leave_every_request_alone() {
        let mut l = lanes(STAGING);
        l.lanes.insert(0, Lane::new(0, 64));
        read_from(&mut l, 0, 0, 0x10_0000, 0, 100);
        read_from(&mut l, 0, 0, 0x10_0000, 100, 100);
        l.submit(0, false);
        let jobs: Vec<Job> = (0..2).map(|_| l.start().unwrap()).collect();
        assert!(jobs.iter().all(|j| j.span.is_none() && j.members.is_empty()));
    }

    /// A batch of raw and zlib requests over two neighbourhoods of one file
    /// and one far range; the bytes each request should get.
    fn merged_batch(file: *mut c_void, plain: &[u8], packed: &[(u64, Vec<u8>, std::ops::Range<usize>)]) -> (Vec<Vec<u8>>, Vec<Vec<u8>>, Vec<Request>) {
        let mut outs: Vec<Vec<u8>> = Vec::new();
        let mut wants: Vec<Vec<u8>> = Vec::new();
        let mut asks: Vec<(u64, u64, usize, usize)> = Vec::new(); // options, offset, source, destination
        for (offset, len) in [(5000u64, 1000usize), (6500, 500), (400_000, 1000), (7000, 4000)] {
            asks.push((0, offset, len, len));
            wants.push(plain[offset as usize..offset as usize + len].to_vec());
        }
        for (offset, stream, range) in packed {
            asks.push((ZLIB, *offset, stream.len(), range.len()));
            wants.push(plain[range.clone()].to_vec());
        }
        for &(_, _, _, destination) in &asks {
            outs.push(vec![0u8; destination]);
        }
        let requests = asks
            .iter()
            .zip(outs.iter_mut())
            .map(|(&(options, offset, source, destination), out)| request(options, out.as_mut_ptr().cast(), destination, file, offset, source))
            .collect();
        (outs, wants, requests)
    }

    #[test]
    fn merged_reads_give_the_title_the_same_bytes_and_statuses() {
        let _forced = merge::Forced::on();
        let plain = pattern(600_000);
        let (first, second) = (compress_zlib(&plain[..200_000]), compress_zlib(&plain[200_000..300_000]));
        let mut contents = plain.clone();
        let at1 = contents.len() as u64;
        contents.extend_from_slice(&first);
        let at2 = contents.len() as u64;
        contents.extend_from_slice(&second);
        let (_dir, file) = file_with(&contents);
        let packed = [(at1, first, 0..200_000), (at2, second, 200_000..300_000)];
        let (mut outs, wants, requests) = merged_batch(file, &plain, &packed);
        let (queue, array) = (new_queue(0), status_array(1));
        let served = merge::SERVED.load(Ordering::Relaxed);
        for r in &requests {
            enqueue(queue, r);
        }
        enqueue_status(queue, array, 0);
        void(queue, 0x30);
        assert_eq!(wait(array, 0), S_OK);
        for (i, (out, want)) in outs.iter_mut().zip(&wants).enumerate() {
            assert!(out == want, "request {i}");
        }
        // Three at 5000-11000 and the two streams join; the far one reads alone.
        assert!(merge::SERVED.load(Ordering::Relaxed) >= served + 5);
        void(queue, 0x40);
    }

    #[test]
    fn a_failed_joined_read_falls_back_to_single_reads_with_their_own_errors() {
        let _forced = merge::Forced::on();
        let contents = pattern(4096);
        let (_dir, file) = file_with(&contents);
        merge::FAIL_FILE.store(file as usize, Ordering::Relaxed);
        let (queue, array) = (new_queue(0), status_array(2));
        let mut buffers = [[0u8; 16]; 4];
        let [first, second, past, after] = buffers.each_mut().map(|b| b.as_mut_ptr().cast());
        let failed = merge::JOINED_FAILED.load(Ordering::Relaxed);
        // Stretch 0: two good reads and one past the end, all near.
        enqueue(queue, &request(0, first, 16, file, 0, 16));
        enqueue(queue, &request(0, past, 16, file, 4090, 16));
        enqueue(queue, &request(0, second, 16, file, 100, 16));
        enqueue_status(queue, array, 0);
        // Stretch 1: good reads only.
        enqueue(queue, &request(0, after, 16, file, 200, 16));
        enqueue(queue, &request(0, std::ptr::null_mut(), 16, file, 300, 16)); // no destination: fails alone, never joined
        enqueue_status(queue, array, 1);
        void(queue, 0x30);
        assert_eq!(wait(array, 1), E_INVALIDARG);
        assert_eq!(result(array, 0), END_OF_FILE, "the read past the end fails as it does alone");
        assert_eq!(buffers[0], contents[..16]);
        assert_eq!(buffers[1], contents[100..116]);
        assert_eq!(buffers[3], contents[200..216]);
        assert!(merge::JOINED_FAILED.load(Ordering::Relaxed) > failed, "the joined read failed and its requests read alone");
        merge::FAIL_FILE.store(0, Ordering::Relaxed);
        void(queue, 0x40);
    }

    #[test]
    fn the_check_compares_a_slice_with_the_requests_own_read() {
        let contents = pattern(10_000);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.bin");
        std::fs::write(&path, &contents).unwrap();
        let files = Files::open_for_test(path.to_str().unwrap(), Io::Handles);
        assert_eq!(merge::check::compare(&files, 100, &contents[100..200]), Some(true));
        let mut wrong = contents[100..200].to_vec();
        wrong[7] ^= 1;
        assert_eq!(merge::check::compare(&files, 100, &wrong), Some(false));
        assert_eq!(merge::check::compare(&files, 9_990, &[0u8; 20]), None, "past the end");
    }

    /// The title's requests of a streaming log, replayed through our queues
    /// and workers with their real files, offsets, sizes and codecs, decoded
    /// into memory of our own (page destinations become plain buffers),
    /// without the title. One thread per queue of the log submits its
    /// batches at their logged times (relative to the window's start) and
    /// waits for each, as the title does. The packages are opened read-only
    /// through the factory; nothing of them is kept or written.
    ///
    /// `VICTORY_REPLAY_LOG=<log> VICTORY_REPLAY_GAME=<folder>
    /// VICTORY_REPLAY_WINDOWS=<from ms>-<to ms>:<mode>,...` (mode `off`,
    /// `serial`, `spread`, or `mark`: joins planned but every request read
    /// alone, so the requests that would join are timed as singles), with `VICTORY_STREAM_LAG=1` and
    /// `VICTORY_DSTORAGE_WORKERS=6`, in a release build: `cargo test --release
    /// ... replay_a_streaming_log -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads the game's packages; VICTORY_REPLAY_* name the log, folder and windows"]
    fn replay_a_streaming_log() {
        use std::collections::{BTreeMap, HashMap};
        use std::io::BufRead;
        assert!(lag::on(), "set VICTORY_STREAM_LAG=1");
        let log = std::env::var("VICTORY_REPLAY_LOG").expect("VICTORY_REPLAY_LOG");
        let game = std::path::PathBuf::from(std::env::var("VICTORY_REPLAY_GAME").expect("VICTORY_REPLAY_GAME"));
        let windows: Vec<(u64, u64, String)> = std::env::var("VICTORY_REPLAY_WINDOWS")
            .expect("VICTORY_REPLAY_WINDOWS")
            .split(',')
            .map(|w| {
                let (range, mode) = w.split_once(':').expect("<from>-<to>:<mode>");
                let (a, b) = range.split_once('-').expect("<from>-<to>");
                (a.trim().parse().unwrap(), b.trim().parse().unwrap(), mode.trim().to_string())
            })
            .collect();
        // One pass over the log: files, intermediate sizes, requests.
        let mut names: HashMap<String, String> = HashMap::new();
        let mut intermediate: HashMap<(u64, u64), u32> = HashMap::new();
        // (lane, seq, file, offset, source, destination, options, submitted, done)
        let mut rows: Vec<(u64, u64, String, u64, u32, u32, u64, u64, u64)> = Vec::new();
        let (lo, hi) = (windows.iter().map(|w| w.0).min().unwrap(), windows.iter().map(|w| w.1).max().unwrap());
        for line in std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(&log).unwrap()).lines() {
            let line = line.unwrap();
            let p: Vec<&str> = line.split('\t').collect();
            match p.as_slice() {
                ["F", addr, name] => {
                    names.insert(addr.to_string(), name.to_string());
                }
                ["T", lane, seq, _, mid, ..] => {
                    intermediate.insert((lane.parse().unwrap(), seq.parse().unwrap()), mid.parse().unwrap());
                }
                ["R", lane, seq, file, offset, source, destination, options, _, submitted, _, done, _] => {
                    let done: u64 = done.parse().unwrap();
                    if done < lo || done > hi {
                        continue;
                    }
                    rows.push((
                        lane.parse().unwrap(),
                        seq.parse().unwrap(),
                        file.to_string(),
                        offset.parse().unwrap(),
                        source.parse().unwrap(),
                        destination.parse().unwrap(),
                        u64::from_str_radix(options, 16).unwrap(),
                        submitted.parse().unwrap(),
                        done,
                    ));
                }
                _ => {}
            }
        }
        // Our file objects, opened read-only through the factory.
        let mut files: HashMap<String, usize> = HashMap::new();
        for row in &rows {
            if row.6 & MEMORY_SOURCE != 0 || files.contains_key(&row.2) {
                continue;
            }
            let name = &names[&row.2];
            let rest = name.split_once(":\\").map_or(name.as_str(), |(_, r)| r);
            files.insert(row.2.clone(), open(&game.join(rest)) as usize);
        }
        println!("# {} requests in the windows, {} files", rows.len(), files.len());
        println!("window\tmode\trequests\tbatches\twall s\tlate batches\tfile reads\tunder 50 us %\tMB read\tjoined n\tjoined ms p50/p95/max\talone n\talone ms p50/p95/max\tall ms p50/p95/p99/max\tbatch ms p50/p95/p99/max\tfailed");
        for (from, to, mode) in &windows {
            // `mark`: joins planned, nothing read for them: every request of a
            // join reads alone, as without merging, but is counted as joined.
            merge::SERIAL_FOR_TEST.store(
                match mode.as_str() {
                    "serial" => 1,
                    "mark" => 3,
                    _ => 2,
                },
                Ordering::Relaxed,
            );
            let merging = mode != "off";
            // By lane, batches: runs of consecutive numbers submitted within 1 ms.
            /// A request as numbers only (its pointers are file objects and null), for the lanes' threads.
            struct Plain(Request);
            // SAFETY: a file object pointer the factory made and a null destination.
            unsafe impl Sync for Plain {}
            unsafe impl Send for Plain {}
            let mut lanes: BTreeMap<u64, Vec<Vec<(u64, Plain)>>> = BTreeMap::new();
            let mut mine: Vec<_> = rows.iter().filter(|r| r.8 >= *from && r.8 <= *to && r.6 & MEMORY_SOURCE == 0).collect();
            mine.sort_by_key(|r| (r.0, r.1));
            let mut last: Option<(u64, u64, u64)> = None;
            for r in &mine {
                let request = Request {
                    options: r.6 & !PAGE_DESTINATION,
                    destination: std::ptr::null_mut(),
                    page_offset: 0,
                    destination_size: r.5,
                    source: files[&r.2] as *const c_void,
                    offset: r.3,
                    source_size: r.4,
                    intermediate_size: intermediate.get(&(r.0, r.1)).copied().unwrap_or(0),
                    tag: 0,
                    name: std::ptr::null(),
                };
                let batches = lanes.entry(r.0).or_default();
                let new = last.is_none_or(|(lane, seq, at)| lane != r.0 || seq + 1 != r.1 || at.abs_diff(r.7) > 1);
                if new {
                    batches.push(Vec::new());
                }
                batches.last_mut().unwrap().push((r.7, Plain(request)));
                last = Some((r.0, r.1, r.7));
            }
            let batches: usize = lanes.values().map(Vec::len).sum();
            let _ = lag::take_totals();
            let started = Instant::now();
            let late = std::sync::atomic::AtomicU64::new(0);
            let batch_times = Mutex::new(lag::Hist::default());
            std::thread::scope(|scope| {
                for batches in lanes.values() {
                    let late = &late;
                    let batch_times = &batch_times;
                    scope.spawn(move || {
                        let _forced = merging.then(merge::Forced::on);
                        let (queue, array) = (new_queue(0), status_array(1));
                        let done: extern "system" fn(*mut c_void, u32) -> bool = call(array, 0x18);
                        for batch in batches {
                            let at = Duration::from_millis(batch[0].0.saturating_sub(*from));
                            match at.checked_sub(started.elapsed()) {
                                Some(wait) => std::thread::sleep(wait),
                                None if started.elapsed() - at > Duration::from_millis(100) => {
                                    late.fetch_add(1, Ordering::Relaxed);
                                }
                                None => {}
                            }
                            let mut outs: Vec<Vec<u8>> = batch.iter().map(|(_, r)| vec![0u8; r.0.destination_size as usize]).collect();
                            for ((_, r), out) in batch.iter().zip(outs.iter_mut()) {
                                let mut r = r.0;
                                r.destination = out.as_mut_ptr().cast();
                                enqueue(queue, &r);
                            }
                            enqueue_status(queue, array, 0);
                            void(queue, 0x30);
                            let waited = Instant::now();
                            while !done(array, 0) {
                                assert!(waited.elapsed() < Duration::from_secs(120), "a batch never completed");
                                std::thread::sleep(Duration::from_millis(1));
                            }
                            batch_times.lock().unwrap().add(waited.elapsed().as_micros() as u64);
                            drop(outs);
                        }
                        void(queue, 0x40);
                    });
                }
            });
            let wall = started.elapsed().as_secs_f64();
            let t = lag::take_totals();
            let batch_times = batch_times.into_inner().unwrap();
            let ms4 = |h: &lag::Hist| format!("{:.1}/{:.1}/{:.1}/{:.1}", h.quantile(0.5) as f64 / 1e3, h.quantile(0.95) as f64 / 1e3, h.quantile(0.99) as f64 / 1e3, h.max() as f64 / 1e3);
            let ms = |h: &lag::Hist| format!("{:.1}/{:.1}/{:.1}", h.quantile(0.5) as f64 / 1e3, h.quantile(0.95) as f64 / 1e3, h.max() as f64 / 1e3);
            println!(
                "{from}-{to}\t{mode}\t{}\t{batches}\t{wall:.1}\t{}\t{}\t{:.1}\t{:.1}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                mine.len(),
                late.load(Ordering::Relaxed),
                t.reads,
                100.0 * t.fast_reads as f64 / t.reads.max(1) as f64,
                t.read_bytes as f64 / 1e6,
                t.joined.len(),
                ms(&t.joined),
                t.alone.len(),
                ms(&t.alone),
                ms4(&t.all),
                ms4(&batch_times),
                t.failed,
            );
        }
    }

    #[test]
    fn zlib_then_bcpack() {
        with_test_tables();
        let packed = compress_zlib(&BC4_STREAM);
        let (_dir, file) = file_with(&packed);
        let (queue, array) = (new_queue(0), status_array(1));
        let mut out = [0u8; 16];
        let options = ZLIB | 4 << 1;
        let mut r = request(options, out.as_mut_ptr().cast(), 16, file, 0, packed.len());
        r.intermediate_size = BC4_STREAM.len() as u32;
        enqueue(queue, &r);
        enqueue_status(queue, array, 0);
        void(queue, 0x30);
        assert_eq!(wait(array, 0), S_OK);
        assert_eq!(out, bc4_blocks());
    }

    /// BCPack tables we made (uniform models; BC4 index pairs: low 3 bits,
    /// next 3 bits), in a folder kept for the test process.
    fn with_test_tables() {
        static DIR: OnceLock<()> = OnceLock::new();
        DIR.get_or_init(|| {
            let mut t = Vec::new();
            for m in 0..128 {
                let g = m / 16;
                for b in 0..9 {
                    let f: u16 = if b < g + 2 { 1 << (15 - g) } else { 0 };
                    t.extend_from_slice(&f.to_le_bytes());
                }
            }
            t.extend([0; 256 + 64 + 256]);
            t.extend((0..64u8).map(|v| (v & 7) | (v >> 3) << 4));
            t.resize(bcpack::TABLES_SIZE, 0);
            let dir = tempfile::tempdir().unwrap().keep();
            std::fs::write(dir.join("tables.bin"), t).unwrap();
            use_bcpack_tables(dir);
        });
    }

    /// Two BC4 blocks from the format's test encoder: endpoints 10, -3 with
    /// indices p -> p & 7, then the same block plus 1 everywhere.
    const BC4_STREAM: [u8; 88] = [
        0, 0, 0, 0, 0, 0, 0, 0, 5, 5, 5, 5, 4, 4, 4, 4, 1, 1, 1, 1, 0x10, 0x10, 0x10, 0x10, 2, 1,
        0, 0, 0, 0, 0, 0, 0, 0, 0x14, 5, 0x20, 0x68, 0xb0, 0xf8, 3, 3, 2, 2, 0x24, 0x24, 0x24,
        0x24, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 4, 4, 0x10, 0x10, 0x10, 0x10, 0, 0, 0, 0,
        0x20, 0x68, 0xb0, 0xf8, 0x24, 0x24, 0x24, 0x24, 0, 0, 0, 0, 0, 0, 0, 0,
    ];

    /// What `BC4_STREAM` unpacks to.
    fn bc4_blocks() -> [u8; 16] {
        let code = [0u64, 2, 3, 4, 5, 6, 7, 1];
        let block = |e0: u64, e1: u64, add: usize| {
            let bits = (0..16).fold(0, |a, p| a | code[(p + add) & 7] << (16 + 3 * p));
            (e0 | e1 << 8 | bits).to_le_bytes()
        };
        let mut out = [0; 16];
        out[..8].copy_from_slice(&block(138, 125, 0));
        out[8..].copy_from_slice(&block(139, 126, 1));
        out
    }

    #[test]
    fn bcpack_requests_unpack_into_the_destination() {
        with_test_tables();
        let mut contents = pattern(100);
        contents.extend_from_slice(&BC4_STREAM);
        let (_dir, file) = file_with(&contents);
        let (queue, array) = (new_queue(0), status_array(1));
        let mut out = [0u8; 16];
        enqueue(queue, &request(4 << 1, out.as_mut_ptr().cast(), 16, file, 100, 88));
        enqueue_status(queue, array, 0);
        void(queue, 0x30);
        assert_eq!(wait(array, 0), S_OK);
        assert_eq!(out, bc4_blocks());
    }

    #[test]
    fn a_closed_queue_completes_nothing() {
        let (_dir, file) = file_with(&pattern(64));
        let (queue, array) = (new_queue(0), status_array(1));
        let mut out = [0u8; 16];
        enqueue(queue, &request(0, out.as_mut_ptr().cast(), 16, file, 0, 16));
        enqueue_status(queue, array, 0);
        void(queue, 0x40);
        void(queue, 0x30);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(result(array, 0), E_PENDING);
        assert_eq!(out, [0; 16]);
    }

    #[test]
    fn physical_page_destinations() {
        use crate::modules::xmem;
        let mut pages = [0usize; 2];
        let mut n = 2;
        assert_eq!(
            xmem::XMemAllocatePhysicalPages(0, &mut n, pages.as_mut_ptr()),
            1
        );
        // Where the title would see them: a reservation of 64 KiB pages.
        let mapped = xmem::XMemVirtualAlloc(
            std::ptr::null_mut(),
            2 * PAGE,
            0x2000 | 0x2040_0000, // reserve, 64 KiB pages
            0,
            0x04,
        );
        assert!(!mapped.is_null());
        assert_eq!(
            xmem::XMemMapPhysicalPages(mapped, 2, pages.as_ptr()),
            mapped
        );

        let plain = pattern(100);
        let (queue, array) = (new_queue(1), status_array(1));
        let mut r = request(
            PAGE_DESTINATION | MEMORY_SOURCE,
            pages.as_mut_ptr().cast(),
            plain.len(),
            plain.as_ptr().cast(),
            0,
            plain.len(),
        );
        r.page_offset = (PAGE - 40) as u64; // across the page boundary
        enqueue(queue, &r);
        enqueue_status(queue, array, 0);
        void(queue, 0x30);
        assert_eq!(wait(array, 0), S_OK);
        // SAFETY: both pages are mapped read-write.
        let seen = unsafe { std::slice::from_raw_parts(mapped.cast::<u8>().add(PAGE - 40), 100) };
        assert_eq!(seen, plain);
    }
    #[test]
    fn zlib_into_pages_in_place_and_across_allocations() {
        use crate::modules::xmem;
        let allocate = |n: usize| {
            let (mut pages, mut given) = (vec![0usize; n], n);
            assert_eq!(
                xmem::XMemAllocatePhysicalPages(0, &mut given, pages.as_mut_ptr()),
                1
            );
            pages
        };
        let (a, b) = (allocate(3), allocate(1));
        let plain = pattern(2 * PAGE + 100);
        let packed = compress_zlib(&plain);
        // One allocation's pages in order (one window), then pages of two
        // (through a buffer), both from 50 bytes into the first.
        let mut destinations = [a.clone(), vec![a[0], a[1], b[0]]];
        let (queue, array) = (new_queue(1), status_array(1));
        for pages in &mut destinations {
            let mut r = request(
                ZLIB | PAGE_DESTINATION | MEMORY_SOURCE,
                pages.as_mut_ptr().cast(),
                plain.len(),
                packed.as_ptr().cast(),
                0,
                packed.len(),
            );
            r.page_offset = 50;
            enqueue(queue, &r);
        }
        enqueue_status(queue, array, 0);
        void(queue, 0x30);
        assert_eq!(wait(array, 0), S_OK);
        for pages in &destinations {
            let mapped = xmem::XMemVirtualAlloc(
                std::ptr::null_mut(),
                3 * PAGE,
                0x2000 | 0x2040_0000, // reserve, 64 KiB pages
                0,
                0x04,
            );
            assert!(!mapped.is_null());
            assert_eq!(
                xmem::XMemMapPhysicalPages(mapped, 3, pages.as_ptr()),
                mapped
            );
            // SAFETY: all three pages are mapped read-write.
            let seen = unsafe { std::slice::from_raw_parts(mapped.cast::<u8>(), 3 * PAGE) };
            assert!(seen[..50].iter().all(|&b| b == 0));
            assert_eq!(seen[50..50 + plain.len()], plain);
            assert_eq!(
                xmem::XMemMapPhysicalPages(mapped, 3, std::ptr::null()),
                mapped
            );
        }
        assert_eq!(xmem::XMemFreePhysicalPages(3, a.as_ptr()), 1);
        assert_eq!(xmem::XMemFreePhysicalPages(1, b.as_ptr()), 1);
    }

    #[test]
    fn zlib_inflate_handles_short_exact_empty_and_bad_streams() {
        for which in [Inflater::ZlibRs, Inflater::Libdeflate] {
            inflate_cases(which);
        }
    }

    fn inflate_cases(which: Inflater) {
        let inflate = |source: &[u8], out: &mut [u8]| inflate_with(which, source, out);
        let plain = pattern(65_537);
        let packed = compress_zlib(&plain);

        // Exact fit.
        let mut exact = vec![0u8; plain.len()];
        assert_eq!(inflate(&packed, &mut exact), Ok(plain.len()));
        assert_eq!(exact, plain);

        // Short stream into a larger buffer passes and returns bytes written;
        // guard bytes outside the slice passed to `inflate` stay untouched.
        let mut larger = vec![0xAA; plain.len() + 64];
        assert_eq!(
            inflate(&packed, &mut larger[..plain.len() + 32]),
            Ok(plain.len())
        );
        assert_eq!(&larger[..plain.len()], &plain[..]);
        assert!(larger[plain.len() + 32..].iter().all(|&b| b == 0xAA));

        // Empty valid stream passes for empty or non-empty destinations.
        let empty = compress_zlib(&[]);
        assert_eq!(inflate(&empty, &mut []), Ok(0));
        let mut scratch = [0x55u8; 4];
        assert_eq!(inflate(&empty, &mut scratch), Ok(0));

        // Oversized stream (destination too small, including empty) fails.
        let mut small = vec![0u8; plain.len() - 1];
        assert_eq!(inflate(&packed, &mut small), Err(INVALID_DATA));
        assert_eq!(inflate(&packed, &mut []), Err(INVALID_DATA));

        // Truncated stream (missing trailer or payload bytes) fails.
        let mut out = vec![0u8; plain.len()];
        assert_eq!(
            inflate(&packed[..packed.len() - 1], &mut out),
            Err(INVALID_DATA)
        );
        assert_eq!(
            inflate(&packed[..packed.len() / 2], &mut out),
            Err(INVALID_DATA)
        );
        assert_eq!(inflate(&[], &mut out), Err(INVALID_DATA));

        // Corrupt Adler-32 trailer fails.
        let mut bad_adler = packed.clone();
        *bad_adler.last_mut().unwrap() ^= 1;
        assert_eq!(inflate(&bad_adler, &mut out), Err(INVALID_DATA));

        // Corrupt header/payload fails, and subsequent valid inflate on the
        // same thread still succeeds (verifies thread-local state reset).
        let mut bad_body = packed.clone();
        bad_body[2] ^= 0xFF;
        assert_eq!(inflate(&bad_body, &mut out), Err(INVALID_DATA));
        assert_eq!(inflate(&packed, &mut out), Ok(plain.len()));
        assert_eq!(out, plain);
    }

    /// Bytes shaped like streamed data: literals (`literal` per thousand)
    /// between copies of 4 to 35 bytes from up to 4 KiB back. Packed at
    /// level 6: 300 per thousand to 0.14 of its size, 900 to 0.42, 990 to
    /// about 0.8 (`inflate_bench` prints them).
    fn synthetic(len: usize, literal: u64, mut seed: u64) -> Vec<u8> {
        let mut rand = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let r = rand();
            if out.len() < 64 || r % 1000 < literal {
                out.push((r >> 32) as u8);
            } else {
                let back = 1 + (r >> 16) as usize % out.len().min(4096);
                let n = 4 + (r >> 40) as usize % 32;
                for _ in 0..n.min(len - out.len()) {
                    out.push(out[out.len() - back]);
                }
            }
        }
        out
    }

    /// libdeflate and zlib-rs give the same bytes and the same failures over
    /// streams of the sizes the title's requests come in, whole, short of
    /// the buffer, past it, cut short, with bytes after the stream, and
    /// with a byte changed anywhere.
    #[test]
    fn inflaters_agree() {
        let mut seed = 7u64;
        let mut rand = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let (mut checked, mut short, mut over) = (0, 0, [0usize; 2]);
        for (i, &len) in [0, 1, 100, 4096, 65_536, 65_537, 300_000, 1 << 20].iter().enumerate() {
            for literal in [300, 900, 990] {
                let plain = synthetic(len, literal, i as u64 * 31 + literal);
                let packed = compress_zlib(&plain);
                let mut cases: Vec<(Vec<u8>, usize)> = vec![
                    (packed.clone(), len),
                    (packed.clone(), len + 37),
                    (packed.clone(), len.saturating_sub(1)),
                    (packed[..packed.len() - 1].to_vec(), len),
                    (packed[..packed.len() / 2].to_vec(), len),
                    ([&packed[..], &[1, 2, 3, 4][..]].concat(), len),
                ];
                for _ in 0..40 {
                    let mut bad = packed.clone();
                    let at = rand(bad.len());
                    bad[at] ^= 1 + rand(255) as u8;
                    cases.push((bad, len));
                }
                for (source, room) in cases {
                    let mut old = vec![0x5a; room];
                    let mut new = vec![0x5a; room];
                    let (a, b) = (
                        inflate_with(Inflater::ZlibRs, &source, &mut old),
                        inflate_with(Inflater::Libdeflate, &source, &mut new),
                    );
                    assert_eq!(a, b, "size {len}, literal {literal}, room {room}");
                    if let Ok(n) = a {
                        // What the stream holds is the same. Past a stream
                        // that ends short of its room zlib-rs writes over a
                        // few bytes (its copies run ahead in words),
                        // libdeflate none.
                        assert!(old[..n] == new[..n], "size {len}: bytes");
                        assert!(new[n..].iter().all(|&b| b == 0x5a), "libdeflate leaves what follows");
                        let past = |b: &[u8]| b[n..].iter().rposition(|&b| b != 0x5a).map_or(0, |i| i + 1);
                        if n < room {
                            short += 1;
                            over[0] = over[0].max(past(&old));
                            over[1] = over[1].max(past(&new));
                        }
                    }
                    checked += 1;
                }
            }
        }
        println!("{checked} streams, {short} short of their room: written past their end up to {} bytes by zlib-rs, {} by libdeflate", over[0], over[1]);
        assert!(checked > 700 && short > 0);
    }

    /// zlib-rs against libdeflate on this PC, one thread, at the sizes the
    /// title's requests come in.
    /// `cargo test --profile diag -p victory-hle --lib inflate_bench -- --ignored --nocapture`
    #[test]
    #[ignore = "a benchmark"]
    fn inflate_bench() {
        for literal in [300, 900, 990] {
            for len in [16 << 10, 64 << 10, 256 << 10, 1 << 20, 4 << 20] {
                let plain = synthetic(len, literal, len as u64 + literal);
                let packed = compress_zlib(&plain);
                let mut out = vec![0u8; len];
                let mut line = format!("{:>5} KiB, packed to {:.2}:", len >> 10, packed.len() as f64 / len as f64);
                for which in [Inflater::ZlibRs, Inflater::Libdeflate] {
                    let rounds = (256 << 20) / len;
                    assert_eq!(inflate_with(which, &packed, &mut out), Ok(len));
                    let began = std::time::Instant::now();
                    for _ in 0..rounds {
                        assert_eq!(inflate_with(which, std::hint::black_box(&packed), &mut out), Ok(len));
                    }
                    let mb_s = (rounds * len) as f64 / began.elapsed().as_secs_f64() / 1e6;
                    line += &format!(" {which:?} {mb_s:.0} MB/s");
                }
                assert!(out == plain);
                println!("{line}");
            }
        }
    }

    /// A new zeroed buffer per request against the worker's kept one, with
    /// the buffer filled once as a request's decode does.
    /// `cargo test --profile diag -p victory-hle --lib scratch_bench -- --ignored --nocapture`
    #[test]
    #[ignore = "a benchmark"]
    fn scratch_bench() {
        for len in [64 << 10, 256 << 10, 1 << 20] {
            let rounds = (4 << 30) / len;
            let began = std::time::Instant::now();
            for _ in 0..rounds {
                let mut fresh = vec![0u8; len];
                fresh.fill(1);
                std::hint::black_box(&fresh);
            }
            let fresh = began.elapsed().as_secs_f64() / rounds as f64 * 1e6;
            let began = std::time::Instant::now();
            for _ in 0..rounds {
                with_scratch(Scratch::Out, len, |b| {
                    b.fill(1);
                    std::hint::black_box(&b);
                });
            }
            let kept = began.elapsed().as_secs_f64() / rounds as f64 * 1e6;
            println!("{:>5} KiB: new buffer {fresh:.1} us, kept buffer {kept:.1} us a request", len >> 10);
        }
    }
}

#[cfg(test)]
#[path = "dstorage_census.rs"]
mod census_bench;

#[path = "dstorage_store.rs"]
mod store;

#[path = "dstorage_lag.rs"]
pub(crate) mod lag;

#[path = "dstorage_ahead.rs"]
mod ahead;

#[path = "dstorage_merge.rs"]
mod merge;

pub use store::condition;
