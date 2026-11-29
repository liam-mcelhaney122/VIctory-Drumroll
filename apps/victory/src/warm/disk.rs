//! What the drive did while a phase ran (`VICTORY_WARM_TIMING=1`), so that a stall of the drive
//! is not taken for a slow phase: the PC this is used on has one drive for everything, and it
//! was seen to stall by itself under light load (reads of 5 to 442 ms for 15 to 20 s).
//!
//! Once a second, on a thread of its own: 64 KiB read from a file of the cache folder at another
//! place each time, and 4 KiB written to a file of this step's, both past the system's cache
//! (so the drive itself answers) and each timed. A phase's line then holds how many there
//! were, their time in all, the worst one, and how many took 50 ms or more
//! (`disk_reads`, `disk_read_ms`, `disk_read_worst_ms`, `disk_reads_slow`, and the same for
//! writes). On a drive that is well a read takes well under 5 ms.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Bytes read each time, and written: whole sectors, as reads and writes past the cache must be.
const READ: usize = 64 << 10;
const WRITTEN: usize = 4 << 10;
/// A read or write that takes this long is counted as slow.
const SLOW: Duration = Duration::from_millis(50);
/// FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH
const UNCACHED: u32 = 0x2000_0000 | 0x8000_0000;

/// What the reads or the writes of a phase came to.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Tally {
    count: u64,
    us: u64,
    worst_us: u64,
    slow: u64,
    /// Those that failed (the file gone, the drive refusing): not in the times.
    failed: u64,
}

impl Tally {
    fn note(&mut self, took: Option<Duration>) {
        let Some(took) = took else {
            self.failed += 1;
            return;
        };
        let us = took.as_micros() as u64;
        self.count += 1;
        self.us += us;
        self.worst_us = self.worst_us.max(us);
        self.slow += u64::from(took >= SLOW);
    }
}

