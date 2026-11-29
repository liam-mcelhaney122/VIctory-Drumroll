//! Two askers of the write watch no stage had taken (`fast/pool0`, `re_notes/pool0.md`):
//! the submission's asking over the title's coherent graphics region (its pool 0, "Game
//! Virtual", `0x900000000` in the runs so far) and `crate::memory`'s asking over the console's
//! ray-tracing structure memory.
//!
//! **The census** (`VICTORY_POOL0_CENSUS=1`, diagnostics builds; nothing is counted without
//! it, one load of a flag at each seam). It names what the logs cannot:
//! - every refresh of a host copy over the coherent region (`Batch::update` in `host.rs`), by
//!   the title buffer behind it (the way of making `crate::port_classes` keeps: the
//!   creation's return place and the place above it, usage, memory flags, initialiser) or
//!   "no buffer", by its class, the copy's kind and the read that asked for it last:
//!   refreshes, KiB asked, KiB copied, refreshes that copied nothing, the distinct buffers
//!   (at most [`STARTS`] named);
//! - the submissions: on the port line, the submissions whose one asking had any range
//!   (`asking_submissions`), had one in the coherent region (`pool0_submissions`), had only
//!   such ranges (`pool0_only`: they would stop asking with that region taken), and the
//!   ranges and KiB (`pool0_ranges`, `pool0_kib`);
//! - every asking of `crate::memory` (`possible`, `bring`), by where its first page lies: the
//!   ray-tracing sub-allocator's block ([`structure_block`]) or the account's region, and the
//!   buffer there: askings, pages, pages the answer had written since they were taken.
//!
//! At most [`ROWS`] rows a table; what does not fit is counted in one row. The rows are
//! written at the window's close request and at a normal end, never while the film runs.
//!
//! **Structure memory out of the watch** (`VICTORY_STRUCTURE_MEMORY`, off by default; `1` or
//! `check`). `crate::memory` asks the watch which pages of structure memory the title's
//! processor wrote, to bring them into its arenas. What the title's code says of that memory
//! (build 1.0.2.1, read in the image, `re_notes/pool0.md` 3): the sub-allocator over one
//! block of the write-combined heap (`title+0x5b1a6e0` takes it with `title+0x75440(bytes,
//! 1)` and keeps it at `[title+0x75a47e8]`, its size at `[title+0xa943970]`) hands its memory
//! out only through `title+0x75440(bytes, 0)`, called at three places (`+0x75240`,
//! `+0x291a00`, `+0x503b340`), each of which takes memory for a structure the card builds or
//! compacts into and stores nothing but the pointer. So no code of the title read so far
//! writes the block with the processor. With `1` an asking of `crate::memory` wholly inside
//! the block is answered "nothing written since it was taken" without the kernel, and a page
//! of it is taken as the title's without asking; with `check` the kernel is asked as before,
//! its answer is the one used, and the answer `1` would have given is compared with it page
//! by page: a page the kernel found written since it was taken that `1` would have left is a
//! miss (`struct_misses`, named in the log by page and offset in the block). Not covered:
//! the other takers of structure memory (`+0x5c0c3b0`, `+0x22c990`, the file's block of
//! `+0x248e070`): no global names their blocks, and their memory stays on the watch.

#![cfg_attr(not(feature = "diagnostics"), allow(dead_code))]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use crate::portline::{Fig, add};

/// Rows a census table holds at most; what does not fit goes into one row.
pub(crate) const ROWS: usize = 256;
/// Distinct buffer starts a row names at most (the rest are counted).
pub(crate) const STARTS: usize = 8;

/// `VICTORY_POOL0_CENSUS=1` (diagnostics builds).
pub(crate) fn census() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    cfg!(feature = "diagnostics") && *ON.get_or_init(|| crate::switch::on("VICTORY_POOL0_CENSUS"))
}

/// `VICTORY_STRUCTURE_MEMORY`: 0 off (unset), 1 answered without the kernel, 2 (`check`) asked
/// and compared.
pub(crate) fn structure_mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    *MODE.get_or_init(|| structure_mode_of(std::env::var("VICTORY_STRUCTURE_MEMORY").ok().as_deref()))
}

