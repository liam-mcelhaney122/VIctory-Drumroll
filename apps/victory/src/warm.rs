//! `victory warm`: host pipelines made ahead of a run (`known_pipelines`), in
//! processes of their own: a compiler that crashes or hangs costs one pipeline.
//!
//! Then they are put in the host pipeline library a run loads from
//! (`cache\pipelines\host-pipelines.bin`): the workers' own libraries are
//! never saved (they are not told the folder), so before this a run after a
//! warm-up found its pipelines only in the driver's cache and made them again
//! (made 1,606 and loaded 499 in the first run after a new translation, runs
//! `rootcb-ab`, `rootcb-ab2` on fast/rootcb). The library's file has one
//! writer at a time: processes of [`LIBRARY_AT_ONCE`] pipelines one after
//! another, each loading the library, adding its own and saving it (as a run
//! does at its end). `warm-library.txt` lists, by fingerprint, what such a
//! process saved.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use victory_hle::known_pipelines as known;

/// Pipelines a process makes before another takes its place: the compiler's
/// and the translations' memory goes with it.
const AT_ONCE: usize = 40;
/// A pipeline that takes longer is taken for one the compiler hangs on.
const LONGEST: Duration = Duration::from_secs(180);

/// Pipelines a library process adds before it saves the library and the
/// next takes its place: what a process that dies made is lost, and each
/// save writes the whole library again (about 300 MB for 2,600 pipelines).
const LIBRARY_AT_ONCE: usize = 500;

/// As the runs count one that takes long.
const SLOW_MS: f64 = 1000.0;

