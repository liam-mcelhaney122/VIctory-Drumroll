//! Diagnostics: what happens to named title buffers, per 64 KiB block and per
//! frame (`VICTORY_BUFFER_MAP=<address>+<length>[,...]`, as the traffic line
//! prints them; builds with diagnostics; off unless set).
//!
//! The question it answers: a title buffer whose copy in the card's memory
//! (`crate::shadow::cards`) has traffic both ways may be a pool (some pieces
//! the processor fills, others shaders write, never the same bytes), a real
//! exchange (the same bytes written by both), or an artefact of the layer
//! (bytes it landed and sent up again; pieces sent or fetched though their
//! bytes did not change). Each has another remedy.
//!
//! For `VICTORY_BUFFER_MAP_FRAMES` frames (60 unless given, at most 600) from
//! each of the times `VICTORY_BUFFER_MAP_AT` gives (seconds after the first
//! present, `160,190` unless given), of every 64 KiB block of the named
//! ranges, a frame:
//! - bytes marked to go up and why ([`Why`]: which path of the layer decided
//!   they changed), and the bytes that went up, each 4 KiB page of them told
//!   apart by what the card was last known to hold of it: other bytes (a real
//!   change), the bytes last sent (sent again unchanged), the bytes last
//!   fetched (an echo of a landing, through this copy or another), or not
//!   known yet. Known is a hash of the page as it last crossed the bus, either
//!   way, by title address;
//! - bytes shaders were declared to write in a submission and bytes compared
//!   on the card (summed over the frame's submissions), and which pipelines
//!   declared which ranges (their shaders' hashes, as the runtime logs them);
//! - bytes fetched, in pages that held bytes the CPU's side did not have and
//!   in pages that held the same (fetched for the 64 KiB piece's sake), and
//!   bytes put into title memory;
//! - bytes the layer copied there on the CPU for the title (its buffer
//!   copies), and from where;
//! - pages first read or first written by code that is not the layer's
//!   copies, if `VICTORY_READ_SITES` guards the same ranges in the same frames
//!   (`crate::readsites` calls [`touched`]), and write faults on guarded views
//!   (`crate::watch` calls [`faulted`]), each with its instruction.
//!
//! With `VICTORY_BUFFER_MAP_OUT=<file>` the rows go to `<file>.<n>.tsv`, one
//! line per block and frame in which anything happened, and the summary to
//! `<file>.<n>.txt`; the summary is logged either way: per buffer the blocks
//! and pages only the processor wrote, only shaders wrote, both wrote, and
//! megabytes a frame in each class.
//!
//! And of each page, dword by dword, which the processor's side changed
//! (title memory held another value than the CPU's side when a refresh took
//! it) and which shaders changed (the card held another value than the CPU's
//! side when it was fetched): a page both wrote holds dwords both wrote (the
//! same bytes: an exchange) or it does not (neighbours: a pool cut finer than
//! a page).
//!
//! What it holds while a window is on: 184 bytes a block twice and 32 bytes a
//! page (1.9 MB for 140 MB of named buffers), 256 bytes for each of at most
//! 8,192 pages with changed dwords, let go when the window is over, and from
//! the first window on a megabyte of notes for the fault handler. What it costs: a hash
//! of every 4 KiB page sent up or fetched in the named ranges, and a compare
//! of each fetched page with the CPU's side.
//!
//! What it cannot tell: a value written over the same value; a fetch done
//! without `crate::land` (`VICTORY_LAND=0`) is not seen.
#![cfg(feature = "diagnostics")]

use std::cell::Cell;
use std::collections::HashMap;
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Mutex, OnceLock};

const BLOCK: usize = 64 << 10;
const PAGE: usize = 4096;

/// Which path of the layer decided that bytes of a copy's CPU side changed
/// and are to go up.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Why {
    /// None of the others said (what a thread marks outside every scope).
    #[allow(dead_code)]
    Other = 0,
    /// The copy never held the page.
    First = 1,
    /// The kernel's write watch said the page was written.
    Watch = 2,
    /// The guards said so (a write fault on a read-only view, or a write of
    /// ours noted beside the guard).
    Guard = 3,
    /// Memory nobody watches: the page differed (`VICTORY_UNWATCHED_COMPARE`),
    /// or was copied whole.
    Unwatched = 4,
    /// A page a landing was noted in held other bytes than the landing's
    /// (`VICTORY_LAND_ECHO`).
    Landed = 5,
    /// A title buffer copy the layer did on the CPU.
    LayerCopy = 6,
    /// Title bytes put in under shader writes.
    Under = 7,
    /// Sent again as the CPU's side has it.
    Resend = 8,
}

const WHYS: usize = 9;
const WHY_NAMES: [&str; WHYS] =
    ["other", "first take", "write watch", "guards", "unwatched", "landing and title", "layer copy", "under shader writes", "resend"];

thread_local! {
    static WHY: Cell<u8> = const { Cell::new(0) };
    /// The name of the pipeline being bound (`crate::draw`'s `bind`), while it is.
    static BY: Cell<(*const u8, usize)> = const { Cell::new((std::ptr::null(), 0)) };
}

/// Puts back the reason that held before.
pub(crate) struct Scope(u8);

impl Drop for Scope {
    fn drop(&mut self) {
        WHY.set(self.0);
    }
}

/// Until the scope ends, bytes this thread marks to go up are marked for `why`.
pub(crate) fn why(why: Why) -> Scope {
    Scope(WHY.replace(why as u8))
}

/// The reason that holds on this thread, to carry to another ([`why_as`]).
pub(crate) fn why_now() -> u8 {
    WHY.get()
}

/// [`why`] of a reason carried from another thread.
pub(crate) fn why_as(why: u8) -> Scope {
    Scope(WHY.replace(why))
}

/// Ends the pipeline's turn.
pub(crate) struct Bound((*const u8, usize));

impl Drop for Bound {
    fn drop(&mut self) {
        BY.set(self.0);
    }
}

/// Until the scope ends, shader writes this thread declares are `name`'s (a
/// pipeline's shaders). `name` outlives the scope.
pub(crate) fn by(name: &str) -> Bound {
    Bound(BY.replace((name.as_ptr(), name.len())))
}

/// What the switches say.
struct Settings {
    ranges: Vec<(usize, usize)>,
    times: Vec<u64>,
    frames: u64,
    out: Option<String>,
}

fn settings() -> Option<&'static Settings> {
    static SETTINGS: OnceLock<Option<Settings>> = OnceLock::new();
    SETTINGS
        .get_or_init(|| {
            let ranges = aligned(&crate::cardonly::parse(&std::env::var("VICTORY_BUFFER_MAP").ok()?));
            if ranges.is_empty() {
                return None;
            }
            let times = std::env::var("VICTORY_BUFFER_MAP_AT").unwrap_or_else(|_| "160,190".into());
            let times: Vec<u64> = times.split(',').filter_map(|t| t.trim().parse().ok()).collect();
            let frames = std::env::var("VICTORY_BUFFER_MAP_FRAMES").ok().and_then(|f| f.trim().parse().ok()).unwrap_or(60u64).clamp(1, 600);
            let out = std::env::var("VICTORY_BUFFER_MAP_OUT").ok().filter(|o| !o.is_empty());
            let named: Vec<String> = ranges.iter().map(|&(a, b)| format!("{a:#x}+{:#x}", b - a)).collect();
            tracing::warn!(
                ranges = ?named,
                at = ?times,
                frames,
                out = out.as_deref().unwrap_or("the log only"),
                "buffer map (VICTORY_BUFFER_MAP): these ranges of title memory are mapped by 64 KiB block for the frames asked for"
            );
            let _ = NAMED.set(ranges.clone());
            Some(Settings { ranges, times, frames, out })
        })
        .as_ref()
}

