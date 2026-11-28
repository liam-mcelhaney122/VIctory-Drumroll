//! The processor's twin of the buffer's fifth part
//! (`VICTORY_OWN_BUFFER_TWIN=1`, off by default; with the reservation on
//! `B`'s mapping, `VICTORY_OWN_BUFFER_REDIRECT=1`).
//!
//! On the mapping every load of the title's processor from the buffer is a
//! read of card memory (0.8-3.4 us a load, `super::redirect`). Run 25 found
//! one job of the title reading the fifth part in volume: title+0x3261fd0,
//! 3.3 of its 11.5 ms a frame at loads from an object's array of 0x40-byte
//! records (`[object+0x298]`, `[object+0x228]` of them). Read in the image
//! (`re_notes/ownbuffer.md` section 36): the array is taken from an arena
//! anew every frame at three places (title+0x4f13a50 twice from arena 1,
//! title+0x792d0 from arena 2: `victory_loader::own_buffer::RECORDS_MADE`),
//! filled by the processor, read by the processor (title+0x3261fd0,
//! title+0x16ef290, title+0x536d5f0, title+0x4d9d730 called by them), and
//! what the card gets of it are 4x4 expansions the reader writes to another
//! buffer. No conversion of the array's address into a buffer offset was
//! found (derived: a search of the routines that use the object's fields, not
//! of every use of a pointer worked out from them).
//!
//! So the array need not lie in the buffer. The twin is ordinary memory as
//! long as the fifth part; an address of the fifth part has its twin at the
//! same offset. At the three places the hook answers the arena's address
//! with its twin: the title stores that in the object and fills and reads
//! ordinary memory. Nothing of the allocator changes: the arena hands the
//! range out as before (and leaves it unused), so the twin range is the
//! caller's alone for as long as the arena's is, whichever slice the arena
//! is in, and the switch may change while the title runs (an array taken
//! before the change stays where it was taken until the title takes the
//! next).
//!
//! Not told to the card: the twin is no part of `B`. If the card does read a
//! record array where the arena put it, it finds what lay there before: the
//! picture of a run with the switch says so, the times do not.

use std::sync::Mutex;
use std::sync::atomic::{
    AtomicBool, AtomicU64, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};

const NAME: &str = "VICTORY_OWN_BUFFER_TWIN";

/// Whether the three places are to be patched: the switch is set, or
/// `VICTORY_AB` names it (then it is on and off while the title runs), and
/// the reservation is asked onto the mapping.
pub(super) fn wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let asked = crate::switch::on(NAME) || std::env::var("VICTORY_AB").is_ok_and(|ab| ab.split([',', '+']).any(|s| s.trim() == NAME));
        if asked && super::redirect::mode() != 1 {
            tracing::warn!("own buffer twin: {NAME} needs VICTORY_OWN_BUFFER_REDIRECT=1 (the buffer on B's mapping); nothing is patched");
        }
        asked && super::redirect::mode() == 1
    })
}

/// Whether the hooks answer now.
#[inline]
fn on() -> bool {
    crate::opted!("VICTORY_OWN_BUFFER_TWIN")
}

static HOOKED: AtomicBool = AtomicBool::new(false);

/// Told by the launcher: whether the three places are patched.
pub(super) fn hooked(done: bool) {
    HOOKED.store(done, Relaxed);
    if done {
        tracing::warn!(
            "own buffer twin ({NAME}): the title's record arrays ([object+0x298], taken at title+0x4f140af, title+0x4f14395 and title+0x793c7) \
             are answered with ordinary memory at the same offset beside the fifth part while the switch is on; the card is told nothing of them"
        );
    } else {
        tracing::warn!("own buffer twin ({NAME}): the record arrays' allocations are not patched; everything runs as without the switch");
    }
}

/// The twin's base, and the start and the end of the fifth part it stands
/// for (the base is 0 until it is made, and stored last).
static TWIN: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
/// The twin could not be made (said once).
static FAILED: AtomicBool = AtomicBool::new(false);

