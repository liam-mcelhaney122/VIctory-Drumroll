//! Renderer port for the title's own writes (`VICTORY_PORT_WRITES=1`, off by
//! default): where the title writes what is there already, it writes only
//! what changes.
//!
//! The copy of a table into its locked buffer ([`copy_changed`];
//! `victory-loader`'s `port_writes` has the title's code and the patch): the
//! title locks a buffer, copies its whole table of 64-byte records into it
//! with one `memcpy` and unlocks, every frame, though next to none of the
//! records changed. To the layer every page of it is written: found by the
//! write watch (366 of some 5,000 pages a frame), taken again (1.5 MB a
//! frame) and sent to the card. With the switch the copy is done here, a
//! 4 KiB page of the destination at a time, and a page whose bytes are the
//! source's already is not written. The buffer holds the same bytes
//! afterwards either way.
//!
//! And, only with `VICTORY_PORT_WRITES_FLAGS=1` (measured at nothing: 176
//! write faults a frame without, 165 with, run writes-ab-1):
//! the flags the title raises in its objects at every use are
//! raised only when they are not set.
//!
//! `victory-loader`'s `port_writes` has the title's code and the patch: five
//! `or byte ptr [object+n], bit` stores that write their byte whether the bit
//! is set or not, into objects that lie in the same 64 KiB blocks as bytes
//! the card reads. To the layer each such store is a write of title memory:
//! a fault on the block's guard (`crate::watch`), the block's bytes taken
//! and sent up again, and a guard again; 49 of a frame's 157 write faults
//! (fault book of run faultbook-s-1). The patched stores read the byte first
//! and write only if a bit would change, so a block whose flags are all up
//! stays as it is: no fault, nothing to take, nothing to send.
//!
//! This module holds the cell the patched stores read ([`LOOK`]): 0, and
//! they store as they did. So the patch can be in place with the switch off,
//! and a run can change it while the title runs (`VICTORY_AB`).
//!
//! What it changes for the title: nothing it can see. A store that would
//! leave its byte as it is is left out; every register and flag comes out as
//! the store leaves them (`victory-loader`'s tests run both forms for every
//! value of the byte).

use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering::Relaxed};

/// What the patched stores read: not 0, and they look first.
pub static LOOK: AtomicU8 = AtomicU8::new(0);

/// How many of the title's stores were patched.
static PATCHED: AtomicUsize = AtomicUsize::new(0);

/// Whether the copy of the table copies only what differs ([`copy_changed`]),
/// and whether its call was patched.
static COPY: AtomicU8 = AtomicU8::new(0);
static COPY_PATCHED: AtomicU8 = AtomicU8::new(0);

/// Since the last line: calls of the table's copy done here, their bytes,
/// the bytes of the pages written, and calls left to the title's `memcpy`.
static COPIED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Whether switch `name` is `1` in the environment.
fn set(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v.trim() == "1")
}

/// Whether a run changes switch `name` while the title runs (`VICTORY_AB`).
fn changing_of(name: &str) -> bool {
    #[cfg(all(windows, feature = "diagnostics"))]
    return crate::ab::bit(name).is_some();
    #[cfg(not(all(windows, feature = "diagnostics")))]
    {
        let _ = name;
        false
    }
}

/// Whether the flags' switch is on as the environment has it.
fn asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // Read once, here: the flags' part of the renderer port for writes.
    *ON.get_or_init(|| set("VICTORY_PORT_WRITES_FLAGS"))
}

/// Whether a run changes the flags' switch while the title runs.
fn changing() -> bool {
    changing_of("VICTORY_PORT_WRITES_FLAGS")
}

/// Whether the launcher is to patch the title's flag stores: their switch is
/// on, or a run changes it.
pub fn wanted() -> bool {
    asked() || changing()
}

/// Whether the copy's switch is on as the environment has it.
fn copy_asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // Read once, here: the switch of the renderer port for writes.
    *ON.get_or_init(|| set("VICTORY_PORT_WRITES"))
}

