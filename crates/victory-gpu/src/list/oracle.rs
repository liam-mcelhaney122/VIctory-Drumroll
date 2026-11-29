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
    /// Our own work at the title's call (an argument clamp, a texture brought
    /// up to date, our buffers at a close): its kind and the title thing it
    /// is for ([`own`]). Compared by what it is for, not call by call.
    pub(crate) own: Option<(&'static str, u64)>,
}

// ---- what host words mean ----------------------------------------------------
//
// Each side's host copies, scratch buffers and descriptors are its own: the
// same title call names other host objects on each side, by design, and with
// another layout where the two lists' histories differ (a clamp's scratch
// offset, a view from another slot of a ring). So our code says, right before
// a host call on a list that may be armed, what the host words it passes stand
// for in the title's terms ([`name`], [`name_at`], [`name_word`]), and brackets
// work of its own ([`own`]); the tap applies that to the call it writes down
// ([`apply`]). A mapped word is then compared by its meaning; what is not named
// keeps the one-to-one matching of identities.

/// A host word's meaning for the next call on list `list`.
#[derive(Clone, Copy)]
struct Meaning {
    list: usize,
    what: Named,
    kind: &'static str,
}

#[derive(Clone, Copy)]
enum Named {
    /// A word naming `host` stands for `title`.
    Value { host: u64, title: u64 },
    /// A word naming `host` followed by the value `offset` stands for `title`
    /// (and the offset for 0).
    At { host: u64, offset: u64, title: u64 },
    /// The constant at word `index` names something of the list's own.
    Word { index: usize },
    /// The constant at word `index` stands for `title` (compared as that value).
    WordAs { index: usize, title: u64 },
}

