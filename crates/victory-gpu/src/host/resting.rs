//! Buffers made resident for host lists, kept when their list is done with
//! them for the next list that asks for one of the same width.
//!
//! A buffer made with `CREATE_NOT_RESIDENT` is made resident and waited for
//! before anything names it ([`super::resident`], [`super::mapped`]): 0.6 ms
//! and 0.17 ms on average on this PC, 60,000 times a run (fast-heavy-stacks:
//! "new memory waited for ... 34000 times, 20945 ms"), much of it on the list
//! threads while they translate: the budget and the batched clamps' buffers
//! of every new host list, and every upload of a texture region. Those
//! buffers are let go when their list has run (a reset, or the list freed),
//! and the next list asks for the same widths again. Here they rest, up to
//! a bound and for a while, and a list that asks takes one instead of
//! making one.
//!
//! A buffer rests only when nothing else holds it (its reference count is
//! one), so no one can still read or write it through an old handle. A
//! buffer in the PC's memory is zeroed when it is taken again, as a new one
//! is; one in the card's own memory is not (the CPU cannot write it): only
//! callers that write it before reading it, as they do with their own from
//! one recording to the next, take such a buffer.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

/// Whether buffers rest for the next list (on by default;
/// `VICTORY_RESIDENT_POOL=0`: every one is made, as before).
pub(crate) fn on() -> bool {
    crate::toggled!("VICTORY_RESIDENT_POOL")
}

/// The most bytes that rest, of each kind (`VICTORY_RESIDENT_POOL_MB`, 32 by
/// default): in the PC's memory, and in the card's.
fn most() -> u64 {
    static MOST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| {
        std::env::var("VICTORY_RESIDENT_POOL_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(32) << 20
    })
}

/// How long a buffer rests before it is freed: as long as an idle host
/// list is kept, whose buffers these mostly are.
const IDLE_MS: u64 = 10_000;

/// What a committed buffer of `width` bytes takes: whole 64 KiB.
pub(crate) fn footprint(width: u64) -> u64 {
    width.max(1).next_multiple_of(1 << 16)
}

/// The width an upload of `size` bytes is made: whole 64 KiB up to 1 MiB,
/// then whole eighths of a power of two (at most an eighth more), so that
/// uploads of nearby sizes find each other's buffers.
pub(crate) fn upload_width(size: u64) -> u64 {
    let size = size.max(1);
    if size <= 1 << 20 {
        return footprint(size);
    }
    let eighth = 1u64 << (63 - size.leading_zeros() - 3);
    size.next_multiple_of(eighth)
}

/// Things resting by width, the newest last, within a bound of bytes
/// ([`footprint`]) and for [`IDLE_MS`] at most.
pub(crate) struct Rest<T> {
    kept: Vec<(T, u64, u64)>,
    bytes: u64,
}

impl<T> Rest<T> {
    pub(crate) const fn new() -> Self {
        Rest { kept: Vec::new(), bytes: 0 }
    }

    /// One of `width`, the one given last.
    pub(crate) fn take(&mut self, width: u64) -> Option<T> {
        let at = self.kept.iter().rposition(|k| k.1 == width)?;
        self.bytes -= footprint(width);
        Some(self.kept.remove(at).0)
    }

    /// Keeps `thing` (`width` bytes) given at `now` (milliseconds) unless
    /// that takes the bytes past `most`: then it comes back.
    pub(crate) fn give(&mut self, thing: T, width: u64, now: u64, most: u64) -> Option<T> {
        if self.bytes + footprint(width) > most {
            return Some(thing);
        }
        self.bytes += footprint(width);
        self.kept.push((thing, width, now));
        None
    }

    /// Those given before `now - idle`, out (the caller frees them outside
    /// its lock).
    pub(crate) fn old(&mut self, now: u64, idle: u64) -> Vec<T> {
        let n = self.kept.iter().take_while(|k| now.saturating_sub(k.2) >= idle).count();
        let gone: Vec<(T, u64, u64)> = self.kept.drain(..n).collect();
        self.bytes -= gone.iter().map(|k| footprint(k.1)).sum::<u64>();
        gone.into_iter().map(|k| k.0).collect()
    }

    /// All of them, out.
    pub(crate) fn all(&mut self) -> Vec<T> {
        self.bytes = 0;
        self.kept.drain(..).map(|k| k.0).collect()
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }
}

/// A buffer at rest: in the PC's memory with its mapping, or in the card's.
struct Buffer(ID3D12Resource, usize);
// SAFETY: D3D12 resources are free-threaded; the mapping is the buffer's
// and nobody else's while it rests.
unsafe impl Send for Buffer {}

