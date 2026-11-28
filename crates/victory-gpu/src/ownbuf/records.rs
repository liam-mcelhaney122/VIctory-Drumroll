//! The view heap's records read beside the mapping
//! (`VICTORY_OWN_BUFFER_REDIRECT_RECORDS`, with `VICTORY_OWN_BUFFER_REDIRECT=1`).
//!
//! With the title's graphics reservation on `B`'s mapping, the pool part of
//! the title's view heap is card memory: every record the layer reads back
//! there (a draw's table, a slot the sync makes) is a load through the bus,
//! 1.5 us each and 66,539 of them a frame in run 22 (measured,
//! `re_notes/ownbuffer.md` section 29). The writers have the bytes in hand
//! when they write: `crate::port_descriptors` keeps them in a side store in
//! ordinary memory (its `side_at` says what feeds it). Here are the readers.
//!
//! - The side store is kept whenever the redirect is asked for.
//! - `VICTORY_OWN_BUFFER_REDIRECT_RECORDS=1`: the readers take the side
//!   store; nothing of the heap's part on the mapping is read. Off (or not
//!   set): they read the mapping as before, and **each record read is
//!   compared with the side store**, at no further read of the mapping: a
//!   difference is a record some writer wrote that does not feed the side
//!   store. Differences are counted by the reading site and by the slot's
//!   range, the first ones written out in full. `VICTORY_AB` naming the
//!   switch alternates the two while the title runs (diagnostics builds).
//! - A record that differs is looked at once more (the side store, then
//!   both) after giving up the thread's turn: a patched store writes the heap
//!   and then the side store, a few instructions apart, and a reader may come
//!   between. What agrees at the second look is counted apart.
//!
//! - **The sentinel**, with the side store read: in every
//!   [`SENTINEL_FRAMES`]th frame every [`SENTINEL_STRIDE`]th record a thread
//!   reads is also read out of the mapping and compared (some 650 loads in
//!   such a frame), counted only: by what each side holds (a record our
//!   device or a patched store wrote has the view tag in its first word) and
//!   by the reading place. A writer of records that does not feed the side
//!   store shows as "the mapping holds a record, the side store none" or as
//!   two different records; what the frame allocator's other data makes of a
//!   slot shows as "the mapping holds other data".
//!
//! Only reads of the heap's part **on the mapping** go this way; its first
//! two parts are ordinary memory and are read where they lie.

use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::Location;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

const SWITCH: &str = "VICTORY_OWN_BUFFER_REDIRECT_RECORDS";

fn how() -> Result<bool, u32> {
    #[cfg(all(windows, feature = "diagnostics"))]
    if let Some(bit) = crate::ab::bit(SWITCH) {
        return Err(bit);
    }
    Ok(std::env::var(SWITCH).is_ok_and(|v| v.trim() == "1"))
}

#[cfg(all(windows, feature = "diagnostics"))]
fn phase_on(bit: u32) -> bool {
    crate::ab::on(bit)
}

#[cfg(not(all(windows, feature = "diagnostics")))]
fn phase_on(_bit: u32) -> bool {
    false
}

/// Whether the readers take the side store now.
#[inline]
pub(crate) fn from_side() -> bool {
    static HOW: OnceLock<Result<bool, u32>> = OnceLock::new();
    match HOW.get_or_init(how) {
        Ok(on) => *on,
        Err(bit) => phase_on(*bit),
    }
}

/// The side store's bytes for `[at, at + n)`, if that lies in the heap's
/// part on the mapping.
#[inline]
fn side_of(at: u64, n: u64) -> Option<*const u8> {
    if !super::redirect::in_mapping(at as usize) {
        return None;
    }
    crate::port_descriptors::side_at(at, n).map(<*mut u8>::cast_const)
}

/// A thread's counts before they go to [`SITES`]: per reading site, reads
/// from the side store and out of the mapping, and the nanoseconds of the
/// timed ones (every sixteenth, times sixteen).
#[derive(Default)]
struct Local {
    sites: Vec<(usize, [u64; 4])>,
    pending: u32,
    nth: u32,
}

