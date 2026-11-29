//! Presented frames written to PNG files, to see what reaches the screen:
//! with `VICTORY_CAPTURE=<folder>`, every frame whose number is a power of
//! two (the frames the log reports) is saved as `frame-<n>.png`, at half
//! size. Only in builds with diagnostics.

use std::path::PathBuf;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// The folder frames go to, if capturing.
pub(crate) fn folder() -> Option<&'static PathBuf> {
    static FOLDER: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    FOLDER
        .get_or_init(|| std::env::var_os("VICTORY_CAPTURE").map(PathBuf::from))
        .as_ref()
}

/// Frames listed in `VICTORY_CAPTURE_FRAMES` (comma-separated): saved
/// too, and their draws traced at debug level.
pub(crate) fn listed(n: u64) -> bool {
    static LIST: std::sync::OnceLock<Vec<u64>> = std::sync::OnceLock::new();
    let named = LIST
        .get_or_init(|| {
            let list = std::env::var("VICTORY_CAPTURE_FRAMES").unwrap_or_default();
            list.split(',')
                .filter_map(|f| f.trim().parse().ok())
                .collect()
        })
        .contains(&n);
    // `VICTORY_CAPTURE_WORLD`: also the 2nd and the 6th frame after the first
    // one that ran 500 draws or more (a title's first 3D frames: their
    // numbers depend on how long the menus were shown), and the 30th and
    // the 80th (the title opens with a cutscene made in the
    // engine: later shots of it, in case the first is dark by design).
    //
    // `VICTORY_CAPTURE_WORLD_ALSO` (comma-separated): more frames counted
    // from that first one (the title's blue patches show from
    // about the 118th frame on, when the window's model has arrived and
    // the reflections hold values: none of the four above has them).
    static ALSO: std::sync::OnceLock<Vec<u64>> = std::sync::OnceLock::new();
    let also = ALSO.get_or_init(|| {
        let list = std::env::var("VICTORY_CAPTURE_WORLD_ALSO").unwrap_or_default();
        list.split(',')
            .filter_map(|f| f.trim().parse().ok())
            .collect()
    });
    let first = WORLD.load(std::sync::atomic::Ordering::Relaxed);
    let after = n.wrapping_sub(first);
    named || first != u64::MAX && ([2, 6, 30, 80].contains(&after) || also.contains(&after))
}

/// With a capture folder, for the frames [`listed`]: `what` is added to
/// the frame's `frame-<n>-ops.txt`, one line per draw, dispatch, copy or
/// drop in the order recorded (the title records on several threads, so
/// lines of different lists interleave; each names its list). The file
/// says which pass writes which target, to find the pass whose output
/// stays empty.
#[cfg(feature = "diagnostics")]
pub(crate) fn op(list: usize, what: impl FnOnce() -> String) {
    use std::io::Write;
    let frame = crate::queue::presented() + 1;
    if !listed(frame) {
        // Before the world: the last lines are kept, and written out when
        // it starts (`before-world-ops.txt`): what the title drew just
        // before (the title shows a title card there, whose text
        // did not show).
        if world_on() && WORLD.load(std::sync::atomic::Ordering::Relaxed) == u64::MAX {
            // At most 300 lines of a frame: the world's first frame alone
            // (thousands of operations, recorded before it is known to be
            // the world's) pushed everything before it out.
            static IN_FRAME: std::sync::Mutex<(u64, u32)> = std::sync::Mutex::new((0, 0));
            {
                let mut in_frame = IN_FRAME.lock().unwrap_or_else(|e| e.into_inner());
                if in_frame.0 != frame {
                    *in_frame = (frame, 0);
                }
                in_frame.1 += 1;
                if in_frame.1 > 300 {
                    return;
                }
            }
            let what = what();
            let mut ring = RING.lock().unwrap_or_else(|e| e.into_inner());
            if ring.len() >= RING_LINES {
                ring.pop_front();
            }
            ring.push_back(format!("frame {frame} list {list:#x} {what}"));
        }
        return;
    }
    let Some(folder) = folder() else {
        return;
    };
    static FILE: std::sync::Mutex<Option<(u64, u64, std::fs::File)>> = std::sync::Mutex::new(None);
    let what = what();
    let mut file = FILE.lock().unwrap_or_else(|e| e.into_inner());
    if file.as_ref().is_none_or(|f| f.0 != frame) {
        let Ok(made) = std::fs::File::create(folder.join(format!("frame-{frame}-ops.txt"))) else {
            return;
        };
        *file = Some((frame, 0, made));
    }
    if let Some((_, n, f)) = file.as_mut() {
        *n += 1;
        let _ = writeln!(f, "{n} list {list:#x} {what}");
    }
}

/// The last lines of [`op`] before the world.
#[cfg(feature = "diagnostics")]
static RING: std::sync::Mutex<std::collections::VecDeque<String>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());
#[cfg(feature = "diagnostics")]
const RING_LINES: usize = 6000;

/// Whether `VICTORY_CAPTURE_WORLD` is set.
fn world_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_CAPTURE_WORLD").is_some())
}

/// The first frame that ran 500 draws or more (`VICTORY_CAPTURE_WORLD`).
static WORLD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);

