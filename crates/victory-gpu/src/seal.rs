//! Sealed copies (`VICTORY_SEAL_COLD=1`; off by default): a host copy of
//! title memory that nothing wrote for a while costs nothing per frame.
//!
//! A console title writes memory the card also sees and tells nobody, so for
//! every copy a draw reads the layer asks each frame whether its memory was
//! written (`crate::watch`): the kernel is asked about the range, the journal
//! is looked at, and nearly every answer is "no" (of 7,000-8,600 refreshes a
//! frame 6,000-7,300 copied nothing, run install6-s-2). A PC renderer would
//! have said once that the buffer is static.
//!
//! Here a copy whose refreshes found nothing written for
//! `VICTORY_SEAL_AFTER` frames (30 unless given) is sealed: the 4 KiB pages
//! of what is refreshed of it are made read-only once, and from then on a
//! refresh of it is answered by one flag: no asking, no lock, no visit. The
//! first write to one of its pages faults into the handler of `crate::watch`,
//! which takes the seal off every copy that holds the page, gives the pages
//! back their write access and lets the write happen; the write watch sees it
//! like any other, and the copy is refreshed as before.
//!
//! Why this is the guards' way and not the heaps': a fault costs tens of
//! microseconds where a written page costs the write watch one or two, and
//! the title writes thousands of pages of its heaps a frame. So only what has
//! shown itself cold is sealed, and a copy whose seal a write breaks waits
//! twice as long for the next ([`Flag::breaks`]).
//!
//! How a seal is made ([`Seal::try_seal`]), and why no write is lost:
//! 1. Under the guards' lock (no file read of the title's into the range is
//!    under way, and none begins: `crate::watch::sealing`) the pages are
//!    noted ([`PAGES`], [`SEALS`]) and then made read-only. From here on a
//!    write faults, and the fault finds the note.
//! 2. The kernel is asked about the range by an asking of this copy's own,
//!    whatever a submission's asking holds, and what it finds written is
//!    taken (`Shadow::take_asked_now`). Every write from before step 1 is in
//!    that answer; none can have come since without a fault.
//! 3. If the note is still there (no fault took it meanwhile), the flag is
//!    set.
//!
//! What is sealed: copies of memory under the write watch only (the title's
//! own reservations: private, committed, read-write pages, which is checked),
//! with no shader writes waiting to be landed, of at most
//! `VICTORY_SEAL_MOST_MB` (64) refreshed megabytes; at most
//! `VICTORY_SEAL_PER_FRAME` (128) new seals a frame. View memory has its
//! guards and is left to them. `VICTORY_SEAL_WINDOWS=0` leaves windows
//! outside buffers alone.
//!
//! What takes a seal off besides a write of the title's: a write of our own
//! into the memory (landings, the title's buffer copies: `crate::watch`'s
//! `writing`, ahead of the write, and the fault if that was not told), a file
//! read of the title's into it (`kernel_writing`: the kernel does not fault
//! into our handler, its write would fail), the memory being freed, allocated
//! or mapped anew, a refresh of more of the copy than is sealed, and the copy
//! going. Shaders declared to write a sealed copy change nothing by that:
//! what they wrote is landed in its memory by a write of ours, which takes
//! the seal off if anything was.
//!
//! What a wrong seal does. A seal on memory that is written after all costs
//! one fault and one change of protection for each time it is broken, and
//! nothing else: the write is never lost, because it cannot happen without
//! the fault. What cannot fault is the kernel writing for the title into a
//! sealed page by a call the runtime does not announce (the announced ones
//! are `ReadFile`, `fread` and DirectStorage's reads): that call fails with
//! "no access" where it would have succeeded. And a seal whose pages are
//! writable again with nobody telling (a protection changed by other code,
//! memory given up and committed again without the runtime's calls) would
//! leave its copy stale; [`frame`] looks at a few seals each frame and takes
//! off, loudly, any whose pages are not read-only.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicPtr, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_READONLY, PAGE_READWRITE, VirtualProtect, VirtualQuery,
};

/// The kernel's page, the unit of a protection.
const KP: usize = 4096;

/// What the switches say.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Settings {
    pub(crate) on: bool,
    /// Frames without a write before a copy is sealed.
    pub(crate) after: u64,
    /// The most refreshed bytes of a copy that are sealed.
    pub(crate) most: usize,
    /// New seals a frame, at most.
    pub(crate) per_frame: u32,
    /// Whether windows outside buffers are sealed too.
    pub(crate) windows: bool,
}

fn settings() -> Settings {
    #[cfg(test)]
    if let Some(s) = TEST.get() {
        return s;
    }
    static SET: OnceLock<Settings> = OnceLock::new();
    *SET.get_or_init(|| {
        let number = |name: &str, or: u64| std::env::var(name).ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(or);
        let s = Settings {
            on: std::env::var_os("VICTORY_SEAL_COLD").is_some_and(|v| v == "1"),
            after: number("VICTORY_SEAL_AFTER", 30).max(1),
            most: (number("VICTORY_SEAL_MOST_MB", 64) as usize).saturating_mul(1 << 20),
            per_frame: number("VICTORY_SEAL_PER_FRAME", 128) as u32,
            windows: std::env::var_os("VICTORY_SEAL_WINDOWS").is_none_or(|v| v != "0"),
        };
        #[cfg(feature = "diagnostics")]
        let changing = crate::ab::bit("VICTORY_SEAL_COLD").is_some();
        #[cfg(not(feature = "diagnostics"))]
        let changing = false;
        if s.on || changing {
            tracing::warn!(
                after = s.after,
                most_mb = s.most >> 20,
                per_frame = s.per_frame,
                windows = s.windows,
                "sealed copies (VICTORY_SEAL_COLD): a host copy nothing wrote for `after` frames has its pages made read-only, and is not asked about again until a write faults"
            );
        }
        s
    })
}

