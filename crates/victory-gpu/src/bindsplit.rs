//! The bind of a draw or dispatch split by part (`VICTORY_BIND_SPLIT=1`, off
//! by default; read once), and a stage's descriptor tables taken from the
//! bind before when nothing they depend on changed (`VICTORY_BIND_SAME=1`,
//! off by default; read at every bind, so `VICTORY_AB` can alternate it; its
//! check `VICTORY_BIND_SAME_CHECK=<n>`).
//!
//! **The split.** `crate::draw::State::bind` (and `prepare_for` around it for
//! draws) goes through: the texture pass for textures picked by index
//! (`early_textures`); the heaps; the root signature and the pipeline; per
//! stage the descriptor tables (`State::tables`, split further by
//! `VICTORY_TABLE_COSTS`), title memory by address (`memory_ready`), the
//! user-data words (root constants: tables' offsets and the title's
//! constants), tables' constant buffers as root views, root views, root
//! unordered-access views; then for draws the vertex buffers, the index
//! buffer and the targets' states. Each part is timed by the processor's
//! cycle counter at its seams (one read a seam, without a fence: some 10 ns),
//! summed per thread and per kind of call: an indirect execution, a direct
//! draw, a direct dispatch. Counters say how many host calls each part made
//! and, for the graphics root arguments and the input buffers, how many of
//! them gave the host list the value it had already (under the same root
//! signature, in the same recording: setting a root signature or the heaps
//! leaves the root arguments undefined, so what was given is forgotten then).
//!
//! **The tables taken again.** A stage's tables are a function of: the
//! stage's plan of what it reads; the title's table addresses for the plan's
//! root slots, and the root constants a table picked by index adds; the
//! heaps; the depth target the draw only tests; and the state of the host
//! list (`HostList::epoch`, which moves whenever something a draw's views
//! depend on changes: a texture's state, a twin, a refresh; `writes`, which
//! moves when the list writes title memory or is reset; the card-only
//! count). When all of those are what they were at the end of the same
//! stage's walk in the bind before on this list, the walk finds every table
//! ready and changes nothing (the rule `State::tables` itself keeps for the
//! title's own slots and for tables made afresh, by the same epoch), so its
//! result (each table's byte offset) is taken as it was. Only for stages
//! that store to no buffer, write through no view, read no constant buffer
//! through a table (its bytes are copied per bind) and are no stand-in for
//! the indirect light or its probe; not while tables are bound by holders.
//!
//! The check (`VICTORY_BIND_SAME_CHECK=<n>`, 0 by default): every n-th
//! stage that would be taken again is walked in full as well, and what the
//! walk gave is compared with what would have been taken: the offsets, the
//! tested depth read, and whether the walk moved the list's epoch or its
//! writes (a transition or a refresh the shortcut would have left out). Any
//! difference is a wrong picture; the walk's result is the one used.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether the parts are timed and counted.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_BIND_SPLIT"))
}

/// Whether a stage's tables are taken from the bind before when nothing they
/// depend on changed.
pub(crate) fn same() -> bool {
    crate::opted!("VICTORY_BIND_SAME")
}

