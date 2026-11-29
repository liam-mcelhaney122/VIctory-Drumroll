//! The installed launchers (`victory-play.exe`, `victory-warm.exe`), ported
//! from our earlier line (perf/main `apps/victory/src/play_launcher.rs`) so
//! the install folder the user has keeps working:
//! `%LOCALAPPDATA%\DexNom Runtime\` holds `victory.exe`, the launchers,
//! `launch-settings.txt`, `game-path.txt`, `state\` (`VICTORY_DATA_DIR`),
//! `cache\` (`VICTORY_CACHE_DIR`) and `logs\run-*.log` with `logs\latest.txt`.
use anyhow::{Context, bail};
use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// This fork's play settings (`scripts/play.ps1`, its fast set): applied
/// unless `launch-settings.txt` or the environment names the variable.
const PLAY: &[(&str, &str)] = &[
    ("VICTORY_TEXTURE_NO_WAIT", "1"),
    ("VICTORY_RELAY", "2"),
    ("VICTORY_WIDE_BACK", "1"),
    ("VICTORY_CARD_REHASH_RUNS", "1"),
    ("VICTORY_JOIN_COPIES", "1"),
    ("VICTORY_INDIRECT_WINDOW", "1"),
    ("VICTORY_RELAY_COPY", "1"),
    ("VICTORY_CARD_STEPS", "2"),
    ("VICTORY_INDIRECT_BATCH", "2"),
    ("VICTORY_MAP_THREADS", "1"),
    ("VICTORY_TITLE_PRIORITIES", "0"),
    ("VICTORY_CARD_AWAKE", "1"),
    ("VICTORY_SHOW_AFTER", "1"),
    ("VICTORY_AMBIENT", "0.8"),
    ("VICTORY_D3D12_DRED", "light"),
    ("VICTORY_SKIP_PIPELINES", "none"),
];
/// `play.ps1` without `-Safe`: the newer, faster ways.
const FAST: &[(&str, &str)] = &[("VICTORY_THIN", "1"), ("VICTORY_JOIN_PARTS", "8"), ("VICTORY_UPLOAD_AHEAD", "1")];
/// `play.ps1 -Safe` instead (`victory-play.exe --safe`).
const SAFE: &[(&str, &str)] = &[("VICTORY_UNDER_WIDE", "0"), ("VICTORY_LAND_ECHO", "0")];
/// `play.ps1 -RayTracing` (`victory-play.exe --rt`).
const RAYS: &[(&str, &str)] = &[("VICTORY_BVH_BUILDER", "1")];

/// What the launcher was asked for on its command line.
#[derive(Debug, Default, PartialEq)]
struct Options {
    warp: bool,
    rt: bool,
    safe: bool,
    /// `victory-warm.exe --jobs N`: processes of `victory warm` at once.
    jobs: Option<usize>,
    /// `victory-play.exe --no-prepare`: start the title without asking
    /// whether shaders or pipelines are left to make.
    no_prepare: bool,
    game: Option<PathBuf>,
}

fn options(args: impl IntoIterator<Item = std::ffi::OsString>) -> anyhow::Result<Options> {
    let mut o = Options::default();
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--warp") => o.warp = true,
            Some("--rt") => o.rt = true,
            Some("--safe") => o.safe = true,
            Some("--no-prepare") => o.no_prepare = true,
            Some("--jobs") => {
                let n = args.next().and_then(|v| v.to_str()?.parse::<usize>().ok()).filter(|&n| n > 0);
                o.jobs = Some(n.context("--jobs needs a number of processes")?);
            }
            _ if o.game.is_none() => o.game = Some(PathBuf::from(a)),
            _ => bail!("Usage\n[--rt] [--safe] [--warp] [--no-prepare] [--jobs N] [game executable]"),
        }
    }
    Ok(o)
}

/// The settings a run gets, in order, each with where it came from: the
/// play set (fast or safe, with rays if asked), then `launch-settings.txt`
/// over it; a name the environment already has is left to it.
fn settings<'a>(file: &'a str, o: &Options, set: impl Fn(&str) -> bool) -> Vec<(&'a str, &'a str, &'static str)> {
    let mut out: Vec<(&str, &str, &str)> = Vec::new();
    let mut put = |name: &'a str, value: &'a str, from: &'static str| {
        out.retain(|(n, _, _)| *n != name);
        out.push((name, value, from));
    };
    for &(n, v) in PLAY.iter().chain(if o.safe { SAFE } else { FAST }).chain(if o.rt { RAYS } else { &[] }) {
        put(n, v, "play set");
    }
    for (n, v) in parse_settings(file) {
        put(n, v, SETTINGS_FILE);
    }
    out.retain(|(n, _, _)| !set(n));
    out
}

pub(super) fn run(warm: bool) -> anyhow::Result<()> {
    let launcher = std::env::current_exe()?;
    let folder = launcher.parent().context("Launcher folder is missing")?;
    let runtime = folder.join("victory.exe");
    let o = options(std::env::args_os().skip(1))?;
    let game = match &o.game {
        Some(path) => path.clone(),
        None => {
            let config = folder.join("game-path.txt");
            let value = fs::read_to_string(&config)
                .with_context(|| format!("Put the game executable path in {}", config.display()))?;
            folder.join(value.trim())
        }
    };
    if !game.is_file() || !runtime.is_file() {
        bail!("Game or VIctory executable is missing.\n\n{}\n{}", game.display(), runtime.display());
    }
    let game = std::path::absolute(game)?;
    let logs = folder.join("logs");
    let state = folder.join("state");
    let cache = std::env::var_os("VICTORY_CACHE_DIR")
        .filter(|v| !v.is_empty())
        .map_or_else(|| folder.join("cache"), |value| folder.join(value));
    fs::create_dir_all(&logs)?;
    fs::create_dir_all(&state)?;
    fs::create_dir_all(&cache)?;
    let _session = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(state.join("launcher.lock"))
        .context("Could not lock the launcher state. Check for another DexNom Runtime session.")?;
    let started = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let action = if warm { "warm" } else { "run" };
    let path = logs.join(format!("{action}-{started}-{}.log", std::process::id()));
    let mut log = OpenOptions::new().append(true).create_new(true).open(&path)?;
    writeln!(log, "Runtime {}\nGame {}", runtime.display(), game.display())?;
    fs::write(logs.join(if warm { "latest-warm.txt" } else { "latest.txt" }), path.display().to_string())?;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = Command::new(&runtime);
    if o.warp {
        child.env("VICTORY_D3D12_WARP", "1");
    }
    // A variable already set where the launcher was started from wins, so
    // an experiment needs no edit of the file.
    let file = fs::read_to_string(folder.join(SETTINGS_FILE)).unwrap_or_default();
    for (name, value, from) in settings(&file, &o, |n| std::env::var_os(n).is_some()) {
        child.env(name, value);
        writeln!(log, "Setting {name}={value} ({from})")?;
    }
    child
        .current_dir(folder)
        .env("VICTORY_DATA_DIR", &state)
        .env("VICTORY_CACHE_DIR", &cache)
        .stdin(Stdio::null())
        .stderr(log.try_clone()?)
        .creation_flags(CREATE_NO_WINDOW);
    let jobs = o
        .jobs
        .or_else(|| {
            parse_settings(&file).into_iter().find(|(n, _)| *n == "VICTORY_WARM_JOBS").and_then(|(_, v)| v.parse().ok())
        })
        .unwrap_or(WARM_JOBS);
    if warm {
        return preload(child, &game, &cache, &path, &mut log, jobs);
    }
    if !prepare_wanted(&o, std::env::var("VICTORY_PREPARE").ok().as_deref(), &file) {
        writeln!(log, "Preparation skipped (--no-prepare or VICTORY_PREPARE=0)")?;
    } else if !prepare(&child, &game, &cache, &path, &mut log, jobs)? {
        return Ok(());
    }
    let console = console(std::env::var("VICTORY_CONSOLE").ok().as_deref(), &file);
    writeln!(log, "Console {console}")?;
    let status = child
        .arg("run")
        .arg(&game)
        .args(["--execute", "--console", console, "--unimplemented", "trap"])
        .stdout(log.try_clone()?)
        .status()
        .with_context(|| format!("Could not start {}", runtime.display()))?;
    writeln!(log, "VIctory exited with {status}")?;
    if !status.success() {
        bail!("VIctory exited with {status}.\n\nLog file\n{}", path.display());
    }
    Ok(())
}

