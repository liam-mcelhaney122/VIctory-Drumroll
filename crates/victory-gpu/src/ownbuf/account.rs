//! The account of what unified-memory machinery still runs
//! (`VICTORY_OWN_BUFFER_ACCOUNT`; diagnostics builds; on with the owned
//! buffer's redirect, `1`: on without it, `0`: off).
//!
//! Counters only: nothing here changes what is copied, watched, guarded or
//! landed. For each of the layer's works for title memory it says where the
//! memory lies ([`region`]) and what kind of work it was, per frame, on lines
//! of `key=values` pairs (`tools/bench/ownbuf/account.py` adds them up by
//! `VICTORY_AB` set):
//!
//! - `step`: the submission's steps by kind (count, KB, ms): the title's copy
//!   commands done on the processor, fills of upload memory (one by one, or
//!   wide: all of a batch on several threads, the time is the batch's), copies
//!   at their place, refreshes of host copies, sends to copies in the card's
//!   memory.
//! - `copy`: the title's copy commands done on the processor by (source
//!   region, destination region); `copydst`: by what the destination is (its
//!   title buffer's class, whether it lies in the shader-visible heap,
//!   whether a host copy holds it).
//! - `root`: root-constant copies by the source's region, inside a title
//!   buffer object or not, taken when the draw is recorded or at the
//!   submission; `fill`: all fills at the submission by the source's region.
//! - `refresh`: refreshes by region, kind of copy (window, title buffer, card
//!   copy) and the kind of read that asked last for the copy (count, MB
//!   asked, KB copied, ms).
//! - `watch`: askings of the write watch by region, kind of copy and asker
//!   (askings, MB asked about, kernel askings, MB the kernel walked). An
//!   asking outside a copy's refresh (textures, checks, the landing) has the
//!   copy kind `none`.
//! - `land`: landings into title memory by region and the title buffer's
//!   class there; `guard`: blocks made read-only and guard faults by region;
//!   `send`: ranges sent up to copies in the card's memory by region.
//!
//! Not known here, and said so where the table is read: whether the title's
//! processor reads a copy's destination later (the class and the host copy
//! are what is known at the copy), and the owned resources' own kind of a
//! landing's destination.

use std::cell::Cell;
use std::fmt::Write as _;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

/// Whether the account is kept.
#[inline]
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    cfg!(feature = "diagnostics")
        && *ON.get_or_init(|| match std::env::var("VICTORY_OWN_BUFFER_ACCOUNT").ok().as_deref().map(str::trim) {
            Some("1") => true,
            Some(_) => false,
            None => super::redirect::mode() != 0,
        })
}

/// Where title memory lies: the fixed rows, then the title's declared
/// regions (`crate::declared`).
pub(crate) const FIXED: usize = 8;
pub(crate) const REGIONS: usize = FIXED + crate::declared::ROWS;
const REGION: [&str; FIXED] = ["res-low", "res-pool", "res-p4", "res-p5", "below-4g", "tiled-cpu", "tiled-card", "other"];

/// A row's name.
pub(crate) fn region_name(r: usize) -> String {
    if r < FIXED { REGION[r].to_owned() } else { crate::declared::name(r - FIXED) }
}

/// The region of `at`: a part of the moved graphics reservation (its first
/// two parts, ordinary memory; the pool, the fourth and the fifth
/// placeholder, on the mapping), the tiled heap's processor or card side
/// (`crate::ownres`; loaded chunks lie on its card side), a region the title
/// declared with `XMemVirtualAlloc` (by its flags and protection,
/// `crate::declared`), below 4 GiB, other.
#[inline]
pub(crate) fn region(at: usize) -> usize {
    match super::redirect::part(at) {
        Some(part) => part,
        None => region_outside(at, crate::ownres::side_of(at)),
    }
}

/// [`region`] outside the reservation: `tiled` is 1 for the tiled heap's
/// processor side, 2 for its card side.
pub(crate) fn region_outside(at: usize, tiled: u8) -> usize {
    match tiled {
        1 => 5,
        2 => 6,
        _ => match crate::declared::row(at) {
            Some(row) => FIXED + row,
            None if (at as u64) < 1 << 32 => 4,
            None => 7,
        },
    }
}

