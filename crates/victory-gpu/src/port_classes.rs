//! Buffer classes (`VICTORY_PORT_CLASSES=1`, off by default; `look` keeps
//! the table and says what it would do, and changes nothing else): what a
//! title buffer is for, decided where the title makes it, for every buffer
//! object the title has, with or without a resource of the layer's.
//!
//! The layer learns of a title buffer at the device's creation method
//! (`crate::port_buffers`), and the title calls that only for buffers it
//! tracks the state of: a vertex, index, constant or shader-resource buffer
//! that is nothing else has no resource object at all (title+0x55ac2b0), the
//! card is handed its address in a view, and the layer copies the memory
//! around it as a window and watches it. Those are most of what is watched.
//!
//! So the title tells: its buffer creation (title+0x6dc20) and its buffer
//! destructor (title+0x4fafd60) call the layer (`victory_loader::buffer_hook`
//! has the places and the patches), and this module keeps every buffer object
//! alive by the address the card reads it at, with what the title's own code
//! knew when it made it ([`Made`]): the call the creation returns to (the
//! factory, or the constructor of a buffer that came in a loaded resource),
//! the call above that (the place that decides what to make), the object's
//! usage word (its bind flags: 0x80 says shaders may write it) and memory
//! flags, and whether the creation was handed bytes to fill it with or
//! memory to use.
//!
//! From that a class ([`Class`], [`class_of`]):
//!
//! - **written once**: the buffer has no unordered access (shaders cannot
//!   write it) and its bytes were there when it was made: it came in a
//!   loaded resource (the placement constructor: its memory is the
//!   resource's, read from the file before any object of it is made), or the
//!   creation copied its bytes in. A PC renderer would have made it
//!   immutable. Its copy takes it once, whole, at its first refresh after
//!   that, and from then on a list that reads it gets no refresh step for
//!   it at all ([`answer`], asked where the list is recorded,
//!   `Shadow::refresh`): nothing of it reaches the thread that prepares the
//!   submissions, so it is not gathered, not asked of the write watch, not
//!   guarded and not compared.
//! - card-only, read back and dynamic are named by rows of the loader's
//!   table (`victory_loader::buffer_sites`); card-only is acted on by
//!   `crate::cardonly` as before, the other two are counted and left to what
//!   they were.
//! - everything else is unknown and treated as before.
//!
//! What keeps a wrong class from being a wrong picture ([`answer`] holds
//! only while all of this is quiet):
//!
//! - a write the layer is told of (its own landings and copies into title
//!   memory, the kernel's for the title: `crate::watch::writing`, `filled`,
//!   `kernel_writing`) takes the answer away for two frames, and the copy
//!   takes the buffer anew after them ([`writing`]);
//! - memory freed, allocated or mapped anew forgets its buffers ([`forget`]);
//!   a buffer made where another was replaces it; the destructor ends it;
//! - the title's own lock of a buffer classed written once ends the class
//!   for that buffer, at once, and is counted for its place ([`locked`]):
//!   the title says it is about to write it (or read it: the lock does not
//!   say which, so it ends the class of that buffer only);
//! - a rotating check: of the answers given, one in [`CHECK_EVERY`] is
//!   compared byte for byte with title memory, a piece of up to 64 KiB of it
//!   and no more than 256 KiB in a frame ([`check_now`], [`checked`]);
//!   bytes that differ end the class for the buffer, make the copy take its
//!   memory anew, and say the place of creation in the log. A place whose
//!   buffers were found changed [`DEMOTE_AFTER`] times loses the class for
//!   all of them.
//!
//! The first two cannot miss; the lock catches every write that goes the
//! title's own way; the rotating check finds the rest late (a write with no
//! lock into a buffer classed written once shows as a stale buffer until the
//! check comes round: seconds, not for ever, and it names the place).
//!
//! A copy classed card-only is `crate::cardonly`'s; what the classes add
//! for it is that the submissions no longer ask the write watch about its
//! interior (`Host::submit`: the copies of the card-only rows were asked
//! about whole at every submission, most of the megabytes asked).
//!
//! The switch can change while the title runs (`VICTORY_AB`): off, nothing
//! is answered and every refresh goes the old way, which finds what was
//! written meanwhile (the write watch keeps what nobody asked about; guards
//! stay); the table is kept either way.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{OnceLock, RwLock};

/// What a title buffer is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Class {
    /// Not known: watched as before.
    #[default]
    Unknown = 0,
    /// Shaders write it, the title's processor never reads it (acted on by
    /// `crate::cardonly` through `crate::port_buffers`).
    CardOnly = 1,
    /// Filled by the processor when it was made, then constant.
    WrittenOnce = 2,
    /// Written by the processor again and again.
    Dynamic = 3,
    /// Shaders write it and the processor reads it.
    ReadBack = 4,
}

impl Class {
    pub fn of(number: u8) -> Class {
        match number {
            1 => Class::CardOnly,
            2 => Class::WrittenOnce,
            3 => Class::Dynamic,
            4 => Class::ReadBack,
            _ => Class::Unknown,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Class::Unknown => "unknown",
            Class::CardOnly => "card-only",
            Class::WrittenOnce => "written once",
            Class::Dynamic => "dynamic",
            Class::ReadBack => "read back",
        }
    }
}

/// What decided a class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Why {
    /// Nothing the title's code says here decides it.
    Nothing = 0,
    /// A row of the loader's table names the place.
    Row = 1,
    /// Made in place from a loaded resource, no unordered access.
    Loaded = 2,
    /// The creation copied its bytes in, no unordered access.
    Filled = 3,
    /// Unordered access and no row: shaders may write it.
    ShadersMay = 4,
    /// No unordered access, made empty: the processor fills it later.
    Empty = 5,
}

impl Why {
    fn name(self) -> &'static str {
        match self {
            Why::Nothing => "nothing decides it",
            Why::Row => "a row of the table",
            Why::Loaded => "made in place from a loaded resource, no unordered access",
            Why::Filled => "its bytes were copied in at creation, no unordered access",
            Why::ShadersMay => "unordered access, no row",
            Why::Empty => "no unordered access, made empty",
        }
    }
}

/// The usage word's bit for unordered access (D3D11's bind flag; read at
/// title+0x6dc20, which makes it the resource flag "allow unordered access").
pub const UNORDERED: u16 = 0x80;
/// What the creation was handed: bytes to copy in, memory to use.
pub const INIT_DATA: u8 = 1;
pub const INIT_MEMORY: u8 = 2;
/// Not known (the creation's beginning was not seen).
pub const INIT_UNKNOWN: u8 = 0x80;
/// The memory flags that say what kind of object it is (bits 0-1 and 3-4
/// pick the allocator, bit 2 says the object owns its memory, bits 7-12 are
/// the title's tag of the object's type); the rest differs object by object.
const FLAGS_KEPT: u16 = 0x1f9f;

/// What the title's code knew of a buffer when it made it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Made {
    /// Where the creation returns to (an image offset; 0: not the title's).
    pub path: u32,
    /// Where that code returns to: the place that decides what to make.
    pub place: u32,
    /// The object's usage word (+0xe) and memory flags (+0x10, [`FLAGS_KEPT`]).
    pub usage: u16,
    pub flags: u16,
    /// [`INIT_DATA`], [`INIT_MEMORY`], [`INIT_UNKNOWN`].
    pub init: u8,
    /// The object's class in the title: its table's image offset.
    pub table: u32,
}

/// A row of the loader's table: buffers made at `place` whose usage word has
/// every bit of `usage` are of `class`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub place: u32,
    pub usage: u16,
    pub class: Class,
}

/// What the launcher hands over, each part only if the title's bytes there
/// are the ones expected.
#[derive(Clone, Debug, Default)]
pub struct Told {
    /// Where the creation returns to in the constructor of buffers that come
    /// in loaded resources (title+0x4ec5496).
    pub placed: Option<u32>,
    /// The image offset of the three words the creation translates addresses
    /// with (title+0x9e1dac0: memory in `[first, first + second)` is handed
    /// to the card at `address - first + third`).
    pub translation: Option<usize>,
    pub rows: Vec<Row>,
}

/// The class of a buffer made as `made`, and what decides it.
pub fn class_of(made: &Made, told: &Told) -> (Class, Why) {
    if made.place != 0
        && let Some(row) = told.rows.iter().find(|r| r.place == made.place && made.usage & r.usage == r.usage)
    {
        return (row.class, Why::Row);
    }
    if made.usage & UNORDERED != 0 {
        return (Class::Unknown, Why::ShadersMay);
    }
    if made.path != 0 && told.placed == Some(made.path) {
        return (Class::WrittenOnce, Why::Loaded);
    }
    if made.init != INIT_UNKNOWN && made.init & INIT_DATA != 0 {
        return (Class::WrittenOnce, Why::Filled);
    }
    if made.init == 0 {
        return (Class::Unknown, Why::Empty);
    }
    (Class::Unknown, Why::Nothing)
}

/// What the switch asks: nothing (0), to keep the table and say (1: `look`),
/// to act (2: `1`).
fn mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    // Read once, here: the switch of the buffer classes.
    *MODE.get_or_init(|| mode_of(&std::env::var("VICTORY_PORT_CLASSES").unwrap_or_default()))
}

fn mode_of(text: &str) -> u8 {
    match text.trim() {
        "1" => 2,
        t if t.eq_ignore_ascii_case("look") => 1,
        _ => 0,
    }
}

/// The switch's place among those that change while the title runs
/// (`VICTORY_AB`, diagnostics).
fn changing() -> Option<u32> {
    #[cfg(feature = "diagnostics")]
    {
        static BIT: OnceLock<Option<u32>> = OnceLock::new();
        *BIT.get_or_init(|| crate::ab::bit("VICTORY_PORT_CLASSES"))
    }
    #[cfg(not(feature = "diagnostics"))]
    None
}

/// Whether the launcher is to patch the title's buffer creation and
/// destructor (and its lock).
pub fn wanted() -> bool {
    mode() != 0 || changing().is_some()
}

/// Whether the card-only rows read for the classes are used by the buffer
/// port (`crate::port_buffers`, `crate::cardonly`): with `VICTORY_PORT_CLASSES=1`,
/// or when a run changes the switch while the title runs. Those rows cannot
/// change with it: a copy that was card-only holds bytes title memory does
/// not, and turning it back would send older bytes up over the card's, so
/// they are on for the whole of such a run.
pub fn rows() -> bool {
    mode() == 2 || changing().is_some()
}

/// Whether the hooks are in and the table is kept.
static WORKING: AtomicBool = AtomicBool::new(false);
/// Whether the table ever held a buffer (one load on the paths that ask).
static ANY: AtomicBool = AtomicBool::new(false);

/// Whether the table holds, or ever held, a buffer.
#[inline]
pub(crate) fn any() -> bool {
    ANY.load(Relaxed)
}

