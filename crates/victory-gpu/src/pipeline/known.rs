//! Every pipeline the title has ever created, kept on disk
//! (`VICTORY_PIPELINE_BOOK=1`), and their host pipelines made ahead of a run
//! (`victory warm`), so that the driver's own cache on disk has them before
//! a draw asks for one.
//!
//! The title creates 84,000 pipelines while it loads and draws with some
//! 2,000 of them; which ones is known from earlier runs (`library`), and
//! those are made during loading. One met for the first time (a place never
//! seen, or everything after a change of the translator or of the driver) is
//! compiled when a draw wants it. Making all of them in the running title
//! (`VICTORY_EARLY_ALL=1`) ended it inside the driver's compiler; made here,
//! a compiler that crashes or hangs ends a child process, costs that pipeline
//! alone and is named in `warm-bad.txt`.
//!
//! Two files beside the library, both only ever added to (a torn end is cut
//! off): `known-shaders.bin` (stage, hash, length, container) and
//! `known-pipelines.bin` (length, then the key, the shaders' stages and
//! hashes, and the graphics state). They hold the title's own code: they stay
//! in the cache folder.

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::PCSTR;

use super::Shader;
use super::host::{GraphicsState, HostPipeline};

mod writer;

const SHADERS: &str = "known-shaders.bin";
const PIPELINES: &str = "known-pipelines.bin";
/// Under `VICTORY_TITLE_ROOTS=1` (`crate::rootlayout`): per pipeline (length, then its key and
/// the blob of the title root signature it names), so that `victory warm` makes it with the fixed
/// layout of that signature.
const ROOTS: &str = "known-roots.bin";
/// Stages by their number in the files.
const STAGES: [&str; 8] =
    ["vertex", "pixel", "domain", "hull", "geometry", "compute", "amplification", "mesh"];

/// `VICTORY_PIPELINE_BOOK=1`: the pipelines the title creates are kept.
fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_PIPELINE_BOOK").is_some_and(|v| v == "1"))
}

struct Book {
    dir: PathBuf,
    keys: HashSet<[u8; 16]>,
    shaders: HashSet<[u8; 32]>,
    /// Not yet written: shaders, pipelines, root signatures.
    new: [Vec<u8>; 3],
    added: usize,
}

struct Recorder {
    book: Mutex<Book>,
    writer: writer::Writer,
}

static BOOK: OnceLock<Option<Recorder>> = OnceLock::new();

fn book() -> Option<&'static Recorder> {
    BOOK.get_or_init(|| {
        let dir = super::library::folder().filter(|_| on())?;
        std::fs::create_dir_all(&dir).ok()?;
        let mut keys = HashSet::new();
        let mut shaders = HashSet::new();
        let ends = [
            walk_shaders(&dir, |_, hash, _, _| { let _ = shaders.insert(hash); }),
            walk_pipelines(&dir, |_, bytes| {
                keys.extend(bytes.first_chunk::<16>().copied());
            }),
            walk_entries(&dir, ROOTS, |_, _| {}),
        ];
        for (file, end) in [SHADERS, PIPELINES, ROOTS].iter().zip(ends) {
            let path = dir.join(file);
            if std::fs::metadata(&path).is_ok_and(|m| m.len() > end)
                && let Ok(f) = std::fs::OpenOptions::new().write(true).open(&path)
            {
                let _ = f.set_len(end);
            }
        }
        tracing::info!(pipelines = keys.len(), shaders = shaders.len(), "title pipelines known from earlier runs");
        Some(Recorder {
            writer: writer::Writer::start(flush).ok()?,
            book: Mutex::new(Book { dir, keys, shaders, new: Default::default(), added: 0 }),
        })
    })
    .as_ref()
}

