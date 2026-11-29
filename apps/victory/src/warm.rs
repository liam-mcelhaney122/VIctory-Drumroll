//! `victory warm`: host pipelines made ahead of a run (`known_pipelines`), in
//! processes of their own: a compiler that crashes or hangs costs one pipeline.
//!
//! Then they are put in the host pipeline library a run loads from
//! (`cache\pipelines\host-pipelines.bin`): the workers' own libraries are
//! never saved (they are not told the folder), so before this a run after a
//! warm-up found its pipelines only in the driver's cache and made them again
//! (made 1,606 and loaded 499 in the first run after a new translation, runs
//! `rootcb-ab`, `rootcb-ab2` on fast/rootcb). The library's file has one
//! writer at a time: processes of `library_at_once` pipelines one after
//! another, each loading the library, adding its own and saving it (as a run
//! does at its end). `warm-library.txt` lists, by fingerprint, what such a
//! process saved.
//!
//! Where what is:
//! - `plan.rs`: what is to make, from the text of the list files (no file, no process);
//! - `batches.rs`: the processes, started, listened to and replaced;
//! - `tuning.rs`: the figures and switches (`VICTORY_WARM_*`), all at their old values unset;
//! - `timing.rs`, `disk.rs`, `memory.rs`: the timing lines, what the drive did meanwhile, and
//!   the gate by memory, all behind switches;
//! - here: the step (the files, the two phases, the lines printed) and what one of its
//!   processes does.
//!
//! Behind switches, each off unless set (`tuning.rs` has the table):
//! - `VICTORY_WARM_ONCE=1`: a making process keeps what it compiled as a part (its own library
//!   serialised into `warm-parts\`), and the library process loads each pipeline from its part
//!   and stores it instead of compiling it a second time. A pipeline whose part does not load
//!   is compiled as before.
//! - `VICTORY_WARM_VERIFY=1`: what is in the library is found by loading every pipeline of the
//!   step from the library's file in load-only processes, as a run of this build would; the
//!   lists are written as before and not read. What does not load is to make.
//! - `VICTORY_WARM_JOBS_BY_MEMORY=1`, `VICTORY_WARM_TIMING=1`, `VICTORY_WARM_LOCK=1`.

mod batches;
mod disk;
mod memory;
mod plan;
mod timing;
mod tuning;

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use victory_hle::known_pipelines as known;

use batches::{Clock, Line, Run, lock};
use memory::Gate;
use plan::Verdict;
use timing::Sums;
use tuning::{SLOW_MS, Tuning};

/// The folder, beside the library, of the parts the making processes keep
/// (`VICTORY_WARM_ONCE=1`).
const PARTS_FOLDER: &str = "warm-parts";
/// Held open, shared with nobody, by a step that makes (`VICTORY_WARM_LOCK=1`).
const LOCK_FILE: &str = "warm.lock";
/// A process is given its numbers on its command line, which Windows ends at 32,767
/// characters: at six a number, no more than this many to one process.
const MOST_TO_A_PROCESS: usize = 4000;

/// What `victory warm` was asked on its command line.
pub struct Args {
    pub jobs: Option<usize>,
    pub limit: Option<usize>,
    pub again: bool,
    pub used: bool,
    pub plan: bool,
    /// (What the processes the step starts are given, with the four below.)
    pub these: Option<String>,
    pub library: bool,
    pub part: Option<PathBuf>,
    pub parts: Option<PathBuf>,
    pub probe: bool,
}

/// What one of the step's processes is for.
#[derive(Debug, Clone, PartialEq)]
enum Role {
    /// Makes its pipelines so that the driver's cache on disk has them; with `part`, also
    /// keeps them as a part there.
    Driver { part: Option<PathBuf> },
    /// Puts its pipelines in the library a run loads from and saves it; with `parts`, loads
    /// from the parts in that folder what the library does not hold.
    Library { parts: Option<PathBuf> },
    /// Loads its pipelines from the library and says which it found; makes and writes nothing.
    Probe,
}

