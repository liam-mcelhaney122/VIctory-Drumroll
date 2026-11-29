//! Which form a title list is recorded in, chosen at each of its resets
//! (`VICTORY_HOST_LISTS`, plan section P stage C, step C0): into the stream
//! ([`super::thin`], as with `VICTORY_THIN=1` alone), or straight onto its
//! host list on the title's own recording thread (the host form), or both ways
//! for the oracle ([`super::oracle`]). A submission may hold lists of both
//! forms, in the title's order: a host list goes into the line of submissions
//! as a recording that is finished (`thin::submitted`).
//!
//! Also here: the census of the title's list calls by method, kind of list and
//! pass (`VICTORY_LIST_CENSUS=1`), and the counts stage C's condition is read
//! by (lists replayed by our list threads, lists that were host lists at
//! submission, lists without a recording).
//!
//! `VICTORY_HOST_LISTS` unset: nothing here is asked at a reset, and the
//! census is off unless asked for itself.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use crate::object::This;

/// The form a title list's recording is in (its method table).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub(crate) enum Form {
    /// The direct methods (`LIST_FUNCTIONS`): lists made while there is no
    /// stream, and lists of ours.
    #[default]
    Direct,
    /// Written down, run later by our list threads.
    Stream,
    /// Onto its host list, on the title's thread, through the host form's
    /// methods (the direct ones, counted).
    Host,
    /// Onto its host list (which is submitted) and into the stream (run and
    /// thrown away), for the oracle.
    Both,
}

/// Which side of a list recorded both ways.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Side {
    Host = 0,
    Stream = 1,
}

/// What the selection says of a list.
#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) struct Selection {
    all: bool,
    kinds: Vec<u32>,
    passes: Vec<usize>,
    not_kinds: Vec<u32>,
    not_passes: Vec<usize>,
}

/// Sets of the title's passes by kind for `set=<name>` (build 1.0.2.1: the
/// functions at the pass records' +0x8, read in the image by
/// `re_notes/passkinds.md` 3, ids in brackets), so that a run can fix a set
/// for a whole film in the order stage C takes them.
pub(crate) const SETS: [(&str, &[usize]); 5] = [
    // Local-light shadow faces (21), depth pre-pass (65), sun cascades
    // (23-26), the depth-only pass after them (48).
    ("depth", &[0x657280, 0x1353d40, 0x111c540, 0x132b9a0]),
    // The scene view's G-buffer buckets (69, 67, 76, 70, 75, 73, 71, 77, 68)
    // and the two bucket passes with no entries (67).
    ("gbuffer", &[0xdc0120, 0xfd2d80, 0xf08d20, 0xdc05c0, 0xe50c80, 0xd606a0, 0xd8b440, 0xec9f30, 0xd85520, 0xfc5720, 0xc4b6c0]),
    // The rest of the scene group: colour passes binding other sets (74, 79,
    // 81), set-up passes (72, 80, 67's empty one), its compute (66, 82).
    ("scene", &[0x11ce190, 0x1191bf0, 0xd01b10, 0x96a610, 0x7e5be0, 0x7e8bf0, 0xcef7e0, 0xc4ce50]),
    // The two mixed passes: copies, queries (1 only), compute indirect at
    // volume, many lists a job (1, 11).
    ("mixed", &[0x15b4aa0, 0x1258ad0]),
    // Passes with tables and no draws in the draw census (83-85 and 88, 78
    // and 37, 36, 58).
    ("compute", &[0x47df60, 0x93cd10, 0xd3ac60, 0xc02530]),
];