/// Ranges widened to whole 64 KiB blocks, joined again.
fn aligned(ranges: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for &(a, b) in ranges {
        let (a, b) = (a / BLOCK * BLOCK, b.div_ceil(BLOCK) * BLOCK);
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The named ranges, once a window was armed: what the hooks look at first.
static NAMED: OnceLock<Vec<(usize, usize)>> = OnceLock::new();
/// Whether a window is on.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Whether a window is on and `[from, to)` of title memory meets a named range.
pub(crate) fn watched(from: usize, to: usize) -> bool {
    ACTIVE.load(Relaxed) && NAMED.get().is_some_and(|named| named.iter().any(|r| r.0 < to && from < r.1))
}

/// The 64 KiB pages of the named ranges that the title shows at other
/// addresses too (views of the same physical pages), as (other address, the
/// address in the named range), by the first: as they were when the window
/// began. What code does through such a view it does to the named range, and
/// only its address says otherwise.
static ALIASES: std::sync::atomic::AtomicPtr<Vec<(usize, usize)>> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

/// The address in a named range of the byte the title sees at `at`, if a
/// window is on and it is one. Takes no lock and allocates nothing.
fn named_of(at: usize) -> Option<usize> {
    if !ACTIVE.load(Relaxed) {
        return None;
    }
    if NAMED.get()?.iter().any(|r| r.0 <= at && at < r.1) {
        return Some(at);
    }
    let aliases = ALIASES.load(Acquire);
    // SAFETY: a vector leaked when its window began, never changed after.
    let aliases = unsafe { aliases.as_ref() }?;
    alias_in(aliases, at)
}

fn alias_in(aliases: &[(usize, usize)], at: usize) -> Option<usize> {
    let i = aliases.partition_point(|a| a.0 <= at);
    let (other, named) = *aliases.get(i.checked_sub(1)?)?;
    (at - other < BLOCK).then(|| named + (at - other))
}

/// For a window that begins: where else the title shows the named ranges'
/// pages (`shown`: per 64 KiB page of `[start, end)` its other addresses, as
/// `crate::inplace::shown_elsewhere` gives them). The pairs for [`ALIASES`],
/// and a line per range for the log.
#[allow(clippy::type_complexity)]
fn aliases_of(ranges: &[(usize, usize)], shown: &dyn Fn(usize, usize) -> Vec<(usize, Vec<usize>)>) -> (Vec<(usize, usize)>, Vec<String>) {
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let mut lines = Vec::new();
    for &(start, end) in ranges {
        let shown = shown(start, end);
        let mut others: Vec<usize> = shown.iter().flat_map(|(_, others)| others.iter().copied()).collect();
        pairs.extend(shown.iter().flat_map(|(page, others)| others.iter().map(|&other| (other, *page))));
        others.sort_unstable();
        others.dedup();
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for other in others {
            match runs.last_mut() {
                Some(last) if last.1 == other => last.1 = other + BLOCK,
                _ => runs.push((other, other + BLOCK)),
            }
        }
        let said: Vec<String> = runs.iter().take(24).map(|r| format!("{:#x}+{:#x}", r.0, r.1 - r.0)).collect();
        lines.push(format!(
            "buffer map (VICTORY_BUFFER_MAP) {start:#x}+{:#x}: {} of its {} blocks of 64 KiB are shown at other addresses too, in {} runs there \
             (name them in VICTORY_READ_SITES to see who touches them): {}",
            end - start,
            shown.len(),
            (end - start) / BLOCK,
            runs.len(),
            if said.is_empty() { "none".to_owned() } else { said.join(",") },
        ));
    }
    pairs.sort_unstable();
    pairs.dedup_by_key(|p| p.0);
    (pairs, lines)
}

/// What happened to a block, in bytes (pages and faults where it says so).
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Row {
    /// Marked to go up, by [`Why`].
    marked: [u64; WHYS],
    /// Went up, by what the card was last known to hold of each page ([`SENT`]).
    sent: [u64; 4],
    /// Of the echoes: fetched through another copy than the one that sent.
    echo_other: u64,
    /// Declared written by shaders, compared on the card (per submission).
    declared: u64,
    compared: u64,
    /// Fetched: in pages with bytes the CPU's side did not hold, in pages
    /// that held the same.
    fetched: [u64; 2],
    /// Put into title memory.
    landed: u64,
    /// Copied there on the CPU by the layer for the title.
    copied: u64,
    /// Pages first read, first written by the title's image; by other code
    /// that is not the layer's copies.
    touched: [u64; 4],
    /// Write faults on guarded views.
    faults: u64,
}

/// Classes of bytes that went up.
const SENT: [&str; 4] = ["real", "same as last sent", "echo of a fetch", "not known"];

impl Row {
    const WORDS: usize = WHYS + 4 + 1 + 2 + 2 + 1 + 1 + 4 + 1;

    fn words(&self) -> [u64; Self::WORDS] {
        let mut w = [0; Self::WORDS];
        let all = self
            .marked
            .iter()
            .chain(&self.sent)
            .chain([&self.echo_other, &self.declared, &self.compared])
            .chain(&self.fetched)
            .chain([&self.landed, &self.copied])
            .chain(&self.touched)
            .chain([&self.faults]);
        for (to, from) in w.iter_mut().zip(all) {
            *to = *from;
        }
        w
    }

    fn any(&self) -> bool {
        self.words().iter().any(|&w| w != 0)
    }

    fn add(&mut self, other: &Row) {
        let add = |to: &mut [u64], from: &[u64]| to.iter_mut().zip(from).for_each(|(t, f)| *t += f);
        add(&mut self.marked, &other.marked);
        add(&mut self.sent, &other.sent);
        add(&mut self.fetched, &other.fetched);
        add(&mut self.touched, &other.touched);
        self.echo_other += other.echo_other;
        self.declared += other.declared;
        self.compared += other.compared;
        self.landed += other.landed;
        self.copied += other.copied;
        self.faults += other.faults;
    }
}

/// The header of the rows' file.
fn header() -> String {
    let mut h = String::from("frame\tbuffer\tblock");
    for why in WHY_NAMES {
        h += &format!("\tmarked: {why}");
    }
    for class in SENT {
        h += &format!("\tsent: {class}");
    }
    h += "\techo through another copy\tdeclared\tcompared\tfetched: new pages\tfetched: same pages\tlanded\tlayer copied";
    h += "\ttitle read pages\ttitle wrote pages\tother read pages\tother wrote pages\twrite faults\n";
    h
}

/// What a page did in a frame: a bit each, counted per page over the window.
mod flag {
    /// Went up with other bytes than the card held.
    pub(super) const REAL: usize = 0;
    /// Went up as last sent.
    pub(super) const SAME: usize = 1;
    /// Went up as last fetched.
    pub(super) const ECHO: usize = 2;
    /// Fetched with bytes the CPU's side did not hold: shaders wrote it.
    pub(super) const NEW: usize = 3;
    /// Fetched holding what the CPU's side held.
    pub(super) const FETCHED_SAME: usize = 4;
    /// First touched by code that is not the layer's copies: a read, a write.
    pub(super) const READ: usize = 5;
    pub(super) const WRITE: usize = 6;
    /// Went up before anything was known of it.
    pub(super) const UNKNOWN: usize = 7;
    pub(super) const COUNT: usize = 8;
}

/// A 4 KiB page of a named range.
#[derive(Clone, Copy, Default)]
struct Page {
    /// The hash of its bytes as they last crossed the bus (0: not known).
    known: u64,
    /// Which way that was: 1 up, 2 down.
    way: u8,
    /// Through which copy ([`State::copies`]).
    copy: u8,
    /// This frame's [`flag`]s.
    now: u8,
    /// Frames each flag was set in.
    frames: [u16; flag::COUNT],
}

/// A named range.
struct Buffer {
    start: usize,
    end: usize,
    frame: Vec<Row>,
    total: Vec<Row>,
    /// Frames anything happened in, per block.
    busy: Vec<u16>,
    pages: Vec<Page>,
    /// Declared ranges (from, to, by whom: [`State::names`]): how often.
    declared: HashMap<(usize, usize, u32), u64>,
    /// Where the layer's CPU copies into it came from (64 KiB block): bytes.
    sources: HashMap<usize, u64>,
    /// Bytes fetched of blocks in frames in which no page of the block held
    /// anything new: flagged by the compare on the card, for nothing.
    idle: u64,
}

/// The most declared ranges and sources kept per buffer, sites in all.
const MOST: usize = 4096;

/// The dwords of a page, a bit each: those the processor's side changed, and
/// those shaders changed.
type Cells = [[u64; PAGE / 4 / 64]; 2];
/// Whose dwords: [`Cells`]' first, second.
pub(crate) const PROCESSOR: usize = 0;
const SHADERS: usize = 1;
/// The most pages whose dwords are kept.
const CELLS_MOST: usize = 8192;

impl Buffer {
    fn new(start: usize, end: usize) -> Buffer {
        let blocks = (end - start) / BLOCK;
        Buffer {
            start,
            end,
            frame: vec![Row::default(); blocks],
            total: vec![Row::default(); blocks],
            busy: vec![0; blocks],
            pages: vec![Page::default(); (end - start) / PAGE],
            declared: HashMap::new(),
            sources: HashMap::new(),
            idle: 0,
        }
    }

    /// `f` for each block `[from, to)` (title addresses) meets, with the
    /// bytes of it there.
    fn spread(&mut self, from: usize, to: usize, mut f: impl FnMut(&mut Row, u64)) {
        let (from, to) = (from.max(self.start), to.min(self.end));
        let mut at = from;
        while at < to {
            let next = ((at / BLOCK + 1) * BLOCK).min(to);
            f(&mut self.frame[(at - self.start) / BLOCK], (next - at) as u64);
            at = next;
        }
    }
}

/// An instruction that touched a named range.
#[derive(Default, Clone)]
struct Site {
    pages: u64,
    /// The lowest and highest block (offsets in the buffer).
    blocks: (usize, usize),
}

/// A window's map.
struct State {
    buffers: Vec<Buffer>,
    /// Frames done, and asked for.
    done: u64,
    frames: u64,
    /// The ids of the copies seen ([`Page::copy`] is an index here, plus one).
    copies: Vec<u64>,
    /// Who declared: 0 is no pipeline (a copy done on the card, a view
    /// outside a bind).
    names: Vec<String>,
    ids: HashMap<String, u32>,
    /// Per instruction, kind (0 read, 1 write, 2 write fault) and buffer.
    sites: HashMap<(usize, u8, u8), Site>,
    /// Whether an instruction is in the title's image, and its name.
    modules: HashMap<usize, (bool, String)>,
    namer: fn(usize) -> (bool, String),
    rows: Option<std::io::BufWriter<std::fs::File>>,
    /// Notes of the fault handler lost (more than fit in a frame).
    lost: u64,
    /// By title page (its address): the dwords changed, by whom.
    cells: HashMap<usize, Box<Cells>>,
    /// Pages whose dwords were not kept (more than [`CELLS_MOST`]).
    cells_lost: u64,
}

/// A hash of a page's bytes; never 0.
fn hash(bytes: &[u8]) -> u64 {
    let mut h = 0x9e37_79b9_7f4a_7c15u64 ^ bytes.len() as u64;
    let mut words = bytes.chunks_exact(8);
    for w in &mut words {
        h = (h ^ u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]])).wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^= h >> 29;
    }
    for &b in words.remainder() {
        h = (h ^ u64::from(b)).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    }
    (h ^ h >> 32) | 1
}

