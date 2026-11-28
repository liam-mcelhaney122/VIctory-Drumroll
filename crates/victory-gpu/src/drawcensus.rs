//! The draw census (`VICTORY_DRAW_CENSUS=1`, diagnostics only, off by
//! default): counts, per frame, what the title's draw layer does above the
//! graphics API, and changes nothing the title or the layer does.
//!
//! `victory_loader::draw_census` patches (byte-checked, all or none): the
//! pass dispatcher (a pass begins and ends), the draw loop's virtual call of
//! an entity's draw (which handler runs), the draw loop's entry (its list),
//! three draw wrappers and eight indirect-execute wrappers (a draw; with its
//! caller when no handler runs), the constant copy (+0x4d9f200) and the
//! buffer view made from bytes (+0x4d9f510). The table filler's three calls
//! are `crate::tablefill`'s hook, which tells [`filled`] too.
//!
//! The title's side of each hook is counting only: per thread, in counters
//! only that thread writes (no locks, nothing allocated), keys found in fixed
//! tables by a compare-and-swap. A thread of ours (the frame line, once a
//! second) sums them and logs `draw census ...` lines; `tools/bench/drawcensus.py`
//! reads them by stretch of the cutscene.
//!
//! What the filler reads (read in +0x4d9efd0 and +0x4eec8e0, offsets from
//! the context the fill call passes): for each of three runs of the table's
//! layout (counts at `layout+0xb`, `+0xd`, `+0xf`, entries of 32 bits from
//! `layout+0x18`: slot `n` in bits 0-10, byte offset `(e >> 11) & 0x7fe0`), a
//! holder pointer at `ctx+0x40+n*8` / `ctx+0x39c0+n*8` / `ctx+0x5540+n*8`,
//! and the 32-byte record at `[holder+0x18]` / `[holder+0x18]` /
//! `[holder+0x38]`; a null holder takes a default record. A slot of the
//! first or third run whose word at `ctx+0x6200+n*2` / `ctx+0x70c0+n*2` is
//! set is made anew from bytes first (+0x4d9f200 / +0x4d9f510: the word is
//! the size, the holder slot the source), and its holder becomes one inside
//! the context (`ctx+0x321a0+n*32` / `ctx+0x7440+n*64`).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};

/// Whether the hooks are asked for (at start): `VICTORY_DRAW_CENSUS` set, or
/// named in `VICTORY_AB`. Diagnostics builds only.
pub fn wanted() -> bool {
    #[cfg(feature = "diagnostics")]
    {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| crate::switch::on("VICTORY_DRAW_CENSUS") || crate::ab::bit("VICTORY_DRAW_CENSUS").is_some())
    }
    #[cfg(not(feature = "diagnostics"))]
    false
}

static INSTALLED: AtomicBool = AtomicBool::new(false);
static IMAGE: AtomicUsize = AtomicUsize::new(0);
static IMAGE_SIZE: AtomicUsize = AtomicUsize::new(0);

/// Whether the title's threads count now (with `VICTORY_AB` on and off).
fn counting() -> bool {
    INSTALLED.load(Relaxed) && crate::opted!("VICTORY_DRAW_CENSUS")
}

/// Where the hooks are: entry, pass begin, pass end, entity begin, entity end.
pub fn hooks() -> [usize; 5] {
    [entry as *const () as usize, pass_begin as *const () as usize, pass_end as *const () as usize, entity_begin as *const () as usize, entity_end as *const () as usize]
}

/// Told by the launcher whether every site was patched (image at `base`).
pub fn hooked(base: usize, size: usize, done: bool) {
    IMAGE.store(base, Relaxed);
    IMAGE_SIZE.store(size, Relaxed);
    if done && tables().is_some() {
        INSTALLED.store(true, Relaxed);
        tracing::info!("draw census: counting (VICTORY_DRAW_CENSUS)");
    } else {
        tracing::warn!("draw census: not counting, not every site of the title is as expected");
    }
}

/// The frame number (presents counted).
static FRAME: AtomicU32 = AtomicU32::new(1);

/// A frame was presented.
pub(crate) fn presented() {
    if INSTALLED.load(Relaxed) {
        FRAME.fetch_add(1, Relaxed);
    }
}

// --- sites (`victory_loader::draw_census::site`) ---
const SITE_LOOP: u32 = 0;
const SITE_DRAW_LAST: u32 = 3;
const SITE_INDIRECT_LAST: u32 = 11;
const SITE_CONSTANT: u32 = 12;
const SITE_VIEW: u32 = 13;
const SITE_GIVEN: u32 = 14;

// --- totals a thread counts ---
macro_rules! totals {
    ($($name:ident),* $(,)?) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms, dead_code)]
        #[derive(Clone, Copy)]
        #[repr(usize)]
        enum T { $($name),* }
        const T_NAMES: &[&str] = &[$(stringify!($name)),*];
    };
}

