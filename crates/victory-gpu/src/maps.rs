//! The GPU's page-mapping copies done by a thread of ours instead of the
//! title's (`VICTORY_MAPS_ASIDE`).
//!
//! The title streams textures into pool pages and has a queue map them into
//! its tiled heap (`CopyPageMappingsBatchX`, `crate::queue`). Each call maps
//! or unmaps hundreds of 64 KiB pages, a kernel unmap and map a page, and
//! every unmap interrupts all the logical processors to flush their address
//! translations. The title's streaming thread made those calls itself, 36.7
//! to 41.2 ms of every frame while textures streamed (2.8 calls a frame, the
//! longest 132.7 ms), and its main thread waits for that thread every frame:
//! the call was 21 ms a frame of the chain a present came out of, the largest
//! single entry (`VICTORY_TIMELINE`, frames 150-155 of the opening cutscene).
//!
//! With the switch the call looks up what each source page shows (a lookup
//! under the views' lock, no kernel call), puts the batch here, and returns;
//! [`Mapper`]'s thread applies batches in the order of the calls with the
//! code the call used before (`xmem::apply`), which also tells the GPU side
//! what changed there as it changes (guards opened, placed textures and the
//! heap pass told), so a reader that looked before the change looks again.
//!
//! The title's contract is the queue's: a mapping takes effect after the
//! submissions made before the call and before those made after it. What
//! keeps it ([`asked`] counts the batches put here, [`caught_up`] waits until
//! that many are applied):
//!
//! - every entry of the line of submissions (`queue::behind`) is stamped with
//!   [`asked`] when the title makes it, and our submitting thread waits for
//!   that number before it prepares, signals or waits for the entry (not
//!   before a present, which reads nothing of the title's memory): what a
//!   submission's preparation reads of title memory (refreshes of copies and
//!   textures, the heap pass, steps on the card) and what its landing writes
//!   back come after the mappings asked before it; a fence the title waits
//!   for is reached after them;
//! - the title's own mapping calls (`XMemMapPhysicalPages`, `...Scatter`)
//!   wait for the batches put here whose destinations they touch
//!   ([`clear`]), and so does a batch whose source does;
//! - DirectStorage writes by physical page (the pool's pages, whatever
//!   address shows them), never through the tiled heap's addresses; a request
//!   with an address destination waits for batches over it ([`clear`]);
//! - the threads that translate lists read title memory ahead of any
//!   submission, as they do while the title's thread maps today; what they
//!   read is looked at again where the mapping tells them of the change;
//! - with submissions prepared by the title's thread (no line) nothing is
//!   put here.
//!
//! Not covered: the title's own threads touching the tiled heap's pages by
//! the CPU between the call and the batch's turn (they would see the page
//! that was there). Nothing seen says the title does; it is why the switch
//! is off unless asked for.
//!
//! The mapper is bounded: a batch that would leave it more than the bound
//! behind (pages) is mapped by the caller as before, after the batches before
//! it.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

/// Bytes per mapped page.
const PAGE: usize = 64 << 10;

/// A batch's mapping, prepared by the caller, done by [`Mapper`]'s thread;
/// whether the host did all of it.
pub type Apply = Box<dyn FnOnce() -> bool + Send>;

/// Makes an [`Apply`] of `(to, from, len)` ranges, the sources looked up
/// now; `None` where that would not be what mapping them now does (then the
/// caller maps them itself).
pub type Prepare = fn(&[(u64, u64, u64)]) -> Option<Apply>;

static PREPARE: OnceLock<Prepare> = OnceLock::new();

/// The runtime's way to prepare a batch ([`Prepare`]).
pub fn use_preparer(prepare: Prepare) {
    let _ = PREPARE.set(prepare);
}

/// Notes `(to, from, len)` ranges in the table of pages shown without a view
/// (`crate::tiletable`) instead of mapping them; whether all of it could be
/// done.
pub type Note = fn(&[(u64, u64, u64)]) -> bool;

static NOTE: OnceLock<Note> = OnceLock::new();

/// The runtime's way to note a batch ([`Note`]).
pub fn use_noter(note: Note) {
    let _ = NOTE.set(note);
}

