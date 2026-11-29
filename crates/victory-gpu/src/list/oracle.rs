//! The oracle of stage C0 (`VICTORY_HOST_LISTS_ORACLE=<n>`, a diagnostics
//! build): every n-th list chosen to be a host list (`forms::choose`) is
//! recorded both ways. Its host list is recorded on the title's thread and
//! submitted, as any host list; its stream is written too and run by our list
//! threads onto a list of ours that is never submitted. Both host lists'
//! D3D12 calls are written down (`crate::replay::tap`), each after a mark of
//! the title's call that made them, and compared title call by title call:
//! method, arguments, order. A difference means the host form made other
//! host calls than the stream for the same title call.
//!
//! What it cannot see:
//! - Words that name something (interface pointers, card addresses,
//!   descriptor handles) are compared by what they name: the first time a
//!   word of one side meets one of the other they are taken to name the same
//!   thing, and from then on each must meet only the other. Objects of each
//!   list's own (its scratch buffers, the dynamic slots its tables take) so
//!   compare equal when they are used alike; what they hold is not compared
//!   (a table's descriptors, a constant buffer's bytes, upload memory).
//! - Methods `crate::replay::tap` does not encode (named there).
//! - The prelude of transitions made at submission (not part of a recording).
//!   A part after a wait is recorded onto another host list: the case follows
//!   it there (`rearm`, a mark in the log), and at each side's end the parts
//!   are compared by the waits each stands at and the writes at the bottom of
//!   the pipe each holds for after its run ([`Tail`]; values as recorded, not
//!   what the card then stores).
//! - Lists whose title calls do work outside the list (queries, copies): the
//!   stream would do it a second time; it is closed there instead, and the
//!   list is counted as not compared, by that call. Waits, bottom-of-pipe
//!   writes and syncs stay in their list (with the queue's cuts on, as the
//!   line of submissions has them) and are compared.
//! - Every list is a case of its own, also each of the several lists one job
//!   of the title closes and takes (at tag changes and size flushes,
//!   `re_notes/passkinds.md` 8.3): the every-n-th choice counts lists, not
//!   jobs, and a list that holds only a wait is a case with no host call. Its
//!   report names the pass and the list's place in its job.
//! - Work the host side did first that the stream then finds done (a
//!   texture's first upload): the stream lacks those calls. Shown as
//!   differences of the title call that bound it.
//! - The stream reads descriptors and memory later than the host form: where
//!   the title wrote them between its call and the stream's run, the two
//!   differ, and the oracle cannot say which is the console's.
//! - The stream begins every 1,024 words afresh in deciding whether an
//!   indirect execution follows another (`thin::translate`); the host form
//!   decides by the list's last call. A difference in such a call at the
//!   start of a piece of stream is counted as expected, apart.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use super::forms::Side;
use crate::object::This;

/// Whether this build can record lists both ways.
pub(crate) fn possible() -> bool {
    cfg!(feature = "diagnostics")
}

/// A host call: the D3D12 method's slot, its arguments as words, and which
/// words name something (bit `i` for word `i`; past 64 words none).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) struct Call {
    pub(crate) slot: u16,
    pub(crate) words: Vec<u64>,
    pub(crate) ids: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    /// The title's call `op` begins; `fresh`: at a piece of stream's start.
    Title { op: u64, fresh: bool },
    Host(Call),
    /// The list's host list was cut here (at a wait or a write) and the case
    /// goes on on the next one.
    Cut,
}

/// What a side leaves besides its calls: its parts, in order.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) struct Tail {
    pub(crate) parts: Vec<Part>,
}

/// A part: the waits it stands at (address, comparison, reference, 64 bits)
/// and the writes it holds for after its run (address, what, bytes).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) struct Part {
    pub(crate) waits: Vec<(u64, u32, u64, bool)>,
    pub(crate) writes: Vec<(u64, String, usize)>,
}

#[derive(Default)]
struct Log {
    entries: Vec<Entry>,
    /// The D3D12 list armed for this side (0: none).
    armed: usize,
    done: bool,
    tail: Tail,
}