/// The submission's steps.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Step {
    /// A title copy command done on the processor in title memory.
    Copy = 0,
    /// One within the owned buffer, done on the card.
    CopyCard = 1,
    /// A fill of upload memory done by itself.
    Fill = 2,
    /// Fills done as a batch on several threads (the time is the batch's).
    FillWide = 3,
    /// A fill out of the owned buffer done on the card.
    FillCard = 4,
    /// A title copy at its place: what the processor does at the submission.
    Placed = 5,
    /// One whose title memory is left to the landing.
    PlacedLands = 6,
    /// A host copy's refresh.
    Refresh = 7,
    /// Ranges sent up to a copy in the card's memory.
    CardSend = 8,
}
const STEPS: usize = 9;
const STEP: [&str; STEPS] = ["title-copy-cpu", "title-copy-card", "fill-single", "fill-wide", "fill-card", "placed", "placed-lands", "refresh", "card-send"];

/// A host copy's kind, and none (an asking outside a refresh).
const COPIES: usize = 4;
/// The copy kind of an asking outside a refresh (`crate::askcensus`).
pub(crate) const NO_COPY: u8 = COPIES as u8 - 1;
const COPY: [&str; COPIES] = ["window", "title-buffer", "card-copy", "none"];
/// The kinds of read (`crate::bufmap::Read`).
const READS: usize = 9;
const READ: [&str; READS] = ["other", "vertex", "index", "constants", "table-view", "root-view", "heap-view", "indirect", "fill"];
/// `crate::bufmap::Read::Heap` (the module is in diagnostics builds only).
pub(crate) const READ_HEAP: u8 = 6;
/// A title buffer's class (`crate::port_classes::Class`, and none).
const CLASSES: usize = 6;
const CLASS: [&str; CLASSES] = ["no-object", "unknown", "card-only", "written-once", "dynamic", "read-back"];

type Cells<const N: usize> = [AtomicU64; N];
macro_rules! cells {
    ($n:expr) => {
        [const { AtomicU64::new(0) }; $n]
    };
}

/// Count, bytes, nanoseconds.
static STEP_CELLS: [Cells<3>; STEPS] = [const { cells!(3) }; STEPS];
/// By (source region, destination region): count, bytes, nanoseconds.
static COPY_CELLS: [[Cells<3>; REGIONS]; REGIONS] = [const { [const { cells!(3) }; REGIONS] }; REGIONS];
/// By (class, in the shader-visible heap, held by a host copy): count, bytes.
static DST_CELLS: [[[Cells<2>; 2]; 2]; CLASSES] = [const { [const { [const { cells!(2) }; 2] }; 2] }; CLASSES];
/// By (source region, in a title buffer object, at the recording): count, bytes.
static ROOT_CELLS: [[[Cells<2>; 2]; 2]; REGIONS] = [const { [const { [const { cells!(2) }; 2] }; 2] }; REGIONS];
/// By source region: count, bytes, nanoseconds (of those done by themselves).
static FILL_CELLS: [Cells<3>; REGIONS] = [const { cells!(3) }; REGIONS];
/// By (region, copy kind, read kind): count, bytes asked, bytes copied, nanoseconds.
static REFRESH_CELLS: [[[Cells<4>; READS]; COPIES]; REGIONS] = [const { [const { [const { cells!(4) }; READS] }; COPIES] }; REGIONS];
/// By (region, copy kind, read kind): askings, bytes asked about, kernel askings, bytes the kernel walked.
static WATCH_CELLS: [[[Cells<4>; READS]; COPIES]; REGIONS] = [const { [const { [const { cells!(4) }; READS] }; COPIES] }; REGIONS];
/// By (region, class): count, bytes.
static LAND_CELLS: [[Cells<2>; CLASSES]; REGIONS] = [const { [const { cells!(2) }; CLASSES] }; REGIONS];
/// By region: blocks made read-only, their bytes, guard faults.
static GUARD_CELLS: [Cells<4>; REGIONS] = [const { cells!(4) }; REGIONS];
/// By region: ranges sent up, bytes.
static SEND_CELLS: [Cells<2>; REGIONS] = [const { cells!(2) }; REGIONS];

#[inline]
fn add<const N: usize>(cells: &Cells<N>, values: [u64; N]) {
    for (cell, v) in cells.iter().zip(values) {
        if v != 0 {
            cell.fetch_add(v, Relaxed);
        }
    }
}

#[inline]
fn ns(began: Option<Instant>) -> u64 {
    began.map_or(0, |b| b.elapsed().as_nanos() as u64)
}

/// A step of `kind` over `bytes` bytes, begun at `began` if timed.
#[inline]
pub(crate) fn step(kind: Step, bytes: usize, began: Option<Instant>) {
    if on() {
        add(&STEP_CELLS[kind as usize], [1, bytes as u64, ns(began)]);
    }
}