/// The console model the title is told it runs on: `VICTORY_CONSOLE=series-s`
/// in the environment or in `launch-settings.txt`, else the larger one. On the
/// PC this was measured on (32 GB, an RTX 3080 Ti of 12 GB; runs of
/// 2026-11-26) the smaller model's title held 22.1 GB of private memory
/// against 26.3 and 6.2 GB of the card against 7.9, and a frame of the
/// opening cutscene's steady stretch took 71-80 ms against 85-87; the title
/// then draws what it draws on that console.
fn console(env: Option<&str>, file: &str) -> &'static str {
    let asked = env.map(str::to_owned).or_else(|| {
        parse_settings(file).into_iter().find(|(n, _)| *n == "VICTORY_CONSOLE").map(|(_, v)| v.to_owned())
    });
    match asked.as_deref().map(str::trim) {
        Some("series-s") => "series-s",
        _ => "series-x",
    }
}

/// The file of this PC's settings in the install folder.
const SETTINGS_FILE: &str = "launch-settings.txt";

/// `victory warm` processes at once unless `--jobs` or `VICTORY_WARM_JOBS`
/// says otherwise. Each holds a Direct3D device of its own and the driver's
/// compiler (read in `apps/victory/src/warm.rs` and `pipeline/known.rs`: a
/// process makes 40 pipelines, then the next takes its place); the default
/// of `warm`, two thirds of the logical processors, is eight processes on
/// this PC, which with 23 GB committed before anything starts is more than
/// 32 GB of RAM should be asked for. Two (assumed safe; the first warm-up's
/// log says how long each pipeline took).
const WARM_JOBS: usize = 2;

/// `VICTORY_NAME=value` lines of a settings file. Blank lines, lines that
/// start with `#` and names that are not the runtime's are left out; a
/// later line for the same name replaces an earlier one.
fn parse_settings(text: &str) -> Vec<(&str, &str)> {
    let mut settings: Vec<(&str, &str)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let (name, value) = (name.trim(), value.trim());
        let ours = name.strip_prefix("VICTORY_").is_some_and(|rest| {
            !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        });
        // The launcher decides where saves and caches are.
        if !ours || matches!(name, "VICTORY_DATA_DIR" | "VICTORY_CACHE_DIR") {
            continue;
        }
        settings.retain(|(known, _)| *known != name);
        settings.push((name, value));
    }
    settings
}

/// The warm-up: this tree's two steps, `victory shaders <game folder>`
/// (every shader translated into the cache) and `victory warm --used
/// --jobs N` (the host pipelines earlier runs drew with, made so the
/// driver's cache has them), each logged and shown. A whole shader step
/// writes the stamp `victory-play.exe` reads, so a manual warm-up counts.
fn preload(child: Command, game: &Path, cache: &Path, path: &Path, log: &mut File, jobs: usize) -> anyhow::Result<()> {
    let root = game.parent().context("Game install folder is missing")?;
    let job = Job::new()?;
    println!("Translating the shaders of {}\nLive log: {}", root.display(), path.display());
    let shaders = step(clone(&child).arg("shaders").arg(root), log, &job, |_, _| {})?;
    let translated = shaders.shaders.filter(|&n| n > 0);
    let Some(translated) = translated.filter(|_| shaders.status.success()) else {
        bail!("The shader step did not translate anything ({}). See the log\n{}", shaders.status, path.display());
    };
    keep_stamp(cache, game, shaders.translation.as_deref(), translated, log)?;
    println!("Making the pipelines earlier runs drew with, {jobs} processes at once");
    let jobs = jobs.to_string();
    let warm = step(clone(&child).args(["warm", "--used", "--jobs", jobs.as_str()]), log, &job, |_, _| {})?;
    if !warm.status.success() {
        bail!("The pipeline step ended with {}. See the log\n{}", warm.status, path.display());
    }
    Ok(())
}