totals!(
    passes, pass_cycles, draws, indirect, draws_outside, indirect_outside, draws_no_pass, loops, entries, handled,
    tables_graphics, tables_compute, slots,
    // per run of the layout (0, 1, 2) and outcome: default record, the
    // context's own holder, new holder, same record (this frame / an
    // earlier frame), record pointer changed, record bytes changed, not kept
    // (table full)
    r0_default, r0_own, r0_new, r0_same_now, r0_same_before, r0_moved, r0_rewritten, r0_full,
    r1_default, r1_own, r1_new, r1_same_now, r1_same_before, r1_moved, r1_rewritten, r1_full,
    r2_default, r2_own, r2_new, r2_same_now, r2_same_before, r2_moved, r2_rewritten, r2_full,
    // by the record's kind (the layer's words): index view, constant,
    // placed memory, anything else; and of those, same as last time
    kind_index, kind_constant, kind_placed, kind_other,
    same_index, same_constant, same_placed, same_other,
    // distinct outside holders this frame, by when last seen and since
    // when known
    distinct, distinct_new, gap_1, gap_10, gap_100, gap_more, age_1, age_10, age_100,
    // the constant copy and the view made from bytes
    constant_calls, constant_bytes, constant_same, constant_same_bytes, constant_new, constant_changed, constant_big,
    view_calls, view_bytes, view_same, view_same_bytes, view_new, view_changed, view_big,
    // tables given from outside the fill (+0x4fa8620), and given as none
    given, given_none,
    // slots of the context's own holders: record as at that holder's last
    // fill (a view made before, used again), changed (made anew since), first seen
    own_same, own_changed, own_new,
    // slots of outside holders that are objects in the title's image
    static_slots,
    hook_cycles, fill_cycles, threads_full,
);

const TOTALS: usize = T_NAMES.len();

// --- rows ---
const PASSES: usize = 1024;
const HANDLERS: usize = 128;
const SITES: usize = 1024;
const THREADS: usize = 64;

#[derive(Clone, Copy)]
#[repr(usize)]
enum P {
    Runs,
    Cycles,
    Draws,
    Indirect,
    DrawsOutside,
    IndirectOutside,
    Loops,
    Entries,
    Handled,
    Tables,
    Slots,
    Constants,
    Given,
}
const PM: usize = 13;
const P_NAMES: [&str; PM] = ["runs", "cycles", "draws", "indirect", "draws_outside", "indirect_outside", "loops", "entries", "handled", "tables", "slots", "constants", "given"];

#[derive(Clone, Copy)]
#[repr(usize)]
enum H {
    Calls,
    Cycles,
    Draws,
    Indirect,
    Tables,
    Slots,
}
const HM: usize = 6;
const H_NAMES: [&str; HM] = ["calls", "cycles", "draws", "indirect", "tables", "slots"];

const SM: usize = 2;
const S_NAMES: [&str; SM] = ["draws", "indirect"];

const OFF_PASS: usize = TOTALS;
const OFF_HANDLER: usize = OFF_PASS + PASSES * PM;
const OFF_SITE: usize = OFF_HANDLER + HANDLERS * HM;
const CELLS: usize = OFF_SITE + SITES * SM;

/// A thread's counters, written only by that thread.
struct Counters {
    tid: AtomicU64,
    cells: Box<[AtomicU64]>,
}

/// The fixed tables of keys and the threads' counters.
struct Tables {
    threads: Box<[Counters]>,
    next_thread: AtomicUsize,
    /// (pass function's image offset << 32 | pass id) + 1.
    pass_keys: Box<[AtomicU64]>,
    pass_threads: Box<[AtomicU64]>,
    /// Entity vtable; the handler (slot 0x30) beside it.
    handler_keys: Box<[AtomicU64]>,
    handler_impl: Box<[AtomicU64]>,
    /// Return address of a draw outside the draw loop; its wrapper.
    site_keys: Box<[AtomicU64]>,
    site_wrapper: Box<[AtomicU32]>,
    holders: Box<[Holder]>,
    holders_used: AtomicUsize,
    sources: Box<[Source]>,
    sources_used: AtomicUsize,
}

/// A holder seen at a fill.
struct Holder {
    key: AtomicU64,
    /// The record's address (`[holder+0x18]` or `+0x38`).
    record: AtomicU64,
    hash: AtomicU64,
    /// First frame << 32 | last frame.
    frames: AtomicU64,
    /// The record's words 1 and 2 (the layer's index and generation/kind).
    words: AtomicU64,
    /// The run of the layout (bits 62-63, +1) | the holder's first qword
    /// when first seen.
    info: AtomicU64,
}

/// A source of bytes copied by the constant copy or the view made anew.
struct Source {
    key: AtomicU64,
    hash: AtomicU64,
    /// size << 32 | last frame
    size_frame: AtomicU64,
}

const HOLDERS: usize = 1 << 19;
/// In a holder's `info`: one of the context's own (bit 61; the run in bits 62-63).
const OWN_BIT: u64 = 1 << 61;
const SOURCES: usize = 1 << 18;

fn atomics(n: usize) -> Box<[AtomicU64]> {
    (0..n).map(|_| AtomicU64::new(0)).collect()
}