impl Role {
    fn of(args: &Args) -> Role {
        if args.probe {
            Role::Probe
        } else if args.library {
            Role::Library { parts: args.parts.clone() }
        } else {
            Role::Driver { part: args.part.clone() }
        }
    }

    /// What a process of this role is given after its numbers.
    fn arguments(&self) -> Vec<std::ffi::OsString> {
        match self {
            Role::Driver { part: None } => Vec::new(),
            Role::Driver { part: Some(part) } => vec!["--part".into(), part.into()],
            Role::Library { parts: None } => vec!["--library".into()],
            Role::Library { parts: Some(parts) } => vec!["--library".into(), "--parts".into(), parts.into()],
            Role::Probe => vec!["--probe".into()],
        }
    }
}

/// The files of a step, all in the pipelines folder.
struct Files {
    done: PathBuf,
    library: PathBuf,
    bad: PathBuf,
    early: PathBuf,
    slow: PathBuf,
}

impl Files {
    fn of(dir: &Path) -> Files {
        Files {
            done: dir.join("warm-done.txt"),
            library: dir.join("warm-library.txt"),
            bad: dir.join("warm-bad.txt"),
            early: dir.join("early-pipelines.txt"),
            slow: dir.join("slow-pipelines.txt"),
        }
    }
}

fn folder() -> Result<PathBuf> {
    let cfg = victory_core::Config::load()?;
    Ok(cfg.cache_subdir("shaders")?.with_file_name("pipelines"))
}

fn text(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap_or_default()
}

fn appended(file: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().create(true).append(true).open(file)
}

pub fn run(args: Args) -> Result<()> {
    let dir = folder()?;
    let tuning = Tuning::from_env();
    match &args.these {
        Some(these) => make(&dir, these, &Role::of(&args), &tuning),
        None => step(&dir, &args, &tuning),
    }
}

/// With `VICTORY_WARM_TIMING=1`: the drive's own reads and writes timed while a phase runs
/// (`disk.rs`), read from the book and written to a file of the step's in the same folder.
fn watch_disk(dir: &Path, tuning: &Tuning) -> Option<disk::Probe> {
    tuning.timing.then(|| {
        disk::Probe::start(dir.join("known-shaders.bin"), dir.join("warm-disk-probe.tmp"), Duration::from_secs(1))
    })
}