impl Selection {
    /// `VICTORY_HOST_LISTS`: terms between commas, `all`, `kind=<n>` (the
    /// list's type: 0 direct, 2 compute, 3 copy), `pass=<offset>` (lists
    /// recorded inside the title's pass whose function is at `title+<offset>`,
    /// hex with or without `0x`), `set=<name>` (the passes of [`SETS`]), and
    /// any of the last three after `!` to leave lists out. Empty: none.
    pub(crate) fn parse(text: &str) -> Result<Selection, String> {
        let mut s = Selection::default();
        for term in text.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            let (not, term) = match term.strip_prefix('!') {
                Some(rest) => (true, rest.trim()),
                None => (false, term),
            };
            if term == "all" && !not {
                s.all = true;
                continue;
            }
            let Some((key, value)) = term.split_once('=') else {
                return Err(format!("'{term}' is not all, kind=<n> or pass=<offset>"));
            };
            match key.trim() {
                "kind" => {
                    let kind: u32 = value.trim().parse().map_err(|_| format!("'{value}' is not a list kind"))?;
                    if not { s.not_kinds.push(kind) } else { s.kinds.push(kind) }
                }
                "pass" => {
                    let v = value.trim();
                    let hex = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")).unwrap_or(v);
                    let at = usize::from_str_radix(hex, 16).map_err(|_| format!("'{value}' is not an offset"))?;
                    if not { s.not_passes.push(at) } else { s.passes.push(at) }
                }
                "set" => {
                    let name = value.trim();
                    let Some((_, passes)) = SETS.iter().find(|(n, _)| *n == name) else {
                        return Err(format!("'{name}' is not a set of passes"));
                    };
                    if not { s.not_passes.extend_from_slice(passes) } else { s.passes.extend_from_slice(passes) }
                }
                other => return Err(format!("'{other}' is not kind, pass or set")),
            }
        }
        Ok(s)
    }

    /// Whether any list is chosen.
    pub(crate) fn any(&self) -> bool {
        self.all || !self.kinds.is_empty() || !self.passes.is_empty()
    }

    /// Whether a pass decides anything.
    pub(crate) fn names_passes(&self) -> bool {
        !self.passes.is_empty() || !self.not_passes.is_empty()
    }

    /// Whether a list of `kind`, recorded inside pass `pass` (its function's
    /// offset; none if it is not known), is a host list. Where the selection
    /// names passes and the pass is not known, the list stays in the stream.
    pub(crate) fn picks(&self, kind: u32, pass: Option<usize>) -> bool {
        if self.names_passes() && pass.is_none() {
            return false;
        }
        let named = |p: &[usize]| pass.is_some_and(|at| p.contains(&at));
        let chosen = self.all || self.kinds.contains(&kind) || named(&self.passes);
        chosen && !self.not_kinds.contains(&kind) && !named(&self.not_passes)
    }
}

fn selection() -> Option<&'static Selection> {
    static SELECTION: OnceLock<Option<Selection>> = OnceLock::new();
    SELECTION
        .get_or_init(|| {
            let text = std::env::var("VICTORY_HOST_LISTS").ok()?;
            match Selection::parse(&text) {
                Ok(s) if s.any() => {
                    tracing::info!(selection = ?s, "title lists recorded as host lists on the title's threads where chosen (VICTORY_HOST_LISTS)");
                    Some(s)
                }
                Ok(_) => None,
                Err(e) => {
                    tracing::warn!(%e, "VICTORY_HOST_LISTS is not understood: every list stays in the stream");
                    None
                }
            }
        })
        .as_ref()
}

/// Whether lists are chosen a form at their resets: `VICTORY_HOST_LISTS`
/// names some, and the stream is on (without it every list is a host list
/// already).
pub(crate) fn active() -> bool {
    static WARNED: std::sync::Once = std::sync::Once::new();
    let Some(_) = selection() else { return false };
    if super::thin::on() {
        return true;
    }
    WARNED.call_once(|| tracing::warn!("VICTORY_HOST_LISTS needs VICTORY_THIN=1 (the stream it chooses against): nothing chosen"));
    false
}

/// Every how many host lists one is recorded both ways
/// (`VICTORY_HOST_LISTS_ORACLE=<n>`; needs a diagnostics build).
fn oracle_every() -> Option<u64> {
    static EVERY: OnceLock<Option<u64>> = OnceLock::new();
    *EVERY.get_or_init(|| {
        let n: u64 = std::env::var("VICTORY_HOST_LISTS_ORACLE").ok()?.trim().parse().ok()?;
        if n == 0 {
            return None;
        }
        if !super::oracle::possible() {
            tracing::warn!("VICTORY_HOST_LISTS_ORACLE needs a diagnostics build: no list is recorded both ways");
            return None;
        }
        tracing::info!(every = n, "every n-th host list is recorded both ways and their host calls compared (VICTORY_HOST_LISTS_ORACLE)");
        Some(n)
    })
}

/// The form of a list of `kind` reset inside pass `pass` (with [`active`]).
pub(crate) fn choose(kind: u32, pass: Option<usize>) -> Form {
    static CHOSEN: AtomicU64 = AtomicU64::new(0);
    let Some(s) = selection() else { return Form::Stream };
    if !s.picks(kind, pass) {
        return Form::Stream;
    }
    match oracle_every() {
        Some(n) if CHOSEN.fetch_add(1, Relaxed) % n == 0 => Form::Both,
        _ => Form::Host,
    }
}

