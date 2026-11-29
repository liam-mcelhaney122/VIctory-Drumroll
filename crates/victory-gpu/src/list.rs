//! Command allocators and command lists.
//!
//! The title's inlined code writes packets into a list only while its put
//! pointer is below a limit, and calls the list's method otherwise. Our
//! lists keep the pointer and every limit at zero, so every command reaches
//! the table as a call.
//!
//! Each list records onto a host command list as its methods are called
//! (decision 0007); draw state lives in `crate::draw`. Methods not
//! written yet log once with their caller, so a run lists what to do next.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::mem::offset_of;

use crate::object::{
    self, ALLOCATOR, E_INVALIDARG, HRESULT, Iid, LIST, Object, S_OK, Table, This, guid,
};
use crate::queue::Written;
use crate::resource::PAGEABLE_IIDS;

#[cfg(windows)]
pub(crate) mod forms;
#[cfg(windows)]
pub(crate) mod oracle;
#[cfg(windows)]
pub(crate) mod thin;

const ALLOCATOR_IIDS: [Iid; 4] = [
    guid(
        0x6102dee4,
        0xaf59,
        0x4b09,
        [0xb9, 0x99, 0xb4, 0x4d, 0x73, 0xf0, 0x9b, 0x24],
    ),
    PAGEABLE_IIDS[0],
    PAGEABLE_IIDS[1],
    PAGEABLE_IIDS[2],
];

/// The list interfaces up to `ID3D12GraphicsCommandList6` (the table has
/// all their slots): those whose ids are the same as on PC, the console's
/// own List5 and List6 (the title asks for List6), then the
/// device child's.
const LIST_IIDS: [Iid; 10] = [
    guid(
        0x7116d91c,
        0xe7e4,
        0x47ce,
        [0xb8, 0xc6, 0xec, 0x81, 0x68, 0xf4, 0x37, 0xe5],
    ),
    guid(
        0x5b160d0f,
        0xac1b,
        0x4185,
        [0x8b, 0xa8, 0xb3, 0xae, 0x42, 0xa5, 0xa4, 0x55],
    ),
    guid(
        0x553103fb,
        0x1fe7,
        0x4557,
        [0xbb, 0x38, 0x94, 0x6d, 0x7d, 0x0e, 0x7c, 0xa7],
    ),
    guid(
        0x38c3e585,
        0xff17,
        0x412c,
        [0x91, 0x50, 0x4f, 0xc6, 0xf9, 0xd7, 0x2a, 0x28],
    ),
    guid(
        0x6fda83a7,
        0xb84c,
        0x4e38,
        [0x9a, 0xc8, 0xc7, 0xbd, 0x22, 0x01, 0x6b, 0x3d],
    ),
    guid(
        0x8754318e,
        0xd3a9,
        0x4541,
        [0x98, 0xcf, 0x64, 0x5b, 0x50, 0xdc, 0x48, 0x74],
    ),
    guid(
        0x55050859,
        0x4024,
        0x474c,
        [0x98, 0xcf, 0x64, 0x5b, 0x51, 0xdc, 0x48, 0x74],
    ),
    guid(
        0xc3827890,
        0x4024,
        0x474c,
        [0x98, 0xcf, 0x64, 0x5b, 0x51, 0xdc, 0x48, 0x74],
    ),
    PAGEABLE_IIDS[1],
    PAGEABLE_IIDS[2],
];

#[repr(C)]
struct Allocator {
    object: Object,
    kind: u32,
}

/// The layout the title's inlined code reads.
#[repr(C)]
struct List {
    object: Object,
    kind: u32,
    /// The put pointer, then the plain, draw, API and unbiased API limits:
    /// all zero, so every inline check fails.
    put: [u64; 5],
    reserved: [u32; 64],
    /// State the inline code keeps for building packets; unused by us.
    graphics_root_headers: [u32; 128],
    compute_root_headers: [u32; 128],
    pipeline_shadow: [u32; 8],
    /// Newer titles' lists are larger: the title's state flush
    /// (title+0x32786) copies a pipeline's 32 bytes to +0x544..+0x564 and
    /// tests +0x548, so its layout runs past 0x560. Its size is unknown;
    /// this keeps our fields clear of whatever the title writes there.
    newer: [u32; 256],
    /// Ours, after the console layout: memory handed out by
    /// [`allocate_upload`], kept until the list is reset; the host list the
    /// calls record into (decision 0007), and the draw state the title set.
    uploads: std::sync::Mutex<Vec<Upload>>,
    #[cfg(windows)]
    host: Option<crate::host::HostList>,
    #[cfg(windows)]
    state: std::sync::Mutex<crate::draw::State>,
    /// The parts of the recording before `host`, in order, each closed: the
    /// list is cut at its waits for memory values ([`cut`]).
    #[cfg(windows)]
    earlier: Vec<Part>,
    /// The waits recorded before the first work of `host`: the queue stands
    /// at them before it runs `host`.
    #[cfg(windows)]
    gate: Vec<ValueWait>,
    /// With `VICTORY_THIN=1`, of a list the title has: what it wrote down
    /// ([`thin`]; then there is no `host`).
    #[cfg(windows)]
    thin: thin::Front,
    /// Which methods it has now ([`forms`]).
    #[cfg(windows)]
    form: forms::Form,
    /// The title's last call on it in the host form (`thin::host_call`).
    #[cfg(windows)]
    last_op: u64,
    /// The census's place of the pass its recording is made in.
    #[cfg(windows)]
    pass: u8,
    /// Of a list recorded both ways: the oracle's case ([`oracle`]).
    #[cfg(windows)]
    case: Option<std::sync::Arc<oracle::Case>>,
}

/// One part of a title list cut at its waits: the waits the queue stands
/// at, then the host list that runs once they are met.
#[cfg(windows)]
struct Part {
    waits: Vec<ValueWait>,
    host: crate::host::HostList,
}
const _: () = assert!(offset_of!(List, put) == 0x18);
const _: () = assert!(offset_of!(List, pipeline_shadow) + 32 == 0x560);

/// Runs `f` with the host list and draw state of a title list, if there
/// is a host GPU.
#[cfg(windows)]
fn with_state(this: This, f: impl FnOnce(&crate::host::HostList, &mut crate::draw::State)) {
    let Some(list) = host_list(this) else { return };
    #[cfg(feature = "diagnostics")]
    let started = std::time::Instant::now();
    // SAFETY: the title passes one of our lists.
    let state = unsafe { &(*this.cast::<List>()).state };
    f(list, &mut state.lock().unwrap_or_else(|e| e.into_inner()));
    #[cfg(feature = "diagnostics")]
    crate::copystat::recorded(started);
}

/// The submission of `lists` has run: each gives its descriptor tables'
/// slots back ([`crate::draw::State::tables_done`]). A list cut at waits
/// keeps them: its state goes with its last part.
#[cfg(windows)]
pub(crate) fn tables_done(lists: &[This]) {
    for &this in lists {
        if this.is_null() {
            continue;
        }
        // SAFETY: the title passes our lists.
        let list = unsafe { &*this.cast::<List>() };
        if list.earlier.is_empty() {
            list.state.lock().unwrap_or_else(|e| e.into_inner()).tables_done();
        }
    }
}

/// The host list behind a title list, if there is a host GPU.
#[cfg(windows)]
pub(crate) fn host_list<'a>(this: This) -> Option<&'a crate::host::HostList> {
    if this.is_null() {
        return None;
    }
    // SAFETY: the title passes one of our lists.
    unsafe { (*this.cast::<List>()).host.as_ref() }
}

/// The host side of a submitted list, taken from it: a queue that waits
/// for a fence runs it later, and the title may reset the list meanwhile.
/// With it go the upload memory and the dynamic descriptor slots its
/// commands name, kept until it has run.
#[cfg(windows)]
pub(crate) struct Detached {
    host: crate::host::HostList,
    _uploads: Vec<Upload>,
    _state: crate::draw::State,
}

#[cfg(windows)]
impl Detached {
    pub(crate) fn host(&self) -> &crate::host::HostList {
        &self.host
    }

    pub(crate) fn release_tables(&mut self) {
        self._state.release_dynamic_slots();
    }

    #[cfg(test)]
    pub(crate) fn with_test_state(host: crate::host::HostList, state: crate::draw::State) -> Self {
        Self { host, _uploads: Vec::new(), _state: state }
    }
}

/// A host list that has run and waits to be used again, the bytes of
/// upload memory it keeps, and when it was put aside
/// (`crate::host::now_ms`).
#[cfg(windows)]
struct Idle(crate::host::HostList, u64, u64);

// SAFETY: D3D12 objects are free-threaded, and an idle list is touched by
// nobody until it is taken out again.
#[cfg(windows)]
unsafe impl Send for Idle {}

/// Host lists that have run, reset and ready to record: the host side of
/// a list a queue held, or of a part of a list cut at a wait, is taken
/// from the title's list at its submission, and the title's list needs
/// another. Each was made new and thrown away after its run: a hundred a
/// frame in gameplay, each two command allocators and two lists, and for
/// four in ten a budget and an argument buffer (run 61: "104 host lists
/// made 21.2 ms" a frame, and the graphics kernel's time to free them).
/// With the calls of their recordings' largest ([`Pool::weight`]).
#[cfg(windows)]
static IDLE: std::sync::Mutex<(Vec<Idle>, u64)> = std::sync::Mutex::new((Vec::new(), 0));

/// The most host lists kept idle (128 were too few: flights land several at
/// a time, so lists were thrown away and others made in the same frame, with
/// their preludes and buffers, 12 % of the submitting thread in the opening,
/// profile cpu-1), and the most upload memory they may keep
/// between them (a list keeps scratch chunks over a reset only while lists
/// do not share them, `VICTORY_SCRATCH_POOL=0`).
#[cfg(windows)]
const IDLE_MOST: (usize, u64) = (512, 256 << 20);

/// A command allocator keeps the memory of the largest recording it held
/// until it is released; a reset keeps it. So 512 lists kept idle hold 512
/// such high-water marks, whatever the lists record now. The pool weighs a
/// list by the calls of its largest recording (`HostList::recorded_peak`)
/// and keeps idle lists of at most this many calls in all (with
/// `VICTORY_MEMORY_PROFILE=64`: no bound, as before). Past it the list
/// going in is freed instead, by the pool's thread: the next list asked
/// for is made new, as when the pool is empty.
///
/// Why this many: the title makes 45,000 to 60,000 list calls a frame
/// (`list::thin`), so 2,000,000 is the calls of some thirty frames, more
/// than the lists alive at once ever recorded. At an assumed 256 bytes of
/// the driver's command memory a call (not measured: the memory line says
/// what the idle lists weigh, to set it by), 2,000,000 calls are 0.5 GB.
#[cfg(windows)]
fn idle_weight_most() -> u64 {
    crate::memprofile::pick(2_000_000, u64::MAX)
}

/// An idle list nobody took for this long is freed (with
/// `VICTORY_MEMORY_PROFILE=64`: kept, as before). In the world the lists in
/// use swing by some hundreds within seconds (flights sent ahead hold theirs
/// until they land): the pool holds the swing, and shrinks back after it.
#[cfg(windows)]
fn idle_ms() -> u64 {
    crate::memprofile::pick(10_000, u64::MAX)
}

/// The pool's weight now: the calls of the idle lists' largest recordings.
#[cfg(windows)]
static WEIGHT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Since the start: lists freed because the pool was full (by count or by
/// weight), and because nobody took them in time.
#[cfg(windows)]
static FREED: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// For the memory line: host lists kept idle now, the upload memory they
/// keep, the calls of their recordings' largest (what their allocators
/// hold), and since the start the lists freed because the pool was full and
/// because they were idle too long.
#[cfg(all(windows, feature = "diagnostics"))]
pub(crate) fn idle_lists() -> [u64; 5] {
    use std::sync::atomic::Ordering::Relaxed;
    let idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
    [idle.0.len() as u64, idle.1, WEIGHT.load(Relaxed), FREED[0].load(Relaxed), FREED[1].load(Relaxed)]
}

/// A list of ours the thin recorder parks past its bound
/// (`thin::parked_most`): its host list (closed, released at its
/// submission) goes to the pool's thread, which reopens it into the pool or
/// frees it, and the list itself is freed. Each parked list holds a host
/// list, whose allocators hold 2-3 MB of the PC's memory shared with the
/// card (PR #92's measurement on an RX 7800 XT).
#[cfg(windows)]
pub(crate) fn park_host(back: This) {
    // SAFETY: a list of ours made by `boxed` and leaked (`thin::back_list`),
    // closed, that nobody uses or will use again.
    let mut list = unsafe { Box::from_raw(back.cast_mut().cast::<List>()) };
    if let Some(host) = list.host.take() {
        host.release();
        let bytes = host.scratch_kept();
        TO_REOPEN.lock().unwrap_or_else(|e| e.into_inner()).push((Idle(host, bytes, 0), true));
        if pool_thread() {
            POOL_WORK.notify_one();
        }
    }
    drop(list);
}

/// For the memory line: lists of ours parked for the thin recorder.
#[cfg(all(windows, feature = "diagnostics"))]
pub(crate) fn thin_parked() -> usize {
    thin::parked()
}

/// How many host lists are kept idle: `VICTORY_LIST_POOL_MOST` if set, else
/// by how full the PC's memory shared with the card is, looked at every
/// half second. Each idle list keeps its command allocators' memory, which
/// the driver takes from that memory (half the PC's). On a 16 GB PC 512 of
/// them filled it with the rest (run 7900-s3: 13-14 fps, out of memory a
/// minute in); none (s5) held it at 4.8 GB but the frame took three times
/// as long (4.5 fps); 96 (s6) held it at 5.8 GB at 10-11 fps for eight
/// minutes at 82 % of the budget. So: 256 below 70 %, 96 below 86 %, 32
/// below 92 %, none above (and the idle ones go, [`trim_idle`]).
/// (TheHoracio's PR #92, with the pool's own bounds of [`fits`] beside it.)
#[cfg(windows)]
fn idle_most() -> usize {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static FIXED: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    if let Some(most) = *FIXED.get_or_init(|| std::env::var("VICTORY_LIST_POOL_MOST").ok().and_then(|v| v.trim().parse().ok())) {
        return most.min(IDLE_MOST.0);
    }
    // The half second it was last looked at (from 1), and the answer.
    static LAST: AtomicU64 = AtomicU64::new(0);
    static MOST: AtomicU64 = AtomicU64::new(IDLE_MOST.0 as u64);
    let now = crate::host::now_ms() / 500 + 1;
    if LAST.swap(now, Relaxed) == now {
        return MOST.load(Relaxed) as usize;
    }
    let most = match crate::host::host().and_then(|h| h.video_memory()) {
        Some([_, _, budget, used]) if budget > 0 => match used * 100 / budget {
            0..70 => 256,
            70..86 => 96,
            86..92 => 32,
            _ => 0,
        },
        _ => IDLE_MOST.0,
    };
    let was = MOST.swap(most as u64, Relaxed) as usize;
    if most < was {
        trim_idle(most);
    }
    if most != was {
        tracing::info!(idle_lists = most, "host lists kept idle (by the PC's memory shared with the card)");
    }
    most
}

/// The idle host lists past `most` go (the oldest; freed on this thread, as
/// in PR #92: it runs when the pool is asked to take a list).
#[cfg(windows)]
fn trim_idle(most: usize) {
    use std::sync::atomic::Ordering::Relaxed;
    let gone: Vec<Idle> = {
        let mut idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
        if idle.0.len() <= most {
            return;
        }
        let over = idle.0.len() - most;
        let gone: Vec<Idle> = idle.0.drain(..over).collect();
        idle.1 -= gone.iter().map(|g| g.1).sum::<u64>();
        WEIGHT.fetch_sub(gone.iter().map(|Idle(l, _, _)| l.recorded_peak()).sum::<u64>(), Relaxed);
        FREED[0].fetch_add(gone.len() as u64, Relaxed);
        gone
    };
    // What they held of the PC's memory shared with the card, as the
    // system counts it (for sizing the pool).
    let shared = || crate::host::host().and_then(|h| h.video_memory()).map_or(0, |m| m[3]);
    let (n, before) = (gone.len(), shared());
    drop(gone);
    let after = shared();
    static TOLD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if TOLD.fetch_add(1, Relaxed) < 40 {
        tracing::info!(
            lists = n,
            shared_before_mb = before >> 20,
            shared_after_mb = after >> 20,
            per_list_kb = before.saturating_sub(after) / n.max(1) as u64 >> 10,
            "idle host lists let go: the PC's memory shared with the card before and after"
        );
    }
}

/// The host is short of memory (`crate::host::relieve`): the idle host
/// lists go, with their command allocators' memory, which the driver keeps
/// in the PC's memory shared with the card (up to 512 lists of two
/// allocators each; 1,956 lists were alive when a 16 GB PC ran out of it).
/// Gives how many went. (PR #92.)
#[cfg(windows)]
pub(crate) fn relieve() -> usize {
    let n = IDLE.lock().unwrap_or_else(|e| e.into_inner()).0.len();
    trim_idle(0);
    n + drop_closed()
}

/// Whether host lists that have run are used again (on by default;
/// `VICTORY_LIST_POOL=0`: each is made new and thrown away, as before).
#[cfg(windows)]
fn pools() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_LIST_POOL").is_none_or(|v| v != "0"))
}

