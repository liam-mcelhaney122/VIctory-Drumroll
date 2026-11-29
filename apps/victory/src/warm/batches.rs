//! The processes of a warm step: started, listened to, and replaced when one ends badly.
//! Nothing here knows what a pipeline is or which files the step keeps; it is told what to
//! start and whom to tell (`warm.rs`).
//!
//! A process is given numbers and prints a line per pipeline as it goes ([`Line`]). One that
//! ends badly made the pipelines it reported; the next of its numbers is the one it ended on.

use std::io::{BufRead, BufReader};
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use super::memory::{Entered, Gate};
use super::plan::Verdict;
use super::timing;

/// What a process says of its work, a line each. Any other line (`at N` before each pipeline,
/// the host's own) only shows that the process is alive.
#[derive(Debug, PartialEq)]
pub(crate) enum Line {
    /// `made N MS THERE`: pipeline N took MS milliseconds; THERE is 1 if it has a host pipeline.
    Made { n: usize, ms: f64, there: bool },
    /// `probed N WORD`: what a load-only process found of pipeline N.
    Probed { n: usize, verdict: Verdict },
    /// `times name=value ...`: what the process spent, at its end.
    Times(Vec<(String, u64)>),
    /// `fingerprint HEX`: the fingerprint as the process itself works it out.
    Fingerprint(String),
}

impl Line {
    pub(crate) fn parse(line: &str) -> Option<Line> {
        let mut words = line.split(' ');
        match words.next()? {
            "made" => {
                let (n, ms, there) = (words.next()?, words.next()?, words.next()?);
                Some(Line::Made { n: n.parse().ok()?, ms: ms.parse().ok()?, there: there == "1" })
            }
            "probed" => {
                let (n, word) = (words.next()?, words.next()?);
                Some(Line::Probed { n: n.parse().ok()?, verdict: Verdict::from_word(word)? })
            }
            timing::TIMES => timing::parse_times(line).map(Line::Times),
            "fingerprint" => Some(Line::Fingerprint(words.next()?.to_owned())),
            _ => None,
        }
    }

    /// Whether the line reports one pipeline done.
    fn reports_a_pipeline(&self) -> bool {
        matches!(self, Line::Made { .. } | Line::Probed { .. })
    }
}

/// What the step itself can time of its processes, added up over a phase.
#[derive(Default)]
pub(crate) struct Clock {
    processes: AtomicU64,
    /// Starting them.
    spawn_us: AtomicU64,
    /// From before a process's start to its first line.
    first_line_us: AtomicU64,
    /// From a process's last line to the end of its output.
    tail_us: AtomicU64,
}

