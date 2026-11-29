//! The processor's work for one indirect execution of the title's
//! (`crate::draw::State::execute_indirect`): its time by stage
//! (`VICTORY_INDIRECT_COSTS=1`), and an execution that repeats the one before
//! it with nothing between them, which needs no bind of its own
//! (`VICTORY_INDIRECT_REPEAT=1`).
//!
//! **The stages.** A call goes through: the checks (the host pipeline, the
//! argument and count buffers' host copies, the host command signature); the
//! clamp (the arguments' refresh, and a place in the open batch, a window, or
//! a clamp pass of its own); the bind (`State::prepare`, `prepare_for` or
//! `bind`: heaps, root signature, pipeline, every stage's tables, root views
//! and constants, vertex and index buffers, the targets' states); the host's
//! `ExecuteIndirect`; what follows (`State::drew`, the mesh scissor). Each is
//! timed by the processor's cycle counter at its seams and summed per thread;
//! the sums of calls of 50 microseconds or more (the timeline's "a long list
//! call") are kept apart, so that the line says which stage those are made
//! of. Two reads of the counter a stage (some 15 ns each on this PC's
//! processor, `crate::tablecosts`): the sums are a little high.
//!
//! **The repeat.** The title draws its meshes one record a call, each from
//! the next place of one argument buffer, often with no other call between
//! two of them (how often is what the counts say). On the console such a
//! call is a few words in the list; here each went through the whole bind
//! again, which with no call between two executions finds what the one
//! before found: no list call changed the pipeline, the root arguments, the
//! heaps, the targets or a resource's state between them, and what the bind
//! reads besides (the title's descriptor heaps, its constant memory) must
//! stay as it is until the list has run, at both executions alike (the thin
//! recorder's terms, `crate::list::thin`). So the second execution is
//! recorded with the host list's state as the first left it.
//!
//! Only where nothing of ours is per execution: draws and mesh dispatches
//! (not dispatches) whose shaders store to no buffer and read no title
//! memory by address (what a shader writes is noted for its write-back per
//! bind), not the structure builder's, no light probe or ambient stand-in,
//! and only when this call recorded no clamp pass (a pass binds a compute
//! pipeline of ours, and the bind after it sets the title's again). Adjacency
//! is known only to the thin recorder, which runs a list's calls in order
//! (`crate::list::thin::follows_indirect`); without it (`VICTORY_THIN` off)
//! nothing repeats.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The stages of an indirect execution, in order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum Stage {
    /// The host pipeline and the kind; the arguments' and count's host
    /// copies; the host command signature.
    Checks,
    /// The arguments' refresh and their clamp: a place in the open batch, a
    /// window, or a pass of its own.
    Clamp,
    /// The bind: heaps, root signature, pipeline, tables, root views and
    /// constants, vertex and index buffers, targets.
    Bind,
    /// The host's `ExecuteIndirect` (two for a dispatch split in x).
    Execute,
    /// What follows: `State::drew`, the mesh scissor, the counts.
    After,
}

const STAGES: usize = 5;
const STAGE_NAMES: [&str; STAGES] = ["checks", "clamp", "bind", "the host's ExecuteIndirect", "after"];

/// What is counted of the calls.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum Count {
    /// Calls that reached the clamp (a host pipeline of the kind, buffers found).
    Calls,
    /// Calls of 50 microseconds or more, all stages.
    Long,
    /// Calls the thin recorder ran right after another indirect execution
    /// of the same list.
    Adjacent,
    /// Executions recorded without a bind of their own (the repeat).
    Repeated,
    /// Adjacent, the repeat on, the same pipeline: refused because its
    /// shaders store, read memory by address, or are otherwise per bind.
    RefusedPipeline,
    /// Adjacent, the repeat on: refused because this call recorded a clamp
    /// pass (or the host list's pipeline is not the title's).
    RefusedPass,
    /// Adjacent, the repeat on: refused because the execution before was of
    /// another pipeline, kind or host list, or did not run.
    RefusedOther,
    /// A clamp pass of a batch opened by this call.
    BatchOpened,
    /// A place in an open batch.
    BatchPlaced,
    /// A record found in a window clamped before.
    WindowHit,
    /// A clamp pass of its own (a window, a split dispatch, a count buffer).
    Bounded,
    /// Calls that reached the clamp and did not run (bind or clamp failed).
    Dropped,
}

