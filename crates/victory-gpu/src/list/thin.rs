//! List calls that only write down their arguments (`VICTORY_THIN=1`); what
//! they mean is worked out by threads of ours, beside the title's.
//!
//! Why: the title makes 45,000 to 60,000 list calls a frame. Each was
//! translated inside the call, 3.5 us of it, 160 to 190 ms of processor time a
//! frame on the title's five recording threads; its own code between the calls
//! is a tenth of that. Nothing else of the title's frame could go on
//! meanwhile: recording took 55 of 65 ms, and behind it the card stood idle
//! for half the frame (timeline waits-3). On the console such a call writes a
//! few words into the list's memory and the card reads them when the list
//! runs. So it is here now: a call appends its arguments (and copies of what
//! they point at) to a stream of words; threads of ours run the stream, call
//! by call and in order, through the list methods there were before, on a list
//! of ours ([`Recording::back`]) that the title never sees. They begin while
//! the title still records (every [`CHUNK`] words are handed over), several
//! lists at a time. A submission goes into the line of submissions
//! (`crate::queue::behind`) as it was made, by the recordings' names; the
//! thread that serves the line goes on with it when they are translated.
//!
//! What may be looked at later than before, and why that is all right: all
//! that the card of the console looks at when the list runs (descriptor heaps,
//! constants, upload memory, indirect arguments): it must stay as it is until
//! the list has run, and no fence behind the list is set before. What D3D12
//! reads at the call is copied at the call: the arrays and structures passed,
//! and the render target and depth views, whose slots may be written again
//! right after. Objects named (pipelines, resources) must live until the list
//! has run; a recording the title resets or releases without submitting it is
//! not run any further.

use super::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use super::forms::{self, Form, Who};
use crate::descriptor::RtvRecord;
use crate::draw::{IndexView, VertexView};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::D3D12_VIEWPORT;

/// Words after which a stream is handed to the translating threads.
const CHUNK: usize = 1024;

/// Whether list calls are only written down (`VICTORY_THIN=1`; needs the line
/// of submissions, which it turns on).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        if !wanted() {
            return false;
        }
        // Decided once, at the first list made: say why it is off if it is
        // asked for (a run with no stream and no host lists otherwise looks
        // like one with them; `re_notes/hostlists1.md` 4).
        let (host, line) = (crate::host::host().is_some(), crate::queue::line_on());
        if !(host && line) {
            tracing::error!(host, line, "VICTORY_THIN=1 is asked for but off for the whole run: the host or the line of submissions was not up at the first list made");
            return false;
        }
        start();
        true
    })
}

/// Whether it is asked for.
pub(crate) fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_THIN").is_some_and(|v| v == "1"))
}

/// What a title list keeps: the recording being written and the words of it
/// not handed over yet.
#[derive(Default)]
pub(super) struct Front {
    recording: Option<Arc<Recording>>,
    words: Vec<u64>,
    closed: bool,
    submitted: bool,
}

impl Drop for Front {
    fn drop(&mut self) {
        self.leave();
    }
}

impl Front {
    /// Lets go of the recording there is: one never submitted is not run any
    /// further.
    fn leave(&mut self) {
        if let Some(recording) = self.recording.take()
            && !self.submitted
        {
            recording.abandoned.store(true, Release);
            // (A list recorded both ways whose stream is not run to its end
            // is not compared.)
            if let Some(case) = &recording.who.case {
                case.abort("its stream was let go of before it was run");
            }
        }
        self.words.clear();
    }

    /// Begins a recording, with `pipeline` bound.
    pub(super) fn begin(&mut self, who: Who, pipeline: This) {
        self.leave();
        self.recording = Some(Arc::new(Recording::new(who)));
        self.closed = false;
        self.submitted = false;
        self.put(RESET, &[pipeline as u64]);
    }

    #[inline]
    fn put(&mut self, op: u64, args: &[u64]) {
        if self.closed || self.recording.is_none() {
            return;
        }
        self.words.push(op | (args.len() as u64) << 16);
        self.words.extend_from_slice(args);
        if self.words.len() >= CHUNK {
            self.hand_over();
        }
    }

    /// [`Self::put`] of some words and then the bytes of some things.
    fn put_with(&mut self, op: u64, args: &[u64], blobs: &[&[u8]]) {
        if self.closed || self.recording.is_none() {
            return;
        }
        let at = self.words.len();
        self.words.push(0);
        self.words.extend_from_slice(args);
        for blob in blobs {
            let from = self.words.len();
            self.words.resize(from + blob.len().div_ceil(8), 0);
            // SAFETY: the words just made hold the bytes; plain data.
            unsafe {
                std::ptr::copy_nonoverlapping(blob.as_ptr(), self.words.as_mut_ptr().add(from).cast(), blob.len())
            };
        }
        let len = (self.words.len() - at - 1) as u64;
        self.words[at] = op | len << 16;
        if self.words.len() >= CHUNK {
            self.hand_over();
        }
    }

    fn hand_over(&mut self) {
        let Some(recording) = &self.recording else { return };
        if self.words.is_empty() {
            return;
        }
        let fresh = held(&WORDS).pop().unwrap_or_else(|| Vec::with_capacity(CHUNK + 256));
        let words = std::mem::replace(&mut self.words, fresh);
        CHUNKS.fetch_add(1, Relaxed);
        let schedule = {
            let mut inner = held(&recording.inner);
            inner.chunks.push_back(words);
            !std::mem::replace(&mut inner.scheduled, true)
        };
        if schedule {
            held(&READY).push_back(recording.clone());
            WORK.notify_one();
        }
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        self.put(CLOSE, &[]);
        self.closed = true;
        self.hand_over();
    }
}

/// Streams' memory to use again.
static WORDS: Mutex<Vec<Vec<u64>>> = Mutex::new(Vec::new());
/// Recordings with words to translate.
static READY: Mutex<VecDeque<Arc<Recording>>> = Mutex::new(VecDeque::new());
static WORK: Condvar = Condvar::new();
/// Lists of ours nobody uses, closed.
static BACKS: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// Since the last line of the log: streams handed over; calls translated and
/// the microseconds that took (all threads), recordings translated, and
/// recordings let go of in the middle.
static CHUNKS: AtomicU64 = AtomicU64::new(0);
static STATS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

fn held<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// One recording of a title list: what was written of it and not translated
/// yet, and the list of ours it goes to.
pub(crate) struct Recording {
    /// Its list's kind, its pass's place in the census, and the case of the
    /// oracle it is the stream of (`forms`).
    who: Who,
    inner: Mutex<Inner>,
    /// Translated to its end.
    done: AtomicBool,
    moved: Condvar,
    abandoned: AtomicBool,
}

#[derive(Default)]
struct Inner {
    chunks: VecDeque<Vec<u64>>,
    /// Streams translated (commands may name places in them until the end).
    kept: Vec<Vec<u64>>,
    /// It is among [`READY`] or being translated.
    scheduled: bool,
    /// The list of ours (0: none yet).
    back: usize,
    /// That list was closed by the stream.
    closed: bool,
}

impl Recording {
    fn new(who: Who) -> Self {
        Recording {
            who,
            inner: Mutex::default(),
            done: AtomicBool::new(false),
            moved: Condvar::new(),
            abandoned: AtomicBool::new(false),
        }
    }

    /// The recording of a host list submitted: finished, on list `back` of
    /// ours, which holds what the title's list recorded
    /// ([`super::hand_to_back`]).
    pub(crate) fn finished(kind: u32, back: This) -> Arc<Recording> {
        let inner = Inner { back: back as usize, closed: true, ..Default::default() };
        Arc::new(Recording {
            who: Who { kind, ..Default::default() },
            inner: Mutex::new(inner),
            done: AtomicBool::new(true),
            moved: Condvar::new(),
            abandoned: AtomicBool::new(false),
        })
    }

    pub(crate) fn done(&self) -> bool {
        self.done.load(Acquire)
    }