#[cfg(test)]
thread_local! {
    /// The settings of this thread's test.
    static TEST: std::cell::Cell<Option<Settings>> = const { std::cell::Cell::new(None) };
    /// The frame of this thread's test (other tests count the real one on).
    static TEST_FRAME: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The frame a copy's quiet time is counted in.
fn frame_now() -> u64 {
    #[cfg(test)]
    if TEST.get().is_some() {
        return TEST_FRAME.get();
    }
    crate::frame::current()
}

/// Whether cold copies are sealed. A run may change it while the title runs
/// (`VICTORY_AB`, diagnostics): off, no copy is sealed and no refresh is
/// answered by a seal; the seals there are stay, and are taken off by a
/// write like any (their copies hold what title memory holds either way).
#[inline]
pub(crate) fn on() -> bool {
    #[cfg(feature = "diagnostics")]
    {
        static BIT: OnceLock<Option<u32>> = OnceLock::new();
        if let Some(bit) = *BIT.get_or_init(|| crate::ab::bit("VICTORY_SEAL_COLD")) {
            return crate::ab::on(bit);
        }
    }
    settings().on
}

/// A bit per 4 KiB page of the address space (128 TiB, what a process has):
/// set while a seal holds the page. In three levels, the lower two made when
/// first needed and never let go: 4 KiB here, 8 KiB for each 256 GiB of
/// addresses that hold a sealed page, and 8 KiB for each 256 MiB of them.
/// Set and cleared under [`SEALS`]' lock; read by the fault handler without
/// it.
pub(crate) struct Pages([AtomicPtr<Pieces>; Pages::GROUPS]);

/// The bits of 256 MiB.
type Piece = [AtomicU64; Pages::WORDS];
/// The pieces of 256 GiB.
type Pieces = [AtomicPtr<Piece>; Pages::PIECES];

/// What is at `place`, made by `make` if nothing is yet.
fn made_at<T>(place: &AtomicPtr<T>, make: impl FnOnce() -> Box<T>) -> &T {
    let mut there = place.load(Acquire);
    if there.is_null() {
        let new = Box::into_raw(make());
        there = match place.compare_exchange(std::ptr::null_mut(), new, AcqRel, Acquire) {
            Ok(_) => new,
            Err(other) => {
                // SAFETY: made just now, and another thread's is there.
                drop(unsafe { Box::from_raw(new) });
                other
            }
        };
    }
    // SAFETY: made by this function, here or on another thread, and never
    // freed.
    unsafe { &*there }
}

impl Pages {
    const WORDS: usize = 1 << 10;
    const PIECES: usize = 1 << 10;
    const GROUPS: usize = 1 << 9;
    /// Pages past this are not sealed (there are none).
    pub(crate) const LIMIT: usize = Pages::GROUPS * Pages::PIECES * Pages::WORDS * 64;

    pub(crate) const fn new() -> Pages {
        Pages([const { AtomicPtr::new(std::ptr::null_mut()) }; Pages::GROUPS])
    }

    /// The pieces that hold word `word`, if they were made.
    fn pieces(&self, word: usize) -> Option<&Pieces> {
        let pieces = self.0.get(word / Pages::WORDS / Pages::PIECES)?.load(Acquire);
        // SAFETY: null, or made by `made_at`, which is never freed.
        unsafe { pieces.as_ref() }
    }

    fn piece(&self, word: usize) -> Option<&Piece> {
        let piece = self.pieces(word)?[word / Pages::WORDS % Pages::PIECES].load(Acquire);
        // SAFETY: as above.
        unsafe { piece.as_ref() }
    }

    fn made(&self, word: usize) -> Option<&Piece> {
        let pieces = made_at(self.0.get(word / Pages::WORDS / Pages::PIECES)?, || {
            Box::new([const { AtomicPtr::new(std::ptr::null_mut()) }; Pages::PIECES])
        });
        Some(made_at(&pieces[word / Pages::WORDS % Pages::PIECES], || Box::new([const { AtomicU64::new(0) }; Pages::WORDS])))
    }

    #[inline]
    pub(crate) fn get(&self, page: usize) -> bool {
        self.piece(page / 64).is_some_and(|piece| piece[page / 64 % Pages::WORDS].load(SeqCst) >> (page % 64) & 1 != 0)
    }

    /// Whether it was set, and is no more.
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    pub(crate) fn take(&self, page: usize) -> bool {
        let bit = 1u64 << (page % 64);
        self.piece(page / 64).is_some_and(|piece| piece[page / 64 % Pages::WORDS].fetch_and(!bit, SeqCst) & bit != 0)
    }

    /// The bits of `[first, last)` in the 64 pages from `word * 64` on.
    fn mask(word: usize, first: usize, last: usize) -> u64 {
        let low = first.saturating_sub(word * 64).min(64);
        let high = last.saturating_sub(word * 64).min(64);
        if low >= high { 0 } else { (u64::MAX >> (64 - (high - low))) << low }
    }

    pub(crate) fn set(&self, first: usize, last: usize) {
        for word in first / 64..last.div_ceil(64) {
            if let Some(piece) = self.made(word) {
                piece[word % Pages::WORDS].fetch_or(Pages::mask(word, first, last), SeqCst);
            }
        }
    }

    pub(crate) fn clear(&self, first: usize, last: usize) {
        for word in first / 64..last.div_ceil(64) {
            if let Some(piece) = self.piece(word) {
                piece[word % Pages::WORDS].fetch_and(!Pages::mask(word, first, last), SeqCst);
            }
        }
    }

    /// Whether a bit of `[first, last)` is set.
    pub(crate) fn any(&self, first: usize, last: usize) -> bool {
        let mut word = first / 64;
        while word < last.div_ceil(64) {
            match self.piece(word) {
                Some(piece) => {
                    if piece[word % Pages::WORDS].load(SeqCst) & Pages::mask(word, first, last) != 0 {
                        return true;
                    }
                    word += 1;
                }
                // None of the piece's, or of all the pieces of its group.
                None if self.pieces(word).is_some() => word = (word / Pages::WORDS + 1) * Pages::WORDS,
                None => word = (word / (Pages::WORDS * Pages::PIECES) + 1) * Pages::WORDS * Pages::PIECES,
            }
        }
        false
    }

    /// Whether every bit of `[first, last)` is set (not so of none).
    fn all(&self, first: usize, last: usize) -> bool {
        (first / 64..last.div_ceil(64)).all(|word| {
            let mask = Pages::mask(word, first, last);
            self.piece(word).is_some_and(|piece| piece[word % Pages::WORDS].load(SeqCst) & mask == mask)
        }) && first < last
    }
}

static PAGES: Pages = Pages::new();

const OPEN: u8 = 0;
const SEALED: u8 = 1;
/// Being sealed ([`Seal::try_seal`]): its pages are read-only, the flag is
/// not set yet.
const SEALING: u8 = 2;

/// What a copy and the note of its seal share.
#[derive(Default)]
pub(crate) struct Flag {
    state: AtomicU8,
    /// What is sealed of the copy, title addresses: set before the state, and
    /// as they are while it is not open.
    lo: AtomicUsize,
    hi: AtomicUsize,
    /// How often a write broke its seal, and the frame the last one did.
    breaks: AtomicU32,
    opened: AtomicU64,
    /// Its pages were found writable with nobody telling ([`frame`]): the
    /// copy is taken anew, all of it.
    retake: std::sync::atomic::AtomicBool,
}

/// A copy's side of its seal.
pub(crate) struct Seal {
    flag: OnceLock<Arc<Flag>>,
    /// The frame from which on no refresh found anything written.
    since: AtomicU64,
    /// The hull of what was refreshed, title addresses.
    lo: AtomicUsize,
    hi: AtomicUsize,
    /// Not tried again before this frame.
    wait: AtomicU64,
}

impl Default for Seal {
    fn default() -> Seal {
        Seal { flag: OnceLock::new(), since: AtomicU64::new(0), lo: AtomicUsize::new(usize::MAX), hi: AtomicUsize::new(0), wait: AtomicU64::new(0) }
    }
}

/// The note of a seal: the pages it holds and whose it is.
struct Entry {
    first: usize,
    last: usize,
    id: u64,
    flag: Arc<Flag>,
}

/// Seals of more pages than this are kept apart: the others are found by
/// their first page within that many pages below a page asked about.
const BIG: usize = (1 << 20) / KP;

struct Seals {
    /// By first page and the copy's number: those of up to [`BIG`] pages.
    small: BTreeMap<(usize, u64), Entry>,
    big: Vec<Entry>,
    /// Where [`frame`]'s look goes on.
    looked: (usize, u64),
}

impl Seals {
    fn insert(&mut self, entry: Entry) {
        if entry.last - entry.first > BIG {
            self.big.push(entry);
        } else {
            self.small.insert((entry.first, entry.id), entry);
        }
    }

    fn take(&mut self, first: usize, id: u64) -> Option<Entry> {
        self.small.remove(&(first, id)).or_else(|| {
            let i = self.big.iter().position(|e| e.id == id && e.first == first)?;
            Some(self.big.swap_remove(i))
        })
    }

    fn holds(&self, first: usize, id: u64) -> bool {
        self.small.contains_key(&(first, id)) || self.big.iter().any(|e| e.id == id && e.first == first)
    }

    /// Those that hold a page of `[first, last)`.
    fn over(&self, first: usize, last: usize) -> impl Iterator<Item = &Entry> {
        self.small
            .range((first.saturating_sub(BIG), 0)..(last, 0))
            .map(|(_, e)| e)
            .chain(&self.big)
            .filter(move |e| e.first < last && e.last > first)
    }

    /// The runs of `[first, last)` that no seal holds.
    fn free(&self, first: usize, last: usize) -> Vec<(usize, usize)> {
        let mut held: Vec<(usize, usize)> = self.over(first, last).map(|e| (e.first, e.last)).collect();
        held.sort_unstable();
        let mut runs = Vec::new();
        let mut at = first;
        for (a, b) in held {
            if a > at {
                runs.push((at, a.min(last)));
            }
            at = at.max(b);
            if at >= last {
                break;
            }
        }
        if at < last {
            runs.push((at, last));
        }
        runs
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.small.len() + self.big.len()
    }
}

static SEALS: Mutex<Seals> = Mutex::new(Seals { small: BTreeMap::new(), big: Vec::new(), looked: (0, 0) });

fn seals() -> MutexGuard<'static, Seals> {
    SEALS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Why a seal was taken off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// A write of the title's (or of code that did not tell) faulted.
    Write = 0,
    /// A write of ours, or of the kernel's for the title, was announced.
    Ours = 1,
    /// The memory was freed, allocated or mapped anew.
    Memory = 2,
    /// The copy went.
    Gone = 3,
    /// More of the copy was refreshed than was sealed.
    Outside = 4,
    /// Its pages were not read-only any more ([`frame`]).
    Audit = 5,
    /// The memory turned out not to be under the write watch.
    Unwatched = 6,
}