/// The kinds: buffers in the PC's memory shared with the card that the CPU
/// maps ([`super::Host::shared_buffer`]), and buffers in the card's own
/// memory shaders write ([`super::Host::uav_buffer`]).
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Shared = 0,
    Card = 1,
}

static RESTING: [Mutex<Rest<Buffer>>; 2] = [const { Mutex::new(Rest::new()) }; 2];

/// Buffers a list is done with that something else still holds (a card
/// step that fills one, a descriptor slot that shows one), the oldest
/// first: each with its width and when it was given. One is taken once
/// nobody else holds it ([`take`]); one that waits past [`IDLE_MS`] is
/// freed. Within [`most`] bytes, as the resting ones.
///
/// Before this such a buffer was let go, and the next list made a new one.
/// With `VICTORY_ROOT_CONSTANTS=1` every list's buffers of root constants
/// were of this kind: 400-620 buffers made a frame, each made resident and
/// waited for (runs next-s-5 and next-s-6: 610,200 and 490,000 waits in a
/// run, 161/165/154 ms a frame against 42/59/52 before).
static WAITING: [Mutex<Vec<(Buffer, u64, u64)>>; 2] = [const { Mutex::new(Vec::new()) }; 2];

/// Out of `waiting` at `now`: one of `width` that nobody else holds any
/// more (`None` for `width` 0), and those that waited past `idle`, for the
/// caller to free outside the lock.
fn waited<T>(waiting: &mut Vec<(T, u64, u64)>, width: u64, now: u64, idle: u64, alone: impl Fn(&T) -> bool) -> (Option<T>, Vec<T>) {
    let n = waiting.iter().take_while(|k| now.saturating_sub(k.2) >= idle).count();
    let gone: Vec<T> = waiting.drain(..n).map(|k| k.0).collect();
    let found = if width == 0 { None } else { waiting.iter().position(|k| k.1 == width && alone(&k.0)) };
    (found.map(|at| waiting.remove(at).0), gone)
}

/// Since the last frame line, per kind: taken (from rest, or one that
/// waited for its other holders), made because none was there, given (to
/// rest or to wait), and let go instead (past the bound).
static COUNTS: [[AtomicU64; 4]; 2] = [const { [const { AtomicU64::new(0) }; 4] }; 2];

/// Whether `object` is held by its caller alone.
fn alone(object: &ID3D12Resource) -> bool {
    let raw = object.as_raw();
    // SAFETY: a live COM object, whose first word is its table of methods;
    // a reference added and given back.
    unsafe {
        let methods = *(raw as *const *const windows::core::IUnknown_Vtbl);
        ((*methods).AddRef)(raw);
        ((*methods).Release)(raw) == 1
    }
}

/// A resting buffer of `kind` and `width`, if one rests (and the pool is on).
fn take(kind: Kind, width: u64) -> Option<Buffer> {
    if !on() {
        return None;
    }
    let (found, old) = {
        let mut rest = RESTING[kind as usize].lock().unwrap_or_else(|e| e.into_inner());
        let old = rest.old(super::now_ms(), IDLE_MS);
        (rest.take(width), old)
    };
    drop(old);
    // None rests: one that waited for its other holders, if they are gone.
    let found = found.or_else(|| {
        let (found, gone) = {
            let mut waiting = WAITING[kind as usize].lock().unwrap_or_else(|e| e.into_inner());
            waited(&mut waiting, width, super::now_ms(), IDLE_MS, |b: &Buffer| alone(&b.0))
        };
        drop(gone);
        found
    });
    COUNTS[kind as usize][if found.is_some() { 0 } else { 1 }].fetch_add(1, Ordering::Relaxed);
    found
}

