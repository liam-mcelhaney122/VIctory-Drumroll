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
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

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
            Some("--jobs") => {
                let n = args.next().and_then(|v| v.to_str()?.parse::<usize>().ok()).filter(|&n| n > 0);
                o.jobs = Some(n.context("--jobs needs a number of processes")?);
            }
            _ if o.game.is_none() => o.game = Some(PathBuf::from(a)),
            _ => bail!("Usage\n[--rt] [--safe] [--warp] [--jobs N] [game executable]"),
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
    if warm {
        let jobs = o.jobs.or_else(|| {
            parse_settings(&file).into_iter().find(|(n, _)| *n == "VICTORY_WARM_JOBS").and_then(|(_, v)| v.parse().ok())
        });
        return preload(child, &game, &path, &mut log, jobs.unwrap_or(WARM_JOBS));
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
/// driver's cache has them), each logged and shown.
fn preload(child: Command, game: &Path, path: &Path, log: &mut File, jobs: usize) -> anyhow::Result<()> {
    let root = game.parent().context("Game install folder is missing")?;
    println!("Translating the shaders of {}\nLive log: {}", root.display(), path.display());
    let shaders = step(clone(&child).arg("shaders").arg(root), log)?;
    let translated = shaders.1.as_deref().and_then(translated_count);
    if !shaders.0.success() || translated.is_none_or(|n| n == 0) {
        bail!("The shader step did not translate anything ({}). See the log\n{}", shaders.0, path.display());
    }
    println!("Making the pipelines earlier runs drew with, {jobs} processes at once");
    let jobs = jobs.to_string();
    let warm = step(clone(&child).args(["warm", "--used", "--jobs", jobs.as_str()]), log)?;
    if !warm.0.success() {
        bail!("The pipeline step ended with {}. See the log\n{}", warm.0, path.display());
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

/// Runs one step, its output into the log and onto the console; its exit
/// and the last line that sums it up.
fn step(command: &mut Command, log: &mut File) -> anyhow::Result<(ExitStatus, Option<String>)> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut worker = command
        .stdout(Stdio::piped())
        .stderr(log.try_clone()?)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .context("Could not start DexNom Runtime")?;
    let stdout = worker.stdout.take().context("Warm-up output pipe is missing")?;
    let mut last = None;
    for line in BufReader::new(stdout).lines() {
        let line = line?;
        writeln!(log, "{line}")?;
        let _ = writeln!(std::io::stdout().lock(), "{line}");
        if line.contains(" shaders in the cache, ") || line.contains(" made in ") {
            last = Some(line);
        }
    }
    let status = worker.wait()?;
    writeln!(log, "VIctory exited with {status}")?;
    Ok((status, last))
}

/// The shaders in the cache from `victory shaders`' last line: "N shaders
/// in the cache, M do not translate, S s".
fn translated_count(line: &str) -> Option<u64> {
    line.split_whitespace().next()?.parse().ok()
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
    fn the_shader_steps_count_is_read() {
        assert_eq!(translated_count("31234 shaders in the cache, 12 do not translate, 401 s"), Some(31234));
        assert_eq!(translated_count("nothing"), None);
    }
}
