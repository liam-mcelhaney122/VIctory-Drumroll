//! How many making processes run at once, by the memory there is (`VICTORY_WARM_JOBS_BY_MEMORY=1`).
//!
//! Without it the step runs `--jobs` processes whatever the system has free; the PC this is used
//! on runs within a few GB of its commit limit, and a process that cannot commit dies in the
//! driver's compiler and takes a pipeline into `warm-bad.txt` with it. With it, `--jobs` is the
//! most there may be, and each further process starts only while the commit headroom
//! (`GlobalMemoryStatusEx`, `ullAvailPageFile`) holds what one is taken to need
//! (`VICTORY_WARM_WORKER_MB`) above a reserve (`VICTORY_WARM_RESERVE_MB`). A process just started
//! does not hold its memory yet: for `VICTORY_WARM_RAMP_S` seconds it is counted as still to
//! take it. One process always runs, so the step ends whatever the figures.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// What a process passes before it starts and after it ends.
pub(crate) trait Gate: Sync {
    /// Returns when one more process may run, counted from then on.
    fn enter(&self);
    /// That process ended.
    fn leave(&self);
}

/// No gate: as many processes as asked for.
pub(crate) struct Open;

impl Gate for Open {
    fn enter(&self) {}
    fn leave(&self) {}
}

/// A process inside a gate; it leaves when dropped.
pub(crate) struct Entered<'a>(&'a dyn Gate);

impl<'a> Entered<'a> {
    pub(crate) fn new(gate: &'a dyn Gate) -> Entered<'a> {
        gate.enter();
        Entered(gate)
    }
}

impl Drop for Entered<'_> {
    fn drop(&mut self) {
        self.0.leave();
    }
}

/// Whether one more process may start: always when none runs; else when the free memory
/// (`None`: not known, which holds nothing back) covers the reserve, what the processes
/// started a moment ago (`ramping`) have yet to take, and this one.
pub(crate) fn room(free_mb: Option<u64>, running: usize, ramping: usize, worker_mb: u64, reserve_mb: u64) -> bool {
    if running == 0 {
        return true;
    }
    let Some(free) = free_mb else { return true };
    free >= reserve_mb.saturating_add(worker_mb.saturating_mul(ramping as u64 + 1))
}

/// The gate by memory. `free_mb` says what is free now.
pub(crate) struct ByMemory<F> {
    free_mb: F,
    worker_mb: u64,
    reserve_mb: u64,
    ramp: Duration,
    poll: Duration,
    /// How many run, and when those of the last `ramp` started.
    state: Mutex<(usize, Vec<Instant>)>,
    waited_us: AtomicU64,
    waits: AtomicU64,
}

impl<F: Fn() -> Option<u64> + Sync> ByMemory<F> {
    pub(crate) fn new(worker_mb: u64, reserve_mb: u64, ramp: Duration, poll: Duration, free_mb: F) -> ByMemory<F> {
        ByMemory {
            free_mb,
            worker_mb,
            reserve_mb,
            ramp,
            poll,
            state: Mutex::new((0, Vec::new())),
            waited_us: AtomicU64::new(0),
            waits: AtomicU64::new(0),
        }
    }

    /// For the timing line: the time processes waited at the gate, and how many did.
    pub(crate) fn pairs(&self) -> [(&'static str, u64); 2] {
        [
            ("gate_wait_us", self.waited_us.load(Ordering::Relaxed)),
            ("gate_waits", self.waits.load(Ordering::Relaxed)),
        ]
    }
}

impl<F: Fn() -> Option<u64> + Sync> Gate for ByMemory<F> {
    fn enter(&self) {
        let began = Instant::now();
        let mut waited = false;
        loop {
            {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let now = Instant::now();
                state.1.retain(|started| now.duration_since(*started) < self.ramp);
                if room((self.free_mb)(), state.0, state.1.len(), self.worker_mb, self.reserve_mb) {
                    state.0 += 1;
                    state.1.push(now);
                    break;
                }
            }
            waited = true;
            std::thread::sleep(self.poll);
        }
        if waited {
            self.waited_us.fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
            self.waits.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn leave(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.0 = state.0.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_process_always_runs_and_more_only_with_room() {
        // Nothing runs: whatever is free.
        assert!(room(Some(0), 0, 0, 3500, 2048));
        // One runs and holds its memory: the next needs its own above the reserve.
        assert!(room(Some(5548), 1, 0, 3500, 2048));
        assert!(!room(Some(5547), 1, 0, 3500, 2048));
        // One started a moment ago has yet to take its own.
        assert!(!room(Some(5548), 1, 1, 3500, 2048));
        assert!(room(Some(9048), 1, 1, 3500, 2048));
        // What is free is not known: nothing is held back.
        assert!(room(None, 3, 3, 3500, 2048));
        // Figures that do not fit a number hold back, they do not wrap.
        assert!(!room(Some(u64::MAX - 1), 1, 2, u64::MAX, 1));
    }

    #[test]
    fn the_gate_counts_who_is_inside() {
        let free = AtomicU64::new(10_000);
        let gate = ByMemory::new(3500, 2048, Duration::ZERO, Duration::from_millis(1), || {
            Some(free.load(Ordering::Relaxed))
        });
        {
            let _first = Entered::new(&gate);
            let _second = Entered::new(&gate);
            assert_eq!(gate.state.lock().unwrap().0, 2);
        }
        assert_eq!(gate.state.lock().unwrap().0, 0);
        assert_eq!(gate.pairs()[1], ("gate_waits", 0));
    }

    /// With too little free a second process waits until memory comes back or the first ends.
    #[test]
    fn a_process_waits_for_memory_or_for_the_others_to_end() {
        let free = AtomicU64::new(1000);
        let gate = ByMemory::new(3500, 2048, Duration::ZERO, Duration::from_millis(1), || {
            Some(free.load(Ordering::Relaxed))
        });
        let first = Entered::new(&gate);
        std::thread::scope(|s| {
            let waiting = s.spawn(|| drop(Entered::new(&gate)));
            std::thread::sleep(Duration::from_millis(30));
            assert!(!waiting.is_finished(), "started without room");
            free.store(6000, Ordering::Relaxed);
            waiting.join().unwrap();
        });
        assert_eq!(gate.pairs()[1], ("gate_waits", 1));
        free.store(1000, Ordering::Relaxed);
        std::thread::scope(|s| {
            let waiting = s.spawn(|| drop(Entered::new(&gate)));
            std::thread::sleep(Duration::from_millis(30));
            assert!(!waiting.is_finished(), "started without room");
            drop(first);
            waiting.join().unwrap();
        });
        assert_eq!(gate.state.lock().unwrap().0, 0);
    }
}