/// Why a copy was not sealed when it was due.
#[derive(Clone, Copy, Debug)]
enum Refused {
    /// Too much of it is refreshed, or it lies too high.
    Size = 0,
    /// Not under the write watch, written by shaders, in place, a window
    /// while windows are left alone.
    Kind = 1,
    /// Its pages are not private committed read-write memory, a file read
    /// goes into them, or they are guarded.
    Memory = 2,
    /// A write came while it was being sealed.
    Written = 3,
}

/// Seals there are, and the bytes they hold.
static NOW: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Since the last line: seals made and their bytes; refreshes a seal
/// answered; of those looked at byte for byte (`VICTORY_SEAL_VERIFY`), those
/// looked at and those that differed; nanoseconds making seals; refreshes of
/// memory in place left out; copies that did not hold title memory's bytes
/// when their seal was made (`VICTORY_SEAL_VERIFY`).
static MADE: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
/// Since the last line: seals taken off, by [`Why`].
static OPENED: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
/// Since the last line: copies not sealed when due, by [`Refused`].
static REFUSED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Since the last line: the instructions whose writes broke a seal, and the
/// address written (diagnostics; the first thousand).
#[cfg(feature = "diagnostics")]
static SITES: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

/// The region at `at`.
fn query(at: usize) -> Option<MEMORY_BASIC_INFORMATION> {
    // SAFETY: plain data the query fills in.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out pointer of the right size.
    (unsafe { VirtualQuery(at as *const _, &mut info, size_of_val(&info)) } != 0).then_some(info)
}

/// A protection without the guard flag of the read diagnostic
/// (`crate::readsites`), which is not ours to judge by.
fn plain(protect: u32) -> u32 {
    protect & !PAGE_GUARD
}

/// Makes pages `[first, last)` read-only, with their bits set ahead of that,
/// if all of them are committed private memory that is read-write, or
/// read-only by another seal. The caller holds [`SEALS`]' lock. Whether it
/// did; if not, everything is as it was.
fn protect(first: usize, last: usize) -> bool {
    let (mut at, end) = (first * KP, last * KP);
    // What is read-write now.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    while at < end {
        let Some(info) = query(at) else {
            return false;
        };
        let to = (info.BaseAddress as usize).saturating_add(info.RegionSize).min(end);
        if info.State != MEM_COMMIT || info.Type != MEM_PRIVATE || to <= at {
            return false;
        }
        match plain(info.Protect) {
            PAGE_READWRITE if info.Protect & PAGE_GUARD == 0 => runs.push((at, to)),
            PAGE_READONLY if PAGES.all(at / KP, to / KP) => {}
            _ => return false,
        }
        at = to;
    }
    for &(a, b) in &runs {
        PAGES.set(a / KP, b / KP);
    }
    for (i, &(a, b)) in runs.iter().enumerate() {
        let mut old = 0;
        // SAFETY: committed private memory of the title's; only its
        // protection changes, and a write to it faults into the handler of
        // `crate::watch`, which finds the bits set above.
        if unsafe { VirtualProtect(a as *const _, b - a, PAGE_READONLY, &mut old) } == 0 {
            for &(a, b) in &runs[..i] {
                // SAFETY: as it was.
                unsafe { VirtualProtect(a as *const _, b - a, PAGE_READWRITE, &mut old) };
            }
            for &(a, b) in &runs {
                PAGES.clear(a / KP, b / KP);
            }
            return false;
        }
    }
    true
}

/// Gives pages `[first, last)` their write access back, where they are
/// read-only; what is something else by now (freed, another memory's) is left
/// as it is.
fn unprotect(first: usize, last: usize) {
    let mut old = 0;
    // SAFETY: pages a seal made read-only; only their protection changes.
    if unsafe { VirtualProtect((first * KP) as *const _, (last - first) * KP, PAGE_READWRITE, &mut old) } != 0 {
        if !matches!(plain(old), PAGE_READONLY | PAGE_READWRITE) {
            // Not what a seal left there: as it was.
            // SAFETY: as above.
            unsafe { VirtualProtect((first * KP) as *const _, (last - first) * KP, old, &mut old) };
        }
        return;
    }
    // Not one region any more: each on its own.
    let (mut at, end) = (first * KP, last * KP);
    while at < end {
        let Some(info) = query(at) else {
            return;
        };
        let to = (info.BaseAddress as usize).saturating_add(info.RegionSize).min(end).max(at + KP);
        if info.State == MEM_COMMIT && plain(info.Protect) == PAGE_READONLY {
            // SAFETY: as above, one region.
            unsafe { VirtualProtect(at as *const _, to - at, PAGE_READWRITE, &mut old) };
        }
        at = to;
    }
}

