//! `victory replay`: a captured frame run again (docs/replay.md).

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Args, ValueEnum};
use victory_hle::replay::play::{self, Options};

#[derive(Clone, Copy, ValueEnum)]
enum Timing {
    /// Each list.
    Lists,
    /// Each command (adds some time of its own).
    Detailed,
}

#[derive(Clone, Copy, ValueEnum)]
enum Buffers {
    AsRecorded,
    /// All in the card's memory.
    Vram,
    /// All in the PC's memory.
    Sysmem,
}

#[derive(Args)]
pub(crate) struct Replay {
    /// The folder given as VICTORY_RECORD (its last capture) or a capture.
    folder: PathBuf,
    /// How often the frame is run.
    #[arg(long, default_value_t = 5)]
    loops: u32,
    /// Do not put back, between runs, what a run changed.
    #[arg(long)]
    no_restore: bool,
    #[arg(long, value_enum, default_value_t = Timing::Lists)]
    timing: Timing,
    /// Pipelines listed with detailed timing.
    #[arg(long, default_value_t = 20)]
    top: usize,
    /// Where the picture goes (default: replay.png in the capture).
    #[arg(long)]
    image: Option<PathBuf>,
    /// Run the frame unchanged first, and print both.
    #[arg(long)]
    compare: bool,
    /// Leave out unordered-access barriers.
    #[arg(long)]
    no_barriers: bool,
    /// Join barrier calls with no work between them.
    #[arg(long)]
    merge_barriers: bool,
    /// Leave out the argument clamps: what they bound is kept from a first run.
    #[arg(long)]
    skip_clamps: bool,
    /// The argument clamps in batches, as VICTORY_INDIRECT_BATCH does (2:
    /// a wait before every indirect dispatch).
    #[arg(long, num_args = 0..=1, default_missing_value = "1", default_value_t = 0)]
    batch_clamps: u32,
    /// Leave out the hash and compare passes over card buffers.
    #[arg(long)]
    skip_hash_passes: bool,
    /// Where buffers lie.
    #[arg(long, value_enum, default_value_t = Buffers::AsRecorded)]
    buffers: Buffers,
    /// With --buffers, only the buffers all of these match: `name=<text>`,
    /// `min=<bytes>`, `max=<bytes>`, `seen=<No, Cached, Combined>`,
    /// `id=<a>..<b>`, `placed`, or `!` and one of those (may be given several times).
    #[arg(long)]
    only_buffers: Vec<String>,
    /// One ExecuteCommandLists for the whole frame.
    #[arg(long)]
    one_submit: bool,
    /// Let copies of what the CPU wrote also overwrite what the card wrote in
    /// the replay (as the recorded commands say).
    #[arg(long)]
    no_merge: bool,
    /// A full wait after every draw, dispatch, copy and clear.
    #[arg(long)]
    wait_all: bool,
    /// Each list sent on its own, and waited for.
    #[arg(long)]
    wait_lists: bool,
    /// Milliseconds to wait after sending each submission: the card stands
    /// idle between them, as it does while the title prepares the next.
    #[arg(long, default_value_t = 0.0)]
    pace: f64,
    /// Keep the card's clocks up meanwhile (VICTORY_CARD_AWAKE=1).
    #[arg(long)]
    awake: bool,
    /// The system's breadcrumbs after every command (VICTORY_D3D12_DRED=light).
    #[arg(long)]
    breadcrumbs: bool,
    /// Run only these lists, by their place in the frame (`3..7`, or `5`);
    /// of the others only barriers.
    #[arg(long)]
    only: Option<String>,
    /// Leave out what runs a pipeline whose name or DXIL hash has this in it
    /// (may be given several times).
    #[arg(long = "skip-shader")]
    skip_shader: Vec<String>,
    /// Find the commands that make identical runs differ: each list is run
    /// this often from the same memory.
    #[arg(long, num_args = 0..=1, default_missing_value = "3")]
    diverge: Option<u32>,
    /// Find where the picture's variants are decided: from each list on, the
    /// rest of the frame is run this often from the same memory.
    #[arg(long, num_args = 0..=1, default_missing_value = "5")]
    diverge_picture: Option<u32>,
    /// Run each draw of one list (--lists) whose pipeline's name has this in
    /// it alone, --diverge times: how many outcomes it has.
    #[arg(long)]
    draws: Option<String>,
    /// Say which lists (with --lists: commands) change words of buffers:
    /// `<resource>:<offset>:<bytes>` (hexadecimal; repeatable).
    #[arg(long)]
    watch: Vec<String>,
    /// With --diverge-picture and one list in --lists: its commands (`0..900`)
    /// and how many are stepped over at a time.
    #[arg(long)]
    commands: Option<String>,
    #[arg(long, default_value_t = 1)]
    step: usize,
    /// With --diverge and --diverge-picture: only these lists (`3..7`).
    #[arg(long)]
    lists: Option<String>,
    /// With --diverge: the most commands named of one list.
    #[arg(long, default_value_t = 4)]
    roots: u32,
    /// Name resources the frame changes that the replay does not put back.
    #[arg(long)]
    check_written: bool,
    /// Run the frame twice and say which words the copies of the CPU's sides
    /// of card buffers bring that the card holds another value of, and what
    /// shaders wrote that was not declared as written.
    #[arg(long)]
    upcopies: bool,
    /// Name what the heap slots hold that a command's constants name:
    /// `<list>:<command>`.
    #[arg(long)]
    slots: Option<String>,
    /// Only write the DXIL of pipelines with this in their name to the
    /// capture's `shaders` folder.
    #[arg(long)]
    dump: Option<String>,
    /// Only write the frame's buffers and the commands of these lists (`3..7`).
    #[arg(long)]
    listing: Option<String>,
    /// Only write what the dispatches of these lists have bound (`3..7`).
    #[arg(long)]
    flow: Option<String>,
    /// With --flow: draws too.
    #[arg(long)]
    flow_draws: bool,
    /// With --flow: heap slots shown from each place named.
    #[arg(long, default_value_t = 40)]
    flow_slots: u32,
    /// Run the frame once and save textures as pictures in this folder, with
    /// what values they hold (see --texture, --until).
    #[arg(long)]
    images: Option<PathBuf>,
    /// With --images: `<resource>[.<subresource>]` (repeatable); none: all
    /// that the frame's shaders write.
    #[arg(long)]
    texture: Vec<String>,
    /// With --images and no --texture: from this many texels on.
    #[arg(long, default_value_t = 4096)]
    least: u64,
    /// With --images: the widest picture.
    #[arg(long, default_value_t = 960)]
    width: u32,
    /// With --images: the values too.
    #[arg(long)]
    raw: bool,
    /// The last command that runs, `<list>:<command>`; after it only barriers.
    #[arg(long)]
    until: Option<String>,
    /// Say which commands change the pixel: `<x>,<y>` of the presented
    /// picture, or `<resource>[.<subresource>]:<x>,<y>` of a texture
    /// (repeatable). With --lists, only those are looked into.
    #[arg(long)]
    pixel: Vec<String>,
    /// With --pixel: the size of the picture the points are of (`1280x720`),
    /// if it is another than the presented one's.
    #[arg(long)]
    of: Option<String>,
    /// With --pixel: depth targets too.
    #[arg(long)]
    depth: bool,
    /// With --pixel: leave out textures that shaders may write (unordered
    /// access).
    #[arg(long)]
    targets_only: bool,
    /// With --pixel: indirect calls whose draws are run one by one:
    /// `<list>:<command>` (repeatable).
    #[arg(long)]
    split: Vec<String>,
    /// Take shaders from this folder where it has them (`<hash>.dxil`, by the
    /// hash the runtime names the title's shader by).
    #[arg(long)]
    shaders: Option<PathBuf>,
    /// With --compare: the folder the second run's shaders are from.
    #[arg(long)]
    shaders_b: Option<PathBuf>,
    /// Only translate the capture's shaders, into this folder (for --shaders),
    /// with the translator's settings of this run. Containers are looked up in
    /// `containers` beside the capture, and first collected there from the
    /// pipelines earlier runs kept (the cache's `pipelines` folder), then from
    /// the title's files.
    #[arg(long)]
    retranslate: Option<PathBuf>,
    /// With --retranslate: the view heap's null slot, and where raw twins of
    /// views start, as the capture's shaders have them (0: none).
    #[arg(long, default_value_t = 0)]
    view_limit: u32,
    #[arg(long, default_value_t = 0)]
    raw_views: u32,
    /// With --retranslate: the widest wave of the host the shaders are translated for (64: an
    /// AMD card, with its float forms unless `VICTORY_HOST_RDNA=0`; 32: NVIDIA, where a
    /// console wave of 64 lanes becomes two host waves).
    #[arg(long, default_value_t = 64)]
    host_wave: u32,
    /// Use the D3D12 debug layer (slow).
    #[arg(long)]
    debug_layer: bool,
    /// More experiments on the frame, words with `,` between them: `work=none` (draws,
    /// dispatches and indirect executions do nothing: the price of the commands themselves) or
    /// `work=least` (one group, one instance); `leave=runs[+pipelines][+roots][+targets][+copies]`
    /// (those kinds of commands left out; `state` for the three in the middle);
    /// `records=kept|direct|live` (indirect executions of one record read the record a first
    /// run kept, or are direct calls of it, or direct calls with those of nothing left out);
    /// `drop-clamps` (with `records`: without the clamp passes); `no-pixels` (scissor
    /// rectangles of one texel); and `no-barriers`, `merge-barriers`, `skip-hash-passes`, `one-submit`,
    /// `skip-shader=<text>`, `only=<a>..<b>`.
    #[arg(long = "with")]
    with: Option<String>,
    /// Run the frame unchanged and as each of these says (the words of --with), turn by turn,
    /// --loops times each, and print a table of them (may be given several times; a name and
    /// `:` may stand before the words).
    #[arg(long)]
    variant: Vec<String>,
    /// With detailed timing: each timed command with its time, a line each, to this file (of
    /// a variant: the file's name with the variant's number).
    #[arg(long)]
    commands_out: Option<PathBuf>,
}