    /// Waits until it is translated.
    pub(crate) fn wait(&self) {
        let mut inner = held(&self.inner);
        while !self.done() {
            inner = self.moved.wait(inner).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// The list of ours it went to (null: it was never begun).
    pub(crate) fn back(&self) -> This {
        held(&self.inner).back as This
    }

    /// Translates what there is.
    fn run(&self) {
        loop {
            let (chunk, back) = {
                let mut inner = held(&self.inner);
                let Some(chunk) = inner.chunks.pop_front() else {
                    inner.scheduled = false;
                    return;
                };
                if inner.back == 0 {
                    inner.back = back_list(self.who.kind) as usize;
                }
                (chunk, inner.back as This)
            };
            let began = std::time::Instant::now();
            let (calls, closed) = translate(back, &chunk, || self.abandoned.load(Acquire), &self.who);
            STATS[0].fetch_add(calls, Relaxed);
            STATS[1].fetch_add(began.elapsed().as_micros() as u64, Relaxed);
            crate::portline::add(crate::portline::Fig::CallsReplayed, calls);
            let mut inner = held(&self.inner);
            inner.kept.push(chunk);
            if closed {
                inner.closed = true;
                let kept = std::mem::take(&mut inner.kept);
                self.done.store(true, Release);
                self.moved.notify_all();
                drop(inner);
                give_back(kept);
                STATS[2].fetch_add(1, Relaxed);
                crate::portline::add(crate::portline::Fig::ListsReplayed, 1);
                crate::queue::line_moved();
            }
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let inner = self.inner.get_mut().unwrap_or_else(|e| e.into_inner());
        give_back(inner.chunks.drain(..).chain(std::mem::take(&mut inner.kept)).collect());
        if inner.back != 0 {
            if !inner.closed {
                // Left in the middle.
                STATS[3].fetch_add(1, Relaxed);
                super::close(inner.back as This);
            }
            let mut backs = held(&BACKS);
            if backs.len() < parked_most() {
                backs.push(inner.back);
            } else {
                drop(backs);
                super::park_host(inner.back as This);
            }
        }
    }
}

fn give_back(streams: Vec<Vec<u64>>) {
    let mut words = held(&WORDS);
    for mut s in streams {
        if words.len() < 1024 && s.capacity() <= 16 * CHUNK {
            s.clear();
            words.push(s);
        }
    }
}

/// For the memory line: lists of ours parked, each with a host list.
#[cfg(feature = "diagnostics")]
pub(crate) fn parked() -> usize {
    held(&BACKS).len()
}

/// The most lists of ours kept parked: each holds a host list with its
/// allocators (2-3 MB of the PC's memory shared with the card, PR #92), and
/// nothing bounded them. 128 with the default `VICTORY_MEMORY_PROFILE`
/// (half the 256 lists that may be in the air, `VICTORY_LATE_WAIT_LISTS`;
/// a list made past them takes its host list from the pool), none with 64.
fn parked_most() -> usize {
    crate::memprofile::pick(128, usize::MAX)
}

/// A list of ours, closed.
pub(super) fn back_list(kind: u32) -> This {
    if let Some(back) = held(&BACKS).pop() {
        // SAFETY: a list of ours nobody uses.
        unsafe { (*(back as *mut List)).kind = kind };
        return back as This;
    }
    let list: This = Box::into_raw(super::boxed(kind, std::ptr::null(), false)).cast_const().cast();
    super::close(list);
    list
}

/// Threads that translate lists (`VICTORY_THIN_THREADS`, 1 to 32): by
/// default a third of the logical processors, 2 to 8. That is the eight
/// this was tuned with on 24 (an i9-12900K); a 6-core PC with 12 gets 4,
/// beside the title's five recording threads and its submitting thread.
fn thin_threads(asked: Option<&str>, processors: usize) -> usize {
    match asked.and_then(|v| v.trim().parse::<usize>().ok()) {
        Some(n) => n.clamp(1, 32),
        None => (processors / 3).clamp(2, 8),
    }
}

#[cfg(test)]
mod thread_count_tests {
    #[test]
    fn translators_follow_the_machine_or_the_switch() {
        use super::thin_threads;
        assert_eq!(thin_threads(None, 24), 8, "as tuned");
        assert_eq!(thin_threads(None, 32), 8);
        assert_eq!(thin_threads(None, 12), 4);
        assert_eq!(thin_threads(None, 4), 2);
        assert_eq!(thin_threads(Some("6"), 12), 6);
        assert_eq!(thin_threads(Some("99"), 12), 32);
    }
}

fn start() {
    let threads = thin_threads(
        std::env::var("VICTORY_THIN_THREADS").ok().as_deref(),
        std::thread::available_parallelism().map_or(8, |n| n.get()),
    );
    for i in 0..threads {
        let worker = move || {
            crate::cores::keep_many_on_fast_cores("victory-list");
            crate::queue::no_drain_here();
            loop {
                let recording = {
                    let mut ready = held(&READY);
                    loop {
                        match ready.pop_front() {
                            Some(r) => break r,
                            None => ready = WORK.wait(ready).unwrap_or_else(|e| e.into_inner()),
                        }
                    }
                };
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| recording.run())).is_err() {
                    crate::host::fail(format_args!("a thread that translates lists panicked"));
                }
            }
        };
        if let Err(e) = std::thread::Builder::new().name(format!("victory-list-{i}")).spawn(worker) {
            tracing::warn!(error = %e, "a thread less to translate lists");
        }
    }
    tracing::info!(threads, "list calls are written down and translated by threads of ours (VICTORY_THIN=1)");
}

/// The recordings of submitted lists, in the title's order: of a list in the
/// stream its recording; of a host list (`VICTORY_HOST_LISTS`) one that is
/// finished, holding what the list recorded ([`super::hand_to_back`]); a
/// list with neither is left out, as before, and counted and named
/// ([`forms::missing`]).
pub(crate) fn submitted(lists: &[This]) -> Arc<[Arc<Recording>]> {
    let mut recordings = Vec::with_capacity(lists.len());
    for &l in lists.iter().filter(|l| !l.is_null()) {
        // SAFETY: the title passes its lists, which nobody records into now.
        let list = unsafe { &mut *l.cast_mut().cast::<List>() };
        let kind = list.kind;
        match list.form {
            Form::Stream => {
                let front = &mut list.thin;
                front.close();
                front.submitted = true;
                match front.recording.clone() {
                    Some(r) => {
                        forms::submitted_stream();
                        recordings.push(r);
                    }
                    None => forms::missing(l, kind, "a list in the stream has no recording (it was not begun)"),
                }
            }
            Form::Host | Form::Both => {
                // (The stream of one recorded both ways is run to its end all
                // the same, and thrown away: `forms`.)
                list.thin.submitted = true;
                match super::hand_to_back(l) {
                    Some(back) => {
                        forms::submitted_host();
                        recordings.push(Recording::finished(kind, back));
                    }
                    None => forms::missing(l, kind, "a host list has no host list to submit"),
                }
            }
            Form::Direct if forms::active() => match super::hand_to_back(l) {
                Some(back) => {
                    forms::submitted_host();
                    recordings.push(Recording::finished(kind, back));
                }
                None => forms::missing(l, kind, "a list recorded directly has no host list to submit"),
            },
            Form::Direct => forms::missing(
                l,
                kind,
                "a list recorded directly (made before the stream was on) while the stream is on: its work is dropped",
            ),
        }
    }
    recordings.into()
}

/// For the frame-rate line.
pub(crate) fn line(frames: f64) {
    if !wanted() || !on() {
        return;
    }
    let s: Vec<f64> = STATS.iter().map(|s| s.swap(0, Relaxed) as f64 / frames).collect();
    tracing::info!(
        "list calls translated by threads of ours per frame (VICTORY_THIN): {:.0} in {:.1} ms (all threads), {:.1} lists, {:.1} pieces; left in the middle {:.2}",
        s[0],
        s[1] / 1000.0,
        s[2],
        CHUNKS.swap(0, Relaxed) as f64 / frames,
        s[3]
    );
}

#[inline]
fn front<'a>(this: This) -> &'a mut Front {
    // SAFETY: the title passes one of our lists; a list is recorded by one
    // thread at a time.
    unsafe { &mut (*this.cast_mut().cast::<List>()).thin }
}

/// An argument as a word.
trait Word: Copy {
    fn word(self) -> u64;
    fn unword(w: u64) -> Self;
}
macro_rules! words {
    ($($t:ty),*) => { $(impl Word for $t {
        #[inline]
        fn word(self) -> u64 { self as u64 }
        #[inline]
        fn unword(w: u64) -> Self { w as $t }
    })* };
}
words!(u8, u32, i32, u64, This);
impl Word for f32 {
    #[inline]
    fn word(self) -> u64 {
        u64::from(self.to_bits())
    }
    #[inline]
    fn unword(w: u64) -> Self {
        f32::from_bits(w as u32)
    }
}

/// The methods whose arguments are all plain values: the one the title calls,
/// and the call made of it later. (Rows of [`plain_rows`]; the same rows make
/// the host form's and the both-ways form's methods, [`host`] and [`both`].)
macro_rules! plain {
    ($($op:ident $name:ident = $was:path, ($($a:ident: $t:ty),*);)*) => {
        #[allow(clippy::upper_case_acronyms, non_camel_case_types)]
        #[repr(u64)]
        enum Plain { $($op),* , END }
        $(extern "system" fn $name(this: This $(, $a: $t)*) {
            front(this).put(Plain::$op as u64, &[$(Word::word($a)),*]);
        })*
        /// Whether `op` was one of them; done on `list`.
        #[inline]
        fn run_plain(op: u64, list: This, w: &[u64]) -> bool {
            match op {
                $(n if n == Plain::$op as u64 => {
                    let mut words = w.iter();
                    $(let $a: $t = Word::unword(words.next().copied().unwrap_or(0));)*
                    let _ = words;
                    $was(list $(, $a)*);
                })*
                _ => return false,
            }
            true
        }
        /// Their names, by op.
        const PLAIN_NAMES: &[&str] = &[$(stringify!($name)),*];
        /// The method each one's call is made with, by its name (tests).
        #[cfg(test)]
        const PLAIN_WAS: &[(&str, *const ())] = &[$((stringify!($name), $was as *const ())),*];
    };
}

/// The rows of [`plain`], handed to `$m` (paths from the crate's root: they
/// are read in modules of this one too).
macro_rules! plain_rows {
    ($m:ident) => {
        $m! {
            TOPOLOGY topology = crate::list::state::topology, (v: u32);
            STENCIL_REF stencil_ref = crate::list::state::stencil_ref, (v: u32);
            DEPTH_BOUNDS depth_bounds = crate::list::state::depth_bounds, (min: f32, max: f32);
            COMPUTE_TABLE compute_table = crate::list::state::compute_table, (slot: u32, handle: u64);
            GRAPHICS_TABLE graphics_table = crate::list::state::graphics_table, (slot: u32, handle: u64);
            COMPUTE_CONSTANT compute_constant = crate::list::state::compute_constant, (slot: u32, value: u32, offset: u32);
            GRAPHICS_CONSTANT graphics_constant = crate::list::state::graphics_constant, (slot: u32, value: u32, offset: u32);
            COMPUTE_VIEW compute_view = crate::list::state::compute_view, (slot: u32, address: u64);
            GRAPHICS_VIEW graphics_view = crate::list::state::graphics_view, (slot: u32, address: u64);
            SET_PIPELINE set_pipeline = crate::list::set_pipeline, (pipeline: This);
            DRAW draw = crate::list::state::draw, (vertices: u32, instances: u32, first: u32, first_instance: u32);
            DRAW_INDEXED draw_indexed = crate::list::state::draw_indexed, (indices: u32, instances: u32, first: u32, base: i32, first_instance: u32);
            DISPATCH dispatch = crate::list::state::dispatch, (x: u32, y: u32, z: u32);
            DISPATCH_X dispatch_x = crate::list::dispatch_x, (x: u32, y: u32, z: u32, flags: u32);
            DISPATCH_MESH dispatch_mesh = crate::list::state::dispatch_mesh, (x: u32, y: u32, z: u32);
            DISPATCH_MESH_X dispatch_mesh_x = crate::list::state::dispatch_mesh_x, (x: u32, flags: u64, indirect: u64, payload: u64);
            COPY_BUFFER copy_buffer_region = crate::list::copy_buffer_region, (dst: This, dst_offset: u64, src: This, src_offset: u64, len: u64);
            COPY_RESOURCE copy_resource = crate::list::copy_resource, (dst: This, src: This);
            COPY_RESOURCE_X copy_resource_x = crate::list::copy_resource_x, (dst: This, src: This, flags: u32);
            COPY_MEMORY copy_memory = crate::list::copy_memory, (dst: u64, src: u64, len: u64, flags: u32);
            RESOLVE resolve = crate::list::resolve, (dst: This, dst_sub: u32, src: This, src_sub: u32, format: u32);
            RESOLVE_QUERIES resolve_queries = crate::list::resolve_queries, (heap: This, kind: u32, first: u32, count: u32, buffer: This, offset: u64);
            BEGIN_QUERY begin_query = crate::list::begin_query, (heap: This, kind: u32, index: u32);
            END_QUERY end_query = crate::list::end_query, (heap: This, kind: u32, index: u32);
            EXECUTE_INDIRECT execute_indirect = crate::list::execute_indirect, (signature: This, max: u32, arguments: This, offset: u64, count: This, count_offset: u64);
            WRITE32 write32 = crate::list::write32, (address: u64, value: u32, flush: u32, flags: u32);
            WRITE64 write64 = crate::list::write64, (address: u64, value: u64, flush: u32, flags: u32);
            WAIT_VALUE wait_value = crate::list::wait_value, (address: u64, comparison: u32, reference: u64);
            WAIT_VALUE64 wait_value64 = crate::list::wait_value64, (address: u64, comparison: u32, reference: u64);
            SYNC sync = crate::list::sync, (flags: u32, control: u32, address: u64, size: u64);
        }
    };
}

plain_rows!(plain);

const fn after(n: u64) -> u64 {
    Plain::END as u64 + n
}
const RESET: u64 = after(0);
/// The op of a reset (the census counts the host form's).
pub(super) const RESET_OP: u64 = RESET;
const CLOSE: u64 = after(1);
const UPLOAD: u64 = after(2);
const BARRIER: u64 = after(3);
const BARRIER_GROUPS: u64 = after(4);
const VIEWPORTS: u64 = after(5);
const SCISSORS: u64 = after(6);
const BLEND_FACTOR: u64 = after(7);
const HEAPS: u64 = after(8);
const COMPUTE_CONSTANTS: u64 = after(9);
const GRAPHICS_CONSTANTS: u64 = after(10);
const INDEX_BUFFER: u64 = after(11);
const VERTEX_BUFFERS: u64 = after(12);
const TARGETS: u64 = after(13);
const CLEAR_RTV: u64 = after(14);
const CLEAR_DSV: u64 = after(15);
const COPY_TEXTURE: u64 = after(16);
/// A call made on the host list of a list recorded both ways and only marked
/// in its stream (memory handed out: it is the host list's): nothing is done
/// with it, but it stands between the calls around it ([`follows_indirect`]).
const MARK: u64 = after(17);
/// How many ops there are.
pub(crate) const OPS: usize = after(18) as usize;

/// The title's method an op stands for.
pub(crate) fn op_name(op: u64) -> &'static str {
    const AFTER: [&str; 18] = [
        "reset",
        "close",
        "allocate_upload",
        "barrier",
        "barrier_groups",
        "viewports",
        "scissors",
        "blend_factor",
        "heaps",
        "compute_constants",
        "graphics_constants",
        "index_buffer",
        "vertex_buffers",
        "targets",
        "clear_rtv",
        "clear_dsv",
        "copy_texture_region",
        "allocate_upload (marked)",
    ];
    let op = op as usize;
    match op.checked_sub(Plain::END as usize) {
        None => PLAIN_NAMES.get(op).copied().unwrap_or("?"),
        Some(n) => AFTER.get(n).copied().unwrap_or("?"),
    }
}