/// The buffers `[from, to)` meets, with their numbers.
fn meeting(buffers: &mut [Buffer], from: usize, to: usize) -> impl Iterator<Item = (usize, &mut Buffer)> {
    buffers.iter_mut().enumerate().filter(move |(_, b)| b.start < to && from < b.end)
}

impl State {
    fn new(ranges: &[(usize, usize)], frames: u64, namer: fn(usize) -> (bool, String)) -> State {
        State {
            buffers: aligned(ranges).into_iter().map(|(a, b)| Buffer::new(a, b)).collect(),
            done: 0,
            frames,
            copies: Vec::new(),
            names: vec!["no pipeline (a copy done on the card, or a view outside a bind)".into()],
            ids: HashMap::new(),
            sites: HashMap::new(),
            modules: HashMap::new(),
            namer,
            rows: None,
            lost: 0,
            cells: HashMap::new(),
            cells_lost: 0,
        }
    }

    /// The dwords of title memory `[title, title + len)` (in a named range)
    /// that differ between `a` and `b` were changed by `who`.
    ///
    /// # Safety
    /// `a` and `b` are readable for `len` bytes.
    unsafe fn differing(&mut self, who: usize, title: usize, a: *const u8, b: *const u8, len: usize) {
        let mut at = title;
        while at < title + len {
            let next = ((at / PAGE + 1) * PAGE).min(title + len);
            // SAFETY: the caller's.
            let (x, y) = unsafe { (std::slice::from_raw_parts(a.add(at - title), next - at), std::slice::from_raw_parts(b.add(at - title), next - at)) };
            if x != y && self.buffers.iter().any(|b| b.start <= at && at < b.end) {
                let page = at / PAGE * PAGE;
                if self.cells.len() >= CELLS_MOST && !self.cells.contains_key(&page) {
                    self.cells_lost += 1;
                } else {
                    let cells = self.cells.entry(page).or_insert_with(|| Box::new([[0; PAGE / 4 / 64]; 2]));
                    let first = (at - page) / 4;
                    // (A dword cut by the range's end counts if its bytes here differ.)
                    for (k, (p, q)) in x.chunks(4).zip(y.chunks(4)).enumerate() {
                        if p != q {
                            let dword = first + k;
                            cells[who][dword / 64] |= 1 << (dword % 64);
                        }
                    }
                }
            }
            at = next;
        }
    }

    fn copy_index(&mut self, id: u64) -> u8 {
        let at = self.copies.iter().position(|&c| c == id).unwrap_or_else(|| {
            self.copies.push(id);
            self.copies.len() - 1
        });
        (at % 255) as u8 + 1
    }

    /// Title memory `[from, to)` was marked to go up.
    fn mark(&mut self, why: u8, from: usize, to: usize) {
        let why = usize::from(why).min(WHYS - 1);
        for (_, b) in meeting(&mut self.buffers, from, to) {
            b.spread(from, to, |row, bytes| row.marked[why] += bytes);
        }
    }

    /// Offsets `ranges` (in order, apart) of copy `id` of title memory
    /// `[start, start + len)` went up, from its CPU side at `data`.
    ///
    /// # Safety
    /// `data` is readable for `len` bytes.
    unsafe fn sent(&mut self, id: u64, start: usize, len: usize, data: *const u8, ranges: &[(usize, usize)]) {
        let copy = self.copy_index(id);
        for (_, b) in meeting(&mut self.buffers, start, start + len) {
            // The bytes of each page, the page's runs summed.
            let mut page: Option<(usize, u64)> = None;
            let classify = |b: &mut Buffer, at: usize, bytes: u64| {
                let p = &mut b.pages[(at - b.start) / PAGE];
                let whole = at >= start && at + PAGE <= start + len;
                let mut held = [0u8; PAGE];
                if whole {
                    // SAFETY: the caller's; the page lies in the copy.
                    unsafe { std::ptr::copy_nonoverlapping(data.add(at - start), held.as_mut_ptr(), PAGE) };
                }
                let now = whole.then(|| hash(&held));
                let class = match (now, p.way) {
                    (Some(now), 1) if now == p.known => 1,
                    (Some(now), 2) if now == p.known => 2,
                    (Some(_), 1 | 2) => 0,
                    _ => 3,
                };
                let row = &mut b.frame[(at - b.start) / BLOCK];
                row.sent[class] += bytes;
                if class == 2 && p.copy != copy {
                    row.echo_other += bytes;
                }
                p.now |= 1 << [flag::REAL, flag::SAME, flag::ECHO, flag::UNKNOWN][class];
                (p.known, p.way, p.copy) = (now.unwrap_or(0), u8::from(now.is_some()), copy);
            };
            for &(from, to) in ranges {
                let (from, to) = ((start + from).max(b.start), (start + to).min(b.end));
                let mut at = from;
                while at < to {
                    let next = ((at / PAGE + 1) * PAGE).min(to);
                    let base = at / PAGE * PAGE;
                    match &mut page {
                        Some((last, bytes)) if *last == base => *bytes += (next - at) as u64,
                        _ => {
                            if let Some((last, bytes)) = page.replace((base, (next - at) as u64)) {
                                classify(b, last, bytes);
                            }
                        }
                    }
                    at = next;
                }
            }
            if let Some((last, bytes)) = page {
                classify(b, last, bytes);
            }
        }
    }

    /// Shaders bound as `by` (0: none) may write title memory `[from, to)`:
    /// as recorded, whenever its list is submitted.
    fn declare(&mut self, by: &str, from: usize, to: usize) {
        let by = match (by.is_empty(), self.ids.get(by)) {
            (true, _) => 0,
            (false, Some(&id)) => id,
            (false, None) => {
                self.names.push(by.to_owned());
                self.ids.insert(by.to_owned(), self.names.len() as u32 - 1);
                self.names.len() as u32 - 1
            }
        };
        for (_, b) in meeting(&mut self.buffers, from, to) {
            let key = (from.max(b.start), to.min(b.end), by);
            if b.declared.len() < MOST || b.declared.contains_key(&key) {
                *b.declared.entry(key).or_default() += 1;
            }
        }
    }

