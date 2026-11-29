//! Textures brought up to date by announced writes only (`VICTORY_OWN_TEXTURES`,
//! off by default; `re_notes/owntex.md`).
//!
//! A title texture's host copy is filled from title memory. The old way finds
//! out afterwards that the memory changed: the write watch for private memory,
//! guards on views, a hash of the memory, and looks again after an upload of a
//! texture picked by index. A port does none of that: the bytes come up when
//! something says they are there. Here that something is an **announcement**:
//! every place where the runtime or the title tells the layer that bytes of
//! title memory are there or changed (DirectStorage's page notice at every
//! address showing the page, file reads, mappings and unmappings, the title's
//! "done" and "pages written" words through `crate::ownres`) calls
//! [`announce`], which stamps the memory's 64 KiB blocks with a new epoch. A
//! taken texture is detiled when the newest epoch over its memory is newer than
//! the one it was detiled at, and otherwise answered held: no asking, no guard,
//! no hash, no look.
//!
//! Which textures are taken ([`takes`]): those whose memory lies wholly in the
//! tiled heap (both its views, the title's own words at title+0x9e1dac0): the
//! loaded and streamed textures, whose bytes only our DirectStorage writes (as
//! far as the title's code is read). Others stay on the old path.
//!
//! `VICTORY_OWN_TEXTURES=check`: as `1`, except that one taken texture in
//! `VICTORY_OWN_TEXTURES_SAMPLE` (16 unless given; by its address) stays on the
//! old path, and every change the old path finds, in a sampled texture or one
//! not taken, is compared with the announcements: a change with nothing
//! announced over the texture's memory since its last upload is counted and
//! logged with the last instruction that faulted on its blocks (the writer, if
//! it wrote at that address).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use crate::portline::{Fig, add};

/// What the switch asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    On,
    Check,
}

pub(crate) fn mode_of(text: &str) -> Mode {
    match text.trim() {
        "1" => Mode::On,
        t if t.eq_ignore_ascii_case("on") => Mode::On,
        t if t.eq_ignore_ascii_case("check") => Mode::Check,
        _ => Mode::Off,
    }
}

/// The switch, read once.
pub(crate) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = mode_of(&std::env::var("VICTORY_OWN_TEXTURES").unwrap_or_default());
        if mode != Mode::Off {
            tracing::warn!(
                ?mode,
                sample = sample(),
                "own textures (VICTORY_OWN_TEXTURES): textures wholly in the tiled heap are detiled when their memory is announced, \
                 not watched, guarded, hashed or looked at again"
            );
        }
        mode
    })
}

pub(crate) fn on() -> bool {
    mode() != Mode::Off
}

pub(crate) fn checking() -> bool {
    mode() == Mode::Check
}

/// One taken texture in this many stays on the old path in `check` (0: none).
fn sample() -> u64 {
    static N: OnceLock<u64> = OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("VICTORY_OWN_TEXTURES_SAMPLE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(16)
    })
}

/// Whether the texture at `at` is one of the sample ([`sample`]).
pub(crate) fn sampled_by(at: u64, every: u64) -> bool {
    if every == 0 {
        return false;
    }
    // By its 64 KiB block, mixed: textures follow each other in memory.
    let mut x = (at >> 16).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^= x >> 29;
    x.is_multiple_of(every)
}

// ---------------------------------------------------------------------------
// The announcements.

/// Title memory kept: everything the title is given above 4 GiB in the runs
/// read (`re_notes/mirrorlist.md` 0: the tiled heap's two views at
/// 0x100000000 and 0x500000000, the regions from 0x900000000 up to our upload
/// arenas below 0xb40000000). Measured, not a rule: an announcement or a
/// texture outside is not kept, and such a texture is not taken.
pub(crate) const LOW: u64 = 0x1_0000_0000;
pub(crate) const HIGH: u64 = 0xc_0000_0000;
/// The stamp's grain.
pub(crate) const SHIFT: u32 = 16;

/// The newest epoch announced over each block of `[low, high)`.
pub(crate) struct Blocks {
    low: u64,
    high: u64,
    stamps: Box<[AtomicU64]>,
    epoch: AtomicU64,
}

impl Blocks {
    pub(crate) fn new(low: u64, high: u64) -> Self {
        let n = ((high - low) >> SHIFT) as usize;
        Self { low, high, stamps: (0..n).map(|_| AtomicU64::new(0)).collect(), epoch: AtomicU64::new(0) }
    }