#[cfg(test)]
thread_local! {
    /// This thread's test acts, in this frame (other tests count the real one on).
    static TEST: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

/// The frame answers are withheld by.
fn frame_now() -> u32 {
    #[cfg(test)]
    if let Some(frame) = TEST.get() {
        return frame;
    }
    crate::frame::current() as u32
}

/// Whether refreshes are answered by class now.
#[inline]
pub(crate) fn acting() -> bool {
    if !ANY.load(Relaxed) {
        return false;
    }
    #[cfg(test)]
    if TEST.get().is_some() {
        return true;
    }
    #[cfg(feature = "diagnostics")]
    if let Some(bit) = changing() {
        return crate::ab::on(bit);
    }
    mode() == 2
}

static TOLD: OnceLock<Told> = OnceLock::new();

/// Told by the launcher before the title runs (after
/// [`crate::callers::title_image`]). The first telling stays.
pub fn adopt(told: Told) {
    let rows = told.rows.len();
    let (placed, translation) = (told.placed, told.translation);
    if TOLD.set(told).is_ok() && wanted() {
        tracing::warn!(
            rows,
            placed = ?placed.map(|p| format!("title+{p:#x}")),
            translation = ?translation.map(|t| format!("title+{t:#x}")),
            "buffer classes (VICTORY_PORT_CLASSES): every buffer object the title makes is kept with what its code knew of it{}",
            if mode() == 2 || changing().is_some() {
                "; a buffer without unordered access whose bytes were there when it was made is taken once and not watched after that"
            } else {
                "; nothing else changes (look)"
            }
        );
    }
}

/// Told by the launcher: which of the three places tell the layer. The table
/// is kept only with all three (a buffer whose end is not told would stay).
pub fn hooked(making: bool, made: bool, gone: bool) {
    let all = making && made && gone && crate::callers::title().is_some();
    WORKING.store(all, Relaxed);
    if wanted() && !all {
        tracing::warn!(making, made, gone, "buffer classes: not working, the title's buffer creation or destructor does not tell the layer (their bytes differ, or no image was named)");
    }
}

/// Where the hooks are, for `victory_loader::buffer_hook::apply`.
pub fn making_hook() -> usize {
    making as *const () as usize
}
pub fn made_hook() -> usize {
    made as *const () as usize
}
pub fn gone_hook() -> usize {
    gone as *const () as usize
}

/// The registers the loader's stub keeps, by their place in what it hands
/// over (`victory_loader::buffer_hook::KEPT`).
const R15: usize = 0;
const R14: usize = 1;
const R13: usize = 2;
const R12: usize = 3;
const RDI: usize = 4;
const RSI: usize = 5;
const RBP: usize = 6;
const RBX: usize = 7;
const RDX: usize = 12;
const RCX: usize = 13;

/// Return addresses kept of a creation: the factory's, and the place's.
const DEPTH: usize = 2;

/// The first `N` return addresses above a routine of the title's whose first
/// instruction has not run yet, with the stack pointer `stack` and the
/// registers `kept`: each as an image offset (0 where it is not the title's,
/// and after the walk ends).
///
/// # Safety
/// `stack` is the calling thread's stack pointer at that instruction and
/// `kept` its registers there.
pub(crate) unsafe fn callers<const N: usize>(stack: usize, kept: &[usize; 15]) -> [u32; N] {
    use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, RtlLookupFunctionEntry, RtlVirtualUnwind, UNW_FLAG_NHANDLER};
    /// The unwind writes the context with aligned stores.
    #[repr(C, align(16))]
    struct Aligned(CONTEXT);
    let mut out = [0u32; N];
    let (mut low, mut high) = (0usize, 0usize);
    // SAFETY: valid out pointers.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadStackLimits(&mut low, &mut high) };
    let on_stack = |at: u64| low as u64 <= at && at.saturating_add(8) <= high as u64 && at % 8 == 0;
    if !on_stack(stack as u64) {
        return out;
    }
    // SAFETY: plain data, filled in below.
    let mut context: Aligned = unsafe { std::mem::zeroed() };
    let c = &mut context.0;
    // SAFETY: on the thread's stack (checked above): where the routine returns to.
    c.Rip = unsafe { *(stack as *const u64) };
    c.Rsp = stack as u64 + 8;
    (c.Rbx, c.Rbp, c.Rsi, c.Rdi) = (kept[RBX] as u64, kept[RBP] as u64, kept[RSI] as u64, kept[RDI] as u64);
    (c.R12, c.R13, c.R14, c.R15) = (kept[R12] as u64, kept[R13] as u64, kept[R14] as u64, kept[R15] as u64);
    for slot in &mut out {
        let Some(offset) = crate::callers::in_title(c.Rip as usize) else {
            return out;
        };
        *slot = offset as u32;
        if !on_stack(c.Rsp) {
            return out;
        }
        let mut base = 0u64;
        // SAFETY: a lookup in the loaded modules' function tables.
        let entry = unsafe { RtlLookupFunctionEntry(c.Rip, &mut base, std::ptr::null_mut()) };
        if entry.is_null() {
            // (Code of the title's without unwind data is not guessed at.)
            return out;
        }
        // The unwind data's fourth byte names a frame register (low four
        // bits; 0: none) that the unwind reads the stack through.
        // SAFETY: the entry and its unwind data lie in a loaded module.
        let frame_register = unsafe { *((base + u64::from((*entry).Anonymous.UnwindData) + 3) as *const u8) } & 15;
        if frame_register != 0 {
            // SAFETY: the sixteen registers lie in the context in the
            // processor's order, from `Rax`.
            let value = unsafe { *(&raw const c.Rax).add(frame_register as usize) };
            if !on_stack(value & !7) {
                return out;
            }
        }
        let (mut data, mut frame) = (std::ptr::null_mut(), 0u64);
        // SAFETY: a context of this thread's and the entry found for its
        // instruction; the stack it reads through was checked.
        unsafe { RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, c.Rip, entry, c, &mut data, &mut frame, std::ptr::null_mut()) };
        if c.Rip == 0 {
            return out;
        }
    }
    out
}

/// What the creation's beginning saw, kept for its end on the same thread.
#[derive(Clone, Copy)]
struct Began {
    object: usize,
    init: u8,
    stack: [u32; DEPTH],
}

thread_local! {
    static BEGAN: std::cell::Cell<Option<Began>> = const { std::cell::Cell::new(None) };
}

/// The title's buffer creation begins: `rcx` is the object, `rdx` the
/// initialiser or null.
pub extern "system" fn making(kept: *const [usize; 15], stack: usize) {
    if kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    let kept = unsafe { &*kept };
    // The title's constants tables over card memory of ours (`VICTORY_CONSTANTS_TABLE`,
    // `crate::consttable`): first, so that what is noted below is what the creation will do.
    crate::consttable::making(kept, stack);
    if !WORKING.load(Relaxed) {
        return;
    }
    let (object, init_at) = (kept[RCX], kept[RDX]);
    let mut init = 0u8;
    if init_at != 0 {
        // The initialiser: data to copy in, its bytes, memory to use.
        let mut words = [0u8; 24];
        if crate::host::read_into(init_at as *const u8, &mut words) {
            let word = |i: usize| u64::from_le_bytes(words[i * 8..i * 8 + 8].try_into().unwrap_or_default());
            if word(0) != 0 && word(1) != 0 {
                init |= INIT_DATA;
            }
            if word(2) != 0 {
                init |= INIT_MEMORY;
            }
        } else {
            init = INIT_UNKNOWN;
        }
    }
    // SAFETY: the routine's first instruction has not run: the stack pointer
    // and registers are its caller's.
    let stack = unsafe { callers::<DEPTH>(stack, kept) };
    BEGAN.set(Some(Began { object, init, stack }));
}

/// The first words of the title's buffer object (read at title+0x6dc20).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Object {
    /// +0x00: its table, as an image offset (0: not in the image).
    table: u32,
    /// +0x08, +0x0c (low 12 bits): elements and the bytes of one.
    count: u32,
    size: u16,
    /// +0x0e, +0x10.
    usage: u16,
    flags: u16,
    /// +0x18: its memory, as the title's processor addresses it.
    memory: u64,
}

impl Object {
    fn bytes(&self) -> u64 {
        u64::from(self.count) * u64::from(self.size)
    }

    fn of(words: &[u8; 0x20]) -> Object {
        let u = |at: usize, n: usize| {
            let mut b = [0u8; 8];
            b[..n].copy_from_slice(&words[at..at + n]);
            u64::from_le_bytes(b)
        };
        Object {
            table: crate::callers::in_title(u(0, 8) as usize).unwrap_or(0) as u32,
            count: u(8, 4) as u32,
            size: u(0xc, 2) as u16 & 0xfff,
            usage: u(0xe, 2) as u16,
            flags: u(0x10, 2) as u16,
            memory: u(0x18, 8),
        }
    }

    fn read(at: usize) -> Option<Object> {
        let mut words = [0u8; 0x20];
        (at >= 0x1_0000 && crate::host::read_into(at as *const u8, &mut words)).then(|| Object::of(&words))
    }
}

/// The title's three words for the address the card is handed: (first,
/// length, the card's first).
fn translation() -> Option<[u64; 3]> {
    let (base, size) = crate::callers::title()?;
    let at = TOLD.get()?.translation?;
    if at + 24 > size {
        return None;
    }
    // SAFETY: inside the title's mapped image (its data, always readable).
    Some([0, 8, 16].map(|i| unsafe { ((base + at + i) as *const u64).read_unaligned() }))
}

/// The address the card reads memory at that the processor has at `at`, by
/// the title's words `t`.
fn card_address(at: u64, t: Option<[u64; 3]>) -> u64 {
    match t {
        Some([first, len, card]) if at >= first && at - first < len => at - first + card,
        _ => at,
    }
}

/// The title's buffer creation ends: `rsi` is the object, `bl` whether it
/// was made.
pub extern "system" fn made(kept: *const [usize; 15], _stack: usize) {
    if !WORKING.load(Relaxed) || kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    let kept = unsafe { &*kept };
    let (object, ok) = (kept[RSI], kept[RBX] as u8 != 0);
    let began = BEGAN.take().filter(|b| b.object == object);
    if !ok {
        return;
    }
    let Some(o) = Object::read(object) else {
        return;
    };
    if o.memory == 0 || o.bytes() == 0 || o.bytes() > u64::from(u32::MAX) {
        return;
    }
    let (init, stack) = began.map_or((INIT_UNKNOWN, [0; DEPTH]), |b| (b.init, b.stack));
    let made = Made { path: stack[0], place: stack[1], usage: o.usage, flags: o.flags & FLAGS_KEPT, init, table: o.table };
    let start = card_address(o.memory, translation());
    // The heap's unordered-access buffers the form took or would take (`crate::uaheap`).
    #[cfg(windows)]
    crate::uaheap::made(object, o.memory, o.bytes());
    // The owned resources count it and own those made with bytes (`crate::ownres`).
    crate::ownres::buffer_made(object as u64, start, o.bytes(), &made);
    let frame = crate::frame::current();
    table_mut().insert(start, o.bytes() as u32, object as u64, made, TOLD.get(), frame);
    ANY.store(true, Relaxed);
}

/// What the table holds of the way of making of a creation now running on
/// this thread (`crate::cardua`, asked at the creation's allocation).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WaySoFar {
    /// The way of making, as [`made`] will key it.
    pub(crate) made: Made,
    /// Whether the table has the way (it made a buffer of it before).
    pub(crate) known: bool,
    /// Its buffers ended by the title's destructor so far.
    pub(crate) ended: u64,
    /// Its buffers the title locked, whatever their class.
    pub(crate) locks: u64,
    /// Its class by what the title's code says (a row, the usage word).
    pub(crate) class: Class,
    /// Every buffer of it so far lay in memory the title asked for
    /// write-combined (and there was one).
    pub(crate) write_combined: bool,
}

/// [`WaySoFar`] of the creation of `object` on this thread, asked inside
/// title+0x6dc20 before the object owns memory: its flags are taken with the
/// "owns its memory" bit (+0x10 bit 2), which the creation sets right after
/// an allocation and [`made`] reads. `None` if the creation's beginning was
/// not told on this thread or the object cannot be read.
pub(crate) fn way_so_far(object: usize) -> Option<WaySoFar> {
    if !WORKING.load(Relaxed) {
        return None;
    }
    let began = BEGAN.get().filter(|b| b.object == object)?;
    let o = Object::read(object)?;
    let made = Made { path: began.stack[0], place: began.stack[1], usage: o.usage, flags: (o.flags | 4) & FLAGS_KEPT, init: began.init, table: o.table };
    let by_code = TOLD.get().map_or(Class::Unknown, |t| class_of(&made, t).0);
    let found = with(|table| {
        table.by_made.get(&made).map(|&i| {
            let k = &table.kinds[i as usize];
            (k.count.load(Relaxed).saturating_sub(k.alive.load(Relaxed)), k.locks.load(Relaxed), k.memory.load(Relaxed) == 1)
        })
    })
    .flatten();
    Some(match found {
        Some((ended, locks, write_combined)) => WaySoFar { made, known: true, ended, locks, class: by_code, write_combined },
        None => WaySoFar { made, class: by_code, ..WaySoFar::default() },
    })
}

/// The title's buffer destructor begins: `rcx` is the object.
pub extern "system" fn gone(kept: *const [usize; 15], _stack: usize) {
    if (!ANY.load(Relaxed) && !crate::ownres::wanted()) || kept.is_null() {
        return;
    }
    // SAFETY: the stub's kept registers, on this thread's stack.
    let object = unsafe { (*kept)[RCX] };
    let Some(o) = Object::read(object) else {
        return;
    };
    if o.memory == 0 {
        return;
    }
    let start = card_address(o.memory, translation());
    #[cfg(windows)]
    crate::uaheap::gone(o.memory);
    crate::ownres::buffer_gone(object as u64, start);
    table_mut().end(start, object as u64);
}