/// One list recorded both ways.
pub(crate) struct Case {
    kind: u32,
    pass: Option<usize>,
    /// Its place among the lists of its job (0: the first).
    fragment: Option<u32>,
    /// What the comparison found (kinds of difference), once compared.
    found: Mutex<Option<(Vec<String>, [usize; 2])>>,
    sides: [Mutex<Log>; 2],
    /// Sides not done.
    left: AtomicU8,
    /// Why it is not compared, if it is not.
    aborted: Mutex<Option<&'static str>>,
}

/// The most entries a side keeps: a list past it is not compared.
const ENTRIES_MOST: usize = 1 << 20;

impl Case {
    pub(crate) fn new(kind: u32, pass: Option<usize>, fragment: Option<u32>) -> Arc<Case> {
        Arc::new(Case {
            kind,
            pass,
            fragment,
            found: Mutex::new(None),
            sides: Default::default(),
            left: AtomicU8::new(2),
            aborted: Mutex::new(None),
        })
    }

    fn log(&self, side: Side) -> std::sync::MutexGuard<'_, Log> {
        self.sides[side as usize].lock().unwrap_or_else(|e| e.into_inner())
    }

    fn is_aborted(&self) -> bool {
        self.aborted.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    fn push(&self, side: Side, entry: Entry) {
        if self.is_aborted() {
            return;
        }
        let mut log = self.log(side);
        if log.entries.len() >= ENTRIES_MOST {
            drop(log);
            self.abort("too many calls to compare");
            return;
        }
        log.entries.push(entry);
    }

    /// The title's call `op` begins on `side`.
    pub(crate) fn title(&self, side: Side, op: u64, fresh: bool) {
        self.push(side, Entry::Title { op, fresh });
    }

    /// A host call on `side`'s host list.
    pub(crate) fn host(&self, side: Side, call: Call) {
        self.push(side, Entry::Host(call));
    }

    /// The case is not compared, for `why` (the first reason stays).
    pub(crate) fn abort(&self, why: &'static str) {
        let mut aborted = self.aborted.lock().unwrap_or_else(|e| e.into_inner());
        if aborted.is_none() {
            *aborted = Some(why);
        }
    }

    /// From now on `side`'s calls on the host list of `list` (a title list
    /// or one of ours) are written down.
    pub(crate) fn arm(self: &Arc<Self>, side: Side, list: This) {
        #[cfg(feature = "diagnostics")]
        {
            let Some(host) = super::host_list(list) else {
                return self.abort("a side has no host list");
            };
            let raw = host.list.raw();
            if !crate::replay::tap::arm(raw, self, side) {
                return self.abort("a host list could not be armed");
            }
            self.log(side).armed = windows::core::Interface::as_raw(raw) as usize;
        }
        #[cfg(not(feature = "diagnostics"))]
        {
            let _ = (side, list);
            self.abort("not a diagnostics build");
        }
    }

    /// `side`'s list was cut: its calls go on on the host list `list` has now.
    pub(crate) fn rearm(self: &Arc<Self>, side: Side, list: This) {
        let armed = {
            let mut log = self.log(side);
            if log.done {
                return;
            }
            log.entries.push(Entry::Cut);
            std::mem::take(&mut log.armed)
        };
        #[cfg(feature = "diagnostics")]
        if armed != 0 {
            crate::replay::tap::disarm(armed as *mut std::ffi::c_void, self);
        }
        #[cfg(not(feature = "diagnostics"))]
        let _ = armed;
        self.arm(side, list);
    }

    /// `side` recorded its last call and leaves `tail`: its list is armed no
    /// more; with both sides done the case is compared.
    pub(crate) fn side_done(self: &Arc<Self>, side: Side, tail: Tail) {
        {
            let mut log = self.log(side);
            if log.done {
                return;
            }
            log.done = true;
            log.tail = tail;
            #[cfg(feature = "diagnostics")]
            if log.armed != 0 {
                crate::replay::tap::disarm(log.armed as *mut std::ffi::c_void, self);
            }
            log.armed = 0;
        }
        if self.left.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.finish();
        }
    }

    fn finish(&self) {
        let why = *self.aborted.lock().unwrap_or_else(|e| e.into_inner());
        let mut stats = STATS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(why) = why {
            *stats.not_compared.entry(why).or_default() += 1;
            return;
        }
        let (host, host_tail) = {
            let mut log = self.log(Side::Host);
            (std::mem::take(&mut log.entries), std::mem::take(&mut log.tail))
        };
        let (stream, stream_tail) = {
            let mut log = self.log(Side::Stream);
            (std::mem::take(&mut log.entries), std::mem::take(&mut log.tail))
        };
        let mut outcome = compare(&host, &stream, method_name, super::thin::op_name);
        if let Some(d) = compare_tails(&host_tail, &stream_tail) {
            outcome.differences.push(d);
        }
        *self.found.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((outcome.differences.iter().map(|d| d.kind.clone()).collect(), outcome.host_calls));
        stats.compared += 1;
        stats.title_calls += outcome.title_calls as u64;
        stats.host_calls[0] += outcome.host_calls[0] as u64;
        stats.host_calls[1] += outcome.host_calls[1] as u64;
        stats.expected += outcome.expected as u64;
        if outcome.differences.is_empty() {
            stats.equal += 1;
        } else {
            stats.differing += 1;
            stats.differing_calls += outcome.differences.len() as u64;
        }
        for d in outcome.differences {
            let first = !stats.kinds.contains_key(&d.kind);
            if first && stats.kinds.len() >= KINDS_MOST {
                *stats.kinds.entry("(other kinds)".to_owned()).or_default() += 1;
                continue;
            }
            *stats.kinds.entry(d.kind.clone()).or_default() += 1;
            if first {
                tracing::warn!(
                    kind = self.kind,
                    pass = ?self.pass.map(|p| format!("title+{p:#x}")),
                    list_in_job = ?self.fragment,
                    "host lists oracle: a new kind of difference, {}: {}",
                    d.kind,
                    d.detail
                );
            }
        }
    }
}