thread_local! {
    static LOCAL: RefCell<Local> = RefCell::new(Local::default());
}

/// Counts of a thread kept back before they are added up.
const KEPT_BACK: u32 = 2048;

/// Per reading site (its `Location`'s address), since the last line: reads
/// from the side store, reads out of the mapping, their nanoseconds, records
/// that differed.
static SITES: Mutex<Option<HashMap<usize, [u64; 5]>>> = Mutex::new(None);

fn flush(local: &mut Local) {
    let mut sites = SITES.lock().unwrap_or_else(|e| e.into_inner());
    let sites = sites.get_or_insert_with(HashMap::new);
    let (mut reads, mut ns) = (0, 0);
    for (site, v) in local.sites.drain(..) {
        let cell = sites.entry(site).or_default();
        for k in 0..4 {
            cell[k] += v[k];
        }
        reads += v[1];
        ns += v[3];
    }
    local.pending = 0;
    // (The redirect's own line counts the records read out of the mapping.)
    super::redirect::records_read(reads, ns);
}

/// The number of this read among the thread's (every sixteenth is timed,
/// every [`SENTINEL_STRIDE`]th is the sentinel's in its frames).
#[inline]
fn nth() -> u32 {
    LOCAL
        .try_with(|l| {
            let mut l = l.borrow_mut();
            l.nth = l.nth.wrapping_add(1);
            l.nth
        })
        .unwrap_or(1)
}

/// The sentinel looks in every so many frames, at every so many records a
/// thread reads.
const SENTINEL_FRAMES: u64 = 64;
const SENTINEL_STRIDE: u32 = 256;
/// The place among a stride's reads (not one of the timed ones).
const SENTINEL_AT: u32 = 7;

/// Whether this frame is one of the sentinel's.
static SENTINEL_NOW: AtomicBool = AtomicBool::new(false);
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
static FRAMES: AtomicU64 = AtomicU64::new(0);

/// Since the last line: records the sentinel compared; that agreed; that
/// agreed at a second look; that differed, by [`KINDS`]; its frames.
static SENTINEL: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

/// What the two sides hold where they differ.
const KINDS: [&str; 4] = [
    "both hold a device record, not the same",
    "the mapping holds a device record, the side store none",
    "the mapping holds other data, the side store an old device record",
    "neither holds a device record",
];

/// Which of [`KINDS`]: the mapping's words, the side store's.
pub(crate) fn kind_of(heap: [u32; 3], side: [u32; 3]) -> usize {
    let tag = crate::descriptor::VIEW_TAG;
    match (heap[0] == tag, side[0] == tag) {
        (true, true) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (false, false) => 3,
    }
}

/// Since the start: the sentinel's differences by (reading site, kind); how
/// many were written out.
static SENTINEL_BY: Mutex<Option<(HashMap<(usize, usize), u64>, u32)>> = Mutex::new(None);

/// A present ended: whether the next frame is the sentinel's.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(super) fn frame() {
    let n = FRAMES.fetch_add(1, Relaxed) + 1;
    let now = n.is_multiple_of(SENTINEL_FRAMES) && from_side() && crate::port_descriptors::side_wanted();
    if now {
        SENTINEL[7].fetch_add(1, Relaxed);
    }
    SENTINEL_NOW.store(now, Relaxed);
}

