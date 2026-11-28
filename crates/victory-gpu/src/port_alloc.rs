//! The title's frame allocator, as the layer can read it, and its census
//! (`VICTORY_ALLOC_CENSUS=1` with `VICTORY_COPY_CHANGES`; builds with
//! diagnostics; off unless set).
//!
//! The title's render contexts take the memory for what they write for the
//! card while they record a list (constants, tables' copies, list nodes,
//! dynamic vertex data) from one pool of blocks of one size. A context takes
//! a block (title+0x5c280), hands its bytes out from the end downwards
//! (title+0x4d9d9a0) and retires it when it is used up (title+0x4da9f80);
//! the list's blocks are given back to the pool when the list is submitted,
//! with the submission's fence (title+0x24749d0, title+0x1f75eb0), and a block
//! is taken again only when the card has passed that fence. The pool's
//! description lies in the title's image (`victory_loader::alloc_sites`,
//! which compares the bytes of the code that names it): the base, the number
//! of blocks, the bytes of a block, and one record of 0x58 bytes per block
//! ([`Record`]).
//!
//! The census answers, for one window of the copy changes record
//! (`crate::copychanges`), what a renderer that believed the allocator would
//! know: per frame the blocks taken; of the pool's bytes that changed from
//! one present to the next (by 64-byte lines), how many lay in a block taken
//! in that frame, in one a context held over the frame, and in neither; what
//! the layer does with the pool's memory now (the fills of upload memory read
//! out of it at submission, refresh steps that name it, write faults on its
//! pages); and whether a fill done when it is recorded would have copied the
//! bytes the fill at submission copies.
//!
//! Nothing the title or the card sees changes: nothing of the title is
//! patched, its records are only read.
//!
//! What is built on it (`VICTORY_ALLOC_FILLS=1`, off by default; with
//! `VICTORY_AB` naming it, on and off while the title runs): a fill of upload
//! memory whose source lies in the pool is done when it is recorded, on the
//! thread that translates the list, and not as a step of the submission
//! ([`early`]). The title copied those bytes into the block before it wrote
//! the view that names them, and the block is not taken again before the
//! card has passed the fence of the submission that carries the list, so
//! they are the same bytes then as at the submission; the census counts
//! whether that held for every fill of a window.
//!
//! And (`VICTORY_ALLOC_HEAP=1`, off by default, the same with `VICTORY_AB`):
//! the pool is the upper part of the title's view heap, and the fallback of
//! renderer port #2 (`crate::port_descriptors`) asked the guards about the
//! whole heap every few frames to learn which of its pages were written,
//! which left the pool's blocks read-only and made the allocator's users
//! fault on them (44 to 48 times a frame, run `alloc-census`). With the
//! switch the pool's part of that question is answered from the records:
//! the blocks taken since the last asking, and those a context holds
//! ([`heap_written`]); the guards are asked about the rest of the heap only.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

/// A block's record in the title's array (read in the title's code at
/// title+0x247ac20, +0x5c280, +0x49b0, +0x4da9f80, +0x24749d0).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Record {
    /// +0x00, +0x08: the list of records given back, oldest first.
    pub links: [usize; 2],
    /// +0x10: the block's memory.
    pub memory: usize,
    /// +0x18: -2 while a context holds it, -1 free, else the fence the card
    /// must pass before it is taken again.
    pub state: u64,
    /// +0x20: holders (1 from the take; the retire takes one away).
    pub uses: u32,
    /// +0x24: times taken.
    pub taken: u32,
    /// +0x28: the queue's word when it was given back.
    pub queue: u32,
    pub unused: u32,
    /// +0x30, +0x38: the next of the list's blocks in use, of its retired.
    pub next: [usize; 2],
    /// +0x40: the context that holds it (0 once retired).
    pub owner: usize,
    /// +0x48: the block's trailer (0x18 bytes at its end), if it has one.
    pub trailer: usize,
    /// +0x50: the frame it was given back in; +0x54: bit 0, submitted while
    /// in use.
    pub frame: u32,
    pub flags: u32,
}

/// The record's word at +0x18 while a context holds the block.
pub const IN_USE: u64 = -2i64 as u64;
/// And while it is free.
pub const FREE: u64 = -1i64 as u64;

/// Where the pool's description lies in the mapped image (addresses).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Globals {
    pub base: usize,
    pub records: usize,
    pub blocks: usize,
    pub block_bytes: usize,
    pub card_base: usize,
}

/// Whether the launcher is to look for the pool's description: the census,
/// or the fills done when they are recorded.
pub fn wanted() -> bool {
    #[cfg(feature = "diagnostics")]
    if census::asked() || crate::ab::bit("VICTORY_ALLOC_FILLS").is_some() || crate::ab::bit("VICTORY_ALLOC_HEAP").is_some() {
        return true;
    }
    crate::switch::on("VICTORY_ALLOC_FILLS")
        || crate::switch::on("VICTORY_ALLOC_HEAP")
        || crate::pool_cpu::asked()
        || crate::pool_cpu::early_asked()
        // The owned buffer reads the pool's records at each give-back.
        || crate::ownbuf::wanted()
}

/// Where the pool's description lies (addresses; the first 0: not told).
static GLOBALS: [AtomicUsize; 5] = [const { AtomicUsize::new(0) }; 5];
/// The records' array whose first record was read and named the pool's base.
static CHECKED: AtomicUsize = AtomicUsize::new(0);

/// Told by the launcher: where the pool's description lies (the image's
/// bytes were the ones expected).
pub fn found(globals: Globals) {
    for (cell, v) in GLOBALS.iter().zip([globals.base, globals.records, globals.blocks, globals.block_bytes, globals.card_base]) {
        cell.store(v, Relaxed);
    }
    #[cfg(feature = "diagnostics")]
    census::found(globals.base != 0);
}

/// Copies `len` bytes of title memory; false if a page of them is not there.
///
/// # Safety
/// `dst` holds `len` bytes and no reference covers it.
unsafe fn read_into(dst: *mut u8, src: usize, len: usize) -> bool {
    // SAFETY: the caller's; a fault in the source fails the copy.
    crate::safecopy::on() && unsafe { crate::safecopy::copy(dst, src as *const u8, len) }
}

