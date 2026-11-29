//! Read-ahead (`VICTORY_DSTORAGE_READ_AHEAD=<n>`, 1 to 64 threads; unset or
//! `0`: off): the reads of a batch the title submits are in flight at once,
//! as on the console, whose storage keeps the drive's queue full; not one at
//! a time per worker.
//!
//! Why (re_notes/streamlag.md): the workers read their request's source
//! with a blocking read, so at most as many reads are in flight as there
//! are workers (six in the installed settings). Where the drive answers a
//! read in about 150 ms (runs st-fill and combined2, 2026-11-27/28) six
//! workers serve about 40 requests a second, against the 2,000 to 3,000 the
//! title asks for at a cut; its next batches wait for the last, and the
//! shot is shown without what they were to bring.
//!
//! How: at the title's submit each request read from a file is queued here
//! (holding a reference on its file object) and threads of our own read its
//! source range through handles of their own, through the system's file
//! cache, into a buffer they throw away. The worker that runs the request
//! later finds the bytes in the cache. Nothing the title sees changes: the
//! workers still read and decode every request as before, and a range read
//! here that the cache lets go of before its worker comes is read again.
//! Requests read from memory and the unbuffered way of reading
//! (`VICTORY_DSTORAGE_IO=direct`) are left out. At most [`QUEUED_MOST`]
//! bytes wait; more is dropped (counted on the lag line).
//!
//! In diagnostics builds `VICTORY_AB` naming `VICTORY_DSTORAGE_READ_AHEAD`
//! turns it on and off by phases (the threads stay; off, nothing is queued
//! and what is queued is skipped).

use super::*;
use std::sync::Condvar;

/// Bytes waiting to be read ahead, at most.
const QUEUED_MOST: u64 = 512 << 20;
/// A read of at most this, then the next piece.
const PIECE: usize = 1 << 20;

/// Threads asked for (0: off), read once.
pub(super) fn threads() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| parse(std::env::var("VICTORY_DSTORAGE_READ_AHEAD").ok().as_deref()))
}

fn parse(text: Option<&str>) -> usize {
    text.and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0).min(64)
}

/// Whether reads are queued now.
pub(crate) fn on_now() -> bool {
    if threads() == 0 || Io::chosen() == Io::Direct {
        return false;
    }
    #[cfg(feature = "diagnostics")]
    if let Some(on) = victory_gpu::switched("VICTORY_DSTORAGE_READ_AHEAD") {
        return on;
    }
    true
}

/// A range to read, with a reference on its file object.
struct Item {
    file: *mut Instance<File>,
    offset: u64,
    len: u32,
}

// SAFETY: the file object is counted (we hold a reference) and its handles
// may be used from any thread.
unsafe impl Send for Item {}

impl Drop for Item {
    fn drop(&mut self) {
        release(self.file);
    }
}

struct Queue {
    items: Mutex<(VecDeque<Item>, u64)>,
    more: Condvar,
}

fn queue() -> &'static Queue {
    static Q: OnceLock<Queue> = OnceLock::new();
    static STARTED: std::sync::Once = std::sync::Once::new();
    let q = Q.get_or_init(|| Queue { items: Mutex::new((VecDeque::new(), 0)), more: Condvar::new() });
    STARTED.call_once(|| {
        let started = (0..threads())
            .filter(|&k| std::thread::Builder::new().name(format!("dstorage ahead {k}")).spawn(move || serve(k)).is_ok())
            .count();
        tracing::info!(started, "dstorage: read-ahead threads (VICTORY_DSTORAGE_READ_AHEAD)");
    });
    q
}

/// The ranges `(file object, offset, bytes)` of a batch the title submitted.
/// Called with the scheduler's lock held: takes only the queue's own lock.
pub(super) fn offer(ranges: &[(usize, u64, u32)]) {
    if ranges.is_empty() || !on_now() {
        return;
    }
    let q = queue();
    let (mut queued, mut dropped) = (0, 0);
    {
        let mut items = q.items.lock().unwrap_or_else(|e| e.into_inner());
        for &(file, offset, len) in ranges {
            if file == 0 || len == 0 || items.1 + u64::from(len) > QUEUED_MOST {
                dropped += 1;
                continue;
            }
            let file = file as *mut Instance<File>;
            add_ref_instance(file.cast_const());
            items.1 += u64::from(len);
            items.0.push_back(Item { file, offset, len });
            queued += 1;
        }
    }
    if queued > 0 {
        q.more.notify_all();
    }
    if super::lag::on() {
        super::lag::ahead_queued(queued, dropped);
    }
}

fn serve(k: usize) {
    let q = queue();
    let mut buffer = vec![0u8; PIECE];
    loop {
        let item = {
            let mut items = q.items.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(item) = items.0.pop_front() {
                    items.1 -= u64::from(item.len);
                    break item;
                }
                items = q.more.wait(items).unwrap_or_else(|e| e.into_inner());
            }
        };
        if !on_now() {
            continue; // dropped: releases its file
        }
        let started = std::time::Instant::now();
        // SAFETY: we hold a reference on the file object.
        let files = &unsafe { &*item.file }.state.files;
        let mut done = 0usize;
        let len = item.len as usize;
        while done < len {
            let n = (len - done).min(PIECE);
            match files.read_ahead(k, &mut buffer[..n], item.offset + done as u64) {
                Ok(0) | Err(_) => break,
                Ok(got) => done += got,
            }
        }
        if super::lag::on() {
            super::lag::ahead_done(done as u64, started.elapsed());
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_switch_is_a_thread_count() {
        use super::parse;
        assert_eq!(parse(None), 0);
        assert_eq!(parse(Some("0")), 0);
        assert_eq!(parse(Some(" 32 ")), 32);
        assert_eq!(parse(Some("1000")), 64);
        assert_eq!(parse(Some("many")), 0);
    }

    #[test]
    fn ranges_read_ahead_through_handles_of_their_own() {
        use super::super::{Files, Io};
        let dir = std::env::temp_dir().join(format!("victory-ahead-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pack.bin");
        let bytes: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        let files = Files::open_for_test_ahead(path.to_str().unwrap(), Io::Handles, 2);
        let mut out = vec![0u8; 1000];
        assert_eq!(files.read_ahead(0, &mut out, 12_345).unwrap(), 1000);
        assert_eq!(&out[..], &bytes[12_345..13_345]);
        // Past the handles there are: wraps, still its own handles.
        let n = files.ahead.len();
        assert_eq!(files.read_ahead(n + 1, &mut out[..10], 0).unwrap(), 10);
        assert_eq!(&out[..10], &bytes[..10]);
        drop(files);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