/// Host lists whose submission has run, with what they held let go
/// (`HostList::release`) and still closed, and whether to keep each: the
/// pool's thread reopens them into [`IDLE`], or frees them. Resetting an
/// allocator and freeing a list are calls into the driver that no title
/// thread needs to wait for (on the perf line, a sample of the submitting
/// thread was in DestroyAllocation2 and "lists reset in 54-109 ms" a frame).
/// Ported from the perf line (`056d98544`).
#[cfg(windows)]
static TO_REOPEN: std::sync::Mutex<Vec<(Idle, bool)>> = std::sync::Mutex::new(Vec::new());
#[cfg(windows)]
static POOL_WORK: std::sync::Condvar = std::sync::Condvar::new();

/// Whether a list weighing `weight` goes into a pool of `count` lists
/// weighing `pooled` in all, keeping `bytes` of upload memory (`kept` more
/// with this one), when it may hold `most` lists ([`idle_most`], asked
/// before the pool's lock: it may let idle lists go under it).
#[cfg(windows)]
fn fits(most: usize, count: usize, bytes: u64, kept: u64, pooled: u64, weight: u64) -> bool {
    // (Those closed ahead count as idle: they are, but closed.)
    let count = count + CLOSED_COUNT.load(std::sync::atomic::Ordering::Relaxed);
    count < most.min(IDLE_MOST.0) && bytes + kept <= IDLE_MOST.1 && pooled.saturating_add(weight) <= idle_weight_most()
}

/// Takes the lists waiting in [`TO_REOPEN`] (to keep: reopened into
/// [`IDLE`] while they fit; else freed) and frees the idle ones nobody took
/// for [`idle_ms`]. Returns how many went into the pool.
#[cfg(windows)]
fn settle_pool(now: u64) -> usize {
    use std::sync::atomic::Ordering::Relaxed;
    let waiting = std::mem::take(&mut *TO_REOPEN.lock().unwrap_or_else(|e| e.into_inner()));
    let mut freed: Vec<Idle> = Vec::new();
    let mut kept = 0;
    for (Idle(list, bytes, _), keep) in waiting {
        let weight = list.recorded_peak();
        let most = idle_most();
        let room = {
            let idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
            fits(most, idle.0.len(), idle.1, bytes, WEIGHT.load(Relaxed), weight)
        };
        if !keep || !room {
            if keep {
                FREED[0].fetch_add(1, Relaxed);
            }
            freed.push(Idle(list, bytes, now));
            continue;
        }
        list.reopen_quietly();
        let mut idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
        idle.0.push(Idle(list, bytes, now));
        idle.1 += bytes;
        WEIGHT.fetch_add(weight, Relaxed);
        kept += 1;
    }
    {
        let mut idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
        // Oldest first: the pool hands out the newest.
        let old = idle.0.iter().take_while(|Idle(_, _, at)| now.saturating_sub(*at) >= idle_ms()).count();
        let gone: Vec<Idle> = idle.0.drain(..old).collect();
        idle.1 -= gone.iter().map(|Idle(_, bytes, _)| bytes).sum::<u64>();
        WEIGHT.fetch_sub(gone.iter().map(|Idle(l, _, _)| l.recorded_peak()).sum::<u64>(), Relaxed);
        FREED[1].fetch_add(gone.len() as u64, Relaxed);
        freed.extend(gone);
    }
    // Freed outside every lock.
    drop(freed);
    kept
}

/// Starts the pool's thread on first use; false if it could not start
/// (then the submitting thread does the work itself, as before).
#[cfg(windows)]
fn pool_thread() -> bool {
    static STARTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STARTED.get_or_init(|| {
        std::thread::Builder::new()
            .name("victory-list-pool".into())
            .spawn(|| {
                loop {
                    {
                        let waiting = TO_REOPEN.lock().unwrap_or_else(|e| e.into_inner());
                        // Woken for work, or once a second to free idle lists.
                        let _ = POOL_WORK.wait_timeout_while(waiting, std::time::Duration::from_secs(1), |w| {
                            w.is_empty() && !CLOSED_WANTED.load(std::sync::atomic::Ordering::Acquire)
                        });
                    }
                    settle_pool(crate::host::now_ms());
                    fill_closed();
                }
            })
            .is_ok()
    })
}

/// Whether the host lists that `detach` and `detach_parts` give a title's
/// list for its next recording are closed ahead by the pool's thread
/// (`VICTORY_CLOSED_AHEAD=1`; off by default; with `VICTORY_AB` naming it, on
/// and off while the title runs).
///
/// Each submitted list gets a fresh host list, which was opened (reset) by
/// the pool's thread and closed by the submitting thread when the
/// submission was taken out of the line: in run `next-b` some 270 closes a
/// frame, 3.3-3.7 ms of the thread whose work the frame follows. The close
/// of a list that recorded nothing records nothing (`HostList::close`: no
/// twin, no texture to copy back, no indirect or batch buffer left readable,
/// no budget zeroed: the reset cleared all of it), and what it holds is
/// thrown away by the reset the title's next call on the list makes; so it
/// can be closed earlier, by another thread, with the same result. A list
/// closed ahead is one of the pool's (it counts against the pool's bounds,
/// `fits`) until it is taken.
#[cfg(windows)]
fn closed_ahead() -> bool {
    crate::opted!("VICTORY_CLOSED_AHEAD")
}

/// Fresh host lists closed ahead ([`closed_ahead`]), each with what the pool
/// counts for it (upload memory kept, and in the place of the time, weight).
#[cfg(windows)]
static CLOSED: std::sync::Mutex<Vec<Idle>> = std::sync::Mutex::new(Vec::new());
/// How many are in [`CLOSED`].
#[cfg(windows)]
static CLOSED_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// The pool's thread is asked to close more.
#[cfg(windows)]
static CLOSED_WANTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// How many are kept closed ahead: the lists of a few submissions (a frame
/// takes some 270 in the busiest stretch, a submission up to a few dozen),
/// few enough that what they hold of the PC's memory shared with the card
/// (2-3 MB each) stays small, and they count against the pool's bounds.
#[cfg(windows)]
const CLOSED_MOST: usize = 48;

/// Since the last frame-rate line: lists given closed ahead, and lists
/// closed on the spot with the switch on (none was ready).
#[cfg(windows)]
static CLOSED_STATS: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// A fresh host list, closed: one closed ahead if there is one
/// ([`closed_ahead`]), else one from [`fresh_list`] closed here.
#[cfg(windows)]
fn fresh_closed() -> Option<crate::host::HostList> {
    use std::sync::atomic::Ordering::{AcqRel, Relaxed};
    if closed_ahead() {
        let taken = take_closed();
        if CLOSED_COUNT.load(Relaxed) < CLOSED_MOST / 2 && !CLOSED_WANTED.swap(true, AcqRel) && pool_thread() {
            // (Under the lock the pool's thread waits with: the word is not lost.)
            let _waiting = TO_REOPEN.lock().unwrap_or_else(|e| e.into_inner());
            POOL_WORK.notify_one();
        }
        if taken.is_some() {
            CLOSED_STATS[0].fetch_add(1, Relaxed);
            return taken;
        }
        CLOSED_STATS[1].fetch_add(1, Relaxed);
    }
    let fresh = fresh_list()?;
    fresh.close();
    Some(fresh)
}

/// The last list closed ahead, if any; what the pool counted for it goes, as
/// when [`fresh_list`] takes an idle one.
#[cfg(windows)]
fn take_closed() -> Option<crate::host::HostList> {
    use std::sync::atomic::Ordering::Relaxed;
    let Idle(list, bytes, weight) = {
        let mut closed = CLOSED.lock().unwrap_or_else(|e| e.into_inner());
        let taken = closed.pop()?;
        CLOSED_COUNT.fetch_sub(1, Relaxed);
        taken
    };
    IDLE.lock().unwrap_or_else(|e| e.into_inner()).1 -= bytes;
    WEIGHT.fetch_sub(weight, Relaxed);
    Some(list)
}

/// An idle list (open, nothing recorded), closed and kept closed ahead. Its
/// upload memory and weight stay counted in the pool's while it waits.
#[cfg(windows)]
fn close_ahead(Idle(list, bytes, _): Idle) {
    let weight = list.recorded_peak();
    list.close();
    CLOSED.lock().unwrap_or_else(|e| e.into_inner()).push(Idle(list, bytes, weight));
    CLOSED_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// On the pool's thread: idle lists are closed ahead until [`CLOSED_MOST`]
/// are ([`closed_ahead`]). Only lists the pool holds open already; none is
/// made for it.
#[cfg(windows)]
fn fill_closed() {
    use std::sync::atomic::Ordering::{Relaxed, Release};
    CLOSED_WANTED.store(false, Release);
    if !closed_ahead() {
        // (Switched off while the title runs: what is there waits for the
        // switch, or goes with the idle lists when the host is short.)
        return;
    }
    while CLOSED_COUNT.load(Relaxed) < CLOSED_MOST {
        let taken = IDLE.lock().unwrap_or_else(|e| e.into_inner()).0.pop();
        let Some(idle) = taken else {
            return;
        };
        close_ahead(idle);
    }
}

/// The lists closed ahead go (the host is short of memory); how many.
#[cfg(windows)]
fn drop_closed() -> usize {
    use std::sync::atomic::Ordering::Relaxed;
    let gone: Vec<Idle> = {
        let mut closed = CLOSED.lock().unwrap_or_else(|e| e.into_inner());
        CLOSED_COUNT.fetch_sub(closed.len(), Relaxed);
        std::mem::take(&mut *closed)
    };
    let (bytes, weight) = gone.iter().fold((0, 0), |s, g| (s.0 + g.1, s.1 + g.2));
    IDLE.lock().unwrap_or_else(|e| e.into_inner()).1 -= bytes;
    WEIGHT.fetch_sub(weight, Relaxed);
    let n = gone.len();
    drop(gone);
    n
}

/// For the frame-rate line: [`CLOSED_STATS`] per frame.
#[cfg(windows)]
pub(crate) fn closed_ahead_line(frames: f64) {
    let [given, closed] = [0, 1].map(|i| CLOSED_STATS[i].swap(0, std::sync::atomic::Ordering::Relaxed));
    if given + closed == 0 {
        return;
    }
    tracing::info!(
        "fresh host lists for submitted lists (VICTORY_CLOSED_AHEAD), per frame: {:.1} closed ahead by the pool's thread, {:.1} closed on the spot (none ready)",
        given as f64 / frames,
        closed as f64 / frames,
    );
}

/// A host list open for recording: one that has run, as a title's list is
/// after its reset, or a new one. With the pool empty, a list still
/// waiting to be reopened is taken and reopened here rather than a new one
/// made.
#[cfg(windows)]
fn fresh_list() -> Option<crate::host::HostList> {
    use std::sync::atomic::Ordering::Relaxed;
    let idle = {
        let mut idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
        let taken = idle.0.pop();
        if let Some(Idle(list, bytes, _)) = &taken {
            idle.1 -= bytes;
            WEIGHT.fetch_sub(list.recorded_peak(), Relaxed);
        }
        taken
    };
    if let Some(Idle(list, _, _)) = idle {
        return Some(list);
    }
    let waiting = {
        let mut waiting = TO_REOPEN.lock().unwrap_or_else(|e| e.into_inner());
        waiting.iter().rposition(|(_, keep)| *keep).map(|at| waiting.swap_remove(at).0)
    };
    if let Some(Idle(list, _, _)) = waiting {
        list.reopen();
        return Some(list);
    }
    crate::host::host().and_then(|h| h.new_list().ok())
}

/// The host sides of lists whose submission has run (submissions are
/// waited for; `ran` names the ones it ran, by their place in `lists`):
/// what they held is let go here, as before; the host lists are reset and
/// kept for [`fresh_list`] (or freed past the pool's bounds) by the pool's
/// thread.
#[cfg(windows)]
pub(crate) fn recycle(lists: Vec<Detached>, ran: &[usize]) {
    use std::sync::atomic::Ordering::Relaxed;
    if !pools() {
        return;
    }
    let background = pool_thread();
    for (i, Detached { host, _uploads, _state }) in lists.into_iter().enumerate() {
        // The descriptor slots and the upload memory its commands named.
        drop(_state);
        drop(_uploads);
        let keep = ran.contains(&i);
        if !background {
            let most = idle_most();
            if !keep || IDLE.lock().unwrap_or_else(|e| e.into_inner()).0.len() >= most.min(IDLE_MOST.0) {
                continue;
            }
            host.reset();
            let (bytes, weight) = (host.scratch_kept(), host.recorded_peak());
            let mut idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
            if fits(most, idle.0.len(), idle.1, bytes, WEIGHT.load(Relaxed), weight) {
                idle.0.push(Idle(host, bytes, crate::host::now_ms()));
                idle.1 += bytes;
                WEIGHT.fetch_add(weight, Relaxed);
            }
            continue;
        }
        // As the title's reset does: what the list kept for its commands
        // goes, here, on this thread (title resources among it, whose
        // release can call the title's allocator), also for a list to be
        // freed; its allocators stay.
        host.release();
        let bytes = host.scratch_kept();
        TO_REOPEN.lock().unwrap_or_else(|e| e.into_inner()).push((Idle(host, bytes, 0), keep));
    }
    if background {
        POOL_WORK.notify_one();
    }
}

/// A wait for a memory value recorded into list `this`, with waits cut
/// into lists (`crate::queue::cuts`). On the console the queue runs the
/// list up to the wait, stands there until the value is in memory, and
/// runs on; the list's bottom-of-pipe writes before the wait are done by
/// then, and other queues may be waiting for exactly those. So the
/// recording is cut here: the host list so far is closed and kept as a
/// part of its own ([`Part`]), the title's calls record into a new host
/// list from here on, and the wait stands before that one. A submission
/// then gives the queue the parts in order ([`detach_parts`]).
///
/// A wait before any work (the first call after a reset, or a wait right
/// after another) cuts nothing: it joins the waits before the current
/// host list.
/// shortcut: a bottom-of-pipe write is done when its part has run, not at
/// its place in the part: a queue waiting for it starts later than on the
/// console, never earlier, and nothing can wait for itself that way (a
/// part has no wait after its first work).
#[cfg(windows)]
fn cut(this: This, wait: ValueWait) {
    if this.is_null() {
        return;
    }
    // SAFETY: the title passes one of our lists; a list is recorded by one
    // thread at a time and is not submitted while it records.
    let list = unsafe { &mut *this.cast_mut().cast::<List>() };
    let Some(current) = list.host.as_ref() else {
        return;
    };
    if current.untouched() {
        list.gate.push(wait);
        return;
    }
    let Some(fresh) = fresh_list() else {
        // shortcut: without a new host list the wait stands before the part
        // it was recorded in.
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!("no host list for the part after a wait: the wait moves to the part's start"));
        list.gate.push(wait);
        return;
    };
    current.close();
    static CUTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if CUTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 4 {
        tracing::info!(parts = list.earlier.len() + 2, "a list is cut at a wait for a memory value");
    }
    if let Some(done) = list.host.replace(fresh) {
        let waits = std::mem::replace(&mut list.gate, vec![wait]);
        list.earlier.push(Part { waits, host: done });
    }
    // What the title set so far, on the new host list.
    if let Some(host) = list.host.as_ref() {
        list.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replay(host);
    }
    rearm(this);
}

/// After list `this`'s host list was replaced by a cut: a list recorded both
/// ways goes on writing its calls down from the new one ([`oracle`]; the
/// side is the title's host list, or the stream's list of ours).
#[cfg(windows)]
fn rearm(this: This) {
    // SAFETY: one of our lists, recorded by this thread now.
    let list = unsafe { &*this.cast::<List>() };
    if let Some(case) = list.case.clone() {
        let side = if list.form == forms::Form::Both { forms::Side::Host } else { forms::Side::Stream };
        case.rearm(side, this);
    }
}

/// The case of the oracle list `this` (one of ours, the stream's side) is
/// part of from its reset on.
#[cfg(windows)]
pub(crate) fn set_case(this: This, case: Option<std::sync::Arc<oracle::Case>>) {
    // SAFETY: a list of ours, recorded by this thread only.
    unsafe { (*this.cast_mut().cast::<List>()).case = case };
}

