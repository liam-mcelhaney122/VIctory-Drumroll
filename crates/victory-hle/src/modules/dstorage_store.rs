//! The store of unpacked pieces (`VICTORY_UNPACKED_STORE=<folder>`; unset:
//! off): the conditioned copy a PC port reads instead of the console's packed
//! data. A request whose piece is stored is one read from the store's file
//! straight into the destination the title gave, as an uncompressed request
//! is; one that is not is decoded as before and its bytes go to the store by
//! a thread of the store's own (bounded queue, dropped when full).
//!
//! What names a piece ([`Key`]): the title's path of the file, its size and
//! modified time, the offset, the packed, intermediate and unpacked sizes,
//! and the codec with its parameters (the request's zlib and BCPack bits). A
//! changed game file has another size or time and is never answered from an
//! old piece. Each piece carries a hash of its unpacked bytes, checked when
//! it is read: one that fails is dropped and decoded the old way.
//!
//! On disk: segment files `<n>.seg` (pieces: a 24-byte header, then the
//! bytes, raw) of up to 256 MiB, each with `<n>.idx` (48-byte entries, each
//! with a check of its own) written after the piece; a write cut short leaves
//! an entry missing or one that does not check, and the store opens all the
//! same. `wanted.txt` lists every key a run asked for (one line each), for
//! [`condition`]. Over `VICTORY_UNPACKED_STORE_GB` (default 32) the segment
//! used longest ago is dropped; below `VICTORY_UNPACKED_STORE_FREE_GB`
//! (default 50) of free space on the drive nothing more is written. Pieces
//! are stored raw (`re_notes/storage.md`: LZ4 halves zlib pieces but costs a
//! decode, BC pieces do not shrink).

use super::*;
use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;

pub(super) type Hash = [u8; 16];

const SEGMENT_BYTES: u64 = 256 << 20;
const HEADER: u64 = 24;
const ENTRY: usize = 48;
const MAGIC: u32 = 0x3150_4b55; // "UKP1"
/// Bytes of pieces waiting for the writer, at most.
const QUEUED_MOST: u64 = 64 << 20;

/// What names a piece.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Key {
    pub path: String,
    pub size: u64,
    pub modified: u64,
    pub offset: u64,
    pub packed: u32,
    pub intermediate: u32,
    pub unpacked: u32,
    /// The request's zlib and BCPack bits.
    pub codec: u64,
}

impl Key {
    pub fn hash(&self) -> Hash {
        let mut h = blake3::Hasher::new();
        h.update(self.path.to_ascii_lowercase().as_bytes());
        for v in [self.size, self.modified, self.offset, u64::from(self.packed), u64::from(self.intermediate), u64::from(self.unpacked), self.codec] {
            h.update(&v.to_le_bytes());
        }
        h.finalize().as_bytes()[..16].try_into().unwrap_or([0; 16])
    }

    pub fn line(&self) -> String {
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:x}",
            self.path, self.size, self.modified, self.offset, self.packed, self.intermediate, self.unpacked, self.codec
        )
    }

    pub fn parse(line: &str) -> Option<Key> {
        let p: Vec<&str> = line.trim_end().split('\t').collect();
        if p.len() != 8 {
            return None;
        }
        Some(Key {
            path: p[0].to_string(),
            size: p[1].parse().ok()?,
            modified: p[2].parse().ok()?,
            offset: p[3].parse().ok()?,
            packed: p[4].parse().ok()?,
            intermediate: p[5].parse().ok()?,
            unpacked: p[6].parse().ok()?,
            codec: u64::from_str_radix(p[7], 16).ok()?,
        })
    }
}

/// The hash a stored piece's bytes are checked by.
fn sum(bytes: &[u8]) -> Hash {
    blake3::hash(bytes).as_bytes()[..16].try_into().unwrap_or([0; 16])
}

#[derive(Clone, Copy)]
pub(super) struct Entry {
    segment: u32,
    offset: u64,
    len: u32,
    sum: Hash,
}

impl Entry {
    fn bytes(&self, key: &Hash) -> [u8; ENTRY] {
        let mut e = [0u8; ENTRY];
        e[..16].copy_from_slice(key);
        e[16..24].copy_from_slice(&self.offset.to_le_bytes());
        e[24..28].copy_from_slice(&self.len.to_le_bytes());
        e[28..44].copy_from_slice(&self.sum);
        let check = blake3::hash(&e[..44]);
        e[44..48].copy_from_slice(&check.as_bytes()[..4]);
        e
    }