/// Every how many stages that would be taken again one is walked as well and
/// compared (0: none).
pub(crate) fn check_every() -> u64 {
    static EVERY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *EVERY.get_or_init(|| std::env::var("VICTORY_BIND_SAME_CHECK").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

/// The parts of a bind, in order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum Part {
    /// The texture pass for textures picked by index, before the bind.
    Early,
    /// The heaps (only when they change).
    Heaps,
    /// The root signature and the pipeline.
    Signature,
    /// A stage's descriptor tables (`State::tables`), or taking them again.
    Tables,
    /// Title memory by address made ready (`memory_ready`).
    Memory,
    /// The user-data words (root constants) or a fixed layout's parameters.
    Words,
    /// Tables' constant buffers as root views, and their table of the rest.
    TableViews,
    /// Root constant-buffer and shader-resource views (and those bound as
    /// one-view tables).
    RootViews,
    /// Root unordered-access views.
    RootUavs,
    /// Vertex buffers (draws).
    Vertex,
    /// The index buffer (indexed draws).
    Index,
    /// The render targets' and the depth target's states (draws), and the
    /// twins of depth targets written.
    Targets,
    /// The heap pass over buffers and textures, once a frame a heap, run by
    /// the first bind that asks for the heap's table of strides
    /// (`State::heap_buffers`; inside the root views otherwise).
    HeapPass,
}

pub(crate) const PARTS: usize = 13;
const PART_NAMES: [&str; PARTS] = [
    "early textures",
    "heaps",
    "signature and pipeline",
    "tables",
    "memory by address",
    "words",
    "tables' constant views",
    "root views",
    "root UAVs",
    "vertex buffers",
    "index buffer",
    "targets",
    "the heap pass",
];

/// The kinds of call a bind is made for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum Kind {
    Indirect,
    Draw,
    Dispatch,
}

const KINDS: usize = 3;
const KIND_NAMES: [&str; KINDS] = ["indirect", "direct draws", "direct dispatches"];

/// What is counted.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum Count {
    /// Binds begun.
    Binds,
    /// Binds that failed (the call does not run).
    Failed,
    /// `SetDescriptorHeaps` calls.
    Heaps,
    /// Root signatures set; and binds that found the host list's the same.
    Signatures,
    SignaturesKept,
    /// Pipelines set; and binds that found the host list's the same.
    Pipelines,
    PipelinesKept,
    /// Stages whose tables were walked or taken again (stages with tables).
    Stages,
    /// Of them, able to be taken again by their kind (see the module).
    Eligible,
    /// Of those, with the same inputs as the same stage's walk in the bind
    /// before, nothing in the list changed since.
    Same,
    /// With the same inputs, but the list's epoch, writes or card-only count
    /// moved since.
    SameMoved,
    /// With other inputs (another plan, another table, another index, a
    /// first bind in the recording).
    Differs,
    /// Taken again (`VICTORY_BIND_SAME` on).
    Taken,
    /// Walked as well for the check, and of them those whose walk differed.
    Checked,
    CheckDiffers,
    /// Checked walks that went through an entry or made a table (a slot
    /// mirrored or a view made readable again: work the shortcut left out,
    /// not by itself a difference of what is bound).
    CheckWork,
    /// Graphics root constants: calls, and of them the values the list had.
    Words,
    WordsSame,
    /// Graphics root views (constant buffer, shader resource, unordered
    /// access, one-view tables): calls, and of them the address it had.
    Views,
    ViewsSame,
    /// Compute root constants and views set (not compared: our own passes
    /// record compute work between dispatches).
    ComputeSets,
    /// Vertex buffer sets, and of them the views the list had.
    Vertex,
    VertexSame,
    /// Index buffer sets, and of them the view the list had.
    Index,
    IndexSame,
    /// The targets' part: how many binds moved the list's epoch in it (a
    /// transition recorded).
    TargetsMoved,
}

pub(crate) const COUNTS: usize = 26;
const COUNT_NAMES: [&str; COUNTS] = [
    "binds",
    "failed",
    "heap sets",
    "root signatures set",
    "kept",
    "pipelines set",
    "kept",
    "stages with tables",
    "able to be taken again",
    "same inputs, nothing changed",
    "same inputs, the list changed",
    "other inputs",
    "taken again",
    "checked",
    "check differences",
    "checked walks with entry work",
    "root constant sets",
    "same values",
    "root view sets",
    "same address",
    "compute root sets",
    "vertex buffer sets",
    "same views",
    "index buffer sets",
    "same view",
    "binds whose targets moved the epoch",
];

/// A thread's sums: cycles by kind and part, counts by kind.
#[derive(Clone, Copy)]
struct Sums {
    spent: [[u64; PARTS]; KINDS],
    counts: [[u64; COUNTS]; KINDS],
    binds: u32,
}

