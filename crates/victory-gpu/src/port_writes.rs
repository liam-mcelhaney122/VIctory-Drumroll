//! Renderer port for the title's own writes (`VICTORY_PORT_WRITES=1`, off by
//! default): the flags the title raises in its objects at every use are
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

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering::Relaxed};

/// What the patched stores read: not 0, and they look first.
pub static LOOK: AtomicU8 = AtomicU8::new(0);

/// How many of the title's stores were patched.
static PATCHED: AtomicUsize = AtomicUsize::new(0);

/// Whether the switch is on as the environment has it.
fn asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // Read once, here: the switch of the renderer port for writes.
    *ON.get_or_init(|| std::env::var("VICTORY_PORT_WRITES").is_ok_and(|v| v.trim() == "1"))
}

/// Whether a run changes the switch while the title runs (`VICTORY_AB`).
fn changing() -> bool {
    #[cfg(all(windows, feature = "diagnostics"))]
    return crate::ab::bit("VICTORY_PORT_WRITES").is_some();
    #[cfg(not(all(windows, feature = "diagnostics")))]
    false
}

/// Whether the launcher is to patch the title's stores: the switch is on, or
/// a run changes it.
pub fn wanted() -> bool {
    asked() || changing()
}

/// Where the patched stores' cell is, for `victory_loader::port_writes::apply`.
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

/// With the frame lines (diagnostics): what the port is doing.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn line() {
    let patched = PATCHED.load(Relaxed);
    if patched == 0 {
        return;
    }
    tracing::info!(
        "renderer port for writes (VICTORY_PORT_WRITES): {patched} of the title's flag stores are patched; they {} now",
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
}