/// At the present of `frame`: the draws run on the host so far.
pub(crate) fn frame_drew(frame: u64, drawn: u64) {
    use std::sync::atomic::Ordering::Relaxed;
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let before = LAST.swap(drawn, Relaxed);
    if world_on()
        && drawn.saturating_sub(before) >= 500
        && WORLD.compare_exchange(u64::MAX, frame, Relaxed, Relaxed).is_ok()
    {
        let _ = WORLD_AT.set(std::time::Instant::now());
        tracing::info!(frame, "the first frame of 500 draws or more: frames {} and {} are captured", frame + 2, frame + 6);
        #[cfg(feature = "diagnostics")]
        if let Some(folder) = folder() {
            let lines: Vec<String> = std::mem::take(&mut *RING.lock().unwrap_or_else(|e| e.into_inner())).into();
            let _ = std::fs::write(folder.join("before-world-ops.txt"), lines.join("
"));
        }
    }
}

/// Whether frame `n` is saved.
pub(crate) fn wanted(n: u64) -> bool {
    // Before the world, with `VICTORY_CAPTURE_WORLD`: every 16th frame too
    // (small pictures of menus, loading screens and title cards).
    let before_world = world_on() && n.is_multiple_of(16) && WORLD.load(std::sync::atomic::Ordering::Relaxed) == u64::MAX;
    // In the world: every 8th frame's picture, a timeline of the opening
    // cutscene (its shots do not fall on the same frame numbers from run to
    // run, so single frames cannot be compared between runs).
    let first = WORLD.load(std::sync::atomic::Ordering::Relaxed);
    let in_world = world_on() && first != u64::MAX && n > first && (n - first).is_multiple_of(8);
    folder().is_some() && (n.is_power_of_two() || listed(n) || before_world || in_world)
}

/// Saves 8-bit RGBA or BGRA rows (`pitch` bytes apart) as frame `n`.
pub(crate) fn save(n: u64, width: u32, height: u32, pitch: usize, bgra: bool, rows: &[u8]) {
    save_at(n, width, height, pitch, bgra, rows, WORLD_AT.get().map(|at| at.elapsed().as_secs_f64()));
}

/// [`save`], with the film's second of the present (`None` before the world)
/// for the full-size picture's name and choice.
fn save_at(n: u64, width: u32, height: u32, pitch: usize, bgra: bool, rows: &[u8], second: Option<f64>) {
    save_as(&format!("frame-{n}"), width, height, pitch, bgra, rows);
    full(n, width, height, pitch, bgra, rows, second);
}

/// Whether a saved frame (not one of `VICTORY_CAPTURE_FRAMES`) is read back
/// in the present's list sent ahead and written by a thread of its own once
/// that list has run (`VICTORY_CAPTURE_ASIDE=1`; may be alternated with
/// `VICTORY_AB`), instead of the submitting thread waiting for every flight
/// to land and writing the picture itself.
///
/// Why: in run `combined2` the submitting thread's "the line: a present"
/// was 3.21 ms a frame on the chain behind the present; in the timeline
/// window at film second 124 one present of it took 35.15 ms, of which the
/// host's Present was 0.44 ms: the rest is the saved frame (every 8th frame
/// of the world, `VICTORY_CAPTURE_WORLD`, and one a second of
/// `VICTORY_CAPTURE_FULL`): a settle of every flight, the half-size PNG made
/// and written, and the full-size rows copied, all on the submitting thread.
/// What changes: the picture is the same texture copied in the same list;
/// the files come a few frames later; the black-frame probe
/// (`blinks`) is not made for these frames, as for every frame sent ahead.
pub(crate) fn aside() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = *ON.get_or_init(|| std::env::var("VICTORY_CAPTURE_ASIDE").is_ok_and(|v| v.trim() == "1"));
    crate::ab::pick("VICTORY_CAPTURE_ASIDE").unwrap_or(on)
}

/// Since the start: saved frames written by the thread aside, and saved on
/// the submitting thread (all saved frames while [`aside`] is off).
static ASIDE_COUNT: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// A saved frame's read-back, sent to the card as submission `flown`.
struct AsideJob {
    buffer: ID3D12Resource,
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    flown: u64,
    frame: u64,
    second: Option<f64>,
}

/// [`aside`]: the read-back of frame `frame` went to the card as submission
/// `flown`; it is written once that has finished. False if no thread could
/// be made: the caller saves it at once (after a settle).
pub(crate) fn saved_aside(frame: u64, buffer: ID3D12Resource, footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT, flown: u64) -> Result<(), (ID3D12Resource, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)> {
    static THREAD: std::sync::OnceLock<Option<std::sync::Mutex<std::sync::mpsc::Sender<AsideJob>>>> = std::sync::OnceLock::new();
    let to = THREAD.get_or_init(|| {
        let (to, from) = std::sync::mpsc::channel::<AsideJob>();
        std::thread::Builder::new().name("victory saved frames".into()).spawn(move || aside_thread(&from)).ok().map(|_| std::sync::Mutex::new(to))
    });
    let Some(to) = to else {
        return Err((buffer, footprint));
    };
    let second = WORLD_AT.get().map(|at| at.elapsed().as_secs_f64());
    let job = AsideJob { buffer, footprint, flown, frame, second };
    match to.lock().unwrap_or_else(|e| e.into_inner()).send(job) {
        Ok(()) => Ok(()),
        Err(std::sync::mpsc::SendError(job)) => Err((job.buffer, job.footprint)),
    }
}

/// Counts a saved frame written on the submitting thread.
pub(crate) fn saved_inline() {
    ASIDE_COUNT[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

fn aside_thread(from: &std::sync::mpsc::Receiver<AsideJob>) {
    use std::sync::atomic::Ordering::Relaxed;
    let mut told = crate::host::now_ms();
    while let Ok(job) = from.recv() {
        while crate::host::submissions().1 < job.flown {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        save_read_back_at(job.frame, &job.buffer, &job.footprint, job.second);
        let written = ASIDE_COUNT[0].fetch_add(1, Relaxed) + 1;
        if crate::host::now_ms().saturating_sub(told) > 10_000 {
            told = crate::host::now_ms();
            tracing::info!(
                "VICTORY_CAPTURE_ASIDE: since the start {written} saved frames written by the thread aside, {} on the submitting thread; the last was frame {}",
                ASIDE_COUNT[1].load(Relaxed),
                job.frame
            );
        }
    }
}

/// When the world's first frame was presented ([`frame_drew`]).
static WORLD_AT: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// [`WORLD_AT`], for diagnostics that count their moments in seconds of the
/// film (`crate::faultbook`); `None` before the world and without
/// `VICTORY_CAPTURE_WORLD`.
pub(crate) fn world_began() -> Option<std::time::Instant> {
    WORLD_AT.get().copied()
}

/// The seconds of a list like `15,20.5,98`, in order; what is no number, or
/// negative, is left out.
fn seconds(text: &str) -> Vec<f64> {
    let mut list: Vec<f64> = text.split(',').filter_map(|t| t.trim().parse::<f64>().ok()).filter(|t| t.is_finite() && *t >= 0.0).collect();
    list.sort_by(f64::total_cmp);
    list
}

/// `VICTORY_CAPTURE_FULL=<seconds>[,<seconds>..]` (seconds since the world's
/// first frame, so with `VICTORY_CAPTURE_WORLD`): the first frame saved at or
/// after each of them is saved once more **at its full size**, as
/// `full-<frame>-<second>s.png`. (The frames saved otherwise are every other
/// pixel of every other row: half size, not averaged, too small to judge fine
/// detail by.) The rows are copied here and made a file by a thread of its
/// own, so the thread that saves is held for one copy of the picture.
fn full(n: u64, width: u32, height: u32, pitch: usize, bgra: bool, rows: &[u8], second: Option<f64>) {
    use std::sync::atomic::Ordering::Relaxed;
    static TIMES: std::sync::OnceLock<Vec<f64>> = std::sync::OnceLock::new();
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let times = TIMES.get_or_init(|| seconds(&std::env::var("VICTORY_CAPTURE_FULL").unwrap_or_default()));
    let (Some(now), Some(folder)) = (second, folder()) else { return };
    let i = NEXT.load(Relaxed);
    if i >= times.len() || now < times[i] || rows.len() < pitch * height as usize || pitch < width as usize * 4 {
        return;
    }
    // One picture for all the seconds that have passed.
    NEXT.store(times.iter().position(|&t| t > now).unwrap_or(times.len()), Relaxed);
    let path = folder.join(format!("full-{n}-{:.0}s.png", times[i]));
    let rows = rows[..pitch * height as usize].to_vec();
    let made = std::thread::Builder::new().name("victory-full-frame".into()).spawn(move || {
        let (w, h) = (width as usize, height as usize);
        let mut raw = Vec::with_capacity((w * 3 + 1) * h);
        for y in 0..h {
            raw.push(0);
            for p in rows[y * pitch..][..w * 4].chunks_exact(4) {
                if bgra {
                    raw.extend([p[2], p[1], p[0]]);
                } else {
                    raw.extend_from_slice(&p[..3]);
                }
            }
        }
        match std::fs::write(&path, encode(width, height, &raw)) {
            Ok(()) => tracing::info!(path = %path.display(), width, height, "frame saved at full size (VICTORY_CAPTURE_FULL)"),
            Err(e) => tracing::warn!(error = %e, path = %path.display(), "full-size frame not saved"),
        }
    });
    if let Err(e) = made {
        tracing::warn!(error = %e, "full-size frame not saved: no thread");
    }
}

/// Saves 8-bit RGBA or BGRA rows as `<name>.png`, at half size.
fn save_as(name: &str, width: u32, height: u32, pitch: usize, bgra: bool, rows: &[u8]) {
    let Some(folder) = folder() else { return };
    let (w, h) = ((width / 2).max(1), (height / 2).max(1));
    // Filter byte 0 per row, then RGB of every other pixel of every other row.
    let mut raw = Vec::with_capacity((w as usize * 3 + 1) * h as usize);
    for y in 0..h as usize {
        raw.push(0);
        let row = &rows[(2 * y).min(height as usize - 1) * pitch..];
        for x in 0..w as usize {
            let p = &row[(2 * x).min(width as usize - 1) * 4..][..3];
            if bgra {
                raw.extend([p[2], p[1], p[0]]);
            } else {
                raw.extend_from_slice(p);
            }
        }
    }
    let png = encode(w, h, &raw);
    let path = folder.join(format!("{name}.png"));
    match std::fs::write(&path, png) {
        Ok(()) => tracing::info!(path = %path.display(), "frame saved"),
        Err(e) => tracing::warn!(error = %e, path = %path.display(), "frame not saved"),
    }
}

/// A PNG of `width * height` pixels of 8-bit RGB.
pub(crate) fn png(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    let row = width as usize * 3;
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in rgb.chunks_exact(row.max(1)) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    encode(width, height, &raw)
}

/// A PNG of rows of RGB, each behind its filter byte.
fn encode(w: u32, h: u32, raw: &[u8]) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend(w.to_be_bytes());
    header.extend(h.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]); // 8-bit RGB
    chunk(&mut png, b"IHDR", &header);
    let mut compressed = vec![0u8; zlib_rs::compress_bound(raw.len())];
    let (idat, rc) = zlib_rs::compress_slice(&mut compressed, raw, zlib_rs::DeflateConfig::new(3));
    debug_assert_eq!(rc, zlib_rs::ReturnCode::Ok);
    chunk(&mut png, b"IDAT", idat);
    chunk(&mut png, b"IEND", &[]);
    png
}

fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    png.extend((data.len() as u32).to_be_bytes());
    let start = png.len();
    png.extend(kind);
    png.extend(data);
    let crc = crc32(&png[start..]);
    png.extend(crc.to_be_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// Records a copy of `texture` (in the copy-source state) into a
/// readback buffer.
pub(crate) fn read_back(
    device: &ID3D12Device,
    list: &ID3D12GraphicsCommandList,
    texture: &ID3D12Resource,
) -> Option<(ID3D12Resource, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)> {
    read_back_of(device, list, texture, 0)
}

/// As [`read_back`], of subresource `sub` (the stencil plane of a
/// one-level, one-slice depth-stencil texture is subresource 1).
fn read_back_of(
    device: &ID3D12Device,
    list: &ID3D12GraphicsCommandList,
    texture: &ID3D12Resource,
    sub: u32,
) -> Option<(ID3D12Resource, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)> {
    let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
    let mut total = 0;
    // SAFETY: a live texture; outputs for one subresource.
    unsafe {
        let desc = texture.GetDesc();
        device.GetCopyableFootprints(
            &desc,
            sub,
            1,
            0,
            Some(&mut footprint),
            None,
            None,
            Some(&mut total),
        );
    }
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_READBACK,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: total,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut buffer: Option<ID3D12Resource> = None;
    // SAFETY: plain creation; an open list; locations naming live resources.
    unsafe {
        device
            .CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut buffer,
            )
            .ok()?;
        let buffer = buffer?;
        let to = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&buffer),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: footprint,
            },
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(texture),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: sub,
            },
        };
        list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
        Some((buffer, footprint))
    }
}