/// The reads and the writes of a phase, as the words of its timing line.
pub(crate) fn pairs(reads: &Tally, writes: &Tally) -> [(&'static str, u64); 10] {
    [
        ("disk_reads", reads.count),
        ("disk_read_us", reads.us),
        ("disk_read_worst_us", reads.worst_us),
        ("disk_reads_slow", reads.slow),
        ("disk_reads_failed", reads.failed),
        ("disk_writes", writes.count),
        ("disk_write_us", writes.us),
        ("disk_write_worst_us", writes.worst_us),
        ("disk_writes_slow", writes.slow),
        ("disk_writes_failed", writes.failed),
    ]
}

/// Where the `n`th read of a file of `len` bytes starts: a whole number of reads into it,
/// another each time, the same places in every step. `None` for a file too short for one.
fn place(n: u64, len: u64) -> Option<u64> {
    let places = len / READ as u64;
    // (A fixed odd step through the places: no two reads in a row are neighbours.)
    (places > 0).then(|| (n.wrapping_mul(2_654_435_761) % places) * READ as u64)
}

/// A buffer of `len` bytes on a sector boundary, as `(store, start)`.
fn aligned(len: usize) -> (Vec<u8>, usize) {
    let store = vec![0u8; len + 4096];
    let start = store.as_ptr().align_offset(4096);
    (store, start)
}

/// The thread that reads and writes while a phase runs.
pub(crate) struct Probe {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<(Tally, Tally)>>,
}

impl Probe {
    /// Reads from `read_from` and writes to `write_to` (made here, removed at the end) from now
    /// until [`Probe::finish`], once every `every`.
    pub(crate) fn start(read_from: PathBuf, write_to: PathBuf, every: Duration) -> Probe {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::Builder::new()
            .name("victory-warm-disk".into())
            .spawn(move || watch(&read_from, &write_to, every, &stopped))
            .ok();
        Probe { stop, thread }
    }

    /// Ends the thread; what it saw, as the words of the phase's timing line.
    pub(crate) fn finish(mut self) -> [(&'static str, u64); 10] {
        self.stop.store(true, Ordering::Relaxed);
        let (reads, writes) = self.thread.take().and_then(|t| t.join().ok()).unwrap_or_default();
        pairs(&reads, &writes)
    }
}

impl Drop for Probe {
    /// (A phase that ended with an error: the thread ends and its file goes all the same.)
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn watch(read_from: &std::path::Path, write_to: &std::path::Path, every: Duration, stop: &AtomicBool) -> (Tally, Tally) {
    use std::os::windows::fs::{FileExt, OpenOptionsExt};
    let source = std::fs::OpenOptions::new().read(true).custom_flags(UNCACHED).open(read_from).ok();
    let len = source.as_ref().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
    let target = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .custom_flags(UNCACHED)
        .open(write_to)
        .ok();
    let (mut read_store, read_start) = aligned(READ);
    let (write_store, write_start) = aligned(WRITTEN);
    let (mut reads, mut writes) = (Tally::default(), Tally::default());
    let mut n = 0u64;
    while !stop.load(Ordering::Relaxed) {
        let began = Instant::now();
        let read = source.as_ref().zip(place(n, len)).and_then(|(file, at)| {
            let buffer = &mut read_store[read_start..read_start + READ];
            file.seek_read(buffer, at).ok().filter(|&got| got == READ)
        });
        reads.note(read.map(|_| began.elapsed()));
        let began = Instant::now();
        let written = target.as_ref().and_then(|file| {
            file.seek_write(&write_store[write_start..write_start + WRITTEN], 0).ok().filter(|&put| put == WRITTEN)
        });
        writes.note(written.map(|_| began.elapsed()));
        n += 1;
        // (In steps, so that the end of a phase is not kept waiting.)
        let wake = Instant::now() + every;
        while Instant::now() < wake && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50).min(every));
        }
    }
    drop(target);
    let _ = std::fs::remove_file(write_to);
    (reads, writes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tally_keeps_count_time_worst_and_slow_ones() {
        let mut t = Tally::default();
        t.note(Some(Duration::from_micros(800)));
        t.note(Some(Duration::from_millis(442)));
        t.note(Some(Duration::from_millis(50)));
        t.note(None);
        assert_eq!(t, Tally { count: 3, us: 800 + 442_000 + 50_000, worst_us: 442_000, slow: 2, failed: 1 });
        let words = pairs(&t, &Tally::default());
        assert_eq!(words[0], ("disk_reads", 3));
        assert_eq!(words[2], ("disk_read_worst_us", 442_000));
        assert_eq!(words[3], ("disk_reads_slow", 2));
        assert_eq!(words[4], ("disk_reads_failed", 1));
        assert_eq!(words[5], ("disk_writes", 0));
    }

    #[test]
    fn reads_start_on_whole_reads_inside_the_file() {
        let len = 199 << 20;
        let mut seen = std::collections::HashSet::new();
        for n in 0..500 {
            let at = place(n, len).unwrap();
            assert!(at % READ as u64 == 0 && at + READ as u64 <= len, "{at}");
            seen.insert(at);
        }
        assert!(seen.len() > 400, "the reads keep to {} places", seen.len());
        assert_eq!(place(7, READ as u64 - 1), None);
        assert_eq!(place(7, READ as u64), Some(0));
        assert_eq!(place(0, 0), None);
    }

    #[test]
    fn a_buffer_starts_on_a_sector() {
        let (store, start) = aligned(WRITTEN);
        assert_eq!(store[start..].as_ptr() as usize % 4096, 0);
        assert!(start + WRITTEN <= store.len());
    }

    /// A phase's worth of looking at a real file: reads and writes are counted, and the file
    /// written to is gone afterwards. (Where the folder's file system takes no reads past the
    /// cache they are counted as failed, and nothing is said of the drive.)
    #[test]
    fn a_probe_reads_and_writes_until_it_is_finished() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("book.bin"), dir.path().join("probe.tmp"));
        std::fs::write(&from, vec![7u8; 4 * READ]).unwrap();
        let probe = Probe::start(from, to.clone(), Duration::from_millis(5));
        std::thread::sleep(Duration::from_millis(120));
        let words = probe.finish();
        assert!(words[0].1 + words[4].1 >= 2, "{words:?}");
        assert!(words[5].1 + words[9].1 >= 2, "{words:?}");
        assert!(!to.exists());
        // A file that is not there: every read fails, the writes go on.
        let probe = Probe::start(dir.path().join("nowhere"), to.clone(), Duration::from_millis(5));
        std::thread::sleep(Duration::from_millis(60));
        let words = probe.finish();
        assert_eq!((words[0].1, words[1].1), (0, 0));
        assert!(words[4].1 >= 1);
    }
}