pub(crate) fn structure_mode_of(value: Option<&str>) -> u8 {
    match value.map(str::trim) {
        Some("1") => 1,
        Some(v) if v.eq_ignore_ascii_case("check") => 2,
        _ => 0,
    }
}

// ---- the title's structure block (build 1.0.2.1, read in the image)

/// `[title+0x75a47e8]`: the block `title+0x5b1a6e0` took for the sub-allocator.
const BLOCK_AT: usize = 0x75a_47e8;
/// `[title+0xa943970]`: its size (the same routine keeps it, last).
const BLOCK_SIZE: usize = 0xa94_3970;
/// The two stores in `title+0x5b1a6e0` that write them (`mov [rip+..], rax` at `+0x5b1a723`
/// and `mov [rip+..], rsi` at `+0x5b1a78e`): the globals are used only if these bytes are the
/// title's (another build keeps them elsewhere).
const STORES: [(usize, [u8; 7]); 2] = [
    (0x5b1_a723, [0x48, 0x89, 0x05, 0xbe, 0xa0, 0xa8, 0x01]),
    (0x5b1_a78e, [0x48, 0x89, 0x35, 0xdb, 0x91, 0xe2, 0x04]),
];
/// The biggest block taken as one (the heap is 1,277 MB or 2,199 MB by console model).
const BLOCK_MOST: u64 = 4 << 30;

/// Whether `stores` (the bytes at each of [`STORES`]' places) are the expected ones and each
/// reaches its global: the RIP-relative target is the instruction's end plus its 32-bit
/// displacement. Pure.
pub(crate) fn stores_match(stores: &[[u8; 7]; 2]) -> bool {
    let targets = [BLOCK_AT, BLOCK_SIZE];
    stores.iter().zip(STORES.iter()).zip(targets).all(|((bytes, (at, want)), target)| {
        let disp = i32::from_le_bytes([bytes[3], bytes[4], bytes[5], bytes[6]]);
        bytes == want && (*at as i64 + 7 + i64::from(disp)) as usize == target
    })
}

/// Whether the title's image is the build the globals were read in (checked once).
fn globals_known() -> Option<usize> {
    static KNOWN: OnceLock<Option<usize>> = OnceLock::new();
    *KNOWN.get_or_init(|| {
        let (base, size) = crate::callers::title()?;
        if size < BLOCK_SIZE + 8 {
            return None;
        }
        let mut stores = [[0u8; 7]; 2];
        for (bytes, (at, _)) in stores.iter_mut().zip(STORES.iter()) {
            // SAFETY: inside the mapped image (its code, always readable): checked above.
            unsafe { std::ptr::copy_nonoverlapping((base + at) as *const u8, bytes.as_mut_ptr(), 7) };
        }
        let ok = stores_match(&stores);
        if !ok {
            tracing::warn!("structure memory: the title's bytes at +0x5b1a723 / +0x5b1a78e are not those read in build 1.0.2.1; the block is not known (VICTORY_STRUCTURE_MEMORY and the census leave it alone)");
        }
        ok.then_some(base)
    })
}

/// A block as read: plausible, or none. Pure.
pub(crate) fn block_of(at: u64, size: u64) -> Option<(u64, u64)> {
    let end = at.checked_add(size)?;
    (at >= 1 << 16 && size != 0 && size <= BLOCK_MOST && end <= 1 << 40 && at % 256 == 0).then_some((at, end))
}

/// The sub-allocator's block now, `[start, end)`, if the image is the build read and the
/// title has taken one. Read from the title's globals at every asking: the title takes the
/// block again when the structures' size changes (the old one given back first). Read as
/// size, start, size: a pair changing meanwhile reads as none.
pub(crate) fn structure_block() -> Option<(u64, u64)> {
    let base = globals_known()?;
    // SAFETY: two words of the image's data, always mapped (checked by `globals_known`).
    let word = |at: usize| unsafe { ((base + at) as *const u64).read_volatile() };
    let size = word(BLOCK_SIZE);
    let at = word(BLOCK_AT);
    (word(BLOCK_SIZE) == size).then_some(())?;
    block_of(at, size)
}