fn tables() -> Option<&'static Tables> {
    static TABLES: std::sync::OnceLock<Tables> = std::sync::OnceLock::new();
    if !wanted() {
        return None;
    }
    Some(TABLES.get_or_init(|| Tables {
        threads: (0..THREADS).map(|_| Counters { tid: AtomicU64::new(0), cells: atomics(CELLS) }).collect(),
        next_thread: AtomicUsize::new(0),
        pass_keys: atomics(PASSES),
        pass_threads: atomics(PASSES),
        handler_keys: atomics(HANDLERS),
        handler_impl: atomics(HANDLERS),
        site_keys: atomics(SITES),
        site_wrapper: (0..SITES).map(|_| AtomicU32::new(0)).collect(),
        holders: (0..HOLDERS)
            .map(|_| Holder { key: AtomicU64::new(0), record: AtomicU64::new(0), hash: AtomicU64::new(0), frames: AtomicU64::new(0), words: AtomicU64::new(0), info: AtomicU64::new(0) })
            .collect(),
        holders_used: AtomicUsize::new(0),
        sources: (0..SOURCES).map(|_| Source { key: AtomicU64::new(0), hash: AtomicU64::new(0), size_frame: AtomicU64::new(0) }).collect(),
        sources_used: AtomicUsize::new(0),
    }))
}

const NONE: u32 = u32::MAX;

/// What a title thread is in now.
struct Here {
    slot: Cell<u32>,
    pass: Cell<u32>,
    pass_began: Cell<u64>,
    depth: Cell<u32>,
    handlers: Cell<[u32; 8]>,
    handler_began: Cell<[u64; 8]>,
}

thread_local! {
    static HERE: Here = const {
        Here {
            slot: Cell::new(NONE),
            pass: Cell::new(NONE),
            pass_began: Cell::new(0),
            depth: Cell::new(0),
            handlers: Cell::new([NONE; 8]),
            handler_began: Cell::new([0; 8]),
        }
    };
}

fn cycles() -> u64 {
    // SAFETY: every x86-64 processor has it.
    unsafe { core::arch::x86_64::_rdtsc() }
}

fn mix(x: u64) -> u64 {
    let p = u128::from(x ^ 0x9e37_79b9_7f4a_7c15) * 0xd6e8_feb8_6659_fd93;
    (p as u64) ^ (p >> 64) as u64
}

/// The index of `key` (not 0) in `keys`, taken if new; `None` when full.
fn index_of(keys: &[AtomicU64], key: u64) -> Option<usize> {
    let mask = keys.len() - 1;
    let mut i = mix(key) as usize & mask;
    for _ in 0..keys.len() {
        let k = keys[i].load(Relaxed);
        if k == key {
            return Some(i);
        }
        if k == 0 {
            match keys[i].compare_exchange(0, key, Relaxed, Relaxed) {
                Ok(_) => return Some(i),
                Err(k) if k == key => return Some(i),
                Err(_) => {}
            }
        }
        i = (i + 1) & mask;
    }
    None
}