/// The title created a pipeline.
pub(super) fn note(key: &str, shaders: &[Arc<Shader>], graphics: Option<&GraphicsState>, root: Option<&[u8]>) {
    let Some(recorder) = book() else { return };
    let mut id = [0u8; 16];
    for (at, b) in id.iter_mut().enumerate() {
        *b = key.get(2 * at..2 * at + 2).and_then(|x| u8::from_str_radix(x, 16).ok()).unwrap_or(0);
    }
    let mut book = recorder.book.lock().unwrap_or_else(|e| e.into_inner());
    if shaders.is_empty() || !book.keys.insert(id) {
        return;
    }
    let mut entry = id.to_vec();
    entry.push(shaders.len() as u8);
    for s in shaders {
        let hash = *blake3::hash(&s.container).as_bytes();
        let stage = STAGES.iter().position(|&x| x == s.stage).unwrap_or(0) as u8;
        entry.push(stage);
        entry.extend(hash);
        if book.shaders.insert(hash) {
            let new = &mut book.new[0];
            new.push(stage);
            new.extend(hash);
            new.extend((s.container.len() as u32).to_le_bytes());
            new.extend(&s.container);
        }
    }
    entry.push(u8::from(graphics.is_some()));
    if let Some(g) = graphics {
        g.put(&mut entry);
    }
    book.new[1].extend((entry.len() as u32).to_le_bytes());
    book.new[1].extend(entry);
    if let Some(root) = root {
        book.new[2].extend(((16 + root.len()) as u32).to_le_bytes());
        book.new[2].extend(id);
        book.new[2].extend(root);
    }
    book.added += 1;
}

/// Appends pipelines noted since the last successful write, if the book is active.
pub fn flush() {
    let Some(Some(recorder)) = BOOK.get() else { return };
    flush_book(&recorder.book);
}

/// Gives the existing writer a short chance to save after the fatal GPU report.
pub fn flush_on_gpu_failure() {
    if let Some(Some(recorder)) = BOOK.get() {
        recorder.writer.request_flush(std::time::Duration::from_millis(250));
    }
}

fn flush_book(book: &Mutex<Book>) {
    // The timer and shutdown may both flush. Keep their writes in order while
    // allowing the title to note more pipelines during disk I/O.
    static WRITER: Mutex<()> = Mutex::new(());
    let _writer = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    let (dir, mut new, added) = {
        let mut book = book.lock().unwrap_or_else(|e| e.into_inner());
        if book.added == 0 {
            return;
        }
        (book.dir.clone(), std::mem::take(&mut book.new), std::mem::take(&mut book.added))
    };
    for (file, bytes) in [SHADERS, PIPELINES, ROOTS].into_iter().zip(&mut new) {
        if bytes.is_empty() {
            continue;
        }
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(file))
            .and_then(|f| append_bytes(f, bytes));
        if let Err(e) = written {
            let mut book = book.lock().unwrap_or_else(|e| e.into_inner());
            for (mut older, newer) in new.into_iter().zip(&mut book.new) {
                if !older.is_empty() {
                    older.append(newer);
                    *newer = older;
                }
            }
            book.added += added;
            drop(book);
            tracing::warn!(error = %e, file, "keeping unwritten title pipelines for retry");
            return;
        }
    }
    tracing::info!(pipelines = added, "title pipelines written down");
}

/// A failed append may already have written a prefix of a record.
fn append_bytes(mut out: impl Write, bytes: &mut Vec<u8>) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let mut written = 0;
    let result = loop {
        if written == bytes.len() {
            break Ok(());
        }
        match out.write(&bytes[written..]) {
            Ok(0) => break Err(Error::from(ErrorKind::WriteZero)),
            Ok(n) => written += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => break Err(e),
        }
    };
    bytes.drain(..written);
    result
}

/// Calls `f` with each container's stage, hash, place and length; where the
/// last whole one ends.
fn walk_shaders(dir: &Path, mut f: impl FnMut(u8, [u8; 32], u64, u32)) -> u64 {
    let Ok(file) = std::fs::File::open(dir.join(SHADERS)) else { return 0 };
    let len = file.metadata().map_or(0, |m| m.len());
    let mut file = std::io::BufReader::new(file);
    let mut at = 0;
    let mut head = [0u8; 37];
    while file.read_exact(&mut head).is_ok() {
        let size = u32::from_le_bytes([head[33], head[34], head[35], head[36]]);
        if at + 37 + u64::from(size) > len || file.seek_relative(i64::from(size)).is_err() {
            break;
        }
        let mut hash = [0; 32];
        hash.copy_from_slice(&head[1..33]);
        f(head[0], hash, at + 37, size);
        at += 37 + u64::from(size);
    }
    at
}