const COUNTS: usize = 12;
const COUNT_NAMES: [&str; COUNTS] = [
    "calls",
    "of 50 us or more",
    "right after another",
    "repeated without a bind",
    "not repeated: the pipeline is per bind",
    "not repeated: a clamp pass",
    "not repeated: another pipeline or list before",
    "batch passes opened",
    "places in a batch",
    "window hits",
    "clamp passes of their own",
    "dropped",
];

/// The shortest call kept apart as long (microseconds): the timeline's.
const LONG_US: u64 = 50;

/// Whether the stages are timed and the calls counted.
pub(crate) fn costs() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_INDIRECT_COSTS"))
}

/// Whether an execution right after another of the same pipeline is
/// recorded without a bind (off unless set; with `VICTORY_AB` on and off
/// while the title runs: read at every call).
pub(crate) fn repeat() -> bool {
    crate::opted!("VICTORY_INDIRECT_REPEAT")
}

/// What identifies an execution for the repeat: the host list, the title
/// pipeline, the host pipeline object, the kind.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Key {
    pub(crate) list: usize,
    pub(crate) pipeline: usize,
    pub(crate) pso: usize,
    pub(crate) kind: u32,
}

/// Why an execution was or was not recorded without a bind.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Repeat {
    /// The switch is off, or the call is not right after another
    /// (nothing counted).
    No,
    /// Without a bind.
    Yes,
    /// Not: the pipeline's bind does something per execution.
    Pipeline,
    /// Not: this call recorded a clamp pass, or the host list's pipeline or
    /// root signature is not this one's.
    Pass,
    /// Not: the execution before was of another key or did not run.
    Other,
}

/// Whether the execution `now` may be recorded with the host list's state as
/// the execution before (`last`, if that one ran) left it. `adjacent`: no
/// other list call between them; `plain`: nothing of the pipeline's bind is
/// per execution; `kept`: the host list's pipeline and root signature are
/// still this pipeline's after the clamp (no pass of ours since).
pub(crate) fn decide(on: bool, adjacent: bool, last: Option<Key>, now: Key, plain: bool, kept: bool) -> Repeat {
    if !on || !adjacent {
        return Repeat::No;
    }
    if last != Some(now) {
        return Repeat::Other;
    }
    if !plain {
        return Repeat::Pipeline;
    }
    if !kept {
        return Repeat::Pass;
    }
    Repeat::Yes
}

impl Repeat {
    fn count(self) -> Option<Count> {
        match self {
            Repeat::No => None,
            Repeat::Yes => Some(Count::Repeated),
            Repeat::Pipeline => Some(Count::RefusedPipeline),
            Repeat::Pass => Some(Count::RefusedPass),
            Repeat::Other => Some(Count::RefusedOther),
        }
    }
}

/// A thread's sums: cycles by stage of all calls, of the long ones, counts.
#[derive(Clone, Copy)]
struct Sums {
    all: [u64; STAGES],
    long: [u64; STAGES],
    counts: [u64; COUNTS],
    calls: u32,
}

impl Sums {
    const ZERO: Sums = Sums { all: [0; STAGES], long: [0; STAGES], counts: [0; COUNTS], calls: 0 };

    /// One call's stages (`spent`, cycles) and counts added; long if the
    /// call took `long` cycles or more.
    fn add(&mut self, spent: &[u64; STAGES], counts: &[u64; COUNTS], long: u64) {
        let total: u64 = spent.iter().sum();
        let is_long = total >= long;
        for (k, &c) in spent.iter().enumerate() {
            self.all[k] += c;
            if is_long {
                self.long[k] += c;
            }
        }
        for (k, &n) in counts.iter().enumerate() {
            self.counts[k] += n;
        }
        if is_long {
            self.counts[Count::Long as usize] += 1;
        }
        self.calls += 1;
    }
}

static TOTAL_ALL: [AtomicU64; STAGES] = [const { AtomicU64::new(0) }; STAGES];
static TOTAL_LONG: [AtomicU64; STAGES] = [const { AtomicU64::new(0) }; STAGES];
static TOTAL_COUNTS: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

thread_local! {
    static OWN: std::cell::Cell<Sums> = const { std::cell::Cell::new(Sums::ZERO) };
}

/// A thread's sums go to the totals every this many calls.
const GIVE_EVERY: u32 = 256;

fn give(sums: &Sums) {
    for (t, s) in TOTAL_ALL.iter().zip(&sums.all) {
        t.fetch_add(*s, Relaxed);
    }
    for (t, s) in TOTAL_LONG.iter().zip(&sums.long) {
        t.fetch_add(*s, Relaxed);
    }
    for (t, s) in TOTAL_COUNTS.iter().zip(&sums.counts) {
        t.fetch_add(*s, Relaxed);
    }
}