/// Saves a frame read back by [`read_back`] (8-bit color only).
pub(crate) fn save_read_back(
    frame: u64,
    buffer: &ID3D12Resource,
    footprint: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
) {
    save_read_back_at(frame, buffer, footprint, WORLD_AT.get().map(|at| at.elapsed().as_secs_f64()));
}

/// [`save_read_back`] with the film's second of the present ([`save_at`]).
fn save_read_back_at(frame: u64, buffer: &ID3D12Resource, footprint: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT, second: Option<f64>) {
    let f = footprint.Footprint;
    let bgra = match f.Format {
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => false,
        DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => true,
        other => {
            tracing::warn!(format = other.0, "frame not saved: not 8-bit color");
            return;
        }
    };
    let mut data = std::ptr::null_mut();
    // SAFETY: the copy finished (every submission is waited for); the
    // mapping spans the footprint's rows.
    unsafe {
        if buffer.Map(0, None, Some(&mut data)).is_err() {
            return;
        }
        let len = f.RowPitch as usize * f.Height as usize;
        let rows = std::slice::from_raw_parts(data.cast::<u8>(), len);
        save_at(frame, f.Width, f.Height, f.RowPitch as usize, bgra, rows, second);
        buffer.Unmap(0, None);
    }
}

/// With `VICTORY_DUMP_TARGETS` set: title textures the frames listed in
/// `VICTORY_CAPTURE_FRAMES` render to or write, in first-use order, saved
/// at that frame's present as `frame-<n>-<i>-<resource>-<w>x<h>-f<format>.png`
/// (what each holds at the end of the frame; formats normalized to show
/// structure: floats scaled by their largest value, depth by its range).
/// The host copies are held: the title may release a target before the
/// frame is presented.
static TARGETS: std::sync::Mutex<Vec<(usize, std::sync::Arc<crate::resource::HostTexture>)>> =
    std::sync::Mutex::new(Vec::new());

fn dump_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| folder().is_some() && crate::switch::on("VICTORY_DUMP_TARGETS"))
}

/// Notes a title texture the frame being built renders to or writes.
pub(crate) fn note_target(resource: crate::object::This) {
    if resource.is_null() || !dump_on() || !listed(crate::queue::presented() + 1) {
        return;
    }
    let mut targets = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    if !targets.iter().any(|&(r, _)| r == resource as usize)
        && let Some(copy) = crate::resource::host_copy(resource)
    {
        targets.push((resource as usize, copy));
    }
}

/// At the present of frame `frame`: saves the noted targets.
pub(crate) fn dump_targets(frame: u64) {
    use std::sync::atomic::Ordering::Relaxed;
    let targets = std::mem::take(&mut *TARGETS.lock().unwrap_or_else(|e| e.into_inner()));
    let Some(host) = crate::host::host() else { return };
    for (i, (resource, copy)) in targets.iter().enumerate() {
        let texture = &copy.texture;
        // SAFETY: a live resource.
        let d = unsafe { texture.GetDesc() };
        if d.SampleDesc.Count > 1 || d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D {
            continue;
        }
        // Every submission has run; the dump's list moves it there and back.
        let state = copy.state.load(Relaxed);
        dump_one(host, texture, state, frame, i, *resource as crate::object::This, &d);
    }
}

