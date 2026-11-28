//! Processor-part pieces on pages of their own (`VICTORY_PIECE_SPLIT=1`, off
//! by default). The places and patches are `victory_loader::piece_split`; the
//! reading `re_notes/ownres.md` 14.3 and 18.2.
//!
//! The title's piece allocator puts the small parts of its loaded resources,
//! the processor's and the card's, on shared 64 KiB pages of the tiled heap.
//! The layer copies and guards that memory in 64 KiB blocks, so a block that
//! holds a card part the card reads is guarded, and the title's processor
//! writes to a processor part beside it fault (reference counts,
//! title+0x4dd1d87: about 12 a frame at 114 us each in `ownres-units`).
//!
//! With the switch, the layer picks the page for every piece ([`pick`]) in
//! place of the title's two walks, from the same lists by free units, in the
//! same order of lists:
//! - a processor-part piece (kind 0) takes only a page the layer saw made for
//!   a processor-part piece ([`PROCESSOR`]);
//! - a card-part piece takes only a page that is not one of those and whose
//!   record says it is mapped on the card's side (bit 63, the title's own
//!   test, kept);
//! - none there: the title makes a new page (as it does now when the lists
//!   are empty), and the layer notes whose it is by the piece's kind.
//!
//! The page's mapping is left as the title makes it (operation 0, both
//! sides): what this changes is only which pieces share a page. So no page
//! changes hands between the processor and the card, nothing is unmapped
//! anew, and the free (title+0x4f8f0a0, which puts a page back into the list
//! for its free units, or releases it when empty) needs nothing: a released
//! page's note goes stale and is set again when the page is next made for
//! pieces. A stale note can only make a page unused for a kind, never put a
//! card part on a page the card's side does not show (bit 63 is still asked).
//!
//! What it costs: pages. Partly filled pages of the two kinds no longer fill
//! each other; the title's limit on the tiled heap's pages (title+0x9c3e060,
//! compared with the bytes in use, title+0x98d26d8, by the chunk allocator
//! before it begins, title+0x14c6d2, and by this allocator at a new page,
//! title+0x5238518) is met sooner. At the limit an allocation fails as it
//! does today when the heap is full (title+0x14c81f takes back what it
//! placed). Both are in the line.

// The line runs from diagnostics paths only.
#![cfg_attr(not(feature = "diagnostics"), allow(dead_code))]

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::OnceLock;

/// No page: the end of a list.
pub(crate) const NONE: u32 = 0x1f_ffff;
/// A record's link to the next page in its list (bits 41-61), and the rest.
const LINK_SHIFT: u32 = 41;
const KEEP: u64 = 0xc000_01ff_ffff_ffff;
const CARD_SIDE: u64 = 1 << 63;

pub fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_PIECE_SPLIT"))
}

/// Pages made for processor-part pieces, by page number (21 bits).
static PROCESSOR: [AtomicU64; 1 << 15] = [const { AtomicU64::new(0) }; 1 << 15];

fn is_processor(page: u32) -> bool {
    let page = page as usize;
    page < 1 << 21 && PROCESSOR[page / 64].load(Relaxed) & (1 << (page % 64)) != 0
}

fn note(page: u32, processor: bool) {
    let page = page as usize;
    if page >= 1 << 21 {
        return;
    }
    let bit = 1u64 << (page % 64);
    if processor {
        PROCESSOR[page / 64].fetch_or(bit, Relaxed);
    } else {
        PROCESSOR[page / 64].fetch_and(!bit, Relaxed);
    }
}

/// The page records and list heads the pick reads and unlinks in.
pub(crate) trait Lists {
    fn record(&self, page: u32) -> u64;
    fn set_record(&mut self, page: u32, value: u64);
    fn head(&self, list: usize) -> u32;
    fn set_head(&mut self, list: usize, page: u32);
}

/// The most pages looked at in one pick (the lists are the title's; a broken
/// link must not keep a thread here).
const MOST_STEPS: usize = 1 << 16;