/// No copy: the mark of a buffer nothing has taken.
const NOBODY: u32 = u32::MAX;

/// A buffer object of the title's that is alive.
struct Entry {
    len: u32,
    kind: u16,
    class: AtomicU8,
    /// Diagnostics: bits of what the census saw of it ([`SEEN_DIFFERED`]..).
    seen: AtomicU8,
    /// The title's object.
    object: u64,
    /// The copies that took it whole since it was made and since the last
    /// write told of (their numbers' low 32 bits; [`NOBODY`]: none).
    taken: [AtomicU32; 2],
    /// Counts the writes told of: a taking that began before one does not
    /// count.
    writes: AtomicU32,
    /// The frame from which it is answered again after a write told of.
    quiet: AtomicU32,
}

#[cfg(feature = "diagnostics")]
const SEEN_DIFFERED: u8 = 1;
#[cfg(feature = "diagnostics")]
const SEEN_REFRESHED: u8 = 2;
const SEEN_LOCKED: u8 = 4;

impl Entry {
    fn class(&self) -> Class {
        Class::of(self.class.load(Relaxed))
    }

    fn taken_by(&self, copy: u32) -> bool {
        self.taken.iter().any(|t| t.load(Relaxed) == copy)
    }

    fn forget_takings(&self) {
        self.taken.iter().for_each(|t| t.store(NOBODY, Relaxed));
    }
}

/// What is counted of the buffers made one way ([`Made`]).
#[derive(Default)]
struct Kind {
    made: Made,
    class: AtomicU8,
    why: u8,
    /// Where the title's allocator put its buffers: bit 0 some in memory the
    /// title asked for write-combined (`PAGE_WRITECOMBINE`, 0x400), bit 1
    /// some elsewhere (`crate::cardua`).
    memory: AtomicU8,
    /// Buffers made, alive, and their bytes.
    count: AtomicU64,
    alive: AtomicU64,
    bytes: AtomicU64,
    alive_bytes: AtomicU64,
    /// Of its buffers classed written once: locked by the title; found
    /// changed by the rotating check; written with the layer told.
    locked: AtomicU64,
    changed: AtomicU64,
    written: AtomicU64,
    /// Buffers of it the title locked, whatever their class.
    locks: AtomicU64,
    /// Reads of its buffers by the title's processor that `crate::readsites` saw (its windows
    /// only; `crate::cardua`'s census).
    reads: AtomicU64,
    /// Title copies (`memcpy`, `memmove` through the layer's wrapper) out of
    /// its buffers, when they are booked ([`title_copied`]): what the title
    /// reads whether or not the bytes are landed.
    copied: AtomicU64,
    /// Whether the place lost its class.
    demoted: AtomicBool,
    #[cfg(feature = "diagnostics")]
    census: Census,
}

/// Diagnostics, over the copy-changes windows (`crate::copychanges`): what
/// the layer did for the buffers of a kind.
#[cfg(feature = "diagnostics")]
#[derive(Default)]
struct Census {
    /// Refreshes, of them known to copy nothing, answered by a seal,
    /// answered by class; of copies shaders are declared to write.
    refreshes: AtomicU64,
    known: AtomicU64,
    sealed: AtomicU64,
    classed: AtomicU64,
    shaders: AtomicU64,
    /// Nanoseconds in them; bytes in submissions' askings; bytes taken again
    /// as written, of them differing, taken first.
    ns: AtomicU64,
    asked: AtomicU64,
    written: AtomicU64,
    differed: AtomicU64,
    first: AtomicU64,
    /// Buffers refreshed at all, and those with bytes that differed.
    buffers: AtomicU64,
    differing: AtomicU64,
    /// Bytes sent up and fetched of copies that are one buffer of it.
    moved: [AtomicU64; 2],
    /// Guard faults on its memory.
    faults: AtomicU64,
    /// Bytes found differing by a refresh that lie inside its buffers (by
    /// whatever copy: a window's refresh counts here for the buffer it
    /// found them in).
    inside: AtomicU64,
}

/// The most kinds kept: more are counted as one.
const MOST_KINDS: usize = 4096;
/// The most buffers kept: more are not kept (and counted).
const MOST: usize = 400_000;
/// A place loses its class when this many of its buffers failed.
const DEMOTE_AFTER: u64 = 4;
/// One answer in this many is compared with title memory.
const CHECK_EVERY: u64 = 16;
/// The most buffers one range is looked for in (more: not answered).
const COVER_MOST: usize = 16;
/// The most the rotating check compares in one go, and in a frame.
const CHECK_PIECE: usize = 64 << 10;
const CHECK_A_FRAME: u64 = 256 << 10;

#[derive(Default)]
struct Table {
    /// By the address the card reads it at. No two share a byte.
    by_start: BTreeMap<u64, Entry>,
    kinds: Vec<Kind>,
    by_made: HashMap<Made, u16>,
}

/// Since the start: buffers told made, ended by the destructor, replaced by
/// one made over them, forgotten with their memory, not kept for room;
/// destructors of buffers the table did not hold.
static COUNTS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
/// Since the last line: refreshes answered by class; first takings and their
/// bytes; answers withheld for a write told of; rotating checks, their bytes,
/// and those that found a difference; locks of the title's on buffers
/// classed written once; writes told of over them.
static DONE: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];

static TABLE: RwLock<Option<Table>> = RwLock::new(None);

struct TableMut(std::sync::RwLockWriteGuard<'static, Option<Table>>);

fn table_mut() -> TableMut {
    let mut guard = TABLE.write().unwrap_or_else(|e| e.into_inner());
    guard.get_or_insert_with(Table::default);
    TableMut(guard)
}

impl TableMut {
    fn insert(&mut self, start: u64, len: u32, object: u64, made: Made, told: Option<&Told>, frame: u64) {
        if let Some(table) = self.0.as_mut() {
            table.insert(start, len, object, made, told, frame);
        }
    }

    fn end(&mut self, start: u64, object: u64) {
        if let Some(table) = self.0.as_mut() {
            table.end(start, object);
        }
    }
}

fn with<T>(f: impl FnOnce(&Table) -> T) -> Option<T> {
    TABLE.read().unwrap_or_else(|e| e.into_inner()).as_ref().map(f)
}

impl Table {
    /// The kind of `made`, made if it is new.
    fn kind(&mut self, made: Made, told: Option<&Told>) -> u16 {
        if let Some(&i) = self.by_made.get(&made) {
            return i;
        }
        // Beyond the room: one kind for all of them, of no class.
        let (made, class, why) = if self.kinds.len() + 1 >= MOST_KINDS {
            (Made { path: u32::MAX, place: u32::MAX, ..Made::default() }, Class::Unknown, Why::Nothing)
        } else {
            let (class, why) = told.map_or((Class::Unknown, Why::Nothing), |t| class_of(&made, t));
            (made, class, why)
        };
        if let Some(&i) = self.by_made.get(&made) {
            return i;
        }
        let i = self.kinds.len() as u16;
        self.kinds.push(Kind { made, class: AtomicU8::new(class as u8), why: why as u8, ..Kind::default() });
        self.by_made.insert(made, i);
        i
    }

    /// The buffers that share a byte with `[start, end)`, by their starts.
    fn over(&self, start: u64, end: u64) -> Vec<u64> {
        if start >= end {
            return Vec::new();
        }
        let mut found: Vec<u64> = self.by_start.range(start..end).map(|(&s, _)| s).collect();
        if let Some((&s, e)) = self.by_start.range(..start).next_back()
            && s + u64::from(e.len) > start
        {
            found.push(s);
        }
        found
    }

    fn remove(&mut self, start: u64) -> Option<Entry> {
        let entry = self.by_start.remove(&start)?;
        let kind = &self.kinds[entry.kind as usize];
        kind.alive.fetch_sub(1, Relaxed);
        kind.alive_bytes.fetch_sub(u64::from(entry.len), Relaxed);
        Some(entry)
    }

    /// The title made the buffer `object` at `start` of `len` bytes as `made`.
    fn insert(&mut self, start: u64, len: u32, object: u64, made: Made, told: Option<&Told>, frame: u64) {
        COUNTS[0].fetch_add(1, Relaxed);
        // What was there is no more (its destructor was not seen, or it is
        // this object made again).
        for old in self.over(start, start.saturating_add(u64::from(len))) {
            self.remove(old);
            COUNTS[2].fetch_add(1, Relaxed);
        }
        if self.by_start.len() >= MOST {
            COUNTS[4].fetch_add(1, Relaxed);
            return;
        }
        let kind = self.kind(made, told);
        let row = &self.kinds[kind as usize];
        let combined = crate::shadow::is_write_combined(start, u64::from(len).max(1));
        if made.usage & UNORDERED != 0 {
            UA_LOW.fetch_min(start, Relaxed);
            UA_HIGH.fetch_max(start.saturating_add(u64::from(len)), Relaxed);
        }
        row.memory.fetch_or(if combined { 1 } else { 2 }, Relaxed);
        row.count.fetch_add(1, Relaxed);
        row.alive.fetch_add(1, Relaxed);
        row.bytes.fetch_add(u64::from(len), Relaxed);
        row.alive_bytes.fetch_add(u64::from(len), Relaxed);
        let class = row.class.load(Relaxed);
        self.by_start.insert(
            start,
            Entry {
                len,
                kind,
                class: AtomicU8::new(class),
                seen: AtomicU8::new(0),
                object,
                taken: [const { AtomicU32::new(NOBODY) }; 2],
                writes: AtomicU32::new(0),
                // (A buffer is answered from the frame after it was made.)
                quiet: AtomicU32::new(frame as u32 + 1),
            },
        );
    }

    /// The title ends the buffer `object`, whose memory the card reads at
    /// `start`.
    fn end(&mut self, start: u64, object: u64) {
        if self.by_start.get(&start).is_some_and(|e| e.object == object) {
            self.remove(start);
            COUNTS[1].fetch_add(1, Relaxed);
        } else {
            COUNTS[5].fetch_add(1, Relaxed);
        }
    }

    /// The buffers that hold all of `[from, to)` between them, with no byte
    /// of it outside a buffer; none if a byte is.
    fn cover(&self, from: u64, to: u64) -> Option<Vec<(u64, &Entry)>> {
        if from >= to {
            return None;
        }
        let (&start, first) = self.by_start.range(..=from).next_back()?;
        let mut end = start + u64::from(first.len);
        if end <= from {
            return None;
        }
        let mut found = vec![(start, first)];
        if end >= to {
            return Some(found);
        }
        // It reaches past its first buffer. Most such ranges run to the end
        // of a copy, over memory that is no buffer's (a view with no length):
        // its last byte must lie in a buffer too, or there is nothing to walk.
        self.at(to - 1)?;
        while end < to {
            let (&next, entry) = self.by_start.range(end..).next()?;
            if next != end || found.len() >= COVER_MOST {
                return None;
            }
            found.push((next, entry));
            end = next + u64::from(entry.len);
        }
        Some(found)
    }

    /// The one buffer that holds `at`.
    fn at(&self, at: u64) -> Option<(u64, &Entry)> {
        let (&start, entry) = self.by_start.range(..=at).next_back()?;
        (at - start < u64::from(entry.len)).then_some((start, entry))
    }

    /// A buffer of `kind` classed written once failed (`how`: 0 locked, 1
    /// found changed). Whether to say it (the first two of each place). A
    /// place loses its class after [`DEMOTE_AFTER`] buffers found changed:
    /// its code does write them after they are made, with nothing telling.
    /// A lock ends the class of the buffer locked and of no other: the
    /// title may lock a buffer to read it, and those it writes this way it
    /// tells of each time.
    fn failed(&self, kind: u16, how: usize) -> bool {
        let row = &self.kinds[kind as usize];
        let n = match how {
            0 => row.locked.fetch_add(1, Relaxed),
            _ => row.changed.fetch_add(1, Relaxed),
        } + 1;
        let all = row.changed.load(Relaxed);
        if all >= DEMOTE_AFTER && !row.demoted.swap(true, Relaxed) {
            row.class.store(Class::Unknown as u8, Relaxed);
            // (Its buffers alive lose the class where they are next asked about.)
            tracing::warn!(
                made = %said(&row.made),
                failed = all,
                "buffer classes: a place of the title whose buffers were classed written once loses the class: its buffers are written after they are made (VICTORY_PORT_CLASSES)"
            );
        }
        n <= 2
    }
}

/// [`said`] for other modules (`crate::uaheap`'s lines).
pub(crate) fn said_made(made: &Made) -> String {
    said(made)
}

/// How a creation reads in the log.
fn said(made: &Made) -> String {
    let at = |offset: u32| match offset {
        0 => "not seen".to_owned(),
        u32::MAX => "others".to_owned(),
        o => format!("title+{o:#x}"),
    };
    format!(
        "{} < {}, usage {:#x}, memory flags {:#x}, {}, table {}",
        at(made.path),
        at(made.place),
        made.usage,
        made.flags,
        match made.init {
            0 => "made empty",
            INIT_DATA => "bytes copied in",
            INIT_MEMORY => "memory brought",
            3 => "bytes copied into memory brought",
            _ => "initialiser not seen",
        },
        at(made.table)
    )
}

/// An entry's class as it is now: its own, unless its place lost it.
fn class_now(table: &Table, entry: &Entry) -> Class {
    let class = entry.class();
    if class == Class::WrittenOnce && table.kinds[entry.kind as usize].demoted.load(Relaxed) {
        entry.class.store(Class::Unknown as u8, Relaxed);
        return Class::Unknown;
    }
    class
}

/// What a refresh of a range of a copy is, by the classes of the buffers
/// there ([`answer`]).
pub(crate) enum Answer {
    /// Every byte of it lies in buffers classed written once that the copy
    /// took whole since they were made and since the last write told of:
    /// nothing to do.
    Held,
    /// Every byte of it lies in buffers classed written once, of which the
    /// copy has yet to take some: what it is to take ([`took`] after it).
    Take(Taking),
    /// Neither: as before.
    No,
}

/// What a refresh of `[address, address + len)` of the copy numbered `id`,
/// which holds title memory `copy`, is. One lock for reading and one walk
/// of the table, nothing asked. Not to be taken: while a write told of is
/// fresh; buffers the copy does not hold whole (it could not answer for the
/// rest of one, and would take it at every refresh); a buffer that is two
/// other copies' already (a third would take it every time and never be
/// answered: it stays with the watch).
pub(crate) fn answer(id: u64, copy: (usize, usize), address: usize, len: usize) -> Answer {
    if !acting() || len == 0 {
        return Answer::No;
    }
    let frame = frame_now();
    let id = id as u32;
    with(|table| {
        let Some(found) = table.cover(address as u64, (address as u64).saturating_add(len as u64)) else {
            return Answer::No;
        };
        let mut held = true;
        for (_, e) in &found {
            if class_now(table, e) != Class::WrittenOnce {
                return Answer::No;
            }
            if frame < e.quiet.load(Relaxed) {
                DONE[3].fetch_add(1, Relaxed);
                return Answer::No;
            }
            if !e.taken_by(id) {
                // (No room for this copy's mark.)
                if e.taken.iter().all(|t| t.load(Relaxed) != NOBODY) {
                    return Answer::No;
                }
                held = false;
            }
        }
        if held {
            return Answer::Held;
        }
        let (Some(first), Some(last)) = (found.first(), found.last()) else {
            return Answer::No;
        };
        let (from, to) = (first.0 as usize, (last.0 + u64::from(last.1.len)) as usize);
        if from < copy.0 || to > copy.1 {
            return Answer::No;
        }
        Answer::Take(Taking { from, to, of: found.iter().map(|(s, e)| (*s, e.writes.load(Relaxed))).collect() })
    })
    .unwrap_or(Answer::No)
}

/// Whether [`answer`] is [`Answer::Held`] for the copy numbered `copy`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn holds(copy: u64, address: usize, len: usize) -> bool {
    matches!(answer(copy, (0, usize::MAX), address, len), Answer::Held)
}