fn cycles() -> u64 {
    // SAFETY: every x86-64 processor has both.
    unsafe {
        core::arch::x86_64::_mm_lfence();
        core::arch::x86_64::_rdtsc()
    }
}

/// Cycles a nanosecond, measured once.
fn per_ns() -> f64 {
    static RATE: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *RATE.get_or_init(|| {
        let (began, first) = (std::time::Instant::now(), cycles());
        while began.elapsed() < std::time::Duration::from_millis(20) {
            std::hint::spin_loop();
        }
        (cycles() - first) as f64 / began.elapsed().as_nanos() as f64
    })
}

/// One call's clock: [`Clock::lap`] at the end of each stage. Nothing is
/// read or counted while [`costs`] is off. The call's sums go to the
/// thread's when it is dropped.
pub(crate) struct Clock {
    last: u64,
    spent: [u64; STAGES],
    counts: [u64; COUNTS],
    /// Whether the call reached the clamp (counted only then).
    counted: bool,
    /// Whether it ran (else counted as dropped).
    ran: bool,
}

impl Clock {
    pub(crate) fn start() -> Clock {
        Clock { last: if costs() { cycles() } else { 0 }, spent: [0; STAGES], counts: [0; COUNTS], counted: false, ran: false }
    }

    /// The stage `stage` ends here.
    #[inline]
    pub(crate) fn lap(&mut self, stage: Stage) {
        if self.last != 0 {
            let now = cycles();
            self.spent[stage as usize] += now.wrapping_sub(self.last);
            self.last = now;
        }
    }

    /// The call reached the clamp: it is one of the calls counted.
    pub(crate) fn reached(&mut self) {
        self.counted = true;
        self.count(Count::Calls);
    }

    /// The call ran.
    pub(crate) fn ran(&mut self) {
        self.ran = true;
    }

    pub(crate) fn count(&mut self, what: Count) {
        self.counts[what as usize] += 1;
    }

    /// What the repeat decided, counted.
    pub(crate) fn decided(&mut self, repeat: Repeat, adjacent: bool) {
        if adjacent {
            self.count(Count::Adjacent);
        }
        if let Some(c) = repeat.count() {
            self.count(c);
        }
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        if self.last == 0 || !self.counted {
            return;
        }
        if !self.ran {
            self.counts[Count::Dropped as usize] += 1;
        }
        let long = (LONG_US as f64 * 1000.0 * per_ns()) as u64;
        OWN.with(|own| {
            let mut sums = own.get();
            sums.add(&self.spent, &self.counts, long);
            if sums.calls >= GIVE_EVERY {
                give(&sums);
                sums = Sums::ZERO;
            }
            own.set(sums);
        });
    }
}

/// The totals since the last call: milliseconds by stage of all calls and of
/// the long ones, and the counts.
fn take() -> ([f64; STAGES], [f64; STAGES], [u64; COUNTS]) {
    let rate = per_ns();
    let ms = |t: &[AtomicU64; STAGES]| t.each_ref().map(|s| s.swap(0, Relaxed) as f64 / rate / 1e6);
    (ms(&TOTAL_ALL), ms(&TOTAL_LONG), TOTAL_COUNTS.each_ref().map(|c| c.swap(0, Relaxed)))
}

/// The line's text for totals over `frames`.
fn text(all: &[f64; STAGES], long: &[f64; STAGES], counts: &[u64; COUNTS], frames: f64) -> String {
    use std::fmt::Write;
    let calls = counts[Count::Calls as usize].max(1) as f64;
    let longs = counts[Count::Long as usize].max(1) as f64;
    let mut out = String::new();
    let sum: f64 = all.iter().sum();
    let _ = write!(out, "all calls {:.2} ms ({:.0} calls, {:.1} us each):", sum / frames, calls / frames, sum * 1000.0 / calls);
    for (name, ms) in STAGE_NAMES.iter().zip(all) {
        let _ = write!(out, " {name} {:.2}", ms / frames);
    }
    let sum: f64 = long.iter().sum();
    let _ = write!(
        out,
        "; of them of 50 us or more {:.2} ms ({:.0} calls, {:.1} us each):",
        sum / frames,
        counts[Count::Long as usize] as f64 / frames,
        sum * 1000.0 / longs
    );
    for (name, ms) in STAGE_NAMES.iter().zip(long) {
        let _ = write!(out, " {name} {:.2}", ms / frames);
    }
    let _ = write!(out, "; counts:");
    for (k, (name, &n)) in COUNT_NAMES.iter().zip(counts).enumerate() {
        if k == Count::Calls as usize || k == Count::Long as usize {
            continue;
        }
        let _ = write!(out, " {name} {:.1}", n as f64 / frames);
        if k + 1 < COUNTS {
            out.push(',');
        }
    }
    out
}

