//! Merged reads (`VICTORY_DSTORAGE_MERGE=1`; unset or `0`: off, as before):
//! when the title submits a batch, the requests of it that read the same
//! file at offsets near one another are read with one read of the range that
//! holds them all, and each request is then decoded from its slice of that
//! buffer.
//!
//! Why (re_notes/streamlag.md sections 10-11, re_notes/mergedreads.md): this
//! PC's drive answers a share of its read commands in 100-400 ms whatever the
//! queue depth, and a batch waits for its slowest read. Fewer, longer commands
//! meet that tail less often and carry more bytes each.
//!
//! What the title sees does not change: every request still runs through
//! [`super::execute`] (the same checks, decode and destination writes); only
//! where its source bytes come from does. A joined read that fails in any way
//! (an error, the end of the file, a short read) is not tried again: every
//! request of it reads its own source as before, with that path's retries
//! and errors. Status entries are written by the same rule
//! (`Lane::flush`): a join never spans a status entry of its queue, and its
//! requests run, and are counted finished, together.
//!
//! The switch is read at every submit, so in diagnostics builds
//! `VICTORY_AB=<seconds>,VICTORY_DSTORAGE_MERGE` alternates it inside one run.
//! `VICTORY_DSTORAGE_MERGE_GAP=<bytes>` (default [`GAP`]) and
//! `VICTORY_DSTORAGE_MERGE_MOST=<bytes>` (default [`MOST`]) are read once.
//! `VICTORY_DSTORAGE_MERGE_CHECK=<n>`: every n-th request answered from a
//! joined buffer is also read the old way and the bytes compared.

use super::*;
use std::cell::RefCell;

/// Gap between two ranges (bytes read and thrown away) that still joins them.
pub(super) const GAP: u64 = 64 << 10;
/// The longest joined read. Six workers holding one each stay within a
/// fifth of the staging limit ([`super::STAGING`]).
pub(super) const MOST: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Limits {
    pub gap: u64,
    pub most: u64,
}

/// The limits in force: the variables, else the defaults; read once.
pub(super) fn limits() -> Limits {
    static LIMITS: OnceLock<Limits> = OnceLock::new();
    *LIMITS.get_or_init(|| {
        let read = |name: &str, default: u64, range: std::ops::RangeInclusive<u64>| {
            std::env::var(name)
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|v| range.contains(v))
                .unwrap_or(default)
        };
        let limits = Limits {
            gap: read("VICTORY_DSTORAGE_MERGE_GAP", GAP, 0..=(16 << 20)),
            most: read("VICTORY_DSTORAGE_MERGE_MOST", MOST, (4 << 10)..=(16 << 20)),
        };
        tracing::info!(gap = limits.gap, most = limits.most, "dstorage: merged reads' limits (VICTORY_DSTORAGE_MERGE_GAP, _MOST)");
        limits
    })
}

/// Whether batches submitted now are joined.
pub(super) fn on() -> bool {
    static ONCE: OnceLock<bool> = OnceLock::new();
    super::opted("VICTORY_DSTORAGE_MERGE", &ONCE)
}

/// The limits for a batch submitted now, `None` while off.
pub(super) fn now() -> Option<Limits> {
    #[cfg(test)]
    if FORCE.with(std::cell::Cell::get) {
        return Some(limits());
    }
    on().then(limits)
}