/// Pages a batch may leave the mapper behind by (`VICTORY_MAPS_ASIDE`: unset
/// or `0`: off, the caller maps as before; `1`: on, at most 4096 pages
/// behind; a number from 2 up: on, that many pages). `None`: off.
pub fn bound() -> Option<usize> {
    static BOUND: OnceLock<Option<usize>> = OnceLock::new();
    *BOUND.get_or_init(|| bound_of(std::env::var("VICTORY_MAPS_ASIDE").ok().as_deref()))
}

fn bound_of(value: Option<&str>) -> Option<usize> {
    match value.map(str::trim) {
        None | Some("" | "0") => None,
        Some("1") => Some(4096),
        Some(n) => Some(n.parse::<usize>().ok().filter(|&n| n > 1).unwrap_or(4096)),
    }
}

/// A batch put aside and not applied yet.
struct Pending {
    number: u64,
    /// Destination ranges, `[start, end)`.
    span: Vec<(usize, usize)>,
    pages: usize,
}

struct Inner {
    todo: VecDeque<(u64, Apply)>,
    pending: VecDeque<Pending>,
    /// Pages of `pending`.
    pages: usize,
    started: bool,
}

/// See the module's text.
pub struct Mapper {
    inner: Mutex<Inner>,
    /// Something to apply.
    work: Condvar,
    /// A batch was applied.
    done: Condvar,
    /// Batches put here, and applied.
    asked: AtomicU64,
    applied: AtomicU64,
    /// Batches the host refused part of.
    failed: AtomicU64,
}