fn folder() -> Result<PathBuf> {
    let cfg = victory_core::Config::load()?;
    Ok(cfg.cache_subdir("shaders")?.with_file_name("pipelines"))
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    jobs: Option<usize>,
    limit: Option<usize>,
    again: bool,
    used: bool,
    plan: bool,
    these: Option<String>,
    library: bool,
) -> Result<()> {
    let dir = folder()?;
    if let Some(these) = these {
        return make(&dir, &these, library);
    }
    let began = Instant::now();
    victory_hle::known_pipelines::use_translations(dir.with_file_name("shaders"));
    let fingerprint = known::fingerprint();
    let done_file = dir.join("warm-done.txt");
    let bad_file = dir.join("warm-bad.txt");
    let library_file = dir.join("warm-library.txt");
    let keys = known::keys(&dir);
    let listed = std::fs::read_to_string(&done_file).unwrap_or_default();
    let done = listed_under(&listed, &fingerprint);
    let listed_library = std::fs::read_to_string(&library_file).unwrap_or_default();
    let in_library = listed_under(&listed_library, &fingerprint);
    let bad = std::fs::read_to_string(&bad_file).unwrap_or_default();
    let bad: HashSet<&str> = bad.lines().filter_map(|l| l.split(' ').next()).collect();
    let early = std::fs::read_to_string(dir.join("early-pipelines.txt")).unwrap_or_default();
    let mut early: HashSet<&str> = early.lines().collect();
    // Under `VICTORY_TITLE_ROOTS`: a title pipeline an earlier run drew with in one root layout
    // is wanted in the layouts this run binds by (its key there is another), and the run starts
    // it early by that key, so the early list gets it too.
    if used
        && let Some(forms) = known::forms(&dir)
        && forms.len() == keys.len()
    {
        let both = known::both_forms();
        let drawn: HashSet<u64> = (0..keys.len()).filter(|&n| early.contains(keys[n].as_str())).map(|n| forms[n].0).collect();
        let before = early.len();
        for n in 0..keys.len() {
            if (both || forms[n].1) && drawn.contains(&forms[n].0) {
                early.insert(keys[n].as_str());
            }
        }
        if early.len() > before {
            println!("{} keys of the other root layout's forms added to the early list", early.len() - before);
            if !plan {
                let mut lines: Vec<&str> = early.iter().copied().filter(|l| !l.is_empty()).collect();
                lines.sort_unstable();
                std::fs::write(dir.join("early-pipelines.txt"), lines.join("\n"))?;
            }
        }
    }
    // Those earlier runs drew with first, the others in no order (by key).
    let wanted = |have: &HashSet<&str>| {
        let mut these: Vec<usize> = (0..keys.len())
            .filter(|&n| {
                let key = keys[n].as_str();
                (again || !have.contains(key)) && !bad.contains(key) && (!used || early.contains(key))
            })
            .collect();
        these.sort_by_key(|&n| (!early.contains(keys[n].as_str()), &keys[n]));
        these.truncate(limit.unwrap_or(usize::MAX));
        these
    };
    let all = wanted(&done);
    let store = wanted(&in_library);
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let jobs = jobs.unwrap_or(cores * 2 / 3).max(1);
    println!(
        "{} pipelines known, {} made before ({fingerprint}), {} bad; {} to make, {jobs} processes",
        keys.len(),
        done.len(),
        bad.len(),
        all.len()
    );
    println!("{} to put in the pipeline library", store.len());
    if plan {
        println!("translation {}", known::translation_key());
        return Ok(());
    }
    let every = crate::progress_every();
    let state = Mutex::new((Vec::<f64>::new(), 0usize, 0usize));
    let done_out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(&done_file)?);
    // (Read back by the runs: these are made beside the others, not before.)
    let slow_out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(dir.join("slow-pipelines.txt"))?);
    let bad_out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(&bad_file)?);
    let new_bad = Mutex::new(HashSet::new());
    run_batches(
        &all,
        jobs,
        |these| start_worker(these, false),
        |n, ms, there| {
            if ms >= SLOW_MS {
                let _ = writeln!(lock(&slow_out), "\n{} {ms:.0}", keys[n]);
            }
            let mut state = lock(&state);
            state.0.push(ms);
            state.1 += usize::from(!there);
            let count = state.0.len();
            if count.is_multiple_of(every) {
                println!("{count} of {}, {:.0} s", all.len(), began.elapsed().as_secs_f64());
            }
            drop(state);
            let _ = writeln!(lock(&done_out), "{fingerprint} {}", keys[n]);
        },
        |n, why| {
            println!("pipeline {n} {}: {why}", keys[n]);
            let _ = writeln!(lock(&bad_out), "{} {why}", keys[n]);
            lock(&state).2 += 1;
            lock(&new_bad).insert(n);
        },
    )?;
    let (mut times, refused, crashed) = state.into_inner().unwrap_or_else(|e| e.into_inner());
    times.sort_by(f64::total_cmp);
    let at = |q: f64| times.get((times.len() as f64 * q) as usize).copied().unwrap_or(0.0);
    println!(
        "{} made in {:.0} s ({refused} have no host pipeline, {crashed} ended their process); ms each: median {:.1}, p90 {:.1}, p99 {:.1}, most {:.0}, sum {:.0} s",
        times.len(),
        began.elapsed().as_secs_f64(),
        at(0.5),
        at(0.9),
        at(0.99),
        times.last().copied().unwrap_or(0.0),
        times.iter().sum::<f64>() / 1e3
    );
    let new_bad = new_bad.into_inner().unwrap_or_else(|e| e.into_inner());
    let store: Vec<usize> = store.into_iter().filter(|n| !new_bad.contains(n)).collect();
    if store.is_empty() {
        return Ok(());
    }
    let stored_from = Instant::now();
    let mut library_out = std::fs::OpenOptions::new().create(true).append(true).open(&library_file)?;
    let mut bad_out = bad_out.into_inner().unwrap_or_else(|e| e.into_inner());
    let mut kept = 0;
    let unsaved = library_batches(
        &store,
        LIBRARY_AT_ONCE,
        |these| start_worker(these, true),
        |count| {
            if count.is_multiple_of(every) {
                println!("{count} of {} in the library, {:.0} s", store.len(), stored_from.elapsed().as_secs_f64());
            }
        },
        |saved| {
            for &n in saved {
                let _ = writeln!(library_out, "{fingerprint} {}", keys[n]);
            }
            kept += saved.len();
        },
        |n, why| {
            println!("pipeline {n} {}: {why}", keys[n]);
            let _ = writeln!(bad_out, "{} {why}", keys[n]);
        },
    )?;
    println!(
        "{kept} in the library in {:.0} s ({unsaved} not saved)",
        stored_from.elapsed().as_secs_f64()
    );
    if unsaved > 0 {
        anyhow::bail!("{unsaved} pipelines were made but the library could not be saved with them");
    }
    Ok(())
}

/// The keys a list of `fingerprint key` lines holds under `fingerprint`.
fn listed_under<'a>(text: &'a str, fingerprint: &str) -> HashSet<&'a str> {
    text.lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(of, _)| *of == fingerprint)
        .map(|(_, key)| key.trim_end())
        .collect()
}