#[cfg(test)]
thread_local! {
    /// Tests: merged reads on for batches submitted from this thread (the
    /// title's submit runs on the caller's thread), while a [`Forced`] lives.
    static FORCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: merged reads on for this thread's submits until dropped.
#[cfg(test)]
pub(super) struct Forced;

#[cfg(test)]
impl Forced {
    pub(super) fn on() -> Forced {
        FORCE.with(|f| f.set(true));
        Forced
    }
}

#[cfg(test)]
impl Drop for Forced {
    fn drop(&mut self) {
        FORCE.with(|f| f.set(false));
    }
}
/// Tests: 1 serial decode, 2 spread over the workers, 3 spread with nothing
/// read for the join (each request reads alone), 0 as the variable says.
#[cfg(test)]
pub(super) static SERIAL_FOR_TEST: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// Tests: joined reads of this file object fail.
#[cfg(test)]
pub(super) static FAIL_FILE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Requests served from joined reads, joined reads made and failed (for
/// the tests and the debug summary).
pub(super) static SERVED: AtomicU64 = AtomicU64::new(0);
pub(super) static JOINED_READS: AtomicU64 = AtomicU64::new(0);
pub(super) static JOINED_FAILED: AtomicU64 = AtomicU64::new(0);

/// What a command of a submitted batch is to the joins.
#[derive(Clone, Copy, Debug)]
pub(super) enum Role {
    /// A status entry, or a read alone (as before).
    Alone,
    /// The first request (in queue order) of a join: it waits on the queue
    /// for all of them, and its worker reads the range.
    First(Span),
    /// Another request of the join whose first is the batch's command of
    /// this index.
    Other(usize),
}

/// The range a request reads from a file, if it may join others: read from
/// a file, by options `execute` serves, with a source and a destination, and
/// not refused before its read (an uncompressed source larger than its
/// destination).
fn piece(request: &Request) -> Option<Piece> {
    let options = request.options;
    let served = options & !(ZLIB | BCPACK | PAGE_DESTINATION | MEMORY_SOURCE) == 0;
    let raw_fits = options & (ZLIB | BCPACK) != 0 || request.source_size <= request.destination_size;
    (served && options & MEMORY_SOURCE == 0 && raw_fits && !request.source.is_null() && !request.destination.is_null() && request.source_size > 0)
        .then_some(Piece { file: request.source as usize, offset: request.offset, size: request.source_size })
}

/// The roles of a batch's commands, in order: joins are planned within each
/// stretch between two status entries, so a status entry never waits for a
/// request enqueued after it.
pub(super) fn roles(commands: &[Command], limits: Limits) -> Vec<Role> {
    let mut roles = vec![Role::Alone; commands.len()];
    let mut start = 0;
    while start < commands.len() {
        let end = commands[start..].iter().position(|c| matches!(c, Command::Status(_))).map_or(commands.len(), |n| start + n);
        let pieces: Vec<Option<Piece>> = commands[start..end]
            .iter()
            .map(|c| match c {
                Command::Read(read) => piece(&read.request),
                Command::Status(_) => None,
            })
            .collect();
        for join in plan(&pieces, limits) {
            let first = start + join.members[0];
            roles[first] = Role::First(Span { file: join.file, offset: join.offset, len: join.len });
            for &m in &join.members[1..] {
                roles[start + m] = Role::Other(first);
            }
        }
        start = end + 1;
    }
    roles
}

/// A request's source range in a file (`file`: our file object's address).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Piece {
    pub file: usize,
    pub offset: u64,
    pub size: u32,
}

/// One read for several requests: `[offset, offset + len)` of `file`, and
/// the requests it holds (indices into the planned list, ascending).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Join {
    pub file: usize,
    pub offset: u64,
    pub len: u64,
    pub members: Vec<usize>,
}

/// The joins of one stretch of a batch (requests between two status entries,
/// in queue order; `None`: not to be joined). Ranges of a file, by offset,
/// are joined while the gap from the end of what is joined so far is at most
/// `gap` and the whole stays at most `most`; overlapping ranges join. Only
/// joins of two or more requests are returned; the rest read alone.
pub(super) fn plan(pieces: &[Option<Piece>], limits: Limits) -> Vec<Join> {
    let mut order: Vec<(usize, u64, usize, u64)> = pieces
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let p = p.as_ref()?;
            let size = u64::from(p.size);
            (size > 0 && size <= limits.most).then_some((p.file, p.offset, i, size))
        })
        .collect();
    order.sort_unstable();
    let mut joins = Vec::new();
    let mut current: Option<Join> = None;
    for (file, offset, i, size) in order {
        let end = offset.saturating_add(size);
        if let Some(join) = current.as_mut()
            && join.file == file
            && offset <= (join.offset + join.len).saturating_add(limits.gap)
            && end.max(join.offset + join.len) - join.offset <= limits.most
        {
            join.len = end.max(join.offset + join.len) - join.offset;
            join.members.push(i);
            continue;
        }
        if let Some(done) = current.take().filter(|j| j.members.len() > 1) {
            joins.push(done);
        }
        current = Some(Join { file, offset, len: size, members: vec![i] });
    }
    if let Some(done) = current.filter(|j| j.members.len() > 1) {
        joins.push(done);
    }
    for join in &mut joins {
        join.members.sort_unstable();
    }
    joins
}