/// Time of `kind` that belongs to steps counted already.
#[inline]
pub(crate) fn step_ns(kind: Step, nanoseconds: u64) {
    if on() {
        add(&STEP_CELLS[kind as usize], [0, 0, nanoseconds]);
    }
}

fn class_at(at: usize) -> usize {
    crate::port_classes::class_at(at as u64).map_or(0, |c| 1 + (c as usize).min(CLASSES - 2))
}

/// A title copy command of `len` bytes done on the processor since `began`.
pub(crate) fn copy(dst: usize, src: usize, len: usize, began: Instant) {
    if !on() {
        return;
    }
    let spent = ns(Some(began));
    add(&STEP_CELLS[Step::Copy as usize], [1, len as u64, spent]);
    add(&COPY_CELLS[region(src)][region(dst)], [1, len as u64, spent]);
    let heap = usize::from(crate::descriptor::in_shader_heap(dst, len));
    let held = usize::from(crate::shadow::peek(dst as u64, len as u64).is_some());
    add(&DST_CELLS[class_at(dst)][heap][held], [1, len as u64]);
}

/// A root-constant copy of `len` bytes out of `src`: taken at the recording
/// (`early`), or a fill at the submission.
pub(crate) fn root(src: usize, len: usize, early: bool) {
    if !on() {
        return;
    }
    let object = usize::from(crate::port_classes::object_end(src as u64).is_some());
    add(&ROOT_CELLS[region(src)][object][usize::from(early)], [1, len as u64]);
}

/// A fill of `len` bytes out of `src` at the submission: by itself since
/// `began`, or in a batch (`None`), or on the card (`card`).
pub(crate) fn fill(src: usize, len: usize, began: Option<Instant>, card: bool) {
    if !on() {
        return;
    }
    let spent = ns(began);
    let kind = if card {
        Step::FillCard
    } else if began.is_some() {
        Step::Fill
    } else {
        Step::FillWide
    };
    add(&STEP_CELLS[kind as usize], [1, len as u64, spent]);
    add(&FILL_CELLS[region(src)], [1, len as u64, spent]);
}

thread_local! {
    /// The copy kind and read kind of the refresh under way on this thread
    /// (`COPIES - 1`: none).
    static UNDER: Cell<(u8, u8)> = const { Cell::new((COPIES as u8 - 1, 0)) };
}

/// Until it goes, askings of the watch on this thread are a refresh's.
pub(crate) struct Refreshing((u8, u8));

impl Drop for Refreshing {
    fn drop(&mut self) {
        UNDER.set(self.0);
    }
}

/// A refresh of a copy of kind `copy` (0 window, 1 title buffer, 2 card
/// copy), asked for last by a read of kind `read`, begins on this thread.
pub(crate) fn refreshing(copy: usize, read: u8) -> Refreshing {
    Refreshing(UNDER.replace((copy.min(COPIES - 2) as u8, read.min(READS as u8 - 1))))
}

/// The copy kind and read kind of the refresh under way on this thread
/// ([`NO_COPY`]: none), set on every build (`crate::askcensus`).
pub(crate) fn under() -> (u8, u8) {
    UNDER.get()
}

/// The refresh of `[from, to)` begun with [`refreshing`] copied `copied`
/// bytes since `began`.
pub(crate) fn refreshed(from: usize, to: usize, copied: usize, began: Instant) {
    if !on() {
        return;
    }
    let (copy, read) = UNDER.get();
    let spent = ns(Some(began));
    add(&STEP_CELLS[Step::Refresh as usize], [1, copied as u64, spent]);
    add(&REFRESH_CELLS[region(from)][copy as usize][read as usize], [1, to.saturating_sub(from) as u64, copied as u64, spent]);
}

/// The write watch was asked about `[start, end)`.
#[inline]
pub(crate) fn asked(start: usize, end: usize) {
    if on() {
        let (copy, read) = UNDER.get();
        add(&WATCH_CELLS[region(start)][copy as usize][read as usize], [1, end.saturating_sub(start) as u64, 0, 0]);
    }
}

/// The kernel was asked about `[start, start + len)`.
#[inline]
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn kernel_asked(start: usize, len: usize) {
    if on() {
        let (copy, read) = UNDER.get();
        add(&WATCH_CELLS[region(start)][copy as usize][read as usize], [0, 0, 1, len as u64]);
    }
}

/// What shaders wrote lands in title memory at `[at, at + len)`.
pub(crate) fn landed(at: usize, len: usize) {
    if on() {
        add(&LAND_CELLS[region(at)][class_at(at)], [1, len as u64]);
    }
}