/// Calls `f` with each pipeline's number and entry; where the last whole one
/// ends.
fn walk_pipelines(dir: &Path, f: impl FnMut(usize, &[u8])) -> u64 {
    walk_entries(dir, PIPELINES, f)
}

/// [`walk_pipelines`] for any file of length-prefixed entries.
fn walk_entries(dir: &Path, file: &str, mut f: impl FnMut(usize, &[u8])) -> u64 {
    let bytes = std::fs::read(dir.join(file)).unwrap_or_default();
    let (mut at, mut n) = (0, 0);
    while let Some(head) = bytes.get(at..at + 4) {
        let size = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let Some(entry) = bytes.get(at + 4..at + 4 + size) else { break };
        f(n, entry);
        (at, n) = (at + 4 + size, n + 1);
    }
    at as u64
}

/// The containers of the shaders known in `dir` whose names (the 16 hex digits a run's log
/// names a shader by: the start of the container's BLAKE3) `wanted` holds, each once.
/// A replay's `--retranslate` takes from here what the title's files do not hold as plain
/// containers (17 of the 1,467 shaders of a cutscene frame were only here).
pub fn containers(dir: &Path, wanted: &HashSet<String>) -> Vec<(String, Vec<u8>)> {
    let mut places = Vec::new();
    let mut seen = HashSet::new();
    walk_shaders(dir, |_, hash, at, size| {
        let name: String = hash[..8].iter().map(|b| format!("{b:02x}")).collect();
        if wanted.contains(&name) && seen.insert(name.clone()) {
            places.push((name, at, size));
        }
    });
    let Ok(mut file) = std::fs::File::open(dir.join(SHADERS)) else { return Vec::new() };
    let mut out = Vec::new();
    for (name, at, size) in places {
        let mut bytes = vec![0; size as usize];
        if file.seek(SeekFrom::Start(at)).is_ok() && file.read_exact(&mut bytes).is_ok() {
            out.push((name, bytes));
        }
    }
    out
}

/// How many pipelines are known in `dir`.
pub fn count(dir: &Path) -> usize {
    let mut n = 0;
    walk_pipelines(dir, |_, _| n += 1);
    n
}

/// The key of each pipeline known in `dir`, as the early list has it.
pub fn keys(dir: &Path) -> Vec<String> {
    let mut all = Vec::new();
    walk_pipelines(dir, |_, e| {
        all.push(e.get(..16).unwrap_or_default().iter().map(|b| format!("{b:02x}")).collect());
    });
    all
}

/// For `victory warm --used` under `VICTORY_TITLE_ROOTS` (`crate::rootlayout`): per pipeline in
/// the file, what the other layout's form of the same title pipeline shares with it (a hash of
/// its shaders and graphics state: the entry without its key), and whether it names a title root
/// signature (the fixed layout's form). `None` without the switch.
///
/// A title pipeline has a key per layout, and the early list holds the key a run drew with: a
/// pipeline drawn only in runs of one layout was made by the warm step in that layout alone, and
/// the other was compiled in the run that first drew with it (`rl-ab1`: nine such).
pub fn forms(dir: &Path) -> Option<Vec<(u64, bool)>> {
    if !crate::rootlayout::on() {
        return None;
    }
    let mut rooted: HashSet<[u8; 16]> = HashSet::new();
    walk_entries(dir, ROOTS, |_, bytes| {
        if let Some((id, _)) = bytes.split_first_chunk::<16>() {
            rooted.insert(*id);
        }
    });
    let mut out = Vec::new();
    walk_pipelines(dir, |_, e| out.push(form_of(e, &rooted)));
    Some(out)
}

/// [`forms`] for one entry of the pipelines' file.
fn form_of(entry: &[u8], rooted: &HashSet<[u8; 16]>) -> (u64, bool) {
    let (id, rest) = entry.split_at(entry.len().min(16));
    let hash = blake3::hash(rest);
    let group = u64::from_le_bytes(hash.as_bytes()[..8].try_into().unwrap_or([0; 8]));
    (group, <[u8; 16]>::try_from(id).is_ok_and(|id| rooted.contains(&id)))
}

/// Whether the run uses both root layouts (`VICTORY_AB` naming `VICTORY_TITLE_ROOTS`): the warm
/// step then makes both forms of every pipeline an earlier run drew with; else, under the
/// switch, the fixed layout's form.
pub fn both_forms() -> bool {
    crate::rootlayout::alternates()
}