/// The sentinel's look at one record just read from the side store (`kept`).
#[cold]
fn sentinel(handle: u64, side: *const u8, site: &'static Location<'static>, kept: [u32; 3]) {
    // SAFETY: as in `words`: the slot in the heap, read out of the mapping.
    let heap = unsafe { (handle as *const [u32; 3]).read_unaligned() };
    SENTINEL[0].fetch_add(1, Relaxed);
    if heap == kept {
        SENTINEL[1].fetch_add(1, Relaxed);
        return;
    }
    std::thread::yield_now();
    // SAFETY: as above, and inside the side store.
    let (again, now) = unsafe { ((side as *const [u32; 3]).read_unaligned(), (handle as *const [u32; 3]).read_unaligned()) };
    if again == now || again == heap {
        SENTINEL[2].fetch_add(1, Relaxed);
        return;
    }
    let kind = kind_of(now, again);
    SENTINEL[3 + kind].fetch_add(1, Relaxed);
    let mut by = SENTINEL_BY.lock().unwrap_or_else(|e| e.into_inner());
    let (by, said) = by.get_or_insert_with(|| (HashMap::new(), 0));
    *by.entry((std::ptr::from_ref(site) as usize, kind)).or_default() += 1;
    if *said < SAID {
        *said += 1;
        let hex = |w: [u32; 3]| w.iter().map(|x| format!("{x:08x}")).collect::<Vec<_>>().join(" ");
        tracing::warn!(
            slot = crate::port_descriptors::marked_heap().map_or(0, |(start, _)| handle.saturating_sub(start) / 32),
            reader = %format_args!("{}:{}", file_of(site), site.line()),
            heap = %hex(now),
            side = %hex(again),
            kind = KINDS[kind],
            "own buffer redirect records, the sentinel: the mapping holds another record than the side store"
        );
    }
}

#[inline]
fn count(site: usize, kind: usize, began: Option<std::time::Instant>) {
    let ns = began.map_or(0, |b| b.elapsed().as_nanos() as u64 * 16);
    let _ = LOCAL.try_with(|l| {
        let mut l = l.borrow_mut();
        match l.sites.iter_mut().find(|s| s.0 == site) {
            Some(s) => {
                s.1[kind] += 1;
                s.1[2 + kind] += ns;
            }
            None => {
                let mut v = [0; 4];
                v[kind] = 1;
                v[2 + kind] = ns;
                l.sites.push((site, v));
            }
        }
        l.pending += 1;
        if l.pending >= KEPT_BACK {
            flush(&mut l);
        }
    });
}

/// The three words at `handle` (a descriptor slot, or a place in a table the
/// title passes): from the heap, or, in its part on the mapping, as the
/// switch says (module text). Counted by the caller's place.
#[inline]
#[track_caller]
pub(crate) fn words(handle: u64) -> [u32; 3] {
    match side_of(handle, 12) {
        // SAFETY: a descriptor slot the title passes back (the caller's).
        None => unsafe { (handle as *const [u32; 3]).read_unaligned() },
        Some(side) => words_beside(handle, side, Location::caller()),
    }
}

fn words_beside(handle: u64, side: *const u8, site: &'static Location<'static>) -> [u32; 3] {
    let key = std::ptr::from_ref(site) as usize;
    let nth = nth();
    let began = nth.is_multiple_of(16).then(std::time::Instant::now);
    if from_side() {
        // SAFETY: inside the side store (`side_of`).
        let words = unsafe { (side as *const [u32; 3]).read_unaligned() };
        count(key, 0, began);
        if nth % SENTINEL_STRIDE == SENTINEL_AT && SENTINEL_NOW.load(Relaxed) {
            sentinel(handle, side, site, words);
        }
        return words;
    }
    // SAFETY: as in `words`.
    let words = unsafe { (handle as *const [u32; 3]).read_unaligned() };
    count(key, 1, began);
    // SAFETY: inside the side store.
    let kept = unsafe { (side as *const [u32; 3]).read_unaligned() };
    if kept != words {
        differs(handle, side, site, words, kept);
    }
    words
}

/// Since the last line: records that differed and agreed at the second
/// look; slots of the sync's runs that differed, and those that agreed at the
/// second look; the sync's runs from the side store and their bytes;
/// descriptor copies with their source on the mapping and their bytes.
static SEEN: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

/// Since the start: records and slots that differ, by (reading site, range
/// of 4,096 slots); how many were written out.
static DIFFERING: Mutex<Option<(HashMap<(usize, u32), u64>, u32)>> = Mutex::new(None);

/// Slots a range of [`DIFFERING`] holds.
const RANGE: u64 = 4096;
/// Differences written out in full.
const SAID: u32 = 24;