thread_local! {
    static MEANINGS: std::cell::RefCell<Vec<Meaning>> = const { std::cell::RefCell::new(Vec::new()) };
    static OWN: std::cell::RefCell<Vec<(usize, &'static str, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether any list was armed (until then nothing is noted).
static NAMING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A list was armed for a case (`crate::replay::tap::arm`): from now on our
/// code tells what its host words mean. (Set where a list is armed, not only
/// by [`Case::arm`]: the tap's own tests arm lists directly, and passed only
/// when another test had armed a case before them.)
pub(crate) fn naming_begins() {
    NAMING.store(true, Ordering::Relaxed);
}

/// Whether our code tells the oracle what its host words mean.
#[inline]
pub(crate) fn naming() -> bool {
    NAMING.load(Ordering::Relaxed)
}

fn noted(list: &crate::host::HostList, what: Named, kind: &'static str) {
    let list = windows::core::Interface::as_raw(list.list.raw()) as usize;
    MEANINGS.with(|m| {
        let mut m = m.borrow_mut();
        // (Meanings for lists no tap reads would pile up.)
        if m.len() >= 64 {
            m.clear();
        }
        m.push(Meaning { list, what, kind });
    });
}

/// The next call on `list` names host object or address `host`, which stands
/// for `title` (a title address, a title object, a view record's key).
#[inline]
pub(crate) fn name(list: &crate::host::HostList, host: u64, title: u64, kind: &'static str) {
    if naming() {
        noted(list, Named::Value { host, title }, kind);
    }
}

/// The next call on `list` names buffer `host` at `offset`, which stands for
/// title address `title`.
#[inline]
pub(crate) fn name_at(list: &crate::host::HostList, host: u64, offset: u64, title: u64, kind: &'static str) {
    if naming() {
        noted(list, Named::At { host, offset, title }, kind);
    }
}

/// The next call on `list` carries at word `index` (as the tap writes the
/// call down) a constant that names something of the list's own.
#[inline]
pub(crate) fn name_word(list: &crate::host::HostList, index: usize, kind: &'static str) {
    if naming() {
        noted(list, Named::Word { index }, kind);
    }
}

/// The next call on `list` carries at word `index` (as the tap writes the
/// call down) a constant of the list's own that stands for `title`: compared
/// by that value (a table made for the draw, by the title records it was made
/// from).
#[inline]
pub(crate) fn name_word_as(list: &crate::host::HostList, index: usize, title: u64, kind: &'static str) {
    if naming() {
        noted(list, Named::WordAs { index, title }, kind);
    }
}

/// Whether `list` is recorded for a case now (its calls are written down):
/// work done only to tell the oracle is done only then.
pub(crate) fn armed(list: &crate::host::HostList) -> bool {
    #[cfg(feature = "diagnostics")]
    return naming() && crate::replay::tap::armed(list.list.raw());
    #[cfg(not(feature = "diagnostics"))]
    {
        let _ = list;
        false
    }
}

/// While the guard lives, the calls on `list` are our own work of `kind` for
/// title thing `title`.
pub(crate) struct Own(bool);

impl Drop for Own {
    fn drop(&mut self) {
        if self.0 {
            OWN.with(|o| o.borrow_mut().pop());
        }
    }
}

#[inline]
pub(crate) fn own(list: &crate::host::HostList, kind: &'static str, title: u64) -> Own {
    if !naming() {
        return Own(false);
    }
    let list = windows::core::Interface::as_raw(list.list.raw()) as usize;
    OWN.with(|o| o.borrow_mut().push((list, kind, title)));
    Own(true)
}

/// Our own work of `kind` for title thing `title` on `list` that records no
/// call there now (a texture whose upload the list's prelude decides at
/// submission, `crate::texture::Late`): written down as work of the title's
/// call being made, compared with the other side's by what it is for.
pub(crate) fn told_own(list: &crate::host::HostList, kind: &'static str, title: u64) {
    if !naming() {
        return;
    }
    #[cfg(feature = "diagnostics")]
    crate::replay::tap::note_own(list.list.raw(), kind, title);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (list, kind, title);
}

/// A title thing as one word (a view record's key: the title's resource and
/// the view's description), the same on both sides.
pub(crate) fn meaning_of<T: std::hash::Hash>(thing: &T) -> u64 {
    use std::hash::Hasher;
    let mut h = std::hash::DefaultHasher::new();
    thing.hash(&mut h);
    h.finish()
}

/// What a meaning maps, by kind (since the start).
static MAPPED: Mutex<BTreeMap<&'static str, u64>> = Mutex::new(BTreeMap::new());

/// Applies what our code said of the call on list `list` (the tap, for a
/// call it writes down): named words get their meanings, our own work its
/// mark. The meanings noted for `list` are used up.
pub(crate) fn apply(list: usize, call: &mut Call) {
    if let Some((_, kind, title)) = OWN.with(|o| o.borrow().iter().rev().find(|e| e.0 == list).copied()) {
        call.own = Some((kind, title));
    }
    let meanings: Vec<Meaning> = MEANINGS.with(|m| {
        let mut m = m.borrow_mut();
        let (mine, rest): (Vec<Meaning>, Vec<Meaning>) = m.drain(..).partition(|x| x.list == list);
        *m = rest;
        mine
    });
    if meanings.is_empty() {
        return;
    }
    let mut mapped = MAPPED.lock().unwrap_or_else(|e| e.into_inner());
    for m in meanings {
        if apply_one(call, m.what) {
            *mapped.entry(m.kind).or_default() += 1;
        }
    }
}

/// One meaning on a call: whether a word took it.
fn apply_one(call: &mut Call, what: Named) -> bool {
    let named = |ids: u64, i: usize| i < 64 && ids >> i & 1 != 0;
    match what {
        Named::Value { host, title } => {
            let mut took = false;
            for i in 0..call.words.len() {
                if named(call.ids, i) && call.words[i] == host {
                    call.words[i] = title;
                    call.ids &= !(1 << i);
                    took = true;
                }
            }
            took
        }
        Named::At { host, offset, title } => {
            for i in 0..call.words.len().saturating_sub(1) {
                if named(call.ids, i) && call.words[i] == host && !named(call.ids, i + 1) && call.words[i + 1] == offset {
                    call.words[i] = title;
                    call.words[i + 1] = 0;
                    call.ids &= !(1 << i);
                    return true;
                }
            }
            false
        }
        Named::Word { index } => {
            if index < call.words.len() && index < 64 {
                call.ids |= 1 << index;
                return true;
            }
            false
        }
        Named::WordAs { index, title } => {
            if index < call.words.len() {
                call.words[index] = title;
                if index < 64 {
                    call.ids &= !(1 << index);
                }
                return true;
            }
            false
        }
    }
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
            NAMING.store(true, Ordering::Relaxed);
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
        let place = (self.pass, self.fragment.map(|f| f.min(3)));
        let entry = stats.places.entry(place).or_default();
        entry.0 += 1;
        entry.1 += u64::from(!outcome.differences.is_empty());
        for (kind, n) in &outcome.own_unlike {
            *stats.own_unlike.entry(kind).or_default() += n;
        }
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
    /// Our own work that differed between the sides, by kind (each side's
    /// history: not a difference of the title's calls).
    own_unlike: BTreeMap<&'static str, u64>,
    /// Cases and cases with differences, by pass and the list's place in its
    /// job (3: the fourth list or later).
    places: BTreeMap<(Option<usize>, Option<u32>), (u64, u64)>,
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
    own_unlike: BTreeMap::new(),
    places: BTreeMap::new(),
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
    let kinds: Vec<String> = kinds.iter().take(32).map(|(k, n)| format!("{k} {n}")).collect();
    let own: Vec<String> = stats.own_unlike.iter().map(|(k, n)| format!("{k} {n}")).collect();
    let mapped: Vec<String> = MAPPED.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(k, n)| format!("{k} {n}")).collect();
    let places: Vec<String> = stats
        .places
        .iter()
        .map(|((pass, f), (n, d))| {
            let pass = pass.map_or("none known".to_owned(), |p| format!("title+{p:#x}"));
            let f = f.map_or("?".to_owned(), |f| if f >= 3 { "3+".to_owned() } else { f.to_string() });
            format!("{pass} list {f}: {d} of {n}")
        })
        .collect();
    let or_none = |v: Vec<String>| if v.is_empty() { "none".to_owned() } else { v.join(", ") };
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
    tracing::info!(
        "host lists oracle since the start, what was mapped (VICTORY_HOST_LISTS_ORACLE): host words by meaning: {}; our own work unlike (each side's history) by kind: {}; differing cases by pass and list in the job: {}",
        or_none(mapped),
        or_none(own),
        or_none(places),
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
    /// Our own work that differed, by kind (not counted as differences).
    pub(crate) own_unlike: BTreeMap<&'static str, u64>,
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
/// A title call of a log: its op, whether the stream began a piece there,
/// the host calls it made, and our own work at it (kind, what for).
type Group<'a> = (u64, bool, Vec<&'a Call>, Vec<(&'static str, u64)>);

fn groups(entries: &[Entry]) -> Vec<Group<'_>> {
    let mut groups: Vec<Group<'_>> = Vec::new();
    for e in entries {
        match e {
            Entry::Title { op, fresh } => groups.push((*op, *fresh, Vec::new(), Vec::new())),
            // (Where the parts begin is compared by the tails.)
            Entry::Cut => {}
            Entry::Host(call) => {
                if groups.is_empty() {
                    groups.push((u64::MAX, false, Vec::new(), Vec::new()));
                }
                if let Some(last) = groups.last_mut() {
                    match call.own {
                        Some(work) => {
                            if last.3.last() != Some(&work) {
                                last.3.push(work);
                            }
                        }
                        None => last.2.push(call),
                    }
                }
            }
        }
    }
    groups
}

/// The kinds of our own work whose difference is one of the title's memory
/// read at another moment, not of each side's history.
const OWN_TITLE: [&str; 1] = ["texture upload"];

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
        let name = |g: Option<&Group<'_>>| g.map_or("(none)", |g| op(g.0));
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
        // Our own work: by what it is for, as sets.
        let set = |w: &[(&'static str, u64)]| {
            let mut w = w.to_vec();
            w.sort();
            w.dedup();
            w
        };
        let (ours, theirs) = (set(&x.3), set(&y.3));
        if ours != theirs {
            let differ = |kind: &str| {
                ours.iter().filter(|w| w.0 == kind).ne(theirs.iter().filter(|w| w.0 == kind))
            };
            for kind in ours.iter().chain(&theirs).map(|w| w.0).collect::<std::collections::BTreeSet<_>>() {
                if !differ(kind) {
                    continue;
                }
                if OWN_TITLE.contains(&kind) {
                    out.differences.push(Difference {
                        kind: format!("{title}: a {kind} on one side only"),
                        detail: format!("title call {n}: host list {ours:?}, stream {theirs:?}"),
                    });
                } else {
                    *out.own_unlike.entry(kind).or_default() += 1;
                }
            }
        }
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
        Entry::Host(Call { slot, words: words.to_vec(), ids, own: None })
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
        case.host(Side::Host, Call { slot: 0, words: vec![1], ids: 0, own: None });
        case.title(Side::Stream, 0, false);
        case.host(Side::Stream, Call { slot: 0, words: vec![1], ids: 0, own: None });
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

    fn named_call(slot: u16, words: &[u64], ids: u64) -> Call {
        Call { slot, words: words.to_vec(), ids, own: None }
    }

    #[test]
    fn meanings_replace_what_they_name_and_nothing_else() {
        // A root view: word 1 names the host copy 0x500 of title address 0x9000.
        let mut c = named_call(39, &[2, 0x500], 2);
        assert!(apply_one(&mut c, Named::Value { host: 0x500, title: 0x9000 }));
        assert_eq!((c.words.clone(), c.ids), (vec![2, 0x9000], 0), "mapped and compared by value");
        assert!(!apply_one(&mut c, Named::Value { host: 0x777, title: 1 }), "nothing names 0x777");
        // An indirect execution: buffer 0xb0 at offset 0x2020 is the title's arguments 0x4000.
        let mut c = named_call(59, &[0xa, 1, 0xb0, 0x2020, 0, 0], 0b10101);
        assert!(apply_one(&mut c, Named::At { host: 0xb0, offset: 0x2020, title: 0x4000 }));
        assert_eq!(c.words, vec![0xa, 1, 0x4000, 0, 0, 0]);
        assert_eq!(c.ids, 0b10001);
        // Not at another offset.
        let mut c = named_call(59, &[0xa, 1, 0xb0, 0xe0, 0, 0], 0b10101);
        assert!(!apply_one(&mut c, Named::At { host: 0xb0, offset: 0x2020, title: 0x4000 }));
        // A constant of ours becomes a name.
        let mut c = named_call(35, &[0, 2, 0, 7, 0x3e87b92e], 0);
        assert!(apply_one(&mut c, Named::Word { index: 4 }));
        assert_eq!(c.ids, 1 << 4);
        assert!(!apply_one(&mut c, Named::Word { index: 9 }));
    }

    #[test]
    fn our_own_work_is_compared_by_what_it_is_for() {
        let own = |slot: u16, kind: &'static str, title: u64| {
            Entry::Host(Call { slot, words: vec![slot as u64], ids: 0, own: Some((kind, title)) })
        };
        let draw = || call(0, &[3, 1], 0);
        // A clamp of other calls on each side (each side's scratch history):
        // no difference, counted apart.
        let host = [title(2), own(2, "argument clamp", 0x40), own(1, "argument clamp", 0x40), draw()];
        let stream = [title(2), own(1, "argument clamp", 0x40), draw()];
        let out = compare(&host, &stream, method, op);
        assert_eq!(out.differences.len(), 0, "{out:?}");
        // (The same work for the same thing: alike.)
        assert_eq!(out.own_unlike.get("argument clamp"), None);
        let stream = [title(2), own(1, "argument clamp", 0x41), draw()];
        assert_eq!(compare(&host, &stream, method, op).own_unlike.get("argument clamp"), Some(&1));
        // A texture brought up to date on one side only: a difference.
        let host = [title(0), draw()];
        let stream = [title(0), own(2, "texture upload", 0x77), draw()];
        let out = compare(&host, &stream, method, op);
        assert_eq!(out.differences.len(), 1);
        assert_eq!(out.differences[0].kind, "draw: a texture upload on one side only");
    }

    /// A table made for the draw stands for the title records it was made
    /// from: each side's own place compares equal when both were made from
    /// the same records, and differs when the title rewrote them between the
    /// two moments; untold (the one-to-one matching of the place) the first
    /// meeting passes whatever the records were.
    #[test]
    fn a_table_made_for_the_draw_compares_by_its_records() {
        let made = |place: u64, records: Option<u64>| {
            let mut c = Call { slot: 0, words: vec![0, 1, 0, place], ids: 1 << 3, own: None };
            if let Some(records) = records {
                assert!(apply_one(&mut c, Named::WordAs { index: 3, title: records }));
                assert_eq!(c.ids, 0, "compared as a value");
            }
            Entry::Host(c)
        };
        let host = [title(0), made(5, Some(0xaa))];
        assert!(compare(&host, &[title(0), made(9, Some(0xaa))], method, op).differences.is_empty());
        assert_eq!(compare(&host, &[title(0), made(9, Some(0xab))], method, op).differences.len(), 1, "rewritten records");
        let untold = [title(0), made(5, None)];
        assert!(compare(&untold, &[title(0), made(9, None)], method, op).differences.is_empty(), "the place's first meeting");
    }

    /// A texture whose upload the prelude decides is told with no host call
    /// (`told_own`: a call of slot `u16::MAX` that carries only the mark):
    /// both sides telling the same texture compare equal and count no host
    /// call; one side only, or another texture, is the difference it was.
    #[test]
    fn a_texture_decided_at_submission_is_compared_by_its_mark_alone() {
        let told = |title: u64| Entry::Host(Call { slot: u16::MAX, words: Vec::new(), ids: 0, own: Some(("texture upload", title)) });
        let draw = || call(0, &[3, 1], 0);
        let host = [title(0), told(0x77), draw()];
        let out = compare(&host, &[title(0), told(0x77), draw()], method, op);
        assert_eq!(out.differences.len(), 0, "{out:?}");
        assert_eq!(out.host_calls, [1, 1], "the mark is no host call");
        let out = compare(&host, &[title(0), draw()], method, op);
        assert_eq!(out.differences.len(), 1);
        assert_eq!(out.differences[0].kind, "draw: a texture upload on one side only");
        let out = compare(&host, &[title(0), told(0x78), draw()], method, op);
        assert_eq!(out.differences.len(), 1, "another texture: {out:?}");
    }
}