    /// A submission's shaders may write title memory `[from, to)`; whether
    /// the card compares it afterwards.
    fn plan(&mut self, from: usize, to: usize, compared: bool) {
        for (_, b) in meeting(&mut self.buffers, from, to) {
            b.spread(from, to, |row, bytes| {
                row.declared += bytes;
                row.compared += if compared { bytes } else { 0 };
            });
        }
    }

    /// `len` bytes at `now` were fetched from copy `id` for title memory at
    /// `title`; `held` is the CPU's side of them, before they are landed.
    ///
    /// # Safety
    /// `now` and `held` are readable for `len` bytes.
    unsafe fn fetch(&mut self, id: u64, title: usize, now: *const u8, held: *const u8, len: usize) {
        let copy = self.copy_index(id);
        // SAFETY: the caller's.
        unsafe { self.differing(SHADERS, title, now, held, len) };
        for (_, b) in meeting(&mut self.buffers, title, title + len) {
            let (from, to) = (title.max(b.start), (title + len).min(b.end));
            let mut at = from;
            while at < to {
                let next = ((at / PAGE + 1) * PAGE).min(to);
                // SAFETY: the caller's.
                let (card, cpu) = unsafe {
                    (std::slice::from_raw_parts(now.add(at - title), next - at), std::slice::from_raw_parts(held.add(at - title), next - at))
                };
                let new = card != cpu;
                b.frame[(at - b.start) / BLOCK].fetched[usize::from(!new)] += (next - at) as u64;
                let p = &mut b.pages[(at - b.start) / PAGE];
                p.now |= 1 << if new { flag::NEW } else { flag::FETCHED_SAME };
                let whole = next - at == PAGE;
                (p.known, p.way, p.copy) = (if whole { hash(card) } else { 0 }, if whole { 2 } else { 0 }, copy);
                at = next;
            }
        }
    }

    /// `put` bytes went into title memory at `title` (a piece within one block).
    fn land(&mut self, title: usize, put: u64) {
        for (_, b) in meeting(&mut self.buffers, title, title + 1) {
            b.frame[(title - b.start) / BLOCK].landed += put;
        }
    }

    /// The layer copied `[src, src + len)` to `[dst, dst + len)` on the CPU
    /// for the title.
    fn copy(&mut self, dst: usize, src: usize, len: usize) {
        for (_, b) in meeting(&mut self.buffers, dst, dst + len) {
            b.spread(dst, dst + len, |row, bytes| row.copied += bytes);
            let (from, to) = (dst.max(b.start), (dst + len).min(b.end));
            let source = (src + (from - dst)) / BLOCK * BLOCK;
            if b.sources.len() < MOST || b.sources.contains_key(&source) {
                *b.sources.entry(source).or_default() += (to - from) as u64;
            }
        }
    }

    /// The instruction at `instruction` touched title memory at `at`: its
    /// page's first read (kind 0) or write (1) of the frame, or a write fault
    /// on a guarded view (2).
    fn touch(&mut self, instruction: usize, at: usize, kind: u8) {
        let namer = self.namer;
        let title = self.modules.entry(instruction).or_insert_with(|| namer(instruction)).0;
        let room = self.sites.len() < MOST;
        let Some((i, b)) = meeting(&mut self.buffers, at, at + 1).next() else {
            return;
        };
        let block = (at - b.start) / BLOCK;
        let row = &mut b.frame[block];
        if kind == 2 {
            row.faults += 1;
        } else {
            row.touched[usize::from(kind & 1) + if title { 0 } else { 2 }] += 1;
            b.pages[(at - b.start) / PAGE].now |= 1 << if kind == 0 { flag::READ } else { flag::WRITE };
        }
        let key = (instruction, kind, i as u8);
        if room || self.sites.contains_key(&key) {
            let site = self.sites.entry(key).or_insert_with(|| Site { pages: 0, blocks: (block, block) });
            site.pages += 1;
            site.blocks = (site.blocks.0.min(block), site.blocks.1.max(block));
        }
    }

    /// A frame is over: its rows as text (the blocks anything happened in),
    /// added to the window's and cleared.
    fn end_frame(&mut self, frame: u64) -> String {
        let mut text = String::new();
        for b in &mut self.buffers {
            for (i, row) in b.frame.iter_mut().enumerate() {
                if !row.any() {
                    continue;
                }
                text += &format!("{frame}\t{:#x}\t{:#x}", b.start, i * BLOCK);
                for w in row.words() {
                    text += &format!("\t{w}");
                }
                text.push('\n');
                b.total[i].add(row);
                b.busy[i] += 1;
                if row.fetched[0] == 0 {
                    b.idle += row.fetched[1];
                }
                *row = Row::default();
            }
            for p in b.pages.iter_mut().filter(|p| p.now != 0) {
                for bit in 0..flag::COUNT {
                    p.frames[bit] += u16::from(p.now >> bit & 1);
                }
                p.now = 0;
            }
        }
        self.done += 1;
        text
    }