/// The same program, folder, variables and output to the log as `child`.
fn clone(child: &Command) -> Command {
    let mut c = Command::new(child.get_program());
    if let Some(dir) = child.get_current_dir() {
        c.current_dir(dir);
    }
    for (k, v) in child.get_envs() {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    c.stdin(Stdio::null());
    c
}

/// What a step's output said, besides its lines.
#[derive(Debug)]
struct Ran {
    status: ExitStatus,
    /// Shaders in the cache, from the shader step's last line.
    shaders: Option<u64>,
    /// The translation key the step named.
    translation: Option<String>,
    /// Pipelines left to make, from the pipeline step's first line.
    to_make: Option<u64>,
    /// Pipelines left to put in the library a run loads from.
    to_store: Option<u64>,
}

/// Runs one step inside `job`, its output into the log and onto the console
/// (none in the windowed launcher); each line it prints is also given to
/// `each` as what it says, with the log.
fn step(command: &mut Command, log: &mut File, job: &Job, mut each: impl FnMut(&Progress, &mut File)) -> anyhow::Result<Ran> {
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut worker = command
        .stdout(Stdio::piped())
        .stderr(log.try_clone()?)
        .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
        .spawn()
        .context("Could not start DexNom Runtime")?;
    // Suspended until it is in the job, so the processes it starts are too.
    job.add(&mut worker)?;
    let stdout = worker.stdout.take().context("Warm-up output pipe is missing")?;
    let mut ran = Ran { status: ExitStatus::default(), shaders: None, translation: None, to_make: None, to_store: None };
    for line in BufReader::new(stdout).lines() {
        let line = line?;
        writeln!(log, "{line}")?;
        let _ = writeln!(std::io::stdout().lock(), "{line}");
        let Some(said) = progress(&line) else { continue };
        match &said {
            Progress::ShadersDone { shaders, .. } => ran.shaders = Some(*shaders),
            Progress::Translation(key) => ran.translation = Some(key.clone()),
            Progress::Plan { to_make } => ran.to_make = Some(*to_make),
            Progress::ToStore(n) => ran.to_store = Some(*n),
            _ => {}
        }
        each(&said, log);
    }
    ran.status = worker.wait()?;
    writeln!(log, "VIctory exited with {}", ran.status)?;
    Ok(ran)
}

/// A line of progress from `victory shaders` or `victory warm`, in the
/// words those print (`translate.rs` `precompile`, `warm.rs` `run`).
#[derive(Debug, PartialEq)]
enum Progress {
    /// "N shaders in the cache, S s"
    Shaders(u64),
    /// "N shaders in the cache, M do not translate, S s"
    ShadersDone { shaders: u64, failed: u64 },
    /// "translation HEX"
    Translation(String),
    /// "K pipelines known, D made before (F), B bad; T to make, J processes"
    Plan { to_make: u64 },
    /// "C of T, S s"
    Pipelines { made: u64, of: u64 },
    /// "N made in S s (...)"
    PipelinesDone(u64),
    /// "N to put in the pipeline library"
    ToStore(u64),
    /// "C of N in the library, S s"
    Library(u64),
}

fn progress(line: &str) -> Option<Progress> {
    let number = |s: &str| s.trim().parse::<u64>().ok();
    if let Some(key) = line.strip_prefix("translation ") {
        let key = key.trim();
        return (!key.is_empty() && key.bytes().all(|b| b.is_ascii_hexdigit())).then(|| Progress::Translation(key.to_owned()));
    }
    if let Some((n, rest)) = line.split_once(" shaders in the cache, ") {
        let n = number(n)?;
        return Some(match rest.split_once(" do not translate, ") {
            Some((failed, _)) => Progress::ShadersDone { shaders: n, failed: number(failed)? },
            None => Progress::Shaders(n),
        });
    }
    if line.contains(" pipelines known, ") {
        let (_, rest) = line.split_once("; ")?;
        let (to_make, _) = rest.split_once(" to make")?;
        return Some(Progress::Plan { to_make: number(to_make)? });
    }
    if let Some(n) = line.strip_suffix(" to put in the pipeline library") {
        return number(n).map(Progress::ToStore);
    }
    if line.contains(" in the library, ") {
        let (done, _) = line.split_once(" of ")?;
        return number(done).map(Progress::Library);
    }
    if let Some((n, rest)) = line.split_once(" made in ") {
        return rest.contains(" s (").then_some(()).and(number(n)).map(Progress::PipelinesDone);
    }
    let (made, rest) = line.split_once(" of ")?;
    let (of, seconds) = rest.split_once(", ")?;
    seconds.strip_suffix(" s")?.parse::<f64>().ok()?;
    Some(Progress::Pipelines { made: number(made)?, of: number(of)? })
}

/// The file in the cache folder that says the shader step ran to its end:
/// under which translation key, for which game executable, with how many
/// shaders. Deleting it makes the next start translate again.
const STAMP_FILE: &str = "prepared-shaders.txt";

#[derive(Debug, PartialEq, Clone)]
struct Stamp {
    translation: String,
    game_size: u64,
    /// Seconds since 1970 of the game executable's last change.
    game_changed: u64,
    shaders: u64,
}

fn stamp_text(s: &Stamp) -> String {
    format!(
        "# Written by the DexNom Runtime launchers after a whole shader step. Delete it to translate again.\n\
         translation {}\ngame {} {}\nshaders {}\n",
        s.translation, s.game_size, s.game_changed, s.shaders
    )
}

fn parse_stamp(text: &str) -> Option<Stamp> {
    let (mut translation, mut game, mut shaders) = (None, None, None);
    for line in text.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
        let Some((name, value)) = line.split_once(' ') else { continue };
        match name {
            "translation" => translation = Some(value.trim().to_owned()),
            "game" => {
                let (size, changed) = value.trim().split_once(' ')?;
                game = Some((size.parse().ok()?, changed.trim().parse().ok()?));
            }
            "shaders" => shaders = Some(value.trim().parse().ok()?),
            _ => {}
        }
    }
    let ((game_size, game_changed), translation) = (game?, translation.filter(|t| !t.is_empty())?);
    Some(Stamp { translation, game_size, game_changed, shaders: shaders? })
}

/// The game executable's size and when it last changed.
fn game_identity(game: &Path) -> anyhow::Result<(u64, u64)> {
    let meta = fs::metadata(game).with_context(|| format!("Could not read {}", game.display()))?;
    let changed = meta.modified()?.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    Ok((meta.len(), changed))
}

/// Writes the stamp after a whole shader step (a key the step did not name
/// leaves the old stamp, so the next start asks again).
fn keep_stamp(cache: &Path, game: &Path, translation: Option<&str>, shaders: u64, log: &mut File) -> anyhow::Result<()> {
    let Some(translation) = translation else {
        writeln!(log, "No stamp written: the shader step did not name its translation key")?;
        return Ok(());
    };
    let (game_size, game_changed) = game_identity(game)?;
    let stamp = Stamp { translation: translation.to_owned(), game_size, game_changed, shaders };
    let path = cache.join(STAMP_FILE);
    let new = path.with_extension("new");
    fs::write(&new, stamp_text(&stamp))?;
    fs::rename(&new, &path)?;
    writeln!(log, "Stamp {}: {stamp:?}", path.display())?;
    Ok(())
}

/// What is left to do before the title starts.
#[derive(Debug, PartialEq)]
struct Todo {
    shaders: bool,
    pipelines: u64,
}

/// The shader step runs when no stamp says it ran to its end under this
/// translation key for this game executable; the pipeline step when the
/// pipeline step's own count of what is left to make or to put in the
/// library is above zero.
fn todo(stamp: Option<&Stamp>, translation: &str, game: (u64, u64), to_make: u64, to_store: u64) -> Todo {
    let shaders = stamp.is_none_or(|s| s.translation != translation || (s.game_size, s.game_changed) != game);
    Todo { shaders, pipelines: to_make + to_store }
}

/// Whether to prepare: not with `--no-prepare`, nor with `VICTORY_PREPARE=0`
/// in the environment or else in `launch-settings.txt`.
fn prepare_wanted(o: &Options, env: Option<&str>, file: &str) -> bool {
    let asked = env.map(str::to_owned).or_else(|| {
        parse_settings(file).into_iter().find(|(n, _)| *n == "VICTORY_PREPARE").map(|(_, v)| v.to_owned())
    });
    !o.no_prepare && asked.as_deref().map(str::trim) != Some("0")
}

/// What the window shows.
#[derive(Debug, Clone, Default)]
struct View {
    step: String,
    unit: &'static str,
    done: u64,
    total: Option<u64>,
    /// The total is the last stamp's count, not this step's own.
    estimated: bool,
    began: Option<Instant>,
    finished: bool,
}

fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (at, c) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn detail(v: &View, seconds: u64) -> String {
    match v.total {
        Some(total) if v.estimated => format!("{} of about {} {}, {seconds} s", grouped(v.done), grouped(total), v.unit),
        Some(total) => format!("{} of {} {}, {seconds} s", grouped(v.done), grouped(total), v.unit),
        None if v.done > 0 => format!("{} {}, {seconds} s", grouped(v.done), v.unit),
        None => format!("Starting, {seconds} s"),
    }
}

/// How full the bar is; none for a moving bar. An estimate never shows
/// the bar full.
fn fraction(v: &View) -> Option<f64> {
    let total = v.total.filter(|&t| t > 0)?;
    Some((v.done as f64 / total as f64).min(if v.estimated { 0.99 } else { 1.0 }))
}

/// The window's thread and the worker's.
struct Shared {
    view: Mutex<View>,
    cancel: AtomicBool,
}

fn view(shared: &Shared) -> std::sync::MutexGuard<'_, View> {
    shared.view.lock().unwrap_or_else(|e| e.into_inner())
}