/// What list `this` leaves besides its calls, for the oracle: the writes
/// its host lists hold for after their run, in order, and the waits each part
/// stands at (the parts it was cut into, the current one last).
#[cfg(windows)]
pub(crate) fn tail_of(this: This) -> oracle::Tail {
    // SAFETY: one of our lists, closed by this thread just now.
    let list = unsafe { &*this.cast::<List>() };
    let wait = |w: &ValueWait| (w.address, w.comparison, w.reference, w.wide);
    let writes = |h: &crate::host::HostList| {
        h.deferred_writes().into_iter().map(|(at, what, n)| (at as u64, format!("{what:?}"), n)).collect::<Vec<_>>()
    };
    let mut parts: Vec<oracle::Part> =
        list.earlier.iter().map(|p| oracle::Part { waits: p.waits.iter().map(wait).collect(), writes: writes(&p.host) }).collect();
    parts.push(oracle::Part {
        waits: list.gate.iter().map(wait).collect(),
        writes: list.host.as_ref().map(writes).unwrap_or_default(),
    });
    oracle::Tail { parts }
}

/// Whether list `this` recorded a wait for a memory value (with waits cut
/// into lists).
#[cfg(windows)]
pub(crate) fn cut_list(this: This) -> bool {
    if this.is_null() {
        return false;
    }
    // SAFETY: one of our lists, closed and submitted: nothing records
    // into it.
    let list = unsafe { &*this.cast::<List>() };
    !list.earlier.is_empty() || !list.gate.is_empty()
}

/// What a queue is given for submitted lists that were cut at their waits:
/// the waits it stands at, the host lists it runs once they are met, and
/// the order those run in.
#[cfg(windows)]
pub(crate) type Parts = Vec<(Vec<ValueWait>, Vec<Detached>, Vec<usize>)>;

/// Takes the host sides of the submitted `lists`, part by part ([`cut`]),
/// and leaves each list a new, closed host list for its next reset, as
/// [`detach`] does. What comes back is in the order the queue runs it: a
/// new entry starts at every part that has waits; host lists without
/// waits join the entry before them. The list's upload memory and draw
/// state (its dynamic descriptor slots) go with its last part, which runs
/// last.
/// shortcut: a list the submission names a second time runs again only if
/// it has one part and that part is in the entry being filled; otherwise
/// the second naming is dropped (logged once).
#[cfg(windows)]
pub(crate) fn detach_parts(lists: &[This]) -> Parts {
    let mut parts: Parts = vec![(Vec::new(), Vec::new(), Vec::new())];
    // The lists taken: where its one host list is (entry, place), or none
    // for a list of several parts.
    let mut seen: Vec<(This, Option<(usize, usize)>)> = Vec::new();
    for &this in lists {
        if this.is_null() {
            continue;
        }
        if let Some(&(_, at)) = seen.iter().find(|(t, _)| *t == this) {
            match at {
                Some((entry, place)) if entry + 1 == parts.len() => parts[entry].2.push(place),
                _ => {
                    static ONCE: std::sync::Once = std::sync::Once::new();
                    ONCE.call_once(|| {
                        tracing::warn!("a list named twice by a submission that waits for memory values runs once")
                    });
                }
            }
            continue;
        }
        // A new host list, closed: the title's next call on its list is a
        // reset, which wants it so.
        let Some(fresh) = fresh_closed() else {
            continue;
        };
        // SAFETY: one of our lists, closed and submitted: nothing records
        // into it until the title resets it.
        let list = unsafe { &mut *this.cast_mut().cast::<List>() };
        let Some(host) = list.host.replace(fresh) else {
            continue;
        };
        // (A host list closed on the title's thread left them.)
        host.finish_coming();
        let earlier = std::mem::take(&mut list.earlier);
        let gate = std::mem::take(&mut list.gate);
        let uploads = std::mem::take(&mut *list.uploads.lock().unwrap_or_else(|e| e.into_inner()));
        let state = std::mem::take(&mut *list.state.lock().unwrap_or_else(|e| e.into_inner()));
        let single = earlier.is_empty() && gate.is_empty();
        let mut pieces: Vec<(Vec<ValueWait>, Detached)> = earlier
            .into_iter()
            .map(|part| {
                (
                    part.waits,
                    Detached {
                        host: part.host,
                        _uploads: Vec::new(),
                        _state: Default::default(),
                    },
                )
            })
            .collect();
        pieces.push((
            gate,
            Detached {
                host,
                _uploads: uploads,
                _state: state,
            },
        ));
        let mut last = None;
        for (waits, detached) in pieces {
            if !waits.is_empty() {
                parts.push((waits, Vec::new(), Vec::new()));
            }
            let entry = parts.len() - 1;
            let (_, taken, order) = &mut parts[entry];
            let place = taken.len();
            order.push(place);
            taken.push(detached);
            last = Some((entry, place));
        }
        seen.push((this, if single { last } else { None }));
    }
    // (The first entry is empty if the first list begins with a wait.)
    parts.retain(|(_, taken, _)| !taken.is_empty());
    parts
}

/// Takes the host sides of submitted lists (each once, however often the
/// submission names it) and leaves each list a new, closed host list for
/// its next reset: what was taken, and which of them run in what order.
#[cfg(windows)]
pub(crate) fn detach(lists: &[This]) -> (Vec<Detached>, Vec<usize>) {
    let mut taken: Vec<(This, Detached)> = Vec::new();
    let mut order = Vec::new();
    for &this in lists {
        if this.is_null() {
            continue;
        }
        if let Some(i) = taken.iter().position(|(t, _)| *t == this) {
            order.push(i);
            continue;
        }
        // A new host list, closed: the title's next call on its list is a
        // reset, which wants it so.
        let Some(fresh) = fresh_closed() else {
            continue;
        };
        let list = this.cast_mut().cast::<List>();
        // SAFETY: one of our lists, closed and submitted: nothing records
        // into it until the title resets it.
        let (host, uploads, state) = unsafe {
            let Some(host) = (*list).host.replace(fresh) else {
                continue;
            };
            // (A host list closed on the title's thread left them.)
            host.finish_coming();
            let uploads =
                std::mem::take(&mut *(*list).uploads.lock().unwrap_or_else(|e| e.into_inner()));
            let state =
                std::mem::take(&mut *(*list).state.lock().unwrap_or_else(|e| e.into_inner()));
            (host, uploads, state)
        };
        order.push(taken.len());
        taken.push((
            this,
            Detached {
                host,
                _uploads: uploads,
                _state: state,
            },
        ));
    }
    (taken.into_iter().map(|(_, d)| d).collect(), order)
}

pub(crate) extern "system" fn create_allocator(
    _: This,
    kind: u32,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    let allocator = Box::new(Allocator {
        object: Object::new(&ALLOCATOR_FUNCTIONS),
        kind,
    });
    object::hand_out(ALLOCATOR, allocator, iid, &ALLOCATOR_IIDS, out)
}

/// Lists start open, as in D3D12.
pub(crate) extern "system" fn create_list(
    _: This,
    _nodes: u32,
    kind: u32,
    allocator: This,
    pipeline: This,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    new_list(kind, allocator, pipeline, iid, out)
}

/// The console's list creation: type, flags, node mask and barrier batch
/// size in a description.
#[repr(C)]
#[derive(Debug)]
pub(crate) struct ListDesc {
    kind: u32,
    flags: u32,
    nodes: u32,
    barrier_batch: u32,
}

pub(crate) extern "system" fn create_list_x(
    _: This,
    desc: *const ListDesc,
    allocator: This,
    pipeline: This,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    tracing::debug!(?desc, "console command list");
    new_list(desc.kind, allocator, pipeline, iid, out)
}

/// `pipeline` is the list's initial pipeline (null: none), bound until the
/// title sets another, as after a reset.
fn new_list(
    kind: u32,
    allocator: This,
    pipeline: This,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    if allocator.is_null() {
        return E_INVALIDARG;
    }
    tracing::debug!(kind, "command list");
    #[cfg(windows)]
    if thin::on() {
        // A host list from the start where one is chosen (lists start open,
        // as after a reset; never both ways).
        if forms::active() && forms::choose(kind, forms::pass_now()) != forms::Form::Stream {
            let mut list = boxed(kind, pipeline, false);
            if list.host.is_some() {
                list.pass = forms::pass_place(forms::pass_now());
                set_form(&mut list, forms::Form::Host);
                return object::hand_out(LIST, list, iid, &LIST_IIDS, out);
            }
            forms::stayed_in_stream();
            drop(list);
        }
        let mut list = boxed(kind, pipeline, true);
        list.thin.begin(forms::Who::now(kind), pipeline);
        return object::hand_out(LIST, list, iid, &LIST_IIDS, out);
    }
    object::hand_out(LIST, boxed(kind, pipeline, false), iid, &LIST_IIDS, out)
}

/// A list; with `thin` one whose calls are written down (it has no host list).
fn boxed(kind: u32, pipeline: This, thin: bool) -> Box<List> {
    #[cfg(not(windows))]
    let _ = thin;
    let list = Box::new(List {
        object: match (crate::device::newer(), thin) {
            (true, false) => Object::new(&NEWER_LIST_FUNCTIONS),
            (false, false) => Object::new(&LIST_FUNCTIONS),
            #[cfg(windows)]
            (true, true) => Object::new(&NEWER_THIN_FUNCTIONS),
            #[cfg(windows)]
            (false, true) => Object::new(&THIN_FUNCTIONS),
            #[cfg(not(windows))]
            _ => Object::new(&LIST_FUNCTIONS),
        },
        kind,
        put: [0; 5],
        reserved: [0; 64],
        graphics_root_headers: [0; 128],
        compute_root_headers: [0; 128],
        pipeline_shadow: [0; 8],
        newer: [0; 256],
        uploads: Default::default(),
        #[cfg(windows)]
        // From the pool when it has one (an idle list is open, as a new
        // one is), so that lists of ours made again for the thin recorder
        // ([`park_host`]) cost no new allocator.
        host: crate::host::host().filter(|_| !thin).and_then(|_| {
            let list = fresh_list();
            if list.is_none() {
                tracing::warn!("no host command list");
            }
            list
        }),
        #[cfg(windows)]
        state: {
            let mut state = crate::draw::State::default();
            state.set_pipeline(pipeline);
            std::sync::Mutex::new(state)
        },
        #[cfg(windows)]
        earlier: Vec::new(),
        #[cfg(windows)]
        gate: Vec::new(),
        #[cfg(windows)]
        thin: Default::default(),
        #[cfg(windows)]
        form: if thin { forms::Form::Stream } else { forms::Form::Direct },
        #[cfg(windows)]
        last_op: u64::MAX,
        #[cfg(windows)]
        pass: 0,
        #[cfg(windows)]
        case: None,
    });
    #[cfg(not(windows))]
    let _ = pipeline;
    list
}

/// The table of `form` for this title's lists.
#[cfg(windows)]
fn table_of(form: forms::Form) -> &'static Table<160> {
    let newer = crate::device::newer();
    match (form, newer) {
        (forms::Form::Direct, false) => &LIST_FUNCTIONS,
        (forms::Form::Direct, true) => &NEWER_LIST_FUNCTIONS,
        (forms::Form::Stream, false) => &THIN_FUNCTIONS,
        (forms::Form::Stream, true) => &NEWER_THIN_FUNCTIONS,
        (forms::Form::Host, false) => &HOST_FUNCTIONS,
        (forms::Form::Host, true) => &NEWER_HOST_FUNCTIONS,
        (forms::Form::Both, false) => &BOTH_FUNCTIONS,
        (forms::Form::Both, true) => &NEWER_BOTH_FUNCTIONS,
    }
}

/// Gives title list `list` the methods of `form`.
#[cfg(windows)]
fn set_form(list: &mut List, form: forms::Form) {
    list.form = form;
    // SAFETY: the title's thread that resets or makes the list is the only
    // one calling it now.
    unsafe { Object::set_table(std::ptr::from_mut(&mut list.object).cast_const(), table_of(form)) };
}

/// The title resets list `this` with the stream on and `VICTORY_HOST_LISTS`
/// set: the form of the recording it begins is chosen ([`forms::choose`])
/// by its kind and the pass it is made in, and the list gets that form's
/// methods. A host list needs a host list (one from the pool, closed, if it
/// has none: one made for the stream has none); without one it stays in the
/// stream.
#[cfg(windows)]
fn reset_title(this: This, allocator: This, pipeline: This) -> HRESULT {
    use forms::{Form, Who};
    // SAFETY: the title passes one of our lists, and neither records into it
    // nor submits it during its reset.
    let list = unsafe { &mut *this.cast_mut().cast::<List>() };
    let kind = list.kind;
    let pass = forms::pass_now();
    let place = forms::pass_place(pass);
    let fragment = forms::fragment_now();
    let mut form = forms::choose(kind, pass);
    if form != Form::Stream && list.host.is_none() {
        match fresh_closed() {
            Some(host) => list.host = Some(host),
            None => {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| tracing::warn!("no host list for a list chosen to be one: it stays in the stream"));
                forms::stayed_in_stream();
                form = Form::Stream;
            }
        }
    }
    // What the stream had of the list goes, as at any reset (a case of the
    // oracle with it).
    thin::leave(this);
    list.case = None;
    list.pass = place;
    list.last_op = u64::MAX;
    let census = forms::census_on();
    let began = if census { forms::tick() } else { 0 };
    let result = match form {
        Form::Stream | Form::Direct => {
            set_form(list, Form::Stream);
            thin::begin(this, Who { kind, pass: place, case: None }, pipeline);
            S_OK
        }
        Form::Host => {
            set_form(list, Form::Host);
            reset_own(this, allocator, pipeline)
        }
        Form::Both => {
            let result = reset_own(this, allocator, pipeline);
            let case = oracle::Case::new(kind, pass, fragment);
            set_form(list, Form::Both);
            list.case = Some(case.clone());
            thin::begin(this, Who { kind, pass: place, case: Some(case.clone()) }, pipeline);
            // (The stream's side marks its `RESET` as a title call too.)
            case.title(forms::Side::Host, thin::RESET_OP, false);
            case.arm(forms::Side::Host, this);
            result
        }
    };
    if census && form != Form::Stream {
        forms::counted(forms::HOST, thin::RESET_OP, kind, place, forms::tick().wrapping_sub(began));
    }
    result
}

/// Takes what host list `this` recorded (its host list and the parts it was
/// cut into, the upload memory and the draw state its commands name) onto a
/// list of ours (`thin::back_list`), which goes into the line of submissions
/// as a finished recording; `this` gets that list's host list, closed, for
/// its next reset. None if `this` has no host list.
#[cfg(windows)]
pub(crate) fn hand_to_back(this: This) -> Option<This> {
    // SAFETY: one of our lists, closed and submitted: nothing records into
    // it until the title resets it.
    let list = unsafe { &mut *this.cast_mut().cast::<List>() };
    list.host.as_ref()?;
    let back_at = thin::back_list(list.kind);
    // SAFETY: a list of ours nobody uses (from `back_list`), not `this`.
    let back = unsafe { &mut *back_at.cast_mut().cast::<List>() };
    std::mem::swap(&mut list.host, &mut back.host);
    std::mem::swap(&mut list.earlier, &mut back.earlier);
    std::mem::swap(&mut list.gate, &mut back.gate);
    std::mem::swap(
        list.uploads.get_mut().unwrap_or_else(|e| e.into_inner()),
        back.uploads.get_mut().unwrap_or_else(|e| e.into_inner()),
    );
    std::mem::swap(
        list.state.get_mut().unwrap_or_else(|e| e.into_inner()),
        back.state.get_mut().unwrap_or_else(|e| e.into_inner()),
    );
    Some(back_at)
}

extern "system" fn allocator_query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    let found = object::is(iid, &ALLOCATOR_IIDS).then_some(this);
    object::answer(ALLOCATOR, iid, found, out)
}
extern "system" fn allocator_release(this: This) -> u32 {
    object::release_boxed::<Allocator>(this)
}
/// Nothing is recorded, so there is nothing to free.
extern "system" fn allocator_reset(_: This) -> HRESULT {
    S_OK
}

extern "system" fn list_query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    object::answer(LIST, iid, object::is(iid, &LIST_IIDS).then_some(this), out)
}
extern "system" fn list_release(this: This) -> u32 {
    object::release_boxed::<List>(this)
}
extern "system" fn list_type(this: This) -> u32 {
    // SAFETY: `this` is one of our lists.
    unsafe { (*this.cast::<List>()).kind }
}
extern "system" fn close(this: This) -> HRESULT {
    let _called = crate::timeline::span("the title's Close");
    #[cfg(windows)]
    if let Some(host) = host_list(this) {
        host.close();
    }
    S_OK
}