fn dump_one(
    host: &crate::host::Host,
    texture: &ID3D12Resource,
    state: u32,
    frame: u64,
    i: usize,
    resource: crate::object::This,
    d: &D3D12_RESOURCE_DESC,
) {
    let Ok(list) = host.new_list() else { return };
    let state = D3D12_RESOURCE_STATES(crate::host::legal_state(texture, state) as i32);
    let copy = D3D12_RESOURCE_STATE_COPY_SOURCE;
    // SAFETY: an open list of ours and a live texture.
    let read = unsafe {
        if state != copy {
            list.list
                .ResourceBarrier(&[crate::host::transition(texture, state, copy)]);
        }
        let read = read_back(&host.device, &list.list, texture);
        // The stencil plane of a depth-stencil target, which the title's
        // lighting reads (material class in the low bits; 0x08 "inside a
        // room", which the lamps of a room are multiplied by): the plane
        // after the depth plane of a one-level, one-slice texture.
        let stencil = (matches!(d.Format.0, 19..=22 | 44..=47)
            && d.MipLevels == 1
            && d.DepthOrArraySize == 1)
            .then(|| read_back_of(&host.device, &list.list, texture, 1))
            .flatten();
        if state != copy {
            list.list
                .ResourceBarrier(&[crate::host::transition(texture, copy, state)]);
        }
        (read, stencil)
    };
    let (read, stencil) = read;
    list.close();
    host.execute(&[&list]);
    if let Some((buffer, footprint)) = stencil {
        stencil_values(&buffer, &footprint, frame, resource);
    }
    let Some((buffer, footprint)) = read else { return };
    let f = footprint.Footprint;
    let mut data = std::ptr::null_mut();
    // SAFETY: the copy finished; the mapping spans the footprint's rows.
    unsafe {
        if buffer.Map(0, None, Some(&mut data)).is_err() {
            return;
        }
        let pitch = f.RowPitch as usize;
        let rows = std::slice::from_raw_parts(data.cast::<u8>(), pitch * f.Height as usize);
        // A 24-bit depth plane comes back as 32-bit words: which depth values
        // (low 24 bits) and which top bytes it holds, the most common first.
        if matches!(d.Format.0, 44..=47) {
            let mut depths = std::collections::HashMap::<u32, u32>::new();
            let mut tops = std::collections::HashMap::<u32, u32>::new();
            for y in 0..f.Height as usize {
                for x in 0..f.Width as usize {
                    let at = y * pitch + x * 4;
                    let w = u32::from_le_bytes(rows[at..at + 4].try_into().unwrap_or([0; 4]));
                    *depths.entry(w & 0xff_ffff).or_default() += 1;
                    *tops.entry(w >> 24).or_default() += 1;
                }
            }
            let most = |m: std::collections::HashMap<u32, u32>| {
                let mut v: Vec<(u32, u32)> = m.into_iter().collect();
                v.sort_by_key(|e| std::cmp::Reverse(e.1));
                (v.len(), v.into_iter().take(12).collect::<Vec<_>>())
            };
            tracing::info!(?resource, depths = ?most(depths), top_bytes = ?most(tops), "24-bit depth plane values (value, texels)");
        }
        if let Some(rgba) = to_rgba(f.Format.0 as u32, f.Width as usize, f.Height as usize, pitch, rows) {
            let name = format!(
                "frame-{frame}-{i:02}-{resource:?}-{}x{}-f{}",
                d.Width, d.Height, d.Format.0
            );
            save_as(&name, f.Width, f.Height, f.Width as usize * 4, false, &rgba);
        } else {
            tracing::info!(format = f.Format.0, ?resource, "target not dumped: format");
        }
        buffer.Unmap(0, None);
    }
}

/// Logs which values a stencil plane read back by [`read_back_of`] holds
/// (the most common first), how many texels have each of its bits, and the
/// box of the texels with bit 3 (0x08).
fn stencil_values(
    buffer: &ID3D12Resource,
    footprint: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    frame: u64,
    resource: crate::object::This,
) {
    let f = footprint.Footprint;
    let (w, h, pitch) = (f.Width as usize, f.Height as usize, f.RowPitch as usize);
    let mut data = std::ptr::null_mut();
    // SAFETY: the copy finished; the mapping spans the footprint's rows of
    // one byte a texel, the last row without its padding.
    unsafe {
        if h == 0 || w == 0 || buffer.Map(0, None, Some(&mut data)).is_err() {
            return;
        }
        let rows = std::slice::from_raw_parts(data.cast::<u8>(), pitch * (h - 1) + w);
        let mut values = [0u32; 256];
        let mut bits = [0u32; 8];
        // Left, top, right, bottom of the texels with bit 3.
        let mut inside = [u32::MAX, u32::MAX, 0, 0];
        for y in 0..h {
            for (x, &v) in rows[y * pitch..y * pitch + w].iter().enumerate() {
                values[usize::from(v)] += 1;
                for (bit, count) in bits.iter_mut().enumerate() {
                    *count += u32::from(v >> bit & 1);
                }
                if v & 8 != 0 {
                    inside = [
                        inside[0].min(x as u32),
                        inside[1].min(y as u32),
                        inside[2].max(x as u32),
                        inside[3].max(y as u32),
                    ];
                }
            }
        }
        let mut most: Vec<(usize, u32)> = values
            .iter()
            .copied()
            .enumerate()
            .filter(|v| v.1 != 0)
            .collect();
        most.sort_by_key(|v| std::cmp::Reverse(v.1));
        most.truncate(16);
        tracing::info!(
            frame,
            ?resource,
            width = w,
            height = h,
            values = ?most,
            texels_with_bit = ?bits,
            bit3_box = ?inside,
            "stencil plane values (value, texels)"
        );
        buffer.Unmap(0, None);
    }
}

fn half(h: u16) -> f32 {
    let (sign, exp, man) = ((h >> 15) as u32, ((h >> 10) & 0x1f) as i32, (h & 0x3ff) as f32);
    let v = match exp {
        0 => man * 2f32.powi(-24),
        31 => f32::INFINITY,
        e => (1.0 + man / 1024.0) * 2f32.powi(e - 15),
    };
    if sign == 1 { -v } else { v }
}

/// A float packed in `bits` with a 5-bit exponent and `man` mantissa bits
/// (the 11- and 10-bit floats of R11G11B10).
fn small_float(bits: u32, man: u32) -> f32 {
    let (exp, m) = ((bits >> man) & 0x1f, (bits & ((1 << man) - 1)) as f32);
    match exp {
        0 => m / (1 << man) as f32 * 2f32.powi(-14),
        31 => f32::INFINITY,
        e => (1.0 + m / (1 << man) as f32) * 2f32.powi(e as i32 - 15),
    }
}