/// A joined read to make: which file object and range.
#[derive(Clone, Copy, Debug)]
pub(super) struct Span {
    pub file: usize,
    pub offset: u64,
    pub len: u64,
}

/// A join's read: its range and bytes (`None` once the read failed: then
/// nothing is served and every request of it reads alone). Shared by the
/// workers that decode the join's requests; freed with the last of them.
pub(super) struct Joined {
    file: usize,
    offset: u64,
    bytes: Option<Vec<u8>>,
}

impl Joined {
    /// Whether the read succeeded (its requests are served from it).
    pub(super) fn read(&self) -> bool {
        self.bytes.is_some()
    }
}

#[cfg(test)]
impl Joined {
    pub(super) fn for_test(file: usize, offset: u64, bytes: Vec<u8>) -> std::sync::Arc<Joined> {
        std::sync::Arc::new(Joined { file, offset, bytes: Some(bytes) })
    }
}

thread_local! {
    /// The join whose request this worker runs now.
    static JOINED: RefCell<Option<std::sync::Arc<Joined>>> = const { RefCell::new(None) };
}

/// Reads `span` once (no retries) into a buffer of its own.
pub(super) fn read_span(span: Span) -> std::sync::Arc<Joined> {
    #[cfg(test)]
    if SERIAL_FOR_TEST.load(Ordering::Relaxed) == 3 {
        return std::sync::Arc::new(Joined { file: span.file, offset: span.offset, bytes: None });
    }
    // SAFETY: a file object we created, which the title keeps open while
    // its requests are queued.
    let files = &unsafe { &*(span.file as *const Instance<File>) }.state.files;
    let len = span.len as usize;
    let mut buffer = vec![0u8; len];
    let started = std::time::Instant::now();
    let read = steps::timed(steps::READ, || read_all(files, &mut buffer, span.offset));
    #[cfg(test)]
    let read = if FAIL_FILE.load(Ordering::Relaxed) == span.file { Err(std::io::Error::other("a test's failed joined read")) } else { read };
    JOINED_READS.fetch_add(1, Ordering::Relaxed);
    if read.is_err() {
        JOINED_FAILED.fetch_add(1, Ordering::Relaxed);
    }
    let took = started.elapsed();
    super::READING.fetch_add(took.as_nanos() as u64, Ordering::Relaxed);
    // The read's step time is not any request's (it is not in a `T` line).
    let _ = steps::take();
    if lag::on() {
        lag::file_read(span.len, true, took, read.is_ok());
    }
    if let Err(error) = &read {
        tracing::debug!(%error, offset = span.offset, len, "dstorage: a joined read failed; its requests read alone");
    }
    std::sync::Arc::new(Joined { file: span.file, offset: span.offset, bytes: read.is_ok().then_some(buffer) })
}

/// Runs `f` (a request's `execute`) with its source served from `joined`.
pub(super) fn serving<R>(joined: Option<std::sync::Arc<Joined>>, f: impl FnOnce() -> R) -> R {
    if joined.is_none() {
        return f();
    }
    JOINED.with(|j| *j.borrow_mut() = joined);
    let done = f();
    JOINED.with(|j| j.borrow_mut().take());
    done
}

/// `VICTORY_DSTORAGE_MERGE_SERIAL=1`: a join's requests are decoded on the
/// worker that read it, one after another (the first form, kept to compare).
pub(super) fn serial() -> bool {
    #[cfg(test)]
    match SERIAL_FOR_TEST.load(Ordering::Relaxed) {
        1 => return true,
        2 => return false,
        _ => {}
    }
    static ONCE: OnceLock<bool> = OnceLock::new();
    super::opted("VICTORY_DSTORAGE_MERGE_SERIAL", &ONCE)
}