/// The record at `handle` (`heap`) is not the side store's (`kept`).
#[cold]
fn differs(handle: u64, side: *const u8, site: &'static Location<'static>, heap: [u32; 3], kept: [u32; 3]) {
    std::thread::yield_now();
    // SAFETY: as in `words_beside`; one more read of the mapping, for a
    // record that differed only.
    let (again, now) = unsafe { ((side as *const [u32; 3]).read_unaligned(), (handle as *const [u32; 3]).read_unaligned()) };
    if again == heap || again == now {
        SEEN[1].fetch_add(1, Relaxed);
        return;
    }
    SEEN[0].fetch_add(1, Relaxed);
    let key = std::ptr::from_ref(site) as usize;
    if let Some(cell) = SITES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).get_mut(&key) {
        cell[4] += 1;
    }
    noted(handle, key, || format!("{}:{}", file_of(site), site.line()), &words_bytes(now), &words_bytes(again), heap != now, kept != again);
}

fn words_bytes(words: [u32; 3]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn file_of(site: &'static Location<'static>) -> &'static str {
    site.file().rsplit(['/', '\\']).next().unwrap_or("?")
}

/// One difference: counted by reader and range, the first ones written out.
fn noted(at: u64, reader: usize, name: impl FnOnce() -> String, heap: &[u8], side: &[u8], heap_changed: bool, side_changed: bool) {
    let slot = crate::port_descriptors::marked_heap().map_or(0, |(start, _)| at.saturating_sub(start) / 32);
    let mut d = DIFFERING.lock().unwrap_or_else(|e| e.into_inner());
    let (by, said) = d.get_or_insert_with(|| (HashMap::new(), 0));
    *by.entry((reader, (slot / RANGE) as u32)).or_default() += 1;
    if *said < SAID {
        *said += 1;
        let hex = |b: &[u8]| b.chunks(4).map(|w| w.iter().rev().map(|x| format!("{x:02x}")).collect::<String>()).collect::<Vec<_>>().join(" ");
        tracing::warn!(
            slot,
            at = format_args!("{at:#x}"),
            reader = %name(),
            heap = %hex(heap),
            side = %hex(side),
            heap_changed,
            side_changed,
            view = heap.get(..4) == Some(&crate::descriptor::VIEW_TAG.to_le_bytes()[..]),
            "own buffer redirect records: the title's heap holds another record than the side store (words, the first on the left): a writer that does not feed the side store"
        );
    }
}

/// How the heap sync reads a run of records.
pub(crate) enum Run {
    /// Where it lies, as ever (not the mapping, or no side store).
    Heap,
    /// From the side store, at this address.
    Side(*const u8),
    /// Out of the mapping, into a copy, the copy compared with the side
    /// store at this address ([`run_check`]).
    Check(*const u8),
}

/// How the `len` bytes of records at `at` are to be read by the sync.
#[inline]
pub(crate) fn run(at: usize, len: usize) -> Run {
    match side_of(at as u64, len as u64) {
        None => Run::Heap,
        Some(side) if from_side() => {
            SEEN[4].fetch_add(1, Relaxed);
            SEEN[5].fetch_add(len as u64, Relaxed);
            Run::Side(side)
        }
        Some(side) => Run::Check(side),
    }
}

/// The reader's name for the sync's runs.
const SYNC: usize = 1;

/// `heap`: the run at `at` as it was just read out of the mapping; its
/// slots are compared with the side store's (`side`): the three words the
/// layer reads of a record (a record our device's call wrote is those twelve
/// bytes; what lay in the slot's other bytes before stays in the heap).
pub(crate) fn run_check(at: usize, heap: &[u8], side: *const u8) {
    // SAFETY: inside the side store (`run`'s answer for this run).
    let kept = unsafe { std::slice::from_raw_parts(side, heap.len()) };
    if kept == heap {
        return;
    }
    for (k, (h, s)) in heap.chunks(32).zip(kept.chunks(32)).enumerate() {
        let (h, s) = (&h[..h.len().min(12)], &s[..s.len().min(12)]);
        if h == s {
            continue;
        }
        std::thread::yield_now();
        // SAFETY: as above, read once more.
        let again = unsafe { std::slice::from_raw_parts(side.add(k * 32), h.len()) }.to_vec();
        if again == h {
            SEEN[3].fetch_add(1, Relaxed);
            continue;
        }
        SEEN[2].fetch_add(1, Relaxed);
        noted((at + k * 32) as u64, SYNC, || "the heap sync".to_owned(), h, &again, false, again != s);
    }
}