/// Converts host-format rows to opaque 8-bit RGBA for the RGB dump. Byte
/// colors and packed 16-bit BGR use their full channel range. Other formats
/// scale to the highest finite value, with single channels shown in grey
/// from their lowest to highest value. Returns `None` for unhandled formats.
fn to_rgba(format: u32, w: usize, h: usize, pitch: usize, rows: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(w * h * 4);
    let px = |x: usize, y: usize, n: usize| &rows[y * pitch + x * n..][..n];
    let u16_at = |b: &[u8], i: usize| u16::from_le_bytes([b[2 * i], b[2 * i + 1]]);
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap_or([0; 4]));
    // Channel values as floats, then scaled.
    type Decode = Box<dyn Fn(&[u8]) -> [f32; 3]>;
    let (n, decode): (usize, Decode) = match format {
        27..=32 => {
            for y in 0..h {
                for x in 0..w {
                    let p = px(x, y, 4);
                    out.extend([p[0], p[1], p[2], 255]);
                }
            }
            return Some(out);
        }
        // B8G8R8A8 and B8G8R8X8 (89 is R10G10B10_XR_BIAS_A2, below).
        87 | 88 | 90..=93 => {
            for y in 0..h {
                for x in 0..w {
                    let p = px(x, y, 4);
                    out.extend([p[2], p[1], p[0], 255]);
                }
            }
            return Some(out);
        }
        // B5G6R5, B5G5R5A1 and B4G4R4A4 store blue in the low bits.
        85 | 86 | 115 => {
            let (rb_bits, green_bits) = match format {
                85 => (5, 6),
                86 => (5, 5),
                _ => (4, 4),
            };
            let unorm8 = |value: u16, bits: u32| {
                let max = (1u16 << bits) - 1;
                (((value & max) * 255 + max / 2) / max) as u8
            };
            for y in 0..h {
                for x in 0..w {
                    let word = u16_at(px(x, y, 2), 0);
                    out.extend([
                        unorm8(word >> (rb_bits + green_bits), rb_bits),
                        unorm8(word >> rb_bits, green_bits),
                        unorm8(word, rb_bits),
                        255,
                    ]);
                }
            }
            return Some(out);
        }
        23..=25 | 89 => (4, Box::new(move |b| {
            let v = u32_at(b, 0);
            [(v & 0x3ff) as f32, (v >> 10 & 0x3ff) as f32, (v >> 20 & 0x3ff) as f32]
        })),
        26 => (4, Box::new(move |b| {
            let v = u32_at(b, 0);
            [small_float(v & 0x7ff, 6), small_float(v >> 11 & 0x7ff, 6), small_float(v >> 22, 5)]
        })),
        9..=10 => (8, Box::new(move |b| [half(u16_at(b, 0)), half(u16_at(b, 1)), half(u16_at(b, 2))])),
        11..=14 => (8, Box::new(move |b| [0, 1, 2].map(|i| f32::from(u16_at(b, i))))),
        33..=34 => (4, Box::new(move |b| [half(u16_at(b, 0)), half(u16_at(b, 1)), 0.0])),
        1..=2 => (16, Box::new(move |b| {
            [0, 1, 2].map(|i| f32::from_bits(u32_at(b, i)))
        })),
        15..=16 => (8, Box::new(move |b| [f32::from_bits(u32_at(b, 0)), f32::from_bits(u32_at(b, 1)), 0.0])),
        35..=38 => (4, Box::new(move |b| [f32::from(u16_at(b, 0)), f32::from(u16_at(b, 1)), 0.0])),
        48..=52 => (2, Box::new(move |b| [f32::from(b[0]), f32::from(b[1]), 0.0])),
        // Single channels (and depth planes): shown as grey.
        39..=43 => (4, Box::new(move |b| [f32::from_bits(u32_at(b, 0)); 3])),
        19..=22 => (8, Box::new(move |b| [f32::from_bits(u32_at(b, 0)); 3])),
        44..=47 => (4, Box::new(move |b| [(u32_at(b, 0) & 0xff_ffff) as f32; 3])),
        53..=54 => (2, Box::new(move |b| [half(u16_at(b, 0)); 3])),
        55..=59 => (2, Box::new(move |b| [f32::from(u16_at(b, 0)); 3])),
        60..=65 => (1, Box::new(move |b| [f32::from(b[0]); 3])),
        _ => return None,
    };
    let values: Vec<[f32; 3]> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| decode(px(x, y, n)))
        .collect();
    let grey = matches!(format, 19..=22 | 39..=47 | 53..=65);
    let finite = values.iter().flatten().copied().filter(|v| v.is_finite());
    let (low, high) = if grey {
        finite.fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)))
    } else {
        (0.0, finite.fold(0.0f32, f32::max))
    };
    let range = (high - low).max(1e-20);
    // How much of the target holds anything: a lit scene and one bright
    // lamp on black have the same highest value.
    let above = values.iter().filter(|v| v.iter().any(|c| c.is_finite() && *c > low)).count();
    let nonzero_percent = above as f32 * 100.0 / values.len().max(1) as f32;
    tracing::info!(format, low, high, nonzero_percent, "target values");
    // Small float colour targets (the 1x1 luminance and exposure targets):
    // every texel's four channels as numbers. The picture has no alpha and
    // eight bits a channel.
    if matches!(format, 1..=2 | 9..=10) && w * h <= 16 {
        for y in 0..h {
            for x in 0..w {
                let b = px(x, y, n);
                let texel: [f32; 4] = if n == 16 {
                    [0, 1, 2, 3].map(|i| f32::from_bits(u32_at(b, i)))
                } else {
                    [0, 1, 2, 3].map(|i| half(u16_at(b, i)))
                };
                tracing::info!(format, x, y, ?texel, "target texel");
            }
        }
    }
    // R32_UINT targets hold packed light (the title reads them back as
    // R9G9B9E5): as floats their low, high and share above the lowest say
    // nothing. How many texels hold any bit, and the highest channel value
    // of the packed reading.
    if format == 42 {
        let (mut set, mut packed_high) = (0usize, 0f32);
        for y in 0..h {
            for x in 0..w {
                let v = u32_at(px(x, y, 4), 0);
                set += usize::from(v != 0);
                let scale = 2f32.powi((v >> 27) as i32 - 24);
                for k in 0..3 {
                    packed_high = packed_high.max((v >> (9 * k) & 0x1ff) as f32 * scale);
                }
            }
        }
        let nonzero_bits_percent = set as f32 * 100.0 / (w * h).max(1) as f32;
        tracing::info!(format, nonzero_bits_percent, packed_high, "target values as packed light");
        // The same words as plain numbers, by class. Tables of indices and
        // masks say nothing as floats or as packed light: in the title's
        // shadow-mask table 0 is a block in full shadow, a word up to 255
        // one value for the block, above that a block of the atlas, and all
        // ones a texel never written.
        let mut classes = [0usize; 6];
        let mut highest_below_ones = 0u32;
        for y in 0..h {
            for x in 0..w {
                let v = u32_at(px(x, y, 4), 0);
                classes[match v {
                    0 => 0,
                    1..=15 => 1,
                    16..=255 => 2,
                    256..=0x00ff_ffff => 3,
                    u32::MAX => 5,
                    _ => 4,
                }] += 1;
                if v != u32::MAX {
                    highest_below_ones = highest_below_ones.max(v);
                }
            }
        }
        tracing::info!(
            format,
            width = w,
            height = h,
            zero = classes[0],
            one_to_15 = classes[1],
            to_255 = classes[2],
            to_24_bits = classes[3],
            larger = classes[4],
            all_ones = classes[5],
            highest_below_ones,
            "target values as words"
        );
    }
    // Float colours (scene light) go through a cube root: scaled linearly,
    // a night scene under one lamp of 50 units came out all black.
    let curved = matches!(format, 1..=2 | 9..=10 | 26);
    for v in values {
        let c = v.map(|c| {
            let t = ((c - low) / range).clamp(0.0, 1.0);
            ((if curved { t.cbrt() } else { t }) * 255.0) as u8
        });
        out.extend([c[0], c[1], c[2], 255]);
    }
    Some(out)
}

/// Pixels per side of the grid [`probe`] reads.
const GRID: u32 = 4;
/// Bytes between the grid's pixels in the readback buffer (placement
/// alignment).
const SLOT: u64 = 512;

/// Records copies of a grid of pixels of `texture` (8-bit color, in the
/// copy-source state) into a readback buffer, to tell black frames.
pub(crate) fn probe(
    device: &ID3D12Device,
    list: &ID3D12GraphicsCommandList,
    texture: &ID3D12Resource,
) -> Option<ID3D12Resource> {
    // SAFETY: a live resource.
    let d = unsafe { texture.GetDesc() };
    if !matches!(d.Format.0, 27..=29 | 87 | 90 | 91) {
        return None;
    }
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: SLOT * u64::from(GRID * GRID),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_READBACK,
        ..Default::default()
    };
    let mut buffer: Option<ID3D12Resource> = None;
    // SAFETY: plain creation; an open list; locations naming live resources.
    unsafe {
        device
            .CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut buffer,
            )
            .ok()?;
        let buffer = buffer?;
        for i in 0..GRID * GRID {
            let (x, y) = (
                (2 * (i % GRID) + 1) * d.Width as u32 / (2 * GRID),
                (2 * (i / GRID) + 1) * d.Height / (2 * GRID),
            );
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&buffer),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: SLOT * u64::from(i),
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: d.Format,
                            Width: 1,
                            Height: 1,
                            Depth: 1,
                            RowPitch: 256,
                        },
                    },
                },
            };
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(texture),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: 0,
                },
            };
            let pixel = D3D12_BOX {
                left: x,
                top: y,
                front: 0,
                right: x + 1,
                bottom: y + 1,
                back: 1,
            };
            list.CopyTextureRegion(&to, 0, 0, 0, &from, Some(&pixel));
        }
        Some(buffer)
    }
}

/// Whether every pixel [`probe`] read is (near) black.
pub(crate) fn black(buffer: &ID3D12Resource) -> bool {
    let mut data = std::ptr::null_mut();
    // SAFETY: the copies finished (every submission is waited for).
    unsafe {
        if buffer.Map(0, None, Some(&mut data)).is_err() {
            return false;
        }
        let bytes =
            std::slice::from_raw_parts(data.cast::<u8>(), (SLOT * u64::from(GRID * GRID)) as usize);
        let level = bytes
            .chunks(SLOT as usize)
            .flat_map(|pixel| pixel[..3].iter().copied())
            .max()
            .unwrap_or(0);
        buffer.Unmap(0, None);
        let mut levels = LEVELS.lock().unwrap_or_else(|e| e.into_inner());
        if levels.len() == 12 {
            levels.pop_front();
        }
        levels.push_back(level);
        level < 8
    }
}