    /// The blocks `[at, at + len)` lies in, clipped to the range; None if
    /// none.
    fn clip(&self, at: u64, len: u64) -> Option<(usize, usize)> {
        let end = at.saturating_add(len.max(1));
        let (from, to) = (at.max(self.low), end.min(self.high));
        (from < to).then(|| (((from - self.low) >> SHIFT) as usize, ((to - self.low - 1) >> SHIFT) as usize + 1))
    }

    /// Stamps the blocks under `[at, at + len)` with a new epoch; returns it
    /// (0: nothing of it is kept).
    pub(crate) fn announce(&self, at: u64, len: u64) -> u64 {
        let Some((first, last)) = self.clip(at, len) else {
            return 0;
        };
        let epoch = self.epoch.fetch_add(1, Relaxed) + 1;
        for stamp in &self.stamps[first..last] {
            stamp.fetch_max(epoch, Relaxed);
        }
        epoch
    }

    /// The newest epoch over `[at, at + len)` (0: never announced), or None if
    /// it does not lie wholly in the range.
    pub(crate) fn generation(&self, at: u64, len: u64) -> Option<u64> {
        if at < self.low || at.saturating_add(len) > self.high {
            return None;
        }
        let (first, last) = self.clip(at, len)?;
        Some(self.stamps[first..last].iter().map(|s| s.load(Relaxed)).max().unwrap_or(0))
    }
}

fn blocks() -> &'static Blocks {
    static BLOCKS: OnceLock<Blocks> = OnceLock::new();
    BLOCKS.get_or_init(|| Blocks::new(LOW, HIGH))
}

/// Bytes `[at, at + len)` of title memory are there or changed, at this
/// address (the caller names every address that shows them). Nothing when the
/// switch is off.
pub(crate) fn announce(at: usize, len: usize) {
    if !on() || len == 0 {
        return;
    }
    if blocks().announce(at as u64, len as u64) != 0 {
        add(Fig::TexAnnounced, 1);
    }
}

/// The newest epoch over a texture's memory, None outside the kept range.
pub(crate) fn generation(at: usize, len: usize) -> Option<u64> {
    blocks().generation(at as u64, len as u64)
}

// ---------------------------------------------------------------------------
// Which textures are taken.

/// Whether `[at, at + len)` lies wholly in one view of the tiled heap
/// (`cpu`, `size`, `card`: the title's three words).
pub(crate) fn in_tiled(at: u64, len: u64, (cpu, size, card): (u64, u64, u64)) -> bool {
    let end = at.saturating_add(len);
    let inside = |base: u64| at >= base && end <= base.saturating_add(size);
    len != 0 && (inside(cpu) || inside(card))
}

/// Whether the switch takes the texture at `[at, at + len)` off the old path:
/// on, wholly in the tiled heap, and not one of `check`'s sample.
pub(crate) fn takes(at: usize, len: usize) -> bool {
    if !on() {
        return false;
    }
    let Some(heap) = crate::ownres::tiled_heap() else {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                "own textures: the tiled heap's words are not known (VICTORY_OWN_RESOURCES not set, or its patches are not in): no texture is taken"
            )
        });
        return false;
    };
    if !in_tiled(at as u64, len as u64, heap) {
        return false;
    }
    !(checking() && sampled_by(at as u64, sample()))
}

// ---------------------------------------------------------------------------
// Counts on the paths (into the port line).

/// A taken texture was detiled because its memory was announced; or answered
/// held because nothing was.
pub(crate) fn detiled(bytes: usize) {
    add(Fig::TexAnnouncedDetiled, 1);
    add(Fig::TexAnnouncedKib, (bytes as u64).div_ceil(1024));
}

pub(crate) fn held() {
    add(Fig::TexHeld, 1);
}

/// A texture's refresh went the old way.
pub(crate) fn old_path() {
    add(Fig::TexOldPath, 1);
}

/// A texture's refresh asked the write watch (`guarded`: and its guards).
pub(crate) fn asked(guarded: bool) {
    add(if guarded { Fig::TexGuardAsks } else { Fig::TexWatchAsks }, 1);
}

/// Bytes of title memory hashed for a texture (refresh or look).
pub(crate) fn hashed(bytes: usize) {
    add(Fig::TexHashedKib, (bytes as u64).div_ceil(1024));
}

/// A look after an upload was made, or a fingerprint taken for one.
pub(crate) fn looked() {
    add(Fig::TexLooks, 1);
}