/// `3..7` (both included) or `5`.
fn range(text: &str) -> Option<(u32, u32)> {
    match text.split_once("..") {
        Some((a, b)) => Some((a.trim().parse().ok()?, b.trim().parse().ok()?)),
        None => text.trim().parse().ok().map(|n| (n, n)),
    }
}

/// Two numbers with `by` between them.
fn pair(text: &str, by: char) -> Option<(u32, u32)> {
    let (a, b) = text.split_once(by)?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

pub(crate) fn run(r: Replay) -> Result<()> {
    if let Some(text) = &r.dump {
        for line in play::dump(&r.folder, text)? {
            println!("{line}");
        }
        return Ok(());
    }
    if let Some(text) = &r.listing {
        let lists = range(text).with_context(|| format!("--listing {text}"))?;
        return play::listing(&r.folder, lists, &mut |line| println!("{line}"));
    }
    if let Some(text) = &r.flow {
        let lists = range(text).with_context(|| format!("--flow {text}"))?;
        return play::look::flow(&r.folder, lists, r.flow_draws, r.flow_slots, &mut |line| println!("{line}"));
    }
    if let Some(into) = &r.retranslate {
        return retranslate(&r.folder, into, r.view_limit, r.raw_views, r.host_wave);
    }
    let until = match &r.until {
        Some(text) => Some(
            text.split_once(':')
                .and_then(|(l, c)| Some((l.parse().ok()?, c.parse().ok()?)))
                .with_context(|| format!("--until {text}: not <list>:<command>"))?,
        ),
        None => None,
    };
    let only = match &r.only {
        Some(text) => Some(
            range(text)
                .with_context(|| format!("--only {text}: not a list or a range of lists (3..7)"))?,
        ),
        None => None,
    };
    let options = Options {
        loops: r.loops.max(1),
        restore: !r.no_restore,
        detailed: matches!(r.timing, Timing::Detailed),
        top: r.top,
        image: r.image,
        buffers: match r.buffers {
            Buffers::AsRecorded => play::Buffers::AsRecorded,
            Buffers::Vram => play::Buffers::Card,
            Buffers::Sysmem => play::Buffers::Pc,
        },
        only_buffers: r.only_buffers,
        no_barriers: r.no_barriers,
        merge_barriers: r.merge_barriers,
        skip_clamps: r.skip_clamps,
        batch_clamps: r.batch_clamps,
        skip_hash_passes: r.skip_hash_passes,
        one_submit: r.one_submit,
        merge: !r.no_merge,
        wait_all: r.wait_all,
        wait_lists: r.wait_lists,
        pace: r.pace,
        awake: r.awake,
        only,
        until,
        skip_shaders: r.skip_shader,
        shaders: r.shaders,
        shaders_b: r.shaders_b,
        compare: r.compare,
        debug: r.debug_layer,
        breadcrumbs: r.breadcrumbs,
        commands_out: r.commands_out.clone(),
        ..Options::default()
    };
    let options = match &r.with {
        Some(words) => options.with(words).with_context(|| format!("--with {words}"))?,
        None => options,
    };
    if let Some(text) = &r.slots {
        let (list, command) = text
            .split_once(':')
            .and_then(|(l, c)| Some((l.parse().ok()?, c.parse().ok()?)))
            .with_context(|| format!("--slots {text}: not <list>:<command>"))?;
        let player = play::Player::load(&r.folder, &options)?;
        return player.slots(list, command, &mut |line| println!("{line}"));
    }
    if let Some(folder) = &r.images {
        let mut which = Vec::new();
        for text in &r.texture {
            let (id, sub) = text.split_once('.').unwrap_or((text, "0"));
            let bad = || format!("--texture {text}");
            which.push((id.parse().with_context(bad)?, sub.parse().with_context(bad)?));
        }
        let images = play::look::Images {
            which,
            least: r.least,
            folder: folder.clone(),
            width: r.width,
            raw: r.raw,
        };
        let mut player = play::Player::load(&r.folder, &options)?;
        return player.images(&options, &images, &mut |line| println!("{line}"));
    }
    if !r.pixel.is_empty() {
        let mut player = play::Player::load(&r.folder, &options)?;
        let mut pixels = play::pixel::Pixels {
            depth: r.depth,
            written: !r.targets_only,
            ..Default::default()
        };
        if let Some(text) = &r.lists {
            pixels.lists = Some(range(text).with_context(|| format!("--lists {text}"))?);
        }
        let of = match &r.of {
            Some(text) => Some(pair(text, 'x').with_context(|| format!("--of {text}"))?),
            None => None,
        };
        for text in &r.pixel {
            let bad = || format!("--pixel {text}");
            match text.split_once(':') {
                Some((what, at)) => {
                    let (id, sub) = what.split_once('.').unwrap_or((what, "0"));
                    let (x, y) = pair(at, ',').with_context(bad)?;
                    let id = id.parse().with_context(bad)?;
                    let sub = sub.parse().with_context(bad)?;
                    pixels.texels.push((id, sub, x, y));
                }
                None => {
                    let (mut x, mut y) = pair(text, ',').with_context(bad)?;
                    if let (Some((w, h)), Some((pw, ph))) = (of, player.picture_size()) {
                        x = x * pw / w.max(1);
                        y = y * ph / h.max(1);
                    }
                    pixels.points.push((x, y));
                }
            }
        }
        for text in &r.split {
            pixels
                .split
                .push(pair(text, ':').with_context(|| format!("--split {text}"))?);
        }
        return player.pixel(&options, &pixels, &mut |line| println!("{line}"));
    }
    if r.check_written {
        let mut player = play::Player::load(&r.folder, &options)?;
        return player.check_written(&mut |line| println!("{line}"));
    }
    if r.upcopies {
        let mut player = play::Player::load(&r.folder, &options)?;
        return player.upcopies(&options, &mut |line| println!("{line}"));
    }
    let mut watched = Vec::new();
    for text in &r.watch {
        let mut n = text
            .split(':')
            .map(|p| u64::from_str_radix(p.trim_start_matches("0x"), 16));
        let mut next = || {
            n.next()
                .and_then(Result::ok)
                .with_context(|| format!("--watch {text}"))
        };
        let id = text
            .split(':')
            .next()
            .and_then(|p| p.parse().ok())
            .with_context(|| format!("--watch {text}"))?;
        let _ = next();
        watched.push((id, next()?, next()?));
    }
    if let Some(runs) = r
        .diverge
        .or(r.diverge_picture)
        .or((!watched.is_empty()).then_some(2))
    {
        let lists = match &r.lists {
            Some(text) => Some(range(text).with_context(|| format!("--lists {text}"))?),
            None => None,
        };
        let search = play::diverge::Search {
            runs: runs.max(2),
            lists,
            roots: r.roots,
            wait_all: options.wait_all,
            options: options.clone(),
        };
        let mut player = play::Player::load(&r.folder, &options)?;
        if !watched.is_empty() {
            return player.watch(&search, &watched, &mut |line| println!("{line}"));
        }
        if let Some(text) = &r.draws {
            return player.diverge_draws(&search, text, &mut |line| println!("{line}"));
        }
        if r.diverge_picture.is_some() {
            let commands = match &r.commands {
                Some(text) => Some(range(text).with_context(|| format!("--commands {text}"))?),
                None => None,
            };
            return player
                .diverge_picture(&search, commands, r.step, &mut |line| println!("{line}"));
        }
        return player.diverge(&search, &mut |line| println!("{line}"));
    }
    if !r.variant.is_empty() {
        let mut variants = Vec::new();
        for (n, text) in r.variant.iter().enumerate() {
            let (name, words) = variant_name(text);
            let mut o = options.with(words).with_context(|| format!("--variant {text}"))?;
            o.commands_out = r.commands_out.as_ref().map(|p| numbered(p, n + 1));
            variants.push((name.to_owned(), o));
        }
        let reports = play::ladder(&r.folder, &options, &variants)?;
        for (what, report) in &reports {
            println!("{}", report.text(what));
        }
        print!("{}", table(&reports));
        return Ok(());
    }
    let reports = play::replay(&r.folder, &options)?;
    for (what, report) in &reports {
        println!("{}", report.text(what));
    }
    if let [(_, before), (_, after)] = &reports[..] {
        println!("{:+.2} ms", after.median_ms() - before.median_ms());
    }
    Ok(())
}

/// A variant's name and its words: `<name>:<words>`, or the words as the name.
fn variant_name(text: &str) -> (&str, &str) {
    match text.split_once(':') {
        Some((name, words)) if !name.contains(['=', ',']) => (name.trim(), words),
        _ => (text, text),
    }
}

/// `path` with `-<n>` before its extension.
fn numbered(path: &std::path::Path, n: usize) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = match path.extension() {
        Some(e) => format!("{stem}-{n}.{}", e.to_string_lossy()),
        None => format!("{stem}-{n}"),
    };
    path.with_file_name(name)
}