/// Fills `out` from `offset` with one read after another until it is full;
/// any error, end of file or failure to progress fails it.
fn read_all(files: &Files, out: &mut [u8], offset: u64) -> std::io::Result<()> {
    let mut done = 0;
    while done < out.len() {
        match files.read_at(&mut out[done..], offset + done as u64)? {
            0 => return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof)),
            n => done += n,
        }
    }
    Ok(())
}

/// If this worker runs a join that holds `[offset, offset + out.len())` of
/// `file`, copies those bytes into `out` and says so.
pub(super) fn serve(file: usize, offset: u64, out: &mut [u8]) -> bool {
    JOINED.with(|j| {
        let j = j.borrow();
        let Some(Joined { file: f, offset: start, bytes: Some(bytes) }) = j.as_deref() else {
            return false;
        };
        let Some(at) = offset.checked_sub(*start) else {
            return false;
        };
        let (at, len) = (at as usize, out.len());
        if *f != file || at.checked_add(len).is_none_or(|end| end > bytes.len()) {
            return false;
        }
        out.copy_from_slice(&bytes[at..at + len]);
        SERVED.fetch_add(1, Ordering::Relaxed);
        if let Some(every) = check_every() {
            check::sample(every, file, offset, out);
        }
        true
    })
}

/// `VICTORY_DSTORAGE_MERGE_CHECK=<n>` (n at least 1): every n-th request
/// served from a join is compared with the old way's read.
fn check_every() -> Option<u64> {
    static EVERY: OnceLock<Option<u64>> = OnceLock::new();
    *EVERY.get_or_init(|| {
        std::env::var("VICTORY_DSTORAGE_MERGE_CHECK").ok().and_then(|v| v.trim().parse::<u64>().ok()).filter(|&n| n > 0)
    })
}

/// The check's counts, a line every 2,000 comparisons and on every difference.
pub(super) mod check {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

    static SERVED: AtomicU64 = AtomicU64::new(0);
    static COMPARED: AtomicU64 = AtomicU64::new(0);
    static BYTES: AtomicU64 = AtomicU64::new(0);
    static DIFFERED: AtomicU64 = AtomicU64::new(0);
    static FAILED: AtomicU64 = AtomicU64::new(0);

    /// Whether the old way's bytes match `served`: `Some(true)` the same,
    /// `Some(false)` different, `None` the old read failed.
    pub(in crate::modules::dstorage) fn compare(files: &Files, offset: u64, served: &[u8]) -> Option<bool> {
        let mut alone = vec![0u8; served.len()];
        read_all(files, &mut alone, offset).ok()?;
        Some(alone == served)
    }

