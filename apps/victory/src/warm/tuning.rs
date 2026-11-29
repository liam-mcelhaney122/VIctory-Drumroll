//! What `victory warm` is tuned by. The figures that were constants keep their values unless a
//! switch says otherwise, and every way of working added since is off unless its switch is on,
//! so that a warm step with no `VICTORY_WARM_*` variable set does what it did before.
//!
//! | variable | default | what |
//! |---|---|---|
//! | `VICTORY_WARM_AT_ONCE` | 40 | pipelines a making process makes before the next takes its place |
//! | `VICTORY_WARM_LONGEST_S` | 180 | seconds without a line after which a process is taken for hung |
//! | `VICTORY_WARM_LIBRARY_AT_ONCE` | 500 | pipelines a library process adds before it saves; 0: all in one process, one save |
//! | `VICTORY_WARM_COMMIT_S` | 60 | seconds a making process waits for the driver to commit its results; 0: not asked |
//! | `VICTORY_WARM_TIMING` | off | 1: a `warm-timing` line per phase |
//! | `VICTORY_WARM_ONCE` | off | 1: making processes keep what they compiled as parts, the library process loads those |
//! | `VICTORY_WARM_VERIFY` | off | 1: what is in the library is found by loading it, not read from the lists |
//! | `VICTORY_WARM_VERIFY_AT_ONCE` | 500 | pipelines a checking process loads |
//! | `VICTORY_WARM_LOCK` | off | 1: one warm step per cache folder at a time (always with `VICTORY_WARM_ONCE`) |
//! | `VICTORY_WARM_JOBS_BY_MEMORY` | off | 1: a making process starts only while the commit headroom has room for it |
//! | `VICTORY_WARM_WORKER_MB` | 3500 | what one making process is taken to need (assumed: the largest seen) |
//! | `VICTORY_WARM_RESERVE_MB` | 2048 | commit headroom left alone |
//! | `VICTORY_WARM_RAMP_S` | 20 | seconds a started process is counted as not yet holding its memory |

use std::time::Duration;

/// As the runs count one that takes long (`library::SLOW_MS`): what the runs read back from
/// `slow-pipelines.txt`, so not a choice of this step's.
pub(crate) const SLOW_MS: f64 = 1000.0;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Tuning {
    /// Pipelines a process makes before another takes its place: the compiler's and the
    /// translations' memory goes with it.
    pub at_once: usize,
    /// A pipeline that takes longer is taken for one the compiler hangs on.
    pub longest: Duration,
    /// Pipelines a library process adds before it saves the library and the next takes its
    /// place: what a process that dies made is lost, and each save writes the whole library
    /// again.
    pub library_at_once: usize,
    /// How long a making process waits for the driver's commit at its end; zero: not asked.
    pub commit: Duration,
    pub timing: bool,
    pub once: bool,
    pub verify: bool,
    pub verify_at_once: usize,
    pub lock: bool,
    pub jobs_by_memory: bool,
    pub worker_mb: u64,
    pub reserve_mb: u64,
    pub ramp: Duration,
}

impl Default for Tuning {
    fn default() -> Tuning {
        Tuning {
            at_once: 40,
            longest: Duration::from_secs(180),
            library_at_once: 500,
            commit: Duration::from_secs(60),
            timing: false,
            once: false,
            verify: false,
            verify_at_once: 500,
            lock: false,
            jobs_by_memory: false,
            worker_mb: 3500,
            reserve_mb: 2048,
            ramp: Duration::from_secs(20),
        }
    }
}

impl Tuning {
    /// From the process's variables.
    pub(crate) fn from_env() -> Tuning {
        Tuning::read(|name| std::env::var(name).ok())
    }