/// The page for a piece of `units` 4 KiB units of `kind` (0 the processor's),
/// unlinked from its list, or `None` (the title then makes a new page).
/// `processor(page)`: whether the page was made for processor-part pieces.
pub(crate) fn pick(lists: &mut impl Lists, units: u32, kind: u8, processor: impl Fn(u32) -> bool) -> Option<u32> {
    if units > 15 {
        return None;
    }
    let mut steps = 0;
    for list in units as usize..16 {
        let mut before = NONE;
        let mut page = lists.head(list);
        while page != NONE {
            steps += 1;
            if steps > MOST_STEPS {
                return None;
            }
            let record = lists.record(page);
            let fits = if kind == 0 { processor(page) } else { record & CARD_SIDE != 0 && !processor(page) };
            let next = ((record >> LINK_SHIFT) as u32) & NONE;
            if fits {
                if before == NONE {
                    lists.set_head(list, next);
                } else {
                    let b = lists.record(before);
                    lists.set_record(before, (b & KEEP) | (record & !KEEP));
                }
                return Some(page);
            }
            before = page;
            page = next;
        }
    }
    None
}

/// The title's own lists, in its image at `base`.
struct Title {
    records: *mut u64,
    heads: *mut u32,
}

impl Lists for Title {
    fn record(&self, page: u32) -> u64 {
        // SAFETY: the title's record table, under the chunk allocator's lock
        // (the only caller of the piece allocator holds it).
        unsafe { self.records.add(page as usize).read() }
    }
    fn set_record(&mut self, page: u32, value: u64) {
        // SAFETY: as above.
        unsafe { self.records.add(page as usize).write(value) }
    }
    fn head(&self, list: usize) -> u32 {
        // SAFETY: the sixteen heads in the title's data.
        unsafe { self.heads.add(list).read() }
    }
    fn set_head(&mut self, list: usize, page: u32) {
        // SAFETY: as above.
        unsafe { self.heads.add(list).write(page) }
    }
}

thread_local! {
    /// The kind of the piece being placed on this thread.
    static KIND: Cell<u8> = const { Cell::new(0) };
}

static HOOKED: AtomicBool = AtomicBool::new(false);
/// Since the last line: picks by kind (processor, card) that found a page,
/// and that found none; new pages by kind; picks that gave up (too long).
static PICKED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static MISSED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static NEW_PAGES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Since the start: the title's stores of its tiled-heap failure flag (title+0x98d26d0), by
/// store (the chunk allocator's page-limit check, title+0x221c101, title+0x4f9a5dc), counted by
/// the loader's stubs.
#[repr(C, align(8))]
struct Failures([AtomicU64; 3]);
static FAILURES: Failures = Failures([const { AtomicU64::new(0) }; 3]);
static FAILURES_SAID: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// The failure-flag stores since the start, by store (`crate::ownres`'s line).
#[cfg(feature = "diagnostics")]
pub(crate) fn failures_since_start() -> [u64; 3] {
    [0, 1, 2].map(|i| FAILURES.0[i].load(Relaxed))
}

/// Where the loader's failure stubs count (three `u64`).
pub fn failure_counts_address() -> usize {
    FAILURES.0.as_ptr() as usize
}

/// Since the start: pages noted the processor's.
static PROCESSOR_PAGES: AtomicU64 = AtomicU64::new(0);

/// The registers the loader's stub keeps (`victory_loader::buffer_hook::KEPT`).
const RDI: usize = 4;
const RBX: usize = 7;
const R11: usize = 8;
const R8: usize = 11;
const RDX: usize = 12;
const RCX: usize = 13;

/// The three hooks: the kind, the walk, a new page.
pub fn hook_addresses() -> [usize; 3] {
    [kind as *const () as usize, walk as *const () as usize, new_page as *const () as usize]
}

pub fn hooked(done: bool) {
    HOOKED.store(done, Relaxed);
}

/// title+0x52384d0: `r8b` the kind.
pub extern "system" fn kind(kept: *const [usize; 15], _stack: usize) {
    // SAFETY: the stub's kept registers.
    let k = unsafe { (*kept)[R8] } as u8;
    KIND.set(k);
}