    fn parse(segment: u32, e: &[u8]) -> Option<(Hash, Entry)> {
        if blake3::hash(&e[..44]).as_bytes()[..4] != e[44..48] {
            return None;
        }
        let key: Hash = e[..16].try_into().ok()?;
        Some((
            key,
            Entry {
                segment,
                offset: u64::from_le_bytes(e[16..24].try_into().ok()?),
                len: u32::from_le_bytes(e[24..28].try_into().ok()?),
                sum: e[28..44].try_into().ok()?,
            },
        ))
    }
}

pub(super) struct Segment {
    file: std::fs::File,
    /// The store's clock when a piece of it was last read or written.
    used: AtomicU64,
    bytes: AtomicU64,
}

enum Message {
    Piece(Hash, Vec<u8>),
    Wanted(Hash, Key),
}

/// Counts since the store opened (the writer logs them each second).
#[derive(Default)]
pub(super) struct Counts {
    pub hits: AtomicU64,
    pub hit_bytes: AtomicU64,
    pub hit_ns: AtomicU64,
    pub misses: AtomicU64,
    pub miss_bytes: AtomicU64,
    pub written: AtomicU64,
    pub written_bytes: AtomicU64,
    pub write_ns: AtomicU64,
    pub dropped: AtomicU64,
    pub evicted: AtomicU64,
    pub bad: AtomicU64,
    pub compared: AtomicU64,
    pub compared_bytes: AtomicU64,
    pub differed: AtomicU64,
}

pub(super) struct Store {
    dir: PathBuf,
    index: Mutex<HashMap<Hash, Entry>>,
    segments: Mutex<BTreeMap<u32, Arc<Segment>>>,
    clock: AtomicU64,
    queue: mpsc::SyncSender<Message>,
    queued: AtomicU64,
    pub counts: Counts,
    pub check: bool,
}

fn gb(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.trim().parse::<f64>().ok()).map_or(default << 30, |g| (g * (1u64 << 30) as f64) as u64)
}

/// The store of this run, if one is asked for and opens.
pub(super) fn store() -> Option<&'static Store> {
    static STORE: OnceLock<Option<&'static Store>> = OnceLock::new();
    *STORE.get_or_init(|| {
        let dir = std::env::var_os("VICTORY_UNPACKED_STORE").filter(|v| !v.is_empty())?;
        match Store::open(PathBuf::from(dir), false) {
            Ok(store) => Some(store),
            Err(error) => {
                tracing::warn!(%error, "dstorage store: not opened; requests are decoded as before");
                None
            }
        }
    })
}