/// The calling thread's counters (taken on its first count).
fn mine(t: &'static Tables, here: &Here) -> Option<&'static Counters> {
    let slot = here.slot.get();
    if slot != NONE {
        return t.threads.get(slot as usize);
    }
    let n = t.next_thread.fetch_add(1, Relaxed);
    if n >= THREADS {
        here.slot.set(NONE - 1);
        return None;
    }
    // SAFETY: always callable.
    let tid = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    t.threads[n].tid.store(u64::from(tid), Relaxed);
    here.slot.set(n as u32);
    Some(&t.threads[n])
}

#[inline]
fn add(c: &Counters, cell: usize, n: u64) {
    let a = &c.cells[cell];
    a.store(a.load(Relaxed).wrapping_add(n), Relaxed);
}

#[inline]
fn total(c: &Counters, what: T, n: u64) {
    add(c, what as usize, n);
}

#[inline]
fn per_pass(c: &Counters, pass: u32, what: P, n: u64) {
    if pass != NONE {
        add(c, OFF_PASS + pass as usize * PM + what as usize, n);
    }
}

#[inline]
fn per_handler(c: &Counters, handler: u32, what: H, n: u64) {
    if handler != NONE {
        add(c, OFF_HANDLER + handler as usize * HM + what as usize, n);
    }
}

fn current_handler(here: &Here) -> u32 {
    let depth = here.depth.get() as usize;
    if depth == 0 { NONE } else { here.handlers.get()[(depth - 1).min(7)] }
}

/// A pointer the title could hold: not null, canonical user space, aligned.
fn plausible(p: u64, align: u64) -> bool {
    p >= 0x1_0000 && p < 0x7fff_ffff_0000 && p % align == 0
}

// --- the hooks ---

/// An entry of a hooked function: `regs` = [r9, r8, rdx, rcx].
extern "system" fn entry(site: u32, ret: u64, regs: *const [u64; 4]) {
    if !counting() {
        return;
    }
    let Some(t) = tables() else { return };
    let began = cycles();
    // SAFETY: the stub passes the registers it saved.
    let [r9, r8, _rdx, rcx] = unsafe { *regs };
    HERE.with(|here| {
        let Some(c) = mine(t, here) else { return };
        let pass = here.pass.get();
        match site {
            SITE_LOOP => {
                total(c, T::loops, 1);
                per_pass(c, pass, P::Loops, 1);
                if plausible(rcx, 8) {
                    // SAFETY: the list the loop reads its count from first.
                    let n = unsafe { ((rcx + 0x24) as *const i32).read_unaligned() };
                    if (0..1 << 20).contains(&n) {
                        total(c, T::entries, n as u64);
                        per_pass(c, pass, P::Entries, n as u64);
                    }
                }
            }
            1..=SITE_INDIRECT_LAST => {
                let indirect = site > SITE_DRAW_LAST;
                total(c, if indirect { T::indirect } else { T::draws }, 1);
                per_pass(c, pass, if indirect { P::Indirect } else { P::Draws }, 1);
                if pass == NONE {
                    total(c, T::draws_no_pass, 1);
                }
                let handler = current_handler(here);
                if handler == NONE {
                    total(c, if indirect { T::indirect_outside } else { T::draws_outside }, 1);
                    per_pass(c, pass, if indirect { P::IndirectOutside } else { P::DrawsOutside }, 1);
                    if let Some(i) = index_of(&t.site_keys, ret) {
                        t.site_wrapper[i].store(site, Relaxed);
                        add(c, OFF_SITE + i * SM + usize::from(indirect), 1);
                    }
                } else {
                    per_handler(c, handler, if indirect { H::Indirect } else { H::Draws }, 1);
                }
            }
            SITE_CONSTANT | SITE_VIEW => {
                copied(t, c, site == SITE_CONSTANT, r8, r9);
                if site == SITE_CONSTANT {
                    per_pass(c, pass, P::Constants, 1);
                }
            }
            SITE_GIVEN => {
                if r8 == 0 {
                    total(c, T::given_none, 1);
                } else {
                    total(c, T::given, 1);
                    per_pass(c, pass, P::Given, 1);
                }
            }
            _ => {}
        }
        total(c, T::hook_cycles, cycles().wrapping_sub(began));
    });
}

/// A pass begins: its record. The token gives back what was before.
extern "system" fn pass_begin(record: u64) -> u64 {
    if !counting() || !plausible(record, 8) {
        return u64::MAX;
    }
    let Some(t) = tables() else { return u64::MAX };
    let began = cycles();
    HERE.with(|here| {
        let Some(c) = mine(t, here) else { return u64::MAX };
        // SAFETY: the pass record the dispatcher reads next.
        let (function, id) = unsafe { (((record + 8) as *const u64).read(), ((record + 0x1c) as *const u32).read()) };
        let base = IMAGE.load(Relaxed) as u64;
        let offset = if function >= base && function < base + IMAGE_SIZE.load(Relaxed) as u64 { function - base } else { function & 0xffff_ffff | 1 << 31 };
        let key = (offset << 32 | u64::from(id)).wrapping_add(1);
        let before = here.pass.get();
        let index = index_of(&t.pass_keys, key).map_or(NONE, |i| i as u32);
        here.pass.set(index);
        here.pass_began.set(cycles());
        if index != NONE {
            let bit = 1u64 << (here.slot.get() as usize % 64);
            let threads = &t.pass_threads[index as usize];
            if threads.load(Relaxed) & bit == 0 {
                threads.fetch_or(bit, Relaxed);
            }
        }
        total(c, T::passes, 1);
        per_pass(c, index, P::Runs, 1);
        total(c, T::hook_cycles, cycles().wrapping_sub(began));
        u64::from(before)
    })
}

/// A pass ended.
extern "system" fn pass_end(token: u64) {
    if token == u64::MAX {
        return;
    }
    let Some(t) = tables() else { return };
    HERE.with(|here| {
        let pass = here.pass.get();
        if let Some(c) = mine(t, here) {
            let spent = cycles().wrapping_sub(here.pass_began.get());
            total(c, T::pass_cycles, spent);
            per_pass(c, pass, P::Cycles, spent);
        }
        here.pass.set(token as u32);
    });
}

/// The draw loop calls an entity's draw.
extern "system" fn entity_begin(_entity: u64, vtable: u64) {
    if !counting() {
        return;
    }
    let Some(t) = tables() else { return };
    let began = cycles();
    HERE.with(|here| {
        let Some(c) = mine(t, here) else { return };
        let index = match index_of(&t.handler_keys, vtable.max(1)) {
            Some(i) => {
                if t.handler_impl[i].load(Relaxed) == 0 && plausible(vtable, 8) {
                    // SAFETY: the slot the loop calls next.
                    t.handler_impl[i].store(unsafe { ((vtable + 0x30) as *const u64).read() }, Relaxed);
                }
                i as u32
            }
            None => NONE,
        };
        let depth = here.depth.get() as usize;
        if depth < 8 {
            let mut handlers = here.handlers.get();
            let mut at = here.handler_began.get();
            handlers[depth] = index;
            at[depth] = cycles();
            here.handlers.set(handlers);
            here.handler_began.set(at);
        }
        here.depth.set(depth as u32 + 1);
        total(c, T::handled, 1);
        per_pass(c, here.pass.get(), P::Handled, 1);
        per_handler(c, index, H::Calls, 1);
        total(c, T::hook_cycles, cycles().wrapping_sub(began));
    });
}

/// The entity's draw returned.
extern "system" fn entity_end() {
    HERE.with(|here| {
        let depth = here.depth.get() as usize;
        if depth == 0 {
            return;
        }
        here.depth.set(depth as u32 - 1);
        if depth <= 8
            && let Some(t) = tables()
            && let Some(c) = mine(t, here)
        {
            let index = here.handlers.get()[depth - 1];
            per_handler(c, index, H::Cycles, cycles().wrapping_sub(here.handler_began.get()[depth - 1]));
        }
    });
}

/// A 64-bit hash of 32 bytes.
fn hash32(w: [u64; 4]) -> u64 {
    let a = (w[0] ^ 0x2d35_8dcc_aa6c_78a5).wrapping_mul(0x8bb8_4b93_962e_acc9) ^ w[1].rotate_left(29);
    let b = (w[2] ^ 0x4b33_a62e_d433_d4a3).wrapping_mul(0x4d5a_2da5_1de1_aa47) ^ w[3].rotate_left(17);
    mix(a ^ b.rotate_left(32))
}

/// A 64-bit hash of `len` bytes at `p`.
///
/// # Safety
/// `len` bytes at `p` can be read.
unsafe fn hash_bytes(p: u64, len: usize) -> u64 {
    let mut h = 0x243f_6a88_85a3_08d3u64 ^ len as u64;
    let words = len / 8;
    for i in 0..words {
        // SAFETY: inside the bytes.
        let w = unsafe { ((p + 8 * i as u64) as *const u64).read_unaligned() };
        h = (h ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(27);
    }
    for i in words * 8..len {
        // SAFETY: inside the bytes.
        h = (h ^ u64::from(unsafe { ((p + i as u64) as *const u8).read() })).wrapping_mul(0x100_0000_01b3);
    }
    mix(h)
}

/// The most bytes hashed of one copy (larger ones are counted only).
const BIG: u64 = 64 << 10;

/// The constant copy or the view made from bytes: `len` bytes from `src`.
fn copied(t: &Tables, c: &Counters, constant: bool, src: u64, len: u64) {
    let pick = |a: T, b: T| if constant { a } else { b };
    total(c, pick(T::constant_calls, T::view_calls), 1);
    total(c, pick(T::constant_bytes, T::view_bytes), len);
    if len > BIG || len == 0 || !plausible(src, 1) {
        total(c, pick(T::constant_big, T::view_big), 1);
        return;
    }
    // SAFETY: the bytes the title copies next.
    let hash = unsafe { hash_bytes(src, len as usize) };
    let frame = FRAME.load(Relaxed);
    let Some((i, new)) = index_of_in(&t.sources, &t.sources_used, src, |s| &s.key) else { return };
    let s = &t.sources[i];
    let old = s.size_frame.swap(len << 32 | u64::from(frame), Relaxed);
    let old_hash = s.hash.swap(hash, Relaxed);
    if new || old == 0 {
        total(c, pick(T::constant_new, T::view_new), 1);
    } else if old >> 32 == len && old_hash == hash {
        total(c, pick(T::constant_same, T::view_same), 1);
        total(c, pick(T::constant_same_bytes, T::view_same_bytes), len);
    } else {
        total(c, pick(T::constant_changed, T::view_changed), 1);
    }
}

/// [`index_of`] over a table of rows with a key each (kept below 3/4 full):
/// the index, and whether the key is new there.
fn index_of_in<R>(rows: &[R], used: &AtomicUsize, key: u64, key_of: impl Fn(&R) -> &AtomicU64) -> Option<(usize, bool)> {
    let mask = rows.len() - 1;
    let mut i = mix(key) as usize & mask;
    for _ in 0..64 {
        let k = key_of(&rows[i]).load(Relaxed);
        if k == key {
            return Some((i, false));
        }
        if k == 0 {
            if used.load(Relaxed) >= rows.len() / 4 * 3 {
                return None;
            }
            match key_of(&rows[i]).compare_exchange(0, key, Relaxed, Relaxed) {
                Ok(_) => {
                    used.fetch_add(1, Relaxed);
                    return Some((i, true));
                }
                Err(k) if k == key => return Some((i, false)),
                Err(_) => {}
            }
        }
        i = (i + 1) & mask;
    }
    None
}

/// The run of the layout's offsets: holders, record field.
const RUNS: [(u64, u64); 3] = [(0x40, 0x18), (0x39c0, 0x18), (0x5540, 0x38)];
/// The holders inside the context lie below this far from it (read: the
/// last is `ctx+0x321a0+2047*32`).
const CONTEXT_SPAN: u64 = 0x5_0000;

/// The title has filled the table at `table` by `layout` from the context
/// `context` (graphics: `kind` 0, compute: 1); from `crate::tablefill`.
pub(crate) fn filled(table: u64, layout: u64, context: u64, kind: u32) {
    if !counting() || !plausible(layout, 1) || !plausible(context, 8) || !plausible(table, 32) {
        return;
    }
    let Some(t) = tables() else { return };
    let began = cycles();
    HERE.with(|here| {
        let Some(c) = mine(t, here) else { return };
        let pass = here.pass.get();
        let handler = current_handler(here);
        total(c, if kind == 0 { T::tables_graphics } else { T::tables_compute }, 1);
        per_pass(c, pass, P::Tables, 1);
        per_handler(c, handler, H::Tables, 1);
        // SAFETY: the layout the filler has just read.
        let counts = unsafe { [0xb, 0xd, 0xf].map(|o| u64::from(((layout + o) as *const u8).read())) };
        let frame = FRAME.load(Relaxed);
        let mut e = layout + 0x18;
        let mut slots = 0;
        for (run, &n) in counts.iter().enumerate() {
            let (holders, field) = RUNS[run];
            for _ in 0..n {
                // SAFETY: the layout's entries the filler has just read.
                let entry = unsafe { (e as *const u32).read_unaligned() };
                e += 4;
                slots += 1;
                let slot = u64::from(entry & 0x7ff);
                let offset = u64::from((entry >> 11) & 0x7fe0);
                // SAFETY: the context's holder slot the filler has just read.
                let holder = unsafe { ((context + holders + slot * 8) as *const u64).read() };
                // SAFETY: the record the filler has just written.
                let record = unsafe { ((table + offset) as *const [u64; 4]).read_unaligned() };
                let words = [record[0] as u32, (record[0] >> 32) as u32, record[1] as u32];
                let k = if words[0] != crate::descriptor::VIEW_TAG { 3 } else { (words[2] >> 30).min(3) as usize };
                total(c, [T::kind_index, T::kind_constant, T::kind_placed, T::kind_other][k], 1);
                let at = |o: usize| T::r0_default as usize + run * 8 + o;
                let outcome = slot_outcome(t, c, here, holder, context, field, record, words, run, frame);
                add(c, at(outcome as usize), 1);
                if matches!(outcome, Outcome::SameNow | Outcome::SameBefore) {
                    total(c, [T::same_index, T::same_constant, T::same_placed, T::same_other][k], 1);
                }
            }
        }
        total(c, T::slots, slots);
        per_pass(c, pass, P::Slots, slots);
        per_handler(c, handler, H::Slots, slots);
        total(c, T::fill_cycles, cycles().wrapping_sub(began));
    });
}

#[derive(Clone, Copy)]
#[repr(usize)]
enum Outcome {
    Default,
    Own,
    New,
    SameNow,
    SameBefore,
    Moved,
    Rewritten,
    Full,
}

#[allow(clippy::too_many_arguments)]
fn slot_outcome(t: &Tables, c: &Counters, _here: &Here, holder: u64, context: u64, field: u64, record: [u64; 4], words: [u32; 3], run: usize, frame: u32) -> Outcome {
    if holder == 0 {
        return Outcome::Default;
    }
    let own = holder >= context && holder < context + CONTEXT_SPAN;
    if !own && !plausible(holder, 8) {
        return Outcome::Full;
    }
    // SAFETY: the holder's field the filler has just read.
    let at = unsafe { ((holder + field) as *const u64).read() };
    let hash = hash32(record);
    if own {
        match index_of_in(&t.holders, &t.holders_used, holder, |h| &h.key) {
            Some((i, true)) => {
                let h = &t.holders[i];
                h.info.store(OWN_BIT | (run as u64 + 1) << 62, Relaxed);
                h.record.store(at, Relaxed);
                h.hash.store(hash, Relaxed);
                total(c, T::own_new, 1);
            }
            Some((i, false)) => {
                let h = &t.holders[i];
                let (old_at, old_hash) = (h.record.swap(at, Relaxed), h.hash.swap(hash, Relaxed));
                let same = old_at == at && old_hash == hash;
                total(c, if same { T::own_same } else { T::own_changed }, 1);
            }
            None => {}
        }
        return Outcome::Own;
    }
    let base = IMAGE.load(Relaxed) as u64;
    if holder >= base && holder < base + IMAGE_SIZE.load(Relaxed) as u64 {
        total(c, T::static_slots, 1);
    }
    let Some((i, new)) = index_of_in(&t.holders, &t.holders_used, holder, |h| &h.key) else {
        return Outcome::Full;
    };
    let h = &t.holders[i];
    let word = u64::from(words[1]) | u64::from(words[2]) << 32;
    if new {
        // SAFETY: the holder the filler has just read.
        let first = unsafe { (holder as *const u64).read() };
        h.info.store((run as u64 + 1) << 62 | first & (OWN_BIT - 1), Relaxed);
        h.record.store(at, Relaxed);
        h.hash.store(hash, Relaxed);
        h.words.store(word, Relaxed);
        h.frames.store(u64::from(frame) << 32 | u64::from(frame), Relaxed);
        total(c, T::distinct, 1);
        total(c, T::distinct_new, 1);
        return Outcome::New;
    }
    let frames = h.frames.load(Relaxed);
    let (first, last) = ((frames >> 32) as u32, frames as u32);
    let now = last == frame;
    if !now {
        h.frames.store(u64::from(first) << 32 | u64::from(frame), Relaxed);
        total(c, T::distinct, 1);
        let gap = frame.wrapping_sub(last);
        total(c, if gap <= 1 { T::gap_1 } else if gap <= 10 { T::gap_10 } else if gap <= 100 { T::gap_100 } else { T::gap_more }, 1);
        let age = frame.wrapping_sub(first);
        if age >= 1 {
            total(c, T::age_1, 1);
        }
        if age >= 10 {
            total(c, T::age_10, 1);
        }
        if age >= 100 {
            total(c, T::age_100, 1);
        }
    }
    let old_at = h.record.swap(at, Relaxed);
    let old_hash = h.hash.swap(hash, Relaxed);
    h.words.store(word, Relaxed);
    if old_at != at {
        Outcome::Moved
    } else if old_hash != hash {
        Outcome::Rewritten
    } else if now {
        Outcome::SameNow
    } else {
        Outcome::SameBefore
    }
}

// --- the lines ---

struct Report {
    /// The sums at the last line, per cell.
    last: Vec<u64>,
    /// Rows summed since the last block of rows, and its frames.
    block: Vec<u64>,
    block_frames: f64,
    block_lines: u32,
    since_scan: u32,
}

static REPORT: std::sync::Mutex<Option<Report>> = std::sync::Mutex::new(None);

/// With the frame line: the census over `frames` frames.
pub(crate) fn line(frames: f64) {
    if !INSTALLED.load(Relaxed) || frames <= 0.0 {
        return;
    }
    let Some(t) = tables() else { return };
    let mut now = vec![0u64; CELLS];
    for th in t.threads.iter() {
        for (n, cell) in now.iter_mut().zip(th.cells.iter()) {
            *n = n.wrapping_add(cell.load(Relaxed));
        }
    }
    let mut guard = REPORT.lock().unwrap_or_else(|e| e.into_inner());
    let r = guard.get_or_insert_with(|| Report { last: vec![0; CELLS], block: vec![0; CELLS], block_frames: 0.0, block_lines: 0, since_scan: 0 });
    let delta: Vec<u64> = now.iter().zip(&r.last).map(|(a, b)| a.wrapping_sub(*b)).collect();
    r.last = now;
    let per_ms = per_ms();
    let mut text = format!("draw census frame frames={frames:.0} frame={}", FRAME.load(Relaxed));
    for (i, name) in T_NAMES.iter().enumerate() {
        use std::fmt::Write as _;
        let _ = write!(text, " {name}={}", delta[i]);
    }
    {
        use std::fmt::Write as _;
        let _ = write!(text, " hook_ms_per_frame={:.3} fill_ms_per_frame={:.3} holders_kept={} sources_kept={} threads={}",
            delta[T::hook_cycles as usize] as f64 / per_ms / frames,
            delta[T::fill_cycles as usize] as f64 / per_ms / frames,
            t.holders_used.load(Relaxed),
            t.sources_used.load(Relaxed),
            t.next_thread.load(Relaxed).min(THREADS));
    }
    tracing::info!("{text}");
    for (b, d) in r.block.iter_mut().zip(&delta) {
        *b = b.wrapping_add(*d);
    }
    r.block_frames += frames;
    r.block_lines += 1;
    if r.block_lines >= 5 {
        rows(t, &r.block, r.block_frames);
        r.block.iter_mut().for_each(|b| *b = 0);
        r.block_frames = 0.0;
        r.block_lines = 0;
    }
    r.since_scan += 1;
    if r.since_scan >= 30 {
        r.since_scan = 0;
        drop(guard);
        scan(t);
    }
}

/// The rows of passes, handlers and draw sites outside the loop, raw over
/// `frames` frames.
fn rows(t: &Tables, block: &[u64], frames: f64) {
    use std::fmt::Write as _;
    let base = IMAGE.load(Relaxed) as u64;
    let mut threads = String::new();
    for (i, th) in t.threads.iter().enumerate().take(t.next_thread.load(Relaxed).min(THREADS)) {
        let _ = write!(threads, " {i}:{}", th.tid.load(Relaxed));
    }
    tracing::info!("draw census threads{threads}");
    for i in 0..PASSES {
        let cells = &block[OFF_PASS + i * PM..OFF_PASS + (i + 1) * PM];
        if cells.iter().all(|&c| c == 0) {
            continue;
        }
        let key = t.pass_keys[i].load(Relaxed).wrapping_sub(1);
        let mut text = format!("draw census row kind=pass frames={frames:.0} function={:#x} id={} threads={:#x}", key >> 32, key as u32, t.pass_threads[i].load(Relaxed));
        for (name, v) in P_NAMES.iter().zip(cells) {
            let _ = write!(text, " {name}={v}");
        }
        tracing::info!("{text}");
    }
    for i in 0..HANDLERS {
        let cells = &block[OFF_HANDLER + i * HM..OFF_HANDLER + (i + 1) * HM];
        if cells.iter().all(|&c| c == 0) {
            continue;
        }
        let vtable = t.handler_keys[i].load(Relaxed);
        let handler = t.handler_impl[i].load(Relaxed);
        let mut text = format!("draw census row kind=handler frames={frames:.0} vtable={:#x} handler={:#x}", vtable.wrapping_sub(base), handler.wrapping_sub(base));
        for (name, v) in H_NAMES.iter().zip(cells) {
            let _ = write!(text, " {name}={v}");
        }
        tracing::info!("{text}");
    }
    for i in 0..SITES {
        let cells = &block[OFF_SITE + i * SM..OFF_SITE + (i + 1) * SM];
        if cells.iter().all(|&c| c == 0) {
            continue;
        }
        let ret = t.site_keys[i].load(Relaxed);
        let mut text = format!("draw census row kind=site frames={frames:.0} ret={:#x} wrapper={}", ret.wrapping_sub(base), t.site_wrapper[i].load(Relaxed));
        for (name, v) in S_NAMES.iter().zip(cells) {
            let _ = write!(text, " {name}={v}");
        }
        tracing::info!("{text}");
    }
}

/// What the holders kept are (every 30 lines): live, by run, by record kind
/// (index views as buffer or texture by the layer's view), by first qword,
/// spacing, the record's place against the holder, lifetimes of those gone.
fn scan(t: &Tables) {
    use std::collections::HashMap;
    let frame = FRAME.load(Relaxed);
    let base = IMAGE.load(Relaxed) as u64;
    let size = IMAGE_SIZE.load(Relaxed) as u64;
    let heap = crate::port_descriptors::marked_heap();
    let mut by_run = [[0u64; 7]; 3]; // kept, live, index buffer, index texture, index unknown, record in the view heap, in the image
    let mut own_kept = [0u64; 3];
    let mut kinds = [[0u64; 4]; 3];
    let mut firsts: [HashMap<u64, u64>; 3] = Default::default();
    let mut deltas: [HashMap<i64, u64>; 3] = Default::default();
    let mut addresses: [Vec<u64>; 3] = Default::default();
    let mut lifetimes = [[0u64; 6]; 3]; // gone holders by (last - first): 0, 1-9, 10-99, 100-999, 1000+; and gone count
    for h in t.holders.iter() {
        let key = h.key.load(Relaxed);
        if key == 0 {
            continue;
        }
        let info = h.info.load(Relaxed);
        let run = ((info >> 62) as usize).saturating_sub(1).min(2);
        if info & OWN_BIT != 0 {
            own_kept[run] += 1;
            continue;
        }
        let first_word = info & (OWN_BIT - 1);
        let frames = h.frames.load(Relaxed);
        let (first, last) = ((frames >> 32) as u32, frames as u32);
        let rec = h.record.load(Relaxed);
        let words = h.words.load(Relaxed);
        let b = &mut by_run[run];
        b[0] += 1;
        if key >= base && key < base + size {
            b[6] += 1;
        }
        if frame.wrapping_sub(last) <= 100 {
            b[1] += 1;
        } else {
            let life = last.wrapping_sub(first);
            let bucket = match life {
                0 => 0,
                1..=9 => 1,
                10..=99 => 2,
                100..=999 => 3,
                _ => 4,
            };
            lifetimes[run][bucket] += 1;
            lifetimes[run][5] += 1;
        }
        let (w1, w2) = (words as u32, (words >> 32) as u32);
        let kind = (w2 >> 30) as usize;
        kinds[run][kind.min(3)] += 1;
        if kind == 0 {
            match crate::descriptor::record_is_buffer([crate::descriptor::VIEW_TAG, w1, w2]) {
                Some(true) => b[2] += 1,
                Some(false) => b[3] += 1,
                None => b[4] += 1,
            }
        }
        if let Some((start, len)) = heap
            && rec >= start
            && rec < start + len
        {
            b[5] += 1;
        }
        let class = if first_word >= base && first_word < base + size { first_word - base } else if first_word == 0 { 0 } else { 1 };
        *firsts[run].entry(class).or_default() += 1;
        *deltas[run].entry((rec as i64).wrapping_sub(key as i64).clamp(-0x1000, 0x1000)).or_default() += 1;
        addresses[run].push(key);
    }
    for run in 0..3 {
        if by_run[run][0] == 0 {
            continue;
        }
        let top = |m: &HashMap<u64, u64>| {
            let mut v: Vec<_> = m.iter().map(|(k, n)| (*n, *k)).collect();
            v.sort_unstable_by(|a, b| b.cmp(a));
            v.iter().take(8).map(|(n, k)| format!("{k:#x}:{n}")).collect::<Vec<_>>().join(",")
        };
        let mut d: Vec<_> = deltas[run].iter().map(|(k, n)| (*n, *k)).collect();
        d.sort_unstable_by(|a, b| b.cmp(a));
        let deltas = d.iter().take(6).map(|(n, k)| format!("{k:#x}:{n}")).collect::<Vec<_>>().join(",");
        let a = &mut addresses[run];
        a.sort_unstable();
        let mut strides: HashMap<u64, u64> = HashMap::new();
        for w in a.windows(2) {
            *strides.entry((w[1] - w[0]).min(0x10_0000)).or_default() += 1;
        }
        let b = by_run[run];
        tracing::info!(
            "draw census holders run={run} frame={frame} kept={} live_100={} index_buffer={} index_texture={} index_unknown={} record_in_view_heap={} in_image={} own_kept={} \
             kinds={}/{}/{}/{} gone={} life_0={} life_1_9={} life_10_99={} life_100_999={} life_1000={} first_qword={} record_minus_holder={} strides={}",
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], own_kept[run],
            kinds[run][0], kinds[run][1], kinds[run][2], kinds[run][3],
            lifetimes[run][5], lifetimes[run][0], lifetimes[run][1], lifetimes[run][2], lifetimes[run][3], lifetimes[run][4],
            top(&firsts[run]), deltas, top(&strides),
        );
    }
}

/// Counter cycles a millisecond.
fn per_ms() -> f64 {
    static PER: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *PER.get_or_init(|| {
        let (t, c) = (std::time::Instant::now(), cycles());
        std::thread::sleep(std::time::Duration::from_millis(20));
        (cycles().wrapping_sub(c)) as f64 / (t.elapsed().as_secs_f64() * 1000.0)
    })
}