// ---- the title's pass -------------------------------------------------------

/// Where the title's worker job keeps what it runs (build 1.0.2.1, read in the
/// image): job `title+0x43c4370` stores the pass record at offset 0x10e8 of
/// the title's thread-local block (`4c 89 b1 e8 10 00 00` at +0x43c4398,
/// `mov [rcx+0x10e8], r14`, r14 = the record) and its context at 0x12a8
/// (`48 8d 80 a8 12 00 00` at +0x43c43be, then `mov [rax], rdi`); the context
/// is set back to zero at the job's end, the pass is not. The pass runs as
/// `title+0x43c3890`: `8b 51 18 48 8b 41 08 48 8b 49 10 48 ff e0`, a jump to
/// the record's +0x8 with its +0x10 and +0x18 as arguments. So a list reset
/// inside a job belongs to the pass whose function is the record's +0x8.
mod title {
    pub(super) const PASS: usize = 0x10e8;
    pub(super) const CONTEXT: usize = 0x12a8;
    /// The block's bytes these need (the image's TLS template is 0x1480).
    pub(super) const BLOCK: usize = 0x12b0;
    pub(super) const RECORD_FUNCTION: usize = 0x8;
    /// The job's generation in its context (`inc dword [rdi+0x12194]` at
    /// +0x43c4466, rdi = the context, before the open at +0x4e8a350).
    pub(super) const GENERATION: usize = 0x12194;
    pub(super) const CHECKS: [(usize, &[u8]); 4] = [
        (0x43c4466, &[0xff, 0x87, 0x94, 0x21, 0x01, 0x00]),
        (0x43c4398, &[0x4c, 0x89, 0xb1, 0xe8, 0x10, 0x00, 0x00]),
        (0x43c43be, &[0x48, 0x8d, 0x80, 0xa8, 0x12, 0x00, 0x00]),
        (0x43c3890, &[0x8b, 0x51, 0x18, 0x48, 0x8b, 0x41, 0x08, 0x48, 0x8b, 0x49, 0x10, 0x48, 0xff, 0xe0]),
    ];
}

/// Whether the pass can be read: the image is the one the offsets were read
/// in (its bytes there), and its thread-local block is known and large
/// enough. Decided once, said once.
fn pass_readable() -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(|| {
        let Some((base, size)) = crate::callers::title() else {
            tracing::warn!("the title's pass cannot be read (its image is not known): lists by pass stay in the stream");
            return false;
        };
        for (at, bytes) in title::CHECKS {
            if at + bytes.len() > size {
                tracing::warn!(at = format_args!("title+{at:#x}"), "the title's pass cannot be read (the image is smaller): lists by pass stay in the stream");
                return false;
            }
            // SAFETY: inside the mapped image, whose code is readable.
            let found = unsafe { std::slice::from_raw_parts((base + at) as *const u8, bytes.len()) };
            if found != bytes {
                tracing::warn!(
                    at = format_args!("title+{at:#x}"),
                    found = ?found,
                    "the title's pass cannot be read (its job's code is not that of build 1.0.2.1): lists by pass stay in the stream"
                );
                return false;
            }
        }
        match crate::callers::title_tls_size() {
            Some(len) if len >= title::BLOCK => {}
            other => {
                tracing::warn!(size = ?other, "the title's pass cannot be read (its thread-local block is not known or too small): lists by pass stay in the stream");
                return false;
            }
        }
        tracing::info!("the title's pass is read at list resets (title TLS +0x10e8 inside a job, checked bytes of build 1.0.2.1)");
        true
    })
}

thread_local! {
    /// The job this thread last reset a list in (context, generation) and
    /// how many lists it reset in it.
    static JOB: std::cell::Cell<(usize, u32, u32)> = const { std::cell::Cell::new((0, 0, 0)) };
}