    /// The window's summary, a few lines per buffer.
    fn summary(&self) -> Vec<String> {
        let frames = self.done.max(1) as f64;
        let mb = |bytes: u64| bytes as f64 / 1e6 / frames;
        let mut out = Vec::new();
        for (index, b) in self.buffers.iter().enumerate() {
            let name = format!("{:#x}+{:#x}", b.start, b.end - b.start);
            // By page: who wrote it in the window.
            let cpu = |p: &Page| p.frames[flag::REAL] > 0;
            let shader = |p: &Page| p.frames[flag::NEW] > 0;
            let class = |cpu: bool, shader: bool| match (cpu, shader) {
                (true, false) => 0,
                (false, true) => 1,
                (true, true) => 2,
                (false, false) => 3,
            };
            const CLASSES: [&str; 4] = ["only the processor wrote", "only shaders wrote", "both wrote", "neither wrote"];
            let mut pages = [0u64; 4];
            let mut blocks = [0u64; 4];
            // Per class of block: sent (by [`SENT`]), fetched (new, same), marked.
            let mut moved = [[0u64; 6]; 4];
            let mut runs: [Vec<(usize, usize)>; 4] = Default::default();
            // Pages only shaders wrote that no code touched: what a part kept
            // on the card would hold, and what is fetched of them.
            let (mut keep_pages, mut keep_bytes, mut keep_every) = (0u64, 0u64, 0u64);
            let mut both_pages: Vec<String> = Vec::new();
            for (i, total) in b.total.iter().enumerate() {
                let of = &b.pages[i * (BLOCK / PAGE)..(i + 1) * (BLOCK / PAGE)];
                for (k, p) in of.iter().enumerate() {
                    let c = class(cpu(p), shader(p));
                    pages[c] += 1;
                    let traffic = p.frames.iter().any(|&f| f > 0);
                    if c == 3 && !traffic {
                        pages[3] -= 1;
                    }
                    if c == 1 && p.frames[flag::READ] == 0 && p.frames[flag::WRITE] == 0 && p.frames[flag::UNKNOWN] == 0 {
                        keep_pages += 1;
                        keep_bytes += u64::from(p.frames[flag::NEW] + p.frames[flag::FETCHED_SAME]) * PAGE as u64;
                        keep_every += u64::from(u64::from(p.frames[flag::NEW]) + 1 >= self.done);
                    }
                    if c == 2 && both_pages.len() < 12 {
                        both_pages.push(format!(
                            "+{:#x} (processor {} frames, shaders {})",
                            i * BLOCK + k * PAGE,
                            p.frames[flag::REAL],
                            p.frames[flag::NEW]
                        ));
                    }
                }
                let c = class(of.iter().any(cpu), of.iter().any(shader));
                if c == 3 && !total.any() {
                    continue;
                }
                blocks[c] += 1;
                for (to, from) in moved[c].iter_mut().zip(total.sent.iter().chain(&total.fetched)) {
                    *to += from;
                }
                match runs[c].last_mut() {
                    Some(last) if last.1 == i * BLOCK => last.1 = (i + 1) * BLOCK,
                    _ => runs[c].push((i * BLOCK, (i + 1) * BLOCK)),
                }
            }
            let mut all = Row::default();
            b.total.iter().for_each(|t| all.add(t));
            let sent: u64 = all.sent.iter().sum();
            out.push(format!(
                "buffer map (VICTORY_BUFFER_MAP) {name} over {} frames: {} blocks of 64 KiB: {}, {} with nothing; pages of 4 KiB: {}",
                self.done,
                b.total.len(),
                (0..4).map(|c| format!("{} {}", blocks[c], CLASSES[c])).collect::<Vec<_>>().join(", "),
                b.total.len() as u64 - blocks.iter().sum::<u64>(),
                (0..4).map(|c| format!("{} {}", pages[c], CLASSES[c])).collect::<Vec<_>>().join(", "),
            ));
            out.push(format!(
                "  {name} per frame: {:.2} MB up ({}; echo through another copy {:.2}); marked to go up: {}",
                mb(sent),
                (0..4).map(|c| format!("{} {:.2}", SENT[c], mb(all.sent[c]))).collect::<Vec<_>>().join(", "),
                mb(all.echo_other),
                (0..WHYS).filter(|&w| all.marked[w] > 0).map(|w| format!("{} {:.2}", WHY_NAMES[w], mb(all.marked[w]))).collect::<Vec<_>>().join(", "),
            ));
            out.push(format!(
                "  {name} per frame: {:.1} MB declared written by shaders, {:.1} MB compared on the card, {:.2} MB fetched ({:.2} in pages with new \
                 bytes, {:.2} in pages that held the same, {:.2} of that in blocks with no new page that frame), {:.2} MB put into title memory; \
                 {:.2} MB copied there on the CPU by the layer for the title",
                mb(all.declared),
                mb(all.compared),
                mb(all.fetched[0] + all.fetched[1]),
                mb(all.fetched[0]),
                mb(all.fetched[1]),
                mb(b.idle),
                mb(all.landed),
                mb(all.copied),
            ));
            for c in 0..4 {
                if blocks[c] == 0 {
                    continue;
                }
                let m = &moved[c];
                let said: Vec<String> = runs[c].iter().take(24).map(|r| format!("+{:#x}..{:#x}", r.0, r.1)).collect();
                out.push(format!(
                    "  {name} blocks {}: {} ({:.2} MB up a frame: real {:.2}, same {:.2}, echo {:.2}, not known {:.2}; {:.2} MB fetched: new {:.2}, same \
                     {:.2}): {}{}",
                    CLASSES[c],
                    blocks[c],
                    mb(m[..4].iter().sum()),
                    mb(m[0]),
                    mb(m[1]),
                    mb(m[2]),
                    mb(m[3]),
                    mb(m[4] + m[5]),
                    mb(m[4]),
                    mb(m[5]),
                    said.join(" "),
                    if runs[c].len() > 24 { format!(" and {} more runs", runs[c].len() - 24) } else { String::new() },
                ));
            }
            out.push(format!(
                "  {name} pages only shaders wrote that no code touched and nothing went up to: {keep_pages} ({:.2} MB), {keep_every} of them written in \
                 every frame; {:.2} MB a frame fetched of them; pages both wrote: {}",
                keep_pages as f64 * PAGE as f64 / 1e6,
                mb(keep_bytes),
                if both_pages.is_empty() { "none".to_owned() } else { both_pages.join(", ") },
            ));
            out.push(format!(
                "  {name} code that is not the layer's copies, per frame: {:.1} pages read first and {:.1} written first by the title's image, {:.1} and \
                 {:.1} by other code; {:.1} write faults on guarded views",
                all.touched[0] as f64 / frames,
                all.touched[1] as f64 / frames,
                all.touched[2] as f64 / frames,
                all.touched[3] as f64 / frames,
                all.faults as f64 / frames,
            ));
            // Dword by dword: pages both changed, and the dwords both changed.
            let count = |words: &[u64]| words.iter().map(|w| u64::from(w.count_ones())).sum::<u64>();
            let mut dwords = [0u64; 3];
            let mut pages_with = [0u64; 4];
            let mut shared: Vec<(usize, u64, u64, u64)> = Vec::new();
            for (&page, cells) in self.cells.iter().filter(|(page, _)| b.start <= **page && **page < b.end) {
                let both: Vec<u64> = cells[PROCESSOR].iter().zip(&cells[SHADERS]).map(|(p, s)| p & s).collect();
                let (p, s, both) = (count(&cells[PROCESSOR]), count(&cells[SHADERS]), count(&both));
                dwords[0] += p;
                dwords[1] += s;
                dwords[2] += both;
                pages_with[0] += u64::from(p > 0 && s == 0);
                pages_with[1] += u64::from(s > 0 && p == 0);
                pages_with[2] += u64::from(p > 0 && s > 0 && both == 0);
                pages_with[3] += u64::from(both > 0);
                if p > 0 && s > 0 {
                    shared.push((page - b.start, p, s, both));
                }
            }
            shared.sort_by_key(|&(at, _, _, both)| (std::cmp::Reverse(both), at));
            out.push(format!(
                "  {name} dword by dword: {} dwords the processor's side changed, {} shaders changed, {} both changed; pages with dwords of the \
                 processor's only {}, of shaders only {}, of both but never the same dword {}, with dwords both changed {}{}",
                dwords[0],
                dwords[1],
                dwords[2],
                pages_with[0],
                pages_with[1],
                pages_with[2],
                pages_with[3],
                if shared.is_empty() {
                    String::new()
                } else {
                    format!(
                        "; pages both changed (processor, shaders, both dwords): {}",
                        shared.iter().take(16).map(|(at, p, s, both)| format!("+{at:#x} ({p}, {s}, {both})")).collect::<Vec<_>>().join(" ")
                    )
                },
            ));
            let mut sites: Vec<(&(usize, u8, u8), &Site)> = self.sites.iter().filter(|(k, _)| usize::from(k.2) == index).collect();
            sites.sort_by_key(|(k, s)| (std::cmp::Reverse(s.pages), **k));
            if !sites.is_empty() {
                let said: Vec<String> = sites
                    .iter()
                    .take(24)
                    .map(|((at, kind, _), s)| {
                        let module = self.modules.get(at).map_or("?", |m| m.1.as_str());
                        let kind = ["read", "wrote", "write-faulted"][usize::from(*kind).min(2)];
                        format!("{module} {kind} {} (blocks +{:#x}..{:#x})", s.pages, s.blocks.0 * BLOCK, (s.blocks.1 + 1) * BLOCK)
                    })
                    .collect();
                out.push(format!("  {name} instructions (pages first touched, or faults, summed): {}", said.join("; ")));
            }
            let mut declared: Vec<(&(usize, usize, u32), &u64)> = b.declared.iter().collect();
            declared.sort_by_key(|(k, n)| (std::cmp::Reverse(**n), **k));
            if !declared.is_empty() {
                let said: Vec<String> = declared
                    .iter()
                    .take(16)
                    .map(|((from, to, by), n)| {
                        format!("+{:#x}..{:#x} by {} {:.1}x", from - b.start, to - b.start, self.names[*by as usize], **n as f64 / frames)
                    })
                    .collect();
                out.push(format!(
                    "  {name} declared ranges as recorded, {} different (times a frame): {}",
                    declared.len(),
                    said.join("; ")
                ));
            }
            let mut sources: Vec<(usize, u64)> = b.sources.iter().map(|(&at, &n)| (at, n)).collect();
            sources.sort_unstable();
            let mut joined: Vec<(usize, usize, u64)> = Vec::new();
            for (at, n) in sources {
                match joined.last_mut() {
                    Some(last) if last.1 == at => (last.1, last.2) = (at + BLOCK, last.2 + n),
                    _ => joined.push((at, at + BLOCK, n)),
                }
            }
            joined.sort_by_key(|j| std::cmp::Reverse(j.2));
            if !joined.is_empty() {
                let said: Vec<String> = joined.iter().take(12).map(|j| format!("{:#x}..{:#x} {:.2} MB", j.0, j.1, mb(j.2))).collect();
                out.push(format!("  {name} the layer's CPU copies came from (per frame): {}", said.join("; ")));
            }
        }
        if self.lost > 0 {
            out.push(format!("buffer map: {} notes of the fault handler were lost", self.lost));
        }
        if self.cells_lost > 0 {
            out.push(format!("buffer map: the dwords of {} changes of pages were not kept (more than {CELLS_MOST} pages)", self.cells_lost));
        }
        out
    }
}