impl Case {
    /// What the comparison found (kinds of difference, host calls of each
    /// side): none before it (tests).
    #[cfg(test)]
    pub(crate) fn found(&self) -> Option<(Vec<String>, [usize; 2])> {
        self.found.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

fn method_name(slot: u16) -> &'static str {
    #[cfg(feature = "diagnostics")]
    return crate::replay::tap::name(slot);
    #[cfg(not(feature = "diagnostics"))]
    {
        let _ = slot;
        "?"
    }
}

/// The most kinds of difference kept apart.
const KINDS_MOST: usize = 256;

#[derive(Default)]
struct Stats {
    compared: u64,
    equal: u64,
    differing: u64,
    differing_calls: u64,
    title_calls: u64,
    host_calls: [u64; 2],
    expected: u64,
    not_compared: BTreeMap<&'static str, u64>,
    kinds: BTreeMap<String, u64>,
}

static STATS: Mutex<Stats> = Mutex::new(Stats {
    compared: 0,
    equal: 0,
    differing: 0,
    differing_calls: 0,
    title_calls: 0,
    host_calls: [0; 2],
    expected: 0,
    not_compared: BTreeMap::new(),
    kinds: BTreeMap::new(),
});

/// The oracle's line (with the census's), since the start.
pub(crate) fn line() {
    let stats = STATS.lock().unwrap_or_else(|e| e.into_inner());
    if stats.compared == 0 && stats.not_compared.is_empty() {
        return;
    }
    let not: Vec<String> = stats.not_compared.iter().map(|(why, n)| format!("{why} {n}")).collect();
    let mut kinds: Vec<(&String, &u64)> = stats.kinds.iter().collect();
    kinds.sort_by(|a, b| b.1.cmp(a.1));
    let kinds: Vec<String> = kinds.iter().take(8).map(|(k, n)| format!("{k} {n}")).collect();
    tracing::info!(
        "host lists oracle since the start (VICTORY_HOST_LISTS_ORACLE): lists compared {} ({} title calls, host calls {} on host lists and {} by the stream), equal {}, with differences {} ({} title calls), expected differences at pieces' starts {}; not compared: {}; differences by kind: {}",
        stats.compared,
        stats.title_calls,
        stats.host_calls[0],
        stats.host_calls[1],
        stats.equal,
        stats.differing,
        stats.differing_calls,
        stats.expected,
        if not.is_empty() { not.join(", ") } else { "none".to_owned() },
        if kinds.is_empty() { "none".to_owned() } else { kinds.join(", ") },
    );
}

/// A difference: its kind (what is counted) and the first instance's detail.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Difference {
    pub(crate) kind: String,
    pub(crate) detail: String,
}

