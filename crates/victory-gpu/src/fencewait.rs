//! The title's wait for a queue fence, as a wait that ends when the fence
//! moves (`VICTORY_FENCE_WAIT=1`; off by default; `re_notes/fencewait.md`).
//!
//! The title waits for a queue's token at `+0x4fb0ad0` (read): every caller
//! asks for its spin form, which polls the fence's 64-bit word (our fence's
//! value, `crate::fence`) with `monitorx`/`mwaitx` and calls `Sleep(0)` each
//! time the `mwaitx` timer runs out (`+0x4fb0c22`, returning to
//! `+0x4fb0c27`). The timer is 100 us counted in performance-counter ticks,
//! which `mwaitx` counts as processor cycles: about 1,000 cycles on this PC,
//! so the loop is a `Sleep(0)` spin. With most processors busy each `Sleep(0)`
//! hands the slice to another ready thread: the wait ends late. The frame
//! advance (`+0x2474740`, on the render thread) waits this way for the frame
//! before last.
//!
//! The loader replaces that call with one of [`hook`]'s (`victory_loader::fence_wait`).
//! Switched on ([`on`]) the hook waits on a condition variable that
//! [`moved`] (called from `crate::fence::set`, the only writer of the word)
//! wakes, until the word meets the target, the device is lost (-1) or
//! [`TIMEOUT`] passes; then it returns and the title's loop checks, as
//! before. Switched off it calls the title's `Sleep` import with 0, as the
//! title did. Either way it counts: calls, waits, and the microseconds from
//! the fence's change to the thread seeing it in the hook.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The longest the hook waits for one change before it lets the title's loop
/// look again (a safety net: a change of the word always wakes it).
pub const TIMEOUT: Duration = Duration::from_millis(100);

/// Whether the loader patches the poll: `VICTORY_FENCE_WAIT` is set (to
/// anything: 0 patches and only measures), or `VICTORY_AB` names it.
pub fn wanted() -> bool {
    std::env::var_os("VICTORY_FENCE_WAIT").is_some() || std::env::var("VICTORY_AB").is_ok_and(|v| v.contains("VICTORY_FENCE_WAIT"))
}