static STATE: Mutex<Option<Box<State>>> = Mutex::new(None);

fn with(f: impl FnOnce(&mut State)) {
    if let Some(state) = STATE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        f(state);
    }
}

/// Offsets `runs` of the copy of title memory from `start` on were marked to
/// go up (`crate::shadow`), for the reason that holds on this thread.
pub(crate) fn marked(start: usize, len: usize, runs: &[(usize, usize)]) {
    if !watched(start, start + len) {
        return;
    }
    let why = WHY.get();
    with(|state| runs.iter().for_each(|&(a, b)| state.mark(why, start + a, start + b)));
}

/// Offsets `ranges` (in order, apart) of copy `id` of title memory
/// `[start, start + len)` go up from its CPU side at `data` (`Host::card_before`).
///
/// # Safety
/// `data` is readable for `len` bytes.
pub(crate) unsafe fn sent(id: u64, start: usize, len: usize, data: *const u8, ranges: &[(usize, usize)]) {
    if !watched(start, start + len) || data.is_null() {
        return;
    }
    // SAFETY: the caller's.
    with(|state| unsafe { state.sent(id, start, len, data, ranges) });
}

/// Shaders being bound may write title memory `[address, address + len)`
/// (`Shadow::gpu_writes`, as recorded).
pub(crate) fn declared(address: usize, len: usize) {
    if !watched(address, address + len) {
        return;
    }
    let (name, n) = BY.get();
    // SAFETY: the name [`by`] was given outlives its scope, which this is in.
    let name = if name.is_null() { "" } else { unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(name, n)) } };
    with(|state| state.declare(name, address, address + len));
}

/// A submission's shaders may write title memory `[from, to)`; whether the
/// card compares it afterwards (`Host::card_before`).
pub(crate) fn planned(from: usize, to: usize, compared: bool) {
    if watched(from, to) {
        with(|state| state.plan(from, to, compared));
    }
}

/// `len` bytes at `now` were fetched from copy `id` for title memory at
/// `title`; `held` is the CPU's side of them, before they are landed
/// (`Shadow::land_card`).
///
/// # Safety
/// `now` and `held` are readable for `len` bytes.
pub(crate) unsafe fn fetched(id: u64, title: usize, now: *const u8, held: *const u8, len: usize) {
    if watched(title, title + len) {
        // SAFETY: the caller's.
        with(|state| unsafe { state.fetch(id, title, now, held, len) });
    }
}

/// A refresh is about to take title memory `[title, title + len)` into a
/// copy's CPU side: `now` is title memory as read, `held` the CPU's side. The
/// dwords that differ are the processor's side's doing (`crate::shadow`).
///
/// # Safety
/// `now` and `held` are readable for `len` bytes.
pub(crate) unsafe fn taking(title: usize, now: *const u8, held: *const u8, len: usize) {
    if watched(title, title + len) {
        // SAFETY: the caller's.
        with(|state| unsafe { state.differing(PROCESSOR, title, now, held, len) });
    }
}

/// `put` bytes of a fetched piece went into title memory at `title`.
pub(crate) fn landed(title: usize, put: u64) {
    if put > 0 && watched(title, title + 1) {
        with(|state| state.land(title, put));
    }
}

/// The layer copied `[src, src + len)` to `[dst, dst + len)` on the CPU for
/// the title (its buffer copies, `HostList::run_deferred`).
pub(crate) fn copied(dst: usize, src: usize, len: usize) {
    if watched(dst, dst + len) {
        with(|state| state.copy(dst, src, len));
    }
}

/// Notes of the fault handlers: two words each, the instruction and
/// `kind << 56 | address` (0 until written).
static NOTES: OnceLock<Box<[AtomicU64]>> = OnceLock::new();
static NEXT: AtomicUsize = AtomicUsize::new(0);
const NOTES_MOST: usize = 1 << 16;

/// From an exception handler: takes no lock and allocates nothing. `at` may
/// be in another view of a named range's pages ([`ALIASES`]).
fn note(instruction: usize, at: usize, kind: u8) {
    let Some(at) = named_of(at) else {
        return;
    };
    let Some(notes) = NOTES.get() else {
        return;
    };
    let i = NEXT.fetch_add(1, Relaxed);
    if i < NOTES_MOST {
        notes[2 * i].store(instruction as u64, Relaxed);
        notes[2 * i + 1].store(u64::from(kind) << 56 | (at as u64 & 0x00ff_ffff_ffff_ffff) | 1 << 63, Release);
    }
}

/// The read diagnostic's guard (`crate::readsites::fault`): `instruction`
/// touched the page of `at` first in this frame; `kind` 0 a read, 1 a write.
pub(crate) fn touched(instruction: usize, at: usize, kind: u8) {
    note(instruction, at, kind.min(1));
}

/// A write fault on a guarded view at `at` (`crate::watch`).
pub(crate) fn faulted(instruction: usize, at: usize) {
    note(instruction, at, 2);
}

/// The fault handlers' notes go into the map.
fn drain(state: &mut State) {
    let Some(notes) = NOTES.get() else {
        return;
    };
    let n = NEXT.swap(0, AcqRel);
    state.lost += n.saturating_sub(NOTES_MOST) as u64;
    for i in 0..n.min(NOTES_MOST) {
        let meta = notes[2 * i + 1].swap(0, Acquire);
        if meta == 0 {
            continue;
        }
        let instruction = notes[2 * i].load(Relaxed) as usize;
        state.touch(instruction, (meta & 0x00ff_ffff_ffff_ffff) as usize, (meta >> 56 & 0x7f) as u8);
    }
}

/// Whether the instruction is in the title's image, and `<module file>+<offset>`.
fn module_of(at: usize) -> (bool, String) {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
    };
    let mut module = std::ptr::null_mut();
    // SAFETY: looks up the module holding the address, without a reference.
    let found = unsafe {
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, at as *const u16, &mut module)
    };
    if found == 0 {
        return (false, format!("{at:#x} (no module)"));
    }
    let mut path = [0u16; 512];
    // SAFETY: a module handle just found and a buffer of its length.
    let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
    let path = String::from_utf16_lossy(&path[..n]);
    let file = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_owned();
    (file.starts_with("victory-image-"), format!("{file}+{:#x}", at - module as usize))
}