/// How preparation ended.
#[derive(Debug)]
enum Outcome {
    Done,
    Cancelled,
    Failed(String),
    PipelinesFailed(String),
}

/// Asks what is left to make; when something is, shows the window while it
/// is made. Whether the title is to start.
fn prepare(child: &Command, game: &Path, cache: &Path, path: &Path, log: &mut File, jobs: usize) -> anyhow::Result<bool> {
    let job = Arc::new(Job::new()?);
    let jobs = jobs.to_string();
    // Finer lines of progress than the console's every thousand, for the bar.
    let mut fine = clone(child);
    fine.env("VICTORY_PROGRESS_EVERY", "10");
    writeln!(log, "Preparation: asking what is left to make")?;
    let plan = step(clone(&fine).args(["warm", "--used", "--plan", "--jobs", jobs.as_str()]), log, &job, |_, _| {})?;
    let (Some(translation), Some(to_make), true) = (plan.translation.clone(), plan.to_make, plan.status.success()) else {
        let text = format!(
            "Could not find out whether shaders or pipelines are left to make ({}).\n\n\
             Start the game anyway? What is not made yet is then made while playing.\n\nLog file\n{}",
            plan.status,
            path.display()
        );
        writeln!(log, "Preparation: the plan failed; asking whether to start anyway")?;
        let start = ask(&text);
        writeln!(log, "Start anyway: {start}")?;
        return Ok(start);
    };
    let stamp = fs::read_to_string(cache.join(STAMP_FILE)).ok().as_deref().and_then(parse_stamp);
    let identity = game_identity(game)?;
    // (A runtime from before the library step prints no such line.)
    let todo = todo(stamp.as_ref(), &translation, identity, to_make, plan.to_store.unwrap_or(0));
    writeln!(log, "Preparation: stamp {stamp:?}, translation {translation}, game {identity:?}: {todo:?}")?;
    if !todo.shaders && todo.pipelines == 0 {
        writeln!(log, "Preparation: nothing to do")?;
        return Ok(true);
    }
    let shared = Arc::new(Shared { view: Mutex::new(View::default()), cancel: AtomicBool::new(false) });
    let worker = {
        let (shared, job, mut log) = (shared.clone(), job.clone(), log.try_clone()?);
        let (game, cache) = (game.to_owned(), cache.to_owned());
        let estimate = stamp.map(|s| s.shaders);
        std::thread::spawn(move || {
            let outcome = work(&fine, &game, &cache, &mut log, &job, &shared, &todo, estimate, &jobs, &translation);
            view(&shared).finished = true;
            outcome
        })
    };
    let shown = window::show(shared.clone(), job.clone());
    if let Err(e) = &shown {
        // Without a window nobody can cancel; the work goes on to its end.
        writeln!(log, "Preparation: no window ({e:#}); waiting for the steps")?;
    }
    let outcome = match worker.join() {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(e)) if shared.cancel.load(Ordering::Relaxed) => {
            writeln!(log, "Preparation: {e:#}")?;
            Outcome::Cancelled
        }
        Ok(Err(e)) => Outcome::Failed(format!("{e:#}")),
        Err(_) => Outcome::Failed("the preparation thread ended in a panic".into()),
    };
    writeln!(log, "Preparation: {outcome:?}")?;
    match outcome {
        Outcome::Done => Ok(true),
        Outcome::Cancelled => {
            writeln!(log, "Preparation cancelled; the game is not started")?;
            Ok(false)
        }
        Outcome::Failed(why) => bail!("Preparing the game failed: {why}.\n\nLog file\n{}", path.display()),
        Outcome::PipelinesFailed(why) => {
            let text = format!(
                "Making the pipelines failed: {why}. The shaders are translated.\n\n\
                 Start the game anyway? Pipelines not made yet are then made while playing.\n\nLog file\n{}",
                path.display()
            );
            let start = ask(&text);
            writeln!(log, "Start anyway after the pipeline step: {start}")?;
            Ok(start)
        }
    }
}

/// The worker thread: the steps `todo` names, the window told of each line.
#[allow(clippy::too_many_arguments)]
fn work(
    fine: &Command,
    game: &Path,
    cache: &Path,
    log: &mut File,
    job: &Job,
    shared: &Shared,
    todo: &Todo,
    estimate: Option<u64>,
    jobs: &str,
    translation: &str,
) -> anyhow::Result<Outcome> {
    let steps = u8::from(todo.shaders) + u8::from(todo.pipelines > 0);
    let mut number = 0;
    let mut begin = |name: &str, unit: &'static str, total: Option<u64>, estimated: bool, log: &mut File| {
        number += 1;
        let step = if steps > 1 { format!("{name} (step {number} of {steps})") } else { name.to_owned() };
        writeln!(log, "Window: {step}")?;
        *view(shared) = View { step, unit, total, estimated, began: Some(Instant::now()), ..View::default() };
        anyhow::Ok(())
    };
    if todo.shaders {
        let root = game.parent().context("Game install folder is missing")?;
        begin("Translating shaders", "shaders", estimate.filter(|&n| n > 0), true, log)?;
        let ran = step(clone(fine).arg("shaders").arg(root), log, job, |p, _| match p {
            Progress::Shaders(n) | Progress::ShadersDone { shaders: n, .. } => view(shared).done = *n,
            _ => {}
        })?;
        if shared.cancel.load(Ordering::Relaxed) {
            return Ok(Outcome::Cancelled);
        }
        let Some(n) = ran.shaders.filter(|&n| n > 0 && ran.status.success()) else {
            return Ok(Outcome::Failed(format!("the shader step did not translate anything ({})", ran.status)));
        };
        // The key the step itself named; the plan's if it named none.
        keep_stamp(cache, game, Some(ran.translation.as_deref().unwrap_or(translation)), n, log)?;
    }
    if todo.pipelines > 0 {
        begin("Making pipelines", "pipelines", Some(todo.pipelines), false, log)?;
        // One bar for both parts: those to make, then those to put in the library.
        let (mut first, mut second) = (0, 0);
        let ran = step(clone(fine).args(["warm", "--used", "--jobs", jobs]), log, job, |p, log| {
            let mut v = view(shared);
            match *p {
                Progress::Plan { to_make } => first = to_make,
                Progress::ToStore(n) => second = n,
                Progress::Pipelines { made, .. } => v.done = made,
                Progress::PipelinesDone(made) => v.done = made,
                Progress::Library(n) => {
                    if v.done < first + n && !v.step.contains("Saving") {
                        let _ = writeln!(log, "Window: Saving pipelines for the game");
                        v.step = v.step.replacen("Making pipelines", "Saving pipelines for the game", 1);
                    }
                    v.done = first + n;
                }
                _ => return,
            }
            v.total = Some(first + second).filter(|&t| t > 0).or(v.total);
        })?;
        if shared.cancel.load(Ordering::Relaxed) {
            return Ok(Outcome::Cancelled);
        }
        if !ran.status.success() {
            return Ok(Outcome::PipelinesFailed(format!("the pipeline step ended with {}", ran.status)));
        }
    }
    Ok(Outcome::Done)
}