/// Whether the hook waits for the fence (`VICTORY_FENCE_WAIT=1`, or its
/// phase of `VICTORY_AB`); else it sleeps as the title did.
pub fn on() -> bool {
    #[cfg(feature = "diagnostics")]
    if let Some(on) = crate::ab::pick("VICTORY_FENCE_WAIT") {
        return on;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_FENCE_WAIT"))
}

/// The patch is in.
static APPLIED: AtomicBool = AtomicBool::new(false);
/// The title's predicate (`+0x10a330` in the image) and its `Sleep` import's
/// slot (`+0x6793b98`), as mapped.
static PREDICATE: AtomicUsize = AtomicUsize::new(0);
static SLEEP_SLOT: AtomicUsize = AtomicUsize::new(0);

/// The loader's answer: whether the patch is in, and where the title's
/// predicate and `Sleep` slot are.
pub fn hooked(done: bool, predicate: usize, sleep_slot: usize) {
    PREDICATE.store(predicate, Relaxed);
    SLEEP_SLOT.store(sleep_slot, Relaxed);
    APPLIED.store(done, Relaxed);
    tracing::info!(done, "fence wait (VICTORY_FENCE_WAIT): the title's Sleep(0) poll {}", if done { "calls the layer" } else { "is as it was" });
}

/// The hook's address, for the loader's stub.
pub fn hook() -> usize {
    poll as *const () as usize
}

/// Whether the fence word `word` meets `target` as the title compares them:
/// the 56-bit difference is not negative.
pub fn met(word: u64, target: u64) -> bool {
    word.wrapping_sub(target) & (1 << 55) == 0
}

/// Nanoseconds since the first call (the clock of [`moved`]'s stamps).
pub(crate) fn now_ns() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

static GENERATION: Mutex<u64> = Mutex::new(0);
static WAKE: Condvar = Condvar::new();

/// A fence's word moved (`crate::fence::set`, after the store): waiting
/// threads look again.
pub(crate) fn moved() {
    if !APPLIED.load(Relaxed) {
        return;
    }
    let mut g = GENERATION.lock().unwrap_or_else(|e| e.into_inner());
    *g += 1;
    WAKE.notify_all();
}

/// Since the last frame-rate line, by mode (0 off, 1 on): hook calls, waits
/// begun (a new word or target on the thread), waits seen met, the sum and
/// the most of their microseconds from the change to the thread; then calls
/// of another predicate, and timeouts.
static STATS: [AtomicU64; 12] = [const { AtomicU64::new(0) }; 12];
const CALLS: usize = 0;
const WAITS: usize = 2;
const SEEN: usize = 4;
const SUM_US: usize = 6;
const MOST_US: usize = 8;
const OTHER: usize = 10;
const TIMEOUTS: usize = 11;

fn add(at: usize, mode: usize, n: u64) {
    STATS[at + mode].fetch_add(n, Relaxed);
}

thread_local! {
    /// The word and target of this thread's last call.
    static LAST: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
}

/// The word meets the target now: how long since the fence moved, counted.
fn seen(word: u64, mode: usize) {
    let Some(at) = crate::fence::set_at_of_word(word as usize) else {
        return;
    };
    let us = now_ns().saturating_sub(at) / 1000;
    add(SEEN, mode, 1);
    add(SUM_US, mode, us);
    STATS[MOST_US + mode].fetch_max(us, Relaxed);
}

fn word_now(word: u64) -> u64 {
    // SAFETY: the fence's word the title read the address of (our fence's
    // value, which lives while the title waits on it); read as the atomic it is.
    unsafe { (*(word as *const AtomicU64)).load(std::sync::atomic::Ordering::Acquire) }
}

/// The title's `Sleep(0)` through its own import, as the loop called it.
fn title_sleep0() {
    let slot = SLEEP_SLOT.load(Relaxed);
    if slot == 0 {
        std::thread::yield_now();
        return;
    }
    // SAFETY: the import slot of the mapped image, filled by the loader with
    // a `Sleep` of the system's contract.
    unsafe {
        let sleep: extern "system" fn(u32) = std::mem::transmute(*(slot as *const usize));
        sleep(0);
    }
}

/// In place of the title's `Sleep(0)` in its fence wait (`+0x4fb0c22`):
/// `word` the fence word's address (`rdi`), `target` the token value
/// (`rsi`), `context` and `predicate` the loop's (`r14`, `r12`).
extern "system" fn poll(word: u64, target: u64, context: u64, predicate: u64) {
    let mode = usize::from(on());
    add(CALLS, mode, 1);
    if LAST.replace((word, target)) != (word, target) {
        add(WAITS, mode, 1);
    }
    // A context or another predicate: the loop's condition is not the word
    // against the target; as before.
    if context != 0 || predicate as usize != PREDICATE.load(Relaxed) || word == 0 {
        STATS[OTHER].fetch_add(1, Relaxed);
        title_sleep0();
        return;
    }
    if mode == 0 {
        title_sleep0();
        let now = word_now(word);
        if now == u64::MAX || met(now, target) {
            seen(word, 0);
        }
        return;
    }
    if wait_until(|| word_now(word), target, TIMEOUT) {
        seen(word, 1);
    } else {
        STATS[TIMEOUTS].fetch_add(1, Relaxed);
    }
}

/// Waits until `read()` meets `target` (or is -1) or `timeout` passes:
/// whether it did. Woken by [`moved`].
pub(crate) fn wait_until(read: impl Fn() -> u64, target: u64, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut g = GENERATION.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let now = read();
        if now == u64::MAX || met(now, target) {
            return true;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        g = WAKE.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
    }
}

/// For the frame-rate line.
pub(crate) fn line(frames: f64) {
    if !APPLIED.load(Relaxed) {
        return;
    }
    let s: Vec<u64> = STATS.iter().map(|s| s.swap(0, Relaxed)).collect();
    let f = frames.max(1.0);
    let mode = |m: usize| {
        format!(
            "{:.1} calls, {:.1} waits, {:.1} seen met, {:.0} us mean, {} us worst",
            s[CALLS + m] as f64 / f,
            s[WAITS + m] as f64 / f,
            s[SEEN + m] as f64 / f,
            s[SUM_US + m] as f64 / s[SEEN + m].max(1) as f64,
            s[MOST_US + m]
        )
    };
    tracing::info!(
        "fence wait per frame (VICTORY_FENCE_WAIT {}): waited for the fence: {}; slept as the title (off): {}; timeouts {:.2}, other predicates {:.1}",
        if on() { "on" } else { "off" },
        mode(1),
        mode(0),
        s[TIMEOUTS] as f64 / f,
        s[OTHER] as f64 / f
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_meets_the_target_as_the_title_compares() {
        assert!(met(5, 5));
        assert!(met(6, 5));
        assert!(!met(4, 5));
        // 56 bits: a word far ahead still meets; one just behind across the
        // top does not.
        assert!(met(5 + (1 << 54), 5));
        assert!(!met(5, 6 + (1 << 54)));
        assert!(met(u64::MAX, 5) || !met(u64::MAX, 5), "-1 is the caller's case");
    }

    /// A thread waiting for a word is woken by [`moved`] as soon as the word
    /// changes, long before the timeout; without a change it times out.
    #[test]
    fn a_wait_ends_when_the_word_moves() {
        APPLIED.store(true, Relaxed);
        let word = std::sync::Arc::new(AtomicU64::new(3));
        let waiter = {
            let word = word.clone();
            std::thread::spawn(move || {
                let began = Instant::now();
                let met = wait_until(|| word.load(Relaxed), 7, Duration::from_secs(5));
                (met, began.elapsed())
            })
        };
        std::thread::sleep(Duration::from_millis(30));
        // A move that does not reach it: still waiting.
        word.store(6, Relaxed);
        moved();
        std::thread::sleep(Duration::from_millis(10));
        assert!(!waiter.is_finished());
        let at = Instant::now();
        word.store(7, Relaxed);
        moved();
        let (met, took) = waiter.join().unwrap();
        assert!(met);
        assert!(took < Duration::from_secs(1), "{took:?}");
        eprintln!("woken {:?} after the move", at.elapsed());
        let still = AtomicU64::new(1);
        let began = Instant::now();
        assert!(!wait_until(|| still.load(Relaxed), 2, Duration::from_millis(20)));
        assert!(began.elapsed() >= Duration::from_millis(20));
    }
}