/// What a driver's cached pipelines depend on besides the title's: the
/// translator with its settings, and the driver.
pub fn fingerprint() -> String {
    let mut h = blake3::Hasher::new();
    h.update(&crate::shader_cache::translation());
    if let Some(host) = crate::host::host() {
        h.update(&host.driver().to_le_bytes());
    }
    h.finalize().to_hex()[..16].to_owned()
}

/// What tells one set of shader translations from another (the shader
/// cache's build key), as hex: unlike [`fingerprint`] the driver is not in
/// it. Opens the host, as a translation does.
pub fn translation_key() -> String {
    crate::shader_cache::translation().iter().map(|b| format!("{b:02x}")).collect()
}

/// The host pipeline library a run loads from is kept in `dir` (the
/// pipelines folder): what is made from now on is stored there and
/// [`save_library`] writes it, as at the end of a run.
pub fn use_library(dir: PathBuf) {
    super::library::use_pipeline_cache(dir);
}

/// Writes the library now if anything was added; false if it could not
/// be (or there is no library).
pub fn save_library() -> bool {
    super::library::save(true)
}

/// The translations of earlier runs are in `dir` (the pipeline library is
/// not used: what is made here is the driver's to keep).
pub fn use_translations(dir: PathBuf) {
    crate::shader_cache::use_shader_cache(dir);
}

/// What [`fingerprint`] is made of, for a line that says which part changed: the translation
/// key's first 16 hex digits, the driver's version (0 without an adapter, `None` without a
/// host), and the host settings inside the translation key (`victory_shader::emit::host_settings`:
/// widest wave, view heap limit, raw twins, RDNA bits, split group base). Two of those five are
/// found by making descriptor heaps of 2^22 and 2^21 views (`descriptor::host::probe_view_limit`),
/// in every process anew: a heap that is refused for want of memory gives another key. Opens the
/// host.
pub fn fingerprint_parts() -> (String, Option<i64>, [u32; 5]) {
    // (The key first: it is what probes the host.)
    let translation: String = crate::shader_cache::translation()[..8].iter().map(|b| format!("{b:02x}")).collect();
    (translation, crate::host::host().map(|host| host.driver()), victory_shader::emit::host_settings())
}

/// Opens the host device now (it is opened by the first pipeline otherwise); whether there is one.
pub fn open_host() -> bool {
    crate::host::host().is_some()
}

/// From now on this process only loads: [`make`] reports what the library's file holds and makes
/// nothing (`VICTORY_WARM_VERIFY=1`).
pub fn probe_only() {
    super::library::probe_only();
}

/// The parts earlier `victory warm` workers left in `dir` ([`save_part`]) are loaded from before
/// anything is compiled; how many the host took. Opens the host.
pub fn use_parts(dir: &Path) -> usize {
    super::library::use_parts(dir)
}

/// The names of the pipelines this process stores are kept from now on, for [`save_part`].
pub fn record_part() {
    super::library::record_stored();
}

/// Writes what this process compiled as a part at `path`; false if it could not be written.
pub fn save_part(path: &Path) -> bool {
    super::library::save_part(path)
}

/// [`take_outcome`]'s bits.
pub const LOADED: u8 = super::library::SEEN_LOADED;
pub const FROM_PART: u8 = super::library::SEEN_PART;
pub const MADE: u8 = super::library::SEEN_MADE;
pub const MISSING: u8 = super::library::SEEN_MISSING;
pub const UNKEPT: u8 = super::library::SEEN_UNKEPT;

/// What the library did for the pipelines this thread made since the last asking, as bits:
/// loaded from its file, loaded from a part, compiled, missing (a load-only process), never
/// kept. [`make`]'s `each` asks before and after each pipeline.
pub fn take_outcome() -> u8 {
    super::library::take_seen()
}

