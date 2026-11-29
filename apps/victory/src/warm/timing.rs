//! Where a warm step's time goes (`VICTORY_WARM_TIMING=1`): each process says at its end what
//! it spent (a `times` line), and the step adds those up into one `warm-timing` line per phase.
//!
//! A `warm-timing` line is `name=value` words. Sums of microseconds (`*_us` in the processes'
//! lines) are shown as milliseconds (`*_ms`), bytes as MB. They are sums over processes: with
//! four processes at once a phase's sums can come to four times its `wall_s`.
//!
//! - `wall_s`, `pipelines`: the phase as the step saw it.
//! - `processes`, `spawn_ms` (starting them), `first_line_ms` (from the start of a process to
//!   its first line: the program loaded, its settings read, the book read, and with
//!   `host_ms` the device made), `tail_ms` (from its last line to its end), `gate_wait_ms`
//!   and `gate_waits` (waiting for memory, `VICTORY_WARM_JOBS_BY_MEMORY=1`).
//! - From the processes: `setup_ms`, `host_ms` (the device), `book_ms` (the book's files read),
//!   `made_ms` (every pipeline, all of it), of which `translate_ms` (translations from the cache
//!   or made: `translations_cached`, `translations_made`), `load_ms`/`loads` (asking the
//!   library, found or not), `part_load_ms`/`part_loads`, `create_ms`/`creates` (the driver's
//!   compile), `store_ms`/`stores`; then `open_ms` (the library's file opened), `save_ms` (a
//!   library process's save, of which `serialise_ms` and `serialised_mb`), `part_save_ms`,
//!   `commit_ms` (waiting for the driver's commit). What is left of `made_ms` is root
//!   signatures, descriptions and the lines themselves.
//! - A process's memory at its end: `commit_peak_mb` (the most each had committed, added up:
//!   divide by `processes`), `commit_peak_most_mb` and `memory_peak_most_mb` (the largest one's
//!   commit and physical memory). Words with `_most_` or `_worst_` are the largest of their
//!   kind, not sums.
//! - `fingerprints_told`, `fingerprints_differing`: processes that told their own fingerprint,
//!   and those whose fingerprint is another than the step's (must be none).
//! - `disk_*`: the drive meanwhile (`disk.rs`).

use std::collections::BTreeMap;
use std::fmt::Write;
use std::time::Duration;

/// The first word of the line a process ends with.
pub(crate) const TIMES: &str = "times";

/// A process's line: `times name=value ...`.
pub(crate) fn times_line(pairs: &[(&str, u64)]) -> String {
    let mut line = String::from(TIMES);
    for (name, value) in pairs {
        let _ = write!(line, " {name}={value}");
    }
    line
}

/// [`times_line`] read back; words that are no `name=number` are left out.
pub(crate) fn parse_times(line: &str) -> Option<Vec<(String, u64)>> {
    let rest = line.strip_prefix(TIMES)?;
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    Some(
        rest.split(' ')
            .filter_map(|pair| {
                let (name, value) = pair.split_once('=')?;
                Some((name.to_owned(), value.parse().ok()?))
            })
            .collect(),
    )
}

/// What the processes of a phase spent, added up by name.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Sums(BTreeMap<String, u64>);

impl Sums {
    pub(crate) fn add<S: AsRef<str>>(&mut self, pairs: &[(S, u64)]) {
        for (name, value) in pairs {
            let name = name.as_ref();
            let so_far = self.0.entry(name.to_owned()).or_insert(0);
            // The largest of its kind is kept, not added up.
            if name.contains("_most_") || name.contains("_worst_") {
                *so_far = (*so_far).max(*value);
            } else {
                *so_far += value;
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn get(&self, name: &str) -> u64 {
        self.0.get(name).copied().unwrap_or(0)
    }
}

/// A phase's line. None of the launcher's progress lines (`play_launcher.rs` `progress`): it
/// starts with `warm-timing` and holds only `name=value` words.
pub(crate) fn phase_line(phase: &str, wall: Duration, pipelines: usize, sums: &Sums) -> String {
    let mut line = format!("warm-timing phase={phase} wall_s={:.1} pipelines={pipelines}", wall.as_secs_f64());
    for (name, &value) in &sums.0 {
        let _ = if let Some(stem) = name.strip_suffix("_us") {
            write!(line, " {stem}_ms={}", value / 1000)
        } else if let Some(stem) = name.strip_suffix("_bytes") {
            write!(line, " {stem}_mb={}", value >> 20)
        } else {
            write!(line, " {name}={value}")
        };
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_line_comes_back_as_it_went() {
        let line = times_line(&[("create_us", 1_250_000), ("creates", 40)]);
        assert_eq!(line, "times create_us=1250000 creates=40");
        assert_eq!(parse_times(&line), Some(vec![("create_us".to_owned(), 1_250_000), ("creates".to_owned(), 40)]));
        assert_eq!(parse_times("times"), Some(Vec::new()));
        assert_eq!(parse_times("times a=1 junk b=x c=3"), Some(vec![("a".to_owned(), 1), ("c".to_owned(), 3)]));
        assert_eq!(parse_times("timeshare a=1"), None);
        assert_eq!(parse_times("made 3 1.0 1"), None);
    }

    #[test]
    fn processes_add_up_by_name() {
        let mut sums = Sums::default();
        sums.add(&[("create_us", 1000u64), ("creates", 2)]);
        sums.add(&[("create_us".to_owned(), 500u64), ("serialised_bytes".to_owned(), 3 << 20)]);
        assert_eq!((sums.get("create_us"), sums.get("creates"), sums.get("nothing")), (1500, 2, 0));
        // The largest of its kind is not a sum.
        let mut most = Sums::default();
        most.add(&[("commit_peak_most_bytes", 5u64), ("disk_read_worst_us", 9), ("commit_peak_bytes", 5)]);
        most.add(&[("commit_peak_most_bytes", 3u64), ("disk_read_worst_us", 12), ("commit_peak_bytes", 3)]);
        assert_eq!(
            (most.get("commit_peak_most_bytes"), most.get("disk_read_worst_us"), most.get("commit_peak_bytes")),
            (5, 12, 8)
        );
        let line = phase_line("make", Duration::from_millis(12_340), 51, &sums);
        assert_eq!(line, "warm-timing phase=make wall_s=12.3 pipelines=51 create_ms=1 creates=2 serialised_mb=3");
    }

    /// The words the launcher takes for progress are in no timing line.
    #[test]
    fn a_phase_line_is_no_line_the_launcher_reads() {
        let mut sums = Sums::default();
        sums.add(&[("processes", 83u64), ("first_line_us", 9_000_000), ("made_us", 5), ("part_loads", 7)]);
        let line = phase_line("library", Duration::from_secs(70), 3255, &sums);
        for words in [" of ", " made in ", " in the library, ", " pipelines known, ", " shaders in the cache, ", " to make"] {
            assert!(!line.contains(words), "{line:?} holds {words:?}");
        }
        assert!(line.starts_with("warm-timing ") && !line.ends_with(" to put in the pipeline library"));
        assert!(line.split(' ').skip(1).all(|word| word.split_once('=').is_some()), "{line}");
    }
}