/// The reports of a ladder as a table: each run's medians, and the change against the first.
fn table(reports: &[(String, play::Report)]) -> String {
    let median = |v: &[f64]| {
        let mut v = v.to_vec();
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.0)
    };
    let width = reports.iter().map(|r| r.0.len()).max().unwrap_or(0).max(7);
    let mut t = format!(
        "{:width$}  {:>8}  {:>8}  {:>8}  {:>8}  {}\n",
        "variant", "frame ms", "lists ms", "copies", "change", "picture against the unchanged run's"
    );
    let first = reports.first().map_or(0.0, |r| median(&r.1.busy_ms));
    for (name, r) in reports {
        let picture = match r.against_unchanged {
            Some(db) if db.is_infinite() => "the same".to_owned(),
            Some(db) => format!("{db:.1} dB"),
            None => "-".to_owned(),
        };
        let busy = median(&r.busy_ms);
        t.push_str(&format!(
            "{name:width$}  {:8.2}  {busy:8.2}  {:8.2}  {:+8.2}  {picture}\n",
            r.median_ms(),
            median(&r.delta_ms),
            busy - first
        ));
    }
    t
}

/// Translates the capture's shaders into `into`.
fn retranslate(
    folder: &std::path::Path,
    into: &std::path::Path,
    view_limit: u32,
    raw_views: u32,
    host_wave: u32,
) -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let wanted = play::title_shaders(folder)?;
    let kept = play::find(folder)?.with_file_name("containers");
    std::fs::create_dir_all(&kept)?;
    std::fs::create_dir_all(into)?;
    let mut missing: std::collections::HashSet<&str> = wanted
        .iter()
        .map(|w| w.1.as_str())
        .filter(|h| !kept.join(format!("{h}.cdxil")).exists())
        .collect();
    // First in what earlier runs kept of the title's pipelines (`VICTORY_PIPELINE_BOOK=1`,
    // the cache's `pipelines` folder): every shader a run made a pipeline of is there, and
    // it is one file to read instead of the title's.
    if !missing.is_empty()
        && let Ok(book) = victory_core::Config::load().and_then(|cfg| cfg.cache_subdir("pipelines"))
    {
        let names: std::collections::HashSet<String> = missing.iter().map(|h| (*h).to_owned()).collect();
        let found = victory_hle::known_pipelines::containers(&book, &names);
        for (hash, bytes) in &found {
            std::fs::write(kept.join(format!("{hash}.cdxil")), bytes)?;
        }
        missing.retain(|h| !found.iter().any(|(name, _)| name == h));
        println!("{} containers taken from the pipelines earlier runs kept ({})", found.len(), book.display());
    }
    if !missing.is_empty() {
        println!("{} of {} containers are looked for in the title's files", missing.len(), wanted.len());
        for root in crate::default_paths(Vec::new())? {
            for entry in walkdir::WalkDir::new(root).into_iter().filter_map(std::result::Result::ok) {
                let size = entry.metadata().map_or(0, |m| m.len());
                if missing.is_empty() || !entry.file_type().is_file() || size > crate::shader::MAX_FILE {
                    continue;
                }
                let Ok(data) = std::fs::read(entry.path()) else { continue };
                for source in crate::shader::sources(&data) {
                    let Some(bytes) = source.bytes() else { continue };
                    let hash = blake3::hash(&bytes).to_hex()[..16].to_owned();
                    if missing.remove(hash.as_str()) {
                        std::fs::write(kept.join(format!("{hash}.cdxil")), &bytes[..])?;
                    }
                }
            }
        }
    }
    println!("{} containers not found", missing.len());
    // As a run on that host translates them: its widest wave, the float forms of the console's
    // own hardware only where the host is that hardware, and the loop limits of their own that
    // the run gives named shaders (`VICTORY_SHADER_LOOP_LIMITS`).
    victory_shader::emit::set_host_max_wave(host_wave);
    victory_shader::emit::set_host_rdna(
        std::env::var_os("VICTORY_HOST_RDNA").map_or(host_wave == 64, |v| v == "1"),
    );
    victory_shader::emit::set_view_heap_limit(view_limit);
    victory_shader::emit::set_raw_views(raw_views);
    let all: Vec<_> = wanted.iter().collect();
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let started = std::time::Instant::now();
    // `VICTORY_SHADER_CENSUS` set: `census.tsv` beside the shaders, a line for each, what the
    // console program is and the translated module's instructions by kind.
    let census = std::sync::Mutex::new(Vec::new());
    // Always: `tables.tsv` beside the shaders, a line for each, what the host binds for it
    // (`table_line`); a replay given the folder reads it for the constant buffers that are
    // root views (`VICTORY_ROOT_CONSTANTS=1`).
    let tables = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            s.spawn(|| {
                while let Some((stage, hash)) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let Ok(bytes) = std::fs::read(kept.join(format!("{hash}.cdxil"))) else { continue };
                    let own = play::own_loop_limit(&bytes);
                    match victory_shader::emit::with_loop_limit(own, || victory_shader::emit::translate(&bytes)) {
                        Ok(t) => {
                            let line = table_line(stage, hash, &bytes, &t);
                            tables.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(line);
                            if let Some(counts) = victory_shader::emit::census::take(&t.dxil) {
                                let line = census_line(stage, hash, &bytes, &counts.counts);
                                census.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(line);
                            }
                            if std::fs::write(into.join(format!("{hash}.dxil")), &t.dxil).is_ok() {
                                done.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        Err(e) => println!("{stage} {hash}: {e}"),
                    }
                }
            });
        }
    });
    let mut census = census.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !census.is_empty() {
        census.sort();
        let mut text = String::from("hash\tstage\twave64\tthreads\tlds_bytes\tcode_bytes");
        for kind in victory_shader::emit::census::KINDS {
            text.push('\t');
            text.push_str(kind);
        }
        text.push('\n');
        text.extend(census);
        std::fs::write(into.join("census.tsv"), text)?;
    }
    let mut tables = tables.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    tables.sort();
    // (The form the registers are read in: what a replay binds them as.)
    let mut text = format!("#form\t{}\n{TABLE_COLUMNS}\n", victory_shader::emit::table_constants_form());
    text.extend(tables);
    std::fs::write(into.join("tables.tsv"), text)?;
    println!("{} of {} shaders translated, {:.1} s", done.into_inner(), all.len(), started.elapsed().as_secs_f64());
    Ok(())
}