    pub(super) fn sample(every: u64, file: usize, offset: u64, served: &[u8]) {
        if !SERVED.fetch_add(1, Relaxed).is_multiple_of(every) {
            return;
        }
        // SAFETY: as in `read_span`.
        let files = &unsafe { &*(file as *const Instance<File>) }.state.files;
        let result = compare(files, offset, served);
        let n = COMPARED.fetch_add(1, Relaxed) + 1;
        let bytes = BYTES.fetch_add(served.len() as u64, Relaxed) + served.len() as u64;
        let differed = DIFFERED.load(Relaxed) + u64::from(result == Some(false));
        let failed = FAILED.load(Relaxed) + u64::from(result.is_none());
        match result {
            Some(true) => {}
            Some(false) => {
                DIFFERED.fetch_add(1, Relaxed);
                tracing::warn!(offset, len = served.len(), "dstorage merge check: a joined read's slice differs from the request's own read");
            }
            None => {
                FAILED.fetch_add(1, Relaxed);
                tracing::warn!(offset, len = served.len(), "dstorage merge check: the request's own read failed where the joined read did not");
            }
        }
        // A line on every difference, every 2,000 comparisons, and at least
        // every 10 s while comparisons come (so a short run shows its count).
        static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
        let due = {
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            let due = last.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(10));
            if due {
                *last = Some(std::time::Instant::now());
            }
            due
        };
        if result != Some(true) || n.is_multiple_of(2000) || due {
            tracing::info!(compared = n, bytes, differed, failed, "dstorage merge check (VICTORY_DSTORAGE_MERGE_CHECK): joined slices compared with single reads");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const L: Limits = Limits { gap: 64 << 10, most: 1 << 20 };

    fn p(file: usize, offset: u64, size: u32) -> Option<Piece> {
        Some(Piece { file, offset, size })
    }

    fn j(file: usize, offset: u64, len: u64, members: &[usize]) -> Join {
        Join { file, offset, len, members: members.to_vec() }
    }

    #[test]
    fn adjacent_and_near_ranges_join_far_ones_do_not() {
        let pieces = [p(1, 0, 100), p(1, 100, 50), p(1, 150 + (64 << 10), 10), p(1, 160 + (128 << 10) + 1, 10)];
        assert_eq!(plan(&pieces, L), vec![j(1, 0, 160 + (64 << 10), &[0, 1, 2])]);
    }

    #[test]
    fn a_gap_one_byte_too_wide_splits() {
        let gap = 64 << 10;
        let pieces = [p(1, 0, 10), p(1, 10 + gap + 1, 10), p(1, 20 + 2 * gap + 1, 10)];
        assert_eq!(plan(&pieces, L), vec![j(1, 10 + gap + 1, 20 + gap, &[1, 2])]);
    }

    #[test]
    fn files_are_joined_apart_and_order_is_queue_order() {
        // Asked out of offset order and interleaved over two files.
        let pieces = [p(2, 500, 100), p(1, 300, 100), p(2, 0, 100), p(1, 0, 100), p(2, 200, 100)];
        assert_eq!(plan(&pieces, L), vec![j(1, 0, 400, &[1, 3]), j(2, 0, 600, &[0, 2, 4])]);
    }

    #[test]
    fn requests_not_to_join_and_empty_ones_are_left_out() {
        let pieces = [p(1, 0, 100), None, p(1, 100, 0), p(1, 100, 100), None];
        assert_eq!(plan(&pieces, L), vec![j(1, 0, 200, &[0, 3])]);
        assert_eq!(plan(&[p(1, 0, 100), None], L), vec![]);
        assert_eq!(plan(&[], L), vec![]);
    }

    #[test]
    fn overlapping_and_repeated_ranges_join_as_their_union() {
        let pieces = [p(1, 0, 100), p(1, 50, 100), p(1, 0, 100), p(1, 20, 10)];
        assert_eq!(plan(&pieces, L), vec![j(1, 0, 150, &[0, 1, 2, 3])]);
    }

    #[test]
    fn the_longest_read_bounds_a_join_and_larger_requests_read_alone() {
        let most = 1 << 20;
        let half = (most / 2) as u32;
        // Two halves fill one join; the third starts the next; the request
        // larger than the bound reads alone even though it touches them.
        let pieces = [p(1, 0, half), p(1, u64::from(half), half), p(1, most, half), p(1, most + u64::from(half), half), p(1, 2 * most, (most + 1) as u32)];
        assert_eq!(plan(&pieces, L), vec![j(1, 0, most, &[0, 1]), j(1, most, most, &[2, 3])]);
        // A request that would carry the join past the bound starts a new one
        // (the boundary falls between requests, never inside one).
        let pieces = [p(1, 0, (most - 100) as u32), p(1, most - 100, 200), p(1, most + 100, 10)];
        assert_eq!(plan(&pieces, L), vec![j(1, most - 100, 210, &[1, 2])]);
    }

    #[test]
    fn a_request_over_the_end_of_a_full_join_starts_the_next_whole() {
        let most = 1 << 20;
        // The second overlaps the first's tail but would carry the join past
        // the bound: it starts a join of its own and lies wholly inside it.
        let pieces = [p(1, 0, (most - 100) as u32), p(1, most - 200, 300), p(1, most + 100, 50)];
        assert_eq!(plan(&pieces, L), vec![j(1, most - 200, 350, &[1, 2])]);
    }

    #[test]
    fn offsets_near_the_top_do_not_overflow() {
        let top = u64::MAX - 100;
        let pieces = [p(1, top, 50), p(1, top + 50, 50)];
        assert_eq!(plan(&pieces, L), vec![j(1, top, 100, &[0, 1])]);
    }

    /// The planner over a streaming log's requests (`VICTORY_DSTORAGE_LOG`):
    /// `VICTORY_MERGE_LOG=<log> VICTORY_MERGE_FROM=<ms> VICTORY_MERGE_TO=<ms>
    /// [VICTORY_MERGE_PLAN=<out>] cargo test ... plan_a_streaming_log -- --ignored --nocapture`.
    /// Batches are runs of a queue's requests with consecutive numbers
    /// submitted within a millisecond, in queue order; a status entry between
    /// two requests (a gap in the numbers) cuts it, as `roles` does;
    /// requests done in [from, to]. Prints reads and
    /// bytes for several limits; with `VICTORY_MERGE_PLAN` writes the read
    /// commands of the default limits (file path, offset, bytes, batch) in
    /// the order of the batches' submits, for `tools/streamlag/replay2 -plan`.
    #[test]
    #[ignore = "reads a streaming log named by VICTORY_MERGE_LOG"]
    fn plan_a_streaming_log() {
        use std::collections::{BTreeMap, HashMap};
        use std::io::{BufRead, Write};
        let path = std::env::var("VICTORY_MERGE_LOG").expect("VICTORY_MERGE_LOG");
        let ms = |name: &str, default: u64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default);
        let (from, to) = (ms("VICTORY_MERGE_FROM", 0), ms("VICTORY_MERGE_TO", u64::MAX));
        let mut names: HashMap<usize, String> = HashMap::new();
        // By lane: (seq, submitted, request).
        let mut lanes: BTreeMap<u64, Vec<(u64, u64, Request)>> = BTreeMap::new();
        let reader = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(&path).unwrap());
        for line in reader.lines() {
            let line = line.unwrap();
            let p: Vec<&str> = line.split('\t').collect();
            match p.as_slice() {
                ["F", addr, name] => {
                    names.insert(usize::from_str_radix(addr, 16).unwrap(), name.to_string());
                }
                ["R", lane, seq, file, offset, source, destination, options, _, submitted, _, done, _] => {
                    let done: u64 = done.parse().unwrap();
                    if done < from || done > to {
                        continue;
                    }
                    let request = Request {
                        options: u64::from_str_radix(options, 16).unwrap(),
                        destination: 0x1000 as *mut c_void,
                        page_offset: 0,
                        destination_size: destination.parse().unwrap(),
                        source: usize::from_str_radix(file, 16).unwrap() as *const c_void,
                        offset: offset.parse().unwrap(),
                        source_size: source.parse().unwrap(),
                        intermediate_size: 0,
                        tag: 0,
                        name: std::ptr::null(),
                    };
                    lanes.entry(lane.parse().unwrap()).or_default().push((seq.parse().unwrap(), submitted.parse().unwrap(), request));
                }
                _ => {}
            }
        }
        // Stretches: (submitted, first seq, pieces in queue order).
        let mut stretches: Vec<(u64, u64, Vec<Option<Piece>>)> = Vec::new();
        for requests in lanes.values_mut() {
            requests.sort_by_key(|r| r.0);
            let mut last: Option<(u64, u64)> = None;
            for &(seq, submitted, request) in requests.iter() {
                let cut = match last {
                    None => true,
                    // The log's submit times are rounded per request (a
                    // millisecond either way): a batch is a run of numbers
                    // with nothing between them, submitted within 1 ms.
                    Some((prev, at)) => at.abs_diff(submitted) > 1 || seq != prev + 1,
                };
                if cut {
                    stretches.push((submitted, seq, Vec::new()));
                }
                stretches.last_mut().unwrap().2.push(piece(&request));
                last = Some((seq, submitted));
            }
        }
        stretches.sort_by_key(|s| (s.0, s.1));
        let requests: usize = stretches.iter().map(|s| s.2.iter().flatten().count()).sum();
        let asked: u64 = stretches.iter().flat_map(|s| s.2.iter().flatten()).map(|p| u64::from(p.size)).sum();
        println!("# {path}: {requests} requests from files in {} stretches, {:.1} MB asked", stretches.len(), asked as f64 / 1e6);
        println!("gap\tmost\treads\tfewer %\tMB read\tmore read %\tin joins %\tjoin p50 KB\tp95 KB\tmax KB\trequests a join p50/p95/max");
        let quant = |v: &mut Vec<u64>, q: f64| if v.is_empty() { 0 } else { v.sort_unstable(); v[((q * v.len() as f64).ceil() as usize).clamp(1, v.len()) - 1] };
        let plan_all = |limits: Limits| {
            let mut out = Vec::new();
            for (k, (_, _, pieces)) in stretches.iter().enumerate() {
                let joins = plan(pieces, limits);
                let mut joined = vec![false; pieces.len()];
                for join in &joins {
                    for &m in &join.members {
                        joined[m] = true;
                    }
                }
                // In queue order of each read's first request.
                let mut reads: Vec<(usize, usize, u64, u64, usize)> = joins.iter().map(|j| (j.members[0], j.file, j.offset, j.len, j.members.len())).collect();
                for (i, p) in pieces.iter().enumerate() {
                    if let (Some(p), false) = (p, joined[i]) {
                        reads.push((i, p.file, p.offset, u64::from(p.size), 1));
                    }
                }
                reads.sort_unstable();
                out.extend(reads.into_iter().map(|(_, file, offset, len, n)| (k, file, offset, len, n)));
            }
            out
        };
        for gap in [0u64, 4 << 10, 16 << 10, 64 << 10, 256 << 10, 1 << 20] {
            for most in [256u64 << 10, 1 << 20, 4 << 20, 32 << 20] {
                let reads = plan_all(Limits { gap, most });
                let bytes: u64 = reads.iter().map(|r| r.3).sum();
                let in_joins: usize = reads.iter().filter(|r| r.4 > 1).map(|r| r.4).sum();
                let mut lens: Vec<u64> = reads.iter().filter(|r| r.4 > 1).map(|r| r.3).collect();
                let mut counts: Vec<u64> = reads.iter().filter(|r| r.4 > 1).map(|r| r.4 as u64).collect();
                println!(
                    "{}\t{}\t{}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.0}\t{:.0}\t{:.0}\t{}/{}/{}",
                    gap,
                    most,
                    reads.len(),
                    100.0 * (1.0 - reads.len() as f64 / requests as f64),
                    bytes as f64 / 1e6,
                    100.0 * (bytes as f64 / asked as f64 - 1.0),
                    100.0 * in_joins as f64 / requests as f64,
                    quant(&mut lens, 0.5) as f64 / 1024.0,
                    quant(&mut lens, 0.95) as f64 / 1024.0,
                    quant(&mut lens, 1.0) as f64 / 1024.0,
                    quant(&mut counts, 0.5),
                    quant(&mut counts, 0.95),
                    quant(&mut counts, 1.0),
                );
            }
        }
        // The default limits, and none (every request alone, same batches
        // and order) for the replay's comparison.
        for (name, limits) in [("VICTORY_MERGE_PLAN", Limits { gap: GAP, most: MOST }), ("VICTORY_MERGE_ALONE", Limits { gap: 0, most: 0 })] {
            let Ok(out) = std::env::var(name) else {
                continue;
            };
            let mut w = std::io::BufWriter::new(std::fs::File::create(out).unwrap());
            for (k, file, offset, len, n) in plan_all(limits) {
                writeln!(w, "{}\t{offset}\t{len}\t{k}\t{n}", names.get(&file).map_or("?", String::as_str)).unwrap();
            }
        }
    }

    #[test]
    fn every_request_of_a_join_lies_inside_it() {
        // A pseudo-random batch over three files; every member's range must
        // lie in its join, each request at most once, joins within the bound.
        let mut seed = 0x1234_5678_u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let pieces: Vec<Option<Piece>> = (0..4000)
            .map(|_| {
                let r = next();
                (r % 7 != 0).then(|| Piece { file: (r % 3) as usize, offset: next() % (64 << 20), size: (next() % (200 << 10)) as u32 + 1 })
            })
            .collect();
        let joins = plan(&pieces, L);
        let mut seen = vec![false; pieces.len()];
        for join in &joins {
            assert!(join.members.len() > 1 && join.len <= L.most);
            assert!(join.members.windows(2).all(|w| w[0] < w[1]));
            for &m in &join.members {
                let piece = pieces[m].unwrap();
                assert!(!seen[m]);
                seen[m] = true;
                assert_eq!(piece.file, join.file);
                assert!(piece.offset >= join.offset && piece.offset + u64::from(piece.size) <= join.offset + join.len);
            }
        }
    }
}