/// A list is done with `buffer` (`width` bytes of `kind`; `data` its mapping
/// in the PC's memory): it rests, or is let go.
pub(crate) fn give(kind: Kind, buffer: ID3D12Resource, data: usize, width: u64) {
    if !on() {
        COUNTS[kind as usize][3].fetch_add(1, Ordering::Relaxed);
        return;
    }
    if !alone(&buffer) {
        // Held elsewhere still: it waits for that to end, unless it waits
        // already (then this hold goes) or that takes the bytes past the
        // bound (then it is let go, as all such were).
        let now = super::now_ms();
        let (kept, gone) = {
            let mut waiting = WAITING[kind as usize].lock().unwrap_or_else(|e| e.into_inner());
            let (_, gone) = waited(&mut waiting, 0, now, IDLE_MS, |_: &Buffer| false);
            let there = waiting.iter().any(|k| k.0.0.as_raw() == buffer.as_raw());
            let bytes: u64 = waiting.iter().map(|k| footprint(k.1)).sum();
            let kept = there || bytes + footprint(width) <= most();
            let back = if !there && kept {
                waiting.push((Buffer(buffer, data), width, now));
                None
            } else {
                Some(buffer)
            };
            (kept, (gone, back))
        };
        COUNTS[kind as usize][if kept { 2 } else { 3 }].fetch_add(1, Ordering::Relaxed);
        // Freed outside the lock.
        drop(gone);
        return;
    }
    let (back, old) = {
        let mut rest = RESTING[kind as usize].lock().unwrap_or_else(|e| e.into_inner());
        let now = super::now_ms();
        let old = rest.old(now, IDLE_MS);
        (rest.give(Buffer(buffer, data), width, now, most()), old)
    };
    COUNTS[kind as usize][if back.is_none() { 2 } else { 3 }].fetch_add(1, Ordering::Relaxed);
    // Freed outside the lock.
    drop((back, old));
}

/// How many times [`most`] buffers given by [`give_run`] may take: a
/// frame's root constants are 17-18 MB in 64 KiB buffers (run next-s-5),
/// and the lists of two or three frames are reset close together.
const RUN_BOUND: u64 = 4;

/// A list whose submissions have all run is done with `buffer` (`width`
/// bytes of `kind`, `data` its mapping), which only that list's commands
/// read: it rests whoever else still holds it. As the list's scratch
/// memory goes back to its pool (`HostList::release`): nothing reads it any
/// more, and what still names it (a descriptor slot that showed a part of
/// it, the record of a card step that filled it) names it for no further
/// use. [`give`] would let such a buffer wait for those holders, which for
/// a slot is until something else is written there.
pub(crate) fn give_run(kind: Kind, buffer: ID3D12Resource, data: usize, width: u64) {
    if !on() {
        COUNTS[kind as usize][3].fetch_add(1, Ordering::Relaxed);
        return;
    }
    let (back, old) = {
        let mut rest = RESTING[kind as usize].lock().unwrap_or_else(|e| e.into_inner());
        let now = super::now_ms();
        let old = rest.old(now, IDLE_MS);
        (rest.give(Buffer(buffer, data), width, now, RUN_BOUND * most()), old)
    };
    COUNTS[kind as usize][if back.is_none() { 2 } else { 3 }].fetch_add(1, Ordering::Relaxed);
    // Freed outside the lock.
    drop((back, old));
}

/// Memory is short ([`super::relieve`]): every resting buffer goes. The bytes
/// that went.
pub(crate) fn relieve() -> u64 {
    let mut bytes = 0;
    for rest in &RESTING {
        let gone = {
            let mut rest = rest.lock().unwrap_or_else(|e| e.into_inner());
            bytes += rest.bytes();
            rest.all()
        };
        drop(gone);
    }
    for waiting in &WAITING {
        let gone = std::mem::take(&mut *waiting.lock().unwrap_or_else(|e| e.into_inner()));
        bytes += gone.iter().map(|k| footprint(k.1)).sum::<u64>();
        drop(gone);
    }
    bytes
}

/// The bytes resting now, and per kind since the last frame line: taken,
/// made, rested, let go.
#[cfg(test)]
fn counts() -> ([u64; 2], [[u64; 4]; 2]) {
    let bytes = [0, 1].map(|k| RESTING[k].lock().unwrap_or_else(|e| e.into_inner()).bytes());
    (bytes, COUNTS.each_ref().map(|c| c.each_ref().map(|n| n.load(Ordering::Relaxed))))
}

/// With the frame line, over `frames`: per frame, the buffers lists asked
/// for that rested and that were made, and those given to rest; and what
/// rests now. Nothing while lists asked for none.
pub(crate) fn line(frames: f64) {
    let c = COUNTS.each_ref().map(|c| c.each_ref().map(|n| n.swap(0, Ordering::Relaxed) as f64 / frames));
    if c.iter().flatten().all(|&n| n == 0.0) {
        return;
    }
    let bytes = [0, 1].map(|k| RESTING[k].lock().unwrap_or_else(|e| e.into_inner()).bytes() >> 20);
    tracing::info!(
        "resident buffers for lists per frame (VICTORY_RESIDENT_POOL={}): in the PC's memory {:.1} taken from rest, {:.1} made, {:.1} given to rest, {:.1} let go, {} MB resting; in the card's {:.1} taken, {:.1} made, {:.1} given, {:.1} let go, {} MB resting",
        u8::from(on()),
        c[0][0],
        c[0][1],
        c[0][2],
        c[0][3],
        bytes[0],
        c[1][0],
        c[1][1],
        c[1][2],
        c[1][3],
        bytes[1],
    );
}