/// A refresh [`holds`] answered (for the line).
#[inline]
pub(crate) fn answered() {
    DONE[0].fetch_add(1, Relaxed);
}

/// If this answer, for `[from, to)`, is one the rotating check looks at:
/// the piece of it to compare (all of a range of up to [`CHECK_PIECE`]
/// bytes, else one piece of it, another each time). One answer in
/// [`CHECK_EVERY`], and no more than [`CHECK_A_FRAME`] bytes in a frame: the
/// compare runs where the refresh was due, on the submitting thread.
pub(crate) fn check_now(from: usize, to: usize) -> Option<(usize, usize)> {
    static N: AtomicU64 = AtomicU64::new(0);
    static FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
    static USED: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Relaxed);
    if !n.is_multiple_of(CHECK_EVERY) || from >= to {
        return None;
    }
    let frame = crate::frame::current();
    if FRAME.swap(frame, Relaxed) != frame {
        USED.store(0, Relaxed);
    }
    let (a, b) = piece_of(from, to, n / CHECK_EVERY);
    (USED.fetch_add((b - a) as u64, Relaxed) < CHECK_A_FRAME).then_some((a, b))
}

/// The `turn`th piece of [`CHECK_PIECE`] bytes of `[from, to)`, round and
/// round; the range itself if it is no longer than one.
fn piece_of(from: usize, to: usize, turn: u64) -> (usize, usize) {
    let len = to - from;
    if len <= CHECK_PIECE {
        return (from, to);
    }
    let at = from + (turn % len.div_ceil(CHECK_PIECE) as u64) as usize * CHECK_PIECE;
    (at, (at + CHECK_PIECE).min(to))
}

/// The rotating check compared `[from, to)` of a copy with title memory;
/// `differing`: whether a byte differed. If one did, the buffers there lose
/// their class and the place is said; the caller makes the copy take its
/// memory anew.
pub(crate) fn checked(from: usize, to: usize, differing: bool) {
    DONE[4].fetch_add(1, Relaxed);
    DONE[5].fetch_add((to - from) as u64, Relaxed);
    if !differing {
        return;
    }
    DONE[6].fetch_add(1, Relaxed);
    with(|table| {
        for (start, entry) in table.cover(from as u64, to as u64).unwrap_or_default() {
            if entry.class.swap(Class::Unknown as u8, Relaxed) != Class::WrittenOnce as u8 {
                continue;
            }
            entry.forget_takings();
            if table.failed(entry.kind, 1) {
                tracing::warn!(
                    buffer = format_args!("{start:#x}+{:#x}", entry.len),
                    made = %said(&table.kinds[entry.kind as usize].made),
                    "buffer classes: a buffer classed written once does not hold what its copy took: it is written after it was made, with nothing telling. It is watched \
                     again from here, and its copy takes it anew (VICTORY_PORT_CLASSES; the rotating check)"
                );
            }
        }
    });
}

/// What a first taking is of.
pub(crate) struct Taking {
    /// The range to take: every buffer of the refresh's range, whole.
    pub(crate) from: usize,
    pub(crate) to: usize,
    /// Each buffer's start and its count of writes told of.
    of: Vec<(u64, u32)>,
}

/// What [`answer`] says the copy is to take, if it says so.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn taking(id: u64, copy: (usize, usize), address: usize, len: usize) -> Option<Taking> {
    match answer(id, copy, address, len) {
        Answer::Take(taking) => Some(taking),
        _ => None,
    }
}

/// The copy `copy` took what `taking` named: its buffers are answered for
/// that copy from now on, those no write was told of meanwhile.
pub(crate) fn took(copy: u64, taking: &Taking) {
    DONE[1].fetch_add(1, Relaxed);
    DONE[2].fetch_add((taking.to - taking.from) as u64, Relaxed);
    with(|table| {
        for &(start, writes) in &taking.of {
            let Some(entry) = table.by_start.get(&start) else {
                continue;
            };
            let id = copy as u32;
            if entry.taken_by(id) {
                continue;
            }
            // The slot that is free (another copy may have taken the last one meanwhile: then this taking does not count).
            if !entry.taken.iter().any(|t| t.compare_exchange(NOBODY, id, Relaxed, Relaxed).is_ok()) {
                continue;
            }
            if entry.writes.load(Relaxed) != writes {
                entry.forget_takings();
            }
        }
    });
}

/// A write into title memory `[at, at + len)` that the layer is told of is
/// about to come (ours, or the kernel's for the title), at whichever address
/// the writer has it: the buffers there are not answered for two frames and
/// their copies take them anew.
pub(crate) fn writing(at: usize, len: usize) {
    if !ANY.load(Relaxed) || len == 0 {
        return;
    }
    let frame = frame_now();
    let t = translation();
    let card = card_address(at as u64, t);
    with(|table| {
        let told = |from: u64| {
            for start in table.over(from, from.saturating_add(len as u64)) {
                let Some(entry) = table.by_start.get(&start) else {
                    continue;
                };
                entry.writes.fetch_add(1, Relaxed);
                entry.quiet.store(frame + 2, Relaxed);
                let was_taken = entry.taken.iter().any(|t| t.load(Relaxed) != NOBODY);
                entry.forget_takings();
                if entry.class() == Class::WrittenOnce {
                    // (Counted for its place whether a copy had taken it or
                    // not: bytes that arrive after the buffer was made.)
                    table.kinds[entry.kind as usize].written.fetch_add(1, Relaxed);
                    if was_taken {
                        DONE[8].fetch_add(1, Relaxed);
                    }
                }
            }
        };
        told(at as u64);
        if card != at as u64 {
            told(card);
        }
    });
}

/// Title memory `[at, at + len)` is freed, allocated or mapped anew: the
/// buffers there are forgotten (the title's destructor may come later, or
/// never, for memory that went with its pool).
pub(crate) fn forget(at: usize, len: usize) {
    if !ANY.load(Relaxed) || len == 0 {
        return;
    }
    let t = translation();
    let card = card_address(at as u64, t);
    // (Looked at for reading first: most memory that changes holds no buffer.)
    let any = with(|table| {
        !table.over(at as u64, (at as u64).saturating_add(len as u64)).is_empty() || (card != at as u64 && !table.over(card, card.saturating_add(len as u64)).is_empty())
    })
    .unwrap_or(false);
    if !any {
        return;
    }
    let mut guard = TABLE.write().unwrap_or_else(|e| e.into_inner());
    let Some(table) = guard.as_mut() else {
        return;
    };
    for from in [at as u64, card] {
        for start in table.over(from, from.saturating_add(len as u64)) {
            table.remove(start);
            COUNTS[3].fetch_add(1, Relaxed);
        }
        if card == at as u64 {
            break;
        }
    }
}

/// The title locked `len` bytes at `at` (its own lock, as it returns): the
/// buffer there is one it writes through its lock. One classed written once
/// loses the class at once.
pub(crate) fn locked(at: usize, len: usize) {
    if !ANY.load(Relaxed) || len == 0 {
        return;
    }
    let card = card_address(at as u64, translation());
    with(|table| {
        let Some((start, entry)) = table.at(card) else {
            return;
        };
        if entry.seen.fetch_or(SEEN_LOCKED, Relaxed) & SEEN_LOCKED == 0 {
            table.kinds[entry.kind as usize].locks.fetch_add(1, Relaxed);
        }
        if entry.class.compare_exchange(Class::WrittenOnce as u8, Class::Unknown as u8, Relaxed, Relaxed).is_ok() {
            entry.forget_takings();
            DONE[7].fetch_add(1, Relaxed);
            if table.failed(entry.kind, 0) {
                tracing::warn!(
                    buffer = format_args!("{start:#x}+{:#x}", entry.len),
                    made = %said(&table.kinds[entry.kind as usize].made),
                    "buffer classes: the title locks a buffer classed written once: it is watched again from here (VICTORY_PORT_CLASSES; the title's own lock)"
                );
            }
        }
        // Named by what the title's lock says of it (and left to what it
        // was): a buffer shaders may write that the processor locks is read
        // back, one they cannot is written by the processor again.
        let named = if table.kinds[entry.kind as usize].made.usage & UNORDERED != 0 { Class::ReadBack } else { Class::Dynamic };
        let _ = entry.class.compare_exchange(Class::Unknown as u8, named as u8, Relaxed, Relaxed);
    });
    // Bytes of it left on the card come back before the title goes on (`crate::landread`).
    crate::landread::locked(at, len);
}

