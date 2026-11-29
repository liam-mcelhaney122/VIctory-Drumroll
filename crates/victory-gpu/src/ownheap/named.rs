//! Who made what the pool did not take, and where it lies (diagnostics builds, with
//! `VICTORY_OWN_HEAP=1`; `VICTORY_OWN_HEAP_NAMED=0` leaves it out).
//!
//! The census line of `super::left` counts the refreshes the processor still does of copies of
//! write-combined title memory by what the copy is. Two things it cannot say are kept here.
//!
//! **By region.** The title has more write-combined memory than its general heap: in run
//! `20261129-054523-combined8` a second region (`0xac2420000`, 1,795 MB) had 222.6 of the
//! census's 616.1 refreshes a frame, none of which copied a byte (`re_notes/ownheap.md` 13.1).
//! So the census's classes are counted for each region apart, on a line of its own beside the
//! census line ([`log`]). The region is the account's (`crate::ownbuf::account::region`).
//!
//! **By maker.** Since the world began, every such refresh is booked to the buffer object the
//! title made over the refresh's first byte (`crate::port_classes`: where its creation returns
//! to and that code's caller, the usage word, the memory flags, the initialiser, the object's
//! class), to the size class of that object and to how its creation came by its memory
//! ([`Came`]): asked at `title+0x6dce2`, where the pool is asked too, or handed memory, which
//! never reaches that place. And since the start, every refusal of the pool's is booked to
//! the maker refused, the reason and the size class ([`refused`]). Both tables are bounded
//! ([`ROWS`]; what comes when one is full is summed) and written at the close request and at
//! the run's end ([`write`]), each maker's refusals beside its refreshes.
//!
//! What the maker of a row is not: the maker of every byte the refresh asked for. A refresh
//! is booked whole to the object over its first byte; a copy that spans several objects
//! counts for the first.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use crate::port_classes::{INIT_MEMORY, Made};

use super::Left;

/// The most rows either table keeps.
const ROWS: usize = 1024;
/// The most buffers named in a row.
const STARTS: usize = 6;
/// The most rows written of either table (the rest are summed in one line).
const WRITTEN: usize = 256;
/// The regions the line by region keeps apart (more share the last cell).
const REGIONS: usize = 4;
/// The memory flags' bit that says the object owns its memory: set by the creation right
/// after its allocation at `title+0x6dce2` (`crate::port_classes::way_so_far`).
const OWNS: u16 = 4;

/// Whether the tables are kept.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    cfg!(feature = "diagnostics") && *ON.get_or_init(|| super::wanted() && std::env::var("VICTORY_OWN_HEAP_NAMED").ok().is_none_or(|v| v.trim() != "0"))
}

const SIZES: [&str; 5] = ["below 4 KiB", "4 to 64 KiB", "64 KiB to 1 MiB", "1 to 16 MiB", "above 16 MiB"];

/// The size class of an object of `len` bytes ([`SIZES`]). The last begins where the pool's
/// default biggest buffer ends (`VICTORY_OWN_HEAP_MOST`, 16 MiB). Pure.
pub(crate) fn size_class(len: u64) -> u8 {
    match len {
        0..0x1000 => 0,
        0x1000..0x1_0000 => 1,
        0x1_0000..0x10_0000 => 2,
        0x10_0000..=0x100_0000 => 3,
        _ => 4,
    }
}

/// How a buffer object came by its memory, by what its creation left in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Came {
    /// The creation allocated it at `title+0x6dce2`: the pool was asked, and refused it or
    /// was not there.
    Allocated,
    /// The creation was handed memory and the object does not own it: the pool was never
    /// asked.
    HandedIn,
    /// The object does not own its memory and nothing says it was handed any (a buffer that
    /// comes in a loaded resource, or a creation whose beginning was not seen).
    NotOwned,
    /// No buffer object the table knows lies over the byte, or more ways than the table keeps.
    NoObject,
}

impl Came {
    fn text(self) -> &'static str {
        match self {
            Came::Allocated => "allocated at title+0x6dce2 (the pool was asked)",
            Came::HandedIn => "memory handed to the creation (the pool was never asked)",
            Came::NotOwned => "not the object's own memory, none handed in that was seen (the pool was never asked)",
            Came::NoObject => "no buffer object known there",
        }
    }
}