impl Store {
    /// Opens (or makes) the store in `dir` and starts its writer.
    pub fn open(dir: PathBuf, conditioning: bool) -> std::io::Result<&'static Store> {
        std::fs::create_dir_all(&dir)?;
        let mut index = HashMap::new();
        let mut segments = BTreeMap::new();
        let mut numbers: Vec<u32> = std::fs::read_dir(&dir)?
            .filter_map(|e| e.ok()?.file_name().to_str()?.strip_suffix(".idx")?.parse().ok())
            .collect();
        numbers.sort_unstable();
        let (mut entries, mut bad) = (0u64, 0u64);
        for &n in &numbers {
            let Ok(file) = std::fs::OpenOptions::new().read(true).open(dir.join(format!("{n}.seg"))) else {
                continue;
            };
            let len = file.metadata().map_or(0, |m| m.len());
            let idx = std::fs::read(dir.join(format!("{n}.idx"))).unwrap_or_default();
            for e in idx.chunks_exact(ENTRY) {
                match Entry::parse(n, e) {
                    Some((key, entry)) if entry.offset >= HEADER && entry.offset + u64::from(entry.len) <= len => {
                        index.insert(key, entry);
                        entries += 1;
                    }
                    _ => bad += 1,
                }
            }
            segments.insert(n, Arc::new(Segment { file, used: AtomicU64::new(u64::from(n)), bytes: AtomicU64::new(len) }));
        }
        let next = numbers.last().map_or(0, |n| n + 1);
        let (queue, received) = mpsc::sync_channel(if conditioning { 64 } else { 4096 });
        let store: &'static Store = Box::leak(Box::new(Store {
            dir: dir.clone(),
            index: Mutex::new(index),
            segments: Mutex::new(segments),
            clock: AtomicU64::new(u64::from(next) << 32),
            queue,
            queued: AtomicU64::new(0),
            counts: Counts::default(),
            check: std::env::var_os("VICTORY_UNPACKED_STORE_CHECK").is_some_and(|v| v != "0"),
        }));
        let wanted: HashSet<Hash> = std::fs::File::open(dir.join("wanted.txt"))
            .map(|f| std::io::BufReader::new(f).lines().map_while(Result::ok).filter_map(|l| Some(Key::parse(&l)?.hash())).collect())
            .unwrap_or_default();
        tracing::info!(
            dir = %dir.display(),
            pieces = entries,
            bad_entries = bad,
            segments = numbers.len(),
            gb = format_args!("{:.2}", store.size() as f64 / (1u64 << 30) as f64),
            wanted = wanted.len(),
            check = store.check,
            "dstorage store: open"
        );
        std::thread::Builder::new()
            .name("dstorage store".into())
            .spawn(move || store.write(next, received, wanted, conditioning))?;
        Ok(store)
    }

    fn size(&self) -> u64 {
        self.segments.lock().unwrap_or_else(|e| e.into_inner()).values().map(|s| s.bytes.load(Ordering::Relaxed)).sum()
    }

    pub fn has(&self, key: &Hash) -> bool {
        self.index.lock().unwrap_or_else(|e| e.into_inner()).contains_key(key)
    }

    /// The stored piece of `key`, if any; a miss is noted for `wanted.txt`.
    pub fn find(&self, key: &Key, hash: &Hash) -> Option<(Entry, Arc<Segment>)> {
        let entry = self.index.lock().unwrap_or_else(|e| e.into_inner()).get(hash).copied();
        let found = entry.and_then(|e| Some((e, self.segments.lock().unwrap_or_else(|e| e.into_inner()).get(&e.segment)?.clone())));
        if found.is_none() {
            self.counts.misses.fetch_add(1, Ordering::Relaxed);
            self.counts.miss_bytes.fetch_add(u64::from(key.unpacked), Ordering::Relaxed);
            let _ = self.queue.try_send(Message::Wanted(*hash, key.clone()));
        }
        found
    }

    /// Reads a stored piece into the start of `out`, checked; the bytes it
    /// holds. A piece that does not read or check is dropped.
    pub fn read(&self, hash: &Hash, found: &(Entry, Arc<Segment>), out: &mut [u8]) -> Result<usize, HRESULT> {
        let started = std::time::Instant::now();
        let (entry, segment) = found;
        let len = entry.len as usize;
        let good = len <= out.len() && {
            let out = &mut out[..len];
            let mut done = 0;
            while done < len {
                match segment.file.seek_read(&mut out[done..], entry.offset + done as u64) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => done += n,
                }
            }
            done == len && sum(out) == entry.sum
        };
        if !good {
            self.counts.bad.fetch_add(1, Ordering::Relaxed);
            self.index.lock().unwrap_or_else(|e| e.into_inner()).remove(hash);
            tracing::warn!(len, "dstorage store: a piece did not read or check; dropped, decoded as before");
            return Err(INVALID_DATA);
        }
        segment.used.store(self.clock.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);
        self.counts.hits.fetch_add(1, Ordering::Relaxed);
        self.counts.hit_bytes.fetch_add(len as u64, Ordering::Relaxed);
        self.counts.hit_ns.fetch_add(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
        Ok(len)
    }

    /// Hands a decoded piece to the writer: dropped if the queue is full.
    pub fn offer(&self, hash: &Hash, bytes: &[u8]) {
        let len = bytes.len() as u64;
        if self.queued.fetch_add(len, Ordering::Relaxed) + len > QUEUED_MOST
            || self.queue.try_send(Message::Piece(*hash, bytes.to_vec())).is_err()
        {
            self.queued.fetch_sub(len, Ordering::Relaxed);
            self.counts.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// As [`Store::offer`], waiting for room (conditioning).
    pub fn offer_waiting(&self, hash: &Hash, bytes: Vec<u8>) {
        self.queued.fetch_add(bytes.len() as u64, Ordering::Relaxed);
        let _ = self.queue.send(Message::Piece(*hash, bytes));
    }

    /// Waits until the writer has written what it was handed.
    pub fn drain(&self) {
        while self.queued.load(Ordering::Relaxed) > 0 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// The writer: appends pieces, notes wanted keys, drops old segments,
    /// and logs the counts each second.
    fn write(&'static self, mut next: u32, received: mpsc::Receiver<Message>, mut wanted: HashSet<Hash>, conditioning: bool) {
        let limit = gb("VICTORY_UNPACKED_STORE_GB", 32);
        let floor = gb("VICTORY_UNPACKED_STORE_FREE_GB", 50);
        let mut active: Option<(u32, std::fs::File, std::fs::File, u64)> = None;
        let mut wanted_file = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join("wanted.txt")).ok();
        let mut last = std::time::Instant::now();
        let mut before = [0u64; 9];
        let mut full = false;
        let mut checked = std::time::Instant::now() - std::time::Duration::from_secs(10);
        loop {
            let message = received.recv_timeout(std::time::Duration::from_millis(250));
            match message {
                Ok(Message::Wanted(hash, key)) => {
                    if wanted.insert(hash)
                        && let Some(f) = wanted_file.as_mut()
                    {
                        let _ = writeln!(f, "{}", key.line());
                    }
                }
                Ok(Message::Piece(hash, bytes)) => {
                    let started = std::time::Instant::now();
                    if checked.elapsed().as_secs() >= 2 {
                        checked = std::time::Instant::now();
                        let free = free_bytes(&self.dir);
                        if free.is_some_and(|f| f < floor) != full {
                            full = !full;
                            tracing::warn!(free_gb = free.unwrap_or(0) >> 30, full, "dstorage store: the drive's free-space floor");
                        }
                    }
                    if !full && !self.has(&hash) {
                        if let Err(error) = self.append(&mut active, &mut next, &hash, &bytes) {
                            tracing::warn!(%error, "dstorage store: a piece not written");
                            active = None;
                        } else {
                            self.counts.written.fetch_add(1, Ordering::Relaxed);
                            self.counts.written_bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                        }
                        self.evict(limit, active.as_ref().map(|a| a.0));
                    } else if full {
                        self.counts.dropped.fetch_add(1, Ordering::Relaxed);
                    }
                    self.queued.fetch_sub(bytes.len() as u64, Ordering::Relaxed);
                    self.counts.write_ns.fetch_add(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(f) = wanted_file.as_mut() {
                        let _ = f.flush();
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            if last.elapsed().as_secs() >= 1 && !conditioning {
                let c = &self.counts;
                let now = [
                    c.hits.load(Ordering::Relaxed),
                    c.hit_bytes.load(Ordering::Relaxed),
                    c.hit_ns.load(Ordering::Relaxed),
                    c.misses.load(Ordering::Relaxed),
                    c.miss_bytes.load(Ordering::Relaxed),
                    c.written.load(Ordering::Relaxed),
                    c.written_bytes.load(Ordering::Relaxed),
                    c.write_ns.load(Ordering::Relaxed),
                    c.dropped.load(Ordering::Relaxed),
                ];
                let d: Vec<u64> = now.iter().zip(before).map(|(a, b)| a - b).collect();
                before = now;
                let secs = last.elapsed().as_secs_f64();
                last = std::time::Instant::now();
                tracing::info!(
                    hits = d[0],
                    hit_mb = format_args!("{:.1}", d[1] as f64 / 1e6),
                    hit_ms = format_args!("{:.1}", d[2] as f64 / 1e6),
                    misses = d[3],
                    miss_mb = format_args!("{:.1}", d[4] as f64 / 1e6),
                    written = d[5],
                    written_mb = format_args!("{:.1}", d[6] as f64 / 1e6),
                    writer_ms = format_args!("{:.1}", d[7] as f64 / 1e6),
                    dropped = d[8],
                    evicted = c.evicted.load(Ordering::Relaxed),
                    bad = c.bad.load(Ordering::Relaxed),
                    compared = c.compared.load(Ordering::Relaxed),
                    differed = c.differed.load(Ordering::Relaxed),
                    store_mb = self.size() >> 20,
                    "dstorage store: last {secs:.1} s"
                );
            }
        }
    }

    fn append(&self, active: &mut Option<(u32, std::fs::File, std::fs::File, u64)>, next: &mut u32, hash: &Hash, bytes: &[u8]) -> std::io::Result<()> {
        if active.as_ref().is_none_or(|a| a.3 + HEADER + bytes.len() as u64 > SEGMENT_BYTES && a.3 > 0) {
            let n = *next;
            *next += 1;
            let seg = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join(format!("{n}.seg")))?;
            let idx = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join(format!("{n}.idx")))?;
            let reader = std::fs::OpenOptions::new().read(true).open(self.dir.join(format!("{n}.seg")))?;
            self.segments.lock().unwrap_or_else(|e| e.into_inner()).insert(
                n,
                Arc::new(Segment { file: reader, used: AtomicU64::new(self.clock.fetch_add(1, Ordering::Relaxed)), bytes: AtomicU64::new(0) }),
            );
            *active = Some((n, seg, idx, 0));
        }
        let Some((n, seg, idx, at)) = active.as_mut() else {
            return Err(std::io::Error::other("no segment"));
        };
        let mut header = [0u8; HEADER as usize];
        header[..4].copy_from_slice(&MAGIC.to_le_bytes());
        header[4..8].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        header[8..24].copy_from_slice(hash);
        seg.write_all(&header)?;
        seg.write_all(bytes)?;
        let entry = Entry { segment: *n, offset: *at + HEADER, len: bytes.len() as u32, sum: sum(bytes) };
        *at += HEADER + bytes.len() as u64;
        // The entry after the piece: a piece without its entry is never read.
        idx.write_all(&entry.bytes(hash))?;
        if let Some(s) = self.segments.lock().unwrap_or_else(|e| e.into_inner()).get(n) {
            s.bytes.store(*at, Ordering::Relaxed);
            s.used.store(self.clock.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);
        }
        self.index.lock().unwrap_or_else(|e| e.into_inner()).insert(*hash, entry);
        Ok(())
    }

    /// Drops the segments used longest ago while the store is over `limit`.
    fn evict(&self, limit: u64, active: Option<u32>) {
        while self.size() > limit {
            let oldest = {
                let segments = self.segments.lock().unwrap_or_else(|e| e.into_inner());
                segments
                    .iter()
                    .filter(|(n, _)| Some(**n) != active)
                    .min_by_key(|(_, s)| s.used.load(Ordering::Relaxed))
                    .map(|(n, _)| *n)
            };
            let Some(n) = oldest else {
                return;
            };
            self.index.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, e| e.segment != n);
            self.segments.lock().unwrap_or_else(|e| e.into_inner()).remove(&n);
            // Readers holding the segment keep its handle; the files go once
            // they let go (a delete of an open file waits for the handles).
            let _ = std::fs::remove_file(self.dir.join(format!("{n}.idx")));
            let _ = std::fs::remove_file(self.dir.join(format!("{n}.seg")));
            self.counts.evicted.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn free_bytes(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    // SAFETY: a NUL-terminated path and a place for the count.
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut())
    };
    (ok != 0).then_some(free)
}

/// Conditioning ahead of a run (`victory condition`): every key of
/// `wanted.txt` not stored yet is read from the game folder, decoded with
/// `threads` threads and stored. Returns (pieces stored, skipped because the
/// file changed or is missing, bytes stored, failed).
pub fn condition(store_dir: &Path, game_dir: &Path, threads: usize) -> std::io::Result<(u64, u64, u64, u64)> {
    let store = Store::open(store_dir.to_path_buf(), true)?;
    let mut keys: Vec<Key> = std::io::BufReader::new(std::fs::File::open(store_dir.join("wanted.txt"))?)
        .lines()
        .map_while(Result::ok)
        .filter_map(|l| Key::parse(&l))
        .filter(|k| !store.has(&k.hash()))
        .collect();
    // In file order, handed out in runs: reads that follow one another on
    // the drive. (A handle the threads share reads one at a time.)
    keys.sort_by(|a, b| (&a.path, a.offset).cmp(&(&b.path, b.offset)));
    const RUN: usize = 32;
    let tables = Tables::builtin().map_err(std::io::Error::other)?;
    let next = std::sync::atomic::AtomicUsize::new(0);
    let (stored, skipped, bytes, failed) = (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                let mut packed = Vec::new();
                // This thread's own handles.
                let mut files: HashMap<String, Option<Arc<std::fs::File>>> = HashMap::new();
                let mut mine = 0..0;
                loop {
                    let i = match mine.next() {
                        Some(i) => i,
                        None => {
                            let first = next.fetch_add(RUN, Ordering::Relaxed);
                            mine = first..(first + RUN).min(keys.len());
                            match mine.next() {
                                Some(i) => i,
                                None => break,
                            }
                        }
                    };
                    let Some(key) = keys.get(i) else {
                        break;
                    };
                    let file = files
                        .entry(key.path.clone())
                        .or_insert_with(|| {
                            let rest = key.path.split_once(":\\").map_or(key.path.as_str(), |(_, r)| r);
                            let file = std::fs::File::open(game_dir.join(rest)).ok()?;
                            (identity(&file) == Some((key.size, key.modified))).then(|| Arc::new(file))
                        })
                        .clone();
                    let Some(file) = file else {
                        skipped.fetch_add(1, Ordering::Relaxed);
                        continue;
                    };
                    packed.resize(key.packed as usize, 0);
                    let mut done = 0;
                    while done < packed.len() {
                        match file.seek_read(&mut packed[done..], key.offset + done as u64) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => done += n,
                        }
                    }
                    let mut out = vec![0u8; key.unpacked as usize];
                    match (done == packed.len()).then(|| unpack_bytes(key.codec, key.intermediate, &packed, &mut out, &tables)) {
                        Some(Ok(n)) => {
                            out.truncate(n);
                            bytes.fetch_add(n as u64, Ordering::Relaxed);
                            stored.fetch_add(1, Ordering::Relaxed);
                            store.offer_waiting(&key.hash(), out);
                        }
                        _ => {
                            failed.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            });
        }
    });
    store.drain();
    tracing::info!(
        writer_s = format_args!("{:.1}", store.counts.write_ns.load(Ordering::Relaxed) as f64 / 1e9),
        written = store.counts.written.load(Ordering::Relaxed),
        "dstorage store: conditioning written"
    );
    Ok((stored.into_inner(), skipped.into_inner(), bytes.into_inner(), failed.into_inner()))
}

/// A file's size and modified time (nanoseconds since the Unix epoch), as
/// a key names it.
pub(super) fn identity(file: &std::fs::File) -> Option<(u64, u64)> {
    let m = file.metadata().ok()?;
    let modified = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as u64;
    Some((m.len(), modified))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(offset: u64, unpacked: u32) -> Key {
        Key { path: "G:\\made-up.rpf".into(), size: 1000, modified: 5, offset, packed: 10, intermediate: 0, unpacked, codec: 1 }
    }

    fn bytes(n: usize, seed: u8) -> Vec<u8> {
        (0..n).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
    }

    #[test]
    fn keys_name_every_field_and_survive_their_line() {
        let k = key(4096, 65536);
        assert_eq!(Key::parse(&k.line()), Some(k.clone()));
        let mut other = k.clone();
        other.modified += 1;
        assert_ne!(k.hash(), other.hash(), "a changed file is another key");
        other = k.clone();
        other.codec = 1 | 7 << 1;
        assert_ne!(k.hash(), other.hash());
    }

    #[test]
    fn pieces_written_are_read_back_checked_and_survive_a_reopen_and_a_cut_write() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().to_path_buf(), true).unwrap();
        let pieces: Vec<(Key, Vec<u8>)> = (0..20).map(|i| (key(i * 100, 3000 + i as u32), bytes(3000 + i as usize, i as u8))).collect();
        for (k, b) in &pieces {
            store.offer_waiting(&k.hash(), b.clone());
        }
        store.drain();
        for (k, b) in &pieces {
            let h = k.hash();
            let found = store.find(k, &h).expect("stored");
            let mut out = vec![0u8; b.len() + 7];
            assert_eq!(store.read(&h, &found, &mut out), Ok(b.len()));
            assert_eq!(&out[..b.len()], &b[..]);
        }
        // A write cut short: half an entry at the end of an index, and a
        // piece's bytes changed on disk.
        let idx = std::fs::read_dir(dir.path()).unwrap().filter_map(|e| e.ok()).find(|e| e.path().extension().is_some_and(|x| x == "idx")).unwrap().path();
        std::fs::OpenOptions::new().append(true).open(&idx).unwrap().write_all(&[1u8; 20]).unwrap();
        let seg = idx.with_extension("seg");
        let mut data = std::fs::read(&seg).unwrap();
        data[(HEADER + 5) as usize] ^= 0xff;
        std::fs::write(&seg, &data).unwrap();
        let again = Store::open(dir.path().to_path_buf(), true).unwrap();
        let (k0, b0) = &pieces[0];
        let h0 = k0.hash();
        let found = again.find(k0, &h0).expect("its entry still reads");
        let mut out = vec![0u8; b0.len()];
        assert_eq!(again.read(&h0, &found, &mut out), Err(INVALID_DATA), "the changed piece fails its check");
        assert!(again.find(k0, &h0).is_none(), "and is dropped");
        let (k1, b1) = &pieces[1];
        let found = again.find(k1, &k1.hash()).expect("the others stay");
        let mut out = vec![0u8; b1.len()];
        assert_eq!(again.read(&k1.hash(), &found, &mut out), Ok(b1.len()));
        assert_eq!(&out[..b1.len()], &b1[..]);
    }

    #[test]
    fn misses_are_listed_once_for_conditioning() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().to_path_buf(), false).unwrap();
        for _ in 0..3 {
            assert!(store.find(&key(1, 2), &key(1, 2).hash()).is_none());
        }
        assert!(store.find(&key(2, 2), &key(2, 2).hash()).is_none());
        let started = std::time::Instant::now();
        let lines = loop {
            let text = std::fs::read_to_string(dir.path().join("wanted.txt")).unwrap_or_default();
            if text.lines().count() >= 2 || started.elapsed().as_secs() > 5 {
                break text;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        let keys: Vec<Key> = lines.lines().filter_map(Key::parse).collect();
        assert_eq!(keys, vec![key(1, 2), key(2, 2)]);
    }
}