/// Whether a buffer object the title ever locked (its own lock, which its
/// read-back lock `+0x524dab0` goes through), or one classed read back or
/// dynamic, lies in `[at, at + len)` (the card's address) (`crate::cardonly`,
/// `VICTORY_LAND_AT_LOCK`). False without the table.
pub(crate) fn locked_over(at: u64, len: u64) -> bool {
    if !ANY.load(Relaxed) {
        return false;
    }
    with(|table| table.locked_over(at, len)).unwrap_or(false)
}

impl Table {
    /// [`locked_over`] of this table.
    fn locked_over(&self, at: u64, len: u64) -> bool {
        self.over(at, at.saturating_add(len)).iter().any(|start| {
            self.by_start
                .get(start)
                .is_some_and(|e| e.seen.load(Relaxed) & SEEN_LOCKED != 0 || matches!(e.class(), Class::ReadBack | Class::Dynamic))
        })
    }
}

/// The class of the buffer that holds `at`, if the table has one there.
#[allow(dead_code)]
pub(crate) fn class_at(at: u64) -> Option<Class> {
    if !ANY.load(Relaxed) {
        return None;
    }
    with(|table| table.at(at).map(|(_, e)| class_now(table, e))).flatten()
}

/// Why a buffer object is taken as read by the title's processor, or not
/// ([`unread_runs`], `crate::landread`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unread {
    /// Classed card-only (a row: shaders write it, the processor never reads it).
    CardOnly,
    /// Classed written once (filled at creation; nothing says it is read).
    WrittenOnce,
    /// No class, never locked, nor any buffer made the same way, and no read
    /// of one seen by the read census.
    Unknown,
}

/// Of `[from, to)` (the processor's addresses, as title memory and the
/// layer's copies have them), the runs that lie inside buffer objects no
/// code of the title is known to read, with why: the buffer and every
/// buffer made the same way were never locked by the title (its lock goes
/// before its reads of what shaders wrote: `+0x524dab0` goes through it),
/// it is not classed read back or dynamic, and the read census
/// (`crate::readsites`) saw no read of one. Memory outside every buffer
/// object, and buffers of the shared kind for the room beyond
/// [`MOST_KINDS`], are not in it: nothing says who reads them. Empty without
/// the table, and where the translation to the card's addresses does not
/// hold for the whole range (the table is keyed by the card's address).
pub(crate) fn unread_runs(from: usize, to: usize) -> Vec<(usize, usize, Unread)> {
    if !ANY.load(Relaxed) || from >= to {
        return Vec::new();
    }
    let t = translation();
    let (cf, cl) = (card_address(from as u64, t), card_address(to as u64 - 1, t));
    let shift = cf.wrapping_sub(from as u64);
    if cl.wrapping_sub(to as u64 - 1) != shift {
        return Vec::new();
    }
    with(|table| table.unread_runs(cf, cl + 1, shift)).unwrap_or_default()
}

impl Table {
    /// [`unread_runs`] of the card's `[cf, ct)`, given back at the card's
    /// address less `shift`.
    fn unread_runs(&self, cf: u64, ct: u64, shift: u64) -> Vec<(usize, usize, Unread)> {
        let mut out: Vec<(usize, usize, Unread)> = Vec::new();
        let first = self.by_start.range(..=cf).next_back().map_or(cf, |(&s, _)| s);
        for (&start, entry) in self.by_start.range(first..ct) {
            let end = start + u64::from(entry.len);
            if end <= cf {
                continue;
            }
            let kind = &self.kinds[entry.kind as usize];
            if kind.made.path == u32::MAX
                || entry.seen.load(Relaxed) & SEEN_LOCKED != 0
                || kind.locks.load(Relaxed) != 0
                || kind.reads.load(Relaxed) != 0
                || kind.copied.load(Relaxed) != 0
            {
                continue;
            }
            let why = match class_now(self, entry) {
                Class::CardOnly => Unread::CardOnly,
                Class::WrittenOnce => Unread::WrittenOnce,
                Class::Unknown => Unread::Unknown,
                Class::ReadBack | Class::Dynamic => continue,
            };
            let (a, b) = (start.max(cf).wrapping_sub(shift) as usize, end.min(ct).wrapping_sub(shift) as usize);
            match out.last_mut() {
                Some(last) if last.1 == a && last.2 == why => last.1 = b,
                _ => out.push((a, b, why)),
            }
        }
        out
    }
}

/// The end of the title's buffer object that holds `at` (the address the
/// card reads it at), if the table has one (`crate::refreshcut`).
pub(crate) fn object_end(at: u64) -> Option<u64> {
    if !WORKING.load(Relaxed) {
        return None;
    }
    with(|table| table.at(at).map(|(start, entry)| start + u64::from(entry.len))).flatten()
}

/// Diagnostics (the refreshes' census, `crate::copychanges`): the way of
/// making and the class of the buffer object that holds `at`, as the log
/// says them; and its start and length.
#[cfg(feature = "diagnostics")]
/// The title's processor read title memory at `at` (`crate::readsites`, a guard page's first
/// touch in a frame by an instruction not the layer's): counted for the way of making of the
/// buffer there, if the table has one.
pub(crate) fn processor_read(at: usize) {
    if !ANY.load(Relaxed) {
        return;
    }
    #[cfg(windows)]
    crate::uaheap::plain_read(at);
    let card = card_address(at as u64, translation());
    with(|table| {
        if let Some((_, entry)) = table.at(card) {
            table.kinds[entry.kind as usize].reads.fetch_add(1, Relaxed);
        }
    });
}

/// Every way of making with unordered access the table holds: (the way, buffers made, buffers
/// the title locked, reads by the processor seen: the read census's and the title copies booked
/// out of it, [`title_copied`]) (`crate::cardua`'s census).
pub(crate) fn ways_unordered() -> Vec<(Made, u64, u64, u64)> {
    with(|table| {
        table
            .kinds
            .iter()
            .filter(|k| k.made.usage & UNORDERED != 0 && k.made.path != u32::MAX)
            .map(|k| (k.made, k.count.load(Relaxed), k.locks.load(Relaxed), k.reads.load(Relaxed) + k.copied.load(Relaxed)))
            .collect()
    })
    .unwrap_or_default()
}

/// The card's addresses buffers with unordered access were made in, lowest
/// and highest (they only grow): [`title_copied`]'s first look.
static UA_LOW: AtomicU64 = AtomicU64::new(u64::MAX);
static UA_HIGH: AtomicU64 = AtomicU64::new(0);

/// A title copy (`memcpy`, `memmove`, the layer's wrapper) reads `[at, at + n)`
/// (the processor's addresses): each buffer with unordered access there
/// counts it for its way ([`Kind::copied`]). Booked whether the bytes are
/// landed or not, so that a way is "unread" only if the title copies nothing
/// out of it either (`crate::landread`, census and check forms).
pub(crate) fn title_copied(at: usize, n: usize) {
    if !ANY.load(Relaxed) || n == 0 {
        return;
    }
    let t = translation();
    let (from, to) = (card_address(at as u64, t), card_address((at + n - 1) as u64, t) + 1);
    if from >= UA_HIGH.load(Relaxed) || to <= UA_LOW.load(Relaxed) {
        return;
    }
    with(|table| table.book_copy(from, to));
}

impl Table {
    /// [`title_copied`] of the card's `[from, to)`: the ways booked.
    fn book_copy(&self, from: u64, to: u64) -> usize {
        let mut booked = 0;
        for start in self.over(from, to.max(from + 1)) {
            if let Some(entry) = self.by_start.get(&start) {
                let kind = &self.kinds[entry.kind as usize];
                if kind.made.usage & UNORDERED != 0 {
                    kind.copied.fetch_add(1, Relaxed);
                    booked += 1;
                }
            }
        }
        booked
    }
}

/// Ways with unordered access the title copied out of whose buffers the read
/// census never saw read: (the way as the log says it, copies booked), at most
/// `most` (`crate::landread`'s report).
pub(crate) fn copied_unseen(most: usize) -> Vec<(String, u64)> {
    with(|table| {
        table
            .kinds
            .iter()
            .filter(|k| k.made.usage & UNORDERED != 0 && k.made.path != u32::MAX && k.reads.load(Relaxed) == 0 && k.copied.load(Relaxed) != 0)
            .take(most)
            .map(|k| (said(&k.made), k.copied.load(Relaxed)))
            .collect()
    })
    .unwrap_or_default()
}

/// The title's processor reads `[at, at + n)` (the processor's addresses):
/// the ways of making of the buffers there count as read from now on
/// (`crate::landread`: a title copy from bytes it leaves, or would leave).
pub(crate) fn title_read(at: usize, n: usize) {
    if !ANY.load(Relaxed) || n == 0 {
        return;
    }
    let t = translation();
    let (from, to) = (card_address(at as u64, t), card_address((at + n - 1) as u64, t) + 1);
    with(|table| {
        for start in table.over(from, to.max(from + 1)) {
            if let Some(entry) = table.by_start.get(&start) {
                table.kinds[entry.kind as usize].reads.fetch_add(1, Relaxed);
            }
        }
    });
}

/// [`way_at`] of the processor's address `at` (translated to the card's).
pub(crate) fn way_at_processor(at: usize) -> Option<(String, &'static str, u64, u64)> {
    way_at(card_address(at as u64, translation()))
}

pub(crate) fn way_at(at: u64) -> Option<(String, &'static str, u64, u64)> {
    if !WORKING.load(Relaxed) {
        return None;
    }
    with(|table| {
        let (start, entry) = table.at(at)?;
        Some((said(&table.kinds[entry.kind as usize].made), class_now(table, entry).name(), start, u64::from(entry.len)))
    })
    .flatten()
}

/// The buffer object over a byte of title memory, for `crate::ownheap`'s table of what its
/// pool did not take: its way of making, where it starts as the card reads it, its bytes,
/// and of its way so far the buffers made, the buffers the title locked and the reads by
/// the title's processor that were seen.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MadeAt {
    pub(crate) made: Made,
    pub(crate) start: u64,
    pub(crate) len: u64,
    pub(crate) count: u64,
    pub(crate) locks: u64,
    pub(crate) reads: u64,
}

/// [`MadeAt`] of the processor's address `at`, if the table holds a buffer there. Nothing is
/// formatted (it is asked at every refresh the table books).
pub(crate) fn made_at_processor(at: usize) -> Option<MadeAt> {
    if !WORKING.load(Relaxed) {
        return None;
    }
    let card = card_address(at as u64, translation());
    with(|table| {
        let (start, entry) = table.at(card)?;
        let kind = &table.kinds[entry.kind as usize];
        Some(MadeAt { made: kind.made, start, len: u64::from(entry.len), count: kind.count.load(Relaxed), locks: kind.locks.load(Relaxed), reads: kind.reads.load(Relaxed) })
    })
    .flatten()
}

/// Diagnostics: what a refresh of `[from, to)` was, for the census of the
/// copy-changes windows.
#[cfg(feature = "diagnostics")]
#[derive(Default, Clone, Copy)]
pub(crate) struct Seen {
    pub(crate) known: bool,
    pub(crate) sealed: bool,
    pub(crate) classed: bool,
    pub(crate) shaders: bool,
    pub(crate) ns: u64,
    pub(crate) written: u64,
    pub(crate) differed: u64,
    pub(crate) first: u64,
}

/// Since the start, of refreshes in the copy-changes windows: those of
/// memory no buffer object holds (windows, buffers of the layer's record),
/// and those over several buffers or over a buffer and memory beside it; and
/// the bytes of the first two in submissions' askings.
#[cfg(feature = "diagnostics")]
static OUTSIDE: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// Diagnostics: `bytes` found differing by a refresh at `at` (of 64): to the
/// buffer object there, or to no object (`OUTSIDE[5]`).
#[cfg(feature = "diagnostics")]
pub(crate) fn census_differed(at: usize, bytes: u64) {
    if !ANY.load(Relaxed) {
        return;
    }
    with(|table| match table.at(at as u64) {
        Some((_, entry)) => {
            table.kinds[entry.kind as usize].census.inside.fetch_add(bytes, Relaxed);
        }
        None => {
            OUTSIDE[5].fetch_add(bytes, Relaxed);
        }
    });
}