/// With the frame line.
pub(crate) fn line(frames: f64) {
    if !costs() {
        return;
    }
    let (all, long, counts) = take();
    if counts[Count::Calls as usize] == 0 {
        return;
    }
    tracing::info!(
        "indirect executions per frame, list threads together (VICTORY_INDIRECT_COSTS=1; VICTORY_INDIRECT_REPEAT now {}): {}",
        if repeat() { "on" } else { "off" },
        text(&all, &long, &counts, frames.max(1.0))
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(pipeline: usize) -> Key {
        Key { list: 1, pipeline, pso: 7, kind: 10 }
    }

    #[test]
    fn an_execution_repeats_only_right_after_the_same_one_with_a_plain_pipeline_and_no_pass() {
        let now = key(5);
        // Off, or not right after another: nothing decided, nothing counted.
        assert_eq!(decide(false, true, Some(now), now, true, true), Repeat::No);
        assert_eq!(decide(true, false, Some(now), now, true, true), Repeat::No);
        assert_eq!(Repeat::No.count(), None);
        // Right after the same one.
        assert_eq!(decide(true, true, Some(now), now, true, true), Repeat::Yes);
        // Another pipeline, another host pipeline object, list or kind, or
        // none that ran before.
        assert_eq!(decide(true, true, Some(key(6)), now, true, true), Repeat::Other);
        assert_eq!(decide(true, true, Some(Key { pso: 8, ..now }), now, true, true), Repeat::Other);
        assert_eq!(decide(true, true, Some(Key { list: 2, ..now }), now, true, true), Repeat::Other);
        assert_eq!(decide(true, true, Some(Key { kind: 1, ..now }), now, true, true), Repeat::Other);
        assert_eq!(decide(true, true, None, now, true, true), Repeat::Other);
        // A pipeline whose bind is per execution; a clamp pass in this call.
        assert_eq!(decide(true, true, Some(now), now, false, true), Repeat::Pipeline);
        assert_eq!(decide(true, true, Some(now), now, true, false), Repeat::Pass);
        assert_eq!(Repeat::Yes.count(), Some(Count::Repeated));
        assert_eq!(Repeat::Pass.count(), Some(Count::RefusedPass));
    }

    #[test]
    fn a_call_counts_its_stages_and_the_long_ones_apart() {
        let mut s = Sums::ZERO;
        let mut counts = [0; COUNTS];
        counts[Count::Calls as usize] = 1;
        // Short: 10 + 20 + 30 cycles, long from 100.
        s.add(&[10, 20, 30, 0, 0], &counts, 100);
        // Long: 5 + 5 + 90 + 10.
        s.add(&[5, 5, 90, 10, 0], &counts, 100);
        assert_eq!(s.all, [15, 25, 120, 10, 0]);
        assert_eq!(s.long, [5, 5, 90, 10, 0]);
        assert_eq!(s.counts[Count::Calls as usize], 2);
        assert_eq!(s.counts[Count::Long as usize], 1);
        assert_eq!(s.calls, 2);
    }

    #[test]
    fn the_line_says_milliseconds_a_frame_and_microseconds_a_call() {
        let mut counts = [0; COUNTS];
        counts[Count::Calls as usize] = 400;
        counts[Count::Long as usize] = 20;
        counts[Count::Repeated as usize] = 100;
        let t = text(&[1.0, 2.0, 4.0, 1.0, 0.0], &[0.0, 0.5, 1.5, 0.0, 0.0], &counts, 2.0);
        assert!(t.starts_with("all calls 4.00 ms (200 calls, 20.0 us each): checks 0.50 clamp 1.00 bind 2.00"), "{t}");
        assert!(t.contains("of them of 50 us or more 1.00 ms (10 calls, 100.0 us each)"), "{t}");
        assert!(t.contains("repeated without a bind 50.0"), "{t}");
        assert!(!t.ends_with(','), "{t}");
    }

    #[test]
    fn a_clock_that_is_off_reads_nothing() {
        let mut c = Clock { last: 0, spent: [0; STAGES], counts: [0; COUNTS], counted: false, ran: false };
        c.lap(Stage::Bind);
        assert_eq!(c.spent, [0; STAGES]);
    }
}