/// Our device copies `len` bytes of records from `src`: counted if the
/// source lies on the mapping (a read of it that stays).
#[inline]
pub(crate) fn copy_source(src: u64, len: u64) {
    if super::redirect::in_mapping(src as usize) {
        SEEN[6].fetch_add(1, Relaxed);
        SEEN[7].fetch_add(len, Relaxed);
    }
}

/// For the frame-rate line.
pub(super) fn log(frames: f64) {
    if crate::port_descriptors::side_at(crate::port_descriptors::marked_heap().map_or(0, |h| h.0), 0).is_none() {
        return;
    }
    let f = frames.max(1e-9);
    let seen: Vec<u64> = SEEN.iter().map(|c| c.swap(0, Relaxed)).collect();
    let fed = crate::port_descriptors::side_fed();
    let mut sites: Vec<(usize, [u64; 5])> = SITES.lock().unwrap_or_else(|e| e.into_inner()).as_mut().map(|m| m.drain().collect()).unwrap_or_default();
    sites.sort_by_key(|s| std::cmp::Reverse(s.1[0] + s.1[1]));
    let sum = |k: usize| sites.iter().map(|s| s.1[k]).sum::<u64>();
    let (side, mapping, side_ns, mapping_ns) = (sum(0), sum(1), sum(2), sum(3));
    let name = |key: usize| {
        if key == SYNC {
            return "the heap sync".to_owned();
        }
        // SAFETY: a key is the address of a caller's `Location`, which is static.
        let site = unsafe { &*(key as *const Location<'static>) };
        format!("{}:{}", file_of(site), site.line())
    };
    let by_site: Vec<String> = sites.iter().take(16).map(|(key, v)| format!("{} {:.0}/{:.0}/{}", name(*key), v[0] as f64 / f, v[1] as f64 / f, v[4])).collect();
    let (ranges, total) = {
        let d = DIFFERING.lock().unwrap_or_else(|e| e.into_inner());
        let mut by: Vec<((usize, u32), u64)> = d.as_ref().map(|(by, _)| by.iter().map(|(k, n)| (*k, *n)).collect()).unwrap_or_default();
        by.sort_by_key(|e| std::cmp::Reverse(e.1));
        let total: u64 = by.iter().map(|e| e.1).sum();
        let text: Vec<String> =
            by.iter().take(12).map(|((reader, range), n)| format!("{} slots {}-{}: {n}", name(*reader), u64::from(*range) * RANGE, (u64::from(*range) + 1) * RANGE - 1)).collect();
        (text, total)
    };
    let us = |ns: u64, n: u64| if n == 0 { 0.0 } else { ns as f64 / 1e3 / n as f64 };
    tracing::info!(
        "own buffer redirect records ({SWITCH}, now {}) per frame: records read on the heap's part on the mapping: {:.0} from the side store ({:.2} ms, {:.2} us a read), \
         {:.0} out of the mapping ({:.2} ms, {:.2} us a read) and compared: {} differed, {} more agreed at a second look; \
         the sync: {:.0} runs of {:.1} KB from the side store, of its runs out of the mapping {} slots differed and {} more agreed at a second look; \
         the side store got {:.0} records from our calls and {:.1} KB from copies; descriptor copies with their source on the mapping: {:.0} of {:.1} KB; \
         by reading site (from the side store / out of the mapping a frame / differed): [{}]; differing since the start: {} [{}]",
        if from_side() { "the side store is read" } else { "the mapping is read and compared" },
        side as f64 / f,
        side_ns as f64 / 1e6 / f,
        us(side_ns, side),
        mapping as f64 / f,
        mapping_ns as f64 / 1e6 / f,
        us(mapping_ns, mapping),
        seen[0],
        seen[1],
        seen[4] as f64 / f,
        seen[5] as f64 / 1024.0 / f,
        seen[2],
        seen[3],
        fed[0] as f64 / f,
        fed[1] as f64 / 1024.0 / f,
        seen[6] as f64 / f,
        seen[7] as f64 / 1024.0 / f,
        by_site.join(", "),
        total,
        ranges.join("; "),
    );
    let s: Vec<u64> = SENTINEL.iter().map(|c| c.swap(0, Relaxed)).collect();
    let (forgot, forgetting) = crate::port_descriptors::forgot();
    let by: Vec<String> = {
        let by = SENTINEL_BY.lock().unwrap_or_else(|e| e.into_inner());
        let mut by: Vec<((usize, usize), u64)> = by.as_ref().map(|(by, _)| by.iter().map(|(k, n)| (*k, *n)).collect()).unwrap_or_default();
        by.sort_by_key(|e| std::cmp::Reverse(e.1));
        by.iter().take(16).map(|((site, kind), n)| format!("{} kind {}: {n}", name(*site), kind + 1)).collect()
    };
    tracing::info!(
        "own buffer redirect records, the sentinel (every {SENTINEL_FRAMES}th frame, every {SENTINEL_STRIDE}th record a thread reads, compared with the mapping; counts of this line):          {} sentinel frames, {} records compared, {} agreed, {} more agreed at a second look; differing by kind: (1) {}: {}; (2) {}: {}; (3) {}: {}; (4) {}: {};          since the start by reading site and kind: [{}].          The side store forgets taken pool blocks ({}) per frame: {:.1} blocks, {:.2} MB, {:.3} ms; {:.1} takes left alone",
        s[7],
        s[0],
        s[1],
        s[2],
        KINDS[0],
        s[3],
        KINDS[1],
        s[4],
        KINDS[2],
        s[5],
        KINDS[3],
        s[6],
        by.join(", "),
        if forgetting { "both takes tell" } else { "NOT in place" },
        forgot[0] as f64 / f,
        forgot[1] as f64 / (1 << 20) as f64 / f,
        forgot[2] as f64 / 1e6 / f,
        forgot[3] as f64 / f,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without the redirect nothing lies on a mapping: a read is the heap's,
    /// and the sync reads where the records lie.
    #[test]
    fn without_a_mapping_the_heap_is_read() {
        let record = [crate::descriptor::VIEW_TAG, 7, 9, 0, 0, 0, 0, 0];
        assert_eq!(words(record.as_ptr() as u64), [crate::descriptor::VIEW_TAG, 7, 9]);
        assert!(matches!(run(record.as_ptr() as usize, 32), Run::Heap));
        assert!(!from_side());
    }

    /// What the sentinel calls a difference, by what each side holds.
    #[test]
    fn a_difference_has_a_kind() {
        let tag = crate::descriptor::VIEW_TAG;
        assert_eq!(kind_of([tag, 1, 2], [tag, 1, 3]), 0);
        assert_eq!(kind_of([tag, 1, 2], [0, 0, 0]), 1);
        assert_eq!(kind_of([0, 0, 0xbf80_0000], [tag, 1, 2]), 2);
        assert_eq!(kind_of([0, 0, 0xbf80_0000], [0, 0, 0]), 3);
        assert_eq!(KINDS.len(), 4);
        assert_ne!(SENTINEL_AT % 16, 0, "not one of the timed reads");
    }

    /// A run compared with a side store that holds the same bytes says
    /// nothing; one slot that differs is counted once.
    #[test]
    fn a_run_is_compared_slot_by_slot() {
        let heap: Vec<u8> = (0..96u8).collect();
        let mut side = heap.clone();
        let before = SEEN[2].load(Relaxed);
        run_check(0x1000, &heap, side.as_ptr());
        assert_eq!(SEEN[2].load(Relaxed), before);
        // (Past a record's three words: not a difference.)
        side[32 + 20] ^= 1;
        run_check(0x1000, &heap, side.as_ptr());
        assert_eq!(SEEN[2].load(Relaxed), before);
        side[40] ^= 1;
        run_check(0x1000, &heap, side.as_ptr());
        assert_eq!(SEEN[2].load(Relaxed), before + 1);
    }
}