#[derive(Debug, Default)]
pub(crate) struct Outcome {
    pub(crate) title_calls: usize,
    pub(crate) host_calls: [usize; 2],
    /// Title calls with a difference, the first difference of each.
    pub(crate) differences: Vec<Difference>,
    /// Title calls that differed where the stream began a piece afresh.
    pub(crate) expected: usize,
}

/// How two sides' parts differ, if they do.
fn compare_tails(host: &Tail, stream: &Tail) -> Option<Difference> {
    if host.parts.len() != stream.parts.len() {
        return Some(Difference {
            kind: "parts in number".to_owned(),
            detail: format!("{} parts on the host list, {} by the stream: {host:?} against {stream:?}", host.parts.len(), stream.parts.len()),
        });
    }
    for (n, (a, b)) in host.parts.iter().zip(&stream.parts).enumerate() {
        if a.waits != b.waits {
            return Some(Difference { kind: "a part's waits".to_owned(), detail: format!("part {n}: {:?} against {:?}", a.waits, b.waits) });
        }
        if a.writes != b.writes {
            return Some(Difference {
                kind: "a part's writes at the bottom of the pipe".to_owned(),
                detail: format!("part {n}: {:?} against {:?}", a.writes, b.writes),
            });
        }
    }
    None
}

/// The title's calls of a log, each with the host calls it made (calls before
/// the first title call under op `u64::MAX`).
fn groups(entries: &[Entry]) -> Vec<(u64, bool, Vec<&Call>)> {
    let mut groups: Vec<(u64, bool, Vec<&Call>)> = Vec::new();
    for e in entries {
        match e {
            Entry::Title { op, fresh } => groups.push((*op, *fresh, Vec::new())),
            // (Where the parts begin is compared by the tails.)
            Entry::Cut => {}
            Entry::Host(call) => {
                if groups.is_empty() {
                    groups.push((u64::MAX, false, Vec::new()));
                }
                if let Some(last) = groups.last_mut() {
                    last.2.push(call);
                }
            }
        }
    }
    groups
}

/// Words that name something, taken to name the same on both sides from the
/// first time they meet (both ways).
#[derive(Default)]
struct Names {
    ours: HashMap<u64, u64>,
    theirs: HashMap<u64, u64>,
}

impl Names {
    fn same(&mut self, a: u64, b: u64) -> bool {
        match (self.ours.get(&a), self.theirs.get(&b)) {
            (None, None) => {
                self.ours.insert(a, b);
                self.theirs.insert(b, a);
                true
            }
            (Some(&x), Some(&y)) => x == b && y == a,
            _ => false,
        }
    }
}

/// How two host calls differ, if they do.
fn unlike(a: &Call, b: &Call, names: &mut Names, method: fn(u16) -> &'static str) -> Option<(String, String)> {
    if a.slot != b.slot {
        return Some((
            format!("{} against {}", method(a.slot), method(b.slot)),
            format!("host list {a:?}, stream {b:?}"),
        ));
    }
    if a.words.len() != b.words.len() {
        return Some((format!("{} with other arguments (number)", method(a.slot)), format!("host list {a:?}, stream {b:?}")));
    }
    for (i, (&x, &y)) in a.words.iter().zip(&b.words).enumerate() {
        let named = i < 64 && (a.ids | b.ids) >> i & 1 != 0;
        let same = if named { names.same(x, y) } else { x == y };
        if !same {
            let what = if named { "names something else" } else { "has another value" };
            return Some((
                format!("{} argument {i} {what}", method(a.slot)),
                format!("host list {x:#x}, stream {y:#x}; calls: host list {a:?}, stream {b:?}"),
            ));
        }
    }
    None
}