/// Whether pages `[first, last)` are all committed and read-only.
fn read_only(first: usize, last: usize) -> bool {
    let (mut at, end) = (first * KP, last * KP);
    while at < end {
        let Some(info) = query(at) else {
            return false;
        };
        if info.State != MEM_COMMIT || plain(info.Protect) != PAGE_READONLY {
            return false;
        }
        at = (info.BaseAddress as usize).saturating_add(info.RegionSize).max(at + KP);
    }
    true
}

/// Takes the seals `keys` (first page, copy) off: their flags first, then
/// the bits and the write access of the pages no other seal holds. The lock
/// is held.
fn open(seals: &mut Seals, keys: &[(usize, u64)], why: Why) -> usize {
    let frame = frame_now();
    let gone: Vec<Entry> = keys.iter().filter_map(|&(first, id)| seals.take(first, id)).collect();
    // Every flag before the first page can be written.
    for entry in &gone {
        entry.flag.state.store(OPEN, SeqCst);
        entry.flag.opened.store(frame, Relaxed);
        match why {
            Why::Write | Why::Ours => {
                entry.flag.breaks.fetch_add(1, Relaxed);
            }
            Why::Audit => entry.flag.retake.store(true, Release),
            _ => {}
        }
        NOW[0].fetch_sub(1, Relaxed);
        NOW[1].fetch_sub(((entry.last - entry.first) * KP) as u64, Relaxed);
    }
    // The write access first, the bits after: a thread that faulted on one
    // of these pages meanwhile finds its bit and waits for the lock (then the
    // page is writable), or finds none and the page writable. With the bit
    // gone first it found neither a seal nor a writable page, and its fault
    // was nobody's (run writes-changes-1, in `crate::writers`' twin of this).
    for entry in &gone {
        for (a, b) in seals.free(entry.first, entry.last) {
            unprotect(a, b);
            PAGES.clear(a, b);
        }
    }
    OPENED[why as usize].fetch_add(gone.len() as u64, Relaxed);
    crate::portline::add(crate::portline::Fig::SealsOpened, gone.len() as u64);
    gone.len()
}

/// From the exception handler of `crate::watch`, for a write that faulted at
/// `at`: whether a seal held the page. It is taken off every copy that holds
/// the page, and the caller lets the instruction run again.
pub(crate) fn fault(at: usize, instruction: usize) -> bool {
    let page = at / KP;
    if !PAGES.get(page) {
        return false;
    }
    let mut seals = seals();
    let keys: Vec<(usize, u64)> = seals.over(page, page + 1).map(|e| (e.first, e.id)).collect();
    if keys.is_empty() {
        // Another thread's write took the seal off since this one faulted.
        if PAGES.get(page) {
            // (A bit with no note: never, but then the page is given back.)
            unprotect(page, page + 1);
            PAGES.clear(page, page + 1);
        }
        return true;
    }
    open(&mut seals, &keys, Why::Write);
    drop(seals);
    let _ = instruction;
    #[cfg(feature = "diagnostics")]
    {
        let mut sites = SITES.lock().unwrap_or_else(|e| e.into_inner());
        if sites.len() < 1024 {
            sites.push((instruction, at));
        }
    }
    true
}

/// Takes the seals off whatever holds a page of `[at, at + len)`.
fn open_range(at: usize, len: usize, why: Why) {
    #[cfg(feature = "diagnostics")]
    crate::writers::opening(at, len);
    if NOW[0].load(Relaxed) == 0 {
        return;
    }
    let (first, last) = (at / KP, at.saturating_add(len).div_ceil(KP).min(Pages::LIMIT));
    if first >= last || !PAGES.any(first, last) {
        return;
    }
    let mut seals = seals();
    let keys: Vec<(usize, u64)> = seals.over(first, last).map(|e| (e.first, e.id)).collect();
    open(&mut seals, &keys, why);
}

/// A write into title memory `[at, at + len)` that does not fault into the
/// handler, or need not, is about to come (ours, or the kernel's for the
/// title: `crate::watch::writing`, `kernel_writing`).
pub(crate) fn writing(at: usize, len: usize) {
    // Nor is a buffer there answered by its class (`crate::port_classes`).
    crate::port_classes::writing(at, len);
    open_range(at, len, Why::Ours);
}

/// Title memory `[at, at + len)` is freed, allocated or mapped anew; with no
/// length, the whole allocation at `at` is freed.
pub(crate) fn forget(at: usize, len: usize) {
    #[cfg(feature = "diagnostics")]
    let watched = crate::writers::active();
    #[cfg(not(feature = "diagnostics"))]
    let watched = false;
    // (The buffers there are forgotten too: `crate::port_classes`.)
    let classed = crate::port_classes::any();
    if NOW[0].load(Relaxed) == 0 && !watched && !classed {
        return;
    }
    let len = if len != 0 {
        len
    } else {
        // The allocation's regions, one after the other.
        let mut end = at;
        while let Some(info) = query(end) {
            if info.AllocationBase as usize != at || info.RegionSize == 0 {
                break;
            }
            end = (info.BaseAddress as usize).saturating_add(info.RegionSize);
        }
        end - at
    };
    if classed {
        crate::port_classes::forget(at, len);
    }
    open_range(at, len, Why::Memory);
}

/// Whether another seal may be made in `frame`.
fn budget(frame: u64, most: u32) -> bool {
    static FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
    static USED: AtomicU32 = AtomicU32::new(0);
    if FRAME.swap(frame, Relaxed) != frame {
        USED.store(0, Relaxed);
    }
    USED.fetch_add(1, Relaxed) < most
}

impl Seal {
    /// Whether the copy is sealed and the seal holds `[from, to)` (title
    /// addresses inside the copy): nothing of it was written since the copy
    /// took it.
    #[inline]
    pub(crate) fn holds(&self, from: usize, to: usize) -> bool {
        match self.flag.get() {
            Some(flag) => flag.state.load(Acquire) == SEALED && flag.lo.load(Relaxed) <= from && to <= flag.hi.load(Relaxed) && on(),
            None => false,
        }
    }

    /// Whether the copy is sealed, or being sealed.
    fn closed(&self) -> bool {
        self.flag.get().is_some_and(|flag| flag.state.load(Acquire) != OPEN)
    }

    /// Whether the copy is to be taken anew, all of it (asked once).
    pub(crate) fn retake(&self) -> bool {
        self.flag.get().is_some_and(|flag| flag.retake.load(Relaxed) && flag.retake.swap(false, AcqRel))
    }

    /// Takes the copy's seal off, if it has one.
    pub(crate) fn open(&self, id: u64, why: Why) {
        let Some(flag) = self.flag.get() else {
            return;
        };
        if flag.state.load(Acquire) == OPEN {
            return;
        }
        let mut seals = seals();
        // (Read under the lock: nothing changes what a closed seal holds.)
        if flag.state.load(Acquire) != OPEN {
            open(&mut seals, &[(flag.lo.load(Relaxed) / KP, id)], why);
        }
    }

