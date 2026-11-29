//! The title's buffer lock and unlock, as the layer is told of them, and
//! their census (`VICTORY_LOCK_CENSUS=1` with `VICTORY_COPY_CHANGES`; builds
//! with diagnostics; off unless set).
//!
//! The title writes its buffers the way a PC renderer does: it locks, writes
//! and unlocks. Its lock (title+0x5121690, reached from the rotating lock at
//! title+0x5121550 too) fills a record of 0x40 bytes ([`Record`]) with the
//! address to write at and the buffer's size: for a buffer that is a
//! resource of the layer's it calls the resource's `Map` (the method at
//! +0x40), for one that is only memory it takes the address from the title's
//! own description. Its unlock (title+0x4e8abe0) hands a resource back with
//! `Unmap` (the method at +0x48) and a written range if the caller gave one,
//! and does nothing for memory. `victory-loader`'s `port_locks` has the two
//! places and the patches that make the lock call [`locked`] as it returns
//! and the unlock call [`unlocked`] as it begins.
//!
//! The census answers, for one window of the copy changes record
//! (`crate::copychanges`), what the unlock would tell a renderer that
//! believed it: of the bytes that really differed in what the refreshes
//! took, how many lay in a range unlocked since the copy was last looked at,
//! in one unlocked in the three frames before, under a lock that is open
//! now or in a resource mapped in the last two frames, in a resource mapped
//! for longer (mapped once and written for ever), and how many under none of
//! them; which places of the title
//! unlock how much, and how much of it differed; and (with
//! `VICTORY_COPY_WRITERS`) which instructions write outside any lock of
//! their thread.
//!
//! Nothing the title or the card sees changes: the hooks only note.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// The title's lock record, as its lock fills it and its unlock gets it
/// (read in the title's code at title+0x5121690 and title+0x4e8abe0).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Record {
    /// +0x00: where the caller writes.
    pub at: usize,
    /// +0x08, +0x0c: for a texture its pitches; some callers of a buffer's
    /// lock put the bytes they mean to write here.
    pub stated: [u32; 2],
    /// +0x10: the resource `Unmap` is called on at the unlock; 0 for memory
    /// that is no resource (the unlock does nothing then).
    pub resource: usize,
    /// +0x18: the bytes of the buffer (elements times their size).
    pub size: u32,
    pub unused: u32,
    /// +0x20, +0x28: the written range for `Unmap`, from the start of the
    /// resource; given only if the end is not 0.
    pub written: [usize; 2],
    /// +0x30: the title's description of the buffer.
    pub description: usize,
    /// +0x38: the subresource.
    pub sub: u32,
    /// +0x3c: 1 as most callers set it, 2 from the rotating lock.
    pub kind: u8,
}

/// Whether the launcher is to patch the title's lock and unlock.
pub fn wanted() -> bool {
    #[cfg(feature = "diagnostics")]
    return census::asked();
    #[cfg(not(feature = "diagnostics"))]
    false
}

/// Where [`locked`] and [`unlocked`] are, for
/// `victory_loader::port_locks::apply`.
pub fn lock_hook() -> usize {
    locked as *const () as usize
}
pub fn unlock_hook() -> usize {
    unlocked as *const () as usize
}

static HOOKED: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];

/// Told by the launcher: the title's lock and unlock call the hooks.
pub fn hooked(lock: bool, unlock: bool) {
    HOOKED[0].store(lock, Relaxed);
    HOOKED[1].store(unlock, Relaxed);
}

/// The title's lock returns, with its record filled; `ok`: it succeeded.
pub extern "system" fn locked(record: *const Record, ok: u8) {
    // An owned buffer or texture is taken back until its unlock (`crate::ownres`).
    if ok != 0 && !record.is_null() && crate::ownres::wanted() {
        // SAFETY: as below.
        crate::ownres::locked(unsafe { record.read_unaligned() }.description);
    }
    // Tiled-heap memory the title locks it writes on the processor: it stays
    // on the old path (`crate::owntex`; Bink's video planes are locked once,
    // at title+0x442f760, before it writes them every frame).
    #[cfg(windows)]
    if ok != 0 && !record.is_null() && crate::owntex::on() {
        // SAFETY: as below.
        let r = unsafe { record.read_unaligned() };
        crate::owntex::locked(r.at, r.size as usize, r.description);
    }
    // A lock of the pool of unordered-access buffers is a touch (`crate::cardua`).
    if ok != 0 && !record.is_null() && crate::cardua::wanted() {
        // SAFETY: as below.
        let r = unsafe { record.read_unaligned() };
        crate::cardua::locked(r.at, r.size as usize);
        // (The check of the pool's live read, `crate::ownheap`: a lock is a write to come.)
        crate::ownheap::locked(r.at as u64, u64::from(r.size), r.kind);
        // (The heap form's buffers, by the lock's kind: `crate::uaheap`.)
        crate::uaheap::locked(r.at, r.size as usize, r.kind);
    }
    // A buffer the title locks is one it writes (`crate::port_classes`).
    if ok != 0 && !record.is_null() && crate::port_classes::any() {
        // SAFETY: the title's lock returns with its record, which lies on
        // the caller's stack.
        let r = unsafe { record.read_unaligned() };
        if r.at != 0 && r.size != 0 {
            crate::port_classes::locked(r.at, r.size as usize);
        }
    }
    #[cfg(feature = "diagnostics")]
    census::locked(record, ok != 0);
}