impl super::Host {
    /// [`super::Host::shared_buffer`] of `width` bytes, or one of that width
    /// a list is done with ([`give`]), zeroed as a new one is.
    pub(crate) fn shared_buffer_rested(&self, width: u64) -> Option<(ID3D12Resource, *mut u8)> {
        if let Some(Buffer(buffer, data)) = take(Kind::Shared, width) {
            // SAFETY: the buffer's own mapping of `width` bytes, which nobody
            // else holds.
            unsafe { std::ptr::write_bytes(data as *mut u8, 0, width as usize) };
            return Some((buffer, data as *mut u8));
        }
        self.shared_buffer(width)
    }

    /// [`super::Host::shared_buffer`] of `width` bytes, or one of that width
    /// a list is done with as that list left it (not zeroed: for a caller
    /// that writes every byte it lets anyone read). Zeroing each 64 KiB
    /// buffer of root constants taken again was a tenth of the list
    /// threads' running time (run next-prof: 10 of 104 samples in
    /// `HostList::constants_room`, 510-590 buffers a frame).
    pub(crate) fn shared_buffer_rested_as_left(&self, width: u64) -> Option<(ID3D12Resource, *mut u8)> {
        if let Some(Buffer(buffer, data)) = take(Kind::Shared, width) {
            return Some((buffer, data as *mut u8));
        }
        self.shared_buffer(width)
    }