impl Sums {
    const ZERO: Sums = Sums { spent: [[0; PARTS]; KINDS], counts: [[0; COUNTS]; KINDS], binds: 0 };
}

static TOTAL_SPENT: [[AtomicU64; PARTS]; KINDS] = [const { [const { AtomicU64::new(0) }; PARTS] }; KINDS];
static TOTAL_COUNTS: [[AtomicU64; COUNTS]; KINDS] = [const { [const { AtomicU64::new(0) }; COUNTS] }; KINDS];

/// A thread's sums go to the totals every this many binds.
const GIVE_EVERY: u32 = 512;

thread_local! {
    static OWN: std::cell::RefCell<Sums> = const { std::cell::RefCell::new(Sums::ZERO) };
    /// The open bind: its kind, the counter's last reading (0: none open),
    /// how deep (`prepare_for` opens one and `bind` inside it another).
    static OPEN: std::cell::Cell<(Kind, u64, u32)> = const { std::cell::Cell::new((Kind::Draw, 0, 0)) };
    /// Whether the bind is an indirect execution's (`State::execute_indirect`).
    static INDIRECT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Table entries gone through and tables made on this thread (for the
    /// check: whether a walk did work).
    static WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A table entry was gone through (a slot mirrored, a view made readable),
/// or a table made.
#[inline]
pub(crate) fn worked() {
    WORK.set(WORK.get().wrapping_add(1));
}

/// This thread's count of [`worked`].
pub(crate) fn work() -> u64 {
    WORK.get()
}

fn give(sums: &Sums) {
    for (t, s) in TOTAL_SPENT.iter().zip(&sums.spent) {
        for (t, s) in t.iter().zip(s) {
            t.fetch_add(*s, Relaxed);
        }
    }
    for (t, s) in TOTAL_COUNTS.iter().zip(&sums.counts) {
        for (t, s) in t.iter().zip(s) {
            t.fetch_add(*s, Relaxed);
        }
    }
}

#[inline]
fn cycles() -> u64 {
    // SAFETY: every x86-64 processor has it. (No fence: the parts are of
    // microseconds, a few cycles of reordering do not matter.)
    unsafe { core::arch::x86_64::_rdtsc() }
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

/// The binds that follow on this thread are an indirect execution's (until
/// the guard is dropped).
pub(crate) struct Indirect(bool);

pub(crate) fn indirect() -> Indirect {
    Indirect(INDIRECT.replace(true))
}

impl Drop for Indirect {
    fn drop(&mut self) {
        INDIRECT.set(self.0);
    }
}

/// An open bind: [`lap`] ends a part. Nothing is read while [`on`] is off.
/// Nested opens (a draw's `prepare_for`, then `bind`) are one bind.
pub(crate) struct Open(bool);

/// Opens a bind for a dispatch (`compute`) or a draw.
pub(crate) fn open(compute: bool) -> Open {
    if !on() {
        return Open(false);
    }
    let (kind, last, depth) = OPEN.get();
    if depth > 0 {
        OPEN.set((kind, last, depth + 1));
        return Open(true);
    }
    let kind = if INDIRECT.get() {
        Kind::Indirect
    } else if compute {
        Kind::Dispatch
    } else {
        Kind::Draw
    };
    OPEN.set((kind, cycles(), 1));
    count(Count::Binds, 1);
    Open(true)
}

impl Drop for Open {
    fn drop(&mut self) {
        if !self.0 {
            return;
        }
        let (kind, last, depth) = OPEN.get();
        if depth > 1 {
            OPEN.set((kind, last, depth - 1));
            return;
        }
        OPEN.set((kind, 0, 0));
        OWN.with_borrow_mut(|sums| {
            sums.binds += 1;
            if sums.binds >= GIVE_EVERY {
                give(sums);
                *sums = Sums::ZERO;
            }
        });
    }
}

/// The part `part` of the open bind ends here.
#[inline]
pub(crate) fn lap(part: Part) {
    let (kind, last, depth) = OPEN.get();
    if last == 0 {
        return;
    }
    let now = cycles();
    OPEN.set((kind, now, depth));
    OWN.with_borrow_mut(|sums| sums.spent[kind as usize][part as usize] += now.wrapping_sub(last));
}

/// Time since the last lap is no part's (left out of the sums).
#[inline]
pub(crate) fn skip() {
    let (kind, last, depth) = OPEN.get();
    if last != 0 {
        OPEN.set((kind, cycles(), depth));
    }
}

/// `n` of `what` for the open bind (nothing if none is open).
#[inline]
pub(crate) fn count(what: Count, n: u64) {
    let (kind, last, _) = OPEN.get();
    if last == 0 {
        return;
    }
    OWN.with_borrow_mut(|sums| sums.counts[kind as usize][what as usize] += n);
}

/// A cheap hash of words (for "the same values"; FNV-1a over the words).
pub(crate) fn hash_words(words: &[u32]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &w in words {
        h ^= u64::from(w);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // (0 is "nothing given".)
    h | 1
}

/// What the host list was given of the graphics root arguments and the input
/// buffers, for the counts of values given again (`VICTORY_BIND_SPLIT`).
pub(crate) struct Seen {
    /// The recording (`HostList::life`) and the root signature they were
    /// given under.
    life: u64,
    root: usize,
    /// By root parameter: a hash of the constants given, the address of the
    /// view given (0: none).
    words: [u64; 64],
    views: [u64; 64],
    vertex: u64,
    index: u64,
}

impl Default for Seen {
    fn default() -> Self {
        Seen { life: 0, root: 0, words: [0; 64], views: [0; 64], vertex: 0, index: 0 }
    }
}

impl Seen {
    /// The recording `life`: what another recording was given is forgotten.
    pub(crate) fn list(&mut self, life: u64) {
        if self.life != life {
            *self = Seen { life, ..Seen::default() };
        }
    }

    /// The root signature `root` is set (or the heaps, which leave the root
    /// arguments undefined: `root` 0).
    pub(crate) fn root(&mut self, root: usize) {
        self.root = root;
        self.words = [0; 64];
        self.views = [0; 64];
    }

    /// Constants of hash `hash` given at `param`: whether the list had them.
    pub(crate) fn words(&mut self, param: u32, hash: u64) -> bool {
        match self.words.get_mut(param as usize) {
            Some(had) => std::mem::replace(had, hash) == hash,
            None => false,
        }
    }

    /// A view of `address` given at `param` (any kind; kinds of one
    /// parameter do not change under one root signature).
    pub(crate) fn view(&mut self, param: u32, address: u64) -> bool {
        match self.views.get_mut(param as usize) {
            Some(had) => std::mem::replace(had, address | 1 << 63) == address | 1 << 63,
            None => false,
        }
    }

    pub(crate) fn vertex(&mut self, hash: u64) -> bool {
        std::mem::replace(&mut self.vertex, hash) == hash
    }

    pub(crate) fn index(&mut self, hash: u64) -> bool {
        std::mem::replace(&mut self.index, hash) == hash
    }
}

/// What a stage's tables depend on (see the module).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Inputs {
    /// The stage's plan (its address: one a translation).
    pub(crate) plan: usize,
    /// The recording.
    pub(crate) life: u64,
    /// The list's epoch, writes and the card-only count.
    pub(crate) epoch: u64,
    pub(crate) writes: u64,
    pub(crate) cards: u64,
    /// The heaps, and the depth target the draw only tests.
    pub(crate) heaps: [usize; 2],
    pub(crate) tested: usize,
    /// Per group the title's table (0: none), then the constants of tables
    /// picked by index.
    pub(crate) tables: Vec<u64>,
}

/// A stage's walk: what it depended on (the list's state as the walk left
/// it), and what it gave.
#[derive(Clone, Debug, Default)]
pub(crate) struct Walked {
    pub(crate) inputs: Inputs,
    /// Root slot and byte offset of each table.
    pub(crate) made: Vec<(u8, u32)>,
    /// Whether a view of the tested depth target was read.
    pub(crate) depth: bool,
}

/// How a stage's inputs compare with its walk before.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Compared {
    /// The same, nothing changed in the list since: the walk may be taken.
    Same,
    /// The same tables, but the list changed (epoch, writes, card-only count).
    Moved,
    /// Other inputs, or no walk before in this recording.
    Differs,
}

pub(crate) fn compare(before: Option<&Walked>, now: &Inputs) -> Compared {
    let Some(before) = before else {
        return Compared::Differs;
    };
    let b = &before.inputs;
    if b.plan != now.plan || b.life != now.life || b.heaps != now.heaps || b.tested != now.tested || b.tables != now.tables {
        return Compared::Differs;
    }
    if b.epoch != now.epoch || b.writes != now.writes || b.cards != now.cards {
        return Compared::Moved;
    }
    Compared::Same
}

/// What a check found: the walk against what would have been taken; `after`
/// is the list's state the walk left. Empty when they agree.
pub(crate) fn differences(taken: &Walked, walked_made: &[(u8, u32)], walked_depth: bool, after: (u64, u64, u64)) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut a = taken.made.clone();
    let mut b = walked_made.to_vec();
    a.sort_unstable();
    b.sort_unstable();
    if a != b {
        out.push("offsets");
    }
    if taken.depth != walked_depth {
        out.push("tested depth read");
    }
    let i = &taken.inputs;
    if (i.epoch, i.writes, i.cards) != after {
        out.push("the walk changed the list");
    }
    out
}

/// The totals since the last line: milliseconds by kind and part, counts.
fn take() -> ([[f64; PARTS]; KINDS], [[u64; COUNTS]; KINDS]) {
    let rate = per_ns();
    let spent = TOTAL_SPENT.each_ref().map(|k| k.each_ref().map(|s| s.swap(0, Relaxed) as f64 / rate / 1e6));
    let counts = TOTAL_COUNTS.each_ref().map(|k| k.each_ref().map(|c| c.swap(0, Relaxed)));
    (spent, counts)
}

/// The line's text over `frames`.
fn text(spent: &[[f64; PARTS]; KINDS], counts: &[[u64; COUNTS]; KINDS], frames: f64) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for k in 0..KINDS {
        let binds = counts[k][Count::Binds as usize];
        if binds == 0 {
            continue;
        }
        let sum: f64 = spent[k].iter().sum();
        if !out.is_empty() {
            out.push_str("; ");
        }
        let _ = write!(
            out,
            "{}: {:.2} ms in {:.0} binds ({:.2} us each):",
            KIND_NAMES[k],
            sum / frames,
            binds as f64 / frames,
            sum * 1000.0 / binds as f64
        );
        for (p, name) in PART_NAMES.iter().enumerate() {
            let _ = write!(out, " {name} {:.2}", spent[k][p] / frames);
        }
        out.push_str(" | counts:");
        for (c, name) in COUNT_NAMES.iter().enumerate().skip(1) {
            let _ = write!(out, " {name} {:.1}", counts[k][c] as f64 / frames);
            if c + 1 < COUNTS {
                out.push(',');
            }
        }
    }
    out
}