/// The title's unlock begins, with its record; `caller` is where the unlock
/// returns to.
pub extern "system" fn unlocked(record: *const Record, caller: usize) {
    if !record.is_null() && crate::ownres::wanted() {
        // SAFETY: the title's unlock begins with its record, on its caller's stack.
        crate::ownres::unlocked(unsafe { record.read_unaligned() }.description);
    }
    #[cfg(feature = "diagnostics")]
    census::unlocked(record, caller);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (record, caller);
}

#[cfg(feature = "diagnostics")]
pub(crate) use census::{Seg, cover, credit, differing_by, frame, mapped, on, say, seq, under_lock, unmapped};

#[cfg(feature = "diagnostics")]
mod census {
    use super::Record;
    use std::cell::Cell;
    use std::collections::{BTreeMap, HashMap};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
    use std::sync::{Mutex, OnceLock};

    /// A range a refresh's bytes lie in: from, to, how it is covered
    /// ([`UNLOCKED`]..[`MAPPED_LONG`]), and the place of the title that
    /// unlocked it (0 for the others).
    pub(crate) type Seg = (usize, usize, u8, usize);
    /// Unlocked since the copy was last looked at.
    pub(crate) const UNLOCKED: u8 = 0;
    /// Unlocked in the frames kept, before the copy was last looked at.
    pub(crate) const UNLOCKED_BEFORE: u8 = 1;
    /// Under a lock of the title's that is open now, or in a resource mapped
    /// now since the last two frames.
    pub(crate) const MAPPED: u8 = 2;
    /// In a resource mapped now for longer.
    pub(crate) const MAPPED_LONG: u8 = 3;

    /// Frames of unlocks kept: this one and the three before.
    const FRAMES: usize = 4;
    /// Unlocked ranges kept of a frame (more are counted and dropped).
    const MOST: usize = 32 << 10;
    /// Ranges from this size on are kept apart (few, and looked at one by one).
    const BIG: usize = 1 << 20;
    /// As a site: an `Unmap` that did not come through the title's unlock.
    const DIRECT: usize = 1;