/// Compares the host side's log with the stream's, title call by title call.
fn compare(host: &[Entry], stream: &[Entry], method: fn(u16) -> &'static str, op: fn(u64) -> &'static str) -> Outcome {
    let (a, b) = (groups(host), groups(stream));
    let mut out = Outcome {
        title_calls: a.len().min(b.len()),
        host_calls: [a.iter().map(|g| g.2.len()).sum(), b.iter().map(|g| g.2.len()).sum()],
        ..Default::default()
    };
    if a.len() != b.len() || a.iter().zip(&b).any(|(x, y)| x.0 != y.0) {
        let at = a.iter().zip(&b).position(|(x, y)| x.0 != y.0).unwrap_or(a.len().min(b.len()));
        let name = |g: Option<&(u64, bool, Vec<&Call>)>| g.map_or("(none)", |g| op(g.0));
        out.differences.push(Difference {
            kind: "the title's calls differ".to_owned(),
            detail: format!(
                "{} title calls on the host list, {} in the stream; the first that differs, number {at}: {} against {}",
                a.len(),
                b.len(),
                name(a.get(at)),
                name(b.get(at))
            ),
        });
        return out;
    }
    let mut names = Names::default();
    for (n, (x, y)) in a.iter().zip(&b).enumerate() {
        let title = op(x.0);
        let found = if x.2.len() != y.2.len() {
            let at = x.2.iter().zip(&y.2).position(|(p, q)| p.slot != q.slot).unwrap_or(x.2.len().min(y.2.len()));
            let slot = |calls: &Vec<&Call>| calls.get(at).map_or("(none)", |c| method(c.slot));
            Some((
                format!("{} host calls in number", title),
                format!(
                    "title call {n}: {} host calls on the host list, {} by the stream; the first unlike, number {at}: {} against {}",
                    x.2.len(),
                    y.2.len(),
                    slot(&x.2),
                    slot(&y.2)
                ),
            ))
        } else {
            x.2.iter().zip(&y.2).find_map(|(p, q)| unlike(p, q, &mut names, method)).map(|(k, d)| (format!("{title}: {k}"), format!("title call {n}: {d}")))
        };
        let Some((kind, detail)) = found else { continue };
        if y.1 && op(x.0) == "execute_indirect" {
            out.expected += 1;
            continue;
        }
        out.differences.push(Difference { kind, detail });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(slot: u16, words: &[u64], ids: u64) -> Entry {
        Entry::Host(Call { slot, words: words.to_vec(), ids })
    }
    fn title(op: u64) -> Entry {
        Entry::Title { op, fresh: false }
    }
    fn method(slot: u16) -> &'static str {
        ["Draw", "SetPipelineState", "Barrier"][slot as usize]
    }
    fn op(op: u64) -> &'static str {
        ["draw", "set_pipeline", "execute_indirect"][op as usize]
    }

    #[test]
    fn equal_logs_are_equal_and_named_things_may_differ_alike() {
        // Pipeline 0x10 on the host list is 0x20 in the stream, each time.
        let host = [title(1), call(1, &[0x10], 1), title(0), call(0, &[3, 1], 0), title(1), call(1, &[0x10], 1)];
        let stream = [title(1), call(1, &[0x20], 1), title(0), call(0, &[3, 1], 0), title(1), call(1, &[0x20], 1)];
        let out = compare(&host, &stream, method, op);
        assert_eq!((out.title_calls, out.host_calls, out.differences.len()), (3, [3, 3], 0), "{out:?}");
    }

    #[test]
    fn a_named_thing_that_meets_another_differs() {
        // 0x10 met 0x20 first; later the host list names 0x10 where the
        // stream names 0x30.
        let host = [title(1), call(1, &[0x10], 1), title(1), call(1, &[0x10], 1)];
        let stream = [title(1), call(1, &[0x20], 1), title(1), call(1, &[0x30], 1)];
        let out = compare(&host, &stream, method, op);
        assert_eq!(out.differences.len(), 1);
        assert_eq!(out.differences[0].kind, "set_pipeline: SetPipelineState argument 0 names something else");
        // And the other way: two things of the host list that are one in the stream.
        let host = [title(1), call(1, &[0x10], 1), title(1), call(1, &[0x11], 1)];
        let stream = [title(1), call(1, &[0x20], 1), title(1), call(1, &[0x20], 1)];
        assert_eq!(compare(&host, &stream, method, op).differences.len(), 1);
    }

    #[test]
    fn values_methods_and_numbers_of_calls_differ_by_kind() {
        let host = [title(0), call(0, &[3, 1], 0), title(0), call(2, &[], 0), call(0, &[3, 1], 0), title(0), call(0, &[4], 0)];
        let stream = [title(0), call(0, &[3, 2], 0), title(0), call(0, &[3, 1], 0), title(0), call(1, &[4], 0)];
        let out = compare(&host, &stream, method, op);
        let kinds: Vec<&str> = out.differences.iter().map(|d| d.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["draw: Draw argument 1 has another value", "draw host calls in number", "draw: Draw against SetPipelineState"],
            "{out:?}"
        );
        assert!(out.differences[1].detail.contains("2 host calls on the host list, 1 by the stream; the first unlike, number 0: Barrier against Draw"));
    }

    #[test]
    fn the_titles_calls_must_be_the_same() {
        let out = compare(&[title(0), title(1)], &[title(0)], method, op);
        assert_eq!(out.differences[0].kind, "the title's calls differ");
        let out = compare(&[title(0), title(1)], &[title(0), title(2)], method, op);
        assert!(out.differences[0].detail.contains("number 1: set_pipeline against execute_indirect"), "{out:?}");
    }

    #[test]
    fn an_indirect_execution_at_a_pieces_start_differs_as_expected() {
        let host = [title(2), call(0, &[1], 0)];
        let stream = [Entry::Title { op: 2, fresh: true }, call(1, &[0], 1), call(0, &[1], 0)];
        let out = compare(&host, &stream, method, op);
        assert_eq!((out.differences.len(), out.expected), (0, 1));
    }

    #[test]
    fn parts_are_compared_by_their_waits_and_writes() {
        let part = |waits: Vec<(u64, u32, u64, bool)>, writes: Vec<(u64, String, usize)>| Part { waits, writes };
        let a = Tail { parts: vec![part(vec![], vec![]), part(vec![(0x10, 7, 1, true)], vec![(0x20, "Value(3)".into(), 8)])] };
        assert_eq!(compare_tails(&a, &a.clone()), None);
        let mut b = a.clone();
        b.parts[1].writes[0].1 = "Value(4)".into();
        assert_eq!(compare_tails(&a, &b).map(|d| d.kind), Some("a part's writes at the bottom of the pipe".to_owned()));
        let mut c = a.clone();
        c.parts[1].waits.clear();
        assert_eq!(compare_tails(&a, &c).map(|d| d.kind), Some("a part's waits".to_owned()));
        assert_eq!(compare_tails(&a, &Tail::default()).map(|d| d.kind), Some("parts in number".to_owned()));
    }

    #[test]
    fn a_case_is_compared_when_both_sides_are_done_and_not_when_aborted() {
        let before = STATS.lock().unwrap().compared;
        let case = Case::new(0, None, None);
        case.title(Side::Host, 0, false);
        case.host(Side::Host, Call { slot: 0, words: vec![1], ids: 0 });
        case.title(Side::Stream, 0, false);
        case.host(Side::Stream, Call { slot: 0, words: vec![1], ids: 0 });
        case.side_done(Side::Host, Tail::default());
        assert_eq!(STATS.lock().unwrap().compared, before, "one side is not enough");
        case.side_done(Side::Stream, Tail::default());
        case.side_done(Side::Stream, Tail::default());
        assert!(STATS.lock().unwrap().compared > before);
        let aborted = Case::new(0, None, None);
        aborted.abort("a test's reason");
        aborted.abort("another");
        aborted.side_done(Side::Host, Tail::default());
        aborted.side_done(Side::Stream, Tail::default());
        assert_eq!(STATS.lock().unwrap().not_compared.get("a test's reason"), Some(&1));
    }
}