/// Contexts whose generation word was found readable.
static CONTEXTS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// The place of the list reset now among the lists reset in the same job
/// (0 for the first): one job closes and takes lists at tag changes and size
/// flushes (`re_notes/passkinds.md` 8.3). None outside a job or where the pass
/// cannot be read.
pub(crate) fn fragment_now() -> Option<u32> {
    if !pass_readable() {
        return None;
    }
    let block = crate::callers::title_tls_block()?;
    // SAFETY: as in `pass_now`.
    let context = unsafe { ((block + title::CONTEXT) as *const usize).read() };
    if context == 0 {
        return None;
    }
    let known = CONTEXTS.lock().unwrap_or_else(|e| e.into_inner()).contains(&context);
    if !known {
        if !readable(context + title::GENERATION, 4) {
            return None;
        }
        let mut contexts = CONTEXTS.lock().unwrap_or_else(|e| e.into_inner());
        if contexts.len() < RECORDS_MOST {
            contexts.push(context);
        }
    }
    // SAFETY: committed, readable memory (above), the title's own word.
    let generation = unsafe { ((context + title::GENERATION) as *const u32).read_volatile() };
    let (c, g, n) = JOB.get();
    let n = if (c, g) == (context, generation) { n + 1 } else { 0 };
    JOB.set((context, generation, n));
    Some(n)
}

/// Whether `len` bytes at `at` are committed memory that may be read.
fn readable(at: usize, len: usize) -> bool {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery};
    // SAFETY: plain data the query fills in.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a query of an address.
    let n = unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
    let end = info.BaseAddress as usize + info.RegionSize;
    n != 0 && info.State == MEM_COMMIT && info.Protect & (PAGE_GUARD | PAGE_NOACCESS) == 0 && info.Protect != 0 && at + len <= end
}

/// Pass records seen, with their function's offset in the image (none if the
/// record did not hold one there).
static RECORDS: Mutex<Vec<(usize, Option<usize>)>> = Mutex::new(Vec::new());
/// The most records kept (the title has a few dozen passes).
const RECORDS_MOST: usize = 4096;

/// The pass this thread runs now, as its function's offset in the image:
/// none outside the title's worker job, where the pass cannot be read, or
/// where what is read is not plausible (a record that is not readable memory,
/// a function outside the image).
pub(crate) fn pass_now() -> Option<usize> {
    if !pass_readable() {
        return None;
    }
    let block = crate::callers::title_tls_block()?;
    // SAFETY: the title's thread-local block of this thread, at least
    // `title::BLOCK` bytes (`pass_readable`).
    let (context, record) = unsafe {
        (((block + title::CONTEXT) as *const usize).read(), ((block + title::PASS) as *const usize).read())
    };
    if context == 0 || record == 0 {
        return None;
    }
    {
        let records = RECORDS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&(_, at)) = records.iter().find(|(r, _)| *r == record) {
            return at;
        }
    }
    let at = read_function(record);
    let mut records = RECORDS.lock().unwrap_or_else(|e| e.into_inner());
    if records.len() < RECORDS_MOST {
        records.push((record, at));
    }
    at
}

/// The function a pass record names, as an offset in the image, if the
/// record is readable memory and the function lies in the image.
fn read_function(record: usize) -> Option<usize> {
    let at = record.checked_add(title::RECORD_FUNCTION)?;
    if !readable(at, 8) {
        return None;
    }
    // SAFETY: committed, readable memory (above).
    let function = unsafe { (at as *const usize).read_unaligned() };
    crate::callers::in_title(function)
}

/// Passes given a place in the census: their functions' offsets (place 0 is
/// "none known").
static PASSES: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// Places in the census for passes; the last is for the rest.
pub(crate) const PASS_PLACES: usize = 64;

/// The census's place for `pass`.
pub(crate) fn pass_place(pass: Option<usize>) -> u8 {
    let Some(at) = pass else { return 0 };
    let mut passes = PASSES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = passes.iter().position(|&p| p == at) {
        return i as u8 + 1;
    }
    if passes.len() + 2 < PASS_PLACES {
        passes.push(at);
        return passes.len() as u8;
    }
    (PASS_PLACES - 1) as u8
}

fn pass_name(place: usize) -> String {
    match place {
        0 => "none known".to_owned(),
        p if p == PASS_PLACES - 1 => "others".to_owned(),
        p => PASSES.lock().unwrap_or_else(|e| e.into_inner()).get(p - 1).map_or("?".to_owned(), |at| format!("title+{at:#x}")),
    }
}

/// What a list's recording is chosen and counted by: its kind, its pass's
/// place in the census, and the case of the oracle it is part of.
#[derive(Default)]
pub(crate) struct Who {
    pub(crate) kind: u32,
    pub(crate) pass: u8,
    pub(crate) case: Option<std::sync::Arc<super::oracle::Case>>,
}