/// A yes-or-no question box; whether the answer was yes.
fn ask(text: &str) -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(owner: *mut c_void, text: *const u16, title: *const u16, flags: u32) -> i32;
    }
    const MB_YESNO: u32 = 0x4;
    const MB_ICONWARNING: u32 = 0x30;
    const IDYES: i32 = 6;
    let text: Vec<_> = text.encode_utf16().chain([0]).collect();
    let title: Vec<_> = "DexNom Runtime".encode_utf16().chain([0]).collect();
    // SAFETY: the two strings are NUL terminated and live for the call.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_YESNO | MB_ICONWARNING) == IDYES }
}

/// A job object whose processes end when it is closed or killed: the
/// preparation's steps and the worker processes they start, never the title.
struct Job(*mut c_void);

// SAFETY: a job handle may be used from any thread.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> *mut c_void;
    fn SetInformationJobObject(job: *mut c_void, class: i32, info: *const c_void, length: u32) -> i32;
    fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
    fn TerminateJobObject(job: *mut c_void, code: u32) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn CreateToolhelp32Snapshot(flags: u32, process: u32) -> *mut c_void;
    fn Thread32First(snapshot: *mut c_void, entry: *mut ThreadEntry) -> i32;
    fn Thread32Next(snapshot: *mut c_void, entry: *mut ThreadEntry) -> i32;
    fn OpenThread(access: u32, inherit: i32, id: u32) -> *mut c_void;
    fn ResumeThread(thread: *mut c_void) -> u32;
}

#[repr(C)]
#[derive(Default)]
struct BasicLimits {
    per_process_user_time: i64,
    per_job_user_time: i64,
    flags: u32,
    min_working_set: usize,
    max_working_set: usize,
    active_processes: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}

#[repr(C)]
#[derive(Default)]
struct ExtendedLimits {
    basic: BasicLimits,
    io: [u64; 6],
    process_memory: usize,
    job_memory: usize,
    peak_process_memory: usize,
    peak_job_memory: usize,
}

#[repr(C)]
#[derive(Default)]
struct ThreadEntry {
    size: u32,
    usage: u32,
    thread: u32,
    owner: u32,
    base_priority: i32,
    delta_priority: i32,
    flags: u32,
}

impl Job {
    fn new() -> anyhow::Result<Job> {
        const EXTENDED_LIMITS: i32 = 9;
        const KILL_ON_JOB_CLOSE: u32 = 0x2000;
        // SAFETY: no attributes, no name.
        let handle = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
        if handle.is_null() {
            bail!("Could not create a job object: {}", std::io::Error::last_os_error());
        }
        let job = Job(handle);
        let mut limits = ExtendedLimits::default();
        limits.basic.flags = KILL_ON_JOB_CLOSE;
        let size = std::mem::size_of::<ExtendedLimits>() as u32;
        // SAFETY: the structure is the documented layout and lives for the call.
        if unsafe { SetInformationJobObject(job.0, EXTENDED_LIMITS, (&raw const limits).cast(), size) } == 0 {
            bail!("Could not set up the job object: {}", std::io::Error::last_os_error());
        }
        Ok(job)
    }

    /// Puts a process started suspended into the job, then lets it run.
    fn add(&self, child: &mut Child) -> anyhow::Result<()> {
        // SAFETY: both handles are open.
        let added = unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle()) } != 0;
        let error = std::io::Error::last_os_error();
        if !added || !resume(child.id()) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Could not start a preparation step inside its job: {error}");
        }
        Ok(())
    }

    fn kill(&self) {
        // SAFETY: the handle is open until drop.
        unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: owned and open; closing it ends what is left in it.
        unsafe { CloseHandle(self.0) };
    }
}