    /// [`super::Host::uav_buffer`] of `width` bytes, or one of that width a
    /// list is done with, as that list left it (in the common state; its
    /// bytes as it left them: for callers that write before they read).
    pub(crate) fn uav_buffer_rested(&self, width: u64) -> Option<ID3D12Resource> {
        if let Some(Buffer(buffer, _)) = take(Kind::Card, width) {
            return Some(buffer);
        }
        self.uav_buffer(width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rest_hands_back_by_width_within_its_bound_and_time() {
        let mut rest: Rest<u32> = Rest::new();
        let most = 4 * footprint(1);
        assert_eq!(rest.give(1, 256, 0, most), None);
        assert_eq!(rest.give(2, 1 << 16, 10, most), None);
        assert_eq!(rest.give(3, 256, 20, most), None);
        assert_eq!(rest.give(4, 1 << 17, 30, most), Some(4), "two more 64 KiB do not fit");
        assert_eq!(rest.bytes(), 3 << 16);
        assert_eq!(rest.take(256), Some(3), "the last given first");
        assert_eq!(rest.take(1 << 17), None);
        // Given at 0 and 10: at 10,005 with 10,000 to rest, the first goes.
        assert_eq!(rest.old(10_005, 10_000), vec![1]);
        assert_eq!(rest.bytes(), 1 << 16);
        assert_eq!(rest.take(1 << 16), Some(2));
        assert_eq!(rest.bytes(), 0);
        assert_eq!(rest.give(5, 300, 40, most), None);
        assert_eq!(rest.all(), vec![5]);
        assert_eq!(rest.bytes(), 0);
    }

    #[test]
    fn what_waits_is_taken_once_alone_by_width_and_goes_when_old() {
        // (thing, width, given at); "alone" here: the thing is even.
        let mut waiting: Vec<(u32, u64, u64)> = vec![(1, 256, 0), (2, 1 << 16, 5), (3, 256, 10), (4, 256, 20)];
        let even = |t: &u32| t % 2 == 0;
        // Nothing of a width nobody asked for; nothing old yet.
        assert_eq!(waited(&mut waiting, 0, 30, 10_000, even), (None, vec![]));
        // Of width 256 only 4 is alone; 1 and 3 stay.
        assert_eq!(waited(&mut waiting, 256, 30, 10_000, even), (Some(4), vec![]));
        assert_eq!(waited(&mut waiting, 256, 30, 10_000, even), (None, vec![]));
        // At 10,007 those given at 0 and 5 waited too long, alone or not.
        assert_eq!(waited(&mut waiting, 1 << 16, 10_007, 10_000, even), (None, vec![1, 2]));
        assert_eq!(waiting, vec![(3, 256, 10)]);
    }

    #[test]
    fn upload_widths_hold_the_size_and_waste_at_most_an_eighth() {
        let mut size = 1u64;
        while size < 1 << 31 {
            for s in [size, size + 1, size * 3 / 2, size * 2 - 1] {
                let w = upload_width(s);
                assert!(w >= s, "{s}");
                if s <= 1 << 20 {
                    assert!(w - s < 1 << 16, "{s} -> {w}");
                } else {
                    assert!(w - s <= s / 8, "{s} -> {w}");
                }
                assert_eq!(upload_width(w), w, "a width is its own");
            }
            size *= 2;
        }
    }

    /// A buffer someone else still holds does not rest; one given whole
    /// comes back zeroed in place of a new one, in the common state (a copy
    /// into it and back out runs).
    #[test]
    fn buffers_rest_only_when_alone_and_come_back_zeroed() {
        let Some(host) = super::super::host() else {
            eprintln!("no host device; skipped");
            return;
        };
        if !on() {
            return;
        }
        const WIDTH: u64 = 3 << 16;
        let (buffer, data) = host.shared_buffer(WIDTH).unwrap();
        // SAFETY: its mapping.
        unsafe { std::ptr::write_bytes(data, 0xab, WIDTH as usize) };
        let other = buffer.clone();
        let raw = other.as_raw();
        give(Kind::Shared, buffer, data as usize, WIDTH);
        // Held by `other`: it waits, and is not handed out while held.
        let (new, _) = host.shared_buffer_rested(WIDTH).unwrap();
        assert_ne!(new.as_raw(), raw, "a buffer someone holds is not handed out");
        // Its other holder done with it: the one that waited is taken.
        drop(other);
        let (back, back_data) = host.shared_buffer_rested(WIDTH).unwrap();
        assert_eq!(back.as_raw(), raw, "the rested buffer");
        // SAFETY: its mapping.
        let bytes = unsafe { std::slice::from_raw_parts(back_data, WIDTH as usize) };
        assert!(bytes.iter().all(|&b| b == 0), "zeroed as a new one is");
        // Card buffers likewise (not zeroed: the caller writes them first).
        let card = host.uav_buffer(1 << 16).unwrap();
        let raw = card.as_raw();
        give(Kind::Card, card, 0, 1 << 16);
        assert_eq!(host.uav_buffer_rested(1 << 16).unwrap().as_raw(), raw);
    }

    /// Buffers a second on `threads` threads, each asking for a buffer of
    /// `width` and giving it back as a list would: made and let go each
    /// time, or taken from rest.
    fn buffers_a_second(threads: usize, width: u64, rested: bool, card: bool) -> f64 {
        let host = super::super::host().unwrap();
        let took = std::time::Duration::from_millis(if rested { 500 } else { 1500 });
        let n: u64 = std::thread::scope(|s| {
            let workers: Vec<_> = (0..threads)
                .map(|_| {
                    s.spawn(move || {
                        let mut n = 0u64;
                        let began = std::time::Instant::now();
                        while began.elapsed() < took {
                            if card {
                                let b = if rested { host.uav_buffer_rested(width) } else { host.uav_buffer(width) }.unwrap();
                                if rested {
                                    give(Kind::Card, b, 0, width);
                                }
                            } else {
                                let (b, d) = if rested { host.shared_buffer_rested(width) } else { host.shared_buffer(width) }.unwrap();
                                if rested {
                                    give(Kind::Shared, b, d as usize, width);
                                }
                            }
                            n += 1;
                        }
                        n
                    })
                })
                .collect();
            workers.into_iter().map(|w| w.join().unwrap()).sum()
        });
        n as f64 / took.as_secs_f64()
    }

    /// `cargo test -p victory-gpu --profile diag --features diagnostics --lib
    /// -- resting_bench --ignored --nocapture`
    #[test]
    #[ignore = "a micro-benchmark on the host card: run on its own"]
    fn resting_bench() {
        if super::super::host().is_none() || !on() {
            return;
        }
        for threads in [1, 4] {
            for (card, width) in [(false, 256), (false, 1 << 20), (true, 1 << 16)] {
                let made = buffers_a_second(threads, width, false, card);
                let rested = buffers_a_second(threads, width, true, card);
                eprintln!(
                    "{threads} threads, {} buffers of {width} bytes: made {made:.0}/s ({:.0} us each), rested {rested:.0}/s ({:.1} us each)",
                    if card { "card" } else { "shared" },
                    1e6 * threads as f64 / made,
                    1e6 * threads as f64 / rested
                );
            }
        }
        relieve();
    }
}