/// The close of a host list on the title's thread: as [`close`], leaving the
/// refreshes still being found to the submission ([`detach`]).
#[cfg(windows)]
fn close_host_form(this: This) -> HRESULT {
    let _called = crate::timeline::span("the title's Close");
    if let Some(host) = host_list(this) {
        host.close_leaving_coming();
    }
    S_OK
}
extern "system" fn reset(this: This, allocator: This, pipeline: This) -> HRESULT {
    // A form chosen at each reset (`VICTORY_HOST_LISTS`; a list made before
    // the stream was on is chosen one at its first reset too).
    #[cfg(windows)]
    if !allocator.is_null() && forms::active() {
        return reset_title(this, allocator, pipeline);
    }
    reset_own(this, allocator, pipeline)
}

/// The direct form's reset: of a title list, and of lists of ours (the
/// stream's `RESET`).
fn reset_own(this: This, allocator: This, pipeline: This) -> HRESULT {
    if allocator.is_null() {
        return E_INVALIDARG;
    }
    let _called = crate::timeline::span("the title's list Reset");
    // A wait recorded and never submitted goes with the recording.
    VALUE_WAITS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|&(list, _)| list != this as usize);
    // Every submission of the list has run (submissions are waited for).
    // SAFETY: the title passes one of our lists.
    let uploads = unsafe { &(*this.cast::<List>()).uploads };
    uploads.lock().unwrap_or_else(|e| e.into_inner()).clear();
    // The parts of a recording that was cut and never submitted go with it
    // (a submission takes the parts it runs).
    #[cfg(windows)]
    {
        // SAFETY: the title passes one of our lists, and neither records
        // into it nor submits it during its reset.
        let list = unsafe { &mut *this.cast_mut().cast::<List>() };
        list.earlier.clear();
        list.gate.clear();
    }
    #[cfg(windows)]
    with_state(this, |host, state| {
        host.reset();
        state.reset(pipeline);
    });
    crate::pipeline::bound(pipeline);
    #[cfg(not(windows))]
    let _ = this;
    S_OK
}

/// A resource barrier as titles pass it: type, flags, then a resource and
/// either a subresource and two states (transition) or a second resource
/// (aliasing). The same layout as the host's.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Barrier {
    kind: u32,
    flags: u32,
    first: This,
    second: u64,
    last: u64,
}

/// The barrier on host resources, or `None` if it names a resource the host
/// GPU does not have (buffers so far).
#[cfg(windows)]
fn host_barrier(list: &crate::host::HostList, b: &Barrier) -> Option<Barrier> {
    use windows::core::Interface;
    let host = |r: This| crate::resource::host_resource(r).map(|h| h.as_raw().cast_const().cast());
    match b.kind {
        0 => {
            // A split barrier's first half: its second half transitions.
            const BEGIN_ONLY: u32 = 1;
            if b.flags & BEGIN_ONLY != 0 {
                return None;
            }
            // shortcut: whole resources, from the state the list tracked
            // (`HostList::transition`); subresources are not told apart.
            let wanted = crate::host::texture_state(b.last as u32);
            let (texture, before) = list.transition(b.first, wanted)?;
            Some(Barrier {
                kind: 0,
                flags: 0,
                first: texture.as_raw().cast_const().cast(),
                second: 0xffff_ffff | (u64::from(before) << 32),
                last: u64::from(crate::host::legal_state(texture, wanted)),
            })
        }
        1 => Some(Barrier {
            first: if b.first.is_null() {
                b.first
            } else {
                host(b.first)?
            },
            second: if b.second == 0 {
                0
            } else {
                host(b.second as This)? as u64
            },
            ..*b
        }),
        2 => Some(Barrier {
            first: if b.first.is_null() {
                b.first
            } else {
                // A depth texture's unordered access is its colour twin's
                // (the host gives the depth texture none): the barrier is
                // on the texture shaders write.
                match crate::resource::twin_resource(b.first) {
                    Some(twin) => twin.as_raw().cast_const().cast(),
                    None => host(b.first)?,
                }
            },
            ..*b
        }),
        _ => None,
    }
}

/// An unordered access barrier on every resource: earlier shader writes
/// finish before later work reads or writes.
const UAV_BARRIER: Barrier = Barrier {
    kind: 2,
    flags: 0,
    first: std::ptr::null(),
    second: 0,
    last: 0,
};

/// Returns the console's barrier "actions" (none).
extern "system" fn barrier(this: This, count: u32, barriers: *const Barrier) -> u32 {
    #[cfg(windows)]
    if let Some(list) = host_list(this)
        && !barriers.is_null()
    {
        if count > 0 {
            with_state(this, |_, state| state.synced());
        }
        // SAFETY: the title passes `count` barriers.
        let barriers = unsafe { std::slice::from_raw_parts(barriers, count as usize) };
        let mut host: Vec<Barrier> = barriers
            .iter()
            .filter_map(|b| host_barrier(list, b))
            .collect();
        // Buffers have host copies, not resources the barrier can name:
        // a barrier on one waits for every shader write before it.
        if barriers.iter().any(|b| {
            b.kind != 1 && !b.first.is_null() && crate::resource::buffer_bytes(b.first).is_some()
        }) {
            host.push(UAV_BARRIER);
            #[cfg(feature = "diagnostics")]
            crate::copystat::add(crate::copystat::C::WaitsForBuffers, 1);
        }
        if !host.is_empty() {
            use windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER;
            const _: () = assert!(size_of::<Barrier>() == size_of::<D3D12_RESOURCE_BARRIER>());
            // SAFETY: the same layout; borrowed resource pointers, never
            // released through this slice.
            let host = unsafe {
                std::slice::from_raw_parts(
                    host.as_ptr().cast::<D3D12_RESOURCE_BARRIER>(),
                    host.len(),
                )
            };
            // SAFETY: an open list and live resources.
            unsafe { list.list.barriers(host) };
        }
    }
    0
}

/// Moves a title texture's host copy to `state` in the list, if needed.
#[cfg(windows)]
pub(crate) fn ensure_state(list: &crate::host::HostList, resource: This, state: u32) {
    ensure_state_keyed(list, resource, state);
}

/// [`ensure_state`], and the key of the texture's host copy in the list's
/// states (0: none), what `crate::moved` knows it by.
#[cfg(windows)]
pub(crate) fn ensure_state_keyed(list: &crate::host::HostList, resource: This, state: u32) -> usize {
    use windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_STATES as State;
    let (moved, key) = list.transition_keyed(resource, state);
    if let Some((texture, before)) = moved {
        let state = crate::host::legal_state(texture, state);
        let barrier = crate::host::transition(texture, State(before as i32), State(state as i32));
        // SAFETY: an open list and a live texture (the list's states hold
        // it).
        unsafe { list.list.barriers(&[barrier]) };
    }
    key
}

#[cfg(windows)]
const COPY_DEST: u32 = 0x400;
#[cfg(windows)]
const COPY_SOURCE: u32 = 0x800;

/// `len` bytes at `offset` of a title buffer, if they are inside it.
#[cfg(windows)]
fn buffer_range(buffer: This, offset: u64, len: u64) -> Option<*mut u8> {
    let (data, size) = crate::resource::buffer_bytes(buffer)?;
    let end = offset.checked_add(len)?;
    if end > size {
        tracing::warn!(offset, len, size, "copy outside its buffer");
        return None;
    }
    // SAFETY: inside the buffer, checked above.
    Some(unsafe { data.add(offset as usize) })
}

/// A copy of title memory that `list` records: on the card at its place in
/// the list ([`crate::host::HostList::place_copy`]), or at submission.
#[cfg(windows)]
fn buffer_copy(this: This, list: &crate::host::HostList, to: *mut u8, from: *const u8, len: usize) {
    if len == 0 {
        return;
    }
    if list.place_copy(to as usize, from as usize, len) {
        with_state(this, |_, state| state.copied());
    } else {
        list.defer_copy(to, from, len);
    }
}

/// Buffer to buffer: both are host memory, copied at submission.
extern "system" fn copy_buffer_region(
    this: This,
    dst: This,
    dst_offset: u64,
    src: This,
    src_offset: u64,
    len: u64,
) {
    #[cfg(windows)]
    if let Some(list) = host_list(this)
        && let Some(to) = buffer_range(dst, dst_offset, len)
        && let Some(from) = buffer_range(src, src_offset, len)
    {
        // Into one of the title's constants tables that lie in a buffer of ours
        // (`VICTORY_CONSTANTS_TABLE`, `crate::consttable`): on the card, here.
        if crate::consttable::copy(list, to as usize, from as usize, len as usize) {
            with_state(this, |_, state| state.copied());
            return;
        }
        buffer_copy(this, list, to, from, len as usize);
    }
    #[cfg(not(windows))]
    let _ = (this, dst, dst_offset, src, src_offset, len);
}

/// Whether one of two resources is a target in a stand-in format and the
/// other is not ([`crate::resource::target_format`]): their texels differ
/// in size, so the host cannot copy between them (logged once).
#[cfg(windows)]
fn unlike(dst: This, src: This) -> bool {
    let unlike = crate::resource::stands_in(dst) != crate::resource::stands_in(src);
    if unlike {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            tracing::warn!(?dst, ?src, "copy between a stand-in target and title-format texels skipped")
        });
    }
    unlike
}

/// Copies left out because both sides were one host texture
/// ([`copy_resource`], [`copy_texture_region`]), since the start.
#[cfg(windows)]
pub(crate) static SELF_COPIES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

extern "system" fn copy_resource(this: This, dst: This, src: This) {
    #[cfg(windows)]
    {
        let Some(list) = host_list(this) else {
            return;
        };
        if let (Some(to), Some(from)) = (
            crate::resource::host_resource(dst),
            crate::resource::host_resource(src),
        ) {
            if unlike(dst, src) {
                return;
            }
            // Two title textures over the same memory have one host
            // texture between them: the copy would be of that texture onto
            // itself, which the host does not allow, and it would change
            // nothing. It was recorded all the same, with the texture left
            // in the source state as the copy's destination (run 205's
            // debug layer: "CopyResource with its destination in the
            // COPY_SOURCE state", 37 times, a 2560x1440 depth texture).
            // Only the two state changes and the copy are left out: what
            // is noted of the textures stays as it was. After
            // triippywhale 6e502b3b.
            let same = windows::core::Interface::as_raw(to) == windows::core::Interface::as_raw(from);
            // A source the title fills itself is uploaded first (upstream
            // PR #671): a copy read whatever the host texture held.
            if crate::texture::title_written(from) {
                crate::texture::upload(list, src, from);
            }
            // Depth textures shaders also write: what they wrote, first.
            list.twin_use(dst, false, true);
            list.twin_use(src, false, false);
            // A destination made level by level gets its levels' memory
            // ahead of this list (`crate::tiles`).
            crate::texture::card_writes(list, dst, to, None);
            crate::texture::host_written(dst);
            if same {
                SELF_COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    tracing::info!(
                        ?dst,
                        ?src,
                        "a copy between two title textures that share one host texture is left out: the first one"
                    );
                });
                return;
            }
            ensure_state(list, dst, COPY_DEST);
            ensure_state(list, src, COPY_SOURCE);
            #[cfg(feature = "diagnostics")]
            list.note_op(|| format!("copy resource {src:?} to {dst:?}"));
            // A host copy without its largest levels
            // (`crate::resource::skip_setting`, one layer: a level is a
            // subresource) is reserved: copied level by level from the first
            // both have. From the levels the source leaves out nothing is
            // copied (said once).
            let skips = (crate::resource::skipped_levels(dst), crate::resource::skipped_levels(src));
            // SAFETY: live textures.
            let levels = unsafe { (to.GetDesc().MipLevels, from.GetDesc().MipLevels) };
            if skips == (0, 0) || levels.0 != levels.1 {
                // SAFETY: an open list and live textures.
                unsafe { list.list.CopyResource(to, from) };
            } else {
                if skips.1 > skips.0 {
                    static SAID: std::sync::Once = std::sync::Once::new();
                    SAID.call_once(|| tracing::warn!(?src, ?dst, skips = ?skips, "a copy from a host copy without its largest levels into one with them: those levels stay as they were (VICTORY_TEXTURE_SKIP_MIPS)"));
                }
                let at = |texture: &windows::Win32::Graphics::Direct3D12::ID3D12Resource, level: u32| {
                    windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_COPY_LOCATION {
                        // SAFETY: a borrowed pointer the location never releases.
                        pResource: unsafe { std::mem::transmute_copy(texture) },
                        Type: windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        Anonymous: windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_COPY_LOCATION_0 {
                            SubresourceIndex: level,
                        },
                    }
                };
                for level in skips.0.max(skips.1)..u32::from(levels.0) {
                    // SAFETY: an open list; both locations name live textures
                    // of one description.
                    unsafe { list.list.CopyTextureRegion(&at(to, level), 0, 0, 0, &at(from, level), None) };
                }
            }
        } else if let (Some((to, a)), Some((from, b))) = (
            crate::resource::buffer_bytes(dst),
            crate::resource::buffer_bytes(src),
        ) {
            buffer_copy(this, list, to, from, a.min(b) as usize);
        }
    }
    #[cfg(not(windows))]
    let _ = (this, dst, src);
}

extern "system" fn copy_resource_x(this: This, dst: This, src: This, _flags: u32) {
    copy_resource(this, dst, src);
}

/// A copy location as titles pass it, laid out as the host's: a resource,
/// then a subresource index (type 0) or a placed footprint (type 1).
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct CopyLocation {
    resource: This,
    kind: u32,
    footprint: crate::resource::PlacedFootprint,
}