impl Clock {
    pub(crate) fn pairs(&self) -> [(&'static str, u64); 4] {
        [
            ("processes", self.processes.load(Ordering::Relaxed)),
            ("spawn_us", self.spawn_us.load(Ordering::Relaxed)),
            ("first_line_us", self.first_line_us.load(Ordering::Relaxed)),
            ("tail_us", self.tail_us.load(Ordering::Relaxed)),
        ]
    }
}

/// How a phase's processes are run.
pub(crate) struct Run<'a> {
    /// A process silent for longer is taken for hung and ended.
    pub longest: Duration,
    pub clock: &'a Clock,
    /// Passed before each start of [`run_batches`].
    pub gate: &'a dyn Gate,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Starts a process, timed.
fn started(run: &Run, start: impl FnOnce() -> Result<Child>) -> Result<(Child, Instant)> {
    let before = Instant::now();
    let process = start()?;
    run.clock.spawn_us.fetch_add(before.elapsed().as_micros() as u64, Ordering::Relaxed);
    run.clock.processes.fetch_add(1, Ordering::Relaxed);
    Ok((process, before))
}

/// Puts `all` in the library, `at_once` to a process and one process at a
/// time, so the library's file has one writer. `saved` hears of a process's
/// pipelines only when it ended well, which it does after its save; one
/// that dies saved nothing: the pipeline it died on is `bad` and the others
/// go to the next process. `progress` is told how many are saved or made
/// in the process now running, `other` a process's lines that are no pipeline. How many were made but not saved
/// (a process that ended badly after making all of its own: in the save).
#[allow(clippy::too_many_arguments)]
pub(crate) fn library_batches(
    all: &[usize],
    at_once: usize,
    run: &Run,
    start: impl Fn(&[usize]) -> Result<Child>,
    mut progress: impl FnMut(usize),
    mut other: impl FnMut(Line),
    mut saved: impl FnMut(&[usize]),
    mut bad: impl FnMut(usize, String),
) -> Result<usize> {
    let (mut committed, mut unsaved) = (0, 0);
    for chunk in all.chunks(at_once.max(1)) {
        let mut rest = chunk.to_vec();
        while !rest.is_empty() {
            let (process, since) = started(run, || start(&rest)).context("could not start a library process")?;
            let mut heard = 0;
            let outcome = child(process, since, run, |line| {
                if line.reports_a_pipeline() {
                    heard += 1;
                    progress(committed + heard);
                } else {
                    other(line);
                }
            })?;
            match outcome {
                None => {
                    saved(&rest);
                    committed += rest.len();
                    break;
                }
                Some((made, why)) if made < rest.len() => bad(rest.remove(made), why),
                Some((_, why)) => {
                    println!("a library process ended in its save: {why}");
                    unsaved += rest.len();
                    break;
                }
            }
        }
    }
    Ok(unsaved)
}

/// Runs `all` through processes of `at_once`, `jobs` of them at a time. `each` hears every line
/// a process reports; a process that ends badly had `bad` for the pipeline it ended on, and the
/// rest of its numbers go to a new one. A process that cannot be started ends the phase with
/// its error once those running have ended; nothing is `bad` for it.
pub(crate) fn run_batches(
    all: &[usize],
    jobs: usize,
    at_once: usize,
    run: &Run,
    start: impl Fn(&[usize]) -> Result<Child> + Sync,
    each: impl Fn(Line) + Sync,
    bad: impl Fn(usize, String) + Sync,
) -> Result<()> {
    let chunks: Vec<&[usize]> = all.chunks(at_once.max(1)).collect();
    let next = AtomicUsize::new(0);
    // Stop launching workers after a setup failure. In-flight workers can still report.
    let failure = OnceLock::new();
    let (longest, clock, gate) = (run.longest, run.clock, run.gate);
    std::thread::scope(|s| {
        for _ in 0..jobs.min(chunks.len()) {
            s.spawn(|| {
                let run = Run { longest, clock, gate };
                while let Some(&chunk) = chunks.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut rest = chunk;
                    while !rest.is_empty() {
                        if failure.get().is_some() {
                            return;
                        }
                        let outcome = {
                            let _inside = Entered::new(gate);
                            // (Another may have failed while this one waited at the gate.)
                            if failure.get().is_some() {
                                return;
                            }
                            started(&run, || start(rest))
                                .context("could not start warm worker")
                                .and_then(|(process, since)| child(process, since, &run, &each))
                        };
                        match outcome {
                            Ok(Some((made, why))) => {
                                let remaining = &rest[made.min(rest.len())..];
                                let Some((&n, after)) = remaining.split_first() else {
                                    break;
                                };
                                bad(n, why);
                                rest = after;
                            }
                            Ok(None) => break,
                            Err(error) => {
                                let _ = failure.set(error);
                                return;
                            }
                        }
                    }
                }
            });
        }
    });
    failure.into_inner().map_or(Ok(()), Err)
}

/// Listens to a process until its output ends, then waits for it. On abnormal exit, return the
/// number of pipelines reported before the failure and the exit reason.
fn child(mut process: Child, since: Instant, run: &Run, mut each: impl FnMut(Line)) -> Result<Option<(usize, String)>> {
    let Some(out) = process.stdout.take() else {
        let _ = process.kill();
        process.wait().context("warm worker stdout unavailable, failed to reap worker")?;
        anyhow::bail!("warm worker stdout unavailable");
    };
    let longest = run.longest;
    let process = Mutex::new(process);
    let (heard, over) = (Mutex::new(Instant::now()), AtomicBool::new(false));
    let hung = AtomicBool::new(false);
    let mut made = 0;
    let mut first = true;
    std::thread::scope(|s| {
        s.spawn(|| {
            while !over.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(500));
                if lock(&heard).elapsed() > longest {
                    hung.store(true, Ordering::Relaxed);
                    let _ = lock(&process).kill();
                    return;
                }
            }
        });
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            *lock(&heard) = Instant::now();
            if std::mem::take(&mut first) {
                run.clock.first_line_us.fetch_add(since.elapsed().as_micros() as u64, Ordering::Relaxed);
            }
            if let Some(line) = Line::parse(&line) {
                made += usize::from(line.reports_a_pipeline());
                each(line);
            }
        }
        run.clock.tail_us.fetch_add(lock(&heard).elapsed().as_micros() as u64, Ordering::Relaxed);
        over.store(true, Ordering::Relaxed);
    });
    let status = lock(&process).wait();
    let well = status.as_ref().is_ok_and(|s| s.success());
    if well {
        return Ok(None);
    }
    let why = if hung.load(Ordering::Relaxed) {
        format!("hung for {} s", longest.as_secs())
    } else {
        status.map_or_else(|e| e.to_string(), |s| format!("{s}"))
    };
    Ok(Some((made, why)))
}

#[cfg(test)]
mod tests {
    use super::super::memory::Open;
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    /// As the step makes them, unless a switch says otherwise.
    const AT_ONCE: usize = 40;