    /// A refresh of `[from, to)` of `copy` (inside it, not sealed) found
    /// `copied` bytes to take. Seals the copy if it has been quiet for long
    /// enough.
    pub(crate) fn refreshed(&self, copy: &crate::shadow::Shadow, from: usize, to: usize, copied: usize) {
        let s = settings();
        if !on() || from >= to {
            return;
        }
        let frame = frame_now();
        let grew = (self.lo.fetch_min(from, Relaxed) > from) | (self.hi.fetch_max(to, Relaxed) < to);
        if copied != 0 || grew {
            self.since.store(frame, Relaxed);
        }
        if self.closed() {
            // A refresh the seal did not answer: of more than it holds.
            if grew || !self.holds(from, to) {
                self.open(copy.id(), Why::Outside);
            }
            return;
        }
        if copied != 0 || grew {
            return;
        }
        let (breaks, opened) = self.flag.get().map_or((0, 0), |flag| (flag.breaks.load(Relaxed), flag.opened.load(Relaxed)));
        // Twice as long after each write that broke its seal.
        let need = s.after.saturating_mul(1 << breaks.min(8));
        if frame < self.since.load(Relaxed).max(opened).saturating_add(need) || frame < self.wait.load(Relaxed) {
            return;
        }
        self.try_seal(copy, frame, s);
    }

    /// Seals `copy`, as the head of this file says.
    fn try_seal(&self, copy: &crate::shadow::Shadow, frame: u64, s: Settings) {
        let (lo, hi) = (self.lo.load(Relaxed), self.hi.load(Relaxed));
        let (first, last) = (lo / KP, hi.div_ceil(KP));
        let refuse = |why: Refused| {
            self.wait.store(frame.saturating_add(s.after.saturating_mul(4)), Relaxed);
            REFUSED[why as usize].fetch_add(1, Relaxed);
        };
        if lo >= hi || last > Pages::LIMIT || hi - lo > s.most {
            return refuse(Refused::Size);
        }
        if !copy.sealable(s.windows) {
            return refuse(Refused::Kind);
        }
        if !budget(frame, s.per_frame) {
            return;
        }
        let began = std::time::Instant::now();
        let flag = self.flag.get_or_init(Default::default).clone();
        if flag.state.compare_exchange(OPEN, SEALING, AcqRel, Acquire).is_err() {
            return;
        }
        flag.lo.store(lo, Relaxed);
        flag.hi.store(hi, Relaxed);
        let id = copy.id();
        // 1. Read-only, with the note of it, and no file read into it.
        let noted = crate::watch::sealing(first * KP, last * KP, || {
            let mut seals = seals();
            if !protect(first, last) {
                return false;
            }
            seals.insert(Entry { first, last, id, flag: flag.clone() });
            NOW[0].fetch_add(1, Relaxed);
            NOW[1].fetch_add(((last - first) * KP) as u64, Relaxed);
            true
        });
        if !noted {
            let _ = flag.state.compare_exchange(SEALING, OPEN, AcqRel, Acquire);
            return refuse(Refused::Memory);
        }
        // 2. What was written before that.
        let taken = {
            let _caller = crate::askcensus::by(crate::askcensus::Caller::Seal);
            copy.take_asked_now(lo, hi)
        };
        // 3. The flag, if no write took the note meanwhile.
        let mut seals = seals();
        if taken.is_none() {
            open(&mut seals, &[(first, id)], Why::Unwatched);
            drop(seals);
            return refuse(Refused::Kind);
        }
        if seals.holds(first, id) && flag.state.compare_exchange(SEALING, SEALED, AcqRel, Acquire).is_ok() {
            MADE[0].fetch_add(1, Relaxed);
            MADE[1].fetch_add((hi - lo) as u64, Relaxed);
            crate::portline::add(crate::portline::Fig::SealsMade, 1);
            crate::portline::add(crate::portline::Fig::SealBytes, (hi - lo) as u64);
            MADE[5].fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
            drop(seals);
            // Diagnostics: what the copy holds now is what title memory holds,
            // or the copy was stale before its seal (what the watch missed
            // earlier is not the seal's, and is told apart here).
            #[cfg(feature = "diagnostics")]
            if verify_every() != 0 {
                let differing = copy.count_differing(lo, hi);
                if differing != 0 && self.holds(lo, hi) {
                    let n = MADE[7].fetch_add(1, Relaxed) + 1;
                    if n <= 16 || n.is_power_of_two() {
                        let (start, len) = copy.span();
                        tracing::warn!(
                            n,
                            copy_start = format_args!("{start:#x}"),
                            copy_bytes = len,
                            sealed = format_args!("{lo:#x}..{hi:#x}"),
                            differing,
                            "a copy did not hold what title memory holds when it was sealed (VICTORY_SEAL_VERIFY): stale before its seal, by a write the watch never told of"
                        );
                    }
                }
            }
        } else {
            drop(seals);
            self.since.store(frame, Relaxed);
            REFUSED[Refused::Written as usize].fetch_add(1, Relaxed);
        }
    }
}

/// Diagnostics (the refreshes' census): whether `seal` is closed (sealed
/// or being sealed), the hull of what is refreshed of its copy, and the
/// most a seal holds and whether windows are sealed.
#[cfg(feature = "diagnostics")]
pub(crate) fn census_of(seal: &Seal) -> (bool, usize, usize, bool) {
    let s = settings();
    (seal.closed(), seal.hi.load(Relaxed).saturating_sub(seal.lo.load(Relaxed)), s.most, s.windows)
}

/// A refresh was answered by a seal (for the line).
#[inline]
pub(crate) fn answered() {
    #[cfg(feature = "diagnostics")]
    MADE[2].fetch_add(1, Relaxed);
    crate::portline::add(crate::portline::Fig::SealAnswers, 1);
}

/// A refresh of title memory in place was left out (for the line).
#[inline]
pub(crate) fn in_place() {
    #[cfg(feature = "diagnostics")]
    MADE[6].fetch_add(1, Relaxed);
}

/// Diagnostics (`VICTORY_SEAL_VERIFY=<n>`; off unless given): every `n`th
/// refresh a seal answers is looked at byte for byte. Whether this one is.
#[cfg(feature = "diagnostics")]
pub(crate) fn verify_now() -> bool {
    static N: AtomicU64 = AtomicU64::new(0);
    let every = verify_every();
    every != 0 && N.fetch_add(1, Relaxed).is_multiple_of(every)
}

