//! `VICTORY_MEMORY_PROFILE`: the bounds of the pools that hold the PC's
//! memory, chosen together by the PC's memory in GB.
//!
//! `32` (the default): a PC with 32 GB, about 23 GB of it committed before
//! the title starts, and a card of 12 GB. Pools keep what the frames being
//! recorded and sent ahead need and let go of the rest after a few seconds.
//! `64`: the bounds this fork had before it was fitted (measured at 40-46 GB
//! private on a PC of 64 GB, `docs/findings.md`), kept for comparison.
//! Read once.

use std::sync::OnceLock;

/// Whether the bounds are the large ones (`VICTORY_MEMORY_PROFILE=64`).
pub(crate) fn large() -> bool {
    static LARGE: OnceLock<bool> = OnceLock::new();
    *LARGE.get_or_init(|| profile(std::env::var("VICTORY_MEMORY_PROFILE").ok().as_deref()) == 64)
}

/// The profile a setting names: 64 for 64 and more, else 32.
fn profile(set: Option<&str>) -> u32 {
    match set.and_then(|v| v.trim().parse::<u32>().ok()) {
        Some(gb) if gb >= 64 => 64,
        _ => 32,
    }
}

/// `small` with the default profile, `large` with `64`.
pub(crate) fn pick<T>(small: T, large: T) -> T {
    if self::large() { large } else { small }
}

#[cfg(test)]
#[test]
fn the_profile_is_32_unless_64_or_more_is_named() {
    assert_eq!(profile(None), 32);
    assert_eq!(profile(Some("32")), 32);
    assert_eq!(profile(Some(" 64 ")), 64);
    assert_eq!(profile(Some("128")), 64);
    assert_eq!(profile(Some("16")), 32);
    assert_eq!(profile(Some("x")), 32);
}