impl Who {
    /// Of a recording begun now on this thread: the pass is read only where
    /// something asks for it (the census, or a selection by pass).
    pub(crate) fn now(kind: u32) -> Who {
        let wanted = census_on() || selection().is_some_and(Selection::names_passes);
        Who { kind, pass: if wanted { pass_place(pass_now()) } else { 0 }, case: None }
    }
}

// ---- the census -------------------------------------------------------------

/// Whether the census of list calls is kept (`VICTORY_LIST_CENSUS=1`).
pub(crate) fn census_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_LIST_CENSUS"))
}

/// The census's forms: calls made on host lists on the title's threads, and
/// calls of the stream run on our list threads.
pub(crate) const HOST: usize = 0;
pub(crate) const STREAM: usize = 1;
const FORMS: usize = 2;
const OPS: usize = super::thin::OPS;
/// Kinds of lists: 0 to 3 as D3D12's, 4 for any other.
const KINDS: usize = 5;

/// Calls and clock ticks, by form, op and kind; by form and pass; and the
/// ops touched since the last flush.
#[derive(Clone)]
struct Tally {
    calls: [[[u64; KINDS]; OPS]; FORMS],
    ticks: [[[u64; KINDS]; OPS]; FORMS],
    pass_calls: [[u64; PASS_PLACES]; FORMS],
    pass_ticks: [[u64; PASS_PLACES]; FORMS],
    touched: [u64; FORMS],
    passes_touched: [u64; FORMS],
}

impl Default for Tally {
    fn default() -> Self {
        Tally {
            calls: [[[0; KINDS]; OPS]; FORMS],
            ticks: [[[0; KINDS]; OPS]; FORMS],
            pass_calls: [[0; PASS_PLACES]; FORMS],
            pass_ticks: [[0; PASS_PLACES]; FORMS],
            touched: [0; FORMS],
            passes_touched: [0; FORMS],
        }
    }
}

const _: () = assert!(OPS <= 64, "the census marks ops in a word");

impl Tally {
    fn add(&mut self, form: usize, op: usize, kind: usize, pass: usize, ticks: u64) {
        self.calls[form][op][kind] += 1;
        self.ticks[form][op][kind] += ticks;
        self.pass_calls[form][pass] += 1;
        self.pass_ticks[form][pass] += ticks;
        self.touched[form] |= 1 << op;
        self.passes_touched[form] |= 1 << pass;
    }

    /// Moves what it holds into `into` (only what was touched).
    fn drain_into(&mut self, into: &mut Tally) {
        for form in 0..FORMS {
            let mut ops = std::mem::take(&mut self.touched[form]);
            while ops != 0 {
                let op = ops.trailing_zeros() as usize;
                ops &= ops - 1;
                for kind in 0..KINDS {
                    into.calls[form][op][kind] += std::mem::take(&mut self.calls[form][op][kind]);
                    into.ticks[form][op][kind] += std::mem::take(&mut self.ticks[form][op][kind]);
                }
            }
            let mut passes = std::mem::take(&mut self.passes_touched[form]);
            while passes != 0 {
                let p = passes.trailing_zeros() as usize;
                passes &= passes - 1;
                into.pass_calls[form][p] += std::mem::take(&mut self.pass_calls[form][p]);
                into.pass_ticks[form][p] += std::mem::take(&mut self.pass_ticks[form][p]);
            }
        }
    }
}

thread_local! {
    static LOCAL: RefCell<Box<Tally>> = RefCell::new(Box::default());
}
static GLOBAL: Mutex<Option<Box<Tally>>> = Mutex::new(None);
/// Lists whose calls were counted, by form, since the last line.
static LISTS: [AtomicU64; FORMS] = [const { AtomicU64::new(0) }; FORMS];