/// The twin of `[at, at + len)` in a twin at `base` of the part `[start,
/// end)`: the same offset, if the range lies in the part whole.
#[inline]
fn beside(at: usize, len: usize, (base, start, end): (usize, usize, usize)) -> Option<usize> {
    (at >= start && at.checked_add(len).is_some_and(|to| to <= end)).then(|| base + (at - start))
}

#[inline]
fn twin() -> Option<(usize, usize, usize)> {
    let base = TWIN[0].load(Acquire);
    if base != 0 {
        return Some((base, TWIN[1].load(Relaxed), TWIN[2].load(Relaxed)));
    }
    make()
}

/// Makes the twin, once the fifth part lies on the mapping: ordinary memory
/// of its length (committed; the system gives a page when it is first
/// touched).
#[cold]
fn make() -> Option<(usize, usize, usize)> {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
    static MAKING: Mutex<()> = Mutex::new(());
    if FAILED.load(Relaxed) {
        return None;
    }
    let extent = super::redirect::extent()?;
    let (start, end) = (extent.p5 as usize, extent.end as usize);
    let _one = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    let base = TWIN[0].load(Acquire);
    if base != 0 {
        return Some((base, TWIN[1].load(Relaxed), TWIN[2].load(Relaxed)));
    }
    if end <= start || FAILED.load(Relaxed) {
        return None;
    }
    // SAFETY: memory of the layer's own, at an address of the system's choice.
    let base = unsafe { VirtualAlloc(std::ptr::null(), end - start, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
    if base == 0 {
        FAILED.store(true, Relaxed);
        tracing::error!(bytes = end - start, "own buffer twin: no memory for the twin of the fifth part; the record arrays stay in the arenas");
        return None;
    }
    TWIN[1].store(start, Relaxed);
    TWIN[2].store(end, Relaxed);
    TWIN[0].store(base, Release);
    tracing::warn!(
        "own buffer twin: {:.1} MiB of ordinary memory at {base:#x} stand beside the fifth part {start:#x}..{end:#x} (same offsets)",
        (end - start) as f64 / 1048576.0
    );
    Some((base, start, end))
}

/// Since the last line, by place: arrays answered with the twin, their
/// bytes, arrays left where the arena put them with the switch off, and
/// arrays the arena put outside the fifth part (or no twin).
static MADE: [[super::Padded; 4]; 3] = [const { [const { super::Padded(AtomicU64::new(0)) }; 4] }; 3];
/// The most records one array held, since the start.
static MOST: AtomicU64 = AtomicU64::new(0);

/// Where the object keeps the array's count (`victory_loader::own_buffer::
/// RECORDS_COUNT`: the place stored it there just before), and a count no
/// array has.
const COUNT: usize = 0x228;
const COUNT_MOST: usize = 1 << 20;

/// A place of `victory_loader::own_buffer::RECORDS_MADE`: the arena's
/// address in `rax`, the object in `rsi`. What is left in the kept `rax` is
/// what the title stores and goes on with.
#[inline]
fn made(place: usize, kept: *const [usize; 15]) {
    if !on() {
        MADE[place][2].0.fetch_add(1, Relaxed);
        return;
    }
    // The kept registers lie on the title's stack, and the stub puts the
    // registers back from there.
    let kept = kept as *mut [usize; 15];
    // SAFETY: the stub's kept registers; the object the title has just
    // stored the count in.
    let (at, count) = unsafe {
        let object = (*kept)[5];
        ((*kept)[14], if object < 0x1_0000 { usize::MAX } else { ((object + COUNT) as *const u32).read_unaligned() as usize })
    };
    let to = if count > COUNT_MOST { None } else { twin().and_then(|t| beside(at, count << 6, t)) };
    match to {
        Some(to) => {
            // SAFETY: as above.
            unsafe { (*kept)[14] = to };
            MADE[place][0].0.fetch_add(1, Relaxed);
            MADE[place][1].0.fetch_add((count as u64) << 6, Relaxed);
            MOST.fetch_max(count as u64, Relaxed);
        }
        None => {
            MADE[place][3].0.fetch_add(1, Relaxed);
        }
    }
}

extern "system" fn made_1(kept: *const [usize; 15], _stack: usize) {
    made(0, kept);
}

extern "system" fn made_2(kept: *const [usize; 15], _stack: usize) {
    made(1, kept);
}

extern "system" fn made_3(kept: *const [usize; 15], _stack: usize) {
    made(2, kept);
}

/// The hooks, in the order of `victory_loader::own_buffer::RECORDS_MADE`.
pub(super) fn hooks() -> [usize; 3] {
    [made_1 as *const () as usize, made_2 as *const () as usize, made_3 as *const () as usize]
}

/// For the frame-rate line.
pub(super) fn log(frames: f64) {
    if !HOOKED.load(Relaxed) {
        return;
    }
    let f = frames.max(1e-9);
    let v: Vec<[u64; 4]> = MADE.iter().map(|place| [0, 1, 2, 3].map(|i| place[i].0.swap(0, Relaxed))).collect();
    let sum = |i: usize| v.iter().map(|p| p[i]).sum::<u64>() as f64;
    tracing::info!(
        "own buffer twin ({NAME}, now {}) per frame: {:.1} record arrays of {:.1} KB answered with ordinary memory beside the fifth part \
         (title+0x4f140af {:.1}, title+0x4f14395 {:.1}, title+0x793c7 {:.1}); {:.1} left in the arena with the switch off; {:.1} the arena put outside the fifth part (left there); \
         the longest array so far {} records",
        if on() { "on" } else { "off" },
        sum(0) / f,
        sum(1) / 1024.0 / f,
        v[0][0] as f64 / f,
        v[1][0] as f64 / f,
        v[2][0] as f64 / f,
        sum(2) / f,
        sum(3) / f,
        MOST.load(Relaxed)
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An address of the part has its twin at the same offset; a range that
    /// leaves the part, or lies outside it, has none.
    #[test]
    fn the_twin_is_the_same_offset() {
        let t = (0x7000_0000usize, 0x1_5000_0000usize, 0x1_5700_0000usize);
        assert_eq!(beside(0x1_5000_0000, 0x40, t), Some(0x7000_0000));
        assert_eq!(beside(0x1_5123_4540, 0x1000, t), Some(0x7123_4540));
        assert_eq!(beside(0x1_56ff_ffc0, 0x40, t), Some(0x76ff_ffc0), "the part's last record");
        assert_eq!(beside(0x1_56ff_ffc0, 0x41, t), None, "past the part's end");
        assert_eq!(beside(0x1_4fff_ffc0, 0x40, t), None, "below the part");
        assert_eq!(beside(0x1_5700_0000, 0, t), Some(0x7700_0000), "an empty array at the end");
        assert_eq!(beside(0, 0x40, t), None, "no address");
        assert_eq!(beside(usize::MAX - 8, 0x40, t), None, "no wrap");
    }

    /// The hook: with the switch off (no variable in a test) the kept `rax`
    /// stays what the arena answered, and the call is counted as left.
    #[test]
    fn the_hook_leaves_the_address_while_the_switch_is_off() {
        let mut object = [0u8; 0x230];
        object[COUNT..COUNT + 4].copy_from_slice(&7u32.to_le_bytes());
        let mut kept = [0usize; 15];
        kept[5] = object.as_ptr() as usize;
        kept[14] = 0x1_5000_0040;
        let before = MADE[2][2].0.load(Relaxed);
        made_3(&raw mut kept as *const _, 0);
        assert_eq!(kept[14], 0x1_5000_0040);
        assert_eq!(MADE[2][2].0.load(Relaxed), before + 1);
        assert_eq!(hooks().len(), 3);
    }
}