/// Whether the texture pass looks again at the slot whose texture is at
/// `[at, at + len)` after its upload: not for a taken one.
pub(crate) fn looks_after_upload(at: u64, len: u64) -> bool {
    !takes(at as usize, len as usize)
}

// ---------------------------------------------------------------------------
// `check`: changes compared with the announcements.

/// The last instruction that faulted on a guarded block (`check` only), by
/// block; bounded.
static WRITERS: Mutex<Option<HashMap<u64, usize>>> = Mutex::new(None);
const WRITERS_MOST: usize = 1 << 16;

/// The guards' handler opened a block for a write at `at` by `instruction`.
pub(crate) fn faulted(at: usize, instruction: usize) {
    if !checking() {
        return;
    }
    let mut w = WRITERS.lock().unwrap_or_else(|e| e.into_inner());
    let w = w.get_or_insert_with(HashMap::new);
    if w.len() >= WRITERS_MOST {
        w.clear();
    }
    w.insert(at as u64 >> SHIFT, instruction);
}

fn writer_of(at: u64, len: u64) -> Option<usize> {
    let w = WRITERS.lock().unwrap_or_else(|e| e.into_inner());
    let w = w.as_ref()?;
    (at >> SHIFT..=(at + len.max(1) - 1) >> SHIFT).find_map(|b| w.get(&b).copied())
}

/// What a change found by the old path was, given the epoch the texture was
/// last uploaded at (`then`) and the newest over its memory now (`now`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// Something was announced over its memory since its last upload.
    Announced,
    /// Nothing was: the switch would have missed it.
    Unannounced,
    /// No upload to compare with yet (its first), or outside the kept range.
    First,
}

pub(crate) fn judge(then: Option<u64>, now: Option<u64>) -> Change {
    match (then, now) {
        (Some(then), Some(now)) if now > then => Change::Announced,
        (Some(_), Some(_)) => Change::Unannounced,
        _ => Change::First,
    }
}

/// `check`: the old path found the bytes of the texture at `[at, at + len)`
/// changed (`then`: the epoch over its memory at its last upload). `how`
/// names the path. Returns what it was.
pub(crate) fn changed(at: usize, len: usize, then: Option<u64>, how: &'static str) -> Change {
    if !checking() {
        return Change::First;
    }
    let change = judge(then, generation(at, len));
    match change {
        Change::Announced => add(Fig::TexChangesAnnounced, 1),
        Change::Unannounced => {
            add(Fig::TexUnannounced, 1);
            static SAID: AtomicU64 = AtomicU64::new(0);
            if SAID.fetch_add(1, Relaxed) < 100 {
                let tiled = crate::ownres::tiled_heap().is_some_and(|h| in_tiled(at as u64, len as u64, h));
                let elsewhere = crate::inplace::shown_elsewhere(at & !0xffff, at + len).len();
                let writer = writer_of(at as u64, len as u64);
                tracing::warn!(
                    address = format_args!("{at:#x}"),
                    bytes = len,
                    path = how,
                    in_tiled_heap = tiled,
                    blocks_shown_elsewhere = elsewhere,
                    // A writer of ours that announces nothing: the relay's
                    // landing of what shaders wrote.
                    landed_in_last_64_frames = crate::watch::landed_lately(at, len, 64),
                    writer = format_args!(
                        "{}",
                        match writer {
                            Some(i) => match crate::callers::in_title(i) {
                                Some(o) => format!("title+{o:#x}"),
                                None => format!("{i:#x}"),
                            },
                            None => "no guard fault on its blocks".to_owned(),
                        }
                    ),
                    "own textures check: a texture's bytes changed with nothing announced over its memory since its last upload"
                );
            }
        }
        Change::First => {}
    }
    change
}

/// `check`: the epochs over the memory of slots uploaded and looked at
/// again, by address (bounded).
static UPLOADED: Mutex<Option<HashMap<u64, u64>>> = Mutex::new(None);

/// `check`: the texture pass took a fingerprint of `[at, at + len)` at an
/// upload.
pub(crate) fn printed(at: u64, len: u64) {
    if !checking() {
        return;
    }
    let Some(now) = generation(at as usize, len as usize) else {
        return;
    };
    let mut u = UPLOADED.lock().unwrap_or_else(|e| e.into_inner());
    let u = u.get_or_insert_with(HashMap::new);
    if u.len() >= WRITERS_MOST {
        u.clear();
    }
    u.insert(at, now);
}