/// Diagnostics: a refresh of `[from, to)` of a copy was done or answered
/// (`window`: the copy is a window outside the layer's buffers).
#[cfg(feature = "diagnostics")]
pub(crate) fn census(from: usize, to: usize, window: bool, seen: Seen) {
    if !ANY.load(Relaxed) || from >= to {
        return;
    }
    with(|table| {
        let Some((start, entry)) = table.at(from as u64) else {
            OUTSIDE[usize::from(!window)].fetch_add(1, Relaxed);
            return;
        };
        if to as u64 > start + u64::from(entry.len) {
            OUTSIDE[2].fetch_add(1, Relaxed);
        }
        let c = &table.kinds[entry.kind as usize].census;
        c.refreshes.fetch_add(1, Relaxed);
        c.known.fetch_add(u64::from(seen.known), Relaxed);
        c.sealed.fetch_add(u64::from(seen.sealed), Relaxed);
        c.classed.fetch_add(u64::from(seen.classed), Relaxed);
        c.shaders.fetch_add(u64::from(seen.shaders), Relaxed);
        c.ns.fetch_add(seen.ns, Relaxed);
        c.written.fetch_add(seen.written, Relaxed);
        c.differed.fetch_add(seen.differed, Relaxed);
        c.first.fetch_add(seen.first, Relaxed);
        let mut bits = SEEN_REFRESHED;
        if seen.differed != 0 {
            bits |= SEEN_DIFFERED;
        }
        let before = entry.seen.fetch_or(bits, Relaxed);
        if before & SEEN_REFRESHED == 0 {
            c.buffers.fetch_add(1, Relaxed);
        }
        if seen.differed != 0 && before & SEEN_DIFFERED == 0 {
            c.differing.fetch_add(1, Relaxed);
        }
    });
}

/// Diagnostics: a submission's asking holds `[from, to)` of a copy.
#[cfg(feature = "diagnostics")]
pub(crate) fn census_asked(from: usize, to: usize, window: bool) {
    if !ANY.load(Relaxed) || from >= to {
        return;
    }
    with(|table| match table.at(from as u64) {
        Some((_, entry)) => {
            table.kinds[entry.kind as usize].census.asked.fetch_add((to - from) as u64, Relaxed);
        }
        None => {
            OUTSIDE[3 + usize::from(!window)].fetch_add((to - from) as u64, Relaxed);
        }
    });
}

/// Diagnostics: the copy of `span` had `up` bytes sent up and `fetched`
/// fetched.
#[cfg(feature = "diagnostics")]
pub(crate) fn census_moved(span: (u64, u64), up: u64, fetched: u64) {
    if !ANY.load(Relaxed) || up + fetched == 0 {
        return;
    }
    with(|table| {
        if let Some((start, entry)) = table.at(span.0)
            && start == span.0
        {
            let c = &table.kinds[entry.kind as usize].census;
            c.moved[0].fetch_add(up, Relaxed);
            c.moved[1].fetch_add(fetched, Relaxed);
        }
    });
}

/// Diagnostics: a write of the title's faulted on a guarded block at `at`
/// (the address the writer has).
#[cfg(feature = "diagnostics")]
pub(crate) fn census_fault(at: usize) {
    if !ANY.load(Relaxed) {
        return;
    }
    let card = card_address(at as u64, translation());
    with(|table| {
        if let Some((_, entry)) = table.at(card).or_else(|| table.at(at as u64)) {
            table.kinds[entry.kind as usize].census.faults.fetch_add(1, Relaxed);
        }
    });
}

/// For the frame-rate line, over `frames` frames: the table and what the
/// classes did.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn line(frames: f64) {
    if !wanted() {
        return;
    }
    if !WORKING.load(Relaxed) {
        tracing::info!("buffer classes (VICTORY_PORT_CLASSES): not working, the title's buffer creation or destructor does not tell the layer");
        return;
    }
    let done: Vec<f64> = DONE.iter().map(|n| n.swap(0, Relaxed) as f64 / frames.max(1.0)).collect();
    let counts: Vec<u64> = COUNTS.iter().map(|n| n.load(Relaxed)).collect();
    let mb = |b: u64| b as f64 / 1048576.0;
    let by_class = with(|table| {
        // By each buffer's own class (one the title locked has its own), and
        // the ways of making by theirs.
        let mut sums = [(0u64, 0u64, 0u64); 5];
        for entry in table.by_start.values() {
            let s = &mut sums[class_now(table, entry) as usize % 5];
            s.0 += 1;
            s.1 += u64::from(entry.len);
        }
        for kind in &table.kinds {
            sums[kind.class.load(Relaxed) as usize % 5].2 += 1;
        }
        (sums, table.by_start.len(), table.kinds.len())
    });
    let Some((sums, alive, kinds)) = by_class else {
        tracing::info!("buffer classes (VICTORY_PORT_CLASSES): no buffer was told yet");
        return;
    };
    let class = |c: Class| {
        let (n, bytes, kinds) = sums[c as usize];
        format!("{n} {} ({:.1} MB, {kinds} ways of making)", c.name(), mb(bytes))
    };
    tracing::info!(
        "buffer classes (VICTORY_PORT_CLASSES, {}): {alive} title buffer objects alive, made {kinds} ways: {}, {}, {}, {}, {}; since the start {} made, {} ended by the \
         title's destructor, {} replaced by one made over them, {} forgotten with their memory, {} not kept for room, {} destructors of buffers not held; per frame: {:.0} \
         refreshes answered by class, {:.1} first takings ({:.3} MB), {:.1} answers withheld after a write told of, {:.1} looked at byte for byte ({:.3} MB) of which {:.2} \
         differed, {:.2} locks of the title's on buffers classed written once, {:.2} writes told of over ones taken",
        if acting() { "acting" } else { "looking" },
        class(Class::WrittenOnce),
        class(Class::CardOnly),
        class(Class::ReadBack),
        class(Class::Dynamic),
        class(Class::Unknown),
        counts[0],
        counts[1],
        counts[2],
        counts[3],
        counts[4],
        counts[5],
        done[0],
        done[1],
        done[2] / 1048576.0,
        done[3],
        done[4],
        done[5] / 1048576.0,
        done[6],
        done[7],
        done[8],
    );
}