/// [`Came`] of a buffer made as `maker` says. Pure.
pub(crate) fn came(maker: Option<&Made>) -> Came {
    match maker {
        None => Came::NoObject,
        Some(m) if m.path == u32::MAX => Came::NoObject,
        Some(m) if m.flags & OWNS != 0 => Came::Allocated,
        Some(m) if m.init & INIT_MEMORY != 0 => Came::HandedIn,
        Some(_) => Came::NotOwned,
    }
}

/// A maker as the lines write it (the columns of `crate::cardua`'s maker table).
fn maker_text(maker: Option<&Made>) -> String {
    match maker {
        None => "none".to_owned(),
        Some(m) if m.path == u32::MAX => "more ways than the table keeps".to_owned(),
        Some(m) => {
            format!("title+{:#x} from title+{:#x} usage {:#x} flags {:#x} init {:#x} table title+{:#x}", m.path, m.place, m.usage, m.flags, m.init, m.table)
        }
    }
}

/// What a refresh is booked to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    /// The account's region of the refresh's first byte.
    pub(crate) region: u8,
    /// [`Left`].
    pub(crate) class: u8,
    /// [`size_class`] of the object (of the copy, where no object is known).
    pub(crate) size: u8,
    pub(crate) maker: Option<Made>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) refreshes: u64,
    pub(crate) asked: u64,
    pub(crate) copied: u64,
    /// The first objects seen (where each starts as the card reads it, its bytes), up to
    /// [`STARTS`]; `more`: there were others.
    pub(crate) buffers: Vec<(u64, u64)>,
    pub(crate) more: bool,
    /// Of the maker's way at the row's last refresh: buffers made, buffers the title
    /// locked, reads by the title's processor that were seen.
    pub(crate) way: [u64; 3],
}

/// The refreshes by [`Key`]. Pure.
#[derive(Debug)]
pub(crate) struct Table {
    rows: HashMap<Key, Row>,
    most: usize,
    /// What came for a new key when the table was full: refreshes, bytes asked, bytes copied.
    pub(crate) beyond: [u64; 3],
}

impl Table {
    pub(crate) fn new(most: usize) -> Table {
        Table { rows: HashMap::new(), most, beyond: [0; 3] }
    }

    pub(crate) fn note(&mut self, key: Key, buffer: Option<(u64, u64)>, way: [u64; 3], asked: u64, copied: u64) {
        if !self.rows.contains_key(&key) && self.rows.len() >= self.most {
            self.beyond[0] += 1;
            self.beyond[1] += asked;
            self.beyond[2] += copied;
            return;
        }
        let row = self.rows.entry(key).or_default();
        row.refreshes += 1;
        row.asked += asked;
        row.copied += copied;
        row.way = way;
        if let Some(buffer) = buffer
            && !row.buffers.contains(&buffer)
        {
            if row.buffers.len() < STARTS {
                row.buffers.push(buffer);
            } else {
                row.more = true;
            }
        }
    }

    /// The rows by region and class, the most refreshed first.
    pub(crate) fn sorted(&self) -> Vec<(Key, &Row)> {
        let mut rows: Vec<(Key, &Row)> = self.rows.iter().map(|(k, r)| (*k, r)).collect();
        rows.sort_by_key(|(k, r)| (k.region, k.class, std::cmp::Reverse(r.refreshes), k.size, k.maker.map(|m| (m.path, m.place, m.usage, m.flags, m.init, m.table))));
        rows
    }

    /// Refreshes, bytes asked and bytes copied of a region and class together.
    pub(crate) fn sum(&self, region: u8, class: u8) -> [u64; 3] {
        self.rows.iter().filter(|(k, _)| k.region == region && k.class == class).fold([0; 3], |s, (_, r)| [s[0] + r.refreshes, s[1] + r.asked, s[2] + r.copied])
    }
}

/// The pool's refusals by maker, reason and size class: buffers and bytes. Pure.
#[derive(Debug)]
pub(crate) struct Refusals {
    rows: HashMap<(Option<Made>, &'static str, u8), [u64; 2]>,
    most: usize,
    pub(crate) beyond: [u64; 2],
}

impl Refusals {
    pub(crate) fn new(most: usize) -> Refusals {
        Refusals { rows: HashMap::new(), most, beyond: [0; 2] }
    }

    pub(crate) fn note(&mut self, maker: Option<Made>, why: &'static str, bytes: u64) {
        let key = (maker, why, size_class(bytes));
        if !self.rows.contains_key(&key) && self.rows.len() >= self.most {
            self.beyond[0] += 1;
            self.beyond[1] += bytes;
            return;
        }
        let row = self.rows.entry(key).or_default();
        row[0] += 1;
        row[1] += bytes;
    }