/// Texture to texture on the GPU; buffer to texture through an upload
/// buffer filled at submission. Texture to buffer (read back) is not done
/// yet.
extern "system" fn copy_texture_region(
    this: This,
    dst: *const CopyLocation,
    x: u32,
    y: u32,
    z: u32,
    src: *const CopyLocation,
    source_box: *const [u32; 6],
) {
    #[cfg(windows)]
    {
        use windows::Win32::Graphics::Direct3D12::{D3D12_BOX, D3D12_TEXTURE_COPY_LOCATION};
        use windows::core::Interface;
        const FOOTPRINT: u32 = 1;
        // SAFETY: the title passes both locations (null is tolerated).
        let (Some(list), Some(&dst), Some(&src)) =
            (host_list(this), unsafe { dst.as_ref() }, unsafe {
                src.as_ref()
            })
        else {
            return;
        };
        let Some(to) = crate::resource::host_resource(dst.resource) else {
            // Texture to buffer: a read back. The list copies the texels
            // into a host buffer of ours; once it has run they go to the
            // title's buffer (`HostList::defer_read_back`).
            // The title reads two tiny float targets back every frame (5x1
            // and 1x1 RGBA32F, 80 and 16 bytes: run 90), and read a buffer
            // nobody wrote. `VICTORY_READ_BACK=0` leaves them unmade, as
            // before.
            static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            let made = read_back(list, dst, x, y, z, src, source_box);
            if n <= 16 || n.is_multiple_of(4096) || made.is_err() {
                static REFUSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                if made.is_err() && REFUSED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 16 {
                    return;
                }
                let source = crate::resource::host_resource(src.resource).map(|r| {
                    // SAFETY: a live resource.
                    let d = unsafe { r.GetDesc() };
                    format!("{}x{} f{} mips {}", d.Width, d.Height, d.Format.0, d.MipLevels)
                });
                tracing::info!(
                    copies = n,
                    made = ?made,
                    source = ?source,
                    source_kind = src.kind,
                    destination_kind = dst.kind,
                    destination_offset = dst.footprint.offset,
                    destination_bytes = ?dst.footprint.bytes(),
                    "a texture to buffer copy (a read back)"
                );
            }
            return;
        };
        if unlike(dst.resource, src.resource) {
            return;
        }
        let mut from = src;
        // Both sides are the same subresource of one host texture (set below).
        let mut same = false;
        let _upload; // keeps the source alive while this call records it
        #[cfg(feature = "diagnostics")]
        let mut read = None;
        if src.kind == FOOTPRINT {
            let (Some(host), Some(bytes)) = (crate::host::host(), src.footprint.bytes()) else {
                return;
            };
            let Some(data) = buffer_range(src.resource, src.footprint.offset, bytes) else {
                return;
            };
            let buffer = match list.place_source(data as usize, bytes as usize) {
                // What shaders wrote to it, at this place of the list.
                Some(buffer) => buffer,
                None => {
                    let Some((buffer, staging)) = list.upload(host, bytes) else {
                        return;
                    };
                    // The list owns this mapped D3D12 upload buffer. Wine can
                    // report its address as MEM_FREE, so use the host-upload
                    // path.
                    list.defer_fill_buffer(&buffer, staging, data, bytes as usize);
                    buffer
                }
            };
            from.resource = buffer.as_raw().cast_const().cast();
            from.footprint.offset = 0;
            #[cfg(feature = "diagnostics")]
            {
                // SAFETY: a live buffer.
                read = Some((unsafe { buffer.GetGPUVirtualAddress() }, bytes));
            }
            _upload = buffer;
        } else {
            let Some(texture) = crate::resource::host_resource(src.resource) else {
                return;
            };
            // The same subresource of one host texture on both sides (two
            // title textures over one memory): not a copy the host allows.
            // The states and the copy are left out below; the rest is
            // noted as before.
            same = texture.as_raw() == to.as_raw()
                && src.kind != FOOTPRINT
                && dst.kind != FOOTPRINT
                && src.footprint.offset as u32 == dst.footprint.offset as u32;
            list.twin_use(src.resource, false, false);
            if crate::texture::title_written(texture) {
                crate::texture::upload(list, src.resource, texture);
            }
            if !same {
                ensure_state(list, src.resource, COPY_SOURCE);
            }
            from.resource = texture.as_raw().cast_const().cast();
        }
        // A depth texture shaders also write: what they wrote, first (the
        // source above too).
        list.twin_use(dst.resource, false, true);
        // The first copy into a texture of the title's: what it does not
        // write is zeros, as in a texture that was an allocation of its own
        // (`VICTORY_COPY_OVER_TITLE=title`: what title memory holds, which
        // may be another texture's: specks on the waitress's forehead were
        // left in run n04). (The host
        // copy is cut from a block and held whatever lay there, and no
        // upload is made once a copy wrote it: the atlas the title copies
        // its baked decorations into, a 2048x2048 BC3 texture of which a
        // bake writes 256x256 at most, was drawn over a character's face
        // with other textures' bytes wherever nothing was baked, runs n01 and
        // textures-1.)
        static OVER: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
        let over = *OVER.get_or_init(|| match std::env::var("VICTORY_COPY_OVER_TITLE").as_deref() {
            Ok("0") => 0,
            Ok("title") => 1,
            _ => 2,
        });
        if over != 0 && crate::texture::title_written(to) && !crate::texture::host_wrote(dst.resource as usize) {
            // One a list uploaded, or a draw sampled, holds the title's.
            if over == 2 && !list.used(dst.resource as usize) && !crate::texture::is_staged(dst.resource) {
                if let Some(host) = crate::host::host() {
                    ensure_state(list, dst.resource, COPY_DEST);
                    let _ = list.first_use(dst.resource as usize);
                    crate::texture::zeros(list, host, to);
                }
            } else {
                crate::texture::upload(list, dst.resource, to);
            }
            // (Done before the title's copy writes over it.)
            if list.used(dst.resource as usize) {
                ensure_state(list, dst.resource, COPY_SOURCE);
            }
        }
        // A destination made level by level gets the level's memory ahead
        // of this list (`crate::tiles`): the title's bake copies each level
        // of its result into a block-compressed texture of that kind, and
        // a copy into a level without memory is dropped.
        crate::texture::card_writes(list, dst.resource, to, Some(dst.footprint.offset as u32));
        crate::texture::host_written(dst.resource);
        if same {
            SELF_COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return;
        }
        ensure_state(list, dst.resource, COPY_DEST);
        let mut to_location = dst;
        to_location.resource = to.as_raw().cast_const().cast();
        let host_box = (!source_box.is_null()).then(|| source_box.cast::<D3D12_BOX>());
        #[cfg(feature = "diagnostics")]
        {
            let text = || {
                // SAFETY: a live texture; the box is the title's or null.
                let (d, b) = unsafe { (to.GetDesc(), host_box.map(|b| *b)) };
                format!(
                    "copy to {:?} {}x{} f{} sub/kind {} at {x},{y},{z} from {:?} kind {} footprint {:?} box {b:?}",
                    dst.resource,
                    d.Width,
                    d.Height,
                    d.Format.0,
                    dst.kind,
                    src.resource,
                    src.kind,
                    (src.kind == FOOTPRINT).then_some(src.footprint)
                )
            };
            match read {
                Some(range) => list.note_read(text, range),
                None => list.note_op(text),
            }
        }
        const _: () =
            assert!(size_of::<CopyLocation>() == size_of::<D3D12_TEXTURE_COPY_LOCATION>());
        // SAFETY: an open list; both locations in the host's layout, naming
        // live resources; the box is the title's (same layout).
        unsafe {
            list.list.CopyTextureRegion(
                (&raw const to_location).cast(),
                x,
                y,
                z,
                (&raw const from).cast(),
                host_box,
            )
        };
    }
    #[cfg(not(windows))]
    let _ = (this, dst, x, y, z, src, source_box);
}

/// Records a texture to buffer copy (a read back) of [`copy_texture_region`]
/// into `list`, or says why not.
#[cfg(windows)]
#[allow(clippy::too_many_arguments)] // the method's own arguments
fn read_back(
    list: &crate::host::HostList,
    dst: CopyLocation,
    x: u32,
    y: u32,
    z: u32,
    src: CopyLocation,
    source_box: *const [u32; 6],
) -> Result<(), &'static str> {
    use windows::Win32::Graphics::Direct3D12::D3D12_BOX;
    use windows::core::Interface;
    const FOOTPRINT: u32 = 1;
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("VICTORY_READ_BACK").is_none_or(|v| v != "0")) {
        return Err("switched off");
    }
    if dst.kind != FOOTPRINT || src.kind == FOOTPRINT {
        return Err("not a texture subresource into a placed footprint");
    }
    if (x, y, z) != (0, 0, 0) {
        return Err("a destination corner other than the footprint's");
    }
    let host = crate::host::host().ok_or("no host")?;
    let (footprint, [size, row, rows, pitch]) = dst.footprint.host_rows().ok_or("an unknown format")?;
    // The title's buffer holds every row at its own pitch.
    let bytes = pitch * (rows - 1) + row;
    let data = buffer_range(dst.resource, dst.footprint.offset, bytes).ok_or("a destination outside its buffer")?;
    let texture = crate::resource::host_resource(src.resource).ok_or("no host texture")?;
    let buffer = host.read_back_buffer(size).ok_or("no read-back buffer")?;
    // As a texture source of any copy: what shaders wrote to a depth twin
    // and what the title wrote itself first, then the state.
    list.twin_use(src.resource, false, false);
    if crate::texture::title_written(texture) {
        crate::texture::upload(list, src.resource, texture);
    }
    ensure_state(list, src.resource, COPY_SOURCE);
    let mut from = src;
    from.resource = texture.as_raw().cast_const().cast();
    let mut to = dst;
    to.resource = buffer.as_raw().cast_const().cast();
    to.footprint = footprint;
    let host_box = (!source_box.is_null()).then(|| source_box.cast::<D3D12_BOX>());
    #[cfg(feature = "diagnostics")]
    list.note_op(|| {
        format!(
            "read back of {:?} sub {} into buffer {:?}+{:#x}: {rows} rows of {row} bytes",
            src.resource, src.footprint.offset as u32, dst.resource, dst.footprint.offset
        )
    });
    // SAFETY: an open list; both locations in the host's layout (asserted
    // in `copy_texture_region`), naming a live texture and our buffer, which
    // the list keeps until it is reset; the box is the title's.
    unsafe {
        list.list
            .CopyTextureRegion((&raw const to).cast(), 0, 0, 0, (&raw const from).cast(), host_box)
    };
    list.defer_read_back(buffer, data, [row as usize, rows as usize, pitch as usize]);
    Ok(())
}

#[allow(clippy::too_many_arguments)] // the method's own arguments
extern "system" fn copy_texture_region_x(
    this: This,
    dst: *const CopyLocation,
    x: u32,
    y: u32,
    z: u32,
    src: *const CopyLocation,
    source_box: *const [u32; 6],
    _flags: u32,
) {
    copy_texture_region(this, dst, x, y, z, src, source_box);
}

extern "system" fn resolve(
    this: This,
    dst: This,
    dst_sub: u32,
    src: This,
    src_sub: u32,
    format: u32,
) {
    #[cfg(windows)]
    if let Some(list) = host_list(this)
        && let (Some(to), Some(from)) = (
            crate::resource::host_resource(dst),
            crate::resource::host_resource(src),
        )
    {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_RESOLVE_MODE_AVERAGE, ID3D12GraphicsCommandList1,
        };
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
        use windows::core::Interface;
        const RESOLVE_DEST: u32 = 0x1000;
        const RESOLVE_SOURCE: u32 = 0x2000;
        if unlike(dst, src) {
            return;
        }
        // Depth textures shaders also write: what they wrote, first.
        list.twin_use(dst, false, true);
        list.twin_use(src, false, false);
        // As for a copy (`crate::tiles`).
        crate::texture::card_writes(list, dst, to, Some(dst_sub));
        ensure_state(list, dst, RESOLVE_DEST);
        ensure_state(list, src, RESOLVE_SOURCE);
        crate::texture::host_written(dst);
        #[cfg(feature = "diagnostics")]
        list.note_op(|| format!("resolve {src:?} to {dst:?} format {format}"));
        // SAFETY: an open list and live textures; the region is inside both.
        unsafe {
            let (a, b) = (to.GetDesc(), from.GetDesc());
            let format = if crate::resource::stands_in(dst) { a.Format } else { DXGI_FORMAT(format as i32) };
            if (a.Width, a.Height) == (b.Width, b.Height) {
                list.list
                    .ResolveSubresource(to, dst_sub, from, src_sub, format);
            } else if let Ok(list1) = list.list.cast::<ID3D12GraphicsCommandList1>() {
                // The console clips a larger source to the destination.
                let rect = RECT {
                    left: 0,
                    top: 0,
                    right: a.Width.min(b.Width) as i32,
                    bottom: a.Height.min(b.Height) as i32,
                };
                list1.ResolveSubresourceRegion(
                    to,
                    dst_sub,
                    0,
                    0,
                    from,
                    src_sub,
                    Some(&rect),
                    format,
                    D3D12_RESOLVE_MODE_AVERAGE,
                );
            }
        }
    }
    #[cfg(not(windows))]
    let _ = (this, dst, dst_sub, src, src_sub, format);
}

#[repr(C)]
pub(crate) struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

extern "system" fn clear_rtv(
    this: This,
    handle: u64,
    color: *const [f32; 4],
    count: u32,
    rects: *const Rect,
) {
    #[cfg(windows)]
    {
        let (Some(list), Some(record)) = (host_list(this), crate::descriptor::rtv_record(handle))
        else {
            return;
        };
        let (Some(texture), Some(host)) = (
            crate::resource::host_resource(record.resource),
            crate::host::host(),
        ) else {
            return;
        };
        // SAFETY: the title passes four floats (null is tolerated).
        let Some(color) = (unsafe { color.as_ref() }) else {
            return;
        };
        let rects = (count > 0 && !rects.is_null()).then(|| {
            // SAFETY: the title passes `count` rectangles, laid out as the host's.
            unsafe { std::slice::from_raw_parts(rects.cast(), count as usize) }
        });
        const RENDER_TARGET: u32 = 0x4;
        // SAFETY: an open list, a fresh view of a live texture.
        unsafe {
            if let Some((_, before)) = list.transition(record.resource, RENDER_TARGET) {
                use windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_STATES as State;
                list.list.ResourceBarrier(&[crate::host::transition(
                    texture,
                    State(before as i32),
                    State(RENDER_TARGET as i32),
                )]);
            }
            host.output_views(|views| {
                let rtv = views.rtv(Some(texture), record.desc().as_ref());
                oracle::name(list, rtv.ptr as u64, oracle::meaning_of(&record.key()), "a cleared view");
                list.list.ClearRenderTargetView(rtv, color, rects);
            });
        }
    }
    #[cfg(not(windows))]
    let _ = (this, handle, color, count, rects);
}