/// What this process has spent so far, by name, in microseconds (`_us`), bytes or counts: reading
/// the book ([`make`]'s files), getting translations (with how many the cache had and how many
/// were translated now) and the library's work (`library::spent`).
pub fn spent() -> Vec<(&'static str, u64)> {
    use std::sync::atomic::Ordering::Relaxed;
    let (hits, misses) = crate::shader_cache::counts();
    let mut all = vec![
        ("book_us", BOOK_US.load(Relaxed)),
        ("translate_us", super::TRANSLATE_US.load(Relaxed)),
        ("translations_cached", hits),
        ("translations_made", misses),
    ];
    all.extend(super::library::spent());
    all
}

/// Microseconds [`make`] spent reading the book's files.
static BOOK_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The most this process has had committed, and in physical memory, so far, in bytes.
pub fn peak_memory() -> (u64, u64) {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: our own process and a sized structure.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    (c.PeakPagefileUsage as u64, c.PeakWorkingSetSize as u64)
}

/// Commit headroom and available physical memory of the system, in bytes.
pub fn free_memory() -> Option<(u64, u64)> {
    crate::host::available_system_memory().map(|(physical, commit)| (commit, physical))
}

/// Makes the host pipelines of those of `which` (numbers in the file) and
/// lets each go again: the driver's cache on disk keeps them. `each` is told
/// the number before, and what came of it after: milliseconds and whether
/// there is one.
pub fn make(dir: &Path, which: &[usize], mut each: impl FnMut(usize, Option<(f64, bool)>)) {
    let reading = std::time::Instant::now();
    let mut places = HashMap::new();
    walk_shaders(dir, |stage, hash, at, len| { let _ = places.insert(hash, (stage, at, len)); });
    let Ok(mut file) = std::fs::File::open(dir.join(SHADERS)) else { return };
    let wanted: HashSet<usize> = which.iter().copied().collect();
    let mut entries = HashMap::new();
    walk_pipelines(dir, |n, bytes| {
        if wanted.contains(&n) {
            entries.insert(n, bytes.to_vec());
        }
    });
    // The title root signatures they name, under `VICTORY_TITLE_ROOTS=1`.
    let mut roots: HashMap<[u8; 16], Vec<u8>> = HashMap::new();
    if crate::rootlayout::on() {
        walk_entries(dir, ROOTS, |_, bytes| {
            if let Some((id, blob)) = bytes.split_first_chunk::<16>() {
                roots.insert(*id, blob.to_vec());
            }
        });
    }
    let mut read = |hash: &[u8; 32]| {
        let &(_, at, len) = places.get(hash)?;
        let mut bytes = vec![0; len as usize];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    };
    BOOK_US.fetch_add(reading.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
    for n in which {
        let Some(entry) = entries.get(n) else { continue };
        each(*n, None);
        let began = std::time::Instant::now();
        let root = entry.first_chunk::<16>().and_then(|id| roots.get(id));
        let made = parse(entry, &mut read)
            .and_then(|(shaders, g)| HostPipeline::new(&shaders, g.as_deref(), root.map(Vec::as_slice), root.is_none()))
            .is_some();
        each(*n, Some((began.elapsed().as_secs_f64() * 1e3, made)));
    }
    // Under `VICTORY_TITLE_ROOTS`: how many took a fixed layout and why others did not (a line
    // per process, appended beside the book: a warm step has no frame lines).
    if crate::rootlayout::on() && !which.is_empty() {
        use std::io::Write;
        let line = format!("{} asked: {}\n", which.len(), crate::rootlayout::summary());
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("warm-roots.txt"))
            .and_then(|mut f| f.write_all(line.as_bytes()));
    }
}

#[allow(clippy::type_complexity)]
fn parse(
    entry: &[u8],
    read: &mut impl FnMut(&[u8; 32]) -> Option<Vec<u8>>,
) -> Option<(Vec<Arc<Shader>>, Option<Box<GraphicsState>>)> {
    let mut rest = entry.get(16..)?;
    let (&count, after) = rest.split_first()?;
    rest = after;
    let mut shaders = Vec::new();
    for _ in 0..count {
        let (head, after) = rest.split_first_chunk::<33>()?;
        rest = after;
        let mut hash = [0; 32];
        hash.copy_from_slice(&head[1..]);
        shaders.push(super::shader(STAGES.get(usize::from(head[0]))?, &read(&hash)?));
    }
    let (&graphics, rest) = rest.split_first()?;
    let g = match graphics {
        0 => None,
        _ => Some(Box::new(GraphicsState::get(rest)?)),
    };
    Some((shaders, g))
}