/// Whether `[start, end)` lies wholly in `block`. Pure.
pub(crate) fn inside(block: Option<(u64, u64)>, start: u64, end: u64) -> bool {
    block.is_some_and(|(a, b)| a <= start && start < end && end <= b)
}

// ---- the switch's answers and its check (pure parts)

/// For the pages of one asking of `crate::memory::bring`: per page held, the asking after
/// which it was last taken (0: never) and what the kernel's answer says of it (the asking
/// that last found it written, if any). The pages [`structure_mode`] `1` would leave that
/// the kernel's answer has written since they were taken: the misses. Pure.
pub(crate) fn misses(pages: &[(u64, u64, Option<u64>)]) -> Vec<u64> {
    pages
        .iter()
        .filter(|&&(_, taken, wrote)| {
            let kernel = taken == 0 || wrote.is_some_and(|w| w > taken);
            let announced = taken == 0;
            kernel && !announced
        })
        .map(|&(page, _, _)| page)
        .collect()
}

/// `check`: the misses of one asking are counted and the first ones named.
pub(crate) fn checked(block: (u64, u64), misses: &[u64], page_bytes: u64) {
    add(Fig::StructChecks, 1);
    if misses.is_empty() {
        return;
    }
    add(Fig::StructMisses, misses.len() as u64);
    static TOLD: AtomicU64 = AtomicU64::new(0);
    let n = TOLD.fetch_add(1, Relaxed) + 1;
    if n <= 16 || n.is_power_of_two() {
        let at = misses[0] * page_bytes;
        tracing::warn!(
            page = format_args!("{at:#x}"),
            offset_in_block = format_args!("{:#x}", at.wrapping_sub(block.0)),
            block = format_args!("{:#x}+{:#x}", block.0, block.1 - block.0),
            pages = misses.len(),
            n,
            "structure memory: the kernel found a page of the block written since it was taken that VICTORY_STRUCTURE_MEMORY=1 would have left (a writer of the title's no reading named)"
        );
    }
}

/// `1`: an asking answered without the kernel.
pub(crate) fn answered(pages: u64) {
    add(Fig::StructAnswers, 1);
    add(Fig::StructPages, pages);
}

// ---- the census tables

/// One row: counts by column.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) counts: [u64; 5],
    /// Distinct buffer starts with their counts, at most [`STARTS`]; the others' count.
    pub(crate) starts: Vec<(u64, u64)>,
    pub(crate) other_starts: u64,
}

/// A bounded table of rows by key. Pure.
#[derive(Debug, Default)]
pub(crate) struct Table {
    pub(crate) rows: BTreeMap<String, Row>,
    pub(crate) overflow: Row,
}

impl Table {
    /// Adds `counts` (and the buffer at `start`, if any) to the row of `key`; past [`ROWS`]
    /// rows a new key goes to the overflow row.
    pub(crate) fn add(&mut self, key: &str, counts: [u64; 5], start: Option<u64>) {
        let row = if self.rows.len() < ROWS || self.rows.contains_key(key) {
            self.rows.entry(key.to_owned()).or_default()
        } else {
            &mut self.overflow
        };
        for (c, n) in row.counts.iter_mut().zip(counts) {
            *c += n;
        }
        if let Some(s) = start {
            if let Some(e) = row.starts.iter_mut().find(|e| e.0 == s) {
                e.1 += 1;
            } else if row.starts.len() < STARTS {
                row.starts.push((s, 1));
            } else {
                row.other_starts += 1;
            }
        }
    }