/// Whether the launcher is to patch the title's copy of its table: the
/// switch is on, or a run changes it.
pub fn copy_wanted() -> bool {
    copy_asked() || changing_of("VICTORY_PORT_WRITES")
}

/// Where [`copy_changed`] is, for `victory_loader::port_writes::apply_copy`.
pub fn copier_address() -> usize {
    copy_changed as *const () as usize
}

/// Told by the launcher: the title's copy of its table asks [`copy_changed`]
/// (`patched`). It copies only what differs from now on if the switch is on;
/// a run that changes it begins with it off.
pub fn copy_hooked(patched: bool) {
    COPY_PATCHED.store(u8::from(patched), Relaxed);
    COPY.store(u8::from(patched && copy_asked() && !changing_of("VICTORY_PORT_WRITES")), Relaxed);
}

/// A run's phase begins (`VICTORY_AB`): the copy's switch is `on` in it.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn copy_switched(on: bool) {
    COPY.store(u8::from(on && COPY_PATCHED.load(Relaxed) != 0), Relaxed);
}

/// What the title's patched call of `memcpy` asks first (`victory-loader`'s
/// `copy_stub`), with the call's arguments: 0, and the title's `memcpy` does
/// the copy as before (the switch is off). Else the copy is done here: each
/// 4 KiB page of the destination is compared with the source's bytes for it
/// and written only if they differ, so that a page that holds them already
/// is not written and the write watch does not find it.
///
/// The destination holds the source's bytes afterwards, as after `memcpy`.
/// (As with `memcpy`, the two do not overlap and nobody else writes them
/// meanwhile: the title holds its own lock around the call.)
pub extern "system" fn copy_changed(to: *mut u8, from: *const u8, n: usize) -> u8 {
    const KERNEL_PAGE: usize = 4096;
    if COPY.load(Relaxed) == 0 {
        COPIED[3].fetch_add(1, Relaxed);
        return 0;
    }
    let mut written = 0;
    let mut at = 0;
    while at < n {
        let m = (KERNEL_PAGE - (to as usize + at) % KERNEL_PAGE).min(n - at);
        // SAFETY: the title's call names `n` bytes at each, readable both and
        // the first writable: its `memcpy` would read and write the same.
        unsafe {
            if std::slice::from_raw_parts(to.add(at).cast_const(), m) != std::slice::from_raw_parts(from.add(at), m) {
                std::ptr::copy_nonoverlapping(from.add(at), to.add(at), m);
                written += m;
            }
        }
        at += m;
    }
    COPIED[0].fetch_add(1, Relaxed);
    COPIED[1].fetch_add(n as u64, Relaxed);
    COPIED[2].fetch_add(written as u64, Relaxed);
    1
}

/// Where the patched stores' cell is, for `victory_loader::port_writes::apply`.
/// The flag stores' looks, two `u64` a site (reached; left out, the bits set already), written
/// by the stubs (`victory_loader::port_writes::apply`).
pub static FLAG_COUNTS: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];

/// Where [`FLAG_COUNTS`] is, for the launcher.
pub fn counts_address() -> usize {
    FLAG_COUNTS.as_ptr() as usize
}

/// The flag stores' looks since the last asking: (reached, left out) a site.
pub(crate) fn flag_counts() -> [(u64, u64); 5] {
    std::array::from_fn(|i| (FLAG_COUNTS[2 * i].swap(0, Relaxed), FLAG_COUNTS[2 * i + 1].swap(0, Relaxed)))
}

pub fn cell_address() -> usize {
    std::ptr::from_ref(&LOOK) as usize
}

/// Told by the launcher: `patched` of the title's stores read the cell. They
/// look first from now on if the switch is on; a run that changes it begins
/// with it off.
pub fn hooked(patched: usize) {
    PATCHED.store(patched, Relaxed);
    LOOK.store(u8::from(patched > 0 && asked() && !changing()), Relaxed);
}

/// A run's phase begins (`VICTORY_AB`): the switch is `on` in it.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn switched(on: bool) {
    LOOK.store(u8::from(on && PATCHED.load(Relaxed) > 0), Relaxed);
}