/// What the globals at `g` say, if it is a pool ([`plausible`]).
///
/// # Safety
/// The five addresses are readable words.
pub unsafe fn read(g: &Globals) -> Option<Pool> {
    // SAFETY: the caller's.
    unsafe {
        plausible(
            (g.base as *const usize).read_unaligned(),
            (g.card_base as *const usize).read_unaligned(),
            (g.blocks as *const u32).read_unaligned(),
            (g.block_bytes as *const u32).read_unaligned(),
            (g.records as *const usize).read_unaligned(),
        )
    }
}

/// The title's pool as its globals say now: `None` until the launcher told
/// where they lie and the title has set the pool up.
pub(crate) fn pool() -> Option<Pool> {
    let at = |i: usize| GLOBALS[i].load(Relaxed);
    if at(0) == 0 {
        return None;
    }
    let g = Globals { base: at(0), records: at(1), blocks: at(2), block_bytes: at(3), card_base: at(4) };
    // SAFETY: the title's own globals in its mapped image, whose places the
    // launcher checked; plain words.
    let pool = unsafe { read(&g) }?;
    if CHECKED.load(Relaxed) != pool.records {
        let mut first = Record::default();
        // SAFETY: a record of the title's array into one of ours.
        if !unsafe { read_into((&raw mut first).cast(), pool.records, size_of::<Record>()) } || first.memory != pool.base {
            return None;
        }
        CHECKED.store(pool.records, Relaxed);
    }
    Some(pool)
}

/// Whether a fill of `len` bytes of title memory at `src` is done when it is
/// recorded (`VICTORY_ALLOC_FILLS`): the bytes lie wholly in the title's pool
/// of frame blocks.
pub(crate) fn early(src: usize, len: usize) -> bool {
    crate::opted!("VICTORY_ALLOC_FILLS") && pool().is_some_and(|pool| pool.holds(src, len))
}

/// The records of the pool's blocks as they stand, read through the copy
/// that survives a page that is not there.
fn records(pool: &Pool) -> Option<Vec<Record>> {
    let mut out = vec![Record::default(); pool.blocks];
    // SAFETY: the title's array of `blocks` records, into a vector of as many.
    let read = unsafe { read_into(out.as_mut_ptr().cast(), pool.records, pool.blocks * size_of::<Record>()) };
    read.then_some(out)
}

/// What a block was when the heap's fallback last asked: its count of takes,
/// and whether a context held it.
pub type Seen = (u32, bool);

/// The blocks written since `was` (the blocks as [`heap_written`] last saw
/// them; another number of them: all are): those taken since, those a
/// context holds now, and those one held then (it went on writing). As
/// ranges of bytes from the pool's first, neighbours joined; and what to
/// keep for the next time.
pub fn moved(block_bytes: usize, was: &[Seen], now: &[Record]) -> (Vec<(usize, usize)>, Vec<Seen>) {
    let known = was.len() == now.len();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for (i, r) in now.iter().enumerate() {
        let written = !known || was[i].0 != r.taken || was[i].1 || r.state == IN_USE;
        if written {
            let (from, to) = (i * block_bytes, (i + 1) * block_bytes);
            match ranges.last_mut() {
                Some(last) if last.1 == from => last.1 = to,
                _ => ranges.push((from, to)),
            }
        }
    }
    (ranges, now.iter().map(|r| (r.taken, r.state == IN_USE)).collect())
}

/// The blocks as the heap's fallback last saw them.
static SEEN: std::sync::Mutex<Vec<Seen>> = std::sync::Mutex::new(Vec::new());
/// Since the last line: askings answered from the records, the bytes of the
/// blocks they named, the bytes of the heap the guards were still asked about.
static HEAP: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// For the fallback of renderer port #2, which wants to know what of the
/// title's view heap `[start, end)` was written since it last asked
/// (`VICTORY_ALLOC_HEAP`): if the pool lies in the heap, the pieces of the
/// heap outside the pool, which the guards are still to be asked about, and
/// the pool's written blocks as the records tell them. `None`: ask as before.
pub(crate) fn heap_written(start: usize, end: usize) -> Option<(Vec<(usize, usize)>, Vec<(usize, usize)>)> {
    if !crate::opted!("VICTORY_ALLOC_HEAP") {
        return None;
    }
    let pool = pool()?;
    let (from, to) = (pool.card, pool.card + pool.bytes());
    if from < start || to > end {
        return None;
    }
    let now = records(&pool)?;
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let (ranges, keep) = moved(pool.block_bytes, &seen, &now);
    *seen = keep;
    let outside: Vec<(usize, usize)> = [(start, from), (to, end)].into_iter().filter(|r| r.0 < r.1).collect();
    HEAP[0].fetch_add(1, Relaxed);
    HEAP[1].fetch_add(ranges.iter().map(|r| (r.1 - r.0) as u64).sum(), Relaxed);
    HEAP[2].fetch_add(outside.iter().map(|r| (r.1 - r.0) as u64).sum(), Relaxed);
    Some((outside, ranges.into_iter().map(|(a, b)| (from + a, from + b)).collect()))
}

/// Since the last line: fills done when they were recorded, and their bytes.
static EARLY: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// A fill of `len` bytes was done when it was recorded.
pub(crate) fn filled_early(len: usize) {
    EARLY[0].fetch_add(1, Relaxed);
    EARLY[1].fetch_add(len as u64, Relaxed);
}

/// For the frame-rate line.
pub(crate) fn log(frames: f64) {
    let (fills, bytes) = (EARLY[0].swap(0, Relaxed), EARLY[1].swap(0, Relaxed));
    if GLOBALS[0].load(Relaxed) == 0 || !(fills != 0 || crate::switch::on("VICTORY_ALLOC_FILLS")) {
        return;
    }
    tracing::info!(
        "fills out of the title's frame blocks done when recorded (VICTORY_ALLOC_FILLS) per frame: {:.0} fills of {:.1} KB, no step of the submission",
        fills as f64 / frames.max(1e-9),
        bytes as f64 / 1024.0 / frames.max(1e-9),
    );
}