    /// The rows as lines, busiest first by the first column, the overflow row last if used.
    pub(crate) fn lines(&self, what: &str, columns: &[&str; 5]) -> Vec<String> {
        let mut rows: Vec<(&String, &Row)> = self.rows.iter().collect();
        rows.sort_by(|a, b| b.1.counts[0].cmp(&a.1.counts[0]).then(a.0.cmp(b.0)));
        let say = |key: &str, row: &Row| {
            let counts: Vec<String> = columns.iter().zip(row.counts).map(|(c, n)| format!("{c}={n}")).collect();
            let starts: Vec<String> = row.starts.iter().map(|(s, n)| format!("{s:#x}:{n}")).collect();
            format!("{what} row: {key} | {} | buffers=[{}] other_buffers={}", counts.join(" "), starts.join(" "), row.other_starts)
        };
        let mut out: Vec<String> = rows.iter().map(|(k, r)| say(k, r)).collect();
        if self.overflow.counts[0] != 0 {
            out.push(say("rows_full", &self.overflow));
        }
        out
    }
}

static REFRESHES: Mutex<Option<Table>> = Mutex::new(None);
static MEMORY_ASKS: Mutex<Option<Table>> = Mutex::new(None);

fn with(table: &Mutex<Option<Table>>, f: impl FnOnce(&mut Table)) {
    let mut t = table.lock().unwrap_or_else(|e| e.into_inner());
    f(t.get_or_insert_with(Table::default));
}

/// Whether `at` lies in a region the title declared graphics-coherent (its pool 0).
fn coherent(at: usize) -> bool {
    crate::askcensus::class_at(at) == crate::askcensus::Class::GfxCoherent
}

/// The copy kind and read names of the account (`crate::ownbuf::account`).
const COPY: [&str; 4] = ["window", "title-buffer", "card-copy", "none"];
const READ: [&str; 9] = ["other", "vertex", "index", "constants", "table-view", "root-view", "heap-view", "indirect", "fill"];

/// The census: a refresh of `[from, to)` of `copy` that copied `copied` bytes.
pub(crate) fn refreshed(copy_kind: usize, from: usize, to: usize, copied: usize) {
    if !census() || to <= from || !coherent(from) {
        return;
    }
    let (_, read) = crate::ownbuf::account::under();
    let (way, start) = match crate::port_classes::way_at_processor(from) {
        Some((said, class, start, _)) => (format!("{said} | class {class}"), Some(start)),
        None => ("no buffer".to_owned(), None),
    };
    let key = format!("{} | copy {} | read {}", way, COPY[copy_kind.min(3)], READ.get(read as usize).copied().unwrap_or("other"));
    let kib = |n: usize| (n as u64).div_ceil(1024);
    with(&REFRESHES, |t| t.add(&key, [1, kib(to - from), kib(copied), u64::from(copied == 0), 0], start));
}

/// The census: the ranges of a submission's one asking (`watch::ask_once`).
pub(crate) fn submission(ranges: &[(usize, usize)]) {
    if !census() || ranges.is_empty() {
        return;
    }
    let (mut n, mut kib) = (0u64, 0u64);
    for &(from, to) in ranges {
        if from < to && coherent(from) {
            n += 1;
            kib += ((to - from) as u64).div_ceil(1024);
        }
    }
    add(Fig::AskingSubmissions, 1);
    if n != 0 {
        add(Fig::Pool0Submissions, 1);
        add(Fig::Pool0Ranges, n);
        add(Fig::Pool0Kib, kib);
        if n == ranges.len() as u64 {
            add(Fig::Pool0Only, 1);
        }
    }
}

/// The census: `crate::memory` asked about pages `[start, end)` (bytes) for `asker`
/// ("possible", "bring"); `pages` held among them, `written` of those the answer had written
/// since they were taken; `kernel`: whether the kernel (or its journal) was asked.
pub(crate) fn memory_asked(asker: &str, start: u64, end: u64, pages: u64, written: u64, kernel: bool) {
    if !census() {
        return;
    }
    let block = structure_block();
    let place = if inside(block, start, end) {
        "structure block".to_owned()
    } else if block.is_some_and(|(a, b)| start < b && a < end) {
        "partly the structure block".to_owned()
    } else {
        crate::askcensus::place_name(crate::askcensus::place(start as usize))
    };
    let way = crate::port_classes::way_at_processor(start as usize).map_or_else(|| "no buffer".to_owned(), |(said, class, _, _)| format!("{said} | class {class}"));
    let key = format!("{asker} | {place} | {way}");
    with(&MEMORY_ASKS, |t| t.add(&key, [1, (end - start).div_ceil(1024), pages, written, u64::from(kernel)], Some(start)));
}