/// `ClearDepthStencilView(handle, flags, depth, stencil, count, rects)`;
/// flags: 1 depth, 2 stencil.
extern "system" fn clear_dsv(
    this: This,
    handle: u64,
    flags: u32,
    depth: f32,
    stencil: u8,
    count: u32,
    rects: *const Rect,
) {
    #[cfg(windows)]
    {
        use windows::Win32::Graphics::Direct3D12::D3D12_CLEAR_FLAGS;
        let (Some(list), Some(record)) = (host_list(this), crate::descriptor::dsv_record(handle))
        else {
            return;
        };
        let (Some(texture), Some(host)) = (
            crate::resource::host_resource(record.resource),
            crate::host::host(),
        ) else {
            return;
        };
        let rects = (count > 0 && !rects.is_null()).then(|| {
            // SAFETY: the title passes `count` rectangles, laid out as the host's.
            unsafe { std::slice::from_raw_parts(rects.cast(), count as usize) }
        });
        const DEPTH_WRITE: u32 = 0x10;
        // A depth texture shaders also write: what they wrote, first (the
        // clear may be of one slice or of some rectangles).
        list.twin_use(record.resource, false, true);
        ensure_state(list, record.resource, DEPTH_WRITE);
        if crate::resource::depth_and_unordered(record.resource) {
            crate::resource::DEPTH_UNORDERED[2].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        host.output_views(|views| {
            let dsv = views.dsv(texture, record.depth_desc().as_ref());
            oracle::name(list, dsv.ptr as u64, oracle::meaning_of(&record.key()), "a cleared view");
            // SAFETY: an open list, a fresh view of a live texture.
            unsafe {
                list.list
                    .ClearDepthStencilView(dsv, D3D12_CLEAR_FLAGS(flags as i32 & 3), depth, stencil, rects)
            };
        });
    }
    #[cfg(not(windows))]
    let _ = (this, handle, flags, depth, stencil, count, rects);
}

/// `CopyMemoryToMemoryX(destination, source, size, flags)`: GPU addresses
/// are title memory, copied at submission like buffer copies (if mapped).
extern "system" fn copy_memory(this: This, dst: u64, src: u64, len: u64, _flags: u32) {
    #[cfg(windows)]
    if let Some(list) = host_list(this)
        && dst != 0
        && src != 0
    {
        let len = len as usize;
        if list.place_copy(dst as usize, src as usize, len) {
            with_state(this, |_, state| state.copied());
            return;
        }
        crate::ownbuf::beside(crate::ownbuf::Beside::MemoryIn, dst, src, len as u64);
        list.defer(move || {
            if crate::texture::committed(src as *const u8, len)
                && crate::texture::committed(dst as *const u8, len)
            {
                // SAFETY: both ranges are committed title memory.
                unsafe { std::ptr::copy(src as *const u8, dst as *mut u8, len) };
            }
        });
    }
    #[cfg(not(windows))]
    let _ = (this, dst, src, len);
}

/// `DriverHintX(feature, value)`: no hints for the host.
extern "system" fn driver_hint(_: This, _feature: u64, _value: u64) -> u64 {
    0
}

/// `DispatchX(x, y, z, flags)`: a dispatch with console flags, of which the
/// host follows one: the counts are threads, not groups (`draw.rs`
/// `THREAD_DIMENSIONS`; the ray-tracing structure builder dispatches this way).
extern "system" fn dispatch_x(this: This, x: u32, y: u32, z: u32, flags: u32) {
    count_dispatch();
    #[cfg(windows)]
    with_state(this, |list, s| s.dispatch(list, x, y, z, flags));
    #[cfg(not(windows))]
    let _ = (this, x, y, z, flags);
}

/// `BeginQuery`/`EndQuery(heap, type, index)`: queries are answered when
/// resolved; with `VICTORY_HOST_QUERIES=1` occlusion queries are recorded
/// on the host list (`crate::query::mark`).
pub(crate) extern "system" fn begin_query(this: This, heap: This, kind: u32, index: u32) {
    #[cfg(windows)]
    if let Some(list) = host_list(this) {
        crate::query::mark(list, heap, kind, index, false);
    }
    #[cfg(not(windows))]
    let _ = (this, heap, kind, index);
}
pub(crate) extern "system" fn end_query(this: This, heap: This, kind: u32, index: u32) {
    #[cfg(windows)]
    if let Some(list) = host_list(this) {
        crate::query::mark(list, heap, kind, index, true);
    }
    #[cfg(not(windows))]
    let _ = (this, heap, kind, index);
}

/// `ResolveQueryData(heap, type, first, count, buffer, offset)`: writes
/// each query's result into the buffer once the list has run. Timestamps
/// (type 2) are the GPU clock then; occlusion counts (0) say a million
/// samples passed and binary occlusion (1) visible, so nothing is culled
/// by a query.
/// shortcut: no query runs on the host GPU; results are plausible values,
/// not measured ones (time spans come out as the submission's length).
extern "system" fn resolve_queries(
    this: This,
    heap: This,
    kind: u32,
    first: u32,
    count: u32,
    buffer: This,
    offset: u64,
) {
    const OCCLUSION: u32 = 0;
    const BINARY: u32 = 1;
    const TIMESTAMP: u32 = 2;
    const PIPELINE_STATISTICS: u32 = 3;
    let Some((data, size)) = crate::resource::buffer_bytes(buffer) else {
        return;
    };
    let (what, bytes) = match kind {
        OCCLUSION => (Written::Value(1 << 20), 8),
        BINARY => (Written::Value(1), 8),
        TIMESTAMP => (Written::GpuTimestamp, 8),
        PIPELINE_STATISTICS => (Written::Value(0), 88),
        _ => (Written::Value(0), 16),
    };
    let Some(end) = offset.checked_add(u64::from(count) * bytes) else {
        return;
    };
    if end > size {
        return;
    }
    #[cfg(windows)]
    if let Some(list) = host_list(this)
        // SAFETY: inside the buffer, checked above.
        && crate::query::resolve(list, heap, kind, first, count, unsafe { data.add(offset as usize) })
    {
        return;
    }
    #[cfg(not(windows))]
    let _ = (heap, first);
    for i in 0..u64::from(count) {
        // Wider results are written as 8-byte pieces.
        for piece in 0..bytes / 8 {
            // SAFETY: inside the buffer, checked above.
            let at = unsafe { data.add((offset + i * bytes + piece * 8) as usize) };
            let what = if piece == 0 { what } else { Written::Value(0) };
            defer_write(this, at as u64, what, 8);
        }
    }
}

/// IUnknown 3, object 4, device child 1, allocator 2.
static ALLOCATOR_FUNCTIONS: Table<24> = {
    let mut f = object::d3d12_object(object::missing_table::<ALLOCATOR, 24>());
    f[0] = allocator_query as *const ();
    f[2] = allocator_release as *const ();
    f[7] = object::parent_device as *const (); // 0x38
    f[8] = allocator_reset as *const (); // 0x40
    f[9] = object::ignore as *const (); // 0x48 allocation callback
    Table(f)
};

extern "system" fn set_pipeline(this: This, pipeline: This) {
    crate::pipeline::bound(pipeline);
    #[cfg(windows)]
    with_state(this, |_, state| state.set_pipeline(pipeline));
    #[cfg(not(windows))]
    let _ = this;
}

/// Pipeline syncs: waits for earlier work and cache flushes, at the top or
/// bottom of the pipe `(flags, control, address, size)`. The host orders
/// nothing between dispatches by itself: what shaders wrote is waited for
/// here as at the title's barriers (the ray-tracing structure builder has
/// no other wait between its stages).
/// (Arguments may be what earlier shaders wrote from here on:
/// `State::synced`.)
extern "system" fn sync(this: This, flags: u32, control: u32, address: u64, size: u64) {
    #[cfg(windows)]
    {
        with_state(this, |_, state| state.synced());
        if let Some(list) = host_list(this) {
            use windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER;
            #[cfg(feature = "diagnostics")]
            {
                // The shapes of the title's calls, each once.
                static SEEN: std::sync::Mutex<Vec<(u32, u32, bool)>> = std::sync::Mutex::new(Vec::new());
                let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
                let shape = (flags, control, address == 0);
                if seen.len() < 64 && !seen.contains(&shape) {
                    seen.push(shape);
                    tracing::info!(
                        flags = format_args!("{flags:#x}"),
                        control = format_args!("{control:#x}"),
                        address = format_args!("{address:#x}"),
                        size = format_args!("{size:#x}"),
                        "a pipeline sync"
                    );
                }
                crate::copystat::add(crate::copystat::C::WaitsForGroups, 1);
            }
            // SAFETY: the same layout; no resource named.
            let barrier = unsafe { std::mem::transmute::<Barrier, D3D12_RESOURCE_BARRIER>(UAV_BARRIER) };
            // SAFETY: an open list.
            unsafe { list.list.barriers(&[barrier]) };
        }
    }
    let _ = (this, flags, control, address, size);
}

/// Reset with console flags `(allocator, pipeline, flags)`; the flags only
/// tune the console's command memory.
extern "system" fn reset_x(this: This, allocator: This, pipeline: This, _flags: u32) -> HRESULT {
    reset(this, allocator, pipeline)
}

#[cfg(windows)]
use crate::upload::Upload;

/// The memory of [`allocate_upload`] where no host GPU reads it by address.
#[cfg(not(windows))]
struct Upload(Vec<u8>);

#[cfg(not(windows))]
impl Upload {
    fn new(len: usize) -> Option<Upload> {
        Some(Upload(vec![0; len]))
    }
    fn start(&mut self) -> *mut u8 {
        self.0.as_mut_ptr()
    }
}

/// Newer lists' 0x4a0 `(size, alignment) -> pointer`: memory the list
/// owns until it is reset, which the CPU writes and the GPU reads at the
/// same address; null on failure. The title's BVH builder puts
/// its instance descriptions there (and wrote through our old
/// `E_NOTIMPL` as a pointer).
extern "system" fn allocate_upload(this: This, size: u64, alignment: u64) -> *mut u8 {
    let align = usize::try_from(alignment).unwrap_or(0).max(16);
    let Some(len) = usize::try_from(size).ok().and_then(|s| s.checked_add(align)) else {
        return std::ptr::null_mut();
    };
    if this.is_null() || !align.is_power_of_two() {
        return std::ptr::null_mut();
    }
    let Some(mut block) = Upload::new(len) else {
        return std::ptr::null_mut();
    };
    let start = block.start();
    // SAFETY: the offset is below `align`, so `size` bytes fit after it.
    let at = unsafe { start.add(start.align_offset(align)) };
    // SAFETY: the title passes one of our lists.
    let uploads = unsafe { &(*this.cast::<List>()).uploads };
    uploads.lock().unwrap_or_else(|e| e.into_inner()).push(block);
    at
}

/// Draw state the host has no use for (root signatures: ours come with
/// the pipeline; depth order and shading rate hints): any arguments,
/// nothing returned.
extern "system" fn ignored_state(_: This) {}

/// The title's draw state (decision 0007, step 3), kept for its draws or
/// set on the host list at once. Without a host GPU these do nothing.
#[cfg(windows)]
mod state {
    use super::{This, with_state};
    use crate::draw::{IndexView, VertexView};
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Direct3D12::D3D12_VIEWPORT;

    /// `count` items at `items`, or none.
    fn items<'a, T>(items: *const T, count: u32) -> &'a [T] {
        if items.is_null() || count == 0 {
            return &[];
        }
        // SAFETY: the title passes `count` items.
        unsafe { std::slice::from_raw_parts(items, count as usize) }
    }

    pub(super) extern "system" fn topology(this: This, topology: u32) {
        with_state(this, |list, s| s.set_topology(list, topology));
    }
    pub(super) extern "system" fn viewports(
        this: This,
        count: u32,
        viewports: *const D3D12_VIEWPORT,
    ) {
        // (Through the draw state, which keeps them for the host list
        // that continues this one after a cut: `State::replay`.)
        with_state(this, |list, s| s.set_viewports(list, items(viewports, count)));
    }
    pub(super) extern "system" fn scissors(this: This, count: u32, rects: *const RECT) {
        with_state(this, |list, s| s.set_scissors(list, items(rects, count)));
    }
    pub(super) extern "system" fn blend_factor(this: This, factor: *const [f32; 4]) {
        with_state(this, |list, s| {
            // SAFETY: the title passes four floats or null.
            s.set_blend_factor(list, unsafe { factor.as_ref() })
        });
    }
    pub(super) extern "system" fn stencil_ref(this: This, reference: u32) {
        with_state(this, |list, s| s.set_stencil_ref(list, reference));
    }
    pub(super) extern "system" fn depth_bounds(this: This, min: f32, max: f32) {
        with_state(this, |list, s| s.set_depth_bounds(list, min, max));
    }
    pub(super) extern "system" fn heaps(this: This, count: u32, heaps: *const This) {
        with_state(this, |_, s| s.set_heaps(items(heaps, count)));
    }
    pub(super) extern "system" fn compute_table(this: This, slot: u32, handle: u64) {
        with_state(this, |_, s| s.set_table(true, slot, handle));
    }
    pub(super) extern "system" fn graphics_table(this: This, slot: u32, handle: u64) {
        with_state(this, |_, s| s.set_table(false, slot, handle));
    }
    pub(super) extern "system" fn compute_constant(this: This, slot: u32, value: u32, offset: u32) {
        with_state(this, |_, s| s.set_constants(true, slot, &[value], offset));
    }
    pub(super) extern "system" fn graphics_constant(
        this: This,
        slot: u32,
        value: u32,
        offset: u32,
    ) {
        with_state(this, |_, s| s.set_constants(false, slot, &[value], offset));
    }
    pub(super) extern "system" fn compute_constants(
        this: This,
        slot: u32,
        count: u32,
        values: *const u32,
        offset: u32,
    ) {
        with_state(this, |_, s| {
            s.set_constants(true, slot, items(values, count), offset)
        });
    }
    pub(super) extern "system" fn graphics_constants(
        this: This,
        slot: u32,
        count: u32,
        values: *const u32,
        offset: u32,
    ) {
        with_state(this, |_, s| {
            s.set_constants(false, slot, items(values, count), offset)
        });
    }
    /// Root constant buffer, shader resource and unordered access views.
    pub(super) extern "system" fn compute_view(this: This, slot: u32, address: u64) {
        with_state(this, |_, s| s.set_view(true, slot, address));
    }
    pub(super) extern "system" fn graphics_view(this: This, slot: u32, address: u64) {
        with_state(this, |_, s| s.set_view(false, slot, address));
    }
    pub(super) extern "system" fn index_buffer(this: This, view: *const IndexView) {
        // SAFETY: the title passes a view or null.
        with_state(this, |_, s| s.set_index_buffer(unsafe { view.as_ref() }));
    }
    pub(super) extern "system" fn vertex_buffers(
        this: This,
        start: u32,
        count: u32,
        views: *const VertexView,
    ) {
        with_state(this, |_, s| {
            if views.is_null() {
                s.clear_vertex_buffers(start, count);
            } else {
                s.set_vertex_buffers(start, items(views, count));
            }
        });
    }
    /// `(count, handles, one range, depth)`: with one range, the handles
    /// follow the first at the render target view size (128 bytes).
    pub(super) extern "system" fn targets(
        this: This,
        count: u32,
        handles: *const u64,
        one_range: i32,
        depth: *const u64,
    ) {
        let handles: Vec<u64> = if one_range != 0 && !handles.is_null() {
            // SAFETY: the title passes the first handle.
            let first = unsafe { *handles };
            (0..u64::from(count)).map(|i| first + 128 * i).collect()
        } else {
            items(handles, count).to_vec()
        };
        // SAFETY: the title passes a handle or null.
        let depth = unsafe { depth.as_ref() }.copied().unwrap_or(0);
        with_state(this, |list, s| s.set_targets(list, &handles, depth));
    }
    pub(super) extern "system" fn draw(
        this: This,
        vertices: u32,
        instances: u32,
        first: u32,
        first_instance: u32,
    ) {
        super::count_draw();
        with_state(this, |list, s| {
            s.draw(list, vertices, instances, first, first_instance)
        });
    }
    pub(super) extern "system" fn dispatch(this: This, x: u32, y: u32, z: u32) {
        super::count_dispatch();
        with_state(this, |list, s| s.dispatch(list, x, y, z, 0));
    }
    /// `DispatchMesh(x, y, z)` (the PC method of List6); the title's mesh
    /// programs take `x` groups only.
    pub(super) extern "system" fn dispatch_mesh(this: This, x: u32, y: u32, z: u32) {
        super::count_draw();
        if y * z != 1 {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| tracing::warn!(x, y, z, "a mesh dispatch with y or z groups"));
        }
        with_state(this, |list, s| s.dispatch_mesh(list, x));
    }
    /// `DispatchMeshX(x, flags, indirect arguments, payload)`.
    /// shortcut: dispatches whose group count is in GPU memory (indirect)
    /// are dropped; make them ExecuteIndirect when the title uses them.
    pub(super) extern "system" fn dispatch_mesh_x(
        this: This,
        x: u32,
        _flags: u64,
        indirect: u64,
        _payload: u64,
    ) {
        super::count_draw();
        if indirect != 0 {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| tracing::warn!("indirect mesh dispatches dropped"));
            return;
        }
        with_state(this, |list, s| s.dispatch_mesh(list, x));
    }
    pub(super) extern "system" fn draw_indexed(
        this: This,
        indices: u32,
        instances: u32,
        first: u32,
        base: i32,
        first_instance: u32,
    ) {
        super::count_draw();
        with_state(this, |list, s| {
            s.draw_indexed(list, indices, instances, first, base, first_instance)
        });
    }
}

/// Without a host GPU every draw state call is ignored.
#[cfg(not(windows))]
mod state {
    pub(super) use super::dispatch;
    pub(super) use super::draw;
    pub(super) use super::draw as draw_indexed;
    pub(super) use super::draw as dispatch_mesh;
    pub(super) use super::draw as dispatch_mesh_x;
    pub(super) use super::ignored_state as blend_factor;
    pub(super) use super::ignored_state as compute_constant;
    pub(super) use super::ignored_state as compute_constants;
    pub(super) use super::ignored_state as compute_table;
    pub(super) use super::ignored_state as compute_view;
    pub(super) use super::ignored_state as graphics_constant;
    pub(super) use super::ignored_state as graphics_constants;
    pub(super) use super::ignored_state as graphics_table;
    pub(super) use super::ignored_state as graphics_view;
    pub(super) use super::ignored_state as heaps;
    pub(super) use super::ignored_state as index_buffer;
    pub(super) use super::ignored_state as scissors;
    pub(super) use super::ignored_state as stencil_ref;
    pub(super) use super::ignored_state as depth_bounds;
    pub(super) use super::ignored_state as targets;
    pub(super) use super::ignored_state as topology;
    pub(super) use super::ignored_state as vertex_buffers;
    pub(super) use super::ignored_state as viewports;
}

fn count_draw() {
    DRAWS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Draws of the kinds the host does not run yet (indirect, mesh), and
/// dispatches, counted per frame for the log.
/// shortcut: dropped until their shaders translate (decision 0007).
#[cfg(not(windows))]
extern "system" fn draw(_: This) {
    count_draw();
}

/// `ExecuteIndirect(signature, max count, arguments, offset, count buffer,
/// offset)`. The title's signatures (title+0x2479466, 2026-11-24)
/// hold one argument each: draw (stride 16), indexed draw (20), dispatch
/// (12), mesh dispatch (12), and the console's single-pass dispatch, type
/// 105 (stride 12: the three group counts; its flags live in the
/// signature, the title passes none), run as a plain dispatch. They run
/// through the host's indirect execution (`State::execute_indirect`).
/// shortcut: signatures that change root arguments are dropped (logged
/// once per signature).
extern "system" fn execute_indirect(
    this: This,
    signature: This,
    max: u32,
    arguments: This,
    offset: u64,
    count: This,
    count_offset: u64,
) {
    count_draw();
    let Some((stride, args)) = crate::signature::layout(signature) else {
        return;
    };
    let address = crate::resource::buffer_bytes(arguments).map(|(p, _)| p as u64 + offset);
    let counter = crate::resource::buffer_bytes(count).map(|(p, _)| p as u64 + count_offset);
    let mut ran = false;
    #[cfg(windows)]
    if let ([[kind, ..]], Some(address)) = (args, address)
        && (count.is_null() || counter.is_some())
    {
        const DISPATCH: u32 = 2;
        const DISPATCH_SINGLE: u32 = 105;
        let kind = if *kind == DISPATCH_SINGLE { DISPATCH } else { *kind };
        with_state(this, |list, s| {
            ran = s.execute_indirect(list, (kind, stride, max), address, counter);
        });
    } else {
        #[cfg(all(windows, feature = "diagnostics"))]
        crate::pipeline::note_why(format!(
            "indirect signature {args:?}: arguments in a buffer {}, count in a buffer {}",
            address.is_some(),
            count.is_null() || counter.is_some()
        ));
    }
    if ran {
        return;
    }
    INDIRECT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    static SEEN: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.contains(&(signature as usize)) {
        seen.push(signature as usize);
        tracing::info!(
            stride,
            ?args,
            max,
            address = ?address.map(|a| format!("{a:#x}")),
            counted = !count.is_null(),
            "indirect execution dropped (first time for this signature)"
        );
    }
}

/// Indirect executions dropped since the last call.
pub(crate) fn take_indirect() -> u64 {
    INDIRECT.swap(0, std::sync::atomic::Ordering::Relaxed)
}
static INDIRECT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn count_dispatch() {
    DISPATCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}
#[cfg(not(windows))]
extern "system" fn dispatch(_: This) {
    count_dispatch();
}
static DRAWS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static DISPATCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Draws (any kind, mesh and indirect included) and compute dispatches
/// recorded since the last call.
pub(crate) fn take_counts() -> (u64, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    (DRAWS.swap(0, Relaxed), DISPATCHES.swap(0, Relaxed))
}

/// A GPU wait for a memory value: the list's commands after it run when
/// the 32 or 64 bits at `address` compare as asked with `reference`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ValueWait {
    address: u64,
    comparison: u32,
    reference: u64,
    wide: bool,
}