/// What a hit costs: every stored piece read back and checked, by
/// `VICTORY_STORE_BENCH_THREADS` threads (default 1), from the store in
/// `VICTORY_STORE_BENCH` (read only).
/// `cargo test --profile diag -p victory-hle --lib store_read_bench -- --ignored --nocapture`
#[cfg(test)]
#[test]
#[ignore = "needs a store"]
fn store_read_bench() {
    let dir = PathBuf::from(std::env::var("VICTORY_STORE_BENCH").expect("VICTORY_STORE_BENCH"));
    let threads: usize = std::env::var("VICTORY_STORE_BENCH_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let store = Store::open(dir, true).expect("the store");
    let pieces: Vec<(Hash, Entry)> = store.index.lock().unwrap().iter().map(|(k, e)| (*k, *e)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let (bytes, read_ns, sum_ns) = (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
    let started = std::time::Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut out = Vec::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((hash, entry)) = pieces.get(i) else {
                        break;
                    };
                    let segment = store.segments.lock().unwrap().get(&entry.segment).cloned().unwrap();
                    out.resize(entry.len as usize, 0);
                    let t = std::time::Instant::now();
                    let mut done = 0;
                    while done < out.len() {
                        done += segment.file.seek_read(&mut out[done..], entry.offset + done as u64).unwrap();
                    }
                    let r = t.elapsed().as_nanos() as u64;
                    let t = std::time::Instant::now();
                    assert_eq!(sum(&out), entry.sum, "{hash:?}");
                    sum_ns.fetch_add(t.elapsed().as_nanos() as u64, Ordering::Relaxed);
                    read_ns.fetch_add(r, Ordering::Relaxed);
                    bytes.fetch_add(out.len() as u64, Ordering::Relaxed);
                }
            });
        }
    });
    let wall = started.elapsed().as_secs_f64();
    let mb = bytes.load(Ordering::Relaxed) as f64 / 1e6;
    println!(
        "{} pieces, {mb:.0} MB, {threads} threads: {wall:.1} s wall ({:.0} MB/s); per thread: read {:.0} MB/s, check {:.0} MB/s",
        pieces.len(),
        mb / wall,
        mb / (read_ns.load(Ordering::Relaxed) as f64 / 1e9) * threads as f64 / threads as f64,
        mb / (sum_ns.load(Ordering::Relaxed) as f64 / 1e9)
    );
}