/// The brightest probed channel of the last frames, oldest first: a fade
/// darkens over several, a glitch drops at once.
static LEVELS: std::sync::Mutex<std::collections::VecDeque<u8>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

pub(crate) fn recent_levels() -> Vec<u8> {
    let levels = LEVELS.lock().unwrap_or_else(|e| e.into_inner());
    levels.iter().copied().collect()
}

// ---------------------------------------------------------------------------
// Every frame of a stretch, small (`VICTORY_CAPTURE_DENSE`).
//
// With `VICTORY_CAPTURE=<folder>` and `VICTORY_CAPTURE_DENSE=all` (or
// `<from>-<to>[,<from>-<to>..]`, seconds counted from the first frame of 500
// draws or more: the world), every presented frame of those times is read back
// in the present's own list (nothing waits for it on the presenting thread),
// made small on a thread of its own (a box of `VICTORY_CAPTURE_DENSE_DIV`
// pixels a side, 4: 1920x1080 becomes 480x270) and appended to
// `<folder>/dense.vfr`: per frame a header of 64 bytes ([`dense_header`]) and
// the picture's rows of 8-bit RGB. `<folder>/dense.json` says what the stream
// holds and which switches `VICTORY_AB` changes. `tools/bench/flashes.py`
// reads both: what flashes for one to three frames, by A/B phase.
//
// What it holds: at most [`DENSE_FLYING`] read-back buffers of the frame's
// size (8.3 MB each at 1920x1080). A frame presented while that many are on
// their way is left out and counted (the stream's frame numbers say so).

/// Read-back buffers on their way at once, at most (the present's list is
/// not waited for: two or three are in the air at the title's frame rate).
const DENSE_FLYING: u64 = 6;

/// The times asked for, in seconds from the world's first frame.
fn dense_asked() -> &'static [(f64, f64)] {
    static ASKED: std::sync::OnceLock<Vec<(f64, f64)>> = std::sync::OnceLock::new();
    ASKED.get_or_init(|| {
        if folder().is_none() {
            return Vec::new();
        }
        std::env::var("VICTORY_CAPTURE_DENSE").map(|v| spans(&v)).unwrap_or_default()
    })
}

/// `all` (or `1`) as every time; `10-20,30.5-40` as those seconds.
pub(crate) fn spans(text: &str) -> Vec<(f64, f64)> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("all") || text == "1" {
        return vec![(0.0, f64::MAX)];
    }
    text.split(',')
        .filter_map(|part| {
            let (from, to) = part.trim().split_once('-')?;
            let (from, to) = (from.trim().parse::<f64>().ok()?, to.trim().parse::<f64>().ok()?);
            (from < to).then_some((from, to))
        })
        .collect()
}

/// The side of the box of pixels that becomes one (`VICTORY_CAPTURE_DENSE_DIV`,
/// 4; 1 to 16).
fn dense_div() -> usize {
    static DIV: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *DIV.get_or_init(|| std::env::var("VICTORY_CAPTURE_DENSE_DIV").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(4usize).clamp(1, 16))
}

/// The world's first frame (the first of 500 draws or more) and the
/// milliseconds since the start at its present; `u64::MAX` before it.
static WORLD_FRAME: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);
static WORLD_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);

/// Seconds since the world's first frame, once there is one.
pub(crate) fn world_seconds() -> Option<f64> {
    let at = WORLD_MS.load(std::sync::atomic::Ordering::Relaxed);
    (at != u64::MAX).then(|| crate::host::now_ms().saturating_sub(at) as f64 / 1e3)
}

/// What a frame was presented under, by the title's thread at its present:
/// the frame, the milliseconds since the start, the A/B switches on and the
/// phase's number, and the flags of [`dense_header`]. The host's present may
/// come later, on another thread, when the next phase has begun.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Under {
    pub(crate) frame: u64,
    pub(crate) ms: u64,
    pub(crate) bits: u32,
    pub(crate) phase: u32,
    pub(crate) flags: u32,
}

/// Flag of a frame: its picture is the window's back buffer (two planes put
/// together), not the title's own target.
pub(crate) const DENSE_BACK: u32 = 1;
/// Flag of a frame: an experiment that breaks the picture on purpose was on
/// at its present (`VICTORY_BARRIER_TEST` with `VICTORY_BARRIER_TEST_AT`).
pub(crate) const DENSE_BROKEN: u32 = 2;

const NOTED: usize = 64;
static UNDER: std::sync::Mutex<[Under; NOTED]> = std::sync::Mutex::new(
    [Under {
        frame: 0,
        ms: 0,
        bits: 0,
        phase: 0,
        flags: 0,
    }; NOTED],
);

/// At the title's present of `frame`, before the A/B's next phase begins:
/// `drawn` draws have run on the host so far.
pub(crate) fn frame_noted(frame: u64, drawn: u64) {
    use std::sync::atomic::Ordering::Relaxed;
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let before = LAST.swap(drawn, Relaxed);
    let ms = crate::host::now_ms();
    if drawn.saturating_sub(before) >= 500 && WORLD_FRAME.compare_exchange(u64::MAX, frame, Relaxed, Relaxed).is_ok() {
        WORLD_MS.store(ms, Relaxed);
        if !dense_asked().is_empty() {
            tracing::info!(frame, "the first frame of 500 draws or more: VICTORY_CAPTURE_DENSE counts its seconds from here");
        }
    }
    if dense_asked().is_empty() {
        return;
    }
    let (bits, phase) = crate::ab::now();
    let flags = if crate::copystat::barrier_test() != 0 { DENSE_BROKEN } else { 0 };
    UNDER.lock().unwrap_or_else(|e| e.into_inner())[frame as usize % NOTED] = Under { frame, ms, bits, phase, flags };
}

fn under(frame: u64) -> Under {
    let noted = UNDER.lock().unwrap_or_else(|e| e.into_inner())[frame as usize % NOTED];
    if noted.frame == frame {
        noted
    } else {
        let (bits, phase) = crate::ab::now();
        Under { frame, ms: crate::host::now_ms(), bits, phase, flags: 0 }
    }
}

/// Whether this present's frame is one to take ([`dense_take`]).
pub(crate) fn dense_due() -> bool {
    dense_now()
}

/// Whether frames are taken now.
fn dense_now() -> bool {
    let asked = dense_asked();
    !asked.is_empty() && world_seconds().is_some_and(|s| asked.iter().any(|&(from, to)| s >= from && s < to))
}

/// A frame on its way back.
pub(crate) struct Dense {
    buffer: ID3D12Resource,
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    back: bool,
}

// SAFETY: a D3D12 resource (free-threaded) and plain data.
unsafe impl Send for Dense {}

struct DenseJob {
    taken: Dense,
    flown: u64,
    frame: u64,
}