/// With the frame lines (diagnostics): what the port is doing, per frame
/// over `frames`.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn line(frames: f64) {
    if COPY_PATCHED.load(Relaxed) != 0 {
        let [done, bytes, written, left] = [0, 1, 2, 3].map(|i| COPIED[i].swap(0, Relaxed) as f64 / frames);
        tracing::info!(
            "renderer port for writes (VICTORY_PORT_WRITES, {} now): the title's copy of its table per frame: {done:.2} calls copied here, {:.1} KB \
             of them, {:.1} KB in pages that differed and were written; {left:.2} calls left to the title's memcpy",
            if COPY.load(Relaxed) != 0 { "on" } else { "off" },
            bytes / 1024.0,
            written / 1024.0,
        );
    }
    let patched = PATCHED.load(Relaxed);
    if patched == 0 {
        return;
    }
    tracing::info!(
        "renderer port for writes (VICTORY_PORT_WRITES_FLAGS): {patched} of the title's flag stores are patched; they {} now",
        if LOOK.load(Relaxed) != 0 { "look first and write only what changes" } else { "write as they did (the switch is off)" }
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cell_follows_the_switch_only_when_stores_are_patched() {
        // (No other test touches the cell.)
        switched(true);
        assert_eq!(LOOK.load(Relaxed), 0, "nothing is patched: nothing looks");
        PATCHED.store(5, Relaxed);
        switched(true);
        assert_eq!(LOOK.load(Relaxed), 1);
        switched(false);
        assert_eq!(LOOK.load(Relaxed), 0);
        PATCHED.store(0, Relaxed);
        assert_eq!(cell_address(), std::ptr::from_ref(&LOOK) as usize);
    }

    /// With the switch off the title's `memcpy` is left to do the copy. With
    /// it on the destination holds the source's bytes afterwards, and a page
    /// of it that held them already is not written: it is read-only here,
    /// and a write to it would end the test.
    #[test]
    fn the_copy_writes_only_the_pages_that_differ() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READONLY, PAGE_READWRITE, VirtualAlloc, VirtualProtect};
        const P: usize = 4096;
        // SAFETY: (all of the test) memory of its own.
        unsafe {
            let to = VirtualAlloc(std::ptr::null(), 8 * P, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as *mut u8;
            assert!(!to.is_null());
            // A copy that begins and ends inside pages: 5 pages and two parts.
            let (start, n) = (700, 5 * P + 1000);
            let from: Vec<u8> = (0..n).map(|i| (i * 7 + i / 300) as u8).collect();
            assert_eq!(copy_changed(to.add(start), from.as_ptr(), n), 0, "the switch is off: the title's memcpy");
            assert!(std::slice::from_raw_parts(to.add(start), n).iter().all(|&b| b == 0));
            COPY.store(1, Relaxed);
            assert_eq!(copy_changed(to.add(start), from.as_ptr(), n), 1);
            assert_eq!(std::slice::from_raw_parts(to.add(start), n), &from[..]);
            assert!(std::slice::from_raw_parts(to, start).iter().all(|&b| b == 0), "nothing ahead of it");
            assert!(std::slice::from_raw_parts(to.add(start + n), 8 * P - start - n).iter().all(|&b| b == 0), "nothing behind it");
            // The same again, all of it read-only: nothing is written.
            let mut old = 0;
            VirtualProtect(to.cast(), 8 * P, PAGE_READONLY, &mut old);
            assert_eq!(copy_changed(to.add(start), from.as_ptr(), n), 1);
            // One byte of the source changes, in the destination's fourth page: that page is written, the others stay read-only.
            let mut changed = from.clone();
            changed[3 * P + 10 - start] ^= 0xff;
            VirtualProtect(to.add(3 * P).cast(), P, PAGE_READWRITE, &mut old);
            assert_eq!(copy_changed(to.add(start), changed.as_ptr(), n), 1);
            assert_eq!(std::slice::from_raw_parts(to.add(start), n), &changed[..]);
            VirtualProtect(to.cast(), 8 * P, PAGE_READWRITE, &mut old);
            COPY.store(0, Relaxed);
        }
    }
}