/// The columns of `tables.tsv` ([`table_line`]).
const TABLE_COLUMNS: &str = "hash\tstage\tuser_dwords\troot_cbvs\troot_srvs\troot_uavs\ttable_cbvs_declared\ttables_declared\troot\theap";

/// A line of `tables.tsv` ([`retranslate`]): the shader, the dwords of its user data, its root
/// views, how many constant buffers and how many tables its container says it reads through
/// tables, then the constant buffers the translation reads through registers of their own
/// (`register:root parameter:descriptor:bytes read:user-data dword of the table's base:1 if
/// also read at a computed offset`, `;` between them) and the root parameters of the tables that
/// still have a constant buffer read through the heap.
fn table_line(stage: &str, hash: &str, container: &[u8], t: &victory_shader::emit::HostShader) -> String {
    use victory_shader::{Container, FourCC, HwStage, ResourceType, RootType};
    let native = Container::parse(container).ok().and_then(|c| {
        let part = c.part(FourCC::DXIL).or(c.part(FourCC::ACCC))?;
        victory_shader::native_programs(part.data)
            .ok()?
            .into_iter()
            .find(|p| matches!(p.stage, HwStage::Vs | HwStage::Ps | HwStage::Cs | HwStage::Ms))
    });
    let (mut declared, mut slots) = (0, std::collections::BTreeSet::new());
    // (As the translator numbers user data: from 16 on where the table is spilled.)
    let (mut layout, mut first) = (Vec::new(), 0);
    if let Some(p) = &native {
        declared = p.used.iter().filter(|u| u.root == RootType::Table && u.kind == ResourceType::Cbv).count();
        slots = p.used.iter().filter(|u| u.root == RootType::Table).map(|u| u.slot).collect();
        first = if victory_shader::spill::is_spilled(p) { 16 } else { 0 };
        layout = p.layout.clone();
    }
    let base = |slot: u8| {
        layout
            .iter()
            .find(|rp| rp.root == RootType::Table && rp.slot == slot)
            .map_or_else(|| String::from("-"), |rp| u32::from(rp.user_data).saturating_sub(first).to_string())
    };
    let root: Vec<String> = t
        .table_cbvs
        .root
        .iter()
        .map(|c| format!("{}:{}:{}:{}:{}:{}", c.register, c.slot, c.descriptor, c.bytes, base(c.slot), u8::from(c.dynamic)))
        .collect();
    let heap: Vec<String> = t.table_cbvs.heap.iter().map(u8::to_string).collect();
    format!(
        "{hash}\t{stage}\t{}\t{}\t{}\t{}\t{declared}\t{}\t{}\t{}\n",
        t.user_data_dwords(),
        t.root_cbvs.len(),
        t.root_srvs.len(),
        t.root_uavs.len(),
        slots.len(),
        root.join(";"),
        heap.join(";"),
    )
}