/// `len` bytes at `at` were made read-only for a guard.
#[inline]
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn guarded(at: usize, len: usize, kept: bool) {
    if on() {
        // (Blocks of 64 KiB, as the log's own line counts them: attempts,
        // and of them kept, as the port line's `guard_attempts` and
        // `guard_blocks`.)
        let blocks = (len as u64).div_ceil(64 << 10);
        add(&GUARD_CELLS[region(at)], [blocks, if kept { blocks } else { 0 }, len as u64, 0]);
    }
}

/// A guard fault at `at`.
#[inline]
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn guard_fault(at: usize) {
    if on() {
        add(&GUARD_CELLS[region(at)], [0, 0, 0, 1]);
    }
}

/// Ranges (offsets, from and to) of the card copy that holds title memory
/// from `start` on go up.
pub(crate) fn card_sent(start: usize, ranges: &[(usize, usize)]) {
    if !on() || ranges.is_empty() {
        return;
    }
    let bytes: usize = ranges.iter().map(|r| r.1.saturating_sub(r.0)).sum();
    add(&SEND_CELLS[region(start)], [ranges.len() as u64, bytes as u64]);
    add(&STEP_CELLS[Step::CardSend as usize], [ranges.len() as u64, bytes as u64, 0]);
}

/// How a cell's values are written, per frame.
#[derive(Clone, Copy)]
enum Unit {
    Count,
    Kb,
    Mb,
    Ms,
}

/// `values` per frame as `a/b/c`, or nothing if all are 0.
fn pair(key: &str, values: &[u64], units: &[Unit], frames: f64) -> Option<String> {
    if values.iter().all(|v| *v == 0) {
        return None;
    }
    let mut text = format!("{key}=");
    for (i, (v, unit)) in values.iter().zip(units).enumerate() {
        if i != 0 {
            text.push('/');
        }
        let v = *v as f64 / frames;
        let _ = match unit {
            Unit::Count => write!(text, "{v:.2}"),
            Unit::Kb => write!(text, "{:.2}", v / 1024.0),
            Unit::Mb => write!(text, "{:.3}", v / (1 << 20) as f64),
            Unit::Ms => write!(text, "{:.3}", v / 1e6),
        };
    }
    Some(text)
}

fn take<const N: usize>(cells: &Cells<N>) -> [u64; N] {
    std::array::from_fn(|i| cells[i].swap(0, Relaxed))
}