/// The processor's time-stamp counter (constant rate on this machine's
/// processor, checked against the system's clock at every line).
#[inline]
pub(crate) fn tick() -> u64 {
    // SAFETY: reads the time-stamp counter.
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// One call of `op` in `form` on a list of `kind` in pass place `pass`.
#[inline]
pub(crate) fn counted(form: usize, op: u64, kind: u32, pass: u8, ticks: u64) {
    let op = (op as usize).min(OPS - 1);
    let kind = (kind as usize).min(KINDS - 1);
    let pass = (pass as usize).min(PASS_PLACES - 1);
    LOCAL.with(|l| l.borrow_mut().add(form, op, kind, pass, ticks));
}

/// What this thread counted goes where the line reads it (at a list's close
/// and at the end of a piece of stream).
pub(crate) fn flush() {
    LOCAL.with(|l| {
        let mut local = l.borrow_mut();
        let mut global = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        local.drain_into(global.get_or_insert_with(Box::default));
    });
}

/// A list of `form` was closed (counted for the line).
pub(crate) fn list_closed(form: usize) {
    LISTS[form].fetch_add(1, Relaxed);
}

// ---- stage C's counts -------------------------------------------------------

/// Since the start: lists submitted as recordings of the stream (replayed by
/// our list threads), lists submitted as host lists, and lists submitted
/// without a recording (left out of their submission).
static SUBMITTED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Since the start: lists chosen to be host lists that stayed in the stream
/// for want of a host list (`list::reset_title`, `list::new_list`).
static STAYED: AtomicU64 = AtomicU64::new(0);

/// A list chosen to be a host list stays in the stream: no host list.
pub(crate) fn stayed_in_stream() {
    STAYED.fetch_add(1, Relaxed);
}

/// Since the start: submissions of which every list was left out
/// ([`missing`]): nothing of them reached the line.
static EMPTY: AtomicU64 = AtomicU64::new(0);

/// A submission with lists was left out whole (`queue::behind::submit`).
pub(crate) fn submission_left_out(lists: usize) {
    let n = EMPTY.fetch_add(1, Relaxed);
    if n < 16 || n % 1000 == 0 {
        tracing::error!(lists, left_out = n + 1, "a submission is left out whole: none of its lists had anything to run");
    }
}
const REPLAYED: usize = 0;
const HOST_LISTS: usize = 1;
const MISSING: usize = 2;

/// Stage C's counts since the start, for whoever reads them (the
/// port-conditions line): lists replayed by our list threads, lists that
/// were host lists at submission, lists left out for want of a recording.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StageC {
    pub(crate) replayed: u64,
    pub(crate) host_lists: u64,
    pub(crate) missing: u64,
}

pub(crate) fn stage_c() -> StageC {
    StageC {
        replayed: SUBMITTED[REPLAYED].load(Relaxed),
        host_lists: SUBMITTED[HOST_LISTS].load(Relaxed),
        missing: SUBMITTED[MISSING].load(Relaxed),
    }
}

/// A stream recording was submitted.
pub(crate) fn submitted_stream() {
    SUBMITTED[REPLAYED].fetch_add(1, Relaxed);
}

/// A host list was submitted.
pub(crate) fn submitted_host() {
    SUBMITTED[HOST_LISTS].fetch_add(1, Relaxed);
    crate::portline::add(crate::portline::Fig::HostListsSubmitted, 1);
}

/// List `list` of `kind` was submitted with nothing to run: left out, as
/// before, but counted and named (the first 16, then every 1,000th).
pub(crate) fn missing(list: This, kind: u32, why: &str) {
    let n = SUBMITTED[MISSING].fetch_add(1, Relaxed);
    if n < 16 || n % 1000 == 0 {
        tracing::error!(?list, kind, missing = n + 1, "a submitted list is left out: {why}");
    }
}

// ---- the line ---------------------------------------------------------------

/// The clock's ticks a second, from the last line to this one.
fn ticks_a_second() -> f64 {
    static LAST: Mutex<Option<(std::time::Instant, u64)>> = Mutex::new(None);
    let now = (std::time::Instant::now(), tick());
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let rate = match *last {
        Some((t, k)) if now.0 > t => now.1.wrapping_sub(k) as f64 / (now.0 - t).as_secs_f64(),
        _ => 0.0,
    };
    *last = Some(now);
    rate
}