/// A line of `census.tsv` ([`retranslate`]): the shader, its console program's wave size,
/// thread group, group-shared bytes and code size, and the translated module's counts.
fn census_line(stage: &str, hash: &str, container: &[u8], counts: &[u32]) -> String {
    use victory_shader::{Container, FourCC, HwStage, native::StageIo};
    let native = Container::parse(container).ok().and_then(|c| {
        let part = c.part(FourCC::DXIL).or(c.part(FourCC::ACCC))?;
        victory_shader::native_programs(part.data)
            .ok()?
            .into_iter()
            .find(|p| matches!(p.stage, HwStage::Vs | HwStage::Ps | HwStage::Cs | HwStage::Ms))
    });
    let mut line = format!("{hash}\t{stage}");
    match &native {
        Some(p) => {
            let (threads, lds) = match &p.io {
                StageIo::Cs(cs) => (format!("{}x{}x{}", cs.threads[0], cs.threads[1], cs.threads[2]), cs.lds_bytes()),
                _ => ("-".into(), 0),
            };
            line.push_str(&format!("\t{}\t{threads}\t{lds}\t{}", u8::from(p.wave64), p.code.len()));
        }
        None => line.push_str("\t-\t-\t0\t0"),
    }
    for n in counts {
        line.push_str(&format!("\t{n}"));
    }
    line.push('\n');
    line
}