/// For the frame-rate line.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    use Unit::{Count, Kb, Mb, Ms};
    let f = frames.max(1e-9);
    let mut lines: Vec<(&str, &str, Vec<String>)> = Vec::new();
    let mut out = Vec::new();
    for (k, cells) in STEP_CELLS.iter().enumerate() {
        out.extend(pair(STEP[k], &take(cells), &[Count, Kb, Ms], f));
    }
    lines.push(("step", "count/KB/ms by kind of step", std::mem::take(&mut out)));
    for (s, row) in COPY_CELLS.iter().enumerate() {
        for (d, cells) in row.iter().enumerate() {
            out.extend(pair(&format!("{}>{}", region_name(s), region_name(d)), &take(cells), &[Count, Kb, Ms], f));
        }
    }
    lines.push(("copy", "title copy commands on the processor, count/KB/ms by source>destination", std::mem::take(&mut out)));
    for (c, by_heap) in DST_CELLS.iter().enumerate() {
        for (h, by_held) in by_heap.iter().enumerate() {
            for (k, cells) in by_held.iter().enumerate() {
                let key = format!("{}.{}.{}", CLASS[c], ["not-heap", "shader-heap"][h], ["no-host-copy", "host-copy"][k]);
                out.extend(pair(&key, &take(cells), &[Count, Kb], f));
            }
        }
    }
    lines.push(("copydst", "title copy commands on the processor, count/KB by the destination's class, heap and host copy", std::mem::take(&mut out)));
    for (r, by_object) in ROOT_CELLS.iter().enumerate() {
        for (o, by_early) in by_object.iter().enumerate() {
            for (e, cells) in by_early.iter().enumerate() {
                let key = format!("{}.{}.{}", region_name(r), ["no-object", "object"][o], ["at-submission", "at-recording"][e]);
                out.extend(pair(&key, &take(cells), &[Count, Kb], f));
            }
        }
    }
    lines.push(("root", "root-constant copies, count/KB by the source's region, title buffer object and moment", std::mem::take(&mut out)));
    for (r, cells) in FILL_CELLS.iter().enumerate() {
        out.extend(pair(&region_name(r), &take(cells), &[Count, Kb, Ms], f));
    }
    lines.push(("fill", "fills at the submission, count/KB/ms (ms of those done by themselves) by the source's region", std::mem::take(&mut out)));
    for (which, table, what, units) in [
        (0, &REFRESH_CELLS, "refreshes, count/MB asked/KB copied/ms by region, copy kind and the read that asked last", [Count, Mb, Kb, Ms]),
        (1, &WATCH_CELLS, "write watch, askings/MB asked about/kernel askings/MB the kernel walked by region, copy kind and read; a kernel asking is booked whole to the region of its first page, so kernel askings and MB walked of a row are approximate where one asking spans regions", [Count, Mb, Count, Mb]),
    ] {
        for (r, by_copy) in table.iter().enumerate() {
            for (c, by_read) in by_copy.iter().enumerate() {
                for (k, cells) in by_read.iter().enumerate() {
                    out.extend(pair(&format!("{}.{}.{}", region_name(r), COPY[c], READ[k]), &take(cells), &units, f));
                }
            }
        }
        lines.push(([ "refresh", "watch"][which], what, std::mem::take(&mut out)));
    }
    for (r, by_class) in LAND_CELLS.iter().enumerate() {
        for (c, cells) in by_class.iter().enumerate() {
            out.extend(pair(&format!("{}.{}", region_name(r), CLASS[c]), &take(cells), &[Count, Kb], f));
        }
    }
    lines.push(("land", "landings into title memory, count/KB by region and the title buffer's class there", std::mem::take(&mut out)));
    for (r, cells) in GUARD_CELLS.iter().enumerate() {
        out.extend(pair(&region_name(r), &take(cells), &[Count, Count, Mb, Count], f));
    }
    lines.push(("guard", "guards, guard_attempts/guard_blocks (kept)/MB attempted/guard faults by region", std::mem::take(&mut out)));
    for (r, cells) in SEND_CELLS.iter().enumerate() {
        out.extend(pair(&region_name(r), &take(cells), &[Count, Kb], f));
    }
    lines.push(("send", "sends to copies in the card's memory, ranges/KB by region", std::mem::take(&mut out)));
    for (section, what, pairs) in lines {
        tracing::info!("own buffer account [{section}] per frame ({what}): {}", if pairs.is_empty() { "-".to_owned() } else { pairs.join("; ") });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Outside the reservation a region is told by the address alone, the
    /// tiled heap's sides first.
    #[test]
    fn a_region_outside_the_reservation_is_told_by_its_address() {
        assert_eq!(region_name(region_outside(0x2000_0000, 0)), "below-4g");
        assert_eq!(region_name(region_outside(0x169_ce54_0000, 0)), "other");
        assert_eq!(region_name(region_outside(0x9_1234_0000, 1)), "tiled-cpu");
        assert_eq!(region_name(region_outside(0x2000_0000, 2)), "tiled-card");
        // A region the title declared: its own row, named by base and kind.
        crate::declared::title_memory_declared(0x7_0000_0000, 64 << 20, 0x183, 0x22004);
        assert!(region_name(region_outside(0x7_0000_1000, 0)).ends_with("-gfx-coherent"));
        assert_eq!(region_name(region_outside(0x7_0400_0000, 0)), "other", "past its end");
    }

    /// A pair is written per frame in its units, and not at all when nothing
    /// was counted.
    #[test]
    fn a_pair_is_per_frame_in_its_units() {
        use Unit::{Count, Kb, Mb, Ms};
        assert_eq!(pair("k", &[0, 0], &[Count, Kb], 2.0), None);
        assert_eq!(pair("k", &[4, 4096, 3 << 20, 5_000_000], &[Count, Kb, Mb, Ms], 2.0).as_deref(), Some("k=2.00/2.00/1.500/2.500"));
    }

    /// The names are as many as the kinds.
    #[test]
    fn the_names_cover_the_kinds() {
        assert_eq!(STEP[Step::CardSend as usize], "card-send");
        #[cfg(all(windows, feature = "diagnostics"))]
        {
            assert_eq!(READ[crate::bufmap::Read::Fill as usize], "fill");
            assert_eq!(crate::bufmap::Read::Heap as u8, READ_HEAP);
        }
        assert_eq!(READ[READ_HEAP as usize], "heap-view");
        assert_eq!(CLASS[1 + crate::port_classes::Class::ReadBack as usize], "read-back");
        assert_eq!(COPY[COPIES - 1], "none");
    }
}