static DENSE_FREE: std::sync::Mutex<Vec<Dense>> = std::sync::Mutex::new(Vec::new());
static DENSE_WAITING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Since the start: frames written, frames left out for buffers on their way.
static DENSE_COUNT: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// Records the read-back of `texture` (in the copy-source state) into the
/// present's list, if this frame is one to take. `back`: it is the window's
/// back buffer.
pub(crate) fn dense_take(device: &ID3D12Device, list: &ID3D12GraphicsCommandList, texture: &ID3D12Resource, back: bool) -> Option<Dense> {
    use std::sync::atomic::Ordering::Relaxed;
    if !dense_now() {
        return None;
    }
    if DENSE_WAITING.load(Relaxed) >= DENSE_FLYING {
        DENSE_COUNT[1].fetch_add(1, Relaxed);
        return None;
    }
    // SAFETY: a live texture.
    let d = unsafe { texture.GetDesc() };
    let free = {
        let mut free = DENSE_FREE.lock().unwrap_or_else(|e| e.into_inner());
        // (A window made again in another size: the old buffers go.)
        free.retain(|t| u64::from(t.footprint.Footprint.Width) == d.Width && t.footprint.Footprint.Height == d.Height && t.footprint.Footprint.Format == d.Format);
        free.pop()
    };
    let Some(mut taken) = free else {
        let (buffer, footprint) = read_back(device, list, texture)?;
        return Some(Dense { buffer, footprint, back });
    };
    taken.back = back;
    let to = D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed pointer the location never releases.
        pResource: unsafe { std::mem::transmute_copy(&taken.buffer) },
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: taken.footprint },
    };
    let from = D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: as above.
        pResource: unsafe { std::mem::transmute_copy(texture) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    };
    // SAFETY: an open list, live resources.
    unsafe { list.CopyTextureRegion(&to, 0, 0, 0, &from, None) };
    Some(taken)
}

/// The list with `taken` went to the card as submission `flown` (0: it has
/// run). `frame`: the frame it shows.
pub(crate) fn dense_sent(taken: Dense, flown: u64, frame: u64) {
    use std::sync::atomic::Ordering::Relaxed;
    static THREAD: std::sync::OnceLock<Option<std::sync::mpsc::Sender<DenseJob>>> = std::sync::OnceLock::new();
    let Some(to) = THREAD.get_or_init(|| {
        let (to, from) = std::sync::mpsc::channel::<DenseJob>();
        std::thread::Builder::new().name("victory dense capture".into()).spawn(move || dense_thread(&from)).ok().map(|_| to)
    }) else {
        return;
    };
    DENSE_WAITING.fetch_add(1, Relaxed);
    if to.send(DenseJob { taken, flown, frame }).is_err() {
        DENSE_WAITING.fetch_sub(1, Relaxed);
    }
}

/// `width * height` pixels of 8-bit RGBA (or BGRA) rows `pitch` bytes apart
/// as RGB, each pixel the mean of a box of `div` pixels a side; what is left
/// over at the right and at the bottom is left out. The small picture's width
/// and height.
pub(crate) fn boxed(rows: &[u8], width: usize, height: usize, pitch: usize, bgra: bool, div: usize, out: &mut Vec<u8>) -> (usize, usize) {
    let div = div.max(1);
    let (w, h) = (width / div, height / div);
    out.clear();
    out.reserve(w * h * 3);
    let mut sums = vec![[0u32; 3]; w];
    let (round, area) = ((div * div / 2) as u32, (div * div) as u32);
    for y in 0..h {
        sums.iter_mut().for_each(|s| *s = [0; 3]);
        for row in 0..div {
            let line = &rows[(y * div + row) * pitch..][..w * div * 4];
            for (sum, pixels) in sums.iter_mut().zip(line.chunks_exact(div * 4)) {
                for p in pixels.chunks_exact(4) {
                    sum[0] += u32::from(p[0]);
                    sum[1] += u32::from(p[1]);
                    sum[2] += u32::from(p[2]);
                }
            }
        }
        for s in &sums {
            let c = s.map(|v| ((v + round) / area) as u8);
            out.extend(if bgra { [c[2], c[1], c[0]] } else { c });
        }
    }
    (w, h)
}

/// The 64 bytes before a frame's picture in the stream, little-endian:
/// `VFR1`, the header's length, the frame, the milliseconds since the start at
/// the title's present, the world's first frame, the picture's width and
/// height, the A/B switches on (a bit each, `u32::MAX`: no A/B), the A/B
/// phase's number, flags ([`DENSE_BACK`], [`DENSE_BROKEN`]), the milliseconds
/// since the start at the world's first frame, and zeros.
pub(crate) fn dense_header(under: Under, world: (u64, u64), width: u32, height: u32) -> [u8; 64] {
    let mut h = [0u8; 64];
    h[0..4].copy_from_slice(b"VFR1");
    h[4..8].copy_from_slice(&64u32.to_le_bytes());
    h[8..16].copy_from_slice(&under.frame.to_le_bytes());
    h[16..24].copy_from_slice(&under.ms.to_le_bytes());
    h[24..32].copy_from_slice(&world.0.to_le_bytes());
    h[32..36].copy_from_slice(&width.to_le_bytes());
    h[36..40].copy_from_slice(&height.to_le_bytes());
    h[40..44].copy_from_slice(&under.bits.to_le_bytes());
    h[44..48].copy_from_slice(&under.phase.to_le_bytes());
    h[48..52].copy_from_slice(&under.flags.to_le_bytes());
    h[52..60].copy_from_slice(&world.1.to_le_bytes());
    h
}

/// What `dense.json` says of the stream.
fn dense_about(div: usize, source: (u32, u32), small: (usize, usize), world: (u64, u64)) -> String {
    let (seconds, switches) = crate::ab::plan().unwrap_or((0.0, &[]));
    let names: Vec<String> = switches.iter().map(|s| format!("\"{s}\"")).collect();
    format!(
        "{{\n \"format\": \"VFR1\",\n \"div\": {div},\n \"source\": [{}, {}],\n \"width\": {},\n \"height\": {},\n \"world_frame\": {},\n \"world_ms\": {},\n \
         \"ab_seconds\": {seconds},\n \"ab_switches\": [{}]\n}}\n",
        source.0,
        source.1,
        small.0,
        small.1,
        world.0,
        world.1,
        names.join(", ")
    )
}