/// For the frame-rate line: the heap's fallback answered from the records.
pub(crate) fn log_heap(frames: f64) {
    let h: Vec<u64> = HEAP.iter().map(|c| c.swap(0, Relaxed)).collect();
    if h[0] == 0 {
        return;
    }
    tracing::info!(
        "the view heap's fallback asked the title's block records, not the guards, about the pool (VICTORY_ALLOC_HEAP): {:.2} askings a frame, {:.1} MB of blocks          named written an asking, the guards asked about {:.1} MB of the heap outside the pool",
        h[0] as f64 / frames.max(1e-9),
        h[1] as f64 / (1 << 20) as f64 / h[0] as f64,
        h[2] as f64 / (1 << 20) as f64 / h[0] as f64,
    );
}

/// The pool as the title set it up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pool {
    /// Where the title writes it.
    pub base: usize,
    /// Where the title tells the card it lies.
    pub card: usize,
    pub blocks: usize,
    pub block_bytes: usize,
    pub records: usize,
}

impl Pool {
    pub fn bytes(&self) -> usize {
        self.blocks * self.block_bytes
    }

    /// The block `[at, at + len)` begins in, at either address of the pool.
    pub fn block_of(&self, at: usize, len: usize) -> Option<usize> {
        let _ = len;
        [self.base, self.card].iter().find_map(|&base| (at >= base && at - base < self.bytes()).then(|| (at - base) / self.block_bytes))
    }

    /// Whether all of `[at, at + len)` lies in the pool, at either address.
    pub fn holds(&self, at: usize, len: usize) -> bool {
        let bytes = self.bytes();
        len != 0 && [self.base, self.card].iter().any(|&base| at >= base && at - base < bytes && len <= bytes - (at - base))
    }

    /// Whether `[at, at + len)` touches the pool at either address.
    pub fn touches(&self, at: usize, len: usize) -> bool {
        [self.base, self.card].iter().any(|&base| at < base + self.bytes() && at.saturating_add(len.max(1)) > base)
    }
}

/// What the title's globals say, if it is a pool: a base on 64 KiB, 1 to
/// 4,096 blocks of 64 KiB to 16 MiB each, on 64 KiB.
pub fn plausible(base: usize, card: usize, blocks: u32, block_bytes: u32, records: usize) -> Option<Pool> {
    const K64: usize = 64 << 10;
    let (blocks, block_bytes) = (blocks as usize, block_bytes as usize);
    let fits = base != 0
        && base.is_multiple_of(K64)
        && records != 0
        && (1..=4096).contains(&blocks)
        && (K64..=16 << 20).contains(&block_bytes)
        && block_bytes.is_multiple_of(K64)
        && base.checked_add(blocks * block_bytes).is_some();
    fits.then_some(Pool { base, card: if card == 0 { base } else { card }, blocks, block_bytes, records })
}

/// How a block stood over one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// Taken in the frame (its count of takes moved).
    Taken = 0,
    /// Held by a context at the frame's beginning or end, not taken in it.
    Held = 1,
    /// Neither: given back, waiting for its fence or free.
    Idle = 2,
}

/// What a block was over the frame from `was` to `now`.
pub fn over(was: &Record, now: &Record) -> Over {
    if was.taken != now.taken {
        Over::Taken
    } else if was.state == IN_USE || now.state == IN_USE {
        Over::Held
    } else {
        Over::Idle
    }
}

/// One number for the bytes of a line (64-bit words mixed; the tail's bytes
/// one by one).
pub fn mix(bytes: &[u8]) -> u64 {
    const K: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut h = bytes.len() as u64;
    let mut words = bytes.chunks_exact(8);
    for w in &mut words {
        h = (h.rotate_left(27) ^ u64::from_le_bytes(w.try_into().unwrap_or([0; 8]))).wrapping_mul(K);
    }
    for &b in words.remainder() {
        h = (h.rotate_left(9) ^ u64::from(b)).wrapping_mul(K);
    }
    h ^ h >> 29
}

#[cfg(feature = "diagnostics")]
pub(crate) use census::{deferred_fill, faulted, fill_batch, filled, frame, guard_asked, refresh_step, say};

#[cfg(feature = "diagnostics")]
mod census {
    use super::{FREE, IN_USE, Over, Pool, Record, mix, over, pool, read_into, records};
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
    use std::sync::{Mutex, OnceLock};

    /// The bytes of a line the pool's changes are counted by.
    const LINE: usize = 64;
    /// The most lines kept (a larger pool is counted by longer lines).
    const MOST_LINES: usize = 1 << 20;
    /// The most fills noted when they are recorded (more are counted as not
    /// noted).
    const MOST_NOTED: usize = 64 << 10;