/// The census's rows, at the close request and at a normal end.
pub(crate) fn lines(when: &str) {
    if !census() {
        return;
    }
    let when = when.replace(' ', "_");
    let block = structure_block();
    tracing::info!(
        block = %block.map_or_else(|| "none".to_owned(), |(a, b)| format!("{a:#x}+{:#x}", b - a)),
        known = globals_known().is_some(),
        "pool0 census (VICTORY_POOL0_CENSUS): the ray-tracing sub-allocator's block now | when={when}"
    );
    for (table, what, columns) in [
        (&REFRESHES, "pool0 census refresh", ["refreshes", "kib_asked", "kib_copied", "copied_nothing", "unused"]),
        (&MEMORY_ASKS, "pool0 census memory asking", ["askings", "kib", "pages_held", "pages_written", "kernel_asked"]),
    ] {
        let t = table.lock().unwrap_or_else(|e| e.into_inner());
        let Some(t) = t.as_ref() else {
            tracing::info!("{what}: no row | when={when}");
            continue;
        };
        for text in t.lines(what, &columns) {
            tracing::info!("{text} | when={when}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_reads_its_three_forms() {
        assert_eq!(structure_mode_of(None), 0);
        assert_eq!(structure_mode_of(Some("0")), 0);
        assert_eq!(structure_mode_of(Some(" 1 ")), 1);
        assert_eq!(structure_mode_of(Some("CHECK")), 2);
        assert_eq!(structure_mode_of(Some("yes")), 0);
    }

    #[test]
    fn the_stores_are_known_only_as_read_in_the_image() {
        let read = [STORES[0].1, STORES[1].1];
        assert!(stores_match(&read));
        // Another register, the same place: not the build read.
        let mut other = read;
        other[1][2] = 0x1d;
        assert!(!stores_match(&other));
        // Another displacement: another global.
        let mut moved = read;
        moved[0][3] = 0xc6;
        assert!(!stores_match(&moved));
    }

    #[test]
    fn a_block_is_taken_only_when_plausible() {
        assert_eq!(block_of(0x9_4900_0000, 0x10_0000), Some((0x9_4900_0000, 0x9_4910_0000)));
        assert_eq!(block_of(0, 0x1000), None, "no block yet");
        assert_eq!(block_of(0x9_4900_0000, 0), None);
        assert_eq!(block_of(0x9_4900_0010, 0x1000), None, "the pool's blocks are 256-aligned");
        assert_eq!(block_of(0xff_ffff_ff00, 0x1000), None, "past 40 bits");
        assert_eq!(block_of(u64::MAX - 0xff, 0x1000), None, "no overflow");
        assert_eq!(block_of(0x9_0000_0000, 5 << 30), None, "bigger than the heap");
        let b = Some((0x1000_0000, 0x2000_0000));
        assert!(inside(b, 0x1000_0000, 0x1001_0000));
        assert!(!inside(b, 0x1fff_0000, 0x2001_0000), "across the end");
        assert!(!inside(b, 0x2000_0000, 0x2000_0000), "empty");
        assert!(!inside(None, 0x1000_0000, 0x1001_0000));
    }

    #[test]
    fn an_unannounced_write_is_named_as_a_miss() {
        // (page, taken, the kernel's answer of it)
        let pages = [
            // Never taken: both answers copy it.
            (0x10, 0, None),
            // Taken at 5, nothing written since: both leave it.
            (0x11, 5, None),
            (0x12, 5, Some(4)),
            // Taken at 5, written at 9 by a writer nobody announces: the kernel copies it,
            // `1` would not. A miss.
            (0x13, 5, Some(9)),
            // Written exactly at the taking: not newer.
            (0x14, 9, Some(9)),
        ];
        assert_eq!(misses(&pages), vec![0x13]);
        assert!(misses(&pages[..3]).is_empty());
    }

    /// The check against the kernel itself: write-watched memory taken as `bring` takes it,
    /// then one byte written with no announcement: the kernel's answer names the page and
    /// the comparison with what `1` would answer calls it a miss; a page not written is none.
    #[test]
    fn a_write_the_kernel_sees_and_the_switch_would_not_is_named() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        const MEM_WRITE_WATCH: u32 = 0x20_0000;
        const PAGE: usize = 1 << 16;
        // SAFETY: a fresh write-watched allocation, freed at the end.
        let p = unsafe { VirtualAlloc(std::ptr::null(), 4 * PAGE, MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE) } as usize;
        assert_ne!(p, 0);
        let (start, end) = (p, p + 4 * PAGE);
        let first = (p / PAGE) as u64;
        // Taken: every page at the number of this asking (as `bring` sets `taken`).
        let (taken, _) = crate::watch::writes(start, end, true).expect("watched");
        // `bring`'s view of an answer: (page, taken, the answer's number for it).
        let seen = |answer: &(u64, Vec<(usize, u64)>)| -> Vec<(u64, u64, Option<u64>)> {
            (first..first + 4)
                .map(|page| {
                    let w = answer.1.binary_search_by_key(&(page as usize), |w| w.0).map_or(0, |i| answer.1[i].1);
                    (page, taken, Some(w).filter(|&w| w != 0))
                })
                .collect()
        };
        let quiet = crate::watch::writes(start, end, true).expect("watched");
        assert!(misses(&seen(&quiet)).is_empty(), "nothing written: no miss");
        // SAFETY: a committed page of ours.
        unsafe { ((p + 2 * PAGE + 100) as *mut u8).write_volatile(7) };
        let after = crate::watch::writes(start, end, true).expect("watched");
        assert_eq!(misses(&seen(&after)), vec![first + 2], "the planted write is named");
        // SAFETY: ours.
        unsafe { VirtualFree(p as *mut _, 0, MEM_RELEASE) };
    }

    #[test]
    fn a_check_counts_its_misses_on_the_port_line() {
        let before = crate::portline::totals();
        checked((0x1000_0000, 0x2000_0000), &[], 1 << 16);
        checked((0x1000_0000, 0x2000_0000), &[0x1000, 0x1001], 1 << 16);
        let after = crate::portline::totals();
        assert!(after[Fig::StructChecks as usize] - before[Fig::StructChecks as usize] >= 2);
        assert!(after[Fig::StructMisses as usize] - before[Fig::StructMisses as usize] >= 2);
    }

    #[test]
    fn the_tables_are_bounded_and_say_their_rows() {
        let mut t = Table::default();
        for i in 0..ROWS + 10 {
            t.add(&format!("way {i:03}"), [1, 2, 3, 0, 0], Some(i as u64));
        }
        assert_eq!(t.rows.len(), ROWS);
        assert_eq!(t.overflow.counts[0], 10);
        // A key already there still counts in its row.
        t.add("way 000", [5, 0, 0, 0, 0], Some(0));
        t.add("way 000", [1, 0, 0, 0, 0], Some(77));
        let row = &t.rows["way 000"];
        assert_eq!(row.counts[0], 7);
        assert_eq!(row.starts, vec![(0, 2), (77, 1)]);
        let mut one = Table::default();
        for s in 0..STARTS as u64 + 3 {
            one.add("w", [1, 0, 0, 0, 0], Some(s));
        }
        assert_eq!(one.rows["w"].starts.len(), STARTS);
        assert_eq!(one.rows["w"].other_starts, 3);
        let lines = t.lines("pool0 census refresh", &["refreshes", "kib_asked", "kib_copied", "copied_nothing", "unused"]);
        assert!(lines[0].starts_with("pool0 census refresh row: way 000 | refreshes=7 "), "{}", lines[0]);
        assert!(lines.last().unwrap().contains("rows_full | refreshes=10"));
    }
}