/// The step: what is to make, the making processes, the library processes.
fn step(dir: &Path, args: &Args, tuning: &Tuning) -> Result<()> {
    let began = Instant::now();
    // (A plan writes nothing and may be asked while a step runs.)
    let _alone = if tuning.lock && !args.plan { Some(alone(dir)?) } else { None };
    known::use_translations(dir.with_file_name("shaders"));
    let fingerprint = known::fingerprint();
    let files = Files::of(dir);
    let keys = known::keys(dir);
    let listed = text(&files.done);
    let done = plan::listed_under(&listed, &fingerprint);
    let listed_library = text(&files.library);
    let in_library = plan::listed_under(&listed_library, &fingerprint);
    let bad_listed = text(&files.bad);
    let bad = plan::bad_keys(&bad_listed);
    let early_listed = text(&files.early);
    let mut early = plan::early_keys(&early_listed);
    // Under `VICTORY_TITLE_ROOTS`: a title pipeline an earlier run drew with in one root layout
    // is wanted in the layouts this run binds by (its key there is another), and the run starts
    // it early by that key, so the early list gets it too.
    if args.used
        && let Some(forms) = known::forms(dir)
        && forms.len() == keys.len()
    {
        let added = plan::other_forms(&keys, &forms, &early, known::both_forms());
        if !added.is_empty() {
            early.extend(added.iter().copied());
            println!("{} keys of the other root layout's forms added to the early list", added.len());
            if !args.plan {
                std::fs::write(&files.early, plan::early_text(&early))?;
            }
        }
    }
    let ask = plan::Ask { keys: &keys, bad: &bad, early: &early, again: args.again, used: args.used, limit: args.limit };
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let jobs = args.jobs.unwrap_or(cores * 2 / 3).max(1);
    // With `--again` everything is made whatever is there: nothing to check.
    let (planned, made_before) = if tuning.verify && !args.again {
        let candidates = ask.candidates();
        let checking = Instant::now();
        let (verdicts, sums) = check(dir, &candidates, jobs, tuning, &fingerprint)?;
        let (found, checked) = plan::from_check(&candidates, &verdicts, args.limit);
        println!(
            "warm-verify asked={} in_library={} missing={} mixed={} unkept={} no_host_pipeline={} unanswered={} seconds={:.1}",
            candidates.len(),
            checked.present,
            checked.missing,
            checked.mixed,
            checked.unkept,
            checked.no_host_pipeline,
            checked.unanswered,
            checking.elapsed().as_secs_f64()
        );
        if tuning.timing {
            println!("{}", timing::phase_line("verify", checking.elapsed(), candidates.len(), &sums));
        }
        (found, checked.present)
    } else {
        (plan::from_lists(&ask, &done, &in_library), done.len())
    };
    println!("{}", plan::first_line(keys.len(), made_before, &fingerprint, bad.len(), planned.make.len(), jobs));
    println!("{}", plan::store_line(planned.store.len()));
    if tuning.timing {
        // Which half of the fingerprint a change is in, and what there is to work with.
        let (translation, driver, host) = known::fingerprint_parts();
        let (commit, physical) = known::free_memory().unwrap_or((0, 0));
        println!(
            "warm-timing phase=plan fingerprint={fingerprint} translation={translation} driver={} host_settings={} listed_done={} listed_library={} early={} commit_free_mb={} physical_free_mb={} jobs={jobs}",
            driver.map_or_else(|| "none".to_owned(), |d| format!("{d:#x}")),
            host.map(|n| n.to_string()).join("/"),
            done.len(),
            in_library.len(),
            early.len(),
            commit >> 20,
            physical >> 20
        );
    }
    if args.plan {
        println!("translation {}", known::translation_key());
        return Ok(());
    }
    let all = &planned.make;
    let every = crate::progress_every();
    let state = Mutex::new((Vec::<f64>::new(), 0usize, 0usize));
    let done_out = Mutex::new(appended(&files.done)?);
    // (Read back by the runs: these are made beside the others, not before.)
    let slow_out = Mutex::new(appended(&files.slow)?);
    let bad_out = Mutex::new(appended(&files.bad)?);
    let new_bad = Mutex::new(HashSet::new());
    let parts = tuning.once.then(|| dir.join(PARTS_FOLDER));
    if let Some(parts) = &parts {
        std::fs::create_dir_all(parts)?;
    }
    let part_number = AtomicUsize::new(0);
    let sums = Mutex::new(Sums::default());
    let clock = Clock::default();
    let open = memory::Open;
    let by_memory = memory::ByMemory::new(tuning.worker_mb, tuning.reserve_mb, tuning.ramp, Duration::from_millis(500), || {
        known::free_memory().map(|(commit, _)| commit >> 20)
    });
    let gate: &dyn Gate = if tuning.jobs_by_memory { &by_memory } else { &open };
    let making = Instant::now();
    let drive = watch_disk(dir, tuning);
    batches::run_batches(
        all,
        jobs,
        tuning.at_once.min(MOST_TO_A_PROCESS),
        &Run { longest: tuning.longest, clock: &clock, gate },
        |these| {
            let part = parts.as_ref().map(|parts| {
                parts.join(format!("{}-{}.part", std::process::id(), part_number.fetch_add(1, Ordering::Relaxed)))
            });
            start_worker(these, &Role::Driver { part })
        },
        |line| match line {
            Line::Made { n, ms, there } => {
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
            }
            Line::Times(pairs) => {
                lock(&sums).add(&pairs[..]);
            }
            Line::Fingerprint(theirs) => {
                lock(&sums).add(&differing(&fingerprint, &theirs));
            }
            Line::Probed { .. } => {}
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
    if tuning.timing {
        let mut sums = sums.into_inner().unwrap_or_else(|e| e.into_inner());
        sums.add(&clock.pairs());
        if tuning.jobs_by_memory {
            sums.add(&by_memory.pairs());
        }
        if let Some(drive) = drive {
            sums.add(&drive.finish());
        }
        println!("{}", timing::phase_line("make", making.elapsed(), times.len(), &sums));
    }
    let new_bad = new_bad.into_inner().unwrap_or_else(|e| e.into_inner());
    let store: Vec<usize> = planned.store.iter().copied().filter(|n| !new_bad.contains(n)).collect();
    if store.is_empty() {
        return Ok(());
    }
    let stored_from = Instant::now();
    let mut library_out = appended(&files.library)?;
    let mut bad_out = bad_out.into_inner().unwrap_or_else(|e| e.into_inner());
    let mut kept = 0;
    let mut sums = Sums::default();
    let clock = Clock::default();
    let drive = watch_disk(dir, tuning);
    let unsaved = batches::library_batches(
        &store,
        tuning.library_at_once.min(MOST_TO_A_PROCESS),
        &Run { longest: tuning.longest, clock: &clock, gate: &open },
        |these| start_worker(these, &Role::Library { parts: parts.clone() }),
        |count| {
            if count.is_multiple_of(every) {
                println!("{count} of {} in the library, {:.0} s", store.len(), stored_from.elapsed().as_secs_f64());
            }
        },
        |line| match line {
            Line::Times(pairs) => sums.add(&pairs[..]),
            Line::Fingerprint(theirs) => sums.add(&differing(&fingerprint, &theirs)),
            Line::Made { .. } | Line::Probed { .. } => {}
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
    if tuning.timing {
        sums.add(&clock.pairs());
        if let Some(drive) = drive {
            sums.add(&drive.finish());
        }
        println!("{}", timing::phase_line("library", stored_from.elapsed(), store.len(), &sums));
    }
    if unsaved > 0 {
        anyhow::bail!("{unsaved} pipelines were made but the library could not be saved with them");
    }
    // Every part's pipelines are in the library now (or were compiled there): the parts go.
    if let Some(parts) = &parts {
        clear_parts(parts);
    }
    Ok(())
}

/// The step alone in its cache folder: a file held open and shared with nobody until the step
/// ends. An error when another step holds it.
fn alone(dir: &Path) -> Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::create_dir_all(dir)?;
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(dir.join(LOCK_FILE))
        .with_context(|| format!("another warm step is using {} ({LOCK_FILE} is held)", dir.display()))
}

/// Removes the parts and what was written with them.
fn clear_parts(parts: &Path) {
    let Ok(entries) = std::fs::read_dir(parts) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|x| x == "part" || x == "names" || x == "tmp") {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// What a check of the library found of each of `candidates` (`VICTORY_WARM_VERIFY=1`):
/// load-only processes, `jobs` at a time (they write nothing, so the library's file can have
/// several readers), and what they spent. One a process ended on has no verdict.
fn check(
    dir: &Path,
    candidates: &[usize],
    jobs: usize,
    tuning: &Tuning,
    fingerprint: &str,
) -> Result<(HashMap<usize, Verdict>, Sums)> {
    let drive = watch_disk(dir, tuning);
    let verdicts = Mutex::new(HashMap::new());
    let sums = Mutex::new(Sums::default());
    let clock = Clock::default();
    batches::run_batches(
        candidates,
        jobs,
        tuning.verify_at_once.min(MOST_TO_A_PROCESS),
        &Run { longest: tuning.longest, clock: &clock, gate: &memory::Open },
        |these| start_worker(these, &Role::Probe),
        |line| match line {
            Line::Probed { n, verdict } => {
                lock(&verdicts).insert(n, verdict);
            }
            Line::Times(pairs) => {
                lock(&sums).add(&pairs[..]);
            }
            Line::Fingerprint(theirs) => {
                lock(&sums).add(&differing(fingerprint, &theirs));
            }
            Line::Made { .. } => {}
        },
        |n, why| println!("pipeline {n}: the check ended on it ({why}); taken for missing"),
    )?;
    let mut sums = sums.into_inner().unwrap_or_else(|e| e.into_inner());
    sums.add(&clock.pairs());
    if let Some(drive) = drive {
        sums.add(&drive.finish());
    }
    Ok((verdicts.into_inner().unwrap_or_else(|e| e.into_inner()), sums))
}

/// For the timing line: a process told its fingerprint (`theirs`), and whether it is another
/// than the step's. A process finds two of the host's settings by itself
/// (`known::fingerprint_parts`); one that differs translated and named its pipelines apart.
fn differing(ours: &str, theirs: &str) -> [(&'static str, u64); 2] {
    [("fingerprints_told", 1), ("fingerprints_differing", u64::from(ours != theirs))]
}

/// A process that does `role` with `these`.
fn start_worker(these: &[usize], role: &Role) -> Result<Child> {
    use std::os::windows::process::CommandExt;
    const IDLE_PRIORITY_CLASS: u32 = 0x40;
    let exe = std::env::current_exe().context("could not locate the warm worker executable")?;
    let list: Vec<String> = these.iter().map(usize::to_string).collect();
    Command::new(&exe)
        .args(["warm", "--these", &list.join(",")])
        .args(role.arguments())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(IDLE_PRIORITY_CLASS)
        .spawn()
        .with_context(|| format!("could not spawn {}", exe.display()))
}

/// What such a process does. As a library process, the pipelines go through the
/// library a run loads from (loaded when there, else made, mostly from the
/// driver's cache the workers filled, and stored), which is saved at the end;
/// the process ends with failure when the save did not happen.
fn make(dir: &Path, these: &str, role: &Role, tuning: &Tuning) -> Result<()> {
    let began = Instant::now();
    let these: Vec<usize> = these.split(',').map(|n| n.parse().context("--these")).collect::<Result<_>>()?;
    let cfg = victory_core::Config::load()?;
    known::use_translations(cfg.cache_subdir("shaders")?);
    let probe = *role == Role::Probe;
    match role {
        Role::Driver { part: None } => {}
        Role::Driver { part: Some(_) } => known::record_part(),
        Role::Library { parts } => {
            known::use_library(dir.to_owned());
            if let Some(parts) = parts {
                known::use_parts(parts);
            }
        }
        Role::Probe => {
            known::use_library(dir.to_owned());
            known::probe_only();
        }
    }
    let mut spent: Vec<(&str, u64)> = vec![("setup_us", began.elapsed().as_micros() as u64)];
    if tuning.timing {
        // The device is made by the first pipeline otherwise; here so that it has a time of
        // its own.
        let opening = Instant::now();
        known::open_host();
        spent.push(("host_us", opening.elapsed().as_micros() as u64));
    }
    let mut out = std::io::stdout();
    if tuning.timing {
        // What this process takes the fingerprint to be: the step counts those that differ.
        let _ = writeln!(out, "fingerprint {}", known::fingerprint());
    }
    let (mut made_us, mut pipelines, mut host_pipelines) = (0u64, 0u64, 0u64);
    known::make(dir, &these, |n, came| {
        let told = match came {
            None => {
                if probe {
                    let _ = known::take_outcome();
                }
                writeln!(out, "at {n}")
            }
            Some((ms, there)) => {
                made_us += (ms * 1e3) as u64;
                pipelines += 1;
                host_pipelines += u64::from(there);
                if probe {
                    let verdict = Verdict::of(known::take_outcome(), there, known::LOADED, known::MISSING, known::UNKEPT);
                    writeln!(out, "probed {n} {}", verdict.word())
                } else {
                    writeln!(out, "made {n} {ms:.2} {}", u8::from(there))
                }
            }
        };
        if told.and_then(|()| out.flush()).is_err() {
            // Whoever asked is gone.
            std::process::exit(1);
        }
    });
    spent.extend([("made_us", made_us), ("pipelines", pipelines), ("host_pipelines", host_pipelines)]);
    match role {
        Role::Probe => leave(out, spent, tuning.timing, 0),
        Role::Library { .. } => {
            let saving = Instant::now();
            let saved = known::save_library();
            spent.push(("save_us", saving.elapsed().as_micros() as u64));
            leave(out, spent, tuning.timing, if saved { 0 } else { 3 })
        }
        Role::Driver { part } => {
            if let Some(part) = part {
                let saving = Instant::now();
                // A part that could not be written costs a second compile, as without parts.
                if !known::save_part(part) {
                    let _ = writeln!(out, "part not saved");
                }
                spent.push(("part_save_us", saving.elapsed().as_micros() as u64));
            }
            // The driver re-optimises what was just made on its background
            // threads: ask it to commit that before the process ends (perf/main
            // cf83fc5a5), so the run finds it done.
            if !tuning.commit.is_zero() {
                let committing = Instant::now();
                victory_hle::background::commit_made(tuning.commit);
                spent.push(("commit_us", committing.elapsed().as_micros() as u64));
            }
            // Without what a run's end does (nothing to save, the host's threads).
            leave(out, spent, tuning.timing, 0)
        }
    }
}

/// What a process says at its end (`timed`: what it spent, for the step's timing lines), and
/// its end.
fn leave(mut out: std::io::Stdout, mut spent: Vec<(&str, u64)>, timed: bool, code: i32) -> ! {
    if timed {
        let (commit, physical) = known::peak_memory();
        spent.extend([
            ("commit_peak_bytes", commit),
            ("commit_peak_most_bytes", commit),
            ("memory_peak_most_bytes", physical),
        ]);
        spent.extend(known::spent());
        let _ = writeln!(out, "{}", timing::times_line(&spent));
    }
    let _ = out.flush();
    std::process::exit(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args() -> Args {
        Args {
            jobs: None,
            limit: None,
            again: false,
            used: true,
            plan: false,
            these: Some("1,2".into()),
            library: false,
            part: None,
            parts: None,
            probe: false,
        }
    }

    /// Without a switch the processes are started with the words they always were.
    #[test]
    fn the_processes_of_a_plain_step_get_the_old_words() {
        assert_eq!(Role::of(&args()), Role::Driver { part: None });
        assert!(Role::Driver { part: None }.arguments().is_empty());
        assert_eq!(Role::of(&Args { library: true, ..args() }), Role::Library { parts: None });
        assert_eq!(Role::Library { parts: None }.arguments(), ["--library"]);
    }

    /// What a role is started with is what it is read back from.
    #[test]
    fn a_role_comes_back_from_its_words() {
        let (part, parts) = (PathBuf::from(r"C:\cache\pipelines\warm-parts\7-0.part"), PathBuf::from(r"C:\cache\pipelines\warm-parts"));
        let driver = Role::Driver { part: Some(part.clone()) };
        assert_eq!(driver.arguments(), [std::ffi::OsString::from("--part"), part.clone().into()]);
        assert_eq!(Role::of(&Args { part: Some(part), ..args() }), driver);
        let library = Role::Library { parts: Some(parts.clone()) };
        assert_eq!(library.arguments(), [std::ffi::OsString::from("--library"), "--parts".into(), parts.clone().into()]);
        assert_eq!(Role::of(&Args { library: true, parts: Some(parts), ..args() }), library);
        assert_eq!(Role::Probe.arguments(), ["--probe"]);
        assert_eq!(Role::of(&Args { probe: true, ..args() }), Role::Probe);
    }

    #[test]
    fn a_second_step_in_a_folder_is_refused_while_the_first_holds_it() {
        let dir = tempfile::tempdir().unwrap();
        let first = alone(dir.path()).unwrap();
        let second = alone(dir.path()).unwrap_err();
        assert!(format!("{second:#}").contains("another warm step"));
        drop(first);
        alone(dir.path()).unwrap();
    }

    #[test]
    fn only_the_parts_are_cleared() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["7-0.part", "7-0.names", "7-1.tmp", "keep.txt"] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        clear_parts(dir.path());
        let mut left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name()).collect();
        left.sort();
        assert_eq!(left, ["keep.txt"]);
        // A folder that is not there is nothing to clear.
        clear_parts(&dir.path().join("nowhere"));
    }

    /// The numbers of the largest share fit a command line.
    #[test]
    fn the_largest_share_fits_a_command_line() {
        let list: Vec<String> = (0..MOST_TO_A_PROCESS).map(|n| (99_999 - n).to_string()).collect();
        assert!(list.join(",").len() + 300 < 32_767);
    }
}