/// With the frame line.
pub(crate) fn line(frames: f64) {
    if !on() {
        return;
    }
    let (spent, counts) = take();
    if counts.iter().all(|k| k[Count::Binds as usize] == 0) {
        return;
    }
    tracing::info!(
        "binds per frame by part, all threads (VICTORY_BIND_SPLIT=1; ms a frame; VICTORY_BIND_SAME now {}, check every {}): {}",
        if same() { "on" } else { "off" },
        check_every(),
        text(&spent, &counts, frames.max(1.0))
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> Inputs {
        Inputs { plan: 1, life: 2, epoch: 3, writes: 4, cards: 5, heaps: [6, 7], tested: 0, tables: vec![0x1000, 0x2000] }
    }

    #[test]
    fn a_stage_is_taken_again_only_with_its_inputs_and_the_list_as_they_were() {
        let walked = Walked { inputs: inputs(), made: vec![(1, 32)], depth: false };
        assert_eq!(compare(None, &inputs()), Compared::Differs);
        assert_eq!(compare(Some(&walked), &inputs()), Compared::Same);
        for moved in [Inputs { epoch: 9, ..inputs() }, Inputs { writes: 9, ..inputs() }, Inputs { cards: 9, ..inputs() }] {
            assert_eq!(compare(Some(&walked), &moved), Compared::Moved);
        }
        for other in [
            Inputs { plan: 9, ..inputs() },
            Inputs { life: 9, ..inputs() },
            Inputs { heaps: [6, 9], ..inputs() },
            Inputs { tested: 9, ..inputs() },
            Inputs { tables: vec![0x1000, 0x2020], ..inputs() },
            Inputs { tables: vec![0x1000], ..inputs() },
        ] {
            assert_eq!(compare(Some(&walked), &other), Compared::Differs);
        }
    }

    #[test]
    fn a_check_names_every_difference_and_none_when_they_agree() {
        let taken = Walked { inputs: inputs(), made: vec![(2, 64), (1, 32)], depth: true };
        assert!(differences(&taken, &[(1, 32), (2, 64)], true, (3, 4, 5)).is_empty());
        assert_eq!(differences(&taken, &[(1, 32), (2, 96)], true, (3, 4, 5)), ["offsets"]);
        assert_eq!(differences(&taken, &[(1, 32), (2, 64)], false, (3, 4, 5)), ["tested depth read"]);
        assert_eq!(differences(&taken, &[(1, 32), (2, 64)], true, (8, 4, 5)), ["the walk changed the list"]);
    }

    #[test]
    fn what_was_given_is_known_by_parameter_until_the_signature_or_the_recording_changes() {
        let mut seen = Seen::default();
        seen.list(1);
        seen.root(10);
        let h = hash_words(&[1, 2, 3]);
        assert!(!seen.words(0, h));
        assert!(seen.words(0, h));
        assert!(!seen.words(0, hash_words(&[1, 2, 4])));
        assert!(!seen.view(3, 0));
        assert!(seen.view(3, 0), "a null address is a value given");
        assert!(!seen.view(3, 0x100));
        assert!(!seen.words(64, h), "past the signature's parameters: never the same");
        seen.root(11);
        assert!(!seen.words(0, hash_words(&[1, 2, 4])));
        assert!(!seen.vertex(5));
        assert!(seen.vertex(5));
        seen.list(2);
        assert!(!seen.vertex(5));
        assert!(!seen.index(7));
        assert!(seen.index(7));
    }

    #[test]
    fn the_line_has_a_part_for_each_kind_that_bound() {
        let mut spent = [[0.0; PARTS]; KINDS];
        let mut counts = [[0u64; COUNTS]; KINDS];
        spent[0][Part::Tables as usize] = 20.0;
        spent[0][Part::Words as usize] = 2.0;
        counts[0][Count::Binds as usize] = 1000;
        counts[0][Count::WordsSame as usize] = 500;
        let line = text(&spent, &counts, 2.0);
        assert!(line.starts_with("indirect: 11.00 ms in 500 binds (22.00 us each):"), "{line}");
        assert!(line.contains(" tables 10.00"), "{line}");
        assert!(line.contains("same values 250.0"), "{line}");
        assert!(!line.contains("direct draws"), "{line}");
    }

    #[test]
    fn words_that_differ_hash_apart_and_never_to_nothing() {
        assert_ne!(hash_words(&[1, 2]), hash_words(&[2, 1]));
        assert_ne!(hash_words(&[]), 0);
        assert_ne!(hash_words(&[0]), hash_words(&[0, 0]));
    }
}