    pub(super) fn asked() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| {
            // Read once, here: the census of the title's frame allocator.
            let on = std::env::var("VICTORY_ALLOC_CENSUS").is_ok_and(|v| v.trim() == "1");
            if on {
                tracing::warn!(
                    "allocator census (VICTORY_ALLOC_CENSUS): the title's pool of frame blocks is read at every present; with VICTORY_COPY_CHANGES the window's record \
                     says what of the pool's bytes that changed lay in blocks taken in the frame, and what the layer does with the pool's memory"
                );
            }
            on
        })
    }

    static ON_NOW: AtomicBool = AtomicBool::new(false);

    pub(super) fn found(found: bool) {
        ON_NOW.store(asked() && found, Relaxed);
    }

    #[inline]
    fn on() -> bool {
        ON_NOW.load(Relaxed)
    }

    /// The pool known at the last present, for the paths that run thousands
    /// of times a frame: base, card base, bytes, bytes of a block, records.
    static QUICK: [AtomicUsize; 5] = [const { AtomicUsize::new(0) }; 5];

    fn quick() -> Option<Pool> {
        let q = |i: usize| QUICK[i].load(Relaxed);
        (q(2) != 0).then(|| Pool { base: q(0), card: q(1), blocks: q(2) / q(3).max(1), block_bytes: q(3), records: q(4) })
    }

    fn record(pool: &Pool, block: usize) -> Option<Record> {
        let mut out = Record::default();
        // SAFETY: as in [`records`], one record.
        let read = unsafe { read_into((&raw mut out).cast(), pool.records + block * size_of::<Record>(), size_of::<Record>()) };
        read.then_some(out)
    }

    /// What is kept of a window.
    #[derive(Default, Clone, Debug, PartialEq)]
    pub(crate) struct Window {
        /// Frames counted (a frame and the one before both read).
        pub(crate) frames: u64,
        /// Takes; blocks taken at least once in their frame; held over a
        /// frame; idle.
        pub(crate) takes: u64,
        pub(crate) blocks: [u64; 3],
        /// The most blocks taken in one frame.
        pub(crate) most_taken: u64,
        /// At the presents: blocks a context holds, blocks waiting for a
        /// fence, free blocks.
        pub(crate) standing: [u64; 3],
        /// Bytes in lines that changed, by [`Over`]; and the lines read.
        pub(crate) changed: [u64; 3],
        pub(crate) read: u64,
        /// Frames whose lines could not be read.
        pub(crate) unread: u64,
        /// By block: takes, and bytes that changed while it was idle.
        pub(crate) by_block: Vec<(u64, u64)>,
        /// Fills at submission out of the pool, their bytes; out of other
        /// memory, their bytes.
        pub(crate) fills: [u64; 4],
        /// Of the fills out of the pool: noted when recorded and the same
        /// bytes then; other bytes then; not noted; the block taken again
        /// between; the block held, waiting for a fence, free at the fill.
        pub(crate) early: [u64; 4],
        pub(crate) at_fill: [u64; 3],
        /// Refresh steps that name the pool's memory, and those of a copy in
        /// place.
        pub(crate) refresh_steps: [u64; 2],
    }

    /// The census itself (one for the process; tests make their own).
    #[derive(Default)]
    pub(crate) struct Census {
        /// The records at the last present.
        was: Vec<Record>,
        /// The lines' numbers at the last present of the window (empty: none).
        lines: Vec<u32>,
        pub(crate) window: Window,
        /// The contexts seen holding a block.
        owners: HashSet<usize>,
        /// Whether the window was on at the last present.
        noting: bool,
    }

    impl Census {
        /// A present: the records as they stand, and (inside a window) the
        /// numbers of the pool's lines, `line` bytes each.
        pub(crate) fn present(&mut self, now: Vec<Record>, lines: Option<Vec<u32>>, line: usize, block_bytes: usize, noting: bool) {
            if noting && !self.noting {
                self.window = Window { by_block: vec![(0, 0); now.len()], ..Window::default() };
                self.owners.clear();
                self.lines.clear();
            }
            self.noting = noting;
            if !noting {
                self.lines.clear();
                self.was = now;
                return;
            }
            let w = &mut self.window;
            for r in &now {
                w.standing[match r.state {
                    IN_USE => 0,
                    FREE => 2,
                    _ => 1,
                }] += 1;
                if r.owner != 0 {
                    self.owners.insert(r.owner);
                }
            }
            if self.was.len() == now.len() {
                let stood: Vec<Over> = self.was.iter().zip(&now).map(|(was, now)| over(was, now)).collect();
                let per = (block_bytes / line.max(1)).max(1);
                match (&lines, self.lines.len()) {
                    (Some(lines), n) if n == lines.len() && n != 0 => {
                        w.frames += 1;
                        let mut taken = 0;
                        for (i, (was, now)) in self.was.iter().zip(&now).enumerate() {
                            let takes = u64::from(now.taken.wrapping_sub(was.taken));
                            w.takes += takes;
                            w.blocks[stood[i] as usize] += 1;
                            taken += u64::from(takes != 0);
                            w.by_block[i].0 += takes;
                        }
                        w.most_taken = w.most_taken.max(taken);
                        for (i, (a, b)) in self.lines.iter().zip(lines).enumerate() {
                            if a != b {
                                let block = (i / per).min(now.len() - 1);
                                w.changed[stood[block] as usize] += line as u64;
                                if stood[block] == Over::Idle {
                                    w.by_block[block].1 += line as u64;
                                }
                            }
                        }
                        w.read += (lines.len() * line) as u64;
                    }
                    (None, _) => w.unread += 1,
                    _ => {}
                }
            }
            self.lines = lines.unwrap_or_default();
            self.was = now;
        }
    }

    static CENSUS: Mutex<Option<Census>> = Mutex::new(None);

    fn with<R>(f: impl FnOnce(&mut Census) -> R) -> R {
        let mut census = CENSUS.lock().unwrap_or_else(|e| e.into_inner());
        f(census.get_or_insert_with(Census::default))
    }

    /// The bytes of a line for a pool of `bytes`.
    pub(crate) fn line_for(bytes: usize) -> usize {
        let mut line = LINE;
        while bytes / line > MOST_LINES {
            line *= 2;
        }
        line
    }

    /// The numbers of the pool's lines, read block by block through a copy
    /// that survives a page that is not there.
    fn lines(pool: &Pool, line: usize) -> Option<Vec<u32>> {
        let mut out = Vec::with_capacity(pool.bytes() / line);
        let mut block = vec![0u8; pool.block_bytes];
        for i in 0..pool.blocks {
            // SAFETY: a block of the title's pool into a vector as long.
            if !unsafe { read_into(block.as_mut_ptr(), pool.base + i * pool.block_bytes, pool.block_bytes) } {
                return None;
            }
            out.extend(block.chunks_exact(line).map(|l| mix(l) as u32));
        }
        Some(out)
    }

    /// A present ended (`crate::queue`).
    pub(crate) fn frame() {
        if !on() {
            return;
        }
        BATCHES[2].fetch_add(1, Relaxed);
        let Some(pool) = pool() else { return };
        for (cell, v) in QUICK.iter().zip([pool.base, pool.card, pool.bytes(), pool.block_bytes, pool.records]) {
            cell.store(v, Relaxed);
        }
        let Some(now) = records(&pool) else { return };
        let noting = crate::copychanges::on();
        let line = line_for(pool.bytes());
        let lines = if noting { lines(&pool, line) } else { None };
        with(|c| c.present(now, lines, line, pool.block_bytes, noting));
        if !noting {
            *NOTED.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    /// Fills noted when they were recorded, by where they go: the number of
    /// their source's bytes then, and the takes of the block then.
    static NOTED: Mutex<Option<HashMap<usize, (u64, u32)>>> = Mutex::new(None);
    /// Fills at submission: out of the pool, their bytes, out of other
    /// memory, their bytes; the same bytes as when recorded, other bytes,
    /// not noted, the block taken again between; the block held, waiting,
    /// free at the fill; refresh steps naming the pool, in place.
    static COUNTS: [std::sync::atomic::AtomicU64; 13] = [const { std::sync::atomic::AtomicU64::new(0) }; 13];
    /// Fills whose bytes were other at submission than when recorded: the
    /// first few (source, bytes, the block's state at the fill).
    static OTHER: Mutex<Vec<(usize, usize, u64)>> = Mutex::new(Vec::new());

    /// The number of `len` bytes at `src`, read through the copy that
    /// survives a page that is not there.
    fn number_at(src: usize, len: usize) -> Option<u64> {
        let mut buffer = [0u8; 4096];
        let (mut h, mut done) = (len as u64, 0);
        while done < len {
            let n = (len - done).min(buffer.len());
            // SAFETY: title memory into a buffer of ours that holds `n`.
            if !unsafe { read_into(buffer.as_mut_ptr(), src + done, n) } {
                return None;
            }
            h = h.rotate_left(17) ^ mix(&buffer[..n]);
            done += n;
        }
        Some(h)
    }

    /// A fill of `len` bytes of title memory at `src` into upload memory at
    /// `dst` was recorded (it is done when the list is submitted).
    pub(crate) fn deferred_fill(dst: usize, src: usize, len: usize) {
        if !on() || !crate::copychanges::on() {
            return;
        }
        let Some(pool) = quick() else { return };
        let Some(block) = pool.block_of(src, len) else { return };
        let (Some(number), Some(record)) = (number_at(src, len), record(&pool, block)) else { return };
        let mut noted = NOTED.lock().unwrap_or_else(|e| e.into_inner());
        let noted = noted.get_or_insert_with(HashMap::new);
        if noted.len() < MOST_NOTED {
            noted.insert(dst, (number, record.taken));
        }
    }

    /// The fill recorded for `dst` is done now, at submission.
    pub(crate) fn filled(dst: usize, src: usize, len: usize) {
        if !on() || !crate::copychanges::on() {
            return;
        }
        let Some(pool) = quick() else { return };
        let Some(block) = pool.block_of(src, len) else {
            COUNTS[2].fetch_add(1, Relaxed);
            COUNTS[3].fetch_add(len as u64, Relaxed);
            return;
        };
        COUNTS[0].fetch_add(1, Relaxed);
        COUNTS[1].fetch_add(len as u64, Relaxed);
        let now = record(&pool, block).unwrap_or_default();
        COUNTS[match now.state {
            IN_USE => 8,
            FREE => 10,
            _ => 9,
        }]
        .fetch_add(1, Relaxed);
        let noted = NOTED.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|noted| noted.remove(&dst));
        match (noted, number_at(src, len)) {
            (Some((then, taken)), Some(number)) => {
                if taken != now.taken {
                    COUNTS[7].fetch_add(1, Relaxed);
                }
                if then == number {
                    COUNTS[4].fetch_add(1, Relaxed);
                } else {
                    COUNTS[5].fetch_add(1, Relaxed);
                    let mut other = OTHER.lock().unwrap_or_else(|e| e.into_inner());
                    if other.len() < 32 {
                        other.push((src, len, now.state));
                    }
                }
            }
            _ => {
                COUNTS[6].fetch_add(1, Relaxed);
            }
        }
    }

    /// Since the last window's end: nanoseconds the submitting thread spent
    /// in its batches of fills, the fills in them, and the presents.
    static BATCHES: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];

    /// A batch of `fills` fills of a submission took `ns`.
    pub(crate) fn fill_batch(ns: u64, fills: usize) {
        if on() {
            BATCHES[0].fetch_add(ns, Relaxed);
            BATCHES[1].fetch_add(fills as u64, Relaxed);
        }
    }

    /// A refresh step of a submission names `[address, address + len)`.
    pub(crate) fn refresh_step(address: usize, len: usize, in_place: bool) {
        if !on() || !crate::copychanges::on() {
            return;
        }
        if quick().is_some_and(|pool| pool.touches(address, len)) {
            COUNTS[11].fetch_add(1, Relaxed);
            COUNTS[12].fetch_add(u64::from(in_place), Relaxed);
        }
    }

    /// Write faults of the title's on guarded pages of the pool, by the
    /// instruction.
    static FAULTS: Mutex<Option<HashMap<usize, u64>>> = Mutex::new(None);

    /// A write at `at` by the instruction at `ip` faulted on a guarded block.
    pub(crate) fn faulted(at: usize, ip: usize) {
        if !on() || !crate::copychanges::on() {
            return;
        }
        if quick().is_some_and(|pool| pool.touches(at, 1)) {
            *FAULTS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).entry(ip).or_insert(0) += 1;
        }
    }

    /// Askings of the guards about view memory that touched the pool, by
    /// the range asked about.
    static GUARD_ASKS: Mutex<Option<HashMap<(usize, usize), u64>>> = Mutex::new(None);

    /// The guards are asked about the view memory `[start, end)`.
    pub(crate) fn guard_asked(start: usize, end: usize) {
        if !on() || !crate::copychanges::on() {
            return;
        }
        if quick().is_some_and(|pool| pool.touches(start, end.saturating_sub(start))) {
            let mut asks = GUARD_ASKS.lock().unwrap_or_else(|e| e.into_inner());
            let asks = asks.get_or_insert_with(HashMap::new);
            if asks.len() < 4096 || asks.contains_key(&(start, end)) {
                *asks.entry((start, end)).or_insert(0) += 1;
            }
        }
    }

    /// The window of the copy changes record ended after `frames`: what the
    /// pool did in it, logged (and written to `<file>.alloc.tsv`).
    pub(crate) fn say(frames: u64, file: Option<&str>) {
        if !on() {
            return;
        }
        let Some(pool) = pool() else {
            tracing::warn!("allocator census (VICTORY_ALLOC_CENSUS): the title's pool is not set up, or its globals are not a pool's");
            return;
        };
        let (mut w, owners) = with(|c| (std::mem::take(&mut c.window), c.owners.len()));
        let counts: Vec<u64> = COUNTS.iter().map(|c| c.swap(0, Relaxed)).collect();
        w.fills = [counts[0], counts[1], counts[2], counts[3]];
        w.early = [counts[4], counts[5], counts[6], counts[7]];
        w.at_fill = [counts[8], counts[9], counts[10]];
        w.refresh_steps = [counts[11], counts[12]];
        let other = std::mem::take(&mut *OTHER.lock().unwrap_or_else(|e| e.into_inner()));
        let mut faults: Vec<(usize, u64)> = FAULTS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default().into_iter().collect();
        faults.sort_unstable_by_key(|f| std::cmp::Reverse(f.1));
        let f = w.frames.max(1) as f64;
        let all = frames.max(1) as f64;
        let kb = |bytes: u64, by: f64| bytes as f64 / 1024.0 / by;
        // What of the layer's holds the pool's memory.
        let held = |at: usize| match crate::shadow::peek(at as u64, 1) {
            Some(s) if s.in_place() => "a copy in place",
            Some(_) => "a host copy",
            None => "no title buffer's copy",
        };
        let views: Vec<String> = crate::inplace::pages_of(pool.base).iter().map(|v| format!("{v:#x}")).collect();
        tracing::warn!(
            "allocator census (VICTORY_ALLOC_CENSUS): the title's pool: {} blocks of {} KiB ({:.1} MiB) written at {:#x}, told to the card at {:#x}; its first page is \
             shown at [{}]; there the layer has {} (where written) and {} (where told); {} contexts held blocks at the window's presents",
            pool.blocks,
            pool.block_bytes >> 10,
            pool.bytes() as f64 / (1 << 20) as f64,
            pool.base,
            pool.card,
            views.join(", "),
            held(pool.base),
            held(pool.card),
            owners,
        );
        let changed: u64 = w.changed.iter().sum();
        tracing::warn!(
            "allocator census over {} frames ({} of the window's {frames} counted; {} whose lines could not be read): per frame {:.1} takes of {:.1} blocks ({:.1} KB; the most in \
             one frame {}), {:.1} blocks held over the frame and not taken, {:.1} idle; at the presents {:.1} held, {:.1} waiting for a fence, {:.1} free. Of the pool's \
             bytes, {:.1} KB a frame lay in lines that changed between two presents: {:.1} KB ({:.1} %) in blocks taken in that frame, {:.1} KB ({:.1} %) in blocks held \
             over it, {:.1} KB ({:.1} %) in idle blocks",
            w.frames,
            w.frames,
            w.unread,
            w.takes as f64 / f,
            w.blocks[0] as f64 / f,
            w.blocks[0] as f64 * (pool.block_bytes >> 10) as f64 / f,
            w.most_taken,
            w.blocks[1] as f64 / f,
            w.blocks[2] as f64 / f,
            w.standing[0] as f64 / (f + 1.0),
            w.standing[1] as f64 / (f + 1.0),
            w.standing[2] as f64 / (f + 1.0),
            kb(changed, f),
            kb(w.changed[0], f),
            100.0 * w.changed[0] as f64 / changed.max(1) as f64,
            kb(w.changed[1], f),
            100.0 * w.changed[1] as f64 / changed.max(1) as f64,
            kb(w.changed[2], f),
            100.0 * w.changed[2] as f64 / changed.max(1) as f64,
        );
        tracing::warn!(
            "allocator census, what the layer does with the pool's memory, per frame of the window: {:.0} fills of upload memory read out of it at submission ({:.1} KB) and \
             {:.0} out of other memory ({:.1} KB); of the pool's: {:.1} held the same bytes when they were recorded, {:.2} held other bytes then, {:.1} were not noted \
             when recorded, {:.2} came from a block taken again between; at the fill the block was held by a context in {:.1}, waiting for a fence in {:.1}, free in {:.2}; \
             {:.1} refresh steps named the pool's memory ({:.1} of a copy in place); {:.1} write faults on its guarded pages",
            w.fills[0] as f64 / all,
            kb(w.fills[1], all),
            w.fills[2] as f64 / all,
            kb(w.fills[3], all),
            w.early[0] as f64 / all,
            w.early[1] as f64 / all,
            w.early[2] as f64 / all,
            w.early[3] as f64 / all,
            w.at_fill[0] as f64 / all,
            w.at_fill[1] as f64 / all,
            w.at_fill[2] as f64 / all,
            w.refresh_steps[0] as f64 / all,
            w.refresh_steps[1] as f64 / all,
            faults.iter().map(|f| f.1).sum::<u64>() as f64 / all,
        );
        let batches: Vec<u64> = BATCHES.iter().map(|c| c.swap(0, Relaxed)).collect();
        let presents = batches[2].max(1) as f64;
        tracing::warn!(
            "allocator census: since the window before this one ({} presents) the submitting thread's batches of fills took {:.2} ms a frame for {:.0} fills a frame",
            batches[2],
            batches[0] as f64 / 1e6 / presents,
            batches[1] as f64 / presents,
        );
        let image = crate::callers::title();
        let site = |ip: usize| match image {
            Some((base, size)) if ip >= base && ip - base < size => format!("title+{:#x}", ip - base),
            _ => format!("{ip:#x}"),
        };
        for &(ip, n) in faults.iter().take(12) {
            tracing::warn!("allocator census: {:.2} write faults a frame on the pool's pages by the instruction at {}", n as f64 / all, site(ip));
        }
        let mut asks: Vec<((usize, usize), u64)> = GUARD_ASKS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default().into_iter().collect();
        asks.sort_unstable_by_key(|a| std::cmp::Reverse(a.1));
        tracing::warn!(
            "allocator census: the guards were asked about view memory that touches the pool {:.1} times a frame, in {} different ranges",
            asks.iter().map(|a| a.1).sum::<u64>() as f64 / all,
            asks.len()
        );
        for &((start, end), n) in asks.iter().take(12) {
            tracing::warn!("allocator census: {:.2} askings a frame of the guards about {start:#x}+{:#x}", n as f64 / all, end - start);
        }
        for &(src, len, state) in &other {
            tracing::warn!(
                "allocator census: a fill of {len:#x} bytes at {src:#x} held other bytes at submission than when it was recorded (the block's word at +0x18 then: {state:#x})"
            );
        }
        let Some(file) = file else { return };
        let mut out = String::from("block\taddress\ttakes\tidle_changed_bytes\n");
        for (i, &(takes, idle)) in w.by_block.iter().enumerate() {
            out.push_str(&format!("{i}\t{:#x}\t{takes}\t{idle}\n", pool.base + i * pool.block_bytes));
        }
        out.push_str("guards_asked_about\tbytes\taskings\n");
        for &((start, end), n) in &asks {
            out.push_str(&format!("{start:#x}\t{:#x}\t{n}\n", end - start));
        }
        out.push_str("fault_site\tfaults\n");
        for &(ip, n) in &faults {
            out.push_str(&format!("{}\t{n}\n", site(ip)));
        }
        if let Err(e) = std::fs::write(format!("{file}.alloc.tsv"), out) {
            tracing::warn!("allocator census: {file}.alloc.tsv not written: {e}");
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn rec(state: u64, taken: u32, owner: usize) -> Record {
            Record { state, taken, owner, ..Record::default() }
        }

        /// Three blocks over two frames of a window: one taken in the frame,
        /// one held over it, one idle; the lines that changed are counted to
        /// the block they lie in, and an idle block's are kept by block.
        #[test]
        fn changed_lines_are_counted_by_how_their_block_stood() {
            let mut c = Census::default();
            let (line, block) = (64, 256);
            // Outside the window: only the records are kept.
            c.present(vec![rec(FREE, 4, 0), rec(IN_USE, 7, 0x1000), rec(0x0400_0000_0000_0123, 2, 0)], None, line, block, false);
            assert_eq!(c.window, Window::default());
            // The window's first present: the lines to compare with.
            let was = vec![1u32, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
            c.present(vec![rec(FREE, 4, 0), rec(IN_USE, 7, 0x1000), rec(0x0400_0000_0000_0123, 2, 0)], Some(was.clone()), line, block, true);
            assert_eq!(c.window.frames, 0, "nothing to compare with yet");
            assert_eq!(c.window.standing, [1, 1, 1]);
            // Block 0 is taken (twice), block 1 is still held, block 2 idle:
            // two lines change in block 0, one in block 1, one in block 2.
            let mut now = was;
            now[0] = 100;
            now[3] = 101;
            now[5] = 102;
            now[11] = 103;
            c.present(vec![rec(IN_USE, 6, 0x2000), rec(IN_USE, 7, 0x1000), rec(FREE, 2, 0)], Some(now.clone()), line, block, true);
            let w = &c.window;
            assert_eq!((w.frames, w.takes, w.blocks, w.most_taken), (1, 2, [1, 1, 1], 1));
            assert_eq!(w.changed, [128, 64, 64]);
            assert_eq!(w.by_block, vec![(2, 0), (0, 0), (0, 64)]);
            assert_eq!(w.read, 12 * 64);
            assert_eq!(c.owners.len(), 2);
            // A frame whose lines could not be read is counted as such, and
            // the next has nothing to compare with.
            c.present(vec![rec(IN_USE, 6, 0x2000), rec(IN_USE, 7, 0x1000), rec(FREE, 2, 0)], None, line, block, true);
            c.present(vec![rec(IN_USE, 6, 0x2000), rec(IN_USE, 7, 0x1000), rec(FREE, 2, 0)], Some(now), line, block, true);
            assert_eq!((c.window.frames, c.window.unread), (1, 1));
            // The window ends and a new one begins: counted afresh.
            c.present(vec![rec(FREE, 6, 0)], None, line, block, false);
            c.present(vec![rec(FREE, 6, 0)], Some(vec![1, 2, 3, 4]), line, block, true);
            assert_eq!(c.window.frames, 0);
            assert_eq!(c.window.by_block, vec![(0, 0)]);
        }

        #[test]
        fn a_large_pool_is_counted_by_longer_lines() {
            assert_eq!(line_for(8 << 20), 64);
            assert_eq!(line_for(64 << 20), 64);
            assert_eq!(line_for(128 << 20), 128);
            assert_eq!(line_for(1 << 30), 1024);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The record is as the title's code lays it out.
    #[test]
    fn the_record_is_laid_out_as_the_title_has_it() {
        assert_eq!(size_of::<Record>(), 0x58);
        assert_eq!(std::mem::offset_of!(Record, memory), 0x10);
        assert_eq!(std::mem::offset_of!(Record, state), 0x18);
        assert_eq!(std::mem::offset_of!(Record, uses), 0x20);
        assert_eq!(std::mem::offset_of!(Record, taken), 0x24);
        assert_eq!(std::mem::offset_of!(Record, queue), 0x28);
        assert_eq!(std::mem::offset_of!(Record, next), 0x30);
        assert_eq!(std::mem::offset_of!(Record, owner), 0x40);
        assert_eq!(std::mem::offset_of!(Record, trailer), 0x48);
        assert_eq!(std::mem::offset_of!(Record, frame), 0x50);
        assert_eq!(std::mem::offset_of!(Record, flags), 0x54);
    }

    #[test]
    fn only_a_pool_is_believed() {
        let pool = plausible(0x3461_0000, 0x3461_0000, 32, 0x4_0000, 0x1_0000).unwrap();
        assert_eq!(pool.bytes(), 8 << 20);
        assert_eq!(pool.block_of(0x3461_0000, 16), Some(0));
        assert_eq!(pool.block_of(0x3461_0000 + 0x4_0000 * 31 + 0x3_fff0, 16), Some(31));
        assert_eq!(pool.block_of(0x3461_0000 + (8 << 20), 16), None);
        assert!(pool.touches(0x3460_fff0, 0x20) && !pool.touches(0x3460_fff0, 0x10));
        // Told to the card at another address: either finds the block.
        let pool = plausible(0x1_3461_0000, 0x3461_0000, 32, 0x4_0000, 0x1_0000).unwrap();
        assert_eq!(pool.block_of(0x3465_0010, 16), Some(1));
        assert_eq!(pool.block_of(0x1_3465_0010, 16), Some(1));
        assert!(plausible(0, 0, 32, 0x4_0000, 0x1_0000).is_none(), "not set up");
        assert!(plausible(0x3461_0100, 0, 32, 0x4_0000, 0x1_0000).is_none(), "a base off 64 KiB");
        assert!(plausible(0x3461_0000, 0, 0, 0x4_0000, 0x1_0000).is_none());
        assert!(plausible(0x3461_0000, 0, 32, 0x1234, 0x1_0000).is_none());
        assert!(plausible(0x3461_0000, 0, 32, 0x4_0000, 0).is_none());
    }

    /// Globals as the title's image holds them, and what is read of them;
    /// only a range wholly in the pool is the pool's.
    #[test]
    fn the_pool_is_read_from_the_titles_words_and_holds_only_what_lies_in_it() {
        let (base, card, records, blocks, block_bytes) = (0x3461_0000usize, 0x1_3461_0000usize, 0x7000_0000usize, 108u32, 0x4_0000u32);
        let g = Globals {
            base: &raw const base as usize,
            records: &raw const records as usize,
            blocks: &raw const blocks as usize,
            block_bytes: &raw const block_bytes as usize,
            card_base: &raw const card as usize,
        };
        // SAFETY: the five words above.
        let pool = unsafe { read(&g) }.unwrap();
        assert_eq!(pool, Pool { base, card, blocks: 108, block_bytes: 0x4_0000, records });
        assert_eq!(pool.bytes(), 27 << 20);
        let end = base + pool.bytes();
        assert!(pool.holds(base, 16) && pool.holds(end - 16, 16) && pool.holds(card + 0x1234, 0x230));
        assert!(!pool.holds(end - 16, 17), "past the pool's end");
        assert!(!pool.holds(base - 1, 16) && !pool.holds(end, 1) && !pool.holds(base, 0));
        assert!(!pool.holds(base, usize::MAX));
        let nothing = 0usize;
        // SAFETY: as above, with a base that is not set yet.
        assert!(unsafe { read(&Globals { base: &raw const nothing as usize, ..g }) }.is_none());
    }

    /// What the heap's fallback is told was written: the blocks taken since
    /// it last asked, those held now and those held then; all of them the
    /// first time.
    #[test]
    fn the_blocks_taken_or_held_since_the_last_asking_are_the_written_ones() {
        let r = |state, taken| Record { state, taken, ..Record::default() };
        let waiting = 0x0400_0000_0000_0007;
        let now = [r(waiting, 3), r(waiting, 5), r(IN_USE, 9), r(FREE, 1), r(waiting, 2)];
        // Nothing known of before: every block.
        let (ranges, seen) = moved(0x2_0000, &[], &now);
        assert_eq!(ranges, [(0, 0xa_0000)]);
        assert_eq!(seen, [(3, false), (5, false), (9, true), (1, false), (2, false)]);
        // Nothing taken since: only the block that was held then (it went on
        // being written after the look).
        let (ranges, seen) = moved(0x2_0000, &seen, &[r(waiting, 3), r(waiting, 5), r(waiting, 9), r(FREE, 1), r(waiting, 2)]);
        assert_eq!(ranges, [(0x4_0000, 0x6_0000)]);
        // Blocks 0 and 1 taken again, block 4 held now: two runs.
        let (ranges, seen) = moved(0x2_0000, &seen, &[r(waiting, 4), r(waiting, 6), r(waiting, 9), r(FREE, 1), r(IN_USE, 3)]);
        assert_eq!(ranges, [(0, 0x4_0000), (0x8_0000, 0xa_0000)]);
        assert_eq!(seen[4], (3, true));
        // Nothing moved, but block 4 was held at the last look.
        let (ranges, _) = moved(0x2_0000, &seen, &[r(waiting, 4), r(waiting, 6), r(waiting, 9), r(FREE, 1), r(waiting, 3)]);
        assert_eq!(ranges, [(0x8_0000, 0xa_0000)]);
    }

    #[test]
    fn a_block_is_taken_held_or_idle_over_a_frame() {
        let r = |state, taken| Record { state, taken, ..Record::default() };
        assert_eq!(over(&r(FREE, 3), &r(IN_USE, 4)), Over::Taken);
        assert_eq!(over(&r(IN_USE, 3), &r(0x0400_0000_0000_0001, 3)), Over::Held);
        assert_eq!(over(&r(0x0400_0000_0000_0001, 3), &r(FREE, 3)), Over::Idle);
        // Taken and given back inside the frame: taken.
        assert_eq!(over(&r(FREE, 3), &r(0x0400_0000_0000_0002, 4)), Over::Taken);
    }

    #[test]
    fn a_line_has_another_number_when_a_byte_changes() {
        let mut line = [0u8; 64];
        let zero = mix(&line);
        line[63] = 1;
        assert_ne!(mix(&line), zero);
        line[63] = 0;
        line[0] = 0x80;
        assert_ne!(mix(&line), zero);
        assert_ne!(mix(&[0u8; 24]), mix(&[0u8; 16]));
        assert_ne!(mix(&[1, 2, 3]), mix(&[1, 2, 4]));
    }
}