/// Diagnostics: the census by way of making of the copy-changes window
/// `window` that just ended (`frames` frames), as lines and (with
/// `VICTORY_PORT_CLASSES_FILE=<path>`) as the file `<path>.<window>.tsv` of
/// every way; then what was counted in the window is cleared for the next.
/// The file's last line says whether refreshes were answered by class in
/// the window (a run may change the switch while the title runs).
#[cfg(feature = "diagnostics")]
pub(crate) fn say_census(frames: u64, window: usize) {
    if !WORKING.load(Relaxed) {
        return;
    }
    use std::fmt::Write;
    let f = frames.max(1) as f64;
    let rows = with(|table| {
        let mut rows: Vec<(u64, String, String)> = Vec::with_capacity(table.kinds.len());
        for kind in &table.kinds {
            let c = &kind.census;
            let l = |n: &AtomicU64| n.load(Relaxed);
            let cost = l(&c.ns);
            let line = format!(
                "{}: class {} ({}); {} made, {} alive ({:.2} MB alive, {:.2} MB made); the title locked {} of them; in the windows: {} refreshed, {} of them with bytes that \
                 differed; per frame {:.1} refreshes ({:.1} known to copy nothing, {:.1} by a seal, {:.1} by class, {:.1} of copies shaders write) in {:.3} ms, {:.2} MB in \
                 askings, {:.1} KB written, {:.1} KB differing, {:.1} KB first taken; {:.3} MB up and {:.3} MB fetched a traffic frame; {} guard faults; nets: {} locked, {} \
                 found changed, {} written with the layer told{}",
                said(&kind.made),
                Class::of(kind.class.load(Relaxed)).name(),
                [Why::Nothing, Why::Row, Why::Loaded, Why::Filled, Why::ShadersMay, Why::Empty][kind.why as usize % 6].name(),
                l(&kind.count),
                l(&kind.alive),
                l(&kind.alive_bytes) as f64 / 1048576.0,
                l(&kind.bytes) as f64 / 1048576.0,
                l(&kind.locks),
                l(&c.buffers),
                l(&c.differing),
                l(&c.refreshes) as f64 / f,
                l(&c.known) as f64 / f,
                l(&c.sealed) as f64 / f,
                l(&c.classed) as f64 / f,
                l(&c.shaders) as f64 / f,
                cost as f64 / 1e6 / f,
                l(&c.asked) as f64 / 1048576.0 / f,
                l(&c.written) as f64 / 1024.0 / f,
                l(&c.differed) as f64 / 1024.0 / f,
                l(&c.first) as f64 / 1024.0 / f,
                l(&c.moved[0]) as f64 / 1e6,
                l(&c.moved[1]) as f64 / 1e6,
                l(&c.faults),
                l(&kind.locked),
                l(&kind.changed),
                l(&kind.written),
                if kind.demoted.load(Relaxed) { "; the place lost its class" } else { "" },
            );
            let mut tsv = String::new();
            let m = &kind.made;
            let _ = write!(
                tsv,
                "{:#x}\t{:#x}\t{:#x}\t{:#x}\t{}\t{:#x}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                m.path,
                m.place,
                m.usage,
                m.flags,
                m.init,
                m.table,
                Class::of(kind.class.load(Relaxed)).name(),
                kind.why,
                l(&kind.count),
                l(&kind.alive),
                l(&kind.bytes),
                l(&kind.alive_bytes),
                l(&kind.locks),
                l(&c.buffers),
                l(&c.differing),
                l(&c.refreshes),
                l(&c.known),
                l(&c.sealed),
                l(&c.classed),
                l(&c.shaders),
                cost,
                l(&c.asked),
                l(&c.written),
                l(&c.differed),
                l(&c.first),
                l(&c.moved[0]),
                l(&c.moved[1]),
                l(&c.faults),
                l(&kind.locked),
                l(&kind.changed),
                l(&kind.written),
                l(&c.inside),
            );
            // By what the layer spends: the refreshes' time, then the askings' bytes.
            rows.push((cost + l(&c.asked) / 64, line, tsv));
        }
        rows.sort_by(|a, b| b.0.cmp(&a.0));
        rows
    });
    let Some(rows) = rows else {
        return;
    };
    let o: Vec<u64> = OUTSIDE.iter().map(|n| n.load(Relaxed)).collect();
    tracing::info!(
        "buffer classes: census of copy-changes window {window} ({frames} frames, the classes {}), {} ways of making; per frame {:.1} refreshes of windows and {:.1} of the layer's buffers lay \
         in no buffer object the title told of ({:.2} and {:.2} MB of them in askings), {:.1} reached past their buffer; the ways the layer spends most on:",
        if acting() { "acting" } else { "looking" },
        rows.len(),
        o[0] as f64 / f,
        o[1] as f64 / f,
        o[3] as f64 / 1048576.0 / f,
        o[4] as f64 / 1048576.0 / f,
        o[2] as f64 / f,
    );
    for (_, line, _) in rows.iter().take(40) {
        tracing::info!("buffer classes: census: {line}");
    }
    static FILE: OnceLock<Option<String>> = OnceLock::new();
    if let Some(file) = FILE.get_or_init(|| std::env::var("VICTORY_PORT_CLASSES_FILE").ok().filter(|v| !v.is_empty())) {
        let mut out = String::from(
            "path\tplace\tusage\tflags\tinit\ttable\tclass\twhy\tmade\talive\tbytes\talive_bytes\tlocked_by_title\trefreshed_buffers\tdiffering_buffers\trefreshes\tknown\tsealed\tclassed\tshader_copies\tns\tasked_bytes\twritten\tdiffered\tfirst\tup\tfetched\tfaults\tnet_locked\tnet_changed\tnet_written\tdiffered_inside\n",
        );
        for (_, _, tsv) in &rows {
            out.push_str(tsv);
            out.push('\n');
        }
        let _ = writeln!(
            out,
            "# frames\t{frames}\toutside_window\t{}\toutside_buffer\t{}\tpast\t{}\tasked_window\t{}\tasked_buffer\t{}\tacting\t{}\tdiffered_in_no_object\t{}",
            o[0],
            o[1],
            o[2],
            o[3],
            o[4],
            u8::from(acting()),
            o[5]
        );
        let file = format!("{file}.{window}.tsv");
        if let Err(e) = std::fs::write(&file, out) {
            tracing::warn!(?e, file, "buffer classes: the census file was not written");
        }
    }
    // The next window counts anew.
    OUTSIDE.iter().for_each(|n| n.store(0, Relaxed));
    with(|table| {
        for kind in &table.kinds {
            let c = &kind.census;
            for n in [&c.refreshes, &c.known, &c.sealed, &c.classed, &c.shaders, &c.ns, &c.asked, &c.written, &c.differed, &c.first, &c.buffers, &c.differing, &c.moved[0], &c.moved[1], &c.faults, &c.inside] {
                n.store(0, Relaxed);
            }
        }
        for entry in table.by_start.values() {
            entry.seen.fetch_and(SEEN_LOCKED, Relaxed);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACED: u32 = 0x4ec5496;

    fn told() -> Told {
        Told { placed: Some(PLACED), translation: None, rows: vec![Row { place: 0x5701e63, usage: 0x88, class: Class::CardOnly }, Row { place: 0x1000, usage: 0, class: Class::Dynamic }] }
    }

    fn way(path: u32, place: u32, usage: u16, init: u8) -> Made {
        Made { path, place, usage, flags: 0x1601, init, table: 0x61e0350 }
    }

    /// A class is the row's if a row names the place and the usage; else a
    /// buffer shaders may write is unknown; else one whose bytes were there
    /// when it was made is written once; else unknown.
    #[test]
    fn a_class_is_decided_by_what_the_title_knew_when_it_made_the_buffer() {
        let t = told();
        // A vertex buffer of a loaded resource.
        assert_eq!(class_of(&way(PLACED, 0x1234, 0x01, INIT_MEMORY), &t), (Class::WrittenOnce, Why::Loaded));
        // The same code with unordered access: shaders may write it.
        assert_eq!(class_of(&way(PLACED, 0x1234, 0x89, INIT_MEMORY), &t), (Class::Unknown, Why::ShadersMay));
        // A factory with bytes to copy in.
        assert_eq!(class_of(&way(0xad0b5c, 0x2222, 0x08, INIT_DATA), &t), (Class::WrittenOnce, Why::Filled));
        assert_eq!(class_of(&way(0xad0b5c, 0x2222, 0x08, INIT_DATA | INIT_MEMORY), &t), (Class::WrittenOnce, Why::Filled));
        // Made empty: the processor fills it later, how often is not said.
        assert_eq!(class_of(&way(0xad0b5c, 0x2222, 0x08, 0), &t), (Class::Unknown, Why::Empty));
        // Memory brought, by other code than the loaded resources': nothing says its bytes are there.
        assert_eq!(class_of(&way(0x131a2ab, 0x24740d5, 0x08, INIT_MEMORY), &t), (Class::Unknown, Why::Nothing));
        // The beginning not seen.
        assert_eq!(class_of(&way(0, 0, 0x08, INIT_UNKNOWN), &t), (Class::Unknown, Why::Nothing));
        // Rows: by place and usage, ahead of everything else.
        assert_eq!(class_of(&way(0x6ebb35, 0x5701e63, 0x88, 0), &t), (Class::CardOnly, Why::Row));
        assert_eq!(class_of(&way(0x6ebb35, 0x5701e63, 0x80, 0), &t), (Class::Unknown, Why::ShadersMay), "the row asks for both bits");
        assert_eq!(class_of(&way(PLACED, 0x1000, 0x01, INIT_MEMORY), &t), (Class::Dynamic, Why::Row));
        // Without the placement's return address handed over (its bytes differ) nothing is "loaded".
        let bare = Told::default();
        assert_eq!(class_of(&way(PLACED, 0x1234, 0x01, INIT_MEMORY), &bare), (Class::Unknown, Why::Nothing));
        assert_eq!([0, 1, 2, 3, 4, 5, 255].map(Class::of), [Class::Unknown, Class::CardOnly, Class::WrittenOnce, Class::Dynamic, Class::ReadBack, Class::Unknown, Class::Unknown]);
    }

    #[test]
    fn the_switch_is_off_looks_or_acts() {
        assert_eq!(["", "0", "yes", " look ", "LOOK", "1", " 1\n", "all"].map(mode_of), [0, 0, 0, 1, 1, 2, 2, 0]);
    }

    /// The object's words are read as the title's creation reads them.
    #[test]
    fn the_objects_words() {
        let mut words = [0u8; 0x20];
        words[8..12].copy_from_slice(&150_000u32.to_le_bytes());
        words[0xc..0xe].copy_from_slice(&0x3024u16.to_le_bytes());
        words[0xe..0x10].copy_from_slice(&0x88u16.to_le_bytes());
        words[0x10..0x12].copy_from_slice(&0x1685u16.to_le_bytes());
        words[0x18..0x20].copy_from_slice(&0x9_6341_0000u64.to_le_bytes());
        let o = Object::of(&words);
        assert_eq!((o.count, o.size, o.usage, o.flags, o.memory), (150_000, 0x24, 0x88, 0x1685, 0x9_6341_0000));
        assert_eq!(o.bytes(), 0x5265c0);
        // The title's translation: memory of 16 GiB from 4 GiB is the card's from 20 GiB.
        let t = Some([0x1_0000_0000, 0x4_0000_0000, 0x5_0000_0000]);
        assert_eq!(card_address(0x1_2345_6000, t), 0x5_2345_6000);
        assert_eq!(card_address(0x4_ffff_fff0, t), 0x8_ffff_fff0);
        assert_eq!(card_address(0x5_0000_0000, t), 0x5_0000_0000);
        assert_eq!(card_address(0x9_6341_0000, t), 0x9_6341_0000);
        assert_eq!(card_address(0x1_2345_6000, None), 0x1_2345_6000);
    }

    fn table() -> Table {
        let mut t = Table::default();
        let told = told();
        // Three buffers of a loaded resource back to back, one made empty behind a gap.
        t.insert(0x1000, 0x100, 1, way(PLACED, 0x1234, 0x01, INIT_MEMORY), Some(&told), 0);
        t.insert(0x1100, 0x200, 2, way(PLACED, 0x1234, 0x01, INIT_MEMORY), Some(&told), 0);
        t.insert(0x1300, 0x100, 3, way(PLACED, 0x1235, 0x02, INIT_MEMORY), Some(&told), 0);
        t.insert(0x2000, 0x100, 4, way(0xad0b5c, 0x2222, 0x08, 0), Some(&told), 0);
        t
    }

    /// The table follows the title's buffers: one made over others replaces
    /// them, the destructor ends the one it names and no other, and the
    /// counts per way of making follow.
    #[test]
    fn the_table_follows_the_buffers() {
        let mut t = table();
        assert_eq!((t.by_start.len(), t.kinds.len()), (4, 3));
        assert_eq!(t.kinds[0].alive.load(Relaxed), 2);
        assert_eq!(t.kinds[0].alive_bytes.load(Relaxed), 0x300);
        assert_eq!(Class::of(t.kinds[0].class.load(Relaxed)), Class::WrittenOnce);
        assert_eq!(Class::of(t.kinds[2].class.load(Relaxed)), Class::Unknown);
        // A range inside one buffer, over two that touch, over all three; not past them, not over the gap.
        let starts = |t: &Table, from: u64, to: u64| t.cover(from, to).map(|f| f.iter().map(|(s, _)| *s).collect::<Vec<_>>());
        assert_eq!(starts(&t, 0x1010, 0x1020), Some(vec![0x1000]));
        assert_eq!(starts(&t, 0x10f0, 0x1110), Some(vec![0x1000, 0x1100]));
        assert_eq!(starts(&t, 0x1000, 0x1400), Some(vec![0x1000, 0x1100, 0x1300]));
        assert_eq!(starts(&t, 0x1000, 0x1401), None);
        assert_eq!(starts(&t, 0x0ff0, 0x1010), None);
        assert_eq!(starts(&t, 0x1400, 0x1410), None);
        assert_eq!(starts(&t, 0x13f0, 0x2010), None);
        assert_eq!(t.at(0x12ff).map(|(s, _)| s), Some(0x1100));
        assert!(t.at(0x1400).is_none() && t.at(0xfff).is_none());
        // The destructor of another object at that memory ends nothing.
        t.end(0x1100, 9);
        assert_eq!(t.by_start.len(), 4);
        t.end(0x1100, 2);
        assert_eq!((t.by_start.len(), t.kinds[0].alive.load(Relaxed), t.kinds[0].alive_bytes.load(Relaxed)), (3, 1, 0x100));
        assert_eq!(starts(&t, 0x10f0, 0x1110), None, "a hole now");
        // A buffer made over two that are there replaces both.
        t.insert(0x10f0, 0x300, 7, way(0xad0b5c, 0x2222, 0x08, 0), Some(&told()), 5);
        assert_eq!(t.by_start.keys().copied().collect::<Vec<_>>(), [0x10f0, 0x2000]);
        assert_eq!((t.kinds[0].alive.load(Relaxed), t.kinds[1].alive.load(Relaxed), t.kinds[2].alive.load(Relaxed)), (0, 0, 2));
        assert_eq!(t.kinds[0].count.load(Relaxed), 2, "made stays");
        assert_eq!(t.by_start[&0x10f0].quiet.load(Relaxed), 6, "answered from the frame after it was made");
    }

    /// A place whose buffers fail often enough loses its class, for the
    /// buffers alive and those made later.
    #[test]
    fn a_place_that_fails_loses_its_class() {
        let t = table();
        let entry = &t.by_start[&0x1000];
        assert_eq!(class_now(&t, entry), Class::WrittenOnce);
        // Locks of its buffers do not take the place's class, however many.
        for _ in 0..3 * DEMOTE_AFTER {
            t.failed(0, 0);
        }
        for _ in 0..DEMOTE_AFTER {
            assert!(!t.kinds[0].demoted.load(Relaxed));
            t.failed(0, 1);
        }
        assert!(t.kinds[0].demoted.load(Relaxed));
        assert_eq!(class_now(&t, entry), Class::Unknown);
        assert_eq!(class_now(&t, &t.by_start[&0x1300]), Class::WrittenOnce, "another place keeps its own");
        assert_eq!(Class::of(t.kinds[0].class.load(Relaxed)), Class::Unknown);
    }

    /// A copy's marks: a buffer is one copy's or two copies', a write told
    /// of takes the marks away, and a taking that a write was told of during
    /// does not count.
    #[test]
    fn takings_are_marked_and_a_write_takes_the_marks() {
        let t = table();
        let e = &t.by_start[&0x1000];
        assert!(!e.taken_by(7));
        e.taken[0].store(7, Relaxed);
        e.taken[1].store(9, Relaxed);
        assert!(e.taken_by(7) && e.taken_by(9) && !e.taken_by(8));
        e.forget_takings();
        assert!(!e.taken_by(7) && !e.taken_by(9));
    }

    const KP: usize = 4096;

    /// Committed memory under the write watch, as the title's own is.
    fn title_memory(pages: usize) -> usize {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        const MEM_WRITE_WATCH: u32 = 0x20_0000;
        // SAFETY: a plain allocation of the test's.
        let at = unsafe { VirtualAlloc(std::ptr::null(), pages * KP, MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE) } as usize;
        assert_ne!(at, 0);
        at
    }

    /// A copy over title memory that holds two buffers of a loaded resource
    /// back to back, asked as a list that reads them is recorded: a buffer
    /// the copy has yet to take is to be taken whole, and is held after that
    /// with nothing asked; a write the layer is told of withdraws the answer
    /// for two frames and the buffer is taken anew; a write nobody tells of is
    /// found by the rotating check, which ends the class and has the copy take
    /// the bytes; the title's lock ends the class at once.
    #[test]
    fn a_buffer_written_once_is_taken_once_and_no_write_stays_lost() {
        use crate::shadow::Shadow;
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        const LEN: usize = 6 * KP;
        crate::watch::install();
        TEST.set(Some(10));
        // (Two units of the write watch: an asking is of whole 64 KiB.)
        let title = title_memory(32) + KP;
        // SAFETY: (all of the test) its own memory.
        unsafe { std::ptr::write_bytes(title as *mut u8, 5, LEN) };
        let data = unsafe { VirtualAlloc(std::ptr::null(), LEN, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as *mut u8;
        let copy = Shadow::unbacked(title as u64, data, LEN as u64, false);
        let held = |at: usize| unsafe { data.add(at).read_volatile() };
        let write = |at: usize, value: u8| unsafe { ((title + at) as *mut u8).write_volatile(value) };
        // What a list does with the answer: nothing if held; if to be taken, the refresh it asks for, then the mark.
        let held_by = |copy: &Shadow, at: usize, len: usize| matches!(copy.classed(at, len), Answer::Held);
        let take = |copy: &Shadow, at: usize, len: usize| match copy.classed(at, len) {
            Answer::Take(taking) => {
                let copied = copy.update(taking.from, taking.to - taking.from);
                took(copy.id(), &taking);
                Some(copied)
            }
            _ => None,
        };
        let (first, second) = (title + 0x100, title + 0x900);
        {
            let told = told();
            let mut table = table_mut();
            table.insert(first as u64, 0x800, 1, way(PLACED, 0x1234, 0x01, INIT_MEMORY), Some(&told), 9);
            table.insert(second as u64, 0x700, 2, way(PLACED, 0x1234, 0x01, INIT_MEMORY), Some(&told), 9);
        }
        ANY.store(true, Relaxed);
        assert!(acting());
        // Not held before the copy took it: to be taken, the whole buffer.
        assert!(!held_by(&copy, first + 0x100, 0x40));
        assert_eq!(take(&copy, first + 0x100, 0x40), Some(0x800), "the buffer whole");
        assert_eq!((held(0x100), held(0x8ff)), (5, 5));
        // Held now, any part of it; not the buffer beside it, nor memory outside both.
        assert!(held_by(&copy, first + 0x100, 0x40) && held_by(&copy, first, 0x800) && held_by(&copy, first + 0x7f0, 0x10));
        assert!(take(&copy, first, 0x800).is_none(), "nothing more to take");
        assert!(!held_by(&copy, first, 0x801) && !held_by(&copy, second, 0x10));
        assert!(matches!(copy.classed(title, 0x200), Answer::No) && matches!(copy.classed(first - 0x10, 0x20), Answer::No));
        // A range that runs on past the buffers (a view with no length reads to the copy's end): no.
        assert!(matches!(copy.classed(first, LEN - 0x100), Answer::No));
        // A range over both: what is not taken yet is, and both are held.
        assert!(take(&copy, first + 0x7f0, 0x20).is_some());
        assert!(held_by(&copy, first, 0xf00));
        assert_eq!((held(0x900), held(0xfff)), (5, 5));
        // Another copy of the same memory has taken nothing: it takes for itself.
        let other_data = unsafe { VirtualAlloc(std::ptr::null(), LEN, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as *mut u8;
        let other = Shadow::unbacked(title as u64, other_data, LEN as u64, false);
        assert!(!held_by(&other, first, 0x800));
        assert!(take(&other, first + 0x10, 0x20).is_some());
        assert!(held_by(&other, first, 0x800) && !held_by(&other, second, 0x700));
        assert_eq!(unsafe { other_data.add(0x100).read_volatile() }, 5);
        assert_eq!(unsafe { other_data.add(0x8ff).read_volatile() }, 5);
        // A third copy of a buffer two copies have taken is neither held nor to take: it stays with the watch.
        let third = Shadow::unbacked(title as u64, other_data, LEN as u64, false);
        assert!(matches!(third.classed(first, 0x800), Answer::No));
        assert!(taking(third.id(), (title, title + LEN), first, 0x800).is_none());

        // A write the layer is told of (a file read of the title's, a landing): not held, and after two frames taken anew.
        writing(second + 0x10, 0x20);
        write(0x910, 7);
        assert!(matches!(copy.classed(second, 0x700), Answer::No), "withdrawn, and not to be taken while the write is fresh");
        assert!(held_by(&copy, first, 0x800), "the buffer beside it is not touched");
        // The old way meanwhile: the watch finds the page written.
        assert!(copy.update(second, 0x700) > 0);
        assert_eq!(held(0x910), 7);
        TEST.set(Some(12));
        assert!(!held_by(&copy, second, 0x700), "not until the copy took it again");
        assert!(take(&copy, second, 0x700).is_some());
        assert!(held_by(&copy, second, 0x700));

        // A write nobody tells of: held (stale) until the rotating check looks, which ends the class.
        write(0x180, 9);
        let mut answers = 0;
        while held_by(&copy, first, 0x800) {
            answers += 1;
            assert!(answers <= 2 * CHECK_EVERY, "one answer in {CHECK_EVERY} is looked at");
        }
        assert_eq!(class_at(first as u64), Some(Class::Unknown));
        assert_eq!(class_at(second as u64), Some(Class::WrittenOnce));
        // The copy takes the bytes the old way.
        assert!(copy.update(first, 0x800) > 0);
        assert_eq!(held(0x180), 9);
        let failed = with(|t| t.kinds[t.by_start[&(first as u64)].kind as usize].changed.load(Relaxed)).unwrap();
        assert_eq!(failed, 1);

        // The title locks the other: the class ends at once, and the buffer is named dynamic.
        locked(second + 0x20, 0x700);
        assert!(matches!(copy.classed(second, 0x700), Answer::No));
        assert_eq!(class_at(second as u64), Some(Class::Dynamic));
        // Lengths the title gives may be saturated: no range wraps.
        writing(usize::MAX - 0x10, usize::MAX);
        forget(usize::MAX - 0x10, usize::MAX);
        locked(usize::MAX - 0x10, usize::MAX);
        assert!(matches!(answer(copy.id(), (0, usize::MAX), usize::MAX - 0x10, usize::MAX), Answer::No));
        assert_eq!(class_at(second as u64), Some(Class::Dynamic), "nothing of it reached these buffers");
        // Its memory is freed: the buffers are forgotten.
        forget(title, LEN);
        assert_eq!(class_at(first as u64), None);
        assert_eq!(class_at(second as u64), None);
        TEST.set(None);
    }

    /// The rotating check takes a short range whole and a long one piece by
    /// piece, every piece in its turn and none past the range's end.
    #[test]
    fn the_rotating_check_goes_through_a_long_range_piece_by_piece() {
        assert_eq!(piece_of(0x1000, 0x1800, 5), (0x1000, 0x1800));
        assert_eq!(piece_of(0x1000, 0x1000 + CHECK_PIECE, 3), (0x1000, 0x1000 + CHECK_PIECE));
        let (from, to) = (0x10_0000, 0x10_0000 + 2 * CHECK_PIECE + 0x123);
        let pieces: Vec<(usize, usize)> = (0..6).map(|turn| piece_of(from, to, turn)).collect();
        assert_eq!(pieces[0], (from, from + CHECK_PIECE));
        assert_eq!(pieces[1], (from + CHECK_PIECE, from + 2 * CHECK_PIECE));
        assert_eq!(pieces[2], (from + 2 * CHECK_PIECE, to), "the last piece ends with the range");
        assert_eq!(pieces[3..], pieces[..3], "round and round");
    }

    /// A buffer the title locked, or one classed read back, keeps a copy over
    /// it off card-only (`VICTORY_LAND_AT_LOCK`); others do not.
    #[test]
    fn locked_buffers_are_found_over_a_range() {
        let mut t = Table::default();
        let made = Made { path: 0x1234, place: 0x5678, usage: 0x8, flags: 0, init: 0, table: 0 };
        t.insert(0x10_0000, 0x1000, 1, made, None, 0);
        t.insert(0x10_2000, 0x1000, 2, Made { place: 0x9999, ..made }, None, 0);
        assert!(!t.locked_over(0x10_0000, 0x4000));
        t.by_start[&0x10_2000].seen.fetch_or(SEEN_LOCKED, Relaxed);
        assert!(t.locked_over(0x10_0000, 0x4000));
        assert!(!t.locked_over(0x10_0000, 0x1000), "the other buffer only");
        t.by_start[&0x10_0000].class.store(Class::ReadBack as u8, Relaxed);
        assert!(t.locked_over(0x10_0800, 0x10));
    }

    /// Runs nobody is known to read: inside buffer objects only, cut to the
    /// range, given back at the processor's addresses; not a buffer the
    /// title locked, nor one made the same way as a locked one, nor one of a
    /// way of making the read census saw read, nor one classed read back.
    #[test]
    fn unread_runs_are_buffers_nobody_is_known_to_read() {
        let mut t = Table::default();
        let made = Made { path: 0x1234, place: 0x5678, usage: 0x88, flags: 0, init: 0, table: 0 };
        let other = Made { place: 0x9999, ..made };
        let third = Made { place: 0x7777, ..made };
        t.insert(0x10_0000, 0x1000, 1, made, None, 0);
        t.insert(0x10_1000, 0x1000, 2, made, None, 0);
        t.insert(0x10_3000, 0x1000, 3, other, None, 0);
        t.insert(0x10_5000, 0x1000, 4, third, None, 0);
        // Card addresses 0x1000 above the processor's.
        let shift = 0x1000u64;
        let runs = t.unread_runs(0x10_0800, 0x10_6000, shift);
        assert_eq!(
            runs,
            [(0x0f_f800, 0x10_1000, Unread::Unknown), (0x10_2000, 0x10_3000, Unread::Unknown), (0x10_4000, 0x10_5000, Unread::Unknown)],
            "two neighbours joined, the gap between buffers left out, cut at the range's start"
        );
        // A buffer of the first way is locked: both of that way are read.
        t.by_start[&0x10_1000].seen.fetch_or(SEEN_LOCKED, Relaxed);
        t.kinds[t.by_start[&0x10_1000].kind as usize].locks.fetch_add(1, Relaxed);
        assert_eq!(t.unread_runs(0x10_0000, 0x10_6000, 0), [(0x10_3000, 0x10_4000, Unread::Unknown), (0x10_5000, 0x10_6000, Unread::Unknown)]);
        // The census saw a read of the third way; the second is classed read back.
        t.kinds[t.by_start[&0x10_5000].kind as usize].reads.fetch_add(1, Relaxed);
        t.by_start[&0x10_3000].class.store(Class::ReadBack as u8, Relaxed);
        assert_eq!(t.unread_runs(0x10_0000, 0x10_6000, 0), []);
        // Classes are said as they are.
        t.insert(0x20_0000, 0x100, 5, Made { place: 0x1111, ..made }, None, 0);
        t.by_start[&0x20_0000].class.store(Class::WrittenOnce as u8, Relaxed);
        assert_eq!(t.unread_runs(0x20_0000, 0x20_0100, 0), [(0x20_0000, 0x20_0100, Unread::WrittenOnce)]);
    }

    /// A title copy out of a buffer with unordered access is booked for its
    /// way, landed or not, and the way is no longer unread; a copy out of a
    /// buffer without unordered access books nothing.
    #[test]
    fn a_title_copy_out_of_a_way_makes_it_read() {
        let mut t = Table::default();
        let ua = Made { path: 0x1234, place: 0x5678, usage: 0x88, flags: 0, init: 0, table: 0 };
        let plain = Made { place: 0x9999, usage: 0x8, ..ua };
        t.insert(0x10_0000, 0x1000, 1, ua, None, 0);
        t.insert(0x10_1000, 0x1000, 2, ua, None, 0);
        t.insert(0x10_2000, 0x1000, 3, plain, None, 0);
        assert_eq!(t.unread_runs(0x10_0000, 0x10_2000, 0), [(0x10_0000, 0x10_2000, Unread::Unknown)]);
        assert_eq!(t.book_copy(0x10_0100, 0x10_0200), 1, "one buffer of the way");
        assert_eq!(t.unread_runs(0x10_0000, 0x10_2000, 0), [], "the way is read: both of its buffers");
        assert_eq!(t.book_copy(0x10_2000, 0x10_2100), 0, "no unordered access: not booked");
        assert_eq!(t.kinds[t.by_start[&0x10_0000].kind as usize].copied.load(Relaxed), 1);
    }

    /// Off (the default): nothing is kept and nothing is answered.
    #[test]
    fn off_by_default() {
        if std::env::var_os("VICTORY_PORT_CLASSES").is_none() && std::env::var_os("VICTORY_AB").is_none() {
            assert!(!wanted() && !acting());
            assert!(!holds(1, 0x1000, 0x10));
            assert!(taking(1, (0x1000, 0x2000), 0x1000, 0x10).is_none());
            making(std::ptr::null(), 0);
            super::made(std::ptr::null(), 0);
            gone(std::ptr::null(), 0);
            writing(0x1000, 0x10);
            forget(0x1000, 0x10);
            locked(0x1000, 0x10);
            assert_eq!(class_at(0x1000), None);
        }
    }
}