impl ValueWait {
    /// Whether the memory holds what is waited for now.
    /// shortcut: the comparison codes are taken to be the comparison
    /// functions' (1 never .. 8 always, value against reference); one not
    /// known counts as met, and so does memory that is not mapped.
    ///
    /// The value is read through the kernel, which reports memory that is
    /// not there instead of faulting (as the copies of title memory are
    /// read, `crate::host::copy_mapped`). Asking Windows first whether the
    /// memory is committed (`VirtualQuery`) walks the page tables to the
    /// end of the region: the title keeps these values in a 1.1 GB
    /// allocation (0xd00000000), where one question took about 8 ms, and a
    /// queue asks at every submission and every signal, for each queue that
    /// stands at a wait (the title has five queues). That was
    /// 1.0-2.2 s of every cutscene frame on the thread that submits (runs
    /// 36-49: "between its submissions ... kernel"; 47 of 110 looks at
    /// that thread in run 49 found it in this question).
    /// `VICTORY_WAIT_ASK=1` asks first, as before.
    pub(crate) fn met(&self) -> bool {
        #[cfg(all(windows, feature = "diagnostics"))]
        let started = std::time::Instant::now();
        let met = self.holds();
        #[cfg(all(windows, feature = "diagnostics"))]
        {
            use crate::copystat::{C, add};
            add(C::WaitChecks, 1);
            add(C::WaitCheckNs, started.elapsed().as_nanos() as u64);
        }
        met
    }

    fn holds(&self) -> bool {
        let bytes = if self.wide { 8 } else { 4 };
        if self.address == 0 {
            return true;
        }
        static ASK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *ASK.get_or_init(|| std::env::var_os("VICTORY_WAIT_ASK").is_some_and(|v| v == "1"))
            && !crate::texture::committed(self.address as *const u8, bytes)
        {
            return true;
        }
        // The low `bytes` bytes; the rest stays zero.
        let mut raw = [0u8; 8];
        if !crate::host::read_into(self.address as *const u8, &mut raw[..bytes]) {
            return true;
        }
        self.holds_for(u64::from_le_bytes(raw))
    }

    /// Where the value waited for is: address and bytes.
    #[cfg(windows)]
    pub(crate) fn place(&self) -> (usize, usize) {
        (self.address as usize, if self.wide { 8 } else { 4 })
    }

    /// Whether the wait is met with `value` at its address (its low half
    /// for a 32-bit wait).
    pub(crate) fn holds_for(&self, value: u64) -> bool {
        let (value, reference) = if self.wide {
            (value, self.reference)
        } else {
            (value & 0xFFFF_FFFF, self.reference & 0xFFFF_FFFF)
        };
        match self.comparison {
            1 => false,
            2 => value < reference,
            3 => value == reference,
            4 => value <= reference,
            5 => value > reference,
            6 => value != reference,
            7 => value >= reference,
            _ => true,
        }
    }
}

/// The waits lists recorded since their last reset, by list.
static VALUE_WAITS: std::sync::Mutex<Vec<(usize, ValueWait)>> = std::sync::Mutex::new(Vec::new());

/// The waits of the submitted `lists` that are not met yet (taken from
/// them): what the console's GPU would stop at. The title orders work
/// between its queues this way (the title: the compute queue's
/// lighting passes wait for a value the graphics queue's depth pass writes
/// at the bottom of the pipe; run at once, they read a cleared depth
/// buffer and nothing was lit).
/// shortcut: a wait holds its whole list (and submission) back, not only
/// the commands after it.
pub(crate) fn unmet_waits(lists: &[This]) -> Vec<ValueWait> {
    let mut waits = VALUE_WAITS.lock().unwrap_or_else(|e| e.into_inner());
    let mut unmet = Vec::new();
    waits.retain(|&(list, wait)| {
        if !lists.iter().any(|&l| l as usize == list) {
            return true;
        }
        if !wait.met() {
            unmet.push(wait);
        }
        false
    });
    unmet
}

/// The waits each of the submitted `lists` recorded (taken from them),
/// met or not, at the list's first place in the submission.
#[cfg(windows)]
pub(crate) fn waits_by_list(lists: &[This]) -> Vec<Vec<ValueWait>> {
    let mut waits = VALUE_WAITS.lock().unwrap_or_else(|e| e.into_inner());
    let mut by = vec![Vec::new(); lists.len()];
    waits.retain(|&(list, wait)| {
        match lists.iter().position(|&l| l as usize == list) {
            Some(i) => {
                by[i].push(wait);
                false
            }
            None => true,
        }
    });
    by
}

fn wait_for(this: This, address: u64, comparison: u32, reference: u64, wide: bool) {
    let wait = ValueWait {
        address,
        comparison,
        reference,
        wide,
    };
    static SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if SEEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 12 {
        tracing::info!(
            address = format_args!("{address:#x}"),
            comparison,
            reference,
            wide,
            met = wait.met(),
            "a list waits for a memory value"
        );
    }
    #[cfg(all(windows, feature = "diagnostics"))]
    if let Some(host) = host_list(this) {
        crate::capture::op(std::ptr::from_ref(host) as usize, || {
            format!(
                "WAIT VALUE at {address:#x} comparison {comparison} reference {reference:#x} wide {wide} met {}",
                wait.met()
            )
        });
    }
    // The list is cut here, and the wait stands before what follows.
    #[cfg(windows)]
    if crate::queue::cuts() {
        cut(this, wait);
        return;
    }
    VALUE_WAITS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((this as usize, wait));
}
extern "system" fn wait_value(this: This, address: u64, comparison: u32, reference: u64) {
    wait_for(this, address, comparison, reference, false);
}
extern "system" fn wait_value64(this: This, address: u64, comparison: u32, reference: u64) {
    wait_for(this, address, comparison, reference, true);
}

/// The enhanced barriers `(group count, groups)`: buffer, texture and
/// global barriers with layouts instead of states. Every host use of a
/// title texture (clears, copies) moves its host copy to the state it needs
/// first, so only their ordering matters: one barrier on every shader
/// write (the title's buffer barriers order compute passes).
extern "system" fn barrier_groups(this: This, count: u32, _groups: *const u8) {
    // Diagnostics: counted, and left out under `VICTORY_BARRIER_TEST=groups`.
    #[cfg(all(windows, feature = "diagnostics"))]
    if count > 0 {
        crate::copystat::add(crate::copystat::C::WaitsForGroups, 1);
        if crate::copystat::barrier_test() & 1 != 0 {
            return;
        }
    }
    #[cfg(windows)]
    if count > 0
        && let Some(list) = host_list(this)
    {
        use windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER;
        with_state(this, |_, state| state.synced());
        // SAFETY: the same layout; no resource named.
        let barrier = unsafe { std::mem::transmute::<Barrier, D3D12_RESOURCE_BARRIER>(UAV_BARRIER) };
        // SAFETY: an open list.
        unsafe { list.list.barriers(&[barrier]) };
    }
    #[cfg(not(windows))]
    let _ = (this, count);
}

/// The bottom-of-pipe value writes `(address, value, flush, flags)`, 32 and
/// 64 bits: done when the list has run, as the GPU would. Flag 1 writes the
/// GPU timestamp instead (64-bit form), flag 2 the system timestamp.
extern "system" fn write32(this: This, address: u64, value: u32, _flush: u32, _flags: u32) {
    defer_write(this, address, Written::Value(u64::from(value)), 4);
    value_written(this, address, u64::from(value));
}
extern "system" fn write64(this: This, address: u64, value: u64, _flush: u32, flags: u32) {
    const GPU_TIMESTAMP: u32 = 1;
    const SYSTEM_TIMESTAMP: u32 = 2;
    let what = match flags {
        GPU_TIMESTAMP => Written::GpuTimestamp,
        SYSTEM_TIMESTAMP => Written::SystemTimestamp,
        _ => Written::Value(value),
    };
    defer_write(this, address, what, 8);
    if let Written::Value(value) = what {
        value_written(this, address, value);
    }
}

/// The title wrote a value at the bottom of the pipe (not a timestamp, not
/// a query result): listed (diagnostics), and with `VICTORY_CUT_WRITES=1`
/// the host list is cut right behind it, so that the value is stored when
/// the card has run the list up to there, as on the console, and not when
/// the whole list has run. Lists of other queues wait for these values
/// (the title: the compute list that builds the depth pyramid
/// waits for one, and the meshlet culling of the same frame reads that
/// pyramid). Off by default: every such write then ends a host list, and
/// each part is a submission of its own.
fn value_written(this: This, address: u64, value: u64) {
    #[cfg(windows)]
    {
        if address == 0 || this.is_null() {
            return;
        }
        #[cfg(not(feature = "diagnostics"))]
        let _ = value;
        #[cfg(feature = "diagnostics")]
        if let Some(host) = host_list(this) {
            crate::capture::op(std::ptr::from_ref(host) as usize, || {
                format!("WRITE VALUE at {address:#x} value {value:#x}")
            });
        }
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var_os("VICTORY_CUT_WRITES").is_some_and(|v| v == "1"))
            || !crate::queue::cuts()
        {
            return;
        }
        // SAFETY: the title passes one of our lists; a list is recorded by
        // one thread at a time and is not submitted while it records.
        let list = unsafe { &mut *this.cast_mut().cast::<List>() };
        let Some(current) = list.host.as_ref() else {
            return;
        };
        let Some(fresh) = fresh_list() else {
            return;
        };
        current.close();
        if let Some(done) = list.host.replace(fresh) {
            // The part so far keeps its waits; nothing stands before the
            // next one but this part itself.
            let waits = std::mem::take(&mut list.gate);
            list.earlier.push(Part { waits, host: done });
        }
        if let Some(host) = list.host.as_ref() {
            list.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .replay(host);
        }
        rearm(this);
    }
    #[cfg(not(windows))]
    let _ = (this, address, value);
}

fn defer_write(this: This, address: u64, what: Written, bytes: usize) {
    if address == 0 {
        return;
    }
    #[cfg(windows)]
    if let Some(list) = host_list(this) {
        list.defer_write(address as *mut u8, what, bytes);
        return;
    }
    let _ = this;
    // Without a host GPU nothing runs later: write now.
    what.write(address as *mut u8, bytes);
}

/// The list methods by their slot in older titles' lists (the 2020-era
/// layout): IUnknown 3, object 4, device child 1, list 1, graphics list 96
/// (59 as on PC, then console ones), then versions 1-6 (6 + 1 + 1 + 11 + 3
/// + 13): 140 slots.
const METHODS: [(usize, *const ()); 52] = [
    (0, list_query as *const ()), // 0x0; newer 0x0 QueryInterface (d3d12_xs.h:127)
    (2, list_release as *const ()), // 0x10; newer 0x10 Release (d3d12_xs.h:135)
    (7, object::parent_device as *const ()), // 0x38; newer 0x38 GetDevice (d3d12_xs.h:13441)
    (8, list_type as *const ()), // 0x40; newer 0x40 GetType (d3d12_xs.h:18572)
    (9, close as *const ()), // 0x48; newer 0x48 Close (d3d12_xs.h:18610)
    (10, reset as *const ()), // 0x50; newer 0x50 Reset (d3d12_xs.h:18613)
    (12, state::draw as *const ()), // 0x60; newer 0x60 DrawInstanced (d3d12_xs.h:18622)
    (13, state::draw_indexed as *const ()), // 0x68; newer 0x68 DrawIndexedInstanced (d3d12_xs.h:18629)
    (14, state::dispatch as *const ()), // 0x70; newer 0x70 Dispatch (d3d12_xs.h:18637)
    (15, copy_buffer_region as *const ()), // 0x78; newer 0x78 CopyBufferRegion (d3d12_xs.h:18643)
    (16, copy_texture_region as *const ()), // 0x80; newer 0x80 CopyTextureRegion (d3d12_xs.h:18651)
    (17, copy_resource as *const ()), // 0x88; newer 0x88 CopyResource (d3d12_xs.h:18660)
    (19, resolve as *const ()), // 0x98; newer 0x98 ResolveSubresource (d3d12_xs.h:18674)
    (20, state::topology as *const ()), // 0xa0; newer 0xa0 IASetPrimitiveTopology (d3d12_xs.h:18682)
    (21, state::viewports as *const ()), // 0xa8; newer 0xa8 RSSetViewports (d3d12_xs.h:18686)
    (22, state::scissors as *const ()), // 0xb0; newer 0xb0 RSSetScissorRects (d3d12_xs.h:18691)
    (23, state::blend_factor as *const ()), // 0xb8; newer 0xb8 OMSetBlendFactor (d3d12_xs.h:18696)
    (24, state::stencil_ref as *const ()), // 0xc0; newer 0xc0 OMSetStencilRef (d3d12_xs.h:18700)
    (25, set_pipeline as *const ()), // 0xc8; newer 0xc8 SetPipelineState (d3d12_xs.h:18704)
    (26, barrier as *const ()), // 0xd0; newer 0xd0 ResourceBarrier (d3d12_xs.h:18708)
    (32, state::heaps as *const ()), // 0x100; newer 0x100 SetDescriptorHeaps (d3d12_xs.h:18744)
    (33, ignored_state as *const ()), // 0x108; newer 0x108 SetComputeRootSignature (d3d12_xs.h:18749); compute root signature
    (34, ignored_state as *const ()), // 0x110; newer 0x110 SetGraphicsRootSignature (d3d12_xs.h:18753); graphics root signature
    (35, state::compute_table as *const ()), // 0x118; newer 0x118 SetComputeRootDescriptorTable (d3d12_xs.h:18757)
    (36, state::graphics_table as *const ()), // 0x120; newer 0x120 SetGraphicsRootDescriptorTable (d3d12_xs.h:18762)
    (37, state::compute_constant as *const ()), // 0x128; newer 0x128 SetComputeRoot32BitConstant (d3d12_xs.h:18767)
    (38, state::graphics_constant as *const ()), // 0x130; newer 0x130 SetGraphicsRoot32BitConstant (d3d12_xs.h:18773)
    (39, state::compute_constants as *const ()), // 0x138; newer 0x138 SetComputeRoot32BitConstants (d3d12_xs.h:18779)
    (40, state::graphics_constants as *const ()), // 0x140; newer 0x140 SetGraphicsRoot32BitConstants (d3d12_xs.h:18786)
    (41, state::compute_view as *const ()), // 0x148; newer 0x148 SetComputeRootConstantBufferView (d3d12_xs.h:18793); CBV
    (42, state::graphics_view as *const ()), // 0x150; newer 0x150 SetGraphicsRootConstantBufferView (d3d12_xs.h:18798); CBV
    (43, state::compute_view as *const ()), // 0x158; newer 0x158 SetComputeRootShaderResourceView (d3d12_xs.h:18803); SRV
    (44, state::graphics_view as *const ()), // 0x160; newer 0x160 SetGraphicsRootShaderResourceView (d3d12_xs.h:18808); SRV
    (45, state::compute_view as *const ()), // 0x168; newer 0x168 SetComputeRootUnorderedAccessView (d3d12_xs.h:18813); UAV
    (46, state::graphics_view as *const ()), // 0x170; newer 0x170 SetGraphicsRootUnorderedAccessView (d3d12_xs.h:18818); UAV
    (47, state::index_buffer as *const ()), // 0x178; newer 0x178 IASetIndexBuffer (d3d12_xs.h:18823)
    (48, state::vertex_buffers as *const ()), // 0x180; newer 0x180 IASetVertexBuffers (d3d12_xs.h:18827)
    (50, state::targets as *const ()), // 0x190; newer 0x190 OMSetRenderTargets (d3d12_xs.h:18839)
    (51, clear_dsv as *const ()), // 0x198; newer 0x198 ClearDepthStencilView (d3d12_xs.h:18846)
    (52, clear_rtv as *const ()), // 0x1a0; newer 0x1a0 ClearRenderTargetView (d3d12_xs.h:18855)
    (59, execute_indirect as *const ()), // 0x1d8; newer 0x1e8 ExecuteIndirect (d3d12_xs.h:18910)
    (60, copy_memory as *const ()), // 0x1e0; newer 0x1f0 CopyMemoryToMemoryX (d3d12_xs.h:18919)
    (68, state::depth_bounds as *const ()), // 0x220; newer 0x230 OMSetDepthBoundsX (d3d12_xs.h:18965); depth bounds
    (69, write32 as *const ()), // 0x228; newer 0x238 Write32BitValueBottomOfPipeX (d3d12_xs.h:18970)
    (70, write64 as *const ()), // 0x230; newer 0x240 Write64BitValueBottomOfPipeX (d3d12_xs.h:18977)
    (71, wait_value as *const ()), // 0x238; newer 0x248 Wait32BitValueX (d3d12_xs.h:18984); 32 bits
    (72, wait_value64 as *const ()), // 0x240; newer 0x250 Wait64BitValueX (d3d12_xs.h:18992); 64 bits
    (73, ignored_state as *const ()), // 0x248; newer 0x258 SetPixelShaderDepthForceZOrderX (d3d12_xs.h:18999); pixel shader depth order
    (83, copy_texture_region_x as *const ()), // 0x298; newer 0x2a8 CopyTextureRegionX (d3d12_xs.h:19064)
    (84, copy_resource_x as *const ()), // 0x2a0; newer 0x2b0 CopyResourceX (d3d12_xs.h:19074)
    (124, ignored_state as *const ()), // 0x3e0; newer 0x3f0 RSSetShadingRate (d3d12_xs.h:27484); shading rate
    (127, state::dispatch_mesh as *const ()), // 0x3f8; newer 0x408 DispatchMesh (d3d12_xs.h:27654); mesh dispatch
];
/// The rest of [`METHODS`], kept apart only to stay readable.
const MORE_METHODS: [(usize, *const ()); 9] = [
    (28, begin_query as *const ()), // 0xe0; newer 0xe0 BeginQuery (d3d12_xs.h:18717)
    (29, end_query as *const ()), // 0xe8; newer 0xe8 EndQuery (d3d12_xs.h:18723)
    (30, resolve_queries as *const ()), // 0xf0; newer 0xf0 ResolveQueryData (d3d12_xs.h:18729)
    (78, dispatch_x as *const ()), // 0x270; newer 0x280 DispatchX (d3d12_xs.h:19035)
    (98, state::dispatch_mesh_x as *const ()), // 0x310; newer 0x320 DispatchMeshX (d3d12_xs.h:19145)
    (99, driver_hint as *const ()), // 0x318; newer 0x328 DriverHintX (d3d12_xs.h:19152)
    // Pipeline syncs at the top and bottom of the pipe.
    (129, sync as *const ()), // 0x408; newer 0x418 SyncTopOfPipeX (d3d12_xs.h:27666)
    (130, sync as *const ()), // 0x410; newer 0x420 SyncBottomOfPipeX (d3d12_xs.h:27673)
    (137, reset_x as *const ()), // 0x448; newer 0x458 ResetX (d3d12_xs.h:27718)
];