#[cfg(test)]
mod tests {
    #[test]
    fn census_lines_have_a_column_for_every_kind() {
        let counts = [7u32; victory_shader::emit::census::KINDS.len()];
        // (not a container: the console program's columns are dashes)
        let line = super::census_line("compute", "0123456789abcdef", b"nothing", &counts);
        assert!(line.starts_with("0123456789abcdef\tcompute\t-\t-\t0\t0\t7"));
        assert_eq!(line.trim_end().split('\t').count(), 6 + counts.len());
    }

    #[test]
    fn variants_are_named_and_tabled() {
        assert_eq!(super::variant_name("empty: work=none,leave=runs"), ("empty", " work=none,leave=runs"));
        assert_eq!(super::variant_name("work=none"), ("work=none", "work=none"));
        assert_eq!(super::variant_name("only=3..7"), ("only=3..7", "only=3..7"));
        assert_eq!(super::numbered(std::path::Path::new("a/commands.tsv"), 2), std::path::PathBuf::from("a/commands-2.tsv"));
        let report = |ms: f64, db| super::play::Report {
            frame_ms: vec![ms + 4.0; 3],
            busy_ms: vec![ms; 3],
            delta_ms: vec![3.5; 3],
            against_unchanged: db,
            ..Default::default()
        };
        let table = super::table(&[
            ("unchanged".into(), report(28.0, Some(41.5))),
            ("empty".into(), report(3.25, Some(f64::INFINITY))),
        ]);
        let lines: Vec<&str> = table.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[1].starts_with("unchanged     32.00     28.00      3.50     +0.00  41.5 dB"), "{table}");
        assert!(lines[2].starts_with("empty          7.25      3.25      3.50    -24.75  the same"), "{table}");
    }

    #[test]
    fn ranges() {
        assert_eq!(super::range("3..7"), Some((3, 7)));
        assert_eq!(super::range("5"), Some((5, 5)));
        assert_eq!(super::range("x"), None);
        assert_eq!(super::pair("12,7", ','), Some((12, 7)));
        assert_eq!(super::pair("12", ','), None);
        assert_eq!(super::range("1..x"), None);
    }
}