/// The census's line and stage C's counts, per frame (from the frame-rate
/// line, once a second).
pub(crate) fn line(frames: f64) {
    static BEFORE: Mutex<StageC> = Mutex::new(StageC { replayed: 0, host_lists: 0, missing: 0 });
    let now = stage_c();
    let was = std::mem::replace(&mut *BEFORE.lock().unwrap_or_else(|e| e.into_inner()), now);
    let rate = ticks_a_second();
    let frames = frames.max(1e-9);
    // Textures of host lists brought up to date at submission
    // (`crate::texture::Late`), per frame.
    static LATE_BEFORE: Mutex<[u64; 4]> = Mutex::new([0; 4]);
    let late = crate::texture::late_counts();
    let late_was = std::mem::replace(&mut *LATE_BEFORE.lock().unwrap_or_else(|e| e.into_inner()), late);
    let late: [f64; 4] = std::array::from_fn(|i| late[i].saturating_sub(late_was[i]) as f64 / frames);
    static STAYED_BEFORE: AtomicU64 = AtomicU64::new(0);
    let stayed = STAYED.load(Relaxed);
    let stayed_frame = stayed.saturating_sub(STAYED_BEFORE.swap(stayed, Relaxed)) as f64 / frames;
    let stage = format!(
        "lists replayed by list threads {:.1}, host lists at submission {:.1}, left out without a recording {:.2} (submissions left out whole since the start {}), chosen but kept in the stream {:.2}; textures of host lists decided at submission {:.1} (copied {:.1}, held {:.1}), at the bind {:.2}",
        (now.replayed - was.replayed) as f64 / frames,
        (now.host_lists - was.host_lists) as f64 / frames,
        (now.missing - was.missing) as f64 / frames,
        EMPTY.load(Relaxed),
        stayed_frame,
        late[0],
        late[1],
        late[2],
        late[3],
    );
    // The oracle's, every fifth line.
    static LINES: AtomicU64 = AtomicU64::new(0);
    if oracle_every().is_some() && LINES.fetch_add(1, Relaxed) % 5 == 0 {
        super::oracle::line();
    }
    if !census_on() {
        if active() {
            tracing::info!("title lists per frame (VICTORY_HOST_LISTS): {stage}");
        }
        return;
    }
    let Some(t) = GLOBAL.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        tracing::info!("list calls per frame (VICTORY_LIST_CENSUS): none counted; {stage}");
        return;
    };
    let lists: Vec<f64> = LISTS.iter().map(|l| l.swap(0, Relaxed) as f64 / frames).collect();
    tracing::info!("{}", render(&t, rate, frames, &lists, &stage));
}