    pub(super) fn asked() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| {
            // Read once, here: the census of the title's locks.
            let on = std::env::var("VICTORY_LOCK_CENSUS").is_ok_and(|v| v.trim() == "1");
            if on {
                tracing::warn!(
                    "lock census (VICTORY_LOCK_CENSUS): the title's buffer lock and unlock and the layer's Map and Unmap are noted; with VICTORY_COPY_CHANGES \
                     the window's record says what of the bytes that differed lay under them"
                );
                ON_NOW.store(true, Relaxed);
            }
            on
        })
    }

    static ON_NOW: AtomicBool = AtomicBool::new(false);

    /// Whether the census is on.
    #[inline]
    pub(crate) fn on() -> bool {
        ON_NOW.load(Relaxed)
    }

    /// What a place of the title unlocked in a window.
    #[derive(Default, Clone, Debug, PartialEq)]
    pub(crate) struct Site {
        pub(crate) unlocks: u64,
        pub(crate) bytes: u64,
        /// Of memory that is no resource.
        pub(crate) memory: u64,
        /// Unlocks that gave a written range, and its bytes.
        pub(crate) ranged: u64,
        pub(crate) ranged_bytes: u64,
        /// The caller's dword at +8 was the buffer's size; was something else
        /// (not 0).
        pub(crate) stated: [u64; 2],
        /// By the record's byte at +0x3c: 0, 1, 2, others.
        pub(crate) kinds: [u64; 4],
        pub(crate) smallest: u32,
        pub(crate) largest: u32,
        /// One of them.
        pub(crate) one: (usize, u32),
        /// Bytes that differed, found inside what it unlocked.
        pub(crate) differing: u64,
    }

    #[derive(Default)]
    struct Kept {
        /// By (from, number): to, the place.
        small: BTreeMap<(usize, u64), (usize, usize)>,
        /// (from, to, number, the place).
        big: Vec<(usize, usize, u64, usize)>,
    }

    /// The census itself (one for the process; tests make their own).
    #[derive(Default)]
    pub(crate) struct Census {
        /// The unlocked ranges of this frame and the three before.
        kept: [Kept; FRAMES],
        /// Ranges ever kept (the number of the next).
        next: u64,
        frame: u64,
        /// Resources mapped now, by their memory: bytes, maps open, the frame
        /// of the first of them.
        open: BTreeMap<usize, (usize, u32, u64)>,
        /// Locks of the title's open now, by their record: what is locked
        /// (where the card reads it), and the frame.
        locks: HashMap<usize, (Vec<(usize, usize)>, u64)>,
        /// The window: by place.
        sites: HashMap<usize, Site>,
        /// The window: locks, unlocks with nothing locked, ranges dropped for
        /// room, maps, unmaps.
        counts: [u64; 5],
        /// Whether the window was on at the last present.
        noting: bool,
    }

    impl Census {
        /// A range was unlocked at `site`.
        pub(crate) fn told(&mut self, from: usize, to: usize, site: usize) {
            if from >= to {
                return;
            }
            let number = self.next;
            self.next += 1;
            let kept = &mut self.kept[0];
            if kept.small.len() + kept.big.len() >= MOST {
                self.counts[2] += 1;
            } else if to - from >= BIG {
                kept.big.push((from, to, number, site));
            } else {
                kept.small.insert((from, number), (to, site));
            }
        }

        /// A present ended.
        pub(crate) fn frame(&mut self) {
            self.frame += 1;
            self.kept.rotate_right(1);
            self.kept[0] = Kept::default();
            // (A lock whose unlock never came: a caller that gave up.)
            let frame = self.frame;
            self.locks.retain(|_, lock| lock.1 + 2 >= frame);
        }

        pub(crate) fn mapped(&mut self, data: usize, len: usize) {
            self.counts[3] += 1;
            let frame = self.frame;
            let e = self.open.entry(data).or_insert((len, 0, frame));
            e.0 = e.0.max(len);
            e.1 += 1;
        }

        pub(crate) fn unmapped(&mut self, data: usize) {
            self.counts[4] += 1;
            if let Some(e) = self.open.get_mut(&data) {
                e.1 = e.1.saturating_sub(1);
                if e.1 == 0 {
                    self.open.remove(&data);
                }
            }
        }

        /// How `[from, to)` is covered, for a copy last looked at when
        /// `since` ranges had been kept: ranges in order that do not overlap,
        /// each with the best that covers it.
        pub(crate) fn cover(&self, from: usize, to: usize, since: u64) -> Vec<Seg> {
            let mut by: [Vec<(usize, usize, usize)>; 4] = Default::default();
            for kept in &self.kept {
                let near = kept.small.range((from.saturating_sub(BIG), 0)..(to, 0)).map(|(&(a, n), &(b, site))| (a, b, n, site));
                for (a, b, n, site) in near.chain(kept.big.iter().copied()) {
                    if a < to && b > from {
                        by[usize::from(if n >= since { UNLOCKED } else { UNLOCKED_BEFORE })].push((a.max(from), b.min(to), site));
                    }
                }
            }
            for (pieces, _) in self.locks.values() {
                for &(a, b) in pieces.iter().filter(|p| p.0 < to && p.1 > from) {
                    by[usize::from(MAPPED)].push((a.max(from), b.min(to), 0));
                }
            }
            // (Resources do not lie in one another; a few before `to` are
            // looked at for the one that reaches it.)
            for (&data, &(len, _, since_frame)) in self.open.range(..to).rev().take(8) {
                if data + len > from {
                    by[usize::from(if since_frame + 2 >= self.frame { MAPPED } else { MAPPED_LONG })].push((data.max(from), (data + len).min(to), 0));
                }
            }
            let mut out: Vec<Seg> = Vec::new();
            let mut taken: Vec<(usize, usize)> = Vec::new();
            for (class, ranges) in by.into_iter().enumerate() {
                let ranges = merged(ranges);
                for &(a, b, site) in &minus(&ranges, &taken) {
                    out.push((a, b, class as u8, site));
                }
                taken = merged(taken.into_iter().map(|(a, b)| (a, b, 0)).chain(ranges).collect()).into_iter().map(|(a, b, _)| (a, b)).collect();
            }
            out.sort_unstable();
            out
        }
    }

    /// `ranges` in order with what overlaps or touches put together (the
    /// place of the first).
    fn merged(mut ranges: Vec<(usize, usize, usize)>) -> Vec<(usize, usize, usize)> {
        ranges.sort_unstable();
        let mut out: Vec<(usize, usize, usize)> = Vec::with_capacity(ranges.len());
        for (a, b, site) in ranges {
            match out.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => out.push((a, b, site)),
            }
        }
        out
    }

    /// What of `ranges` (in order, apart) is in none of `taken` (the same).
    fn minus(ranges: &[(usize, usize, usize)], taken: &[(usize, usize)]) -> Vec<(usize, usize, usize)> {
        let mut out = Vec::new();
        let mut i = 0;
        for &(a, b, site) in ranges {
            let mut at = a;
            while i < taken.len() && taken[i].1 <= at {
                i += 1;
            }
            let mut j = i;
            while at < b {
                match taken.get(j) {
                    Some(&(ta, tb)) if ta < b => {
                        if ta > at {
                            out.push((at, ta, site));
                        }
                        at = at.max(tb);
                        j += 1;
                    }
                    _ => {
                        out.push((at, b, site));
                        at = b;
                    }
                }
            }
        }
        out
    }

    /// The bytes of `title` that differ from `held` (as long), which begin at
    /// address `base`: all of them, and into `by` those in each kind of
    /// `cover`'s ranges; `credit` is told those in a range a place unlocked.
    pub(crate) fn differing_by(title: &[u8], held: &[u8], base: usize, cover: &[Seg], by: &mut [u64; 4], credit: &mut dyn FnMut(usize, u64)) -> u64 {
        let count = |a: &[u8], b: &[u8]| a.iter().zip(b).filter(|(x, y)| x != y).count() as u64;
        let all = count(title, held);
        if all == 0 {
            return 0;
        }
        let end = base + title.len();
        for &(a, b, class, site) in cover.iter().filter(|s| s.0 < end && s.1 > base) {
            let (a, b) = (a.max(base) - base, b.min(end) - base);
            let n = count(&title[a..b], &held[a..b]);
            by[usize::from(class)] += n;
            if n != 0 && class <= UNLOCKED_BEFORE {
                credit(site, n);
            }
        }
        all
    }

    static CENSUS: Mutex<Option<Census>> = Mutex::new(None);
    /// Ranges ever kept, for [`seq`] without the lock.
    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn with<R>(f: impl FnOnce(&mut Census) -> R) -> R {
        let mut census = CENSUS.lock().unwrap_or_else(|e| e.into_inner());
        let r = f(census.get_or_insert_with(Census::default));
        NEXT.store(census.as_ref().map_or(0, |c| c.next), Relaxed);
        r
    }

    thread_local! {
        /// The record of the lock this thread is in (0: none).
        static LOCK: Cell<usize> = const { Cell::new(0) };
        /// The resource whose `Unmap` the title's unlock is about to call.
        static VIA: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn locked(record: *const Record, ok: bool) {
        if !on() || record.is_null() {
            return;
        }
        // SAFETY: the title's lock returns with its record, which lies on the
        // caller's stack.
        let r = unsafe { record.read_unaligned() };
        let (at, size) = (r.at, r.size as usize);
        if !ok || at == 0 || size == 0 || size > 1 << 30 {
            return;
        }
        LOCK.set(record as usize);
        let mut pieces: Vec<(usize, usize)> = Vec::new();
        where_read(at, size, |from, to| pieces.push((from, to)));
        let noting = crate::copychanges::on();
        with(|c| {
            c.counts[0] += u64::from(noting);
            let frame = c.frame;
            c.locks.insert(record as usize, (pieces, frame));
        });
    }

    /// The address the card reads the bytes at `at` in, and so the address
    /// their copy has: the highest of the views of its page (the title
    /// writes view memory through lower ones). Told piece by piece where the
    /// pages do not follow one another there.
    fn where_read(at: usize, len: usize, mut each: impl FnMut(usize, usize)) {
        const K64: usize = 64 << 10;
        let end = at + len;
        let (mut a, mut run) = (at, None::<(usize, usize)>);
        while a < end {
            let page = a & !(K64 - 1);
            let n = (page + K64 - a).min(end - a);
            let there = crate::inplace::pages_of(page).into_iter().max().unwrap_or(page) + (a - page);
            run = match run {
                Some((from, to)) if to == there => Some((from, there + n)),
                Some((from, to)) => {
                    each(from, to);
                    Some((there, there + n))
                }
                None => Some((there, there + n)),
            };
            a += n;
        }
        if let Some((from, to)) = run {
            each(from, to);
        }
    }

    pub(super) fn unlocked(record: *const Record, caller: usize) {
        if !on() || record.is_null() {
            return;
        }
        // SAFETY: the title's unlock was called with its record, which lies
        // on the caller's stack.
        let r = unsafe { record.read_unaligned() };
        LOCK.set(0);
        if r.resource != 0 {
            VIA.set(r.resource);
        }
        let (at, size) = (r.at, r.size as usize);
        // (Nothing locked: a lock that failed, or one of a buffer of no bytes.)
        let nothing = at == 0 || size == 0 || size > 1 << 30;
        let noting = crate::copychanges::on();
        let mut pieces: Vec<(usize, usize)> = Vec::new();
        if !nothing {
            where_read(at, size, |from, to| pieces.push((from, to)));
        }
        with(|c| {
            c.locks.remove(&(record as usize));
            for &(from, to) in &pieces {
                c.told(from, to, caller);
            }
            if !noting {
                return;
            }
            if nothing {
                c.counts[1] += 1;
                return;
            }
            let s = c.sites.entry(caller).or_insert_with(|| Site { smallest: u32::MAX, ..Site::default() });
            s.unlocks += 1;
            s.bytes += size as u64;
            s.memory += u64::from(r.resource == 0);
            if r.written[1] != 0 {
                s.ranged += 1;
                s.ranged_bytes += r.written[1].saturating_sub(r.written[0]) as u64;
            }
            if r.stated[0] == r.size {
                s.stated[0] += 1;
            } else if r.stated[0] != 0 {
                s.stated[1] += 1;
            }
            s.kinds[usize::from(r.kind).min(3)] += 1;
            s.smallest = s.smallest.min(r.size);
            s.largest = s.largest.max(r.size);
            s.one = (pieces.first().map_or(at, |p| p.0), r.size);
        });
    }

    /// The layer's `Map` gave out the memory of a resource (`len` bytes at
    /// `data`).
    pub(crate) fn mapped(data: usize, len: usize) {
        if !on() {
            return;
        }
        with(|c| c.mapped(data, len));
    }

    /// The layer's `Unmap` of resource `this` (`len` bytes at `data`), with
    /// the written range the caller gave.
    pub(crate) fn unmapped(this: usize, data: usize, len: usize, written: Option<(usize, usize)>) {
        if !on() {
            return;
        }
        // Through the title's unlock: that noted the range.
        let via = VIA.replace(0) == this;
        let noting = crate::copychanges::on();
        with(|c| {
            c.unmapped(data);
            if via {
                return;
            }
            let (from, to) = written.filter(|w| w.0 < w.1 && w.1 <= len).map_or((data, data + len), |w| (data + w.0, data + w.1));
            c.told(from, to, DIRECT);
            if noting {
                let s = c.sites.entry(DIRECT).or_insert_with(|| Site { smallest: u32::MAX, ..Site::default() });
                s.unlocks += 1;
                s.bytes += (to - from) as u64;
                s.ranged += u64::from(written.is_some());
                s.smallest = s.smallest.min((to - from).min(u32::MAX as usize) as u32);
                s.largest = s.largest.max((to - from).min(u32::MAX as usize) as u32);
                s.one = (from, (to - from).min(u32::MAX as usize) as u32);
            }
        });
    }

    /// The stack the thread runs on now, as the system keeps it for the
    /// thread (or for its fiber): the lowest address and the end.
    fn stack() -> (usize, usize) {
        let (base, limit): (usize, usize);
        // SAFETY: reads the two fields of the thread's block (its stack's
        // end at +8, its lowest committed address at +0x10).
        unsafe {
            std::arch::asm!("mov {base}, gs:[0x8]", "mov {limit}, gs:[0x10]", base = out(reg) base, limit = out(reg) limit, options(nostack, readonly, preserves_flags));
        }
        (limit, base)
    }

    /// Whether the thread that writes `at` now is inside a lock of the
    /// title's that holds it: the lock whose record the thread has.
    pub(crate) fn under_lock(at: usize) -> bool {
        if !on() {
            return false;
        }
        let record = LOCK.get();
        // (A lock taken on another stack, or one whose frame is long gone:
        // not read.)
        let (low, end) = stack();
        if record == 0 || record < low || record.saturating_add(std::mem::size_of::<Record>()) > end {
            return false;
        }
        // SAFETY: inside the committed part of the stack this thread runs
        // on (a caller that gave up its lock leaves the record stale: the
        // bytes are the stack's still, and are only compared).
        let r = unsafe { (record as *const Record).read_unaligned() };
        r.at != 0 && r.at <= at && at - r.at < r.size as usize
    }

    /// Ranges ever kept: what a copy remembers of its last look.
    pub(crate) fn seq() -> u64 {
        NEXT.load(Relaxed)
    }

    /// [`Census::cover`] of the process's.
    pub(crate) fn cover(from: usize, to: usize, since: u64) -> Vec<Seg> {
        if !on() {
            return Vec::new();
        }
        with(|c| c.cover(from, to, since))
    }

    /// Bytes that differed were found inside what `site` unlocked.
    pub(crate) fn credit(site: usize, bytes: u64) {
        with(|c| {
            if let Some(s) = c.sites.get_mut(&site) {
                s.differing += bytes;
            }
        });
    }

    /// A present ended (`crate::queue`).
    pub(crate) fn frame() {
        if !on() {
            return;
        }
        let noting = crate::copychanges::on();
        with(|c| {
            c.frame();
            // A window begins: its counts with it.
            if noting && !c.noting {
                c.counts = Default::default();
                c.sites.clear();
            }
            c.noting = noting;
        });
    }

    /// The window of the copy changes record ended after `frames`: what the
    /// title locked in it, logged (and written to `<file>.locks.tsv`).
    pub(crate) fn say(frames: u64, file: Option<&str>) {
        if !on() {
            return;
        }
        let (sites, counts, open) = with(|c| {
            let open: Vec<(usize, usize, u64)> = c.open.iter().map(|(&data, &(len, _, since))| (data, len, c.frame.saturating_sub(since))).collect();
            (std::mem::take(&mut c.sites), std::mem::take(&mut c.counts), open)
        });
        let f = frames.max(1) as f64;
        let kb = |bytes: u64| bytes as f64 / 1024.0 / f;
        let mut all = Site::default();
        for (&site, s) in &sites {
            if site != DIRECT {
                all.unlocks += s.unlocks;
                all.bytes += s.bytes;
                all.memory += s.memory;
                all.ranged += s.ranged;
                all.ranged_bytes += s.ranged_bytes;
                all.differing += s.differing;
                for i in 0..2 {
                    all.stated[i] += s.stated[i];
                }
                for i in 0..4 {
                    all.kinds[i] += s.kinds[i];
                }
            }
        }
        let direct = sites.get(&DIRECT).cloned().unwrap_or_default();
        let long: Vec<&(usize, usize, u64)> = open.iter().filter(|o| o.2 > 2).collect();
        tracing::info!(
            "lock census (VICTORY_LOCK_CENSUS) over {frames} frames (lock hooked: {}, unlock hooked: {}): per frame {:.1} locks of the title's that succeeded and {:.1} unlocks with \
             something locked, of {:.1} KB, at {} places ({:.1} of them of memory that is no resource; {:.1} gave Unmap a written range, of {:.1} KB; the caller's \
             dword at +8 was the buffer's size in {:.1} and something else in {:.1}; the record's byte at +0x3c was 0/1/2/other in {:.1}/{:.1}/{:.1}/{:.1}); {:.1} \
             unlocks with nothing locked; {:.1} Maps and {:.1} Unmaps of the layer's resources, {:.1} of the Unmaps not through the title's unlock ({:.1} KB, {:.1} \
             with a written range); {:.2} unlocked ranges a frame dropped for room. Mapped now: {} resources of {:.1} MB, {} of them ({:.1} MB) for more than two \
             frames. Of what the title unlocked, {:.1} KB a frame differed from what the copies held",
            super::HOOKED[0].load(Relaxed),
            super::HOOKED[1].load(Relaxed),
            counts[0] as f64 / f,
            all.unlocks as f64 / f,
            kb(all.bytes),
            sites.len().saturating_sub(usize::from(sites.contains_key(&DIRECT))),
            all.memory as f64 / f,
            all.ranged as f64 / f,
            kb(all.ranged_bytes),
            all.stated[0] as f64 / f,
            all.stated[1] as f64 / f,
            all.kinds[0] as f64 / f,
            all.kinds[1] as f64 / f,
            all.kinds[2] as f64 / f,
            all.kinds[3] as f64 / f,
            counts[1] as f64 / f,
            counts[3] as f64 / f,
            counts[4] as f64 / f,
            direct.unlocks as f64 / f,
            kb(direct.bytes),
            direct.ranged as f64 / f,
            counts[2] as f64 / f,
            open.len(),
            open.iter().map(|o| o.1).sum::<usize>() as f64 / 1048576.0,
            long.len(),
            long.iter().map(|o| o.1).sum::<usize>() as f64 / 1048576.0,
            kb(all.differing + direct.differing),
        );
        let name = |site: usize| if site == DIRECT { "an Unmap not through the title's unlock".to_owned() } else { crate::seal::name_of(site) };
        let line = |site: usize, s: &Site| {
            format!(
                "{}: {:.2} unlocks a frame of {:.1} KB ({} to {} bytes each; {:.2} of memory that is no resource, {:.2} with a written range), {:.1} KB a frame differing \
                 inside; one: {:#x}+{:#x}",
                name(site),
                s.unlocks as f64 / f,
                kb(s.bytes),
                s.smallest,
                s.largest,
                s.memory as f64 / f,
                s.ranged as f64 / f,
                kb(s.differing),
                s.one.0,
                s.one.1,
            )
        };
        let mut order: Vec<(&usize, &Site)> = sites.iter().collect();
        order.sort_unstable_by_key(|(_, s)| std::cmp::Reverse(s.bytes));
        for &(&site, s) in order.iter().take(40) {
            tracing::info!("lock census: by bytes unlocked: {}", line(site, s));
        }
        order.sort_unstable_by_key(|(_, s)| std::cmp::Reverse(s.differing));
        for &(&site, s) in order.iter().take(16).filter(|(_, s)| s.differing != 0) {
            tracing::info!("lock census: by bytes differing inside: {}", line(site, s));
        }
        let mut longest = long.clone();
        longest.sort_unstable_by_key(|o| std::cmp::Reverse(o.1));
        for o in longest.iter().take(16) {
            tracing::info!("lock census: mapped for {} frames now: {:#x}+{:#x}", o.2, o.0, o.1);
        }
        if let Some(file) = file {
            use std::fmt::Write;
            let mut out = String::from("site\tunlocks\tbytes\tmemory\tranged\tranged_bytes\tstated_size\tstated_other\tkind0\tkind1\tkind2\tkind_other\tsmallest\tlargest\tdiffering\tone_at\tone_len\n");
            order.sort_unstable_by_key(|(_, s)| std::cmp::Reverse(s.bytes));
            for &(&site, s) in &order {
                let _ = writeln!(
                    out,
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:#x}\t{:#x}",
                    name(site),
                    s.unlocks,
                    s.bytes,
                    s.memory,
                    s.ranged,
                    s.ranged_bytes,
                    s.stated[0],
                    s.stated[1],
                    s.kinds[0],
                    s.kinds[1],
                    s.kinds[2],
                    s.kinds[3],
                    s.smallest,
                    s.largest,
                    s.differing,
                    s.one.0,
                    s.one.1,
                );
            }
            out.push_str("\nmapped_now\tlen\tframes\n");
            for o in &open {
                let _ = writeln!(out, "{:#x}\t{:#x}\t{}", o.0, o.1, o.2);
            }
            let file = format!("{file}.locks.tsv");
            match std::fs::write(&file, out) {
                Ok(()) => tracing::info!(file, frames, "lock census: every place written (sums over the window's frames)"),
                Err(e) => tracing::warn!(file, %e, "lock census: the places were not written"),
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The record is the 0x40 bytes the title's code reads and writes.
        #[test]
        fn the_record_is_laid_out_as_the_title_has_it() {
            use std::mem::{offset_of, size_of};
            assert_eq!(size_of::<Record>(), 0x40);
            assert_eq!(
                [offset_of!(Record, at), offset_of!(Record, stated), offset_of!(Record, resource), offset_of!(Record, size)],
                [0, 8, 0x10, 0x18]
            );
            assert_eq!(
                [offset_of!(Record, written), offset_of!(Record, description), offset_of!(Record, sub), offset_of!(Record, kind)],
                [0x20, 0x30, 0x38, 0x3c]
            );
        }

        /// What a copy's bytes lie under: a range unlocked since its last
        /// look is the best, one unlocked before that the next, then a
        /// resource mapped lately, then one mapped long ago; ranges come
        /// apart and in order, and what nothing covers is in none.
        #[test]
        fn a_range_is_covered_by_the_best_that_holds_it() {
            let mut c = Census::default();
            // Frame 0: an unlock of 0x1000..0x3000 at place 7 (number 0).
            c.told(0x1000, 0x3000, 7);
            c.frame();
            // Frame 1: one of 0x2000..0x5000 at place 9 (number 1), a
            // resource mapped at 0x4000 for 0x4000, one at 0x10_0000.
            c.told(0x2000, 0x5000, 9);
            c.mapped(0x4000, 0x4000);
            c.mapped(0x10_0000, 0x1000);
            // The copy was last looked at after the first unlock.
            let cover = c.cover(0, 0x20_0000, 1);
            assert_eq!(
                cover,
                vec![
                    (0x1000, 0x2000, UNLOCKED_BEFORE, 7),
                    (0x2000, 0x5000, UNLOCKED, 9),
                    (0x5000, 0x8000, MAPPED, 0),
                    (0x10_0000, 0x10_1000, MAPPED, 0),
                ]
            );
            // Cut to what is asked about.
            assert_eq!(c.cover(0x2800, 0x4800, 0), vec![(0x2800, 0x4800, UNLOCKED, 7)]);
            // A lock of the title's that is open now counts as a map of now.
            c.locks.insert(0xdead, (vec![(0x9000, 0x9800)], c.frame));
            assert_eq!(c.cover(0x8800, 0x9400, 0), vec![(0x9000, 0x9400, MAPPED, 0)]);
            // Three frames on the maps are old (and a lock never unlocked is
            // forgotten); four on the unlocks are gone.
            c.frame();
            c.frame();
            c.frame();
            assert_eq!(c.cover(0x4800, 0x9000, 0), vec![(0x4800, 0x5000, UNLOCKED, 9), (0x5000, 0x8000, MAPPED_LONG, 0)]);
            c.frame();
            c.frame();
            assert_eq!(c.cover(0, 0x4000, 0), vec![]);
            // Unmapped as often as mapped, a resource is not open.
            c.mapped(0x4000, 0x4000);
            c.unmapped(0x4000);
            assert_eq!(c.cover(0x4000, 0x8000, 0), vec![(0x4000, 0x8000, MAPPED_LONG, 0)]);
            c.unmapped(0x4000);
            assert_eq!(c.cover(0x4000, 0x8000, 0), vec![]);
        }

        /// A range of a megabyte or more is found from anywhere inside it,
        /// and small ones only from near them.
        #[test]
        fn big_and_small_ranges_are_both_found() {
            let mut c = Census::default();
            c.told(0x100_0000, 0x900_0000, 3);
            c.told(0x500_0000, 0x500_0040, 4);
            assert_eq!(c.cover(0x800_0000, 0x800_1000, 0), vec![(0x800_0000, 0x800_1000, UNLOCKED, 3)]);
            assert_eq!(c.cover(0x500_0020, 0x500_0030, 0), vec![(0x500_0020, 0x500_0030, UNLOCKED, 3)]);
            assert_eq!(c.cover(0x950_0000, 0x960_0000, 0), vec![]);
            // More than room: counted, not kept.
            for i in 0..MOST + 5 {
                c.told(0x2000_0000 + i * 0x100, 0x2000_0000 + i * 0x100 + 0x80, 5);
            }
            assert_eq!(c.counts[2], 7);
        }

        /// The bytes that differ are counted once in all, and in the kind of
        /// range each lies in; a place is credited with those in its range.
        #[test]
        fn differing_bytes_are_counted_by_what_covers_them() {
            let held = vec![0u8; 0x100];
            let mut title = held.clone();
            for at in [0x10, 0x11, 0x40, 0x80, 0xf0] {
                title[at] = 1;
            }
            let cover: Vec<Seg> = vec![(0x1000, 0x1020, UNLOCKED, 7), (0x1040, 0x1041, UNLOCKED_BEFORE, 8), (0x1080, 0x10c0, MAPPED_LONG, 0)];
            let (mut by, mut credited) = ([0u64; 4], Vec::new());
            let all = differing_by(&title, &held, 0x1000, &cover, &mut by, &mut |site, n| credited.push((site, n)));
            assert_eq!((all, by), (5, [2, 1, 0, 1]));
            assert_eq!(credited, vec![(7, 2), (8, 1)]);
            // A piece that begins inside a range and ends before it does.
            let mut by = [0u64; 4];
            assert_eq!(differing_by(&title[0x11..0x18], &held[0x11..0x18], 0x1011, &cover, &mut by, &mut |_, _| ()), 1);
            assert_eq!(by, [1, 0, 0, 0]);
            // Nothing differs: nothing is counted.
            assert_eq!(differing_by(&held, &held, 0x1000, &cover, &mut by, &mut |_, _| panic!("nothing to credit")), 0);
        }

        /// What is left of ranges outside others.
        #[test]
        fn what_is_in_none_of_the_others() {
            let ranges = [(0, 10, 1), (20, 30, 2), (40, 50, 3)];
            assert_eq!(minus(&ranges, &[]), ranges.to_vec());
            assert_eq!(minus(&ranges, &[(5, 25), (28, 29), (40, 50)]), vec![(0, 5, 1), (25, 28, 2), (29, 30, 2)]);
            assert_eq!(minus(&ranges, &[(0, 100)]), vec![]);
            assert_eq!(merged(vec![(5, 8, 1), (0, 5, 2), (20, 21, 3), (7, 9, 4)]), vec![(0, 9, 2), (20, 21, 3)]);
        }
    }
}