/// title+0x52385b6: `ecx` units, `dl` the kind. The page into the kept `rbx`
/// and `rdi` and 1 into `r11`, or 0 into `r11`.
pub extern "system" fn walk(kept: *const [usize; 15], _stack: usize) {
    // SAFETY: the stub's kept registers, put back from there.
    let kept = unsafe { &mut *(kept as *mut [usize; 15]) };
    kept[R11] = 0;
    let Some((base, _)) = crate::callers::title() else {
        return;
    };
    let (units, kind) = (kept[RCX] as u32, kept[RDX] as u8);
    // SAFETY: the title's globals (read: `victory_loader::piece_split`).
    let records = unsafe { ((base + victory_offsets::RECORDS) as *const *mut u64).read() };
    if records.is_null() {
        return;
    }
    let mut lists = Title { records, heads: (base + victory_offsets::HEADS) as *mut u32 };
    let side = usize::from(kind != 0);
    match pick(&mut lists, units, kind, is_processor) {
        Some(page) => {
            PICKED[side].fetch_add(1, Relaxed);
            kept[RBX] = page as usize;
            kept[RDI] = page as usize;
            kept[R11] = 1;
        }
        None => {
            MISSED[side].fetch_add(1, Relaxed);
        }
    }
}

/// title+0x5238566: `ebx` a new page, for a piece of this thread's kind.
pub extern "system" fn new_page(kept: *const [usize; 15], _stack: usize) {
    // SAFETY: the stub's kept registers.
    let page = unsafe { (*kept)[RBX] } as u32;
    let processor = KIND.get() == 0;
    note(page, processor);
    NEW_PAGES[usize::from(!processor)].fetch_add(1, Relaxed);
    if processor {
        PROCESSOR_PAGES.fetch_add(1, Relaxed);
    }
}

/// The image offsets the hooks read (the same as `victory_loader::piece_split`'s).
mod victory_offsets {
    pub(super) const RECORDS: usize = 0x71bfb08;
    pub(super) const HEADS: usize = RECORDS + 0x74;
    pub(super) const USED: usize = 0x98d26d8;
    pub(super) const LIMIT: usize = 0x9c3e060;
}

static FRAMES: AtomicUsize = AtomicUsize::new(0);
static LAST: AtomicU64 = AtomicU64::new(0);