/// `check`: a look found the slot's texture at `[at, at + len)` changed.
pub(crate) fn look_changed(at: u64, len: u64) {
    if !checking() {
        return;
    }
    let then = UPLOADED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|u| u.get(&at).copied());
    changed(at as usize, len as usize, then, "a look after an upload");
    // The next look compares with now.
    printed(at, len);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_reads_its_words() {
        assert_eq!(mode_of(""), Mode::Off);
        assert_eq!(mode_of("0"), Mode::Off);
        assert_eq!(mode_of(" 1 "), Mode::On);
        assert_eq!(mode_of("ON"), Mode::On);
        assert_eq!(mode_of("check"), Mode::Check);
        assert_eq!(mode_of("yes"), Mode::Off);
    }

    #[test]
    fn an_announcement_moves_only_the_blocks_it_covers() {
        let b = Blocks::new(0x1_0000_0000, 0x1_0010_0000);
        let tex = (0x1_0002_0000, 0x2_0000);
        assert_eq!(b.generation(tex.0, tex.1), Some(0));
        // A neighbour's block only.
        assert_ne!(b.announce(0x1_0000_0000, 0x1_0000), 0);
        assert_eq!(b.generation(tex.0, tex.1), Some(0));
        // One byte of its last block.
        let e = b.announce(0x1_0003_ffff, 1);
        assert_eq!(b.generation(tex.0, tex.1), Some(e));
        // A later one over a part of it is newer.
        let f = b.announce(0x1_0002_8000, 0x100);
        assert!(f > e);
        assert_eq!(b.generation(tex.0, tex.1), Some(f));
        // An older stamp never replaces a newer one.
        assert_eq!(b.generation(0x1_0003_0000, 0x1_0000), Some(e));
    }

    #[test]
    fn memory_outside_the_range_is_neither_kept_nor_taken() {
        let b = Blocks::new(0x1_0000_0000, 0x1_0010_0000);
        assert_eq!(b.announce(0xffff_0000, 0x1_0000), 0);
        assert_eq!(b.announce(0x1_0010_0000, 0x1_0000), 0);
        assert_eq!(b.generation(0xffff_0000, 0x2_0000), None);
        assert_eq!(b.generation(0x1_000f_0000, 0x2_0000), None);
        // A range crossing the start is stamped where it is kept.
        let e = b.announce(0xffff_0000, 0x2_0000);
        assert_eq!(b.generation(0x1_0000_0000, 0x1_0000), Some(e));
        assert_eq!(b.generation(0x1_0001_0000, 0x1_0000), Some(0));
    }

    #[test]
    fn the_tiled_heap_is_either_of_its_views_wholly() {
        let heap = (0x1_0000_0000, 0x4_0000_0000, 0x5_0000_0000);
        assert!(in_tiled(0x1_2345_0000, 0x1000, heap));
        assert!(in_tiled(0x5_2345_0000, 0x1000, heap));
        assert!(!in_tiled(0x4_ffff_f000, 0x2000, heap));
        assert!(!in_tiled(0x9_48a0_0000, 0x1000, heap));
        assert!(!in_tiled(0x1_2345_0000, 0, heap));
        assert!(in_tiled(0x8_ffff_f000, 0x1000, heap));
        assert!(!in_tiled(0x8_ffff_f000, 0x1001, heap));
    }

    #[test]
    fn a_change_is_unannounced_only_when_nothing_newer_was_stamped() {
        assert_eq!(judge(Some(5), Some(5)), Change::Unannounced);
        assert_eq!(judge(Some(5), Some(6)), Change::Announced);
        assert_eq!(judge(None, Some(6)), Change::First);
        assert_eq!(judge(Some(5), None), Change::First);
        // Never announced at all, uploaded at 0, still 0: unannounced.
        assert_eq!(judge(Some(0), Some(0)), Change::Unannounced);
    }

    #[test]
    fn the_sample_is_about_one_in_n_and_stable() {
        let n = (0..64_000u64).filter(|&i| sampled_by(0x1_0000_0000 + (i << 16), 16)).count();
        assert!((3_000..5_000).contains(&n), "{n}");
        assert_eq!(sampled_by(0x1_2345_0000, 16), sampled_by(0x1_2345_ffff, 16));
        assert!(!(0..1000u64).any(|i| sampled_by(i << 16, 0)));
    }
}