    fn plain(clock: &Clock) -> Run<'_> {
        Run { longest: Duration::from_secs(180), clock, gate: &Open }
    }

    fn fake_child(script: &str, stdout: Stdio) -> Result<Child> {
        let cmd = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
        Ok(Command::new(cmd)
            .args(["/d", "/c"])
            .raw_arg(script)
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(Stdio::null())
            .spawn()?)
    }

    #[test]
    fn a_process_line_is_read_or_left() {
        assert_eq!(Line::parse("made 7 3.50 1"), Some(Line::Made { n: 7, ms: 3.5, there: true }));
        assert_eq!(Line::parse("made 7 3.50 0"), Some(Line::Made { n: 7, ms: 3.5, there: false }));
        assert_eq!(Line::parse("probed 9 missing"), Some(Line::Probed { n: 9, verdict: Verdict::Missing }));
        assert_eq!(Line::parse("probed 9 in"), Some(Line::Probed { n: 9, verdict: Verdict::In }));
        assert_eq!(Line::parse("times creates=2"), Some(Line::Times(vec![("creates".to_owned(), 2)])));
        assert_eq!(Line::parse("fingerprint 29052ceff9eaa572"), Some(Line::Fingerprint("29052ceff9eaa572".to_owned())));
        for other in ["at 7", "made 7 3.5", "made x 3.5 1", "made 7 fast 1", "probed 9 perhaps", "probed 9", "", "timesaver", "fingerprint"] {
            assert_eq!(Line::parse(other), None, "{other:?}");
        }
    }

    #[test]
    fn library_processes_count_only_what_they_saved() {
        let starts = Mutex::new(Vec::new());
        let (mut saved, mut bad, mut heard, mut spent) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let clock = Clock::default();
        let unsaved = library_batches(
            &[1, 2, 3, 4, 5],
            3,
            &plain(&clock),
            |rest| {
                lock(&starts).push(rest.to_vec());
                match rest {
                    // Dies on 2 after making 1: nothing of it saved.
                    [1, 2, 3] => fake_child("echo made 1 1.0 1&exit /b 7", Stdio::piped()),
                    [1, 3] => fake_child("echo made 1 1.0 1&echo made 3 1.0 1&echo times stores=2", Stdio::piped()),
                    // Makes both, then fails in the save.
                    [4, 5] => fake_child("echo made 4 1.0 1&echo made 5 1.0 1&exit /b 3", Stdio::piped()),
                    _ => panic!("unexpected batch {rest:?}"),
                }
            },
            |count| heard.push(count),
            |line| spent.push(line),
            |these| saved.extend_from_slice(these),
            |n, _| bad.push(n),
        )
        .unwrap();
        assert_eq!(*lock(&starts), [vec![1, 2, 3], vec![1, 3], vec![4, 5]]);
        assert_eq!(saved, [1, 3], "only what a process that ended well saved");
        assert_eq!(bad, [2], "the pipeline a process died on");
        assert_eq!(unsaved, 2, "made by a process whose save failed");
        // The count starts again from what was saved when a process dies.
        assert_eq!(heard, [1, 1, 2, 3, 4]);
        // A process's last line is no pipeline: it is passed on and not counted.
        assert_eq!(spent, [Line::Times(vec![("stores".to_owned(), 2)])]);
        assert_eq!(clock.pairs()[0], ("processes", 3));
    }

    #[test]
    fn missing_executable_leaves_the_batch_pending() {
        let missing = std::env::temp_dir().join(format!("victory-missing-worker-{}.exe", std::process::id()));
        assert!(!missing.try_exists().unwrap());
        let starts = AtomicUsize::new(0);
        let done = Mutex::new(Vec::new());
        let bad = Mutex::new(Vec::new());
        let clock = Clock::default();
        let result = run_batches(
            &[7, 8, 9],
            1,
            AT_ONCE,
            &plain(&clock),
            |_| {
                starts.fetch_add(1, Ordering::Relaxed);
                Ok(Command::new(&missing).spawn()?)
            },
            |line| lock(&done).push(line),
            |n, _| lock(&bad).push(n),
        );
        assert_eq!(starts.load(Ordering::Relaxed), 1);
        assert!(lock(&done).is_empty());
        assert!(lock(&bad).is_empty());
        let error = result.unwrap_err();
        assert!(error.to_string().contains("start warm worker"));
        assert_eq!(error.downcast_ref::<std::io::Error>().unwrap().kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn missing_stdout_is_a_startup_failure() {
        let clock = Clock::default();
        let error = run_batches(
            &[1, 2],
            1,
            AT_ONCE,
            &plain(&clock),
            |_| fake_child("exit /b 0", Stdio::null()),
            |_| panic!("unexpected completion"),
            |_, _| panic!("unexpected bad pipeline"),
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains("stdout"));
    }

    #[test]
    fn worker_exit_records_the_failed_pipeline_and_resumes() {
        let done = Mutex::new(Vec::new());
        let bad = Mutex::new(Vec::new());
        let clock = Clock::default();
        run_batches(
            &[7, 8, 9],
            1,
            AT_ONCE,
            &plain(&clock),
            |rest| match rest {
                [7, 8, 9] => fake_child("echo made 7 3.5 1&exit /b 7", Stdio::piped()),
                [9] => fake_child("echo made 9 2.0 0", Stdio::piped()),
                _ => panic!("unexpected batch {rest:?}"),
            },
            |line| lock(&done).push(line),
            |n, why| lock(&bad).push((n, why)),
        )
        .unwrap();
        assert_eq!(
            *lock(&done),
            [Line::Made { n: 7, ms: 3.5, there: true }, Line::Made { n: 9, ms: 2.0, there: false }]
        );
        let bad = lock(&bad);
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0].0, 8);
        assert!(!bad[0].1.is_empty());
        assert_eq!(clock.pairs()[0], ("processes", 2));
    }

    /// The size of a process's share is the step's to choose.
    #[test]
    fn processes_take_as_many_as_they_are_given() {
        let starts = Mutex::new(Vec::new());
        let clock = Clock::default();
        run_batches(
            &[1, 2, 3, 4, 5],
            1,
            2,
            &plain(&clock),
            |rest| {
                lock(&starts).push(rest.to_vec());
                fake_child("exit /b 0", Stdio::piped())
            },
            |_| {},
            |_, _| panic!("unexpected bad pipeline"),
        )
        .unwrap();
        assert_eq!(*lock(&starts), [vec![1, 2], vec![3, 4], vec![5]]);
    }

    /// A load-only process's verdicts are passed on, and one it ended on has none.
    #[test]
    fn a_check_hears_verdicts_and_not_of_the_one_it_ended_on() {
        let heard = Mutex::new(Vec::new());
        let ended_on = Mutex::new(Vec::new());
        let clock = Clock::default();
        run_batches(
            &[4, 5, 6],
            1,
            AT_ONCE,
            &plain(&clock),
            |rest| match rest {
                [4, 5, 6] => fake_child("echo probed 4 in&exit /b 9", Stdio::piped()),
                [6] => fake_child("echo probed 6 missing&echo times loads=1", Stdio::piped()),
                _ => panic!("unexpected batch {rest:?}"),
            },
            |line| lock(&heard).push(line),
            |n, _| lock(&ended_on).push(n),
        )
        .unwrap();
        assert_eq!(
            *lock(&heard),
            [
                Line::Probed { n: 4, verdict: Verdict::In },
                Line::Probed { n: 6, verdict: Verdict::Missing },
                Line::Times(vec![("loads".to_owned(), 1)]),
            ]
        );
        assert_eq!(*lock(&ended_on), [5]);
    }

    /// A process silent for longer than allowed is ended and the pipeline it was on is bad.
    #[test]
    fn a_silent_process_is_ended() {
        let bad = Mutex::new(Vec::new());
        let clock = Clock::default();
        let run = Run { longest: Duration::from_millis(200), clock: &clock, gate: &Open };
        let ping = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\ping.exe");
        run_batches(
            &[3],
            1,
            AT_ONCE,
            &run,
            // Silent for about 20 s unless ended.
            |_| {
                Ok(Command::new(&ping)
                    .args(["-n", "20", "127.0.0.1"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()?)
            },
            |_| {},
            |n, why| lock(&bad).push((n, why)),
        )
        .unwrap();
        // (ping prints lines of its own, about one a second: none within 200 ms of another
        // after its first, so it is ended well before its 20 s.)
        assert_eq!(lock(&bad).len(), 1);
        assert_eq!(lock(&bad)[0].0, 3);
    }

    #[test]
    fn startup_failure_preserves_another_workers_completion() {
        // Hold the failed start until its peer has reported the only key in its chunk.
        let keys: Vec<_> = (0..=AT_ONCE).collect();
        let (confirmed, received) = std::sync::mpsc::channel();
        let received = Mutex::new(received);
        let clock = Clock::default();
        let error = run_batches(
            &keys,
            2,
            AT_ONCE,
            &plain(&clock),
            |chunk| {
                if chunk[0] == 0 {
                    assert_eq!(lock(&received).recv_timeout(Duration::from_secs(5)).unwrap(), AT_ONCE);
                    anyhow::bail!("worker unavailable")
                }
                fake_child(&format!("echo made {AT_ONCE} 1 1"), Stdio::piped())
            },
            |line| {
                if let Line::Made { n, .. } = line {
                    confirmed.send(n).unwrap();
                }
            },
            |_, _| panic!("unexpected bad pipeline"),
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains("worker unavailable"));
    }
}