/// Calls `$f` with each number of a graphics state but its input elements',
/// as a place of 32 bits, in one order.
macro_rules! numbers {
    ($g:expr, $f:ident) => {{
        $f!($g.blend.AlphaToCoverageEnable.0);
        $f!($g.blend.IndependentBlendEnable.0);
        for t in &mut $g.blend.RenderTarget {
            $f!(t.BlendEnable.0);
            $f!(t.LogicOpEnable.0);
            $f!(t.SrcBlend.0);
            $f!(t.DestBlend.0);
            $f!(t.BlendOp.0);
            $f!(t.SrcBlendAlpha.0);
            $f!(t.DestBlendAlpha.0);
            $f!(t.BlendOpAlpha.0);
            $f!(t.LogicOp.0);
            $f!(t.RenderTargetWriteMask);
        }
        $f!($g.sample_mask);
        $f!($g.rasterizer.FillMode.0);
        $f!($g.rasterizer.CullMode.0);
        $f!($g.rasterizer.FrontCounterClockwise.0);
        $f!($g.rasterizer.DepthBias);
        $f!($g.rasterizer.DepthClipEnable.0);
        $f!($g.rasterizer.MultisampleEnable.0);
        $f!($g.rasterizer.AntialiasedLineEnable.0);
        $f!($g.rasterizer.ForcedSampleCount);
        $f!($g.rasterizer.ConservativeRaster.0);
        $f!($g.depth.DepthEnable.0);
        $f!($g.depth.DepthWriteMask.0);
        $f!($g.depth.DepthFunc.0);
        $f!($g.depth.StencilEnable.0);
        $f!($g.depth.StencilReadMask);
        $f!($g.depth.StencilWriteMask);
        for face in [&mut $g.depth.FrontFace, &mut $g.depth.BackFace] {
            $f!(face.StencilFailOp.0);
            $f!(face.StencilDepthFailOp.0);
            $f!(face.StencilPassOp.0);
            $f!(face.StencilFunc.0);
        }
        $f!($g.strip_cut.0);
        $f!($g.topology.0);
        $f!($g.targets.NumRenderTargets);
        for format in &mut $g.targets.RTFormats {
            $f!(format.0);
        }
        $f!($g.depth_format.0);
        $f!($g.samples.Count);
        $f!($g.samples.Quality);
    }};
}

impl GraphicsState {
    /// The state as bytes.
    fn put(&self, out: &mut Vec<u8>) {
        out.push(u8::from(self.depth_bounds));
        for f in [self.rasterizer.DepthBiasClamp, self.rasterizer.SlopeScaledDepthBias] {
            out.extend(f.to_le_bytes());
        }
        let mut plain = GraphicsState {
            blend: self.blend,
            sample_mask: self.sample_mask,
            rasterizer: self.rasterizer,
            depth: self.depth,
            strip_cut: self.strip_cut,
            topology: self.topology,
            targets: self.targets,
            depth_format: self.depth_format,
            samples: self.samples,
            ..Default::default()
        };
        macro_rules! write {
            ($x:expr) => {
                out.extend(($x as u32).to_le_bytes())
            };
        }
        numbers!(plain, write);
        out.push(self.inputs.len() as u8);
        for (e, name) in self.inputs.iter().zip(&self.names) {
            let name = name.as_bytes();
            out.push(name.len() as u8);
            out.extend(name);
            for v in [
                e.SemanticIndex,
                e.Format.0 as u32,
                e.InputSlot,
                e.AlignedByteOffset,
                e.InputSlotClass.0 as u32,
                e.InstanceDataStepRate,
            ] {
                out.extend(v.to_le_bytes());
            }
        }
    }

