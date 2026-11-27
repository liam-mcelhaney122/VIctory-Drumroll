//! Diagnostics: work added on purpose, to find which thread the frame
//! follows. `VICTORY_BURN_SUBMIT` spins `VICTORY_BURN_SUBMIT_US` microseconds
//! (250 by default) in every submission's preparation, on the submitting
//! thread; `VICTORY_BURN_LIST` spins `VICTORY_BURN_LIST_US` (60) in every
//! stream a list thread translates. With `VICTORY_AB` naming them, on and off
//! inside one run: the frame time that follows the added milliseconds of one
//! and not of the other says which is the chain. What was added shows in the
//! threads' own lines (the submitting thread's work, the list threads' work).

use std::sync::OnceLock;
use std::time::{Duration, Instant};

fn micros(name: &str, default: u64) -> Duration {
    Duration::from_micros(std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(default))
}

fn spin(for_: Duration) {
    let began = Instant::now();
    while began.elapsed() < for_ {
        std::hint::spin_loop();
    }
}

/// Once in every submission's preparation.
pub(crate) fn submit() {
    if crate::opted!("VICTORY_BURN_SUBMIT") {
        static US: OnceLock<Duration> = OnceLock::new();
        spin(*US.get_or_init(|| micros("VICTORY_BURN_SUBMIT_US", 250)));
    }
}

/// Once in every stream a list thread translates.
pub(crate) fn list() {
    if crate::opted!("VICTORY_BURN_LIST") {
        static US: OnceLock<Duration> = OnceLock::new();
        spin(*US.get_or_init(|| micros("VICTORY_BURN_LIST_US", 60)));
    }
}