    /// The refusals of `maker` as a line writes them, the most bytes first; empty: none.
    pub(crate) fn of(&self, maker: Option<&Made>) -> String {
        let mut mine: Vec<(&'static str, u8, [u64; 2])> = self.rows.iter().filter(|((m, _, _), _)| m.as_ref() == maker).map(|((_, why, size), n)| (*why, *size, *n)).collect();
        mine.sort_by_key(|&(why, size, n)| (std::cmp::Reverse(n[1]), why, size));
        mine.iter().map(|(why, size, n)| format!("{why}, {}: {} ({} KB)", SIZES[*size as usize], n[0], n[1] >> 10)).collect::<Vec<_>>().join("; ")
    }

    /// Every row, the most bytes first.
    pub(crate) fn sorted(&self) -> Vec<(Option<Made>, &'static str, u8, [u64; 2])> {
        let mut rows: Vec<_> = self.rows.iter().map(|((m, why, size), n)| (*m, *why, *size, *n)).collect();
        rows.sort_by_key(|&(m, why, size, n)| (std::cmp::Reverse(n[1]), why, size, m.map(|m| (m.path, m.place, m.usage, m.flags, m.init, m.table))));
        rows
    }
}

struct State {
    left: Table,
    refused: Refusals,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Whether the world began: the refreshes are booked from then on.
static WORLD: AtomicBool = AtomicBool::new(false);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(|| State { left: Table::new(ROWS), refused: Refusals::new(ROWS) }))
}

/// The regions the line by region keeps apart, by the account's number plus one (0: free);
/// and their cells by [`Left`]: refreshes, bytes asked, bytes copied.
static REGION_OF: [AtomicUsize; REGIONS] = [const { AtomicUsize::new(0) }; REGIONS];
static BY_REGION: [[[AtomicU64; 3]; 5]; REGIONS] = [const { [const { [const { AtomicU64::new(0) }; 3] }; 5] }; REGIONS];

/// The cell of the account's region `region`: its own while there are free ones, else the
/// last one's (whose name then says so).
fn region_cell(region: usize) -> usize {
    for (i, cell) in REGION_OF.iter().enumerate() {
        match cell.compare_exchange(0, region + 1, Relaxed, Relaxed) {
            Ok(_) => return i,
            Err(held) if held == region + 1 => return i,
            Err(_) => {}
        }
    }
    REGION_OF[REGIONS - 1].store(usize::MAX, Relaxed);
    REGIONS - 1
}

/// The world began.
pub(crate) fn world_began() {
    WORLD.store(true, Relaxed);
}

/// The processor refreshed `[from, to)` of a copy of write-combined title memory of the class
/// `class` and copied `copied` bytes; `len` is the copy's size.
pub(crate) fn refreshed(class: Left, from: usize, to: usize, copied: usize, len: u64) {
    if !on() {
        return;
    }
    let region = crate::ownbuf::account::region(from);
    let cells = &BY_REGION[region_cell(region)][class as usize];
    cells[0].fetch_add(1, Relaxed);
    cells[1].fetch_add((to - from) as u64, Relaxed);
    cells[2].fetch_add(copied as u64, Relaxed);
    if !WORLD.load(Relaxed) {
        return;
    }
    let object = crate::port_classes::made_at_processor(from);
    let key = Key { region: region.min(u8::MAX as usize) as u8, class: class as u8, size: size_class(object.as_ref().map_or(len, |o| o.len)), maker: object.as_ref().map(|o| o.made) };
    let (buffer, way) = object.map_or((None, [0; 3]), |o| (Some((o.start, o.len)), [o.count, o.locks, o.reads]));
    with(|s| s.left.note(key, buffer, way, (to - from) as u64, copied as u64));
}

thread_local! {
    /// The object whose creation asks the pool for memory on this thread now (0: none).
    static ASKING: Cell<usize> = const { Cell::new(0) };
}

/// For `crate::cardua::allocating`: the creation of `object` asks for its memory.
pub(crate) fn asking(object: usize) {
    if on() {
        ASKING.set(object);
    }
}

/// For `crate::cardua`'s refusal: the creation that asks on this thread is refused `bytes`
/// bytes for `why`. Booked to its maker as the creation's end will key it (the object owns
/// its memory then: the title's own allocation follows a refusal).
pub(crate) fn refused(why: &'static str, bytes: u64) {
    if !on() {
        return;
    }
    let object = ASKING.replace(0);
    let maker = if object == 0 { None } else { crate::port_classes::way_so_far(object).map(|w| w.made) };
    with(|s| s.refused.note(maker, why, bytes));
}

/// The line by region, beside the census line (`frames`: the frames since the last).
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let f = frames.max(1e-9);
    let mut parts = Vec::new();
    for (i, cell) in REGION_OF.iter().enumerate() {
        let held = cell.load(Relaxed);
        if held == 0 {
            continue;
        }
        let name = if held == usize::MAX { "other regions".to_owned() } else { crate::ownbuf::account::region_name(held - 1) };
        let v: Vec<[f64; 3]> = BY_REGION[i].iter().map(|c| [c[0].swap(0, Relaxed) as f64 / f, c[1].swap(0, Relaxed) as f64 / f / 1024.0, c[2].swap(0, Relaxed) as f64 / f / 1024.0]).collect();
        parts.push(format!(
            "{name}: card-written {:.1} ({:.1}, {:.1}); never card-written, bigger than the pool's biggest {:.1} ({:.1}, {:.1}); never card-written, small enough {:.1} ({:.1}, {:.1}); windows card-written {:.1} ({:.1}, {:.1}), never {:.1} ({:.1}, {:.1})",
            v[0][0], v[0][1], v[0][2], v[1][0], v[1][1], v[1][2], v[2][0], v[2][1], v[2][2], v[3][0], v[3][1], v[3][2], v[4][0], v[4][1], v[4][2]
        ));
    }
    if parts.is_empty() {
        return;
    }
    tracing::info!("own heap, what the pool did NOT take BY REGION: refreshes per frame (KB asked, KB copied) of copies of write-combined title memory, the census line's classes for each region apart: {}", parts.join(" | "));
}