/// The rows of the methods with arrays, structures or results, handed to
/// `$m`: the op, the stream's method of that name in this module, the call
/// made of it, its arguments (for the host and both-ways forms; the stream's
/// methods are written out below).
macro_rules! more_rows {
    ($m:ident) => {
        $m! {
            BARRIER barrier = crate::list::barrier, (count: u32, barriers: *const Barrier) -> u32;
            BARRIER_GROUPS barrier_groups = crate::list::barrier_groups, (count: u32, groups: *const u8);
            VIEWPORTS viewports = crate::list::state::viewports, (count: u32, items: *const D3D12_VIEWPORT);
            SCISSORS scissors = crate::list::state::scissors, (count: u32, items: *const RECT);
            BLEND_FACTOR blend_factor = crate::list::state::blend_factor, (factor: *const [f32; 4]);
            HEAPS heaps = crate::list::state::heaps, (count: u32, items: *const This);
            COMPUTE_CONSTANTS compute_constants = crate::list::state::compute_constants, (slot: u32, count: u32, values: *const u32, offset: u32);
            GRAPHICS_CONSTANTS graphics_constants = crate::list::state::graphics_constants, (slot: u32, count: u32, values: *const u32, offset: u32);
            INDEX_BUFFER index_buffer = crate::list::state::index_buffer, (view: *const IndexView);
            VERTEX_BUFFERS vertex_buffers = crate::list::state::vertex_buffers, (start: u32, count: u32, views: *const VertexView);
            TARGETS targets = crate::list::state::targets, (count: u32, handles: *const u64, one_range: i32, depth: *const u64);
            CLEAR_RTV clear_rtv = crate::list::clear_rtv, (handle: u64, color: *const [f32; 4], count: u32, rects: *const Rect);
            CLEAR_DSV clear_dsv = crate::list::clear_dsv, (handle: u64, flags: u32, depth: f32, stencil: u8, count: u32, rects: *const Rect);
            COPY_TEXTURE copy_texture_region = crate::list::copy_texture_region, (dst: *const CopyLocation, x: u32, y: u32, z: u32, src: *const CopyLocation, source_box: *const [u32; 6]);
            COPY_TEXTURE copy_texture_region_x = crate::list::copy_texture_region_x, (dst: *const CopyLocation, x: u32, y: u32, z: u32, src: *const CopyLocation, source_box: *const [u32; 6], flags: u32);
            UPLOAD allocate_upload = crate::list::allocate_upload, (size: u64, alignment: u64) -> *mut u8;
        }
    };
}

/// The method each of [`more_rows`]' calls is made with, by its name (tests).
#[cfg(test)]
macro_rules! more_was {
    ($($op:ident $name:ident = $was:path, ($($a:ident: $t:ty),*) $(-> $r:ty)?;)*) => {
        const MORE_WAS: &[(&str, *const ())] = &[$((stringify!($name), $was as *const ())),*];
    };
}
#[cfg(test)]
more_rows!(more_was);

/// The bytes of `count` things at `items` (none if null).
fn bytes_of<'a, T>(items: *const T, count: usize) -> &'a [u8] {
    if items.is_null() || count == 0 {
        return &[];
    }
    // SAFETY: the title passes `count` items.
    unsafe { std::slice::from_raw_parts(items.cast(), count * size_of::<T>()) }
}