/// `VICTORY_SEAL_VERIFY`'s number (0: off).
#[cfg(feature = "diagnostics")]
fn verify_every() -> u64 {
    static EVERY: OnceLock<u64> = OnceLock::new();
    *EVERY.get_or_init(|| std::env::var("VICTORY_SEAL_VERIFY").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

/// Diagnostics: a refresh a seal answered was looked at byte for byte, and
/// `differing` bytes of title memory `[from, to)` were not what the copy
/// holds.
#[cfg(feature = "diagnostics")]
pub(crate) fn verified(copy: &crate::shadow::Shadow, from: usize, to: usize, differing: u64) {
    MADE[3].fetch_add(1, Relaxed);
    if differing == 0 {
        return;
    }
    let n = MADE[4].fetch_add(1, Relaxed) + 1;
    static SAID: AtomicU64 = AtomicU64::new(0);
    let said = SAID.fetch_add(1, Relaxed) + 1;
    if said <= 32 || said.is_power_of_two() {
        let (start, len) = copy.span();
        tracing::warn!(
            n,
            copy_start = format_args!("{start:#x}"),
            copy_bytes = len,
            refreshed = format_args!("{from:#x}..{to:#x}"),
            differing,
            "a sealed copy does not hold what title memory holds (VICTORY_SEAL_VERIFY): its memory was written without a fault"
        );
    }
}

/// Once a frame: a few seals are looked at, and any whose pages are not
/// read-only any more is taken off and said (its copy is taken anew).
pub(crate) fn frame() {
    const A_FRAME: usize = 8;
    if NOW[0].load(Relaxed) == 0 {
        return;
    }
    let mut seals = seals();
    let from = seals.looked;
    let mut looked: Vec<(usize, usize, u64)> =
        seals.small.range((std::ops::Bound::Excluded(from), std::ops::Bound::Unbounded)).take(A_FRAME).map(|(k, e)| (k.0, e.last, k.1)).collect();
    seals.looked = looked.last().map_or((0, 0), |l| (l.0, l.2));
    if looked.len() < A_FRAME {
        // The round is over: the big ones, and from the start again.
        seals.looked = (0, 0);
        looked.extend(seals.big.iter().map(|e| (e.first, e.last, e.id)));
    }
    let wrong: Vec<(usize, usize, u64)> = looked.into_iter().filter(|&(first, last, _)| !read_only(first, last)).collect();
    if wrong.is_empty() {
        return;
    }
    let keys: Vec<(usize, u64)> = wrong.iter().map(|w| (w.0, w.2)).collect();
    open(&mut seals, &keys, Why::Audit);
    drop(seals);
    static SAID: AtomicU64 = AtomicU64::new(0);
    let said = SAID.fetch_add(wrong.len() as u64, Relaxed) + wrong.len() as u64;
    if said <= 16 || said.is_power_of_two() {
        let (first, last, _) = wrong[0];
        tracing::warn!(
            said,
            address = format_args!("{:#x}", first * KP),
            bytes = (last - first) * KP,
            "a sealed copy's pages were not read-only any more, with nobody telling: its seal is taken off and the copy is taken anew (VICTORY_SEAL_COLD)"
        );
    }
}

/// Seals there are, and the megabytes they hold (for other lines).
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn now() -> (u64, f64) {
    (NOW[0].load(Relaxed), NOW[1].load(Relaxed) as f64 / 1048576.0)
}

/// Whether a seal holds a page of `[first, last)` (pages).
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn any_sealed(first: usize, last: usize) -> bool {
    PAGES.any(first, last)
}

/// `<module file>+<offset>` of an instruction.
#[cfg(feature = "diagnostics")]
pub(crate) fn name_of(at: usize) -> String {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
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

/// The line of the frame lines (diagnostics): per frame over `frames`.
#[cfg(feature = "diagnostics")]
pub(crate) fn line(frames: f64) {
    if !settings().on && crate::ab::bit("VICTORY_SEAL_COLD").is_none() {
        return;
    }
    let made: Vec<u64> = MADE.iter().map(|n| n.swap(0, Relaxed)).collect();
    let opened: Vec<f64> = OPENED.iter().map(|n| n.swap(0, Relaxed) as f64 / frames).collect();
    let refused: Vec<f64> = REFUSED.iter().map(|n| n.swap(0, Relaxed) as f64 / frames).collect();
    let sites = std::mem::take(&mut *SITES.lock().unwrap_or_else(|e| e.into_inner()));
    let mut by: std::collections::HashMap<usize, (u64, usize)> = Default::default();
    for (instruction, at) in sites {
        let e = by.entry(instruction).or_insert((0, at));
        e.0 += 1;
    }
    let mut by: Vec<(usize, (u64, usize))> = by.into_iter().collect();
    by.sort_unstable_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
    let said: Vec<String> = by.iter().take(12).map(|(at, (n, wrote))| format!("{} {:.2}x (one wrote {wrote:#x})", name_of(*at), *n as f64 / frames)).collect();
    let (copies, megabytes) = now();
    tracing::info!(
        "sealed copies (VICTORY_SEAL_COLD, {} now): {copies} copies of {megabytes:.1} MB are sealed; per frame: {:.0} refreshes answered by a seal ({:.0} \
         more of memory in place left out), {:.1} copies sealed ({:.2} MB, {:.2} ms), {:.2} seals broken by a write of the title's, {:.2} by a write of ours or the kernel's for the \
         title, {:.2} by a change of the memory, {:.2} gone with their copy, {:.2} for a longer refresh, {:.2} \
         found not read-only, {:.2} not watched; not sealed when due: {:.2} too big, {:.2} not the kind, {:.2} memory not sealable, {:.2} \
         written meanwhile; looked at byte for byte {} refreshes, {} of them differed, {} copies were stale when sealed \
         (VICTORY_SEAL_VERIFY); instructions that broke a seal: {}",
        if on() { "on" } else { "off" },
        made[2] as f64 / frames,
        made[6] as f64 / frames,
        made[0] as f64 / frames,
        made[1] as f64 / 1048576.0 / frames,
        made[5] as f64 / 1e6 / frames,
        opened[0],
        opened[1],
        opened[2],
        opened[3],
        opened[4],
        opened[5],
        opened[6],
        refused[0],
        refused[1],
        refused[2],
        refused[3],
        made[3],
        made[4],
        made[7],
        if said.is_empty() { "none".to_owned() } else { said.join("; ") }
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, VirtualAlloc, VirtualFree};

    const MEM_WRITE_WATCH: u32 = 0x20_0000;

    fn memory(pages: usize) -> usize {
        // SAFETY: a plain allocation of the test's.
        let at = unsafe { VirtualAlloc(std::ptr::null(), pages * KP, MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE) } as usize;
        assert_ne!(at, 0);
        at
    }

    fn protection(at: usize) -> u32 {
        query(at).unwrap().Protect
    }

    #[inline(never)]
    fn write_at(at: usize, v: u8) {
        // SAFETY: committed memory of the test's.
        unsafe { std::ptr::write_volatile(at as *mut u8, v) }
    }

    fn entry(first: usize, last: usize, id: u64) -> (Entry, Arc<Flag>) {
        let flag = Arc::new(Flag::default());
        flag.lo.store(first * KP, Relaxed);
        flag.hi.store(last * KP, Relaxed);
        flag.state.store(SEALED, Relaxed);
        (Entry { first, last, id, flag: flag.clone() }, flag)
    }

    /// A seal noted by hand, as [`Seal::try_seal`]'s first step does.
    fn seal(first: usize, last: usize, id: u64) -> Arc<Flag> {
        let mut seals = seals();
        assert!(protect(first, last));
        let (entry, flag) = entry(first, last, id);
        seals.insert(entry);
        NOW[0].fetch_add(1, Relaxed);
        NOW[1].fetch_add(((last - first) * KP) as u64, Relaxed);
        flag
    }

    #[test]
    fn page_bits_are_set_and_cleared_by_ranges() {
        let pages = Pages::new();
        // Across two pieces, across two groups of them, and where a process's
        // own allocations lie (above the console's addresses).
        for base in [3 * Pages::WORDS * 64 - 70, 2 * Pages::PIECES * Pages::WORDS * 64 - 70, 0x7ff0_1234_0000 / KP] {
            assert!(!pages.any(0, Pages::LIMIT));
            pages.set(base + 5, base + 140);
            assert!(pages.get(base + 5) && pages.get(base + 139) && !pages.get(base + 4) && !pages.get(base + 140));
            assert!(pages.all(base + 5, base + 140) && !pages.all(base + 4, base + 140) && !pages.all(base + 5, base + 141));
            assert!(pages.any(base, base + 6) && !pages.any(base, base + 5) && pages.any(0, Pages::LIMIT));
            assert!(pages.take(base + 7) && !pages.take(base + 7) && !pages.get(base + 7));
            pages.clear(base + 64, base + 66);
            assert!(!pages.get(base + 64) && !pages.get(base + 65) && pages.get(base + 63) && pages.get(base + 66));
            assert!(!pages.all(base + 5, base + 140) && pages.all(base + 66, base + 140));
            pages.clear(base, base + 200);
            assert!(!pages.any(0, Pages::LIMIT) && !pages.all(base + 5, base + 6));
        }
        // Past the table: nothing.
        pages.set(Pages::LIMIT + 3, Pages::LIMIT + 9);
        assert!(!pages.get(Pages::LIMIT + 3));
    }

    #[test]
    fn the_runs_no_seal_holds_are_what_is_left_between_the_others() {
        let mut seals = Seals { small: BTreeMap::new(), big: Vec::new(), looked: (0, 0) };
        seals.insert(entry(10, 14, 1).0);
        seals.insert(entry(12, 13, 2).0);
        seals.insert(entry(20, 22, 3).0);
        // A big one over the end.
        seals.insert(entry(30, 30 + BIG + 5, 4).0);
        assert_eq!(seals.len(), 4);
        assert_eq!(seals.free(8, 40), [(8, 10), (14, 20), (22, 30)]);
        assert_eq!(seals.free(11, 13), []);
        assert_eq!(seals.free(13, 21), [(14, 20)]);
        let over: Vec<u64> = seals.over(13, 21).map(|e| e.id).collect();
        assert_eq!(over, [1, 3]);
        let over: Vec<u64> = seals.over(12, 13).map(|e| e.id).collect();
        assert_eq!(over, [1, 2]);
        assert_eq!(seals.over(30 + BIG, 31 + BIG).map(|e| e.id).collect::<Vec<_>>(), [4]);
        assert!(seals.holds(30, 4) && seals.take(30, 4).is_some() && !seals.holds(30, 4));
        assert!(seals.take(12, 2).is_some());
        assert_eq!(seals.free(8, 40), [(8, 10), (14, 20), (22, 40)]);
    }

    /// A write to a sealed page faults once: the seal goes off every copy
    /// that holds the page and off no other, the write happens, and the pages
    /// no seal holds any more are writable again.
    #[test]
    fn a_write_takes_the_seal_off_whoever_holds_the_page() {
        crate::watch::install();
        let at = memory(16);
        let p = at / KP;
        // Two copies that share page 3, a third apart, a fourth over the first two.
        let a = seal(p, p + 4, 1001);
        let b = seal(p + 3, p + 6, 1002);
        let c = seal(p + 8, p + 10, 1003);
        let d = seal(p + 1, p + 6, 1004);
        assert!((0..6).all(|k| protection(at + k * KP) == PAGE_READONLY));
        assert_eq!(protection(at + 6 * KP), PAGE_READWRITE);
        // Page 5: b and d hold it, a does not.
        write_at(at + 5 * KP + 7, 9);
        // SAFETY: the test's memory.
        assert_eq!(unsafe { ((at + 5 * KP + 7) as *const u8).read_volatile() }, 9);
        assert_eq!([&a, &b, &c, &d].map(|f| f.state.load(Relaxed)), [SEALED, OPEN, SEALED, OPEN]);
        assert_eq!((b.breaks.load(Relaxed), a.breaks.load(Relaxed)), (1, 0));
        // What a holds stays read-only; the rest of b and d is writable.
        assert!((0..4).all(|k| protection(at + k * KP) == PAGE_READONLY));
        assert!((4..6).all(|k| protection(at + k * KP) == PAGE_READWRITE));
        assert!(PAGES.get(p + 3) && !PAGES.get(p + 4) && !PAGES.get(p + 5));
        // No fault any more.
        write_at(at + 4 * KP, 1);
        assert_eq!(a.state.load(Relaxed), SEALED);
        // A write of ours that is announced: no fault, the seal is off.
        writing(at + 2 * KP + 100, 8);
        assert_eq!(a.state.load(Relaxed), OPEN);
        assert!((0..4).all(|k| protection(at + k * KP) == PAGE_READWRITE));
        assert_eq!(c.state.load(Relaxed), SEALED);
        // The memory is freed: forgotten, with its length and without.
        forget(at, 0);
        assert_eq!(c.state.load(Relaxed), OPEN);
        assert!(!PAGES.any(p, p + 16));
        assert_eq!(protection(at + 8 * KP), PAGE_READWRITE);
        // SAFETY: the test's own memory.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }

    /// Several threads write one sealed page at the same moment (the title
    /// fills its tables from its job threads): each of them goes on, whoever
    /// took the seal off. (With the page's bit cleared ahead of its write
    /// access, the second thread's fault was nobody's.)
    #[test]
    fn threads_that_write_one_sealed_page_at_once_all_go_on() {
        crate::watch::install();
        let at = memory(4);
        let p = at / KP;
        for round in 0..300u64 {
            let flag = seal(p, p + 2, 3000 + round);
            let together = Arc::new(std::sync::Barrier::new(6));
            let threads: Vec<_> = (0..6usize)
                .map(|t| {
                    let together = together.clone();
                    std::thread::spawn(move || {
                        together.wait();
                        write_at(at + 64 * t + round as usize, t as u8 + 1);
                    })
                })
                .collect();
            for thread in threads {
                thread.join().unwrap();
            }
            assert_eq!(flag.state.load(Relaxed), OPEN);
            assert_eq!(protection(at), PAGE_READWRITE);
            assert!(!PAGES.any(p, p + 2));
        }
        // SAFETY: the test's own memory.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }

    /// Memory that is not read-write, not committed, or guarded is not
    /// sealed, and nothing of it is changed.
    #[test]
    fn only_committed_read_write_pages_are_sealed() {
        let at = memory(8);
        let p = at / KP;
        let mut old = 0;
        // SAFETY: (all of the test) its own memory.
        unsafe { VirtualProtect((at + 2 * KP) as *const _, KP, PAGE_READONLY, &mut old) };
        {
            let _seals = seals();
            assert!(!protect(p, p + 4), "a page read-only by another hand");
            assert!(!PAGES.any(p, p + 8));
            assert_eq!(protection(at), PAGE_READWRITE);
            assert!(protect(p + 4, p + 8));
            // Read-only by a seal: taken as it is.
            assert!(protect(p + 3, p + 6));
            assert!(read_only(p + 3, p + 8) && !read_only(p, p + 3));
            PAGES.clear(p + 3, p + 8);
            unprotect(p + 3, p + 8);
            assert_eq!(protection(at + 5 * KP), PAGE_READWRITE);
        }
        // SAFETY: as above.
        unsafe { VirtualFree((at + 4 * KP) as *mut _, KP, windows_sys::Win32::System::Memory::MEM_DECOMMIT) };
        {
            let _seals = seals();
            assert!(!protect(p + 3, p + 6), "a page that is not there");
            assert!(!PAGES.any(p, p + 8));
            assert_eq!(protection(at + 3 * KP), PAGE_READWRITE);
        }
        // SAFETY: as above.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }

    /// A copy whose refreshes find nothing written is sealed after the frames
    /// asked for; its refreshes are then answered by the flag; a write of the
    /// title's takes the seal off and is in the copy at the next refresh; and
    /// the copy waits twice as long for its next seal.
    #[test]
    fn a_cold_copy_is_sealed_and_a_write_is_never_lost() {
        use crate::shadow::Shadow;
        const LEN: usize = 6 * KP;
        crate::watch::install();
        TEST.set(Some(Settings { on: true, after: 3, most: 1 << 20, per_frame: u32::MAX, windows: true }));
        // (Two units of the write watch: an asking is of whole 64 KiB.)
        let title = memory(32) + KP;
        // SAFETY: (all of the test) its own memory.
        unsafe { std::ptr::write_bytes(title as *mut u8, 5, LEN) };
        let data = unsafe { VirtualAlloc(std::ptr::null(), LEN, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as *mut u8;
        let copy = Shadow::unbacked(title as u64, data, LEN as u64, false);
        let held = |at: usize| unsafe { data.add(at).read_volatile() };
        // What is refreshed: not all of the copy, and not whole pages.
        let (from, len) = (title + 100, 4 * KP);
        let refresh = || {
            let known = copy.nothing_new(from, len);
            let copied = if known { 0 } else { copy.update(from, len) };
            TEST_FRAME.set(TEST_FRAME.get() + 1);
            copied
        };
        assert_eq!(refresh(), len, "taken for the first time");
        assert!(!copy.sealed(from, len));
        let mut frames = 0;
        while !copy.sealed(from, len) {
            assert_eq!(refresh(), 0);
            frames += 1;
            assert!(frames < 20, "sealed after a few quiet frames");
        }
        assert!(frames >= 3, "not before the frames asked for: {frames}");
        // Its pages, whole, and none beside them.
        assert_eq!(protection(title), PAGE_READONLY);
        assert_eq!(protection(title + 4 * KP), PAGE_READONLY);
        assert_eq!(protection(title + 5 * KP), PAGE_READWRITE);
        assert_eq!(protection(title - KP), PAGE_READWRITE);
        // Answered by the flag: a part of it too, more than it not.
        assert!(copy.nothing_new(from, len) && copy.nothing_new(from + 50, KP));
        assert_eq!(copy.update(from, len), 0);
        assert!(!copy.sealed(title, LEN));
        // The title writes: one fault, the byte is there, the seal is off.
        write_at(from + KP + 3, 77);
        assert!(!copy.sealed(from, len));
        assert_eq!(protection(title + KP), PAGE_READWRITE);
        assert_eq!(held(100 + KP + 3), 5, "not in the copy before its refresh");
        assert!(!copy.nothing_new(from, len));
        assert_eq!(copy.update(from, len), KP, "the page written, by the write watch");
        assert_eq!(held(100 + KP + 3), 77);
        TEST_FRAME.set(TEST_FRAME.get() + 1);
        // Twice as long now: not after three quiet frames, but after six.
        for _ in 0..4 {
            assert_eq!(refresh(), 0);
        }
        assert!(!copy.sealed(from, len), "a broken seal waits longer");
        for _ in 0..4 {
            refresh();
        }
        assert!(copy.sealed(from, len));
        // A write of ours that is announced takes it off without a fault,
        // and what it wrote is taken at the next refresh.
        crate::watch::writing(from + 2 * KP, 16);
        assert!(!copy.sealed(from, len));
        write_at(from + 2 * KP, 33);
        assert_eq!(copy.update(from, len), KP);
        assert_eq!(held(100 + 2 * KP), 33);
        // A refresh of more than is sealed takes the seal off, and the copy
        // is sealed anew over the longer range.
        for _ in 0..40 {
            refresh();
        }
        assert!(copy.sealed(from, len));
        // (A page of 64 KiB that was never taken whole is taken whole.)
        assert_eq!(copy.update(title, LEN), LEN);
        assert!(!copy.sealed(from, len));
        TEST_FRAME.set(TEST_FRAME.get() + 1);
        for _ in 0..40 {
            assert_eq!(if copy.nothing_new(title, LEN) { 0 } else { copy.update(title, LEN) }, 0);
            TEST_FRAME.set(TEST_FRAME.get() + 1);
        }
        assert!(copy.sealed(title, LEN));
        assert_eq!(protection(title + 5 * KP), PAGE_READONLY);
        // Shaders are declared to write it: the seal stays, title memory is
        // as it was. What they wrote being landed takes it off, and while a
        // range of the copy waits for that it is not sealed again.
        copy.writing(from, 64);
        assert!(copy.sealed(title, LEN));
        crate::watch::landing(from, 64);
        assert!(!copy.sealed(title, LEN));
        assert_eq!(protection(title + 5 * KP), PAGE_READWRITE);
        for _ in 0..40 {
            if !copy.nothing_new(title, LEN) {
                copy.update(title, LEN);
            }
            TEST_FRAME.set(TEST_FRAME.get() + 1);
        }
        assert!(!copy.sealed(title, LEN), "not while shader writes wait to be landed");
        TEST.set(None);
    }

    /// While a file read of the title's goes into the memory nothing of it is
    /// sealed, and a seal that is there is taken off before the read.
    #[test]
    fn nothing_is_sealed_under_a_file_read() {
        let at = memory(4);
        let p = at / KP;
        let flag = seal(p, p + 2, 2001);
        let reading = crate::watch::kernel_writing(at + 100, 2 * KP);
        assert_eq!(flag.state.load(Relaxed), OPEN, "taken off for the read");
        assert_eq!(protection(at), PAGE_READWRITE);
        let noted = |first: usize, last: usize| crate::watch::sealing(first * KP, last * KP, || true);
        assert!(!noted(p, p + 1) && !noted(p + 2, p + 3), "not while the read is under way");
        drop(reading);
        assert!(noted(p, p + 1));
        // SAFETY: the test's own memory.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }
}