/// A present ended (`crate::queue`).
pub(crate) fn frame() {
    static BEGAN: OnceLock<std::time::Instant> = OnceLock::new();
    static MADE: AtomicUsize = AtomicUsize::new(0);
    static ROWS: AtomicU64 = AtomicU64::new(0);
    let began = *BEGAN.get_or_init(std::time::Instant::now);
    let Some(settings) = settings() else {
        return;
    };
    if ACTIVE.load(Acquire) {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(s) = state.as_mut() else {
            return;
        };
        drain(s);
        let rows = s.end_frame(crate::frame::current());
        ROWS.fetch_add(rows.lines().count() as u64, Relaxed);
        if let Some(file) = s.rows.as_mut() {
            let _ = file.write_all(rows.as_bytes());
        }
        if s.done < s.frames {
            return;
        }
        ACTIVE.store(false, Release);
        let mut s = state.take().expect("held above");
        drop(state);
        let window = MADE.load(Relaxed) - 1;
        if let Some(mut file) = s.rows.take() {
            let _ = file.flush();
        }
        let summary = s.summary();
        for line in &summary {
            tracing::info!("{line}");
        }
        tracing::info!(window, frames = s.done, rows = ROWS.swap(0, Relaxed), "buffer map (VICTORY_BUFFER_MAP): the window is over");
        if let Some(out) = &settings.out {
            let file = format!("{out}.{window}.txt");
            if let Err(e) = std::fs::write(&file, summary.join("\n") + "\n") {
                tracing::warn!(file, %e, "buffer map: the summary was not written");
            }
        }
        return;
    }
    if settings.times.get(MADE.load(Relaxed)).is_some_and(|&t| began.elapsed().as_secs() >= t) {
        let window = MADE.fetch_add(1, Relaxed);
        let mut s = Box::new(State::new(&settings.ranges, settings.frames, module_of));
        if let Some(out) = &settings.out {
            let file = format!("{out}.{window}.tsv");
            match std::fs::File::create(&file) {
                Ok(f) => {
                    let mut f = std::io::BufWriter::new(f);
                    let _ = f.write_all(header().as_bytes());
                    s.rows = Some(f);
                }
                Err(e) => tracing::warn!(file, %e, "buffer map: the rows are not written"),
            }
        }
        NOTES.get_or_init(|| (0..2 * NOTES_MOST).map(|_| AtomicU64::new(0)).collect());
        NEXT.store(0, Release);
        let (aliases, lines) = aliases_of(&settings.ranges, &|start, end| crate::inplace::shown_elsewhere(start, end));
        lines.iter().for_each(|line| tracing::info!("{line}"));
        // (Leaked: a fault handler may be reading the one before. A few
        // kilobytes a window.)
        ALIASES.store(Box::leak(Box::new(aliases)), Release);
        *STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
        ACTIVE.store(true, Release);
        tracing::info!(window, frames = settings.frames, "buffer map (VICTORY_BUFFER_MAP): a window begins");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: usize = 0x4000_0000;

    fn namer(at: usize) -> (bool, String) {
        (at < 0x1000, format!("module+{at:#x}"))
    }

    fn state() -> State {
        State::new(&[(B, B + 4 * BLOCK), (B + 16 * BLOCK + 100, B + 17 * BLOCK)], 8, namer)
    }

    #[test]
    fn ranges_are_whole_blocks() {
        assert_eq!(aligned(&[(B + 5, B + BLOCK + 1), (B + 2 * BLOCK, B + 3 * BLOCK), (B + 10 * BLOCK, B + 10 * BLOCK + 1)]), [
            (B, B + 3 * BLOCK),
            (B + 10 * BLOCK, B + 11 * BLOCK)
        ]);
        let s = state();
        assert_eq!(s.buffers.iter().map(|b| (b.start, b.end, b.frame.len(), b.pages.len())).collect::<Vec<_>>(), [
            (B, B + 4 * BLOCK, 4, 64),
            (B + 16 * BLOCK, B + 17 * BLOCK, 1, 16)
        ]);
    }

    #[test]
    fn a_page_hash_tells_pages_apart_and_is_never_zero() {
        let mut page = vec![0u8; PAGE];
        let zero = hash(&page);
        assert_ne!(zero, 0);
        page[PAGE - 1] = 1;
        assert_ne!(hash(&page), zero);
        page[PAGE - 1] = 0;
        page[8] = 1;
        assert_ne!(hash(&page), zero);
        assert_ne!(hash(&page[..100]), hash(&page[..101]));
    }

    /// Marks are spread over the blocks they meet, by reason, cut to the
    /// named range; the reason is the thread's.
    #[test]
    fn marks_go_to_their_blocks_by_reason() {
        let mut s = state();
        s.mark(Why::Watch as u8, B + BLOCK - 100, B + 2 * BLOCK + 50);
        s.mark(Why::LayerCopy as u8, B - 500, B + 10);
        s.mark(200, B + 3 * BLOCK, B + 9 * BLOCK);
        let b = &s.buffers[0];
        assert_eq!(b.frame[0].marked[Why::Watch as usize], 100);
        assert_eq!(b.frame[1].marked[Why::Watch as usize], BLOCK as u64);
        assert_eq!(b.frame[2].marked[Why::Watch as usize], 50);
        assert_eq!(b.frame[0].marked[Why::LayerCopy as usize], 10);
        assert_eq!(b.frame[3].marked[WHYS - 1], BLOCK as u64, "an unknown reason is the last, cut to the range");
        assert!(!s.buffers[1].frame[0].any());
        {
            let _outer = why(Why::Guard);
            assert_eq!(why_now(), Why::Guard as u8);
            {
                let _inner = why(Why::First);
                assert_eq!(why_now(), Why::First as u8);
            }
            assert_eq!(why_now(), Why::Guard as u8);
            let carried = why_now();
            std::thread::spawn(move || {
                assert_eq!(why_now(), 0);
                let _there = why_as(carried);
                assert_eq!(why_now(), Why::Guard as u8);
            })
            .join()
            .unwrap();
        }
        assert_eq!(why_now(), 0);
    }

    /// The story the map is for, on memory of the test's: a page the
    /// processor rewrites, a page shaders write that is landed and then sent
    /// up again (an echo), a page sent again unchanged, a page fetched that
    /// held the same.
    #[test]
    fn sends_are_told_apart_by_what_the_card_was_known_to_hold() {
        let mut s = state();
        // The copy holds the first named range and 64 KiB before it.
        let start = B - BLOCK;
        let len = 5 * BLOCK;
        let mut cpu = vec![0u8; len];
        let mut card = vec![0u8; len];
        let page = |n: usize| (BLOCK + n * PAGE, BLOCK + (n + 1) * PAGE);
        let send = |s: &mut State, cpu: &[u8], ranges: &[(usize, usize)]| {
            // SAFETY: the test's vector, `len` bytes.
            unsafe { s.sent(7, start, len, cpu.as_ptr(), ranges) };
        };
        // Frame 0: pages 0, 1 and 20 go up for the first time: not known.
        cpu[page(0).0] = 1;
        cpu[page(1).0] = 1;
        send(&mut s, &cpu, &[(page(0).0, page(1).1), page(20), (0, 100)]);
        assert_eq!(s.buffers[0].frame[0].sent, [0, 0, 0, 2 * PAGE as u64]);
        assert_eq!(s.buffers[0].frame[1].sent, [0, 0, 0, PAGE as u64], "page 20 is in block 1; what lies before the range is not counted");
        s.end_frame(0);
        // Frame 1: the processor changes page 0; page 1 goes up as it was;
        // shaders write page 20, which is fetched and landed, and page 21,
        // fetched with it, held the same.
        cpu[page(0).0 + 5] = 9;
        send(&mut s, &cpu, &[(page(0).0, page(1).1)]);
        assert_eq!(s.buffers[0].frame[0].sent, [PAGE as u64, PAGE as u64, 0, 0]);
        card[page(20).0..page(20).1].fill(3);
        // SAFETY: the test's vectors.
        unsafe { s.fetch(7, start + page(20).0, card.as_ptr().add(page(20).0), cpu.as_ptr().add(page(20).0), 2 * PAGE) };
        assert_eq!(s.buffers[0].frame[1].fetched, [PAGE as u64, PAGE as u64]);
        s.land(start + page(20).0, 4096);
        cpu[page(20).0..page(20).1].fill(3);
        s.end_frame(1);
        // Frame 2: a refresh sends page 20 up again as landed (an echo, of
        // this copy), part of page 21 too (it is the card's still), and a
        // dword of page 0, changed.
        cpu[page(0).0 + 64] = 7;
        send(&mut s, &cpu, &[(page(0).0 + 64, page(0).0 + 68), (page(20).0, page(20).1 + 16)]);
        assert_eq!(s.buffers[0].frame[0].sent, [4, 0, 0, 0]);
        assert_eq!(s.buffers[0].frame[1].sent, [0, 0, PAGE as u64 + 16, 0]);
        assert_eq!(s.buffers[0].frame[1].echo_other, 0);
        // Another copy of the same memory sends page 20 as fetched: an echo
        // through another copy.
        // SAFETY: the test's vector.
        unsafe { s.sent(8, B, 4 * BLOCK, cpu.as_ptr().add(BLOCK), &[(20 * PAGE, 21 * PAGE)]) };
        assert_eq!(s.buffers[0].frame[1].sent, [0, PAGE as u64, PAGE as u64 + 16, 0], "sent by 7 just before: the same as last sent");
        s.end_frame(2);

        let b = &s.buffers[0];
        assert_eq!(b.busy, [3, 3, 0, 0]);
        assert_eq!(b.total[0].sent, [PAGE as u64 + 4, PAGE as u64, 0, 2 * PAGE as u64]);
        assert_eq!(b.total[1].landed, 4096);
        let frames = |n: usize| b.pages[n].frames;
        assert_eq!(frames(0)[flag::REAL], 2);
        assert_eq!(frames(0)[flag::UNKNOWN], 1);
        assert_eq!(frames(1)[flag::SAME], 1);
        assert_eq!((frames(20)[flag::NEW], frames(20)[flag::ECHO], frames(20)[flag::REAL]), (1, 1, 0));
        assert_eq!((frames(21)[flag::FETCHED_SAME], frames(21)[flag::ECHO]), (1, 1));
        let summary = s.summary().join("\n");
        assert!(summary.contains("1 only the processor wrote, 1 only shaders wrote, 0 both wrote"), "{summary}");
        assert!(summary.contains("blocks only shaders wrote: 1"), "{summary}");
    }

    /// A page both wrote: the dwords each changed are kept apart, and a
    /// dword both changed is told from neighbours.
    #[test]
    fn dwords_both_changed_are_told_from_neighbours() {
        let mut s = state();
        let mut held = vec![0u8; 3 * PAGE];
        let mut title = held.clone();
        let mut card = held.clone();
        // Page 0: the processor changes dwords 1 and 2, shaders dword 2 and 9
        // (dword 2 by both). Page 1: the processor dword 0, shaders the last
        // (neighbours only). Page 2: shaders only.
        title[4] = 1;
        title[11] = 1;
        title[PAGE] = 1;
        card[8] = 5;
        card[36] = 5;
        card[2 * PAGE - 1] = 5;
        card[2 * PAGE + 100] = 5;
        // SAFETY: the test's vectors. A range that begins inside page 0 and
        // one outside every named range.
        unsafe {
            s.differing(PROCESSOR, B + 4, title.as_ptr().add(4), held.as_ptr().add(4), 3 * PAGE - 4);
            s.differing(PROCESSOR, B + 200 * BLOCK, card.as_ptr(), held.as_ptr(), PAGE);
            s.fetch(3, B, card.as_ptr(), held.as_ptr(), 3 * PAGE);
        }
        held.copy_from_slice(&card);
        assert_eq!(s.cells.len(), 3);
        assert_eq!(s.cells[&B][PROCESSOR][0], 0b110);
        assert_eq!(s.cells[&B][SHADERS][0], 1 << 2 | 1 << 9);
        assert_eq!(s.cells[&(B + PAGE)][PROCESSOR][0], 1);
        assert_eq!(s.cells[&(B + PAGE)][SHADERS][15], 1 << 63);
        assert_eq!(s.cells[&(B + 2 * PAGE)][PROCESSOR], [0; 16]);
        s.end_frame(0);
        let summary = s.summary().join("\n");
        assert!(summary.contains("3 dwords the processor's side changed, 4 shaders changed, 1 both changed"), "{summary}");
        assert!(summary.contains("of the processor's only 0, of shaders only 1, of both but never the same dword 1, with dwords both changed 1"), "{summary}");
        assert!(summary.contains("+0x0 (2, 2, 1) +0x1000 (1, 1, 0)"), "{summary}");
    }

    /// Declared ranges are kept as recorded with who declared them; a
    /// submission's are spread over the blocks; touches are counted by
    /// module and kept by instruction; the rows of a frame are its busy
    /// blocks and nothing stays behind.
    #[test]
    fn declarations_touches_and_rows() {
        let mut s = state();
        s.declare("aa11+bb22", B + 100, B + 3 * BLOCK);
        s.declare("aa11+bb22", B + 100, B + 3 * BLOCK);
        s.declare("", B - BLOCK, B + 8);
        s.plan(B + BLOCK, B + 2 * BLOCK + 8, true);
        s.plan(B + BLOCK, B + 2 * BLOCK, false);
        s.copy(B + 16 * BLOCK + 8, 0x7000_0010, 64);
        s.touch(0x500, B + 5 * PAGE, 0);
        s.touch(0x500, B + BLOCK + PAGE, 0);
        s.touch(0x9000, B + 6 * PAGE, 1);
        s.touch(0x9000, B + 6 * PAGE, 2);
        s.touch(0x9000, B + 8 * BLOCK, 1);
        let b = &s.buffers[0];
        assert_eq!(b.declared[&(B + 100, B + 3 * BLOCK, 1)], 2);
        assert_eq!(b.declared[&(B, B + 8, 0)], 1);
        assert_eq!((b.frame[1].declared, b.frame[1].compared), (2 * BLOCK as u64, BLOCK as u64));
        assert_eq!((b.frame[2].declared, b.frame[2].compared), (8, 8));
        assert_eq!(b.frame[0].touched, [1, 0, 0, 1]);
        assert_eq!(b.frame[0].faults, 1);
        assert_eq!(b.frame[1].touched, [1, 0, 0, 0]);
        assert_eq!(s.buffers[1].frame[0].copied, 64);
        assert_eq!(s.buffers[1].sources[&0x7000_0000], 64);
        assert_eq!(s.sites[&(0x500, 0, 0)].pages, 2);
        assert_eq!(s.sites[&(0x500, 0, 0)].blocks, (0, 1));
        let rows = s.end_frame(41);
        assert_eq!(rows.lines().count(), 4, "{rows}");
        assert!(rows.lines().all(|l| l.split('\t').count() == header().split('\t').count()), "{rows}");
        assert!(rows.starts_with(&format!("41\t{B:#x}\t0x0\t")));
        assert!(s.end_frame(42).is_empty());
        let summary = s.summary().join("\n");
        assert!(summary.contains("module+0x500 read 2 (blocks +0x0..0x20000)"), "{summary}");
        assert!(summary.contains("+0x64..0x30000 by aa11+bb22 1.0x"), "{summary}");
        assert!(summary.contains("0x70000000..0x70010000"), "{summary}");
    }

    /// The fault handler's notes reach the map at the frame's end, those
    /// made through another view of a named page at the page's address in
    /// the named range; without a window nothing is noted.
    #[test]
    fn notes_of_the_fault_handler_are_drained() {
        // (The only test that touches the statics.)
        const OTHER: usize = 0x7000_0000;
        let ranges = [(B, B + 4 * BLOCK)];
        let _ = NAMED.set(ranges.to_vec());
        NOTES.get_or_init(|| (0..2 * NOTES_MOST).map(|_| AtomicU64::new(0)).collect());
        // Blocks 2 and 3 are shown at OTHER too, block 3 first there; block 1
        // at two other addresses.
        let shown = |start: usize, end: usize| -> Vec<(usize, Vec<usize>)> {
            assert_eq!((start, end), (B, B + 4 * BLOCK));
            vec![(B + BLOCK, vec![OTHER + 8 * BLOCK, OTHER + 9 * BLOCK]), (B + 2 * BLOCK, vec![OTHER + BLOCK]), (B + 3 * BLOCK, vec![OTHER])]
        };
        let (aliases, lines) = aliases_of(&ranges, &shown);
        assert_eq!(aliases, [
            (OTHER, B + 3 * BLOCK),
            (OTHER + BLOCK, B + 2 * BLOCK),
            (OTHER + 8 * BLOCK, B + BLOCK),
            (OTHER + 9 * BLOCK, B + BLOCK)
        ]);
        assert!(lines[0].contains("3 of its 4 blocks"), "{lines:?}");
        assert!(lines[0].ends_with(&format!("{:#x}+0x20000,{:#x}+0x20000", OTHER, OTHER + 8 * BLOCK)), "{lines:?}");
        assert_eq!(alias_in(&aliases, OTHER + BLOCK + 5), Some(B + 2 * BLOCK + 5));
        assert_eq!(alias_in(&aliases, OTHER + 2 * BLOCK), None);
        assert_eq!(alias_in(&aliases, OTHER - 1), None);
        ALIASES.store(Box::leak(Box::new(aliases)), Release);

        touched(0x500, B + PAGE, 0);
        assert_eq!(NEXT.load(Relaxed), 0, "no window: nothing noted");
        ACTIVE.store(true, Release);
        touched(0x500, B + PAGE, 0);
        touched(0x600, B + PAGE + 8, 1);
        faulted(0x700, B + BLOCK);
        touched(0x800, B + 4 * BLOCK, 0);
        // Through the other view of block 3.
        touched(0x900, OTHER + 3 * PAGE, 1);
        faulted(0x900, OTHER + 16);
        ACTIVE.store(false, Release);
        let mut s = State::new(&ranges, 1, namer);
        drain(&mut s);
        assert_eq!(s.buffers[0].frame[0].touched, [1, 1, 0, 0]);
        assert_eq!(s.buffers[0].frame[1].faults, 1);
        assert_eq!(s.buffers[0].frame[3].touched, [0, 1, 0, 0]);
        assert_eq!(s.buffers[0].frame[3].faults, 1);
        assert_eq!(s.sites.len(), 5);
        assert_eq!(NEXT.load(Relaxed), 0);
    }
}