/// A line a second.
pub(crate) fn frame() {
    if !HOOKED.load(Relaxed) {
        return;
    }
    let frames = FRAMES.fetch_add(1, Relaxed) + 1;
    let now = crate::host::now_ms();
    let last = LAST.load(Relaxed);
    if now < last + 1000 || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    FRAMES.store(0, Relaxed);
    let n = frames.max(1) as f64;
    let per = |a: &AtomicU64| a.swap(0, Relaxed) as f64 / n;
    let (used, limit) = crate::callers::title().map_or((0, 0), |(base, _)| {
        // SAFETY: the title's globals.
        unsafe { (((base + victory_offsets::USED) as *const u64).read(), ((base + victory_offsets::LIMIT) as *const u64).read()) }
    });
    let failed: Vec<u64> = (0..3)
        .map(|i| {
            let now = FAILURES.0[i].load(Relaxed);
            now - FAILURES_SAID[i].swap(now, Relaxed)
        })
        .collect();
    let failed_total: u64 = FAILURES.0.iter().map(|n| n.load(Relaxed)).sum();
    tracing::info!(
        allocation_failures = format_args!("{} {} {}", failed[0], failed[1], failed[2]),
        allocation_failures_since_start = failed_total,
        processor_placed = format_args!("{:.1}", per(&PICKED[0])),
        card_placed = format_args!("{:.1}", per(&PICKED[1])),
        processor_new_page = format_args!("{:.2}", per(&NEW_PAGES[0])),
        card_new_page = format_args!("{:.2}", per(&NEW_PAGES[1])),
        processor_none = format_args!("{:.1}", per(&MISSED[0])),
        card_none = format_args!("{:.1}", per(&MISSED[1])),
        processor_pages_since_start = PROCESSOR_PAGES.load(Relaxed),
        heap_used_mb = used >> 20,
        heap_limit_mb = limit >> 20,
        "piece split a frame (VICTORY_PIECE_SPLIT): allocation failures since the last line by store (the chunk allocator's page-limit check title+0x14c6db, title+0x221c101, title+0x4f9a5dc) and since the start; pieces placed on a page of their kind, new pages by kind, none found; the tiled heap's pages in use against the title's limit"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Fake {
        records: HashMap<u32, u64>,
        heads: [u32; 16],
    }

    impl Lists for Fake {
        fn record(&self, page: u32) -> u64 {
            self.records[&page]
        }
        fn set_record(&mut self, page: u32, value: u64) {
            self.records.insert(page, value);
        }
        fn head(&self, list: usize) -> u32 {
            self.heads[list]
        }
        fn set_head(&mut self, list: usize, page: u32) {
            self.heads[list] = page;
        }
    }

    /// A list of `pages` (each with the card's bit and some low bits) in list
    /// `at`.
    fn fake(at: usize, pages: &[u32]) -> Fake {
        let mut f = Fake { records: HashMap::new(), heads: [NONE; 16] };
        f.heads[at] = pages.first().copied().unwrap_or(NONE);
        for (i, &p) in pages.iter().enumerate() {
            let next = pages.get(i + 1).copied().unwrap_or(NONE);
            f.records.insert(p, CARD_SIDE | 1 << 62 | (u64::from(next) << LINK_SHIFT) | 0xc0000 | u64::from(p & 0xff));
        }
        f
    }

    fn walk_list(f: &Fake, at: usize) -> Vec<u32> {
        let mut out = Vec::new();
        let mut p = f.heads[at];
        while p != NONE {
            out.push(p);
            p = ((f.records[&p] >> LINK_SHIFT) as u32) & NONE;
        }
        out
    }

    #[test]
    fn each_kind_takes_only_its_own_pages_and_the_list_stays_whole() {
        let mut f = fake(4, &[10, 11, 12, 13]);
        let mine = |p: u32| p == 12;
        // The processor's piece skips the card's pages and takes 12 from the middle.
        assert_eq!(pick(&mut f, 3, 0, mine), Some(12));
        assert_eq!(walk_list(&f, 4), vec![10, 11, 13]);
        // The rest of 11's record is as it was (its bits, not its link).
        assert_eq!(f.records[&11] & !(0x1f_ffffu64 << LINK_SHIFT), CARD_SIDE | 1 << 62 | 0xc0000 | 11);
        // The card's piece takes the head.
        assert_eq!(pick(&mut f, 3, 1, mine), Some(10));
        assert_eq!(walk_list(&f, 4), vec![11, 13]);
        // No processor page left: none (a new page then).
        assert_eq!(pick(&mut f, 3, 0, mine), None);
        assert_eq!(walk_list(&f, 4), vec![11, 13], "nothing unlinked");
    }

    #[test]
    fn lists_are_taken_from_the_units_up_and_the_card_s_bit_is_still_asked() {
        let mut f = fake(15, &[20]);
        f.heads[6] = 30;
        f.records.insert(30, (u64::from(NONE) << LINK_SHIFT) | 1 << 62);
        // Page 30 is not shown on the card's side: the card's piece goes on to list 15.
        assert_eq!(pick(&mut f, 5, 1, |_| false), Some(20));
        assert_eq!(f.heads[15], NONE);
        assert_eq!(f.heads[6], 30);
        // Lists below the units are never looked at.
        let mut g = fake(2, &[40]);
        assert_eq!(pick(&mut g, 3, 1, |_| false), None);
        assert_eq!(pick(&mut g, 16, 1, |_| false), None, "more than fifteen units: never from a list");
    }

    #[test]
    fn a_looping_list_gives_up() {
        let mut f = fake(1, &[1, 2]);
        // 2 links back to 1.
        let r = f.records[&2] & KEEP;
        f.records.insert(2, r | (1u64 << LINK_SHIFT));
        assert_eq!(pick(&mut f, 1, 0, |_| false), None);
    }

    #[test]
    fn the_notes_set_and_clear() {
        assert!(!is_processor(0x1234));
        note(0x1234, true);
        assert!(is_processor(0x1234));
        note(0x1234, false);
        assert!(!is_processor(0x1234));
        note(1 << 21, true);
        assert!(!is_processor(1 << 21));
    }
}