    fn get(bytes: &[u8]) -> Option<GraphicsState> {
        let mut g = GraphicsState::default();
        let (&bounds, mut rest) = bytes.split_first()?;
        g.depth_bounds = bounds != 0;
        let mut next = || {
            let (head, after) = rest.split_first_chunk::<4>()?;
            rest = after;
            Some(u32::from_le_bytes(*head))
        };
        g.rasterizer.DepthBiasClamp = f32::from_bits(next()?);
        g.rasterizer.SlopeScaledDepthBias = f32::from_bits(next()?);
        macro_rules! read {
            ($x:expr) => {
                $x = next()? as _
            };
        }
        numbers!(g, read);
        let (&count, mut rest) = rest.split_first()?;
        let mut elements = Vec::new();
        for _ in 0..count {
            let (&len, after) = rest.split_first()?;
            let (name, after) = after.split_at_checked(usize::from(len))?;
            let (numbers, after) = after.split_first_chunk::<24>()?;
            rest = after;
            let mut v = [0u32; 6];
            for (v, b) in v.iter_mut().zip(numbers.chunks_exact(4)) {
                *v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            }
            elements.push((CString::new(name).ok()?, v));
        }
        g.names = elements.iter().map(|e| e.0.clone()).collect();
        g.inputs = g
            .names
            .iter()
            .zip(&elements)
            .map(|(name, (_, v))| D3D12_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(name.as_ptr().cast()),
                SemanticIndex: v[0],
                Format: DXGI_FORMAT(v[1] as i32),
                InputSlot: v[2],
                AlignedByteOffset: v[3],
                InputSlotClass: D3D12_INPUT_CLASSIFICATION(v[4] as i32),
                InstanceDataStepRate: v[5],
            })
            .collect();
        Some(g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file's records: stage, 32 bytes of hash, length, container.
    #[test]
    fn containers_are_found_by_the_names_a_log_gives_them() {
        let tmp = tempfile::tempdir().unwrap();
        let mut file = Vec::new();
        for (first, container) in [(0x11u8, &b"one"[..]), (0x22, b"second"), (0x11, b"one again")] {
            file.push(5);
            file.extend([first; 32]);
            file.extend((container.len() as u32).to_le_bytes());
            file.extend(container);
        }
        // (a torn last record is not read)
        file.extend([5, 0x33]);
        std::fs::write(tmp.path().join(SHADERS), &file).unwrap();
        let wanted: HashSet<String> = ["1111111111111111", "3333333333333333"].map(str::to_owned).into();
        let found = containers(tmp.path(), &wanted);
        assert_eq!(found, vec![("1111111111111111".to_owned(), b"one".to_vec())]);
        assert!(containers(&tmp.path().join("nowhere"), &wanted).is_empty());
    }

    #[test]
    fn failed_open_retries_before_later_records() {
        for blocked in [SHADERS, PIPELINES] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path();
            let book = Mutex::new(Book {
                dir: dir.into(),
                keys: HashSet::new(),
                shaders: HashSet::new(),
                new: [vec![1], vec![11], Vec::new()],
                added: 1,
            });
            std::fs::create_dir(dir.join(blocked)).unwrap();
            flush_book(&book);
            std::fs::remove_dir(dir.join(blocked)).unwrap();
            {
                let mut b = book.lock().unwrap();
                assert_eq!(b.added, 1);
                b.new[0].push(2);
                b.new[1].push(12);
                b.added += 1;
            }
            flush_book(&book);
            flush_book(&book);
            assert_eq!(std::fs::read(dir.join(SHADERS)).unwrap(), [1, 2]);
            assert_eq!(std::fs::read(dir.join(PIPELINES)).unwrap(), [11, 12]);
            assert_eq!(book.lock().unwrap().added, 0);
        }
    }

    /// The two forms of a title pipeline (one key each, the same shaders and state) are one
    /// group, and the one whose key names a root signature is the fixed layout's.
    #[test]
    fn the_forms_of_a_title_pipeline_are_one_group() {
        let entry = |id: u8, rest: &[u8]| {
            let mut e = vec![id; 16];
            e.extend(rest);
            e
        };
        let rooted: HashSet<[u8; 16]> = [[2u8; 16]].into();
        let (plain, fixed, other) = (entry(1, b"shaders and state"), entry(2, b"shaders and state"), entry(3, b"others"));
        let (a, b, c) = (form_of(&plain, &rooted), form_of(&fixed, &rooted), form_of(&other, &rooted));
        assert_eq!(a.0, b.0);
        assert_ne!(a.0, c.0);
        assert_eq!((a.1, b.1, c.1), (false, true, false));
        // A torn entry is its own group and no fixed form.
        assert!(!form_of(&[9; 7], &rooted).1);
    }