/// Newer titles' lists have two more methods in the console part of the
/// base list, after the clears (0x198/0x1a0 as before) and before
/// ExecuteIndirect, which moved from 0x1d8 to 0x1e8: every slot from 0x1d8
/// on is two later (taken here as starting exactly at 0x1d8). Inferred from
/// the title's call shapes (ExecuteIndirect 0x1e8, bottom-of-pipe writes
/// 0x238/0x240, waits 0x248/0x250, depth bounds 0x230, shading rate 0x3f0,
/// syncs 0x418/0x420, ResetX 0x458) and since checked against the console
/// header: counting `D3D12GraphicsCommandList_Function_Table` (d3d12_xs.h
/// from line 18606) through `..8_Function_Table` gives `InsertGpuMarker`
/// and `InsertTimingMarker` at 0x1d8 and 0x1e0 (lines 18900, 18906), the
/// two slots the older layout lacks, and the newer names in the comments of
/// [`METHODS`] at every newer slot. Those comments give the older layout's
/// offset first: read a newer title's call site by the second.
const fn newer_slot(slot: usize) -> usize {
    if slot >= 59 { slot + 2 } else { slot }
}

/// Methods only newer titles' lists have (their slots are the header's
/// count, no shift applies). 0x490: the enhanced barrier
/// `(group count, groups)`, with 16-byte groups `(type, count, barriers)`
/// and 40-byte buffer barriers (title+0x95e0 builds them); by the header's
/// count `Barrier` is slot 146 = 0x490, as the title calls it (0x488 is
/// `SetComputeShaderLaunchParametersX`, line 27750). 0x470 is
/// `OMSetSampleMaskX` by the header's count, called from the title's state
/// flush.
/// shortcut: the sample mask is ignored until a title shows it matters.
const NEWER_METHODS: [(usize, *const ()); 3] = [
    (142, ignored_state as *const ()), // 0x470 OMSetSampleMaskX (d3d12_xs.h:27738)
    (146, barrier_groups as *const ()), // 0x490 Barrier (d3d12_xs.h:27956)
    (148, allocate_upload as *const ()), // 0x4a0 AllocateFromCommandAllocatorX (d3d12_xs.h:27999)
];

const fn list_table(newer: bool) -> [*const (); 160] {
    let mut f = object::d3d12_object(object::missing_table::<LIST, 160>());
    let mut i = 0;
    while i < METHODS.len() + MORE_METHODS.len() {
        let (slot, method) = if i < METHODS.len() {
            METHODS[i]
        } else {
            MORE_METHODS[i - METHODS.len()]
        };
        f[if newer { newer_slot(slot) } else { slot }] = method;
        i += 1;
    }
    let mut i = 0;
    while newer && i < NEWER_METHODS.len() {
        f[NEWER_METHODS[i].0] = NEWER_METHODS[i].1;
        i += 1;
    }
    f
}

/// Every slot up to the limit exists and logs, for the methods newer
/// titles add.
static LIST_FUNCTIONS: Table<160> = Table(list_table(false));
static NEWER_LIST_FUNCTIONS: Table<160> = Table(list_table(true));
/// Of lists whose calls are written down.
#[cfg(windows)]
static THIN_FUNCTIONS: Table<160> = Table(thin::table(false));
#[cfg(windows)]
static NEWER_THIN_FUNCTIONS: Table<160> = Table(thin::table(true));
/// Of host lists recorded on the title's threads ([`forms`]).
#[cfg(windows)]
static HOST_FUNCTIONS: Table<160> = Table(thin::host_table(false));
#[cfg(windows)]
static NEWER_HOST_FUNCTIONS: Table<160> = Table(thin::host_table(true));
/// Of lists recorded both ways ([`oracle`]).
#[cfg(windows)]
static BOTH_FUNCTIONS: Table<160> = Table(thin::both_table(false));
#[cfg(windows)]
static NEWER_BOTH_FUNCTIONS: Table<160> = Table(thin::both_table(true));

#[cfg(test)]
mod tests {
    use super::*;

    /// The pool of host lists is the process's: its tests, and tests that take
    /// lists from it (`thin`'s), run one at a time (a race in the tests, not in
    /// the pool: one test's look at the pool could miss a list another took).
    pub(crate) fn pool_held() -> std::sync::MutexGuard<'static, ()> {
        static HELD: std::sync::Mutex<()> = std::sync::Mutex::new(());
        HELD.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The slots of the newer titles' table at the title's call sites the
    /// pass reading names (`re_notes/passkinds.md` 8), by the console
    /// header's count (d3d12_xs.h, lines in the comments of [`METHODS`]).
    #[test]
    fn the_newer_table_has_the_headers_methods_at_the_titles_call_sites() {
        let t = list_table(true);
        let at = |offset: usize| t[offset / 8];
        assert_eq!(at(0x48), close as *const (), "Close");
        assert_eq!(at(0x1e8), execute_indirect as *const (), "ExecuteIndirect");
        assert_eq!(at(0x230), state::depth_bounds as *const (), "OMSetDepthBoundsX");
        assert_eq!(at(0x238), write32 as *const (), "Write32BitValueBottomOfPipeX");
        assert_eq!(at(0x240), write64 as *const (), "Write64BitValueBottomOfPipeX");
        assert_eq!(at(0x248), wait_value as *const (), "Wait32BitValueX");
        assert_eq!(at(0x250), wait_value64 as *const (), "Wait64BitValueX");
        assert_eq!(at(0x328), driver_hint as *const (), "DriverHintX");
        assert_eq!(at(0x408), state::dispatch_mesh as *const (), "DispatchMesh");
        assert_eq!(at(0x458), reset_x as *const (), "ResetX");
        assert_eq!(at(0x490), barrier_groups as *const (), "Barrier");
        assert_eq!(at(0x4a0), allocate_upload as *const (), "AllocateFromCommandAllocatorX");
        // The older layout's offsets of the same methods, for older titles.
        let old = list_table(false);
        assert_eq!((old[0x230 / 8], old[0x240 / 8]), (write64 as *const (), wait_value64 as *const ()));
    }
    use crate::object::slot;

    #[test]
    fn every_inline_command_falls_back_to_the_table() {
        let null = std::ptr::null();
        let mut allocator = null;
        assert_eq!(
            create_allocator(null, 0, &ALLOCATOR_IIDS[0], &mut allocator),
            S_OK
        );
        let mut list = null;
        let hr = create_list(null, 0, 0, allocator, null, &LIST_IIDS[1], &mut list);
        assert_eq!(hr, S_OK);
        // What the title's inline draw checks: put < draw limit.
        // SAFETY: the list is 0x560 bytes.
        let (put, draw_limit, api_limit) = unsafe {
            let at = |o: usize| list.cast::<u8>().add(o).cast::<u64>().read();
            (at(0x18), at(0x28), at(0x30))
        };
        assert!(put >= draw_limit && put >= api_limit);
        // The console's ID3D12GraphicsCommandList6, as the title asks.
        let mut same = null;
        assert_eq!(list_query(list, &LIST_IIDS[7], &mut same), S_OK);
        assert_eq!(same, list);
        assert_eq!(slot::<extern "system" fn(This) -> u32>(list, 0x10)(list), 1);
        assert_eq!(slot::<extern "system" fn(This) -> u32>(list, 0x40)(list), 0);
        assert_eq!(
            slot::<extern "system" fn(This) -> HRESULT>(list, 0x48)(list),
            S_OK
        );
        // List-owned upload memory: aligned, writable, gone at reset.
        let p = allocate_upload(list, 40, 0x100);
        assert!(!p.is_null() && (p as usize).is_multiple_of(0x100));
        // SAFETY: 40 bytes were handed out.
        unsafe { p.write_bytes(0xab, 40) };
        assert!(allocate_upload(list, 8, 0x30).is_null(), "not a power of two");
        assert_eq!(reset(list, allocator, null), S_OK);
        // SAFETY: the list is ours.
        assert!(unsafe { &(*list.cast::<List>()).uploads }.lock().unwrap().is_empty());
        let release = |o: This| slot::<extern "system" fn(This) -> u32>(o, 0x10)(o);
        assert_eq!(release(list), 0);
        assert_eq!(release(allocator), 0);
    }

    /// An offset near `u64::MAX` must not overflow and write outside the
    /// query destination buffer.
    #[test]
    fn resolve_queries_rejects_overflowing_offset() {
        let null = std::ptr::null();
        let mut allocator = null;
        assert_eq!(
            create_allocator(null, 0, &ALLOCATOR_IIDS[0], &mut allocator),
            S_OK
        );
        let mut list = null;
        assert_eq!(
            create_list(null, 0, 0, allocator, null, &LIST_IIDS[1], &mut list),
            S_OK
        );
        let buffer = crate::resource::test_buffer(64);
        // Used to overflow `offset + count * 8` (panic in debug, wrap in release).
        resolve_queries(list, null, 0, 0, 2, buffer, u64::MAX - 8);
        let release = |o: This| slot::<extern "system" fn(This) -> u32>(o, 0x10)(o);
        for object in [buffer, list, allocator] {
            assert_eq!(release(object), 0);
        }
    }

    /// The pool's bounds: by count, by kept upload bytes, and by the calls
    /// its lists' allocators were made to hold (default profile).
    #[cfg(windows)]
    #[test]
    fn the_pool_takes_lists_while_they_fit() {
        let _pool = pool_held();
        let most = IDLE_MOST.0;
        assert!(fits(most, 0, 0, 0, 0, 1_000));
        assert!(!fits(most, IDLE_MOST.0, 0, 0, 0, 1));
        assert!(!fits(96, 96, 0, 0, 0, 1), "past what the PC's shared memory allows");
        assert!(!fits(0, 0, 0, 0, 0, 1), "none with that memory nearly full");
        assert!(!fits(most, 1, IDLE_MOST.1, 1, 0, 1));
        if !crate::memprofile::large() {
            assert!(fits(most, 10, 0, 0, 1_999_000, 1_000));
            assert!(!fits(most, 10, 0, 0, 1_999_000, 1_001), "past the weight");
        }
    }

    /// On the card: lists given back are reopened into the pool (those to
    /// keep) or freed; one waiting to be reopened is handed out before a
    /// new one is made; idle ones go after the idle time; the pool's weight
    /// follows what it holds. Ported from the perf line (`056d98544`).
    #[cfg(windows)]
    #[test]
    fn pooled_lists_are_reopened_handed_out_and_freed_when_idle() {
        let _pool = pool_held();
        use std::sync::atomic::Ordering::Relaxed;
        use windows::core::Interface;
        let Some(host) = crate::host::host() else { return };
        let given = |keep: bool| {
            let list = host.new_list().unwrap();
            list.close();
            list.release();
            let raw = list.list.as_raw() as usize;
            TO_REOPEN.lock().unwrap().push((Idle(list, 0, 0), keep));
            raw
        };
        let waiting = given(true);
        let handed = fresh_list().unwrap();
        assert_eq!(handed.list.as_raw() as usize, waiting);
        handed.close();
        drop(handed);
        let (a, b, _freed) = (given(true), given(true), given(false));
        let now = crate::host::now_ms();
        assert!(settle_pool(now) >= 2);
        let pooled: Vec<usize> = IDLE.lock().unwrap().0.iter().map(|Idle(l, _, _)| l.list.as_raw() as usize).collect();
        assert!(pooled.contains(&a) && pooled.contains(&b), "kept");
        assert!(WEIGHT.load(Relaxed) >= 2, "each weighs its reset at least");
        let taken = fresh_list().unwrap();
        assert!([a, b].contains(&(taken.list.as_raw() as usize)));
        taken.close();
        drop(taken);
        if !crate::memprofile::large() {
            settle_pool(now + idle_ms());
            assert!(!IDLE.lock().unwrap().0.iter().any(|Idle(l, _, _)| [a, b].contains(&(l.list.as_raw() as usize))));
        }
    }

    /// On the card: a list closed ahead by the pool's thread
    /// (`VICTORY_CLOSED_AHEAD`) is given back closed, as `detach` closed one
    /// on the spot before, and the title's next reset reopens it for
    /// recording; what the pool counted for it goes when it is taken.
    #[cfg(windows)]
    #[test]
    fn a_list_closed_ahead_is_given_closed_and_reset_like_one_closed_on_the_spot() {
        let _pool = pool_held();
        use windows::core::Interface;
        let Some(host) = crate::host::host() else { return };
        // An idle list of the pool's: reset, open, nothing recorded.
        let list = host.new_list().unwrap();
        let raw = list.list.as_raw() as usize;
        // Counted in the pool's weight, as `settle_pool` counts what it keeps.
        WEIGHT.fetch_add(list.recorded_peak(), std::sync::atomic::Ordering::Relaxed);
        let weight = WEIGHT.load(std::sync::atomic::Ordering::Relaxed);
        close_ahead(Idle(list, 0, 0));
        // (Other tests may take lists closed ahead too: it is ours we look for.)
        let mut taken = Vec::new();
        let mut ours = None;
        while let Some(list) = take_closed() {
            if list.list.as_raw() as usize == raw {
                ours = Some(list);
                break;
            }
            taken.push(list);
        }
        let ours = ours.expect("given back");
        // What was counted for it went when it was taken.
        assert!(WEIGHT.load(std::sync::atomic::Ordering::Relaxed) < weight || weight == 0);
        drop(taken);
        // Closed: a reset (the title's next call) succeeds, and it records
        // and closes again.
        // (A list that does not reset or close ends the process: `fail`.)
        ours.reset();
        ours.close();
    }

    /// A list of ours parked past the thin recorder's bound gives its host
    /// list to the pool, which reopens it for the next list.
    #[cfg(windows)]
    #[test]
    fn a_list_parked_past_the_bound_gives_its_host_list_to_the_pool() {
        let _pool = pool_held();
        use windows::core::Interface;
        if crate::host::host().is_none() {
            return;
        }
        let back: This = Box::into_raw(boxed(0, std::ptr::null(), false)).cast_const().cast();
        assert_eq!(close(back), S_OK);
        let raw = host_list(back).unwrap().list.as_raw() as usize;
        park_host(back);
        settle_pool(crate::host::now_ms());
        let pooled = IDLE.lock().unwrap().0.iter().any(|Idle(l, _, _)| l.list.as_raw() as usize == raw);
        let waiting = TO_REOPEN.lock().unwrap().iter().any(|(Idle(l, _, _), _)| l.list.as_raw() as usize == raw);
        assert!(pooled || waiting || crate::memprofile::large(), "in the pool");
    }
}