thread_local! {
    /// This is a mapper's thread.
    static OURS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Mapper {
    pub const fn new() -> Mapper {
        Mapper {
            inner: Mutex::new(Inner { todo: VecDeque::new(), pending: VecDeque::new(), pages: 0, started: false }),
            work: Condvar::new(),
            done: Condvar::new(),
            asked: AtomicU64::new(0),
            applied: AtomicU64::new(0),
            failed: AtomicU64::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Batches put here so far.
    pub fn asked(&self) -> u64 {
        self.asked.load(Ordering::Acquire)
    }

    /// Batches applied so far.
    pub fn applied(&self) -> u64 {
        self.applied.load(Ordering::Acquire)
    }

    /// Pages put here and not applied.
    pub fn behind(&self) -> usize {
        self.lock().pages
    }

    /// Puts a batch of `(to, from, len)` ranges here if it leaves the mapper
    /// at most `bound` pages behind and `prepare` makes it; whether it did
    /// (if not, the caller maps it, after [`Mapper::drain`]).
    pub fn put(
        &'static self,
        ranges: &[(u64, u64, u64)],
        bound: usize,
        prepare: impl FnOnce(&[(u64, u64, u64)]) -> Option<Apply>,
    ) -> bool {
        let pages: usize = ranges.iter().map(|r| (r.2 as usize).div_ceil(PAGE)).sum();
        if self.behind() + pages > bound {
            return false;
        }
        // (Sources an earlier batch still changes are waited for in there.)
        let Some(apply) = prepare(ranges) else {
            return false;
        };
        let span = coalesced(ranges.iter().filter(|r| r.2 > 0).map(|&(to, _, len)| (to as usize, (to + len) as usize)));
        let mut inner = self.lock();
        if !inner.started {
            inner.started = self.start();
            if !inner.started {
                drop(inner);
                // No thread: done here, as before (nothing was put here).
                if !apply() {
                    self.failed.fetch_add(1, Ordering::Relaxed);
                }
                return true;
            }
        }
        let number = self.asked.load(Ordering::Relaxed) + 1;
        inner.todo.push_back((number, apply));
        inner.pending.push_back(Pending { number, span, pages });
        inner.pages += pages;
        STATS[DEEPEST].fetch_max(inner.pages as u64, Ordering::Relaxed);
        // Under the lock: numbers are given in the order batches go in.
        self.asked.store(number, Ordering::Release);
        drop(inner);
        self.work.notify_one();
        true
    }

    fn start(&'static self) -> bool {
        let worker = move || {
            OURS.set(true);
            #[cfg(windows)]
            {
                use windows_sys::Win32::System::Threading::{
                    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
                };
                // As the title's streaming thread is lifted where it maps
                // (`xmem::lift_thread`).
                // SAFETY: this thread's own priority.
                unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
            }
            self.serve();
        };
        match std::thread::Builder::new().name("victory-maps".into()).spawn(worker) {
            Ok(_) => true,
            Err(e) => {
                tracing::warn!(error = %e, "no thread to map pages aside: the title's thread maps them (VICTORY_MAPS_ASIDE)");
                false
            }
        }
    }

    /// Applies batches in order for as long as the process runs.
    fn serve(&self) -> ! {
        loop {
            let (number, apply) = {
                let mut inner = self.lock();
                loop {
                    if let Some(next) = inner.todo.pop_front() {
                        break next;
                    }
                    inner = self.work.wait(inner).unwrap_or_else(|e| e.into_inner());
                }
            };
            let began = Instant::now();
            let ok = {
                let _applying = crate::timeline::span("page mappings put aside: applied");
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(apply)).unwrap_or(false)
            };
            STATS[APPLYING].fetch_add(began.elapsed().as_nanos() as u64, Ordering::Relaxed);
            if !ok && self.failed.fetch_add(1, Ordering::Relaxed) == 0 {
                tracing::warn!("a page mapping put aside failed (VICTORY_MAPS_ASIDE)");
            }
            let mut inner = self.lock();
            if let Some(at) = inner.pending.iter().position(|p| p.number == number) {
                let gone = inner.pending.remove(at).map_or(0, |p| p.pages);
                inner.pages -= gone;
            }
            self.applied.store(number, Ordering::Release);
            drop(inner);
            self.done.notify_all();
        }
    }

    /// Returns when the first `number` batches put here are applied. On the
    /// mapper's own thread at once.
    pub fn caught_up(&self, number: u64) {
        if self.applied() >= number || OURS.get() {
            return;
        }
        let began = Instant::now();
        let _waiting = crate::timeline::span("waiting for page mappings put aside");
        let mut inner = self.lock();
        while self.applied() < number {
            inner = self.done.wait(inner).unwrap_or_else(|e| e.into_inner());
        }
        drop(inner);
        STATS[WAITED].fetch_add(began.elapsed().as_nanos() as u64, Ordering::Relaxed);
        STATS[WAITS].fetch_add(1, Ordering::Relaxed);
    }

    /// Returns when every batch put here so far is applied.
    pub fn drain(&self) {
        self.caught_up(self.asked());
    }

    /// Returns when no batch put here and not applied changes `[at, at + len)`.
    pub fn clear(&self, at: usize, len: usize) {
        if len != 0 {
            self.clear_all(&[(at, at.saturating_add(len))]);
        }
    }

    /// [`Mapper::clear`] for each of the `[start, end)` ranges.
    pub fn clear_all(&self, ranges: &[(usize, usize)]) {
        if self.applied() == self.asked() {
            return;
        }
        let ranges = coalesced(ranges.iter().copied());
        let last = self
            .lock()
            .pending
            .iter()
            .rev()
            .find(|p| p.span.iter().any(|&(a, b)| meets(&ranges, a, b)))
            .map(|p| p.number);
        if let Some(number) = last {
            self.caught_up(number);
        }
    }
}

impl Default for Mapper {
    fn default() -> Self {
        Mapper::new()
    }
}

/// `[start, end)` ranges sorted and joined where they meet or overlap.
fn coalesced(ranges: impl Iterator<Item = (usize, usize)>) -> Vec<(usize, usize)> {
    let mut all: Vec<(usize, usize)> = ranges.collect();
    all.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(all.len());
    for (a, b) in all {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// Whether `[at, end)` meets one of `ranges` ([`coalesced`]).
pub fn meets(ranges: &[(usize, usize)], at: usize, end: usize) -> bool {
    let i = ranges.partition_point(|&(_, b)| b <= at);
    ranges.get(i).is_some_and(|&(a, _)| a < end)
}

/// The runtime's mapper.
static MAPPER: Mapper = Mapper::new();

/// Batches put aside so far (stamped on what the title submits).
pub fn asked() -> u64 {
    MAPPER.asked()
}

/// Batches the runtime's mapper has applied.
pub fn applied() -> u64 {
    MAPPER.applied()
}

/// See [`Mapper::caught_up`].
pub fn caught_up(number: u64) {
    MAPPER.caught_up(number);
}

/// See [`Mapper::drain`].
pub fn drain() {
    MAPPER.drain();
}

/// See [`Mapper::clear`]: for the title's own mapping calls and writes by
/// address.
pub fn clear(at: usize, len: usize) {
    MAPPER.clear(at, len);
}

/// See [`Mapper::clear_all`].
pub fn clear_all(ranges: &[(usize, usize)]) {
    MAPPER.clear_all(ranges);
}

/// See [`Mapper::put`], with the runtime's mapper (for tests that drive it
/// as the queue does).
pub fn put(
    ranges: &[(u64, u64, u64)],
    bound: usize,
    prepare: impl FnOnce(&[(u64, u64, u64)]) -> Option<Apply>,
) -> bool {
    MAPPER.put(ranges, bound, prepare)
}

/// A page-mapping copy of the title's queue: put aside when the switch is on
/// and submissions go through our line, else mapped by `now` here (after the
/// batches put aside before it). Whether the host did it (or, put aside,
/// `true`: a failure is said by the mapper).
pub(crate) fn copy(ranges: &[(u64, u64, u64)], now: impl FnOnce(&[(u64, u64, u64)]) -> bool) -> bool {
    let began = Instant::now();
    let pages: usize = ranges.iter().map(|r| (r.2 as usize).div_ceil(PAGE)).sum();
    // `VICTORY_TILES_TABLE`: noted in the table, here and now; nothing is
    // mapped, so nothing is put aside and no reader waits behind it.
    #[cfg(windows)]
    if crate::tiletable::on()
        && let Some(&note) = NOTE.get()
    {
        MAPPER.drain();
        let ok = note(ranges);
        let ns = began.elapsed().as_nanos() as u64;
        STATS[CALLS].fetch_add(1, Ordering::Relaxed);
        STATS[PAGES].fetch_add(pages as u64, Ordering::Relaxed);
        STATS[TITLE].fetch_add(ns, Ordering::Relaxed);
        crate::tiletable::called(false, pages, ns);
        return ok;
    }
    let aside = match (bound(), PREPARE.get()) {
        (Some(bound), Some(&prepare)) if line_on() => MAPPER.put(ranges, bound, prepare),
        _ => false,
    };
    let ok = aside || {
        if bound().is_some() && !ranges.is_empty() {
            STATS[MINE].fetch_add(1, Ordering::Relaxed);
        }
        MAPPER.drain();
        now(ranges)
    };
    STATS[CALLS].fetch_add(1, Ordering::Relaxed);
    STATS[PAGES].fetch_add(pages as u64, Ordering::Relaxed);
    STATS[ASIDE].fetch_add(u64::from(aside), Ordering::Relaxed);
    STATS[TITLE].fetch_add(began.elapsed().as_nanos() as u64, Ordering::Relaxed);
    ok
}

#[cfg(windows)]
fn line_on() -> bool {
    crate::queue::line_on()
}

#[cfg(not(windows))]
fn line_on() -> bool {
    false
}

/// Since the last frame-rate line: page-mapping calls, pages asked, batches
/// put aside, batches the caller mapped with the switch on, nanoseconds the
/// title's thread spent in the calls, the mapper applying, readers waiting
/// and their waits; the most pages the mapper was behind.
static STATS: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];
const CALLS: usize = 0;
const PAGES: usize = 1;
const ASIDE: usize = 2;
const MINE: usize = 3;
const TITLE: usize = 4;
const APPLYING: usize = 5;
const WAITED: usize = 6;
const WAITS: usize = 7;
const DEEPEST: usize = 8;

/// For the frame-rate line: said when the title made page-mapping calls.
pub(crate) fn line(frames: f64) {
    let s: [u64; 9] = std::array::from_fn(|i| STATS[i].swap(0, Ordering::Relaxed));
    if s[CALLS] == 0 {
        return;
    }
    let per = |i: usize| s[i] as f64 / frames;
    let ms = |i: usize| s[i] as f64 / 1e6 / frames;
    tracing::info!(
        "page mappings per frame (VICTORY_MAPS_ASIDE {}): {:.1} calls, {:.0} pages asked; {:.1} batches put aside, {:.1} mapped \
         by the caller; the title's thread {:.2} ms in the calls; the mapper {:.2} ms applying, readers waited {:.2} ms in {:.1} \
         waits; at most {} pages behind",
        match bound() {
            Some(b) => format!("on, at most {b} pages behind"),
            None => "off".into(),
        },
        per(CALLS),
        per(PAGES),
        per(ASIDE),
        per(MINE),
        ms(TITLE),
        ms(APPLYING),
        ms(WAITED),
        per(WAITS),
        s[DEEPEST]
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn the_switch_reads_off_on_and_a_bound() {
        assert_eq!(bound_of(None), None);
        assert_eq!(bound_of(Some("0")), None);
        assert_eq!(bound_of(Some("1")), Some(4096));
        assert_eq!(bound_of(Some(" 512 ")), Some(512));
        assert_eq!(bound_of(Some("yes")), Some(4096));
    }

    #[test]
    fn ranges_join_and_meet() {
        let r = coalesced([(10, 20), (0, 5), (20, 30), (40, 50), (45, 46)].into_iter());
        assert_eq!(r, [(0, 5), (10, 30), (40, 50)]);
        assert!(meets(&r, 4, 6));
        assert!(!meets(&r, 5, 10));
        assert!(meets(&r, 29, 31));
        assert!(!meets(&r, 30, 40));
        assert!(!meets(&r, 50, 60));
    }

    /// Batches are applied in the order they were put, a reader stamped
    /// after a batch never runs before it, `clear` waits only for batches
    /// over its range, and the bound sends a batch back to the caller.
    #[test]
    fn batches_apply_in_order_behind_their_readers() {
        static M: Mapper = Mapper::new();
        let log: Arc<Mutex<Vec<u64>>> = Default::default();
        let gate: Arc<(Mutex<bool>, Condvar)> = Default::default();
        let range = |k: u64| [(k * PAGE as u64 * 16, 0x1_0000_0000, PAGE as u64)];
        for k in 1..=20u64 {
            let (log, gate) = (log.clone(), gate.clone());
            assert!(M.put(&range(k), 1000, move |_| {
                Some(Box::new(move || {
                    // The first waits until the readers are in place.
                    if k == 1 {
                        let mut open = gate.0.lock().unwrap();
                        while !*open {
                            open = gate.1.wait(open).unwrap();
                        }
                    }
                    log.lock().unwrap().push(k);
                    true
                }))
            }));
        }
        assert_eq!(M.asked(), 20);
        // Too far behind: the caller maps it.
        assert!(!M.put(&range(99), 20, |_| panic!("not prepared")));
        assert_eq!(M.behind(), 20);
        let readers: Vec<_> = (1..=20u64)
            .map(|k| {
                let log = log.clone();
                std::thread::spawn(move || {
                    M.caught_up(k);
                    let seen = log.lock().unwrap().clone();
                    assert!(seen.len() as u64 >= k, "reader {k} saw {seen:?}");
                })
            })
            .collect();
        let clearer = {
            let log = log.clone();
            std::thread::spawn(move || {
                // Over batch 5's destination only.
                M.clear(5 * PAGE * 16, 1);
                assert!(log.lock().unwrap().contains(&5));
            })
        };
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        readers.into_iter().for_each(|r| r.join().unwrap());
        clearer.join().unwrap();
        M.drain();
        assert_eq!(*log.lock().unwrap(), (1..=20).collect::<Vec<_>>());
        assert_eq!((M.applied(), M.behind()), (20, 0));
        // Nothing pending: at once.
        M.clear(0, usize::MAX);
    }
}