    /// Under `VICTORY_TITLE_ROOTS=1` a pipeline's title root signature is written beside it,
    /// under its key, and read back whole.
    #[test]
    fn a_pipelines_root_signature_is_written_beside_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (id, blob) = ([7u8; 16], b"root signature blob".to_vec());
        let mut root = ((16 + blob.len()) as u32).to_le_bytes().to_vec();
        root.extend(id);
        root.extend(&blob);
        let book = Mutex::new(Book {
            dir: dir.into(),
            keys: HashSet::new(),
            shaders: HashSet::new(),
            new: [Vec::new(), Vec::new(), root],
            added: 1,
        });
        flush_book(&book);
        let mut read = Vec::new();
        let end = walk_entries(dir, ROOTS, |_, bytes| {
            let (id, blob) = bytes.split_first_chunk::<16>().unwrap();
            read.push((*id, blob.to_vec()));
        });
        assert_eq!(read, [(id, blob.clone())]);
        assert_eq!(end, 4 + 16 + blob.len() as u64);
    }

    #[test]
    fn a_short_write_keeps_only_the_unwritten_suffix() {
        let mut pending = vec![1, 2, 3, 4, 5];
        let mut first = [0; 2];
        // A fixed-size output accepts the prefix, then returns Ok(0).
        let err = append_bytes(&mut first[..], &mut pending).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::WriteZero);
        assert_eq!(first, [1, 2]);
        assert_eq!(pending, [3, 4, 5]);
        let mut rest = Vec::new();
        append_bytes(&mut rest, &mut pending).unwrap();
        assert!(pending.is_empty());
        assert_eq!(rest, [3, 4, 5]);
    }

    #[test]
    fn a_state_comes_back_as_it_was() {
        let mut g = GraphicsState { sample_mask: 7, depth_bounds: true, ..Default::default() };
        g.rasterizer.DepthBias = -3;
        g.rasterizer.SlopeScaledDepthBias = 1.25;
        g.blend.RenderTarget[3].RenderTargetWriteMask = 5;
        g.depth.StencilReadMask = 9;
        g.targets.NumRenderTargets = 2;
        g.targets.RTFormats[1] = DXGI_FORMAT_R8_UNORM;
        g.depth_format = DXGI_FORMAT_D32_FLOAT;
        g.names = vec![CString::new("POSITION").unwrap(), CString::new("T").unwrap()];
        g.inputs = g
            .names
            .iter()
            .enumerate()
            .map(|(n, name)| D3D12_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(name.as_ptr().cast()),
                SemanticIndex: n as u32,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 2,
                AlignedByteOffset: D3D12_APPEND_ALIGNED_ELEMENT,
                InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA,
                InstanceDataStepRate: 4,
            })
            .collect();
        let mut bytes = Vec::new();
        g.put(&mut bytes);
        let back = GraphicsState::get(&bytes).expect("whole");
        assert_eq!(back.describe(), g.describe());
        assert!(GraphicsState::get(&bytes[..bytes.len() - 1]).is_none());
        assert!(GraphicsState::get(&bytes[..9]).is_none());
    }

    #[test]
    fn a_torn_end_is_not_read() {
        let dir = std::env::temp_dir().join(format!("victory-known-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut bytes = Vec::new();
        for n in 0..3u8 {
            bytes.extend(20u32.to_le_bytes());
            bytes.extend([n; 20]);
        }
        std::fs::write(dir.join(PIPELINES), &bytes[..bytes.len() - 5]).unwrap();
        assert_eq!(count(&dir), 2);
        assert_eq!(keys(&dir)[1], "01".repeat(16));
        assert_eq!(walk_pipelines(&dir, |_, _| ()), 48);
        let mut shader = vec![5u8];
        shader.extend([9; 32]);
        shader.extend(4u32.to_le_bytes());
        shader.extend([1, 2, 3, 4]);
        let one = shader.len() as u64;
        shader.extend_from_slice(&shader.clone()[..20]);
        std::fs::write(dir.join(SHADERS), &shader).unwrap();
        let mut seen = Vec::new();
        assert_eq!(walk_shaders(&dir, |stage, hash, at, len| seen.push((stage, hash[0], at, len))), one);
        assert_eq!(seen, [(5, 9, 37, 4)]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