/// Resumes the threads of process `pid` (one, for a process just started
/// suspended); whether one was.
fn resume(pid: u32) -> bool {
    const SNAP_THREADS: u32 = 0x4;
    const SUSPEND_RESUME: u32 = 0x2;
    // SAFETY: plain snapshot of the system's threads, closed below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(SNAP_THREADS, 0) };
    if snapshot.is_null() || snapshot as isize == -1 {
        return false;
    }
    let mut resumed = false;
    let mut entry = ThreadEntry { size: std::mem::size_of::<ThreadEntry>() as u32, ..ThreadEntry::default() };
    // SAFETY: the entry's size is set; the handles opened are closed.
    unsafe {
        let mut more = Thread32First(snapshot, &raw mut entry) != 0;
        while more {
            if entry.owner == pid {
                let thread = OpenThread(SUSPEND_RESUME, 0, entry.thread);
                if !thread.is_null() {
                    resumed |= ResumeThread(thread) != u32::MAX;
                    CloseHandle(thread);
                }
            }
            entry.size = std::mem::size_of::<ThreadEntry>() as u32;
            more = Thread32Next(snapshot, &raw mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    resumed
}

/// The preparation window: plain Win32, painted by hand (no common
/// controls, so no manifest is needed for the bar).
mod window {
    use super::{Job, Shared, detail, fraction, view};
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    type Hwnd = *mut c_void;
    type Proc = unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize;

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: [i32; 2],
        private: u32,
    }
    #[repr(C)]
    struct Paint {
        hdc: *mut c_void,
        erase: i32,
        rect: Rect,
        restore: i32,
        inc_update: i32,
        reserved: [u8; 32],
    }
    #[repr(C)]
    struct Class {
        size: u32,
        style: u32,
        proc_: Proc,
        class_extra: i32,
        window_extra: i32,
        instance: *mut c_void,
        icon: *mut c_void,
        cursor: *mut c_void,
        background: *mut c_void,
        menu: *const u16,
        name: *const u16,
        icon_small: *mut c_void,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetProcessDPIAware() -> i32;
        fn RegisterClassExW(class: *const Class) -> u16;
        fn CreateWindowExW(
            ex: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: Hwnd,
            menu: *mut c_void,
            instance: *mut c_void,
            param: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize;
        fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn PostQuitMessage(code: i32);
        fn DestroyWindow(hwnd: Hwnd) -> i32;
        fn SetTimer(hwnd: Hwnd, id: usize, ms: u32, f: *mut c_void) -> usize;
        fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
        fn BeginPaint(hwnd: Hwnd, paint: *mut Paint) -> *mut c_void;
        fn EndPaint(hwnd: Hwnd, paint: *const Paint) -> i32;
        fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
        fn FillRect(hdc: *mut c_void, rect: *const Rect, brush: *mut c_void) -> i32;
        fn DrawTextW(hdc: *mut c_void, text: *const u16, n: i32, rect: *mut Rect, format: u32) -> i32;
        fn LoadCursorW(instance: *mut c_void, name: *const u16) -> *mut c_void;
        fn GetSysColor(index: i32) -> u32;
        fn GetSysColorBrush(index: i32) -> *mut c_void;
        fn GetSystemMetrics(index: i32) -> i32;
        fn AdjustWindowRectEx(rect: *mut Rect, style: u32, menu: i32, ex: u32) -> i32;
        fn SendMessageW(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize;
        fn GetDC(hwnd: Hwnd) -> *mut c_void;
        fn ReleaseDC(hwnd: Hwnd, hdc: *mut c_void) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn GetDeviceCaps(hdc: *mut c_void, index: i32) -> i32;
        #[allow(clippy::too_many_arguments)]
        fn CreateFontW(
            h: i32,
            w: i32,
            escapement: i32,
            orientation: i32,
            weight: i32,
            italic: u32,
            underline: u32,
            strike: u32,
            charset: u32,
            out_precision: u32,
            clip_precision: u32,
            quality: u32,
            pitch: u32,
            face: *const u16,
        ) -> *mut c_void;
        fn SelectObject(hdc: *mut c_void, object: *mut c_void) -> *mut c_void;
        fn DeleteObject(object: *mut c_void) -> i32;
        fn CreateSolidBrush(color: u32) -> *mut c_void;
        fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
        fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
        fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        fn CreateCompatibleBitmap(hdc: *mut c_void, w: i32, h: i32) -> *mut c_void;
        fn BitBlt(dst: *mut c_void, x: i32, y: i32, w: i32, h: i32, src: *mut c_void, sx: i32, sy: i32, op: u32) -> i32;
        fn DeleteDC(hdc: *mut c_void) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    }

    const WM_DESTROY: u32 = 0x0002;
    const WM_PAINT: u32 = 0x000F;
    const WM_CLOSE: u32 = 0x0010;
    const WM_ERASEBKGND: u32 = 0x0014;
    const WM_SETFONT: u32 = 0x0030;
    const WM_COMMAND: u32 = 0x0111;
    const WM_TIMER: u32 = 0x0113;
    const CANCEL: usize = 1;

    /// The sentences under the bar.
    const NOTE: &str = "This happens after an update or a settings change. The game starts by itself when it is done.";
    const LIMIT: &str = "Only pipelines that earlier play sessions used can be made ahead: a place not visited yet still makes its own the first time.";

    struct Context {
        shared: Arc<Shared>,
        job: Arc<Job>,
        dpi: i32,
        heading: *mut c_void,
        body: *mut c_void,
        accent: *mut c_void,
        track: *mut c_void,
        phase: std::cell::Cell<u32>,
        stopping: std::cell::Cell<bool>,
    }

    thread_local! {
        static CONTEXT: RefCell<Option<Context>> = const { RefCell::new(None) };
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// Shows the window until the worker says it is finished or the window
    /// is closed (which cancels: the job's processes are ended).
    pub(super) fn show(shared: Arc<Shared>, job: Arc<Job>) -> anyhow::Result<()> {
        // SAFETY: plain Win32 calls on this thread; every string passed is NUL
        // terminated and outlives the call; what is created is released below.
        unsafe {
            SetProcessDPIAware();
            let screen = GetDC(std::ptr::null_mut());
            let dpi = if screen.is_null() { 96 } else { GetDeviceCaps(screen, 90).max(96) };
            if !screen.is_null() {
                ReleaseDC(std::ptr::null_mut(), screen);
            }
            let s = |v: i32| v * dpi / 96;
            let face = wide("Segoe UI");
            let font = |points: i32, weight: i32| {
                CreateFontW(-(points * dpi / 72), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr())
            };
            let context = Context {
                shared,
                job,
                dpi,
                heading: font(13, 600),
                body: font(9, 400),
                accent: CreateSolidBrush(0x00D7_7800),
                track: CreateSolidBrush(0x00E0_E0E0),
                phase: Default::default(),
                stopping: Default::default(),
            };
            let body = context.body;
            CONTEXT.with(|c| *c.borrow_mut() = Some(context));
            let instance = GetModuleHandleW(std::ptr::null());
            let name = wide("DexNomRuntimePrepare");
            let class = Class {
                size: std::mem::size_of::<Class>() as u32,
                style: 0,
                proc_: proc_,
                class_extra: 0,
                window_extra: 0,
                instance,
                icon: std::ptr::null_mut(),
                cursor: LoadCursorW(std::ptr::null_mut(), std::ptr::without_provenance(32512)),
                background: std::ptr::null_mut(),
                menu: std::ptr::null(),
                name: name.as_ptr(),
                icon_small: std::ptr::null_mut(),
            };
            let result = (|| {
                if RegisterClassExW(&raw const class) == 0 {
                    anyhow::bail!("RegisterClassExW: {}", std::io::Error::last_os_error());
                }
                // Caption, system menu, minimise; clip the button out of our painting.
                const STYLE: u32 = 0x00C0_0000 | 0x0008_0000 | 0x0002_0000 | 0x0200_0000;
                const VISIBLE: u32 = 0x1000_0000;
                let (w, h) = (s(520), s(250));
                let mut frame = Rect { left: 0, top: 0, right: w, bottom: h };
                AdjustWindowRectEx(&raw mut frame, STYLE, 0, 0);
                let (fw, fh) = (frame.right - frame.left, frame.bottom - frame.top);
                let (x, y) = ((GetSystemMetrics(0) - fw) / 2, (GetSystemMetrics(1) - fh) / 2);
                let title = wide("DexNom Runtime");
                let hwnd = CreateWindowExW(
                    0,
                    name.as_ptr(),
                    title.as_ptr(),
                    STYLE | VISIBLE,
                    x.max(0),
                    y.max(0),
                    fw,
                    fh,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    instance,
                    std::ptr::null_mut(),
                );
                if hwnd.is_null() {
                    anyhow::bail!("CreateWindowExW: {}", std::io::Error::last_os_error());
                }
                let button_class = wide("BUTTON");
                let cancel = wide("Cancel");
                let button = CreateWindowExW(
                    0,
                    button_class.as_ptr(),
                    cancel.as_ptr(),
                    0x4000_0000 | VISIBLE,
                    w - s(20) - s(96),
                    h - s(16) - s(30),
                    s(96),
                    s(30),
                    hwnd,
                    std::ptr::without_provenance_mut(CANCEL),
                    instance,
                    std::ptr::null_mut(),
                );
                if !button.is_null() {
                    SendMessageW(button, WM_SETFONT, body as usize, 1);
                }
                SetForegroundWindow(hwnd);
                SetTimer(hwnd, 1, 100, std::ptr::null_mut());
                let mut msg: Msg = std::mem::zeroed();
                while GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&raw const msg);
                    DispatchMessageW(&raw const msg);
                }
                Ok(())
            })();
            if let Some(c) = CONTEXT.with(|c| c.borrow_mut().take()) {
                for object in [c.heading, c.body, c.accent, c.track] {
                    DeleteObject(object);
                }
            }
            result
        }
    }

    /// Ends the window: cancelled (the job's processes ended) when asked by
    /// the user, not when the work is finished.
    unsafe fn close(hwnd: Hwnd, c: &Context, cancel: bool) {
        if c.stopping.replace(true) {
            return;
        }
        if cancel {
            c.shared.cancel.store(true, Ordering::Relaxed);
            c.job.kill();
        }
        // SAFETY: our own window, on its thread.
        unsafe { DestroyWindow(hwnd) };
    }

    unsafe extern "system" fn proc_(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize {
        let handled = CONTEXT.with(|c| {
            let c = c.try_borrow().ok()?;
            let c = c.as_ref()?;
            // SAFETY: messages of our window, on its thread.
            unsafe {
                match msg {
                    WM_CLOSE => close(hwnd, c, true),
                    WM_COMMAND if w & 0xFFFF == CANCEL => close(hwnd, c, true),
                    WM_TIMER => {
                        c.phase.set(c.phase.get().wrapping_add(1));
                        if view(&c.shared).finished {
                            close(hwnd, c, false);
                        } else {
                            InvalidateRect(hwnd, std::ptr::null(), 0);
                        }
                    }
                    WM_ERASEBKGND => return Some(1),
                    WM_PAINT => paint(hwnd, c),
                    WM_DESTROY => PostQuitMessage(0),
                    _ => return None,
                }
            }
            Some(0)
        });
        match handled {
            Some(result) => result,
            // SAFETY: the default handling of a message we do not take.
            None => unsafe { DefWindowProcW(hwnd, msg, w, l) },
        }
    }

    unsafe fn paint(hwnd: Hwnd, c: &Context) {
        let s = |v: i32| v * c.dpi / 96;
        let v = view(&c.shared).clone();
        let seconds = v.began.map_or(0, |b| b.elapsed().as_secs());
        let step = if v.step.is_empty() { "Getting ready".to_owned() } else { v.step.clone() };
        // SAFETY: painting our own window into a bitmap of the same size,
        // every object selected out again and released.
        unsafe {
            let mut ps: Paint = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &raw mut ps);
            let mut all = Rect::default();
            GetClientRect(hwnd, &raw mut all);
            let (w, h) = (all.right, all.bottom);
            let mem = CreateCompatibleDC(hdc);
            let bitmap = CreateCompatibleBitmap(hdc, w, h);
            let old_bitmap = SelectObject(mem, bitmap);
            FillRect(mem, &raw const all, GetSysColorBrush(5));
            SetBkMode(mem, 1);
            SetTextColor(mem, GetSysColor(8));
            let old_font = SelectObject(mem, c.heading);
            let text = |font: *mut c_void, words: &str, top: i32, height: i32| {
                SelectObject(mem, font);
                let words = wide(words);
                let mut r = Rect { left: s(20), top, right: w - s(20), bottom: top + height };
                // Left, word wrap, no & prefixes.
                DrawTextW(mem, words.as_ptr(), -1, &raw mut r, 0x0010 | 0x0800);
            };
            text(c.heading, "Preparing the game", s(14), s(28));
            text(c.body, &step, s(48), s(20));
            let bar = Rect { left: s(20), top: s(74), right: w - s(20), bottom: s(92) };
            FillRect(mem, &raw const bar, c.track);
            let span = bar.right - bar.left;
            let filled = match fraction(&v) {
                Some(f) => Rect { right: bar.left + (span as f64 * f) as i32, ..bar },
                None => {
                    let block = span / 4;
                    let at = (c.phase.get() % 30) as i32 * (span + block) / 30 - block;
                    Rect { left: bar.left + at.max(0), right: bar.left + (at + block).min(span), ..bar }
                }
            };
            if filled.right > filled.left {
                FillRect(mem, &raw const filled, c.accent);
            }
            text(c.body, &detail(&v, seconds), s(98), s(20));
            text(c.body, &format!("{NOTE}\n{LIMIT}"), s(128), h - s(128) - s(52));
            BitBlt(hdc, 0, 0, w, h, mem, 0, 0, 0x00CC_0020);
            SelectObject(mem, old_font);
            SelectObject(mem, old_bitmap);
            DeleteObject(bitmap);
            DeleteDC(mem);
            EndPaint(hwnd, &raw const ps);
        }
    }
}

#[allow(dead_code)] // the console warmer reports errors to stderr
pub(super) fn show_error(text: &str) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(owner: *mut c_void, text: *const u16, title: *const u16, flags: u32) -> i32;
    }
    let text: Vec<_> = text.encode_utf16().chain([0]).collect();
    let title: Vec<_> = "DexNom Runtime".encode_utf16().chain([0]).collect();
    // SAFETY: the two strings are NUL terminated and live for the call.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), 0x10) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_lines_are_names_of_ours_and_values() {
        let text = "# this PC\n VICTORY_TEXTURE_MAX = 512 \n\nPATH=C:\\x\nVICTORY_lower=1\nVICTORY_=1\n\
                    VICTORY_DATA_DIR=C:\\elsewhere\nVICTORY_FILL_WORKERS=3\nVICTORY_TEXTURE_MAX=1024\nnot a setting\n";
        assert_eq!(parse_settings(text), [("VICTORY_FILL_WORKERS", "3"), ("VICTORY_TEXTURE_MAX", "1024")]);
        assert!(parse_settings("").is_empty());
    }

    #[test]
    fn the_console_is_the_larger_one_unless_the_smaller_is_asked_for() {
        assert_eq!(console(None, ""), "series-x");
        assert_eq!(console(None, "VICTORY_CONSOLE=series-s\n"), "series-s");
        assert_eq!(console(None, "VICTORY_CONSOLE = series-x\n"), "series-x");
        assert_eq!(console(None, "VICTORY_CONSOLE=xbox one\n"), "series-x");
        // The environment the launcher was started from wins over the file.
        assert_eq!(console(Some("series-x"), "VICTORY_CONSOLE=series-s\n"), "series-x");
        assert_eq!(console(Some(" series-s "), ""), "series-s");
    }

    #[test]
    fn the_play_set_comes_first_and_the_file_and_environment_win() {
        let o = Options::default();
        let none = settings("", &o, |_| false);
        assert!(none.contains(&("VICTORY_THIN", "1", "play set")));
        assert!(none.contains(&("VICTORY_JOIN_PARTS", "8", "play set")));
        assert!(!none.iter().any(|s| s.0 == "VICTORY_UNDER_WIDE"));
        let file = "VICTORY_JOIN_PARTS=4\nVICTORY_WORKING_SET_MAX_MB=12000\n";
        let mine = settings(file, &o, |n| n == "VICTORY_RELAY");
        assert!(mine.contains(&("VICTORY_JOIN_PARTS", "4", SETTINGS_FILE)));
        assert!(mine.contains(&("VICTORY_WORKING_SET_MAX_MB", "12000", SETTINGS_FILE)));
        assert_eq!(mine.iter().filter(|s| s.0 == "VICTORY_JOIN_PARTS").count(), 1);
        assert!(!mine.iter().any(|s| s.0 == "VICTORY_RELAY"), "the environment's own");
        let safe = settings("", &Options { safe: true, rt: true, ..Default::default() }, |_| false);
        assert!(safe.contains(&("VICTORY_UNDER_WIDE", "0", "play set")));
        assert!(safe.contains(&("VICTORY_BVH_BUILDER", "1", "play set")));
        assert!(!safe.iter().any(|s| s.0 == "VICTORY_THIN"));
    }

    #[test]
    fn options_read_flags_jobs_and_the_game() {
        let args = |a: &[&str]| options(a.iter().map(std::ffi::OsString::from));
        assert_eq!(args(&[]).unwrap(), Options::default());
        let o = args(&["--safe", "--jobs", "3", "C:\\g\\game.exe"]).unwrap();
        assert!(o.safe && o.jobs == Some(3) && o.game.as_deref() == Some(Path::new("C:\\g\\game.exe")));
        assert!(args(&["--jobs", "0"]).is_err());
        assert!(args(&["a.exe", "b.exe"]).is_err());
    }

    #[test]
    fn the_steps_lines_are_read() {
        assert_eq!(
            progress("31234 shaders in the cache, 12 do not translate, 401 s"),
            Some(Progress::ShadersDone { shaders: 31234, failed: 12 })
        );
        assert_eq!(progress("3000 shaders in the cache, 41 s"), Some(Progress::Shaders(3000)));
        assert_eq!(progress("translation 0a1Bff"), Some(Progress::Translation("0a1Bff".into())));
        assert_eq!(progress("translation not hex"), None);
        assert_eq!(
            progress("83603 pipelines known, 2642 made before (5a9c698bb57471f4), 0 bad; 286 to make, 2 processes"),
            Some(Progress::Plan { to_make: 286 })
        );
        assert_eq!(progress("120 of 286, 40 s"), Some(Progress::Pipelines { made: 120, of: 286 }));
        assert_eq!(progress("2928 to put in the pipeline library"), Some(Progress::ToStore(2928)));
        assert_eq!(progress("500 of 2928 in the library, 12 s"), Some(Progress::Library(500)));
        assert_eq!(progress("2928 in the library in 70 s (0 not saved)"), None);
        assert_eq!(
            progress(
                "286 made in 61 s (3 have no host pipeline, 0 ended their process); ms each: median 80.1, p90 300.2, p99 900.0, most 1200, sum 30 s"
            ),
            Some(Progress::PipelinesDone(286))
        );
        // Other lines of the two steps say nothing to the bar.
        assert_eq!(progress("pipeline 12 00ff: hung for 180 s"), None);
        assert_eq!(
            progress("4 of 9 translations an earlier build of the translator had cached translated again, 0 came out different"),
            None
        );
        assert_eq!(progress("nothing"), None);
        // Nor do the pipeline step's lines behind its switches (`warm/timing.rs`, `warm.rs`).
        for line in [
            "warm-timing phase=make wall_s=770.1 pipelines=3255 create_ms=412000 creates=3255 processes=83",
            "warm-timing phase=plan fingerprint=29052ceff9eaa572 translation=3d4699ac00269ec2 driver=0x20000f000a listed_done=3255 listed_library=3255 early=3254 commit_free_mb=9000 physical_free_mb=12000 jobs=4",
            "warm-verify asked=3268 in_library=3261 missing=0 mixed=0 unkept=0 no_host_pipeline=7 unanswered=0 seconds=41.5",
            "pipeline 12: the check ended on it (exit code: 9); taken for missing",
        ] {
            assert_eq!(progress(line), None, "{line}");
        }
    }

    #[test]
    fn the_stamp_reads_back_what_was_written() {
        let stamp = Stamp { translation: "ab12".into(), game_size: 123_456_789, game_changed: 1_764_000_000, shaders: 31234 };
        assert_eq!(parse_stamp(&stamp_text(&stamp)), Some(stamp));
        assert_eq!(parse_stamp(""), None);
        assert_eq!(parse_stamp("translation ab\ngame 1\nshaders 2\n"), None, "a game line without its time");
        assert_eq!(parse_stamp("translation \ngame 1 2\nshaders 2\n"), None, "no key");
        assert_eq!(parse_stamp("translation ab\ngame 1 2\n"), None, "no count");
    }

    #[test]
    fn shaders_are_translated_unless_the_stamp_names_this_key_and_game() {
        let stamp = Stamp { translation: "k1".into(), game_size: 10, game_changed: 20, shaders: 5 };
        assert_eq!(todo(Some(&stamp), "k1", (10, 20), 0, 0), Todo { shaders: false, pipelines: 0 });
        assert_eq!(todo(Some(&stamp), "k1", (10, 20), 7, 0), Todo { shaders: false, pipelines: 7 });
        assert_eq!(todo(Some(&stamp), "k1", (10, 20), 0, 2928), Todo { shaders: false, pipelines: 2928 }, "only the library");
        assert!(todo(Some(&stamp), "k2", (10, 20), 0, 0).shaders, "another translator or its settings");
        assert!(todo(Some(&stamp), "k1", (11, 20), 0, 0).shaders, "another game executable");
        assert!(todo(Some(&stamp), "k1", (10, 21), 0, 0).shaders, "the game executable changed");
        assert!(todo(None, "k1", (10, 20), 0, 0).shaders, "never stamped");
    }

    #[test]
    fn preparing_is_skipped_by_the_flag_or_the_setting() {
        let o = Options::default();
        assert!(prepare_wanted(&o, None, ""));
        assert!(prepare_wanted(&o, None, "VICTORY_PREPARE=1\n"));
        assert!(!prepare_wanted(&o, None, "VICTORY_PREPARE = 0\n"));
        assert!(!prepare_wanted(&o, Some("0"), ""));
        assert!(prepare_wanted(&o, Some("1"), "VICTORY_PREPARE=0\n"), "the environment wins");
        assert!(!prepare_wanted(&Options { no_prepare: true, ..Default::default() }, None, ""));
        let parsed = options(["--no-prepare"].iter().map(std::ffi::OsString::from)).unwrap();
        assert!(parsed.no_prepare);
    }

    #[test]
    fn the_window_says_counts_and_fills_the_bar() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(31234), "31,234");
        assert_eq!(grouped(1_234_567), "1,234,567");
        let mut v = View { unit: "pipelines", done: 120, total: Some(286), ..View::default() };
        assert_eq!(detail(&v, 40), "120 of 286 pipelines, 40 s");
        assert!((fraction(&v).unwrap() - 120.0 / 286.0).abs() < 1e-9);
        v.done = 300;
        assert_eq!(fraction(&v), Some(1.0));
        let mut s = View { unit: "shaders", done: 40_000, total: Some(31234), estimated: true, ..View::default() };
        assert_eq!(detail(&s, 5), "40,000 of about 31,234 shaders, 5 s");
        assert_eq!(fraction(&s), Some(0.99), "an estimate is never shown full");
        s.total = None;
        assert_eq!(detail(&s, 5), "40,000 shaders, 5 s");
        assert_eq!(fraction(&s), None, "a moving bar");
        assert_eq!(detail(&View::default(), 0), "Starting, 0 s");
        assert_eq!(fraction(&View { total: Some(0), ..View::default() }), None);
    }

    #[test]
    fn a_step_inside_the_job_runs_and_its_lines_are_read() {
        let cmd = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
        let dir = tempfile::tempdir().unwrap();
        let mut log = File::create(dir.path().join("log.txt")).unwrap();
        let job = Job::new().unwrap();
        let mut seen = Vec::new();
        let ran = step(
            Command::new(&cmd)
                .args(["/d", "/c"])
                .raw_arg("echo 5 shaders in the cache, 0 do not translate, 1 s&echo translation abc&exit /b 3"),
            &mut log,
            &job,
            |p, _| seen.push(format!("{p:?}")),
        )
        .unwrap();
        assert_eq!(ran.status.code(), Some(3));
        assert_eq!(ran.shaders, Some(5));
        assert_eq!(ran.translation.as_deref(), Some("abc"));
        assert_eq!(seen.len(), 2);
        let logged = fs::read_to_string(dir.path().join("log.txt")).unwrap();
        assert!(logged.contains("translation abc") && logged.contains("exited with"));
    }

    #[test]
    fn killing_the_job_ends_its_process_and_what_that_started() {
        let cmd = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
        let dir = tempfile::tempdir().unwrap();
        let mut log = File::create(dir.path().join("log.txt")).unwrap();
        let job = Arc::new(Job::new().unwrap());
        let killer = {
            let job = job.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(500));
                job.kill();
            })
        };
        let began = Instant::now();
        // A child that starts a grandchild holding the pipe for a minute.
        let ran = step(
            Command::new(&cmd).args(["/d", "/c"]).raw_arg("echo 1 of 2, 0 s&ping -n 60 127.0.0.1 >nul"),
            &mut log,
            &job,
            |_, _| {},
        )
        .unwrap();
        killer.join().unwrap();
        assert!(!ran.status.success());
        assert!(began.elapsed().as_secs() < 20, "the step ended when the job was killed");
    }
}