const CLASSES: [&str; 5] = [
    "card-written",
    "never card-written, bigger than the pool's biggest",
    "never card-written, small enough",
    "window, card-written",
    "window, never card-written",
];

/// Both tables, written (`when` as the port line says it; `frames`: the frames since the
/// world began, if it did).
pub(crate) fn write(when: &str, frames: Option<u64>) {
    if !on() {
        return;
    }
    let guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(state) = guard.as_ref() else {
        tracing::info!("own heap, by maker ({when}): nothing booked (no refresh of write-combined memory since the world began, no refusal)");
        return;
    };
    let n = frames.unwrap_or(0).max(1) as f64;
    let rows = state.left.sorted();
    tracing::info!(
        rows = rows.len(),
        frames_since_world = frames.unwrap_or(0),
        beyond_the_table = format_args!("{} refreshes ({} KB asked, {} KB copied)", state.left.beyond[0], state.left.beyond[1] >> 10, state.left.beyond[2] >> 10),
        "own heap, by maker ({when}): the refreshes the processor did of copies of write-combined title memory since the world began, by region, class, maker and size class; a row a line follows (at most {WRITTEN}), then the pool's refusals since the start"
    );
    let mut sums: Vec<(u8, u8)> = rows.iter().map(|(k, _)| (k.region, k.class)).collect();
    sums.dedup();
    for (region, class) in sums {
        let s = state.left.sum(region, class);
        tracing::info!(
            "own heap, by maker, sum: region={} class=\"{}\" refreshes={} a_frame={:.2} kb_asked_a_frame={:.1} kb_copied_a_frame={:.1}",
            crate::ownbuf::account::region_name(region as usize),
            CLASSES[class as usize],
            s[0],
            s[0] as f64 / n,
            s[1] as f64 / n / 1024.0,
            s[2] as f64 / n / 1024.0,
        );
    }
    // The class the pool is to end first (never card-written, small enough), then the rest.
    let order = |k: &Key| (k.class != Left::Missed as u8, k.class != Left::TooBig as u8);
    let mut printed: Vec<&(Key, &Row)> = rows.iter().collect();
    printed.sort_by_key(|(k, _)| order(k));
    let mut rest = [0u64; 3];
    for (i, (key, row)) in printed.iter().enumerate() {
        if i >= WRITTEN {
            rest = [rest[0] + row.refreshes, rest[1] + row.asked, rest[2] + row.copied];
            continue;
        }
        let buffers: Vec<String> = row.buffers.iter().map(|(start, len)| format!("{start:#x}+{len:#x}")).collect();
        let refusals = state.refused.of(key.maker.as_ref());
        tracing::info!(
            "own heap, by maker, row: region={} class=\"{}\" size=\"{}\" maker=\"{}\" memory=\"{}\" refreshes={} a_frame={:.2} kb_asked_a_frame={:.1} kb_copied_a_frame={:.1} buffers=[{}{}] way_made={} way_locked={} way_reads_seen={} refused_since_start=\"{}\"",
            crate::ownbuf::account::region_name(key.region as usize),
            CLASSES[key.class as usize],
            SIZES[key.size as usize],
            maker_text(key.maker.as_ref()),
            came(key.maker.as_ref()).text(),
            row.refreshes,
            row.refreshes as f64 / n,
            row.asked as f64 / n / 1024.0,
            row.copied as f64 / n / 1024.0,
            buffers.join(", "),
            if row.more { ", and more" } else { "" },
            row.way[0],
            row.way[1],
            row.way[2],
            if refusals.is_empty() { "none" } else { refusals.as_str() },
        );
    }
    if rest[0] != 0 {
        tracing::info!("own heap, by maker, rows not written: refreshes={} kb_asked={} kb_copied={}", rest[0], rest[1] >> 10, rest[2] >> 10);
    }
    let refused = state.refused.sorted();
    tracing::info!(
        rows = refused.len(),
        beyond_the_table = format_args!("{} buffers ({} KB)", state.refused.beyond[0], state.refused.beyond[1] >> 10),
        "own heap, by maker ({when}): the pool's refusals since the start by maker, reason and size class, the most bytes first; a row a line follows (at most {WRITTEN})"
    );
    let mut rest = [0u64; 2];
    for (i, (maker, why, size, count)) in refused.iter().enumerate() {
        if i >= WRITTEN {
            rest = [rest[0] + count[0], rest[1] + count[1]];
            continue;
        }
        tracing::info!(
            "own heap, by maker, refused: reason=\"{why}\" size=\"{}\" maker=\"{}\" buffers={} kb={}",
            SIZES[*size as usize],
            if maker.is_none() { "creation not told".to_owned() } else { maker_text(maker.as_ref()) },
            count[0],
            count[1] >> 10,
        );
    }
    if rest[0] != 0 {
        tracing::info!("own heap, by maker, refusals not written: buffers={} kb={}", rest[0], rest[1] >> 10);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn maker(path: u32, flags: u16, init: u8) -> Made {
        Made { path, place: 0x226c559, usage: 0x88, flags, init, table: 0x61e0360 }
    }

    #[test]
    fn sizes_are_classed_with_the_pools_biggest_in_the_fourth() {
        assert_eq!(size_class(0), 0);
        assert_eq!(size_class(4095), 0);
        assert_eq!(size_class(4096), 1);
        assert_eq!(size_class((64 << 10) - 1), 1);
        assert_eq!(size_class(64 << 10), 2);
        assert_eq!(size_class((1 << 20) - 1), 2);
        assert_eq!(size_class(1 << 20), 3);
        assert_eq!(size_class(16 << 20), 3, "the pool takes a buffer of exactly its biggest");
        assert_eq!(size_class((16 << 20) + 1), 4);
        assert_eq!(size_class(u64::MAX), 4);
    }

    #[test]
    fn how_a_buffer_came_by_its_memory_reads_from_its_flags_and_initialiser() {
        assert_eq!(came(None), Came::NoObject);
        assert_eq!(came(Some(&maker(u32::MAX, 0x168d, 0))), Came::NoObject, "the kind of all ways beyond the table's room");
        // Owns its memory: allocated at the place the pool is asked at, whatever it was handed.
        assert_eq!(came(Some(&maker(0x6ebb35, 0x168d, 0))), Came::Allocated);
        assert_eq!(came(Some(&maker(0x6ebb35, 0x168d, 1))), Came::Allocated, "bytes to copy in");
        assert_eq!(came(Some(&maker(0x6ebb35, 0x168d, 3))), Came::Allocated);
        // Does not own it: handed memory, or nothing seen.
        assert_eq!(came(Some(&maker(0x131a2ab, 0x1689, 2))), Came::HandedIn);
        assert_eq!(came(Some(&maker(0x131a2ab, 0x1689, 3))), Came::HandedIn);
        assert_eq!(came(Some(&maker(0x4ec5496, 0x1689, 0))), Came::NotOwned);
        assert_eq!(came(Some(&maker(0x4ec5496, 0x1689, 0x80))), Came::NotOwned, "a creation whose beginning was not seen");
    }

    #[test]
    fn refreshes_are_booked_by_key_with_a_few_buffers_named() {
        let mut t = Table::new(3);
        let key = |class: Left, size: u8, m: Option<Made>| Key { region: 9, class: class as u8, size, maker: m };
        let a = key(Left::Missed, 1, Some(maker(1, 0x168d, 0)));
        for i in 0..8u64 {
            t.note(a, Some((0x1000 * (i % 7), 0x800)), [i, 1, 0], 0x800, 0x100);
        }
        let row = &t.rows[&a];
        assert_eq!((row.refreshes, row.asked, row.copied), (8, 8 * 0x800, 8 * 0x100));
        assert_eq!(row.buffers.len(), STARTS);
        assert!(row.more, "a seventh buffer is counted, not named");
        assert_eq!(row.way, [7, 1, 0], "the way as it stood at the last refresh");
        // The same buffer twice is named once; no object: no buffer named.
        let b = key(Left::CardWritten, 3, None);
        t.note(b, None, [0; 3], 4096, 0);
        t.note(b, None, [0; 3], 4096, 0);
        assert!(t.rows[&b].buffers.is_empty() && !t.rows[&b].more);
        // Another class, size or maker is another row; a full table sums what comes new.
        let c = key(Left::Missed, 2, Some(maker(1, 0x168d, 0)));
        t.note(c, Some((0x9000, 0x20000)), [1, 0, 0], 0x20000, 0);
        let d = key(Left::Missed, 1, Some(maker(2, 0x168d, 0)));
        t.note(d, Some((0x5000, 0x800)), [1, 0, 0], 0x800, 0x10);
        t.note(d, Some((0x5000, 0x800)), [1, 0, 0], 0x800, 0x10);
        assert_eq!(t.rows.len(), 3);
        assert_eq!(t.beyond, [2, 0x1000, 0x20]);
        // A row the table has still counts when it is full.
        t.note(a, None, [9, 1, 0], 1, 0);
        assert_eq!(t.rows[&a].refreshes, 9);
        // Sorted by region and class (the census's order), the most refreshed first; summed.
        let order: Vec<Key> = t.sorted().iter().map(|(k, _)| *k).collect();
        assert_eq!(order, [b, a, c]);
        assert_eq!(t.sum(9, Left::Missed as u8), [10, 8 * 0x800 + 1 + 0x20000, 8 * 0x100]);
        assert_eq!(t.sum(9, Left::TooBig as u8), [0; 3]);
        assert_eq!(t.sum(8, Left::Missed as u8), [0; 3], "another region");
    }

    #[test]
    fn refusals_are_booked_by_maker_reason_and_size_class() {
        let mut r = Refusals::new(3);
        let (a, b) = (Some(maker(1, 0x168d, 0)), Some(maker(2, 0x168d, 0)));
        r.note(a, "size", 24 << 20);
        r.note(a, "size", 46 << 20);
        r.note(a, "the title locked one made this way", 4096);
        r.note(b, "pool full", 1 << 20);
        // Full: a new key is summed, one the table has still counts.
        r.note(None, "creation not told or no pool", 512);
        r.note(b, "pool full", 2 << 20);
        assert_eq!(r.beyond, [1, 512]);
        assert_eq!(r.of(a.as_ref()), "size, above 16 MiB: 2 (71680 KB); the title locked one made this way, 4 to 64 KiB: 1 (4 KB)");
        assert_eq!(r.of(b.as_ref()), "pool full, 1 to 16 MiB: 2 (3072 KB)");
        assert_eq!(r.of(None), "", "nothing booked to it");
        assert_eq!(r.of(Some(&maker(3, 0x168d, 0))), "");
        let rows = r.sorted();
        assert_eq!(rows.iter().map(|x| x.3).collect::<Vec<_>>(), [[2, 70 << 20], [2, 3 << 20], [1, 4096]]);
    }

    #[test]
    fn a_maker_reads_as_the_maker_tables_columns() {
        assert_eq!(maker_text(None), "none");
        assert_eq!(maker_text(Some(&maker(0x6ebb35, 0x168d, 0))), "title+0x6ebb35 from title+0x226c559 usage 0x88 flags 0x168d init 0x0 table title+0x61e0360");
        assert_eq!(maker_text(Some(&maker(u32::MAX, 0, 0))), "more ways than the table keeps");
    }
}