/// Where the things are in a stream (null for none).
fn at<T>(w: &[u64], from: usize, count: usize) -> *const T {
    if count == 0 || from >= w.len() { std::ptr::null() } else { w[from..].as_ptr().cast() }
}

/// [`at`] where an empty array is not null.
fn at_or<T>(w: &[u64], from: usize) -> *const T {
    // SAFETY: at most one past the end.
    unsafe { w.as_ptr().add(from.min(w.len())).cast() }
}

/// A view's record as it is now (zeros for no view), so that its slot may be
/// written again: the copy stands for the handle.
fn record(handle: u64) -> [u64; RECORD] {
    let mut words = [0u64; RECORD];
    if handle != 0 {
        // SAFETY: a descriptor slot the title passes (they are larger).
        unsafe {
            std::ptr::copy_nonoverlapping(handle as *const u8, words.as_mut_ptr().cast(), size_of::<RtvRecord>())
        };
    }
    words
}
const RECORD: usize = size_of::<RtvRecord>().div_ceil(8);

extern "system" fn list_close(this: This) -> HRESULT {
    front(this).close();
    S_OK
}
extern "system" fn list_reset(this: This, allocator: This, pipeline: This) -> HRESULT {
    if allocator.is_null() {
        return E_INVALIDARG;
    }
    // A form chosen at each reset (`VICTORY_HOST_LISTS`).
    if forms::active() {
        return super::reset_title(this, allocator, pipeline);
    }
    // SAFETY: the title passes one of our lists.
    let kind = unsafe { (*this.cast::<List>()).kind };
    front(this).begin(Who::now(kind), pipeline);
    S_OK
}

/// Begins the stream's recording of title list `this` (`forms`).
pub(super) fn begin(this: This, who: Who, pipeline: This) {
    front(this).begin(who, pipeline);
}

/// Lets go of the stream's recording of title list `this`, as a reset does.
pub(super) fn leave(this: This) {
    front(this).leave();
}
extern "system" fn list_reset_x(this: This, allocator: This, pipeline: This, _flags: u32) -> HRESULT {
    list_reset(this, allocator, pipeline)
}
extern "system" fn allocate_upload(this: This, size: u64, alignment: u64) -> *mut u8 {
    let align = usize::try_from(alignment).unwrap_or(0).max(16);
    let Some(len) = usize::try_from(size).ok().and_then(|s| s.checked_add(align)) else {
        return std::ptr::null_mut();
    };
    if this.is_null() || !align.is_power_of_two() {
        return std::ptr::null_mut();
    }
    let front = front(this);
    if front.closed || front.recording.is_none() {
        return std::ptr::null_mut();
    }
    let Some(mut block) = Upload::new(len) else {
        return std::ptr::null_mut();
    };
    let start = block.start();
    // SAFETY: the offset is below `align`, so `size` bytes fit after it.
    let place = unsafe { start.add(start.align_offset(align)) };
    front.put(UPLOAD, &[Box::into_raw(Box::new(block)) as u64]);
    place
}
extern "system" fn barrier(this: This, count: u32, barriers: *const Barrier) -> u32 {
    if !barriers.is_null() {
        front(this).put_with(BARRIER, &[u64::from(count)], &[bytes_of(barriers, count as usize)]);
    }
    0
}
extern "system" fn barrier_groups(this: This, count: u32, _groups: *const u8) {
    front(this).put(BARRIER_GROUPS, &[u64::from(count)]);
}
extern "system" fn viewports(this: This, count: u32, items: *const D3D12_VIEWPORT) {
    let count = if items.is_null() { 0 } else { count };
    front(this).put_with(VIEWPORTS, &[u64::from(count)], &[bytes_of(items, count as usize)]);
}
extern "system" fn scissors(this: This, count: u32, items: *const RECT) {
    let count = if items.is_null() { 0 } else { count };
    front(this).put_with(SCISSORS, &[u64::from(count)], &[bytes_of(items, count as usize)]);
}
extern "system" fn blend_factor(this: This, factor: *const [f32; 4]) {
    let given = !factor.is_null();
    front(this).put_with(BLEND_FACTOR, &[u64::from(given)], &[bytes_of(factor, usize::from(given))]);
}
extern "system" fn heaps(this: This, count: u32, items: *const This) {
    let count = if items.is_null() { 0 } else { count };
    front(this).put_with(HEAPS, &[u64::from(count)], &[bytes_of(items, count as usize)]);
}
fn constants(this: This, op: u64, slot: u32, count: u32, values: *const u32, offset: u32) {
    let count = if values.is_null() { 0 } else { count };
    front(this).put_with(
        op,
        &[u64::from(slot) | u64::from(offset) << 32, u64::from(count)],
        &[bytes_of(values, count as usize)],
    );
}
extern "system" fn compute_constants(this: This, slot: u32, count: u32, values: *const u32, offset: u32) {
    constants(this, COMPUTE_CONSTANTS, slot, count, values, offset);
}
extern "system" fn graphics_constants(this: This, slot: u32, count: u32, values: *const u32, offset: u32) {
    constants(this, GRAPHICS_CONSTANTS, slot, count, values, offset);
}
extern "system" fn index_buffer(this: This, view: *const IndexView) {
    let given = !view.is_null();
    front(this).put_with(INDEX_BUFFER, &[u64::from(given)], &[bytes_of(view, usize::from(given))]);
}
extern "system" fn vertex_buffers(this: This, start: u32, count: u32, views: *const VertexView) {
    let given = !views.is_null();
    front(this).put_with(
        VERTEX_BUFFERS,
        &[u64::from(start) | u64::from(count) << 32, u64::from(given)],
        &[bytes_of(views, count as usize)],
    );
}
extern "system" fn targets(this: This, count: u32, handles: *const u64, one_range: i32, depth: *const u64) {
    let count = if handles.is_null() { 0 } else { (count as usize).min(8) };
    // SAFETY: the title passes a handle or null.
    let depth = unsafe { depth.as_ref() }.copied().unwrap_or(0);
    let mut records = [0u64; RECORD * 9];
    let mut present = 0u64;
    for i in 0..count {
        // SAFETY: the title passes `count` handles, or the first of a range
        // of views of 128 bytes.
        let handle = unsafe { if one_range != 0 { *handles + 128 * i as u64 } else { *handles.add(i) } };
        present |= u64::from(handle != 0) << i;
        records[i * RECORD..(i + 1) * RECORD].copy_from_slice(&record(handle));
    }
    records[count * RECORD..(count + 1) * RECORD].copy_from_slice(&record(depth));
    let records = &records[..(count + 1) * RECORD];
    front(this).put_with(
        TARGETS,
        &[count as u64, present, u64::from(depth != 0)],
        &[bytes_of(records.as_ptr(), records.len())],
    );
}
extern "system" fn clear_rtv(this: This, handle: u64, color: *const [f32; 4], count: u32, rects: *const Rect) {
    if handle == 0 || color.is_null() {
        return;
    }
    let count = if rects.is_null() { 0 } else { count };
    let view = record(handle);
    front(this).put_with(
        CLEAR_RTV,
        &[u64::from(count)],
        &[bytes_of(view.as_ptr(), RECORD), bytes_of(color, 1), bytes_of(rects, count as usize)],
    );
}
extern "system" fn clear_dsv(
    this: This,
    handle: u64,
    flags: u32,
    depth: f32,
    stencil: u8,
    count: u32,
    rects: *const Rect,
) {
    if handle == 0 {
        return;
    }
    let count = if rects.is_null() { 0 } else { count };
    let view = record(handle);
    front(this).put_with(
        CLEAR_DSV,
        &[u64::from(count), u64::from(flags) | u64::from(stencil) << 32, Word::word(depth)],
        &[bytes_of(view.as_ptr(), RECORD), bytes_of(rects, count as usize)],
    );
}
extern "system" fn copy_texture_region(
    this: This,
    dst: *const CopyLocation,
    x: u32,
    y: u32,
    z: u32,
    src: *const CopyLocation,
    source_box: *const [u32; 6],
) {
    if dst.is_null() || src.is_null() {
        return;
    }
    let boxed = !source_box.is_null();
    front(this).put_with(
        COPY_TEXTURE,
        &[u64::from(x) | u64::from(y) << 32, u64::from(z) | u64::from(boxed) << 32],
        &[bytes_of(dst, 1), bytes_of(src, 1), bytes_of(source_box, usize::from(boxed))],
    );
}
#[allow(clippy::too_many_arguments)] // the method's own arguments
extern "system" fn copy_texture_region_x(
    this: This,
    dst: *const CopyLocation,
    x: u32,
    y: u32,
    z: u32,
    src: *const CopyLocation,
    source_box: *const [u32; 6],
    _flags: u32,
) {
    copy_texture_region(this, dst, x, y, z, src, source_box);
}