fn dense_thread(from: &std::sync::mpsc::Receiver<DenseJob>) {
    use std::io::Write;
    use std::sync::atomic::Ordering::Relaxed;
    let Some(folder) = folder() else { return };
    let mut file = match std::fs::File::create(folder.join("dense.vfr")) {
        Ok(file) => file,
        Err(error) => {
            tracing::warn!(%error, folder = %folder.display(), "VICTORY_CAPTURE_DENSE: no stream could be made there; no frame is saved");
            // (Buffers taken meanwhile are dropped with their jobs.)
            for _job in from {
                DENSE_WAITING.fetch_sub(1, Relaxed);
            }
            return;
        }
    };
    let div = dense_div();
    let mut small = Vec::new();
    let mut told = crate::host::now_ms();
    let mut about = false;
    while let Ok(job) = from.recv() {
        while crate::host::submissions().1 < job.flown {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let f = job.taken.footprint.Footprint;
        let (rgba, bgra) = (matches!(f.Format.0, 27..=29), matches!(f.Format.0, 87 | 90 | 91));
        let mut data = std::ptr::null_mut();
        // SAFETY: the copy has run; the mapping spans the footprint's rows.
        let made = unsafe {
            if !(rgba || bgra) || job.taken.buffer.Map(0, None, Some(&mut data)).is_err() {
                None
            } else {
                let rows = std::slice::from_raw_parts(data.cast::<u8>(), f.RowPitch as usize * (f.Height as usize - 1) + f.Width as usize * 4);
                let size = boxed(rows, f.Width as usize, f.Height as usize, f.RowPitch as usize, bgra, div, &mut small);
                job.taken.buffer.Unmap(0, None);
                Some(size)
            }
        };
        let back = job.taken.back;
        DENSE_FREE.lock().unwrap_or_else(|e| e.into_inner()).push(job.taken);
        DENSE_WAITING.fetch_sub(1, Relaxed);
        let Some((w, h)) = made else {
            static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !ONCE.swap(true, Relaxed) {
                tracing::warn!(format = f.Format.0, "VICTORY_CAPTURE_DENSE: a frame was not saved: not 8-bit color, or not readable");
            }
            continue;
        };
        let world = (WORLD_FRAME.load(Relaxed), WORLD_MS.load(Relaxed));
        let mut under = under(job.frame);
        under.flags |= if back { DENSE_BACK } else { 0 };
        if !about {
            about = true;
            let _ = std::fs::write(folder.join("dense.json"), dense_about(div, (f.Width, f.Height), (w, h), world));
        }
        let header = dense_header(under, world, w as u32, h as u32);
        if file.write_all(&header).and_then(|()| file.write_all(&small)).is_err() {
            static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !ONCE.swap(true, Relaxed) {
                tracing::warn!("VICTORY_CAPTURE_DENSE: a frame could not be written to the stream (disk full?)");
            }
            continue;
        }
        let written = DENSE_COUNT[0].fetch_add(1, Relaxed) + 1;
        if crate::host::now_ms().saturating_sub(told) > 10_000 {
            told = crate::host::now_ms();
            tracing::info!(
                "VICTORY_CAPTURE_DENSE: {written} frames of {w}x{h} written to dense.vfr so far ({:.0} MB), {} left out for {DENSE_FLYING} read-backs on their way; the last was frame {}",
                written as f64 * (64 + w * h * 3) as f64 / 1e6,
                DENSE_COUNT[1].load(Relaxed),
                job.frame
            );
        }
    }
}

#[cfg(test)]
mod tests {
    /// The seconds of full-size frames: in order, what is no time left out.
    #[test]
    fn seconds_of_full_frames_are_sorted_numbers() {
        assert_eq!(super::seconds("98, 15,20.5"), vec![15.0, 20.5, 98.0]);
        assert_eq!(super::seconds("a,-3,7,inf,"), vec![7.0]);
        assert!(super::seconds("").is_empty());
    }

    /// The stream `tools/bench/flashes.py` reads: a box of pixels becomes
    /// their mean in RGB whatever the order in the source, row padding and
    /// what is left over at the edges are left out, and the header says the
    /// frame, its time, the A/B phase and the flags where the tool looks.
    #[test]
    fn a_frame_is_made_small_and_its_header_says_what_it_was_shown_under() {
        // 5 x 3 pixels of BGRA, rows 24 bytes apart (4 bytes of padding), in
        // boxes of two: 2 x 1 pixels come out, the fifth column and the third
        // row are left out.
        let px = |b: u8, g: u8, r: u8| [b, g, r, 255];
        let mut rows = Vec::new();
        for line in [
            [px(10, 20, 30), px(20, 40, 60), px(0, 0, 0), px(0, 0, 4), px(99, 99, 99)],
            [px(30, 60, 90), px(40, 80, 120), px(0, 0, 0), px(0, 0, 4), px(99, 99, 99)],
            [px(77, 77, 77); 5],
        ] {
            rows.extend(line.concat());
            rows.extend([0xee; 4]);
        }
        let mut small = Vec::new();
        assert_eq!(super::boxed(&rows, 5, 3, 24, true, 2, &mut small), (2, 1));
        // Means 25, 50, 75 of blue, green, red: written as red, green, blue.
        assert_eq!(small, vec![75, 50, 25, 2, 0, 0]);
        // The same bytes read as RGBA keep their order.
        assert_eq!(super::boxed(&rows, 5, 3, 24, false, 2, &mut small), (2, 1));
        assert_eq!(small, vec![25, 50, 75, 0, 0, 2]);
        // A box of one is the picture itself, without padding.
        assert_eq!(super::boxed(&rows, 5, 3, 24, false, 1, &mut small), (5, 3));
        assert_eq!((small.len(), &small[..6]), (45, &[10u8, 20, 30, 20, 40, 60][..]));

        let under = super::Under { frame: 0x1_0000_0002, ms: 123_456, bits: 0b101, phase: 7, flags: super::DENSE_BACK | super::DENSE_BROKEN };
        let h = super::dense_header(under, (1000, 60_000), 480, 270);
        assert_eq!(&h[0..4], b"VFR1");
        let word = |at: usize| u32::from_le_bytes(h[at..at + 4].try_into().unwrap());
        let long = |at: usize| u64::from_le_bytes(h[at..at + 8].try_into().unwrap());
        assert_eq!((word(4), long(8), long(16), long(24)), (64, 0x1_0000_0002, 123_456, 1000));
        assert_eq!((word(32), word(36), word(40), word(44), word(48), long(52)), (480, 270, 0b101, 7, 3, 60_000));
        assert!(h[60..].iter().all(|&b| b == 0));
    }

    #[test]
    fn the_times_of_a_dense_capture_are_read() {
        assert_eq!(super::spans("all"), vec![(0.0, f64::MAX)]);
        assert_eq!(super::spans(" 1 "), vec![(0.0, f64::MAX)]);
        assert_eq!(super::spans("10-20, 30.5-40"), vec![(10.0, 20.0), (30.5, 40.0)]);
        // Backwards, empty or not numbers: left out.
        assert_eq!(super::spans("20-10,x,5-,7-9"), vec![(7.0, 9.0)]);
        assert!(super::spans("").is_empty());
    }

    /// What a frame was shown under is kept by its number until the host's
    /// present asks: a later frame in the same place does not answer for it.
    #[test]
    fn what_a_frame_was_shown_under_is_found_by_its_number() {
        let noted = super::Under { frame: 70_001, ms: 5, bits: 3, phase: 9, flags: 0 };
        super::UNDER.lock().unwrap()[70_001 % super::NOTED] = noted;
        assert_eq!(super::under(70_001), noted);
        let other = super::under(70_001 + super::NOTED as u64);
        assert_eq!((other.frame, other.flags), (70_001 + super::NOTED as u64, 0));
        assert_ne!(other.phase, 9);
    }

    #[test]
    fn crc_matches_the_png_check_value() {
        assert_eq!(super::crc32(b"IEND"), 0xae42_6082);
    }

    #[test]
    fn packed_bgr_targets_preserve_color_and_skip_row_padding() {
        // Each 2x2 target has red, green, blue and a mixed color. The first
        // row has a padding word, and alpha bits do not affect the RGB dump.
        for (format, words, mixed) in [
            (85, [0xf800u16, 0x07e0, 0x001f, 0x8408], [132, 130, 66, 255]),
            (86, [0x7c00, 0x03e0, 0x801f, 0xc208], [132, 132, 66, 255]),
            (115, [0x0f00, 0x00f0, 0xf00f, 0xf841], [136, 68, 17, 255]),
        ] {
            let [red, green, blue, blend] = words;
            let rows = [red, green, 0xcafe, blue, blend]
                .map(u16::to_le_bytes)
                .concat();
            let expected = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], mixed].concat();
            assert_eq!(
                super::to_rgba(format, 2, 2, 6, &rows),
                Some(expected),
                "format {format}"
            );
        }
    }

    /// R16G16B16A16_UNORM is integers, not half floats; 89 is 10:10:10:2,
    /// not B8G8R8A8.
    #[test]
    fn unorm16_and_xr_bias_targets_decode_as_their_formats() {
        // Red 0x8000 (a half-float -0), green 0x4000, blue 0.
        let unorm16 = [0x00, 0x80, 0x00, 0x40, 0, 0, 0xff, 0xff];
        assert_eq!(super::to_rgba(11, 1, 1, 8, &unorm16), Some(vec![255, 127, 0, 255]));
        // Red 0x3ff, green 0x1ff, blue 0, alpha 3.
        let xr = (0x3ffu32 | 0x1ff << 10 | 3 << 30).to_le_bytes();
        assert_eq!(super::to_rgba(89, 1, 1, 4, &xr), Some(vec![255, 127, 0, 255]));
        // B8G8R8A8 still swaps to RGBA.
        assert_eq!(super::to_rgba(87, 1, 1, 4, &[1, 2, 3, 4]), Some(vec![3, 2, 1, 255]));
    }
}