/// Puts `all` in the library, `at_once` to a process and one process at a
/// time, so the library's file has one writer. `saved` hears of a process's
/// pipelines only when it ended well, which it does after its save; one
/// that dies saved nothing: the pipeline it died on is `bad` and the others
/// go to the next process. `progress` is told how many are saved or made
/// in the process now running. How many were made but not saved (a process
/// that ended badly after making all of its own: in the save).
fn library_batches(
    all: &[usize],
    at_once: usize,
    start: impl Fn(&[usize]) -> Result<Child>,
    mut progress: impl FnMut(usize),
    mut saved: impl FnMut(&[usize]),
    mut bad: impl FnMut(usize, String),
) -> Result<usize> {
    let (mut committed, mut unsaved) = (0, 0);
    for chunk in all.chunks(at_once.max(1)) {
        let mut rest = chunk.to_vec();
        while !rest.is_empty() {
            let process = start(&rest).context("could not start a library process")?;
            let mut heard = 0;
            let outcome = child(process, |_, _, _| {
                heard += 1;
                progress(committed + heard);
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

fn run_batches(
    all: &[usize],
    jobs: usize,
    start: impl Fn(&[usize]) -> Result<Child> + Sync,
    each: impl Fn(usize, f64, bool) + Sync,
    bad: impl Fn(usize, String) + Sync,
) -> Result<()> {
    let chunks: Vec<&[usize]> = all.chunks(AT_ONCE).collect();
    let next = AtomicUsize::new(0);
    // Stop launching workers after a setup failure. In-flight workers can still report.
    let failure = OnceLock::new();
    std::thread::scope(|s| {
        for _ in 0..jobs.min(chunks.len()) {
            s.spawn(|| {
                while let Some(&chunk) = chunks.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut rest = chunk;
                    while !rest.is_empty() {
                        if failure.get().is_some() {
                            return;
                        }
                        let outcome = start(rest)
                            .context("could not start warm worker")
                            .and_then(|process| child(process, &each));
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

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A process that makes `these` (with `library`: and saves them in the
/// library).
fn start_worker(these: &[usize], library: bool) -> Result<Child> {
    use std::os::windows::process::CommandExt;
    const IDLE_PRIORITY_CLASS: u32 = 0x40;
    let exe = std::env::current_exe().context("could not locate the warm worker executable")?;
    let list: Vec<String> = these.iter().map(usize::to_string).collect();
    Command::new(&exe)
        .args(["warm", "--these", &list.join(",")])
        .args(library.then_some("--library"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(IDLE_PRIORITY_CLASS)
        .spawn()
        .with_context(|| format!("could not spawn {}", exe.display()))
}

/// On abnormal exit, return the number of reports before the failure and the exit reason.
fn child(mut process: Child, mut each: impl FnMut(usize, f64, bool)) -> Result<Option<(usize, String)>> {
    let Some(out) = process.stdout.take() else {
        let _ = process.kill();
        process.wait().context("warm worker stdout unavailable, failed to reap worker")?;
        anyhow::bail!("warm worker stdout unavailable");
    };
    let process = Mutex::new(process);
    let (heard, over) = (Mutex::new(Instant::now()), AtomicBool::new(false));
    let hung = AtomicBool::new(false);
    let mut made = 0;
    std::thread::scope(|s| {
        s.spawn(|| {
            while !over.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(500));
                if lock(&heard).elapsed() > LONGEST {
                    hung.store(true, Ordering::Relaxed);
                    let _ = lock(&process).kill();
                    return;
                }
            }
        });
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            *lock(&heard) = Instant::now();
            let mut words = line.split(' ');
            if words.next() == Some("made")
                && let (Some(n), Some(ms), Some(there)) = (words.next(), words.next(), words.next())
                && let (Ok(n), Ok(ms)) = (n.parse(), ms.parse())
            {
                made += 1;
                each(n, ms, there == "1");
            }
        }
        over.store(true, Ordering::Relaxed);
    });
    let status = lock(&process).wait();
    let well = status.as_ref().is_ok_and(|s| s.success());
    if well {
        return Ok(None);
    }
    let why = if hung.load(Ordering::Relaxed) {
        format!("hung for {} s", LONGEST.as_secs())
    } else {
        status.map_or_else(|e| e.to_string(), |s| format!("{s}"))
    };
    Ok(Some((made, why)))
}

/// What such a process does. With `library`, the pipelines go through the
/// library a run loads from (loaded when there, else made, mostly from the
/// driver's cache the workers filled, and stored), which is saved at the end;
/// the process ends with failure when the save did not happen.
fn make(dir: &Path, these: &str, library: bool) -> Result<()> {
    let these: Vec<usize> = these.split(',').map(|n| n.parse().context("--these")).collect::<Result<_>>()?;
    let cfg = victory_core::Config::load()?;
    victory_hle::known_pipelines::use_translations(cfg.cache_subdir("shaders")?);
    if library {
        known::use_library(dir.to_owned());
    }
    let mut out = std::io::stdout();
    known::make(dir, &these, |n, came| {
        let told = match came {
            None => writeln!(out, "at {n}"),
            Some((ms, there)) => writeln!(out, "made {n} {ms:.2} {}", u8::from(there)),
        };
        if told.and_then(|()| out.flush()).is_err() {
            // Whoever asked is gone.
            std::process::exit(1);
        }
    });
    if library {
        let saved = known::save_library();
        let _ = out.flush();
        std::process::exit(if saved { 0 } else { 3 });
    }
    // The driver re-optimises what was just made on its background
    // threads: ask it to commit that before the process ends (perf/main
    // cf83fc5a5), so the run finds it done.
    victory_hle::background::commit_made(Duration::from_secs(60));
    // Without what a run's end does (nothing to save, the host's threads).
    let _ = out.flush();
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;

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
    fn the_lists_are_read_by_fingerprint() {
        let text = "aa k1\nbb k2\naa k3 \n\nnot-a-line\n";
        let mut got: Vec<_> = listed_under(text, "aa").into_iter().collect();
        got.sort();
        assert_eq!(got, ["k1", "k3"]);
        assert!(listed_under(text, "cc").is_empty());
    }

    #[test]
    fn library_processes_count_only_what_they_saved() {
        let starts = Mutex::new(Vec::new());
        let (mut saved, mut bad, mut heard) = (Vec::new(), Vec::new(), Vec::new());
        let unsaved = library_batches(
            &[1, 2, 3, 4, 5],
            3,
            |rest| {
                lock(&starts).push(rest.to_vec());
                match rest {
                    // Dies on 2 after making 1: nothing of it saved.
                    [1, 2, 3] => fake_child("echo made 1 1.0 1&exit /b 7", Stdio::piped()),
                    [1, 3] => fake_child("echo made 1 1.0 1&echo made 3 1.0 1", Stdio::piped()),
                    // Makes both, then fails in the save.
                    [4, 5] => fake_child("echo made 4 1.0 1&echo made 5 1.0 1&exit /b 3", Stdio::piped()),
                    _ => panic!("unexpected batch {rest:?}"),
                }
            },
            |count| heard.push(count),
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
    }

    #[test]
    fn missing_executable_leaves_the_batch_pending() {
        let missing = std::env::temp_dir().join(format!("victory-missing-worker-{}.exe", std::process::id()));
        assert!(!missing.try_exists().unwrap());
        let starts = AtomicUsize::new(0);
        let done = Mutex::new(Vec::new());
        let bad = Mutex::new(Vec::new());
        let result = run_batches(
            &[7, 8, 9],
            1,
            |_| {
                starts.fetch_add(1, Ordering::Relaxed);
                Ok(Command::new(&missing).spawn()?)
            },
            |n, _, _| lock(&done).push(n),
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
        let error = run_batches(
            &[1, 2],
            1,
            |_| fake_child("exit /b 0", Stdio::null()),
            |_, _, _| panic!("unexpected completion"),
            |_, _| panic!("unexpected bad pipeline"),
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains("stdout"));
    }

    #[test]
    fn worker_exit_records_the_failed_pipeline_and_resumes() {
        let done = Mutex::new(Vec::new());
        let bad = Mutex::new(Vec::new());
        run_batches(
            &[7, 8, 9],
            1,
            |rest| match rest {
                [7, 8, 9] => fake_child("echo made 7 3.5 1&exit /b 7", Stdio::piped()),
                [9] => fake_child("echo made 9 2.0 0", Stdio::piped()),
                _ => panic!("unexpected batch {rest:?}"),
            },
            |n, ms, there| lock(&done).push((n, ms, there)),
            |n, why| lock(&bad).push((n, why)),
        )
        .unwrap();
        assert_eq!(*lock(&done), [(7, 3.5, true), (9, 2.0, false)]);
        let bad = lock(&bad);
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0].0, 8);
        assert!(!bad[0].1.is_empty());
    }

    #[test]
    fn startup_failure_preserves_another_workers_completion() {
        // Hold the failed start until its peer has reported the only key in its chunk.
        let keys: Vec<_> = (0..=AT_ONCE).collect();
        let (confirmed, received) = std::sync::mpsc::channel();
        let received = Mutex::new(received);
        let error = run_batches(
            &keys,
            2,
            |chunk| {
                if chunk[0] == 0 {
                    assert_eq!(lock(&received).recv_timeout(Duration::from_secs(5)).unwrap(), AT_ONCE);
                    anyhow::bail!("worker unavailable")
                }
                fake_child(&format!("echo made {AT_ONCE} 1 1"), Stdio::piped())
            },
            |n, _, _| confirmed.send(n).unwrap(),
            |_, _| panic!("unexpected bad pipeline"),
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains("worker unavailable"));
    }
}