thread_local! {
    /// Whether the call being run now is an indirect execution right after
    /// another of the same list, with no other call between them.
    static FOLLOWS_INDIRECT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

thread_local! {
    /// This thread runs the stream of a list recorded both ways (the
    /// oracle's, never submitted).
    static SHADOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the calls being made now on this thread are the stream of a list
/// recorded both ways, which is thrown away: our passes that keep state from
/// frame to frame (the stand-in for the indirect light, `crate::ambient`)
/// record nothing there, or they would take a frame's keeping twice.
pub(crate) fn in_shadow() -> bool {
    SHADOW.get()
}

thread_local! {
    /// This thread is inside a host-form method: the title's call is being
    /// recorded onto its host list now ([`host_call`]).
    static HOST_FORM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the calls being made now on this thread record a title call of a
/// host-form list at the title's call (on its recording thread), not later
/// on a list thread: what such a list reads of title memory that the title
/// may still write before submission is brought up to date at submission
/// (`crate::texture::Late`).
pub(crate) fn host_form_now() -> bool {
    HOST_FORM.get()
}

/// Sets [`in_shadow`] for its life.
struct Shadow(bool);

impl Shadow {
    fn enter(on: bool) -> Shadow {
        Shadow(SHADOW.replace(on))
    }
}

impl Drop for Shadow {
    fn drop(&mut self) {
        SHADOW.set(self.0);
    }
}

/// Whether the indirect execution being run now on this thread came right
/// after another of the same list, no call of the title's between them
/// (`crate::indirectcall`): known only here, where a list's calls run in
/// order; false for a call the title makes itself (`VICTORY_THIN` off).
pub(crate) fn follows_indirect() -> bool {
    FOLLOWS_INDIRECT.get()
}

/// Makes the calls of a stream on `list`: how many, and whether the last one
/// closed it. Once `left` says so only what must not be lost is done. `who`
/// is the recording's, for the census of calls and the oracle (`forms`).
fn translate(list: This, stream: &[u64], left: impl Fn() -> bool, who: &Who) -> (u64, bool) {
    #[cfg(feature = "diagnostics")]
    crate::burn::list();
    let (mut i, mut calls, mut closed) = (0, 0, false);
    let mut skip = left();
    // The call before on this stream (`follows_indirect`); none at a
    // chunk's start, so nothing repeats across one.
    let mut before = u64::MAX;
    let census = forms::census_on();
    let _shadow = Shadow::enter(who.case.is_some());
    while i < stream.len() {
        let (op, len) = (stream[i] & 0xffff, (stream[i] >> 16) as usize);
        let w = &stream[i + 1..i + 1 + len];
        i += 1 + len;
        calls += 1;
        if calls % 64 == 0 {
            skip = left();
        }
        let indirect = op == Plain::EXECUTE_INDIRECT as u64;
        FOLLOWS_INDIRECT.set(indirect && before == op && !skip);
        if let Some(case) = &who.case {
            // (The stream's mark is the host list's `allocate_upload`.)
            case.title(forms::Side::Stream, if op == MARK { UPLOAD } else { op }, calls == 1);
        }
        before = if skip { u64::MAX } else { op };
        let began = if census { forms::tick() } else { 0 };
        'call: {
            if op == UPLOAD {
                // SAFETY: made by `allocate_upload`, named once.
                let block = *unsafe { Box::from_raw(w[0] as *mut Upload) };
                // SAFETY: a list of ours.
                let uploads = unsafe { &(*list.cast::<List>()).uploads };
                held(uploads).push(block);
                break 'call;
            }
            if skip && op != CLOSE && op != RESET {
                break 'call;
            }
            if run_plain(op, list, w) {
                break 'call;
            }
            let n = w.first().map_or(0, |&n| n as usize);
            match op {
                RESET => {
                    // (Only whether there is an allocator is looked at.)
                    let allocator: This = std::ptr::NonNull::<u64>::dangling().as_ptr().cast_const().cast();
                    super::reset_own(list, allocator, w[0] as This);
                    super::set_case(list, who.case.clone());
                    if let Some(case) = &who.case {
                        case.arm(forms::Side::Stream, list);
                    }
                }
                CLOSE => {
                    super::close(list);
                    closed = true;
                }
                BARRIER => {
                    super::barrier(list, n as u32, at_or(w, 1));
                }
                BARRIER_GROUPS => super::barrier_groups(list, n as u32, std::ptr::null()),
                VIEWPORTS => state::viewports(list, n as u32, at(w, 1, n)),
                SCISSORS => state::scissors(list, n as u32, at(w, 1, n)),
                BLEND_FACTOR => state::blend_factor(list, at(w, 1, n)),
                HEAPS => state::heaps(list, n as u32, at(w, 1, n)),
                COMPUTE_CONSTANTS => {
                    state::compute_constants(list, w[0] as u32, w[1] as u32, at(w, 2, w[1] as usize), (w[0] >> 32) as u32)
                }
                GRAPHICS_CONSTANTS => {
                    state::graphics_constants(list, w[0] as u32, w[1] as u32, at(w, 2, w[1] as usize), (w[0] >> 32) as u32)
                }
                INDEX_BUFFER => state::index_buffer(list, at(w, 1, n)),
                VERTEX_BUFFERS => {
                    let views = if w[1] != 0 { at_or(w, 2) } else { std::ptr::null() };
                    state::vertex_buffers(list, w[0] as u32, (w[0] >> 32) as u32, views);
                }
                TARGETS => {
                    let mut handles = [0u64; 8];
                    let place = |k: usize| w[3 + k * RECORD..].as_ptr() as u64;
                    for (k, h) in handles.iter_mut().enumerate().take(n) {
                        if w[1] >> k & 1 != 0 {
                            *h = place(k);
                        }
                    }
                    let depth = if w[2] != 0 { place(n) } else { 0 };
                    state::targets(list, n as u32, handles.as_ptr(), 0, &depth);
                }
                CLEAR_RTV => {
                    super::clear_rtv(
                        list,
                        w[1..].as_ptr() as u64,
                        at_or(w, 1 + RECORD),
                        n as u32,
                        at(w, 1 + RECORD + 2, n),
                    );
                }
                CLEAR_DSV => {
                    super::clear_dsv(
                        list,
                        w[3..].as_ptr() as u64,
                        w[1] as u32,
                        Word::unword(w[2]),
                        (w[1] >> 32) as u8,
                        n as u32,
                        at(w, 3 + RECORD, n),
                    );
                }
                COPY_TEXTURE => {
                    let step = size_of::<CopyLocation>().div_ceil(8);
                    let boxed = (w[1] >> 32) as usize;
                    super::copy_texture_region(
                        list,
                        at_or(w, 2),
                        w[0] as u32,
                        (w[0] >> 32) as u32,
                        w[1] as u32,
                        at_or(w, 2 + step),
                        at(w, 2 + 2 * step, boxed),
                    );
                }
                _ => {}
            }
        }
        if census {
            forms::counted(forms::STREAM, op, who.kind, who.pass, forms::tick().wrapping_sub(began));
        }
    }
    FOLLOWS_INDIRECT.set(false);
    if census {
        if closed {
            forms::list_closed(forms::STREAM);
        }
        forms::flush();
    }
    if closed && let Some(case) = &who.case {
        case.side_done(forms::Side::Stream, super::tail_of(list));
        super::set_case(list, None);
    }
    (calls, closed)
}

/// The table of a list whose calls are written down: that of the others with
/// the methods that record replaced (slots as in [`super::METHODS`]).
pub(super) const fn table(newer: bool) -> [*const (); 160] {
    build(newer, &MINE, barrier_groups as *const (), allocate_upload as *const ())
}

/// The table of a host list recorded on the title's thread
/// (`VICTORY_HOST_LISTS`): the direct methods, each through [`host_call`].
pub(super) const fn host_table(newer: bool) -> [*const (); 160] {
    build(newer, &host::MINE, host::barrier_groups as *const (), host::allocate_upload as *const ())
}

/// The table of a list recorded both ways for the oracle: each method writes
/// the stream ([`shadow_takes`] permitting) and then records the host list.
pub(super) const fn both_table(newer: bool) -> [*const (); 160] {
    build(newer, &both::MINE, both::barrier_groups as *const (), both::allocate_upload as *const ())
}

const fn build(newer: bool, mine: &[(usize, *const ()); 52], groups: *const (), upload: *const ()) -> [*const (); 160] {
    let mut f = super::list_table(newer);
    let mut i = 0;
    while i < mine.len() {
        let (slot, method) = mine[i];
        f[if newer { newer_slot(slot) } else { slot }] = method;
        i += 1;
    }
    if newer {
        f[146] = groups;
        f[148] = upload;
    }
    f
}

/// The slots of the methods that record, and the method of the module the
/// rows are read in (this one's, [`host`]'s or [`both`]'s).
macro_rules! mine_rows {
    () => {
        [
            (9, list_close as *const ()),
            (10, list_reset as *const ()),
            (12, draw as *const ()),
            (13, draw_indexed as *const ()),
            (14, dispatch as *const ()),
            (15, copy_buffer_region as *const ()),
            (16, copy_texture_region as *const ()),
            (17, copy_resource as *const ()),
            (19, resolve as *const ()),
            (20, topology as *const ()),
            (21, viewports as *const ()),
            (22, scissors as *const ()),
            (23, blend_factor as *const ()),
            (24, stencil_ref as *const ()),
            (25, set_pipeline as *const ()),
            (26, barrier as *const ()),
            (28, begin_query as *const ()),
            (29, end_query as *const ()),
            (30, resolve_queries as *const ()),
            (32, heaps as *const ()),
            (35, compute_table as *const ()),
            (36, graphics_table as *const ()),
            (37, compute_constant as *const ()),
            (38, graphics_constant as *const ()),
            (39, compute_constants as *const ()),
            (40, graphics_constants as *const ()),
            (41, compute_view as *const ()),
            (42, graphics_view as *const ()),
            (43, compute_view as *const ()),
            (44, graphics_view as *const ()),
            (45, compute_view as *const ()),
            (46, graphics_view as *const ()),
            (47, index_buffer as *const ()),
            (48, vertex_buffers as *const ()),
            (50, targets as *const ()),
            (51, clear_dsv as *const ()),
            (52, clear_rtv as *const ()),
            (59, execute_indirect as *const ()),
            (60, copy_memory as *const ()),
            (68, depth_bounds as *const ()),
            (69, write32 as *const ()),
            (70, write64 as *const ()),
            (71, wait_value as *const ()),
            (72, wait_value64 as *const ()),
            (78, dispatch_x as *const ()),
            (83, copy_texture_region_x as *const ()),
            (84, copy_resource_x as *const ()),
            (98, dispatch_mesh_x as *const ()),
            (127, dispatch_mesh as *const ()),
            (129, sync as *const ()),
            (130, sync as *const ()),
            (137, list_reset_x as *const ()),
        ]
    };
}

const MINE: [(usize, *const ()); 52] = mine_rows!();

/// The names of [`MINE`]'s methods, by slot (tests).
#[cfg(test)]
const MINE_NAMES: [(usize, &str); 52] = {
    macro_rules! names {
        ($(($slot:expr, $name:ident)),*) => { [$(($slot, stringify!($name))),*] };
    }
    names!(
        (9, list_close), (10, list_reset), (12, draw), (13, draw_indexed), (14, dispatch),
        (15, copy_buffer_region), (16, copy_texture_region), (17, copy_resource), (19, resolve),
        (20, topology), (21, viewports), (22, scissors), (23, blend_factor), (24, stencil_ref),
        (25, set_pipeline), (26, barrier), (28, begin_query), (29, end_query), (30, resolve_queries),
        (32, heaps), (35, compute_table), (36, graphics_table), (37, compute_constant),
        (38, graphics_constant), (39, compute_constants), (40, graphics_constants), (41, compute_view),
        (42, graphics_view), (43, compute_view), (44, graphics_view), (45, compute_view),
        (46, graphics_view), (47, index_buffer), (48, vertex_buffers), (50, targets), (51, clear_dsv),
        (52, clear_rtv), (59, execute_indirect), (60, copy_memory), (68, depth_bounds), (69, write32),
        (70, write64), (71, wait_value), (72, wait_value64), (78, dispatch_x),
        (83, copy_texture_region_x), (84, copy_resource_x), (98, dispatch_mesh_x), (127, dispatch_mesh),
        (129, sync), (130, sync), (137, list_reset_x)
    )
};

/// A title call `op` on host list `this`, made by `call` on the title's
/// thread: what the stream's run tells the methods it calls is told here too
/// ([`follows_indirect`], from the list's own last call, so also across what
/// would be the stream's pieces), the oracle is told the call, and the census
/// counts it.
#[inline]
fn host_call<R>(this: This, op: u64, call: impl FnOnce() -> R) -> R {
    let list = this.cast_mut().cast::<List>();
    // SAFETY: the title passes one of our lists, recorded by one thread at a
    // time; no reference to it is held across `call`.
    let (follows, kind, pass) = unsafe {
        let follows = op == Plain::EXECUTE_INDIRECT as u64 && (*list).last_op == op;
        (*list).last_op = op;
        if let Some(case) = &(*list).case {
            case.title(forms::Side::Host, op, false);
        }
        (follows, (*list).kind, (*list).pass)
    };
    let census = forms::census_on();
    let began = if census { forms::tick() } else { 0 };
    FOLLOWS_INDIRECT.set(follows);
    let was = HOST_FORM.replace(true);
    let result = call();
    HOST_FORM.set(was);
    FOLLOWS_INDIRECT.set(false);
    if census {
        forms::counted(forms::HOST, op, kind, pass, forms::tick().wrapping_sub(began));
    }
    result
}

/// The close of a host list on the title's thread (the host form's and the
/// both-ways form's).
fn host_close(this: This) -> HRESULT {
    let closed = host_call(this, CLOSE, || super::close_host_form(this));
    if forms::census_on() {
        forms::flush();
        forms::list_closed(forms::HOST);
    }
    // SAFETY: as in `host_call`.
    if let Some(case) = unsafe { &(*this.cast::<List>()).case } {
        case.side_done(forms::Side::Host, super::tail_of(this));
    }
    closed
}

/// Whether the stream of a list recorded both ways is to be written with call
/// `op` too. Not for what the stream would do a second time outside its own
/// list (queries, waits, writes at the bottom of the pipe, syncs, copies: the
/// host list has done it, and its stream is never submitted): there the
/// stream is closed and the list is not compared (named by `op`). Memory
/// handed out is the host list's: the stream has a mark in its place.
fn shadow_takes(this: This, op: u64) -> bool {
    // (Waits, writes at the bottom of the pipe and syncs stay in the list
    // they are recorded in, with the queue's cuts on, as the line has them:
    // a wait cuts the stream's own list, a write is held by its host list.)
    const ELSEWHERE: [u64; 9] = [
        Plain::BEGIN_QUERY as u64,
        Plain::END_QUERY as u64,
        Plain::RESOLVE_QUERIES as u64,
        Plain::COPY_BUFFER as u64,
        Plain::COPY_RESOURCE as u64,
        Plain::COPY_RESOURCE_X as u64,
        Plain::COPY_MEMORY as u64,
        Plain::RESOLVE as u64,
        COPY_TEXTURE,
    ];
    let front = front(this);
    if op == UPLOAD {
        front.put(MARK, &[]);
        return false;
    }
    let waits = [Plain::WAIT_VALUE as u64, Plain::WAIT_VALUE64 as u64];
    if ELSEWHERE.contains(&op) || (waits.contains(&op) && !crate::queue::cuts()) {
        // SAFETY: as in `host_call`.
        if let Some(case) = unsafe { &(*this.cast::<List>()).case } {
            case.abort(op_name(op));
        }
        front.close();
        return false;
    }
    true
}

/// The methods of host lists: the direct ones, each through [`host_call`].
mod host {
    use super::*;

    macro_rules! host_plain {
        ($($op:ident $name:ident = $was:path, ($($a:ident: $t:ty),*);)*) => {
            $(pub(super) extern "system" fn $name(this: This $(, $a: $t)*) {
                host_call(this, Plain::$op as u64, || $was(this $(, $a)*))
            })*
        };
    }
    plain_rows!(host_plain);

    macro_rules! host_more {
        ($($op:ident $name:ident = $was:path, ($($a:ident: $t:ty),*) $(-> $r:ty)?;)*) => {
            $(pub(super) extern "system" fn $name(this: This $(, $a: $t)*) $(-> $r)? {
                host_call(this, $op, || $was(this $(, $a)*))
            })*
        };
    }
    more_rows!(host_more);

    pub(super) extern "system" fn list_close(this: This) -> HRESULT {
        host_close(this)
    }

    pub(super) const MINE: [(usize, *const ()); 52] = mine_rows!();
}

/// The methods of lists recorded both ways: into the stream, then onto the
/// host list.
mod both {
    use super::*;

    macro_rules! both_plain {
        ($($op:ident $name:ident = $was:path, ($($a:ident: $t:ty),*);)*) => {
            $(pub(super) extern "system" fn $name(this: This $(, $a: $t)*) {
                if shadow_takes(this, Plain::$op as u64) {
                    super::$name(this $(, $a)*);
                }
                super::host::$name(this $(, $a)*)
            })*
        };
    }
    plain_rows!(both_plain);

    macro_rules! both_more {
        ($($op:ident $name:ident = $was:path, ($($a:ident: $t:ty),*) $(-> $r:ty)?;)*) => {
            $(pub(super) extern "system" fn $name(this: This $(, $a: $t)*) $(-> $r)? {
                if shadow_takes(this, $op) {
                    let _ = super::$name(this $(, $a)*);
                }
                super::host::$name(this $(, $a)*)
            })*
        };
    }
    more_rows!(both_more);

    pub(super) extern "system" fn list_close(this: This) -> HRESULT {
        let _ = super::list_close(this);
        // (Run to its end though it is never submitted.)
        front(this).submitted = true;
        host_close(this)
    }

    pub(super) const MINE: [(usize, *const ()); 52] = mine_rows!();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every method of the tables that records is written down too: what is
    /// left in both tables alike records nothing.
    #[test]
    fn every_recording_method_is_written_down() {
        const NOTHING: [usize; 14] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 33, 34, 73, 99, 124];
        let mine: Vec<usize> = MINE.iter().map(|m| m.0).collect();
        for (slot, _) in METHODS.iter().chain(MORE_METHODS.iter()) {
            assert!(mine.contains(slot) != NOTHING.contains(slot), "slot {slot}");
        }
        for &slot in &mine {
            assert!(
                METHODS.iter().chain(MORE_METHODS.iter()).any(|m| m.0 == slot),
                "slot {slot} is written down and not there"
            );
        }
    }

    /// Arguments come out of a stream as they went in.
    #[test]
    fn a_stream_gives_back_what_was_written() {
        let mut f = Front::default();
        f.recording = Some(Arc::new(Recording::new(Who::default())));
        f.put(Plain::DRAW_INDEXED as u64, &[3, 1, 0, Word::word(-7i32), 5]);
        let viewport = [1.0f32, 2.0, 3.0, 4.0, 0.0, 1.0];
        f.put_with(VIEWPORTS, &[1], &[bytes_of(viewport.as_ptr(), 6)]);
        f.put_with(COMPUTE_CONSTANTS, &[4 | 2 << 32, 3], &[bytes_of([7u32, 8, 9].as_ptr(), 3)]);
        let s = std::mem::take(&mut f.words);
        assert_eq!((s[0] & 0xffff, s[0] >> 16), (Plain::DRAW_INDEXED as u64, 5));
        assert_eq!(<i32 as Word>::unword(s[4]), -7);
        let w = &s[6..];
        assert_eq!((w[0] & 0xffff, w[0] >> 16, w[1]), (VIEWPORTS, 4, 1));
        // SAFETY: what was written just now.
        assert_eq!(unsafe { *at::<[f32; 6]>(&w[1..], 1, 1) }, viewport);
        let w = &w[5..];
        assert_eq!((w[0] & 0xffff, w[0] >> 16), (COMPUTE_CONSTANTS, 4));
        // SAFETY: as above.
        assert_eq!(unsafe { *at::<[u32; 3]>(&w[1..], 2, 3) }, [7, 8, 9]);
        assert!(at::<u32>(&w[1..], 2, 0).is_null());
    }

    /// A view's record is the one at the call, also if its slot is written
    /// again right after.
    #[test]
    fn a_target_is_the_one_at_the_call() {
        let mut slot = [0x5256_5476u64, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        let kept = record(slot.as_ptr() as u64);
        slot[1] = 99;
        assert_eq!(slot[1], 99);
        assert_eq!(kept[1], 2);
        assert_eq!(record(0), [0; RECORD]);
    }

    /// The host form's and the both-ways form's tables have a method of
    /// their own in every slot the stream's has one, and the host form's
    /// calls are made with the direct table's method of that slot.
    #[test]
    fn the_host_forms_methods_are_the_direct_ones_slot_by_slot() {
        for (i, &(slot, name)) in MINE_NAMES.iter().enumerate() {
            assert_eq!(MINE[i].0, slot);
            assert_eq!(host::MINE[i].0, slot, "{name}");
            assert_eq!(both::MINE[i].0, slot, "{name}");
            if !matches!(name, "list_reset" | "list_reset_x") {
                assert_ne!(host::MINE[i].1, MINE[i].1, "{name}: the host form has its own");
            }
            if !matches!(name, "list_reset" | "list_reset_x") {
                assert_ne!(both::MINE[i].1, host::MINE[i].1, "{name}");
            }
            let was = PLAIN_WAS.iter().chain(MORE_WAS).find(|w| w.0 == name).map(|w| w.1);
            match name {
                // (Their own: the choice at a reset, the close with the census.)
                "list_close" | "list_reset" | "list_reset_x" => assert!(was.is_none()),
                _ => assert_eq!(was, Some(super::super::list_table(false)[slot]), "{name} in slot {slot}"),
            }
        }
        for (slot, name) in [(146, "barrier_groups"), (148, "allocate_upload")] {
            let was = MORE_WAS.iter().find(|w| w.0 == name).map(|w| w.1);
            assert_eq!(was, Some(super::super::list_table(true)[slot]), "{name}");
            assert_ne!(host_table(true)[slot], table(true)[slot]);
        }
        // Slots no form records in are the direct table's in all three.
        for slot in [0, 2, 7, 8, 33, 99] {
            assert_eq!(host_table(false)[slot], super::super::list_table(false)[slot]);
            assert_eq!(both_table(false)[slot], table(false)[slot]);
        }
    }

    #[test]
    fn every_op_has_a_name() {
        for op in 0..OPS as u64 {
            assert_ne!(op_name(op), "?", "op {op}");
        }
        assert_eq!(op_name(Plain::EXECUTE_INDIRECT as u64), "execute_indirect");
        assert_eq!(op_name(MARK), "allocate_upload (marked)");
        assert_eq!(op_name(OPS as u64), "?");
    }

    /// A submission with a list in the stream, a host list and a list with
    /// nothing to run: the first two in the title's order, the host list's
    /// recording finished on a list of ours that holds what it recorded,
    /// the third left out and counted. Needs the host's device (skipped
    /// without one).
    #[test]
    fn a_submission_holds_lists_of_both_forms_in_order() {
        let _pool = super::super::tests::pool_held();
        if crate::host::host().is_none() {
            return;
        }
        let made = |kind: u32, thin: bool| -> This { Box::into_raw(super::super::boxed(kind, std::ptr::null(), thin)).cast_const().cast() };
        // SAFETY (all below): lists of ours made here, used by this thread only.
        let list = |l: This| unsafe { &mut *l.cast_mut().cast::<List>() };
        let streamed = made(0, true);
        list(streamed).thin.recording = Some(Arc::new(Recording::new(Who { kind: 0, ..Default::default() })));
        let host_list = made(0, false);
        list(host_list).form = Form::Host;
        let recorded = list(host_list).host.as_ref().map(|h| windows::core::Interface::as_raw(h.list.raw()) as usize);
        assert!(recorded.is_some(), "a host list from the pool");
        // Closed, as the title closes a list before it submits it.
        super::super::close(host_list);
        let empty = made(2, true);
        let missing = forms::stage_c().missing;
        let recordings = submitted(&[streamed, std::ptr::null(), host_list, empty]);
        assert_eq!(recordings.len(), 2);
        assert!(!recordings[0].done(), "the stream's: translated later");
        assert!(recordings[1].done(), "the host list's: finished");
        let back = recordings[1].back();
        assert_ne!(back, host_list);
        let held = list(back).host.as_ref().map(|h| windows::core::Interface::as_raw(h.list.raw()) as usize);
        assert_eq!(held, recorded, "the back list holds what the title's list recorded");
        assert_ne!(list(host_list).host.as_ref().map(|h| windows::core::Interface::as_raw(h.list.raw()) as usize), recorded);
        assert!(forms::stage_c().missing > missing, "the empty one is counted");
        // The title's list takes its next recording on the host list it was
        // given (closed: a reset succeeds).
        if let Some(h) = list(host_list).host.as_ref() {
            h.reset();
            h.close();
        }
        drop(recordings);
        // SAFETY: made above by `boxed`; nothing refers to them now.
        unsafe {
            for l in [streamed, host_list, empty] {
                drop(Box::from_raw(l.cast_mut().cast::<List>()));
            }
        }
    }

    /// A title list of ours for the tests below: of the host form (with a host
    /// list from the pool, open, as after a reset) or in the stream (its
    /// recording begun).
    fn test_list(kind: u32, form: Form) -> This {
        let host = form != Form::Stream;
        let l: This = Box::into_raw(super::super::boxed(kind, std::ptr::null(), !host)).cast_const().cast();
        // SAFETY: made here, used by this thread only.
        let list = unsafe { &mut *l.cast_mut().cast::<List>() };
        list.form = form;
        if !host {
            list.thin.begin(Who { kind, ..Default::default() }, std::ptr::null());
        }
        l
    }

    /// Lets go of a list `test_list` made.
    fn drop_list(l: This) {
        // SAFETY: made by `boxed`; nothing refers to it any more.
        drop(unsafe { Box::from_raw(l.cast_mut().cast::<List>()) });
    }

    /// The stream's recording of `l`, run to its end here (the tests have no
    /// list threads), and the list of ours it went to.
    fn run_stream(l: This) -> (Arc<Recording>, This) {
        let recording = front(l).recording.clone().expect("begun");
        recording.run();
        assert!(recording.done(), "translated to its close");
        let back = recording.back();
        (recording, back)
    }

    /// A reset as the title's (the direct form's own: the tests do not choose).
    fn reset_test_list(l: This) {
        let allocator: This = std::ptr::NonNull::<u64>::dangling().as_ptr().cast_const().cast();
        assert_eq!(super::super::reset_own(l, allocator, std::ptr::null()), S_OK);
    }

    /// The parts a list of ours leaves for its submission (waits and writes).
    fn parts_of(back: This) -> Vec<super::super::oracle::Part> {
        super::super::tail_of(back).parts
    }

    /// A host list that holds only a wait (the prologue's, before a tag change
    /// closes it) leaves one part that stands at the wait, as its stream does.
    #[test]
    fn a_list_that_holds_only_a_wait_stands_at_it_in_both_forms() {
        let _pool = super::super::tests::pool_held();
        if crate::host::host().is_none() || !crate::queue::cuts() {
            return;
        }
        let value = Box::new([0u64; 2]);
        let at = std::ptr::from_ref(&*value) as u64;
        let host_list = test_list(0, Form::Host);
        host::wait_value64(host_list, at, 7, 1);
        assert_eq!(host::list_close(host_list), S_OK);
        let recordings = submitted(&[host_list]);
        let from_host = parts_of(recordings[0].back());
        let streamed = test_list(0, Form::Stream);
        wait_value64(streamed, at, 7, 1);
        let _ = list_close(streamed);
        let (_r, back) = run_stream(streamed);
        let from_stream = parts_of(back);
        assert_eq!(from_host, from_stream);
        assert_eq!(from_host.len(), 1, "a wait before any work cuts nothing: {from_host:?}");
        assert_eq!(from_host[0].waits, vec![(at, 7, 1, true)]);
        assert!(super::super::cut_list(recordings[0].back()) && super::super::cut_list(back));
        drop(recordings);
        drop_list(host_list);
        drop_list(streamed);
    }

    /// The second list of a job (after a tag change or a size flush): what the
    /// first set is not carried over in either form; the second records it
    /// again, and its host calls are the same both ways.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn a_list_begun_in_the_middle_of_a_pass_inherits_nothing_in_either_form() {
        let _pool = super::super::tests::pool_held();
        if crate::host::host().is_none() {
            return;
        }
        let l = test_list(0, Form::Host);
        host::stencil_ref(l, 5);
        host::blend_factor(l, [0.5f32; 4].as_ptr().cast());
        let _ = host::list_close(l);
        let first = submitted(&[l]);
        drop(first);
        // The second list of the job, recorded both ways.
        reset_test_list(l);
        let case = super::super::oracle::Case::new(0, None, Some(1));
        // SAFETY: made by `test_list`, used by this thread only.
        let list = unsafe { &mut *l.cast_mut().cast::<List>() };
        list.form = Form::Both;
        list.case = Some(case.clone());
        list.thin.begin(Who { kind: 0, pass: 0, case: Some(case.clone()) }, std::ptr::null());
        case.title(forms::Side::Host, RESET, false);
        case.arm(forms::Side::Host, l);
        both::stencil_ref(l, 5);
        both::draw(l, 3, 1, 0, 0);
        let _ = both::list_close(l);
        let (_r, _back) = run_stream(l);
        let (found, calls) = case.found().expect("compared");
        assert_eq!(found, Vec::<String>::new());
        assert!(calls[0] >= 1 && calls[0] == calls[1], "the stencil reference recorded again on both sides: {calls:?}");
        drop_list(l);
    }

    /// A wait on a host list for what a list in the stream writes at the
    /// bottom of its pipe, and the other way round, submitted in that order:
    /// the write is held by the writing list's host list, the wait stands at
    /// the waiting one's part, both keyed on the list, and the recordings come
    /// in the title's order.
    #[test]
    fn waits_and_writes_go_with_their_lists_across_the_forms() {
        let _pool = super::super::tests::pool_held();
        if crate::host::host().is_none() || !crate::queue::cuts() {
            return;
        }
        let value = Box::new([0u64; 2]);
        let at = std::ptr::from_ref(&*value) as u64;
        for writer_streams in [true, false] {
            let (writer, waiter) = if writer_streams {
                (test_list(0, Form::Stream), test_list(0, Form::Host))
            } else {
                (test_list(0, Form::Host), test_list(0, Form::Stream))
            };
            // Work first (a write held for after the run: state calls alone
            // do not count, `HostList::untouched`), so that the wait cuts.
            if writer_streams {
                write64(writer, at, 9, 0, 0);
                let _ = list_close(writer);
                host::write32(waiter, at + 8, 1, 0, 0);
                host::wait_value64(waiter, at, 7, 9);
                host::stencil_ref(waiter, 2);
                let _ = host::list_close(waiter);
            } else {
                host::write64(writer, at, 9, 0, 0);
                let _ = host::list_close(writer);
                write32(waiter, at + 8, 1, 0, 0);
                wait_value64(waiter, at, 7, 9);
                stencil_ref(waiter, 2);
                let _ = list_close(waiter);
            }
            let recordings = submitted(&[writer, waiter]);
            assert_eq!(recordings.len(), 2);
            for r in recordings.iter() {
                if !r.done() {
                    r.run();
                }
            }
            let (written, waiting) = (parts_of(recordings[0].back()), parts_of(recordings[1].back()));
            assert_eq!(written.len(), 1);
            assert_eq!(written[0].writes, vec![(at, "Value(9)".to_owned(), 8)], "streams: {writer_streams}");
            assert_eq!(waiting.len(), 2, "cut at the wait: {waiting:?}");
            assert_eq!((waiting[0].waits.len(), &waiting[1].waits), (0, &vec![(at, 7, 9, true)]));
            assert_eq!(waiting[0].writes, vec![(at + 8, "Value(1)".to_owned(), 4)], "the write before the cut stays in its part");
            drop(recordings);
            drop_list(writer);
            drop_list(waiter);
        }
    }

    /// The title's compute calls recorded both ways and compared (with no
    /// pipeline bound: what our methods make of the calls themselves; a
    /// translated pipeline is out of a test's reach, see
    /// `crate::replay::tap`'s test for compute host calls compared).
    #[cfg(feature = "diagnostics")]
    #[test]
    fn compute_calls_recorded_both_ways_are_compared() {
        let _pool = super::super::tests::pool_held();
        if crate::host::host().is_none() {
            return;
        }
        let l = test_list(2, Form::Host);
        let case = super::super::oracle::Case::new(2, None, Some(0));
        // SAFETY: made by `test_list`, used by this thread only.
        let list = unsafe { &mut *l.cast_mut().cast::<List>() };
        list.form = Form::Both;
        list.case = Some(case.clone());
        list.thin.begin(Who { kind: 2, pass: 0, case: Some(case.clone()) }, std::ptr::null());
        case.title(forms::Side::Host, RESET, false);
        case.arm(forms::Side::Host, l);
        both::compute_constant(l, 0, 7, 0);
        both::compute_view(l, 1, 0);
        both::dispatch(l, 4, 2, 1);
        both::execute_indirect(l, std::ptr::null(), 1, std::ptr::null(), 0, std::ptr::null(), 0);
        both::execute_indirect(l, std::ptr::null(), 1, std::ptr::null(), 0, std::ptr::null(), 0);
        both::sync(l, 0, 0, 0, 0);
        let _ = both::list_close(l);
        let (_r, _back) = run_stream(l);
        let (found, _calls) = case.found().expect("compared");
        assert_eq!(found, Vec::<String>::new());
        drop_list(l);
    }

    /// Memory handed out by a list recorded both ways is one title call on
    /// both sides: the host list's `allocate_upload` and the stream's mark
    /// (run 8: "allocate_upload against allocate_upload (marked)").
    #[cfg(feature = "diagnostics")]
    #[test]
    fn memory_handed_out_both_ways_is_one_title_call() {
        let _pool = super::super::tests::pool_held();
        if crate::host::host().is_none() {
            return;
        }
        let l = test_list(0, Form::Host);
        let case = super::super::oracle::Case::new(0, None, Some(0));
        // SAFETY: made by `test_list`, used by this thread only.
        let list = unsafe { &mut *l.cast_mut().cast::<List>() };
        list.form = Form::Both;
        list.case = Some(case.clone());
        list.thin.begin(Who { kind: 0, pass: 0, case: Some(case.clone()) }, std::ptr::null());
        case.title(forms::Side::Host, RESET, false);
        case.arm(forms::Side::Host, l);
        both::stencil_ref(l, 1);
        assert!(!both::allocate_upload(l, 64, 16).is_null());
        both::stencil_ref(l, 2);
        let _ = both::list_close(l);
        let (_r, _back) = run_stream(l);
        let (found, _) = case.found().expect("compared");
        assert_eq!(found, Vec::<String>::new());
        drop_list(l);
    }

    /// A host list's close on the title's thread does not wait for the
    /// refreshes a thread of ours is still finding (run 8: the title's threads
    /// waited at `take_coming < close < host_close`); they are taken when the
    /// list is detached for its submission.
    #[test]
    fn a_host_lists_close_leaves_the_refreshes_still_coming_to_its_submission() {
        let Some(host) = crate::host::host() else { return };
        let list = host.new_list().unwrap();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (ran, done) = std::sync::mpsc::channel::<()>();
        list.refreshes_coming(move || {
            let _ = wait.recv();
            let _ = ran.send(());
            Vec::new()
        });
        let began = std::time::Instant::now();
        list.close_leaving_coming();
        assert!(began.elapsed() < std::time::Duration::from_secs(2), "the close did not wait");
        assert!(done.try_recv().is_err(), "the work is still going on");
        go.send(()).unwrap();
        list.finish_coming();
        assert!(done.try_recv().is_ok(), "taken before the submission");
        list.reset();
        list.close();
    }

    /// The stream of a list recorded both ways is run with `in_shadow` set,
    /// and only it.
    #[test]
    fn only_a_shadow_stream_runs_in_the_shadow() {
        assert!(!in_shadow());
        {
            let _outer = Shadow::enter(true);
            assert!(in_shadow());
            {
                let _inner = Shadow::enter(false);
                assert!(!in_shadow());
            }
            assert!(in_shadow());
        }
        assert!(!in_shadow());
    }
}