    /// From what `get` says of each variable. A value that is no number leaves the default.
    pub(crate) fn read(get: impl Fn(&str) -> Option<String>) -> Tuning {
        let number = |name: &str| get(name).and_then(|v| v.trim().parse::<u64>().ok());
        let on = |name: &str| get(name).is_some_and(|v| v.trim() == "1");
        let d = Tuning::default();
        // At least one to a process; none means all.
        let count = |name: &str, default: usize, none_is_all: bool| match number(name) {
            Some(0) if none_is_all => usize::MAX,
            Some(0) | None => default,
            Some(n) => usize::try_from(n).unwrap_or(usize::MAX),
        };
        let once = on("VICTORY_WARM_ONCE");
        Tuning {
            at_once: count("VICTORY_WARM_AT_ONCE", d.at_once, false),
            longest: number("VICTORY_WARM_LONGEST_S").filter(|&s| s > 0).map_or(d.longest, Duration::from_secs),
            library_at_once: count("VICTORY_WARM_LIBRARY_AT_ONCE", d.library_at_once, true),
            commit: number("VICTORY_WARM_COMMIT_S").map_or(d.commit, Duration::from_secs),
            timing: on("VICTORY_WARM_TIMING"),
            once,
            verify: on("VICTORY_WARM_VERIFY"),
            verify_at_once: count("VICTORY_WARM_VERIFY_AT_ONCE", d.verify_at_once, false),
            // The parts' folder is one per cache: two steps at once would load each other's.
            lock: once || on("VICTORY_WARM_LOCK"),
            jobs_by_memory: on("VICTORY_WARM_JOBS_BY_MEMORY"),
            worker_mb: number("VICTORY_WARM_WORKER_MB").filter(|&n| n > 0).unwrap_or(d.worker_mb),
            reserve_mb: number("VICTORY_WARM_RESERVE_MB").unwrap_or(d.reserve_mb),
            ramp: number("VICTORY_WARM_RAMP_S").map_or(d.ramp, Duration::from_secs),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(pairs: &[(&str, &str)]) -> Tuning {
        Tuning::read(|name| pairs.iter().find(|(n, _)| *n == name).map(|(_, v)| (*v).to_owned()))
    }

    /// With no variable set the step is tuned as it was when these were constants.
    #[test]
    fn nothing_set_is_the_step_as_it_was() {
        let t = with(&[]);
        assert_eq!(t, Tuning::default());
        assert_eq!((t.at_once, t.library_at_once), (40, 500));
        assert_eq!((t.longest, t.commit), (Duration::from_secs(180), Duration::from_secs(60)));
        assert!(!(t.timing || t.once || t.verify || t.lock || t.jobs_by_memory));
    }

    #[test]
    fn each_figure_has_its_switch() {
        let t = with(&[
            ("VICTORY_WARM_AT_ONCE", " 25 "),
            ("VICTORY_WARM_LONGEST_S", "300"),
            ("VICTORY_WARM_LIBRARY_AT_ONCE", "1000"),
            ("VICTORY_WARM_COMMIT_S", "0"),
            ("VICTORY_WARM_VERIFY_AT_ONCE", "250"),
            ("VICTORY_WARM_WORKER_MB", "2000"),
            ("VICTORY_WARM_RESERVE_MB", "0"),
            ("VICTORY_WARM_RAMP_S", "5"),
        ]);
        assert_eq!((t.at_once, t.library_at_once, t.verify_at_once), (25, 1000, 250));
        assert_eq!((t.longest, t.commit, t.ramp), (Duration::from_secs(300), Duration::ZERO, Duration::from_secs(5)));
        assert_eq!((t.worker_mb, t.reserve_mb), (2000, 0));
    }

    #[test]
    fn none_to_a_library_process_means_all_in_one() {
        assert_eq!(with(&[("VICTORY_WARM_LIBRARY_AT_ONCE", "0")]).library_at_once, usize::MAX);
        // Elsewhere none is no choice: the default stays.
        assert_eq!(with(&[("VICTORY_WARM_AT_ONCE", "0")]).at_once, 40);
        assert_eq!(with(&[("VICTORY_WARM_VERIFY_AT_ONCE", "0")]).verify_at_once, 500);
        assert_eq!(with(&[("VICTORY_WARM_LONGEST_S", "0")]).longest, Duration::from_secs(180));
        assert_eq!(with(&[("VICTORY_WARM_WORKER_MB", "0")]).worker_mb, 3500);
    }

    #[test]
    fn what_is_no_number_leaves_the_default() {
        let t = with(&[("VICTORY_WARM_AT_ONCE", "many"), ("VICTORY_WARM_COMMIT_S", "-1"), ("VICTORY_WARM_TIMING", "yes")]);
        assert_eq!(t, Tuning::default());
    }

    #[test]
    fn the_ways_added_are_each_switched_on_by_one() {
        assert!(with(&[("VICTORY_WARM_TIMING", "1")]).timing);
        assert!(with(&[("VICTORY_WARM_VERIFY", "1")]).verify);
        assert!(with(&[("VICTORY_WARM_JOBS_BY_MEMORY", "1")]).jobs_by_memory);
        let lock = with(&[("VICTORY_WARM_LOCK", "1")]);
        assert!(lock.lock && !lock.once);
        // Parts are one folder per cache: making once brings the lock with it.
        let once = with(&[("VICTORY_WARM_ONCE", "1")]);
        assert!(once.once && once.lock);
    }
}