/// The line's text (pure: tests).
fn render(t: &Tally, rate: f64, frames: f64, lists: &[f64], stage: &str) -> String {
    let ms = |ticks: u64| if rate > 0.0 { ticks as f64 / rate * 1e3 / frames } else { 0.0 };
    let mut text = String::from("list calls per frame (VICTORY_LIST_CENSUS):");
    for (form, name) in [(HOST, "host lists, title's threads"), (STREAM, "stream, list threads")] {
        let calls: u64 = t.calls[form].iter().flatten().sum();
        let ticks: u64 = t.ticks[form].iter().flatten().sum();
        text += &format!(" {name}: {:.0} calls {:.2} ms in {:.1} lists", calls as f64 / frames, ms(ticks), lists[form]);
        let by_kind: Vec<String> = (0..KINDS)
            .filter_map(|k| {
                let c: u64 = t.calls[form].iter().map(|o| o[k]).sum();
                let k_ticks: u64 = t.ticks[form].iter().map(|o| o[k]).sum();
                (c > 0).then(|| format!("kind {k} {:.0}/{:.2} ms", c as f64 / frames, ms(k_ticks)))
            })
            .collect();
        if !by_kind.is_empty() {
            text += &format!(" ({})", by_kind.join(", "));
        }
        let mut ops: Vec<(u64, u64, usize)> =
            (0..OPS).map(|o| (t.ticks[form][o].iter().sum(), t.calls[form][o].iter().sum(), o)).filter(|x| x.1 > 0).collect();
        ops.sort_by(|a, b| b.0.cmp(&a.0));
        let top: Vec<String> = ops
            .iter()
            .take(10)
            .map(|&(ticks, calls, o)| {
                let each = if rate > 0.0 { ticks as f64 / rate * 1e9 / calls as f64 } else { 0.0 };
                format!("{} {:.0} {:.2} ms {:.0} ns", super::thin::op_name(o as u64), calls as f64 / frames, ms(ticks), each)
            })
            .collect();
        if !top.is_empty() {
            text += &format!("; by method: {};", top.join(", "));
        }
    }
    let mut passes: Vec<(u64, usize)> =
        (0..PASS_PLACES).map(|p| (t.pass_ticks[HOST][p] + t.pass_ticks[STREAM][p], p)).filter(|x| x.0 > 0).collect();
    passes.sort_by(|a, b| b.0.cmp(&a.0));
    let top: Vec<String> = passes
        .iter()
        .take(12)
        .map(|&(_, p)| {
            format!(
                "{} host {:.0}/{:.2} ms stream {:.0}/{:.2} ms",
                pass_name(p),
                t.pass_calls[HOST][p] as f64 / frames,
                ms(t.pass_ticks[HOST][p]),
                t.pass_calls[STREAM][p] as f64 / frames,
                ms(t.pass_ticks[STREAM][p]),
            )
        })
        .collect();
    if !top.is_empty() {
        text += &format!(" by pass: {};", top.join(", "));
    }
    text + " " + stage
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_selection_reads_kinds_passes_and_what_is_left_out() {
        assert_eq!(Selection::parse("").unwrap(), Selection::default());
        assert!(!Selection::parse(" , ").unwrap().any());
        let s = Selection::parse("kind=0, pass=0x4e8a350,!pass=1234").unwrap();
        assert!(s.any() && s.names_passes());
        assert!(s.picks(0, Some(0x99)), "by kind");
        assert!(s.picks(2, Some(0x4e8a350)), "by pass");
        assert!(!s.picks(0, Some(0x1234)), "a pass left out wins");
        assert!(!s.picks(0, None), "the pass not known: the stream, where passes decide");
        assert!(!s.picks(3, Some(0x99)));
        let all = Selection::parse("all,!kind=2").unwrap();
        assert!(all.picks(0, None) && !all.picks(2, None) && !all.names_passes());
        assert!(Selection::parse("kinds=1").is_err());
        assert!(Selection::parse("kind=x").is_err());
        assert!(Selection::parse("pass=zz").is_err());
        assert!(Selection::parse("!all").is_err());
    }

    /// A set names its passes as `pass=` terms would, either way.
    #[test]
    fn a_set_names_its_passes() {
        let s = Selection::parse("set=depth").unwrap();
        assert_eq!(s, Selection::parse("pass=0x657280,pass=0x1353d40,pass=0x111c540,pass=0x132b9a0").unwrap());
        let s = Selection::parse("set=gbuffer,set=mixed,!pass=0x1258ad0").unwrap();
        assert!(s.picks(0, Some(0xdc0120)) && s.picks(2, Some(0x15b4aa0)));
        assert!(!s.picks(0, Some(0x1258ad0)), "left out");
        assert!(!s.picks(0, Some(0x657280)), "not named");
        assert!(Selection::parse("all,!set=compute").unwrap().names_passes());
        assert!(Selection::parse("set=nothing").is_err());
        // No pass in two sets.
        let mut seen = std::collections::BTreeSet::new();
        for (_, passes) in SETS {
            for p in passes {
                assert!(seen.insert(*p), "{p:#x} twice");
            }
        }
    }

    #[test]
    fn a_tally_moves_only_what_it_holds() {
        let mut a = Box::<Tally>::default();
        a.add(HOST, 3, 0, 1, 100);
        a.add(HOST, 3, 0, 1, 50);
        a.add(STREAM, 40, 4, 0, 7);
        let mut into = Box::<Tally>::default();
        a.drain_into(&mut into);
        assert_eq!((into.calls[HOST][3][0], into.ticks[HOST][3][0]), (2, 150));
        assert_eq!((into.calls[STREAM][40][4], into.pass_calls[STREAM][0], into.pass_ticks[HOST][1]), (1, 1, 150));
        assert_eq!(a.calls[HOST][3][0] + a.touched[HOST] + a.touched[STREAM], 0, "nothing left behind");
        a.add(HOST, 3, 0, 1, 1);
        a.drain_into(&mut into);
        assert_eq!(into.calls[HOST][3][0], 3);
    }

    #[test]
    fn the_line_gives_calls_and_time_per_frame_by_form_kind_and_method() {
        let mut t = Box::<Tally>::default();
        // 1,000 ticks a second: 500 ticks are 0.5 s, over 10 frames 50 ms a frame.
        for _ in 0..10 {
            t.add(HOST, 0, 0, 0, 50);
        }
        t.add(STREAM, 1, 2, 0, 1000);
        let text = render(&t, 1000.0, 10.0, &[1.0, 2.0], "stage");
        assert!(text.contains("host lists, title's threads: 1 calls 50.00 ms in 1.0 lists (kind 0 1/50.00 ms)"), "{text}");
        assert!(text.contains("stream, list threads: 0 calls 100.00 ms in 2.0 lists (kind 2 0/100.00 ms)"), "{text}");
        assert!(text.contains(&format!("{} 1 50.00 ms 50000000 ns", super::super::thin::op_name(0))), "{text}");
        assert!(text.ends_with(" stage"), "{text}");
    }
}
