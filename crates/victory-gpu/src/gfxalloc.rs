//! The title's allocator bookkeeping that lies inside its 174 MB graphics buffer, kept by the
//! layer (`VICTORY_GFX_ALLOC`, off by default; `re_notes/gfxalloc.md`, M13 of `plan.md`).
//!
//! Three kinds of bookkeeping lie in the buffer and are read back by the title's processor
//! (read in build 1.0.2.1): the **slabs**' free links (a free element's first dword, read by the
//! pops title+0x4f3f960 / +0x4f3fad0, written by the frame's push title+0x5244d50), the **pool
//! blocks' nodes** (0x18 bytes in a pool block, read back by the block takes title+0x4e9b480 /
//! +0x50b8970) and the **fixed-size pools**' free links (a free element's first qword; the
//! matrix-block pools after arena 3 and three pools in the slab tail; take title+0x1377e0,
//! give-back +0x4ea5b80, chain +0x15dd8c0). Besides, a material's slot block is moved by copying
//! its old bytes (title+0x4f66a8e in +0x4f669b0).
//!
//! `victory_loader::gfx_alloc` hands each of those instructions to a hook here, which does the
//! access itself. The switch:
//!
//! - `count`: every access done as the title does it, counted per row and frame;
//! - `check`: the same, and the layer's tables ([`tables`], fed by the stores and creations the
//!   hooks are told of) compared with what the title reads at every read, each difference
//!   counted and the first ones logged. The proof: zero over a run;
//! - `1` (native): every read of bookkeeping answered from the tables; nothing of it is read
//!   from the buffer. A slot block's move is made again from the material's own sources (its
//!   textures, the kind's defaults) instead of from its old bytes. The title's **stores** of
//!   links and nodes stay (they are harmless to memory the processor writes into; keeping them
//!   lets the switch change at any moment of a run, `VICTORY_AB`, with nothing to bring back).
//!
//! The tables are kept in every mode, so `VICTORY_AB=<s>,VICTORY_GFX_ALLOC` alternates native
//! phases with `check` phases (or `count`, if that is the switch's value) in one run.

#[path = "gfxalloc/tables.rs"]
mod tables;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use tables::{Nodes, PoolTable, Pools, SlabTable, Slabs};

// ---------------------------------------------------------------------------
// Build-dependent values (build 1.0.2.1, image offsets; read in the decompiled C and the
// disassembly, `re_notes/gfxalloc.md`).

/// The buffer's extent: pool base, and the three parts' sizes (read, title+0x1e86440).
const BUFFER_BASE: usize = 0x75df140;
const BUFFER_SIZES: [usize; 3] = [0x75df168, 0x75df170, 0x75df178];
/// Slab object fields (read, title+0xcc0f80): base, packed head, element size, count.
const SLAB_BASE: u64 = 0x10;
const SLAB_HEAD: u64 = 0x18;
const SLAB_SIZE: u64 = 0x20;
const SLAB_COUNT: u64 = 0x24;
/// Fixed-size pool object fields (read, title+0x58f4f40 / +0x15dd8c0): base, count, element, head.
const POOL_BASE: u64 = 0x10;
const POOL_COUNT: u64 = 0x18;
const POOL_ELEMENT: u64 = 0x28;
const POOL_HEAD: u64 = 0x30;
/// Node fields (read, title+0x4e9b480): next, owner, stamp.
const NODE_OWNER: u64 = 8;
const NODE_STAMP: u64 = 0x10;
/// A material's slot block, made again (read, title+0x249a790 / +0x4f669b0): the kind
/// `[material]`, its table `[kind]` with the parameter count at +1, the positions at `[+8]`, the
/// defaults at `[+0x10]`; the block's dwords `byte [kind+0xcfd]`; the textures `[material+0x10]`.
const KIND_WORDS: u64 = 0xcfd;
const MATERIAL_TEXTURES: u64 = 0x10;
/// title+0x4f96840(textures, u): the texture record of parameter `u`, or 0.
const TEXTURE_OF: usize = 0x4f96840;
/// title+0x4f96880(defaults, u): the default slot number of parameter `u`.
const DEFAULT_OF: usize = 0x4f96880;
/// The descriptor records' base: a record's slot number is `(record - base) >> 5`.
const RECORDS_BASE: usize = 0xa943aa8;
/// The texture record's descriptor record (read: `[rec + 0x18]`).
const TEXTURE_RECORD: u64 = 0x18;

// ---------------------------------------------------------------------------
// The switch.

/// 0 off, 1 `count`, 2 `check`, 3 `1` (native).
fn mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    // Read once, here: the switch of this module.
    *MODE.get_or_init(|| mode_of(&std::env::var("VICTORY_GFX_ALLOC").unwrap_or_default()))
}

fn mode_of(text: &str) -> u8 {
    match text.trim() {
        "1" => 3,
        t if t.eq_ignore_ascii_case("check") => 2,
        t if t.eq_ignore_ascii_case("count") => 1,
        _ => 0,
    }
}

/// The switch's bit among those that change while the title runs (`VICTORY_AB`).
fn changing() -> Option<u32> {
    #[cfg(feature = "diagnostics")]
    {
        static BIT: OnceLock<Option<u32>> = OnceLock::new();
        *BIT.get_or_init(|| crate::ab::bit("VICTORY_GFX_ALLOC"))
    }
    #[cfg(not(feature = "diagnostics"))]
    None
}

/// Whether the launcher is to patch the title for it.
pub fn wanted() -> bool {
    mode() != 0 || changing().is_some() || check_changing().is_some()
}

static WORKING: AtomicBool = AtomicBool::new(false);

/// Whether reads of bookkeeping are answered from the tables now.
#[inline]
fn native() -> bool {
    #[cfg(feature = "diagnostics")]
    if let Some(bit) = changing() {
        return crate::ab::on(bit);
    }
    mode() == 3
}

/// The compare's own bit among those that change (`VICTORY_GFX_ALLOC_CHECK` named in
/// `VICTORY_AB`): with it, a phase that is not native compares only when that bit is on, so one
/// run has `count`, `check` and native phases.
fn check_changing() -> Option<u32> {
    #[cfg(feature = "diagnostics")]
    {
        static BIT: OnceLock<Option<u32>> = OnceLock::new();
        *BIT.get_or_init(|| crate::ab::bit("VICTORY_GFX_ALLOC_CHECK"))
    }
    #[cfg(not(feature = "diagnostics"))]
    None
}

/// Whether reads done from memory are compared with the tables (`check`, and the phases of
/// `VICTORY_AB` that are not native unless the switch says `count`).
#[inline]
fn checking() -> bool {
    if native() {
        return false;
    }
    #[cfg(feature = "diagnostics")]
    if let Some(bit) = check_changing() {
        return crate::ab::on(bit);
    }
    mode() != 1
}

/// Told by the launcher: whether every row is patched.
pub fn hooked(working: bool) {
    let working = working && crate::callers::title().is_some();
    WORKING.store(working, Relaxed);
    if wanted() {
        if working {
            tracing::warn!(
                mode = ["off", "count", "check", "native"][mode() as usize],
                changing = changing().is_some(),
                "gfx alloc (VICTORY_GFX_ALLOC): the title's slab links, pool-block nodes, fixed-pool links and slot-block moves go through the layer"
            );
        } else {
            tracing::warn!("gfx alloc: not working, the title's rows were not patched (their bytes differ, or no image was named)");
        }
    }
}

/// The hooks in the order of `victory_loader::gfx_alloc::TABLE`.
pub fn hook_addresses() -> [usize; ROWS] {
    [
        slab_pop as *const () as usize,
        slab_pop_again as *const () as usize,
        second_pop as *const () as usize,
        second_pop_again as *const () as usize,
        slab_push as *const () as usize,
        second_push as *const () as usize,
        node_read_g as *const () as usize,
        node_next_g as *const () as usize,
        node_end_g as *const () as usize,
        node_read_c as *const () as usize,
        node_next_c as *const () as usize,
        node_end_c as *const () as usize,
        node_link_g as *const () as usize,
        node_owner_g as *const () as usize,
        node_link_c as *const () as usize,
        node_owner_c as *const () as usize,
        pool_take as *const () as usize,
        pool_give as *const () as usize,
        pool_made as *const () as usize,
        heap_move as *const () as usize,
    ]
}

// ---------------------------------------------------------------------------
// Counts.

pub const ROWS: usize = 20;

/// The rows' names, in the table's order.
const NAMES: [&str; ROWS] = [
    "slab pop",
    "slab pop again",
    "48-byte pop",
    "48-byte pop again",
    "slab push",
    "48-byte push",
    "node read",
    "node next",
    "node end",
    "node read (compute)",
    "node next (compute)",
    "node end (compute)",
    "node link",
    "node owner",
    "node link (compute)",
    "node owner (compute)",
    "pool take",
    "pool give-back",
    "pool made",
    "slot block move",
];

/// Per row: calls, answered from a table, read from the buffer, of those not known to a table,
/// differences, accesses outside the buffer (the fixed-size pools' rows).
const CALLS: usize = 0;
const TABLE: usize = 1;
const MEMORY: usize = 2;
const UNKNOWN: usize = 3;
const DIFFERS: usize = 4;
const OUTSIDE: usize = 5;
const KINDS: usize = 6;

static N: [[AtomicU64; KINDS]; ROWS] = [const { [const { AtomicU64::new(0) }; KINDS] }; ROWS];
/// The same, summed over the run.
static RUN: [[AtomicU64; KINDS]; ROWS] = [const { [const { AtomicU64::new(0) }; KINDS] }; ROWS];

#[inline]
fn count(row: usize, kind: usize) {
    N[row][kind].fetch_add(1, Relaxed);
}

/// A difference: counted, and the first ones said.
#[cold]
fn differs(row: usize, what: std::fmt::Arguments) {
    count(row, DIFFERS);
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Relaxed) < 32 {
        tracing::warn!(row = NAMES[row], "gfx alloc check: the table differs from what the title reads: {what}");
    }
}

// ---------------------------------------------------------------------------
// The tables.

/// Bytes of old slot blocks read by the moves (not bookkeeping: the blocks' own bytes).
static HEAP_BYTES: AtomicU64 = AtomicU64::new(0);

static SLABS: Slabs = Slabs::new();
static NODES: Nodes = Nodes::new();
static POOLS: Pools = Pools::new();

fn image() -> usize {
    crate::callers::title().map_or(0, |(b, _)| b)
}

/// The buffer's `[start, end)`, once the title has made it.
static BUFFER_AT: OnceLock<(u64, u64)> = OnceLock::new();

fn buffer() -> Option<(u64, u64)> {
    if let Some(&b) = BUFFER_AT.get() {
        return Some(b);
    }
    let base = image();
    if base == 0 {
        return None;
    }
    // SAFETY: globals of the title's image.
    let start = unsafe { read_u64((base + BUFFER_BASE) as u64) };
    let size: u64 = BUFFER_SIZES.iter().map(|&g| unsafe { read_u64((base + g) as u64) }).fold(0, u64::wrapping_add);
    if start == 0 || size == 0 || size > 1 << 32 {
        return None;
    }
    Some(*BUFFER_AT.get_or_init(|| (start, start + size)))
}

fn in_buffer(at: u64) -> bool {
    buffer().is_some_and(|(s, e)| at >= s && at < e)
}

/// # Safety
/// `at` is memory of the title's that the instruction the hook stands for would read.
#[inline]
unsafe fn read_u64(at: u64) -> u64 {
    unsafe { (at as *const u64).read_unaligned() }
}
#[inline]
unsafe fn read_u32(at: u64) -> u32 {
    unsafe { (at as *const u32).read_unaligned() }
}
#[inline]
unsafe fn read_u8(at: u64) -> u8 {
    unsafe { (at as *const u8).read() }
}

/// A slab first seen: its table if its links are still the title's set-up's (nothing pushed yet:
/// the head's push count, bits 34 and up, is 0; pops change no link). In `check`, its links in
/// memory are compared with the set-up's once.
fn slab_of(row: usize, object: u64) -> Option<&'static SlabTable> {
    SLABS.get(object, || {
        // SAFETY: the title's slab object (the pop and push read these fields themselves).
        let (head, base, size, count) = unsafe { (read_u64(object + SLAB_HEAD), read_u64(object + SLAB_BASE), read_u32(object + SLAB_SIZE), read_u32(object + SLAB_COUNT)) };
        if head >> 34 != 0 {
            tracing::warn!(object = format_args!("{object:#x}"), head = format_args!("{head:#x}"), "gfx alloc: a slab first seen after a push; its links are read from the buffer");
            return None;
        }
        let table = SlabTable::fresh(base, size, count)?;
        if checking() {
            for i in 0..count {
                // SAFETY: the slab's elements (base + i * size, i < count).
                let there = unsafe { read_u32(base + i as u64 * size as u64) } & 0x1ffff;
                if Some(there) != table.link(i) {
                    differs(row, format_args!("slab {object:#x} element {i}: {there:#x} in memory at first sight, not the set-up's"));
                    break;
                }
            }
        }
        Some(table)
    })
}

// ---------------------------------------------------------------------------
// The hooks (`extern "system" fn(registers, stack)`; `victory_loader::gfx_alloc::reg` places).

mod reg {
    pub const R15: usize = 0;
    pub const R14: usize = 1;
    pub const RDI: usize = 4;
    pub const RSI: usize = 5;
    pub const RBP: usize = 6;
    pub const RBX: usize = 7;
    pub const R9: usize = 10;
    pub const R8: usize = 11;
    pub const RDX: usize = 12;
    pub const RCX: usize = 13;
    pub const RAX: usize = 14;
}

type Kept = *mut [usize; 15];

/// A pop's load: element `rax & 0x1ffff` of slab `rcx` at `[base + edx]`, into `out`.
fn pop(row: usize, kept: Kept, base: usize, out: usize) {
    // SAFETY: the stub's kept registers, on its stack, popped back after this.
    let k = unsafe { &mut *kept };
    count(row, CALLS);
    let (object, index) = (k[reg::RCX] as u64, (k[reg::RAX] & 0x1ffff) as u32);
    let at = k[base] as u64 + (k[reg::RDX] as u64 & 0xffff_ffff);
    let table = slab_of(row, object);
    if native() {
        if let Some(link) = table.and_then(|t| t.link(index)) {
            count(row, TABLE);
            k[out] = link as usize;
            return;
        }
        count(row, UNKNOWN);
    }
    count(row, MEMORY);
    // SAFETY: the address the title's `mov` reads.
    let there = unsafe { read_u32(at) };
    k[out] = there as usize;
    if checking() {
        match table.map(|t| t.link(index)) {
            Some(Some(link)) if link & 0x1ffff == there & 0x1ffff => {}
            Some(link) => differs(row, format_args!("slab {object:#x} element {index}: {:#x} in memory, {link:?} in the table", there & 0x1ffff)),
            None => count(row, UNKNOWN),
        }
    }
}

/// A push's store: `ebp` as the link of element `elem` (index `ecx`) of slab `object`.
fn push(row: usize, kept: Kept, elem: usize, object: usize) {
    // SAFETY: as in `pop`.
    let k = unsafe { &mut *kept };
    count(row, CALLS);
    let (object, at, index, link) = (k[object] as u64, k[elem] as u64, (k[reg::RCX] & 0x1ffff) as u32, k[reg::RBP] as u32);
    match slab_of(row, object) {
        Some(t) => {
            if checking() && t.index_of(at) != Some(index) {
                differs(row, format_args!("slab {object:#x}: element {at:#x} is not index {index}"));
            }
            t.set_link(index, link);
        }
        None => count(row, UNKNOWN),
    }
    // The title's own store, kept (see the module's head).
    // SAFETY: the element the title's `mov` writes.
    unsafe { (at as *mut u32).write_unaligned(link) };
}

extern "system" fn slab_pop(kept: Kept, _stack: usize) {
    pop(0, kept, reg::RDI, reg::R9);
}
extern "system" fn slab_pop_again(kept: Kept, _stack: usize) {
    pop(1, kept, reg::R8, reg::R9);
}
extern "system" fn second_pop(kept: Kept, _stack: usize) {
    pop(2, kept, reg::RDI, reg::R8);
}
extern "system" fn second_pop_again(kept: Kept, _stack: usize) {
    pop(3, kept, reg::R8, reg::R9);
}
extern "system" fn slab_push(kept: Kept, _stack: usize) {
    push(4, kept, reg::R14, reg::R15);
}
extern "system" fn second_push(kept: Kept, _stack: usize) {
    push(5, kept, reg::RBX, reg::RDI);
}

/// The walk's first read: owner `rcx` and stamp `edx` of node `r15`.
fn node_read(row: usize, kept: Kept) {
    // SAFETY: as in `pop`.
    let k = unsafe { &mut *kept };
    count(row, CALLS);
    let node = k[reg::R15] as u64;
    let told = NODES.read(node);
    if native() {
        if let Some((owner, stamp)) = told {
            count(row, TABLE);
            k[reg::RCX] = owner as usize;
            k[reg::RDX] = stamp as usize;
            return;
        }
        count(row, UNKNOWN);
    }
    count(row, MEMORY);
    // SAFETY: the node the title's two `mov`s read.
    let (owner, stamp) = unsafe { (read_u64(node + NODE_OWNER), read_u32(node + NODE_STAMP)) };
    k[reg::RCX] = owner as usize;
    k[reg::RDX] = stamp as usize;
    if checking() {
        match told {
            Some(t) if t == (owner, stamp) => {}
            Some(t) => differs(row, format_args!("node {node:#x}: owner {owner:#x} stamp {stamp} in memory, {t:x?} in the table")),
            None => count(row, UNKNOWN),
        }
    }
}

/// The walk's second read: the next node into `r15`.
fn node_next(row: usize, kept: Kept) {
    // SAFETY: as in `pop`.
    let k = unsafe { &mut *kept };
    count(row, CALLS);
    let node = k[reg::R15] as u64;
    let told = NODES.take_next(node);
    if native() {
        if let Some(next) = told {
            count(row, TABLE);
            k[reg::R15] = next as usize;
            return;
        }
        count(row, UNKNOWN);
    }
    count(row, MEMORY);
    // SAFETY: the node the title's `mov` reads.
    let next = unsafe { read_u64(node) };
    k[reg::R15] = next as usize;
    if checking() {
        match told {
            Some(t) if t == next => {}
            Some(t) => differs(row, format_args!("node {node:#x}: next {next:#x} in memory, {t:#x} in the table")),
            None => count(row, UNKNOWN),
        }
    }
}

fn node_end(row: usize, kept: Kept) {
    // SAFETY: as in `pop`; read only.
    let k = unsafe { &*kept };
    count(row, CALLS);
    NODES.end(k[reg::R14] as u64, k[reg::RBX] as u64, k[reg::RAX] as u32);
}

fn node_link(row: usize, kept: Kept) {
    // SAFETY: as in `pop`; read only.
    let k = unsafe { &*kept };
    count(row, CALLS);
    NODES.link(k[reg::RBX] as u64, k[reg::RDX] as u64);
}

fn node_owner(row: usize, kept: Kept) {
    // SAFETY: as in `pop`; read only.
    let k = unsafe { &*kept };
    count(row, CALLS);
    NODES.owner(k[reg::RBX] as u64, k[reg::R14] as u64, k[reg::RAX] as u32);
}

extern "system" fn node_read_g(kept: Kept, _stack: usize) {
    node_read(6, kept);
}
extern "system" fn node_next_g(kept: Kept, _stack: usize) {
    node_next(7, kept);
}
extern "system" fn node_end_g(kept: Kept, _stack: usize) {
    node_end(8, kept);
}
extern "system" fn node_read_c(kept: Kept, _stack: usize) {
    node_read(9, kept);
}
extern "system" fn node_next_c(kept: Kept, _stack: usize) {
    node_next(10, kept);
}
extern "system" fn node_end_c(kept: Kept, _stack: usize) {
    node_end(11, kept);
}
extern "system" fn node_link_g(kept: Kept, _stack: usize) {
    node_link(12, kept);
}
extern "system" fn node_owner_g(kept: Kept, _stack: usize) {
    node_owner(13, kept);
}
extern "system" fn node_link_c(kept: Kept, _stack: usize) {
    node_link(14, kept);
}
extern "system" fn node_owner_c(kept: Kept, _stack: usize) {
    node_owner(15, kept);
}

/// The take: `rax = [rcx+0x30]` (the pool object, outside the buffer), `rdx = [rax]` (the head's
/// link, inside it for the pools that live there).
extern "system" fn pool_take(kept: Kept, _stack: usize) {
    const ROW: usize = 16;
    // SAFETY: as in `pop`.
    let k = unsafe { &mut *kept };
    count(ROW, CALLS);
    let object = k[reg::RCX] as u64;
    // SAFETY: the pool object's head, which the title's first `mov` reads.
    let head = unsafe { read_u64(object + POOL_HEAD) };
    k[reg::RAX] = head as usize;
    let table = if in_buffer(head) { POOLS.get(object) } else { None };
    if table.is_none() && !in_buffer(head) {
        count(ROW, OUTSIDE);
        // SAFETY: the address the title's second `mov` reads (outside the buffer).
        k[reg::RDX] = unsafe { read_u64(head) } as usize;
        return;
    }
    if native() {
        if let Some(link) = table.as_ref().and_then(|t| t.link(head)) {
            count(ROW, TABLE);
            k[reg::RDX] = link as usize;
            return;
        }
        count(ROW, UNKNOWN);
    }
    count(ROW, MEMORY);
    // SAFETY: as above.
    let there = unsafe { read_u64(head) };
    k[reg::RDX] = there as usize;
    if checking() {
        match table.map(|t| t.link(head)) {
            Some(Some(link)) if link == there => {}
            Some(link) => differs(ROW, format_args!("pool {object:#x} element {head:#x}: next {there:#x} in memory, {link:x?} in the table")),
            None => count(ROW, UNKNOWN),
        }
    }
}

extern "system" fn pool_give(kept: Kept, _stack: usize) {
    const ROW: usize = 17;
    // SAFETY: as in `pop`; read only.
    let k = unsafe { &*kept };
    count(ROW, CALLS);
    let (object, at) = (k[reg::RCX] as u64, k[reg::RDX] as u64);
    if !in_buffer(at) {
        count(ROW, OUTSIDE);
        return;
    }
    // SAFETY: the pool object's head, which the tail's `mov` reads next.
    let head = unsafe { read_u64(object + POOL_HEAD) };
    match POOLS.get(object) {
        Some(t) if t.set_link(at, head) => {}
        _ => count(ROW, UNKNOWN),
    }
}

extern "system" fn pool_made(kept: Kept, _stack: usize) {
    const ROW: usize = 18;
    // SAFETY: as in `pop`; read only.
    let k = unsafe { &*kept };
    count(ROW, CALLS);
    let object = k[reg::RCX] as u64;
    // SAFETY: the pool object, which the tail reads.
    let (base, n, element) = unsafe { (read_u64(object + POOL_BASE), read_u64(object + POOL_COUNT), read_u64(object + POOL_ELEMENT)) };
    if in_buffer(base) {
        let table = PoolTable::chain(base, element, n);
        if table.is_none() {
            count(ROW, UNKNOWN);
        }
        POOLS.set(object, table);
    } else {
        count(ROW, OUTSIDE);
        if POOLS.len() != 0 {
            POOLS.set(object, None);
        }
    }
}

/// The slot block of material `material` made again from its sources, `words` dwords, and the
/// position of parameter `param` in it (the one title+0x4f669b0 is setting: its texture is the
/// new one already, so the old block differs there by right).
///
/// # Safety
/// `material` is the material of title+0x4f669b0 at its move (rbx), `param` its parameter (rsi).
unsafe fn slots_of(material: u64, words: usize, param: u64) -> Option<(Vec<u32>, usize)> {
    let base = image();
    if base == 0 {
        return None;
    }
    // SAFETY: (all of it) the material's own objects, which title+0x249a790 reads the same way,
    // and two leaf routines of the title's that read them.
    unsafe {
        let kind = read_u64(material);
        let table_head = read_u64(kind);
        if read_u8(kind + KIND_WORDS) as usize != words {
            return None;
        }
        let params = read_u8(table_head + 1) as usize;
        let positions = read_u64(table_head + 8);
        let defaults = read_u64(table_head + 0x10);
        let textures = read_u64(material + MATERIAL_TEXTURES);
        let table: Vec<u8> = (0..params).map(|u| read_u8(positions + u as u64)).collect();
        let setting = read_u8(positions + param) as usize;
        let texture_of: extern "system" fn(u64, u64) -> u64 = std::mem::transmute(base + TEXTURE_OF);
        let default_of: extern "system" fn(u64, u64) -> u32 = std::mem::transmute(base + DEFAULT_OF);
        let records = read_u64((base + RECORDS_BASE) as u64);
        let words = tables::slots(words, &table, |u| match texture_of(textures, u as u64) {
            0 => default_of(defaults, u as u64),
            record => (read_u64(record + TEXTURE_RECORD).wrapping_sub(records) >> 5) as u32,
        })?;
        Some((words, setting))
    }
}

/// The move's copy: `r8` bytes from the old block `rdx` to the new `rcx` of material `rbx`.
extern "system" fn heap_move(kept: Kept, _stack: usize) {
    const ROW: usize = 19;
    // SAFETY: as in `pop`; read only.
    let k = unsafe { &*kept };
    count(ROW, CALLS);
    let (to, from, len, material, param) = (k[reg::RCX] as u64, k[reg::RDX] as u64, k[reg::R8], k[reg::RBX] as u64, k[reg::RSI] as u64);
    if len % 4 == 0 && native() {
        // SAFETY: the material at the move.
        if let Some((words, _)) = unsafe { slots_of(material, len / 4, param) } {
            count(ROW, TABLE);
            // SAFETY: the new block of `len` bytes the title's copy writes.
            unsafe { std::ptr::copy_nonoverlapping(words.as_ptr() as *const u8, to as *mut u8, len) };
            return;
        }
        count(ROW, UNKNOWN);
    }
    count(ROW, MEMORY);
    HEAP_BYTES.fetch_add(len as u64, Relaxed);
    // SAFETY: the title's copy, its own arguments (two blocks of the heap, distinct).
    unsafe { std::ptr::copy(from as *const u8, to as *mut u8, len) };
    if checking() && len % 4 == 0 {
        // SAFETY: as above; the old block, just read.
        match unsafe { slots_of(material, len / 4, param) } {
            Some((words, setting)) => {
                // SAFETY: the new block holds the old one's bytes now.
                let old = unsafe { std::slice::from_raw_parts(to as *const u32, len / 4) };
                if let Some(i) = (0..words.len()).find(|&i| i != setting && words[i] != old[i]) {
                    differs(ROW, format_args!("material {material:#x}: slot {i} is {:#x} in the old block, {:#x} made again", old[i], words[i]));
                }
            }
            None => count(ROW, UNKNOWN),
        }
    }
}

// ---------------------------------------------------------------------------
// The line.

/// The title's present is over: every 64 presents, the rows' counts per frame.
#[cfg(feature = "diagnostics")]
pub(crate) fn frame() {
    if !WORKING.load(Relaxed) {
        return;
    }
    static FRAMES: AtomicU64 = AtomicU64::new(0);
    let frames = FRAMES.fetch_add(1, Relaxed) + 1;
    if frames % 64 != 0 {
        return;
    }
    let mut parts = Vec::new();
    let mut read_bytes = 0.0;
    for row in 0..ROWS {
        let n: Vec<u64> = (0..KINDS).map(|k| N[row][k].swap(0, Relaxed)).collect();
        for k in 0..KINDS {
            RUN[row][k].fetch_add(n[k], Relaxed);
        }
        if n[CALLS] == 0 {
            continue;
        }
        let per = |x: u64| x as f64 / 64.0;
        read_bytes += per(n[MEMORY]) * [4.0, 4.0, 4.0, 4.0, 0.0, 0.0, 12.0, 8.0, 0.0, 12.0, 8.0, 0.0, 0.0, 0.0, 0.0, 0.0, 8.0, 0.0, 0.0, 0.0][row];
        parts.push(format!(
            "{} {:.1} (table {:.1}, buffer {:.1}, unknown {:.1}, outside {:.1}, differ {})",
            NAMES[row],
            per(n[CALLS]),
            per(n[TABLE]),
            per(n[MEMORY]),
            per(n[UNKNOWN]),
            per(n[OUTSIDE]),
            n[DIFFERS]
        ));
    }
    let differ_run: u64 = RUN.iter().map(|r| r[DIFFERS].load(Relaxed)).sum();
    let (seen, fresh) = SLABS.known();
    tracing::info!(
        native = native(),
        checking = checking(),
        differ_run,
        bookkeeping_read_bytes_per_frame = format_args!("{read_bytes:.0}"),
        slot_block_bytes_read_per_frame = format_args!("{:.0}", HEAP_BYTES.swap(0, Relaxed) as f64 / 64.0),
        slabs = format_args!("{fresh} of {seen}"),
        nodes = NODES.len(),
        pools = POOLS.len(),
        "gfx alloc (VICTORY_GFX_ALLOC) per frame over 64: {}",
        parts.join("; ")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_reads_its_words() {
        assert_eq!([mode_of(""), mode_of("count"), mode_of("CHECK"), mode_of("1"), mode_of("0"), mode_of("yes")], [0, 1, 2, 3, 0, 0]);
    }

    #[test]
    fn there_is_a_hook_and_a_name_for_every_row() {
        assert_eq!(hook_addresses().len(), ROWS);
        assert!(hook_addresses().iter().all(|&h| h != 0));
        assert_eq!(NAMES.len(), ROWS);
        // The hooks' register places are the stub's (victory_loader::buffer_hook::KEPT).
        let kept = ["r15", "r14", "r13", "r12", "rdi", "rsi", "rbp", "rbx", "r11", "r10", "r9", "r8", "rdx", "rcx", "rax"];
        assert_eq!([kept[reg::R15], kept[reg::R14], kept[reg::RDI], kept[reg::RBP], kept[reg::RBX], kept[reg::R9], kept[reg::R8], kept[reg::RDX], kept[reg::RCX], kept[reg::RAX]], [
            "r15", "r14", "rdi", "rbp", "rbx", "r9", "r8", "rdx", "rcx", "rax"
        ]);
    }

    /// The hooks over memory of the test's own, as the stub calls them: a slab whose links lie
    /// in a vector, popped and pushed through the hooks with the registers the title's rows
    /// have. The table is fed by the push hook only, and the pop hook's answer is the memory's.
    #[test]
    fn the_slab_hooks_load_and_store_as_the_title_s_instructions() {
        // A slab object as the title's: base, head 0, element 0x40, count 8.
        let mut elements = vec![0u8; 0x40 * 8];
        let base = elements.as_mut_ptr() as u64;
        for i in 0..8u32 {
            let v = if i < 7 { i + 1 } else { 0x1ffff };
            elements[(i * 0x40) as usize..(i * 0x40) as usize + 4].copy_from_slice(&v.to_le_bytes());
        }
        let mut object = [0u64; 6];
        object[2] = base;
        object[4] = 0x40 | (8 << 32);
        let obj = object.as_ptr() as u64;
        let mut k = [0usize; 15];
        // pop of index 0: rcx object, rax head 0, rdi base, rdx 0.
        k[reg::RCX] = obj as usize;
        k[reg::RDI] = base as usize;
        slab_pop(&mut k, 0);
        assert_eq!(k[reg::R9], 1, "element 0's link from memory");
        assert_eq!(slab_of(0, obj).map(|t| t.link(0)), Some(Some(1)), "the table, made fresh at first sight");
        // push of element 3 with the head's index 5: r14 element, r15 object, rcx 3, ebp 5.
        let mut p = [0usize; 15];
        p[reg::R14] = (base + 3 * 0x40) as usize;
        p[reg::R15] = obj as usize;
        p[reg::RCX] = 3;
        p[reg::RBP] = 5;
        slab_push(&mut p, 0);
        assert_eq!(&elements[3 * 0x40..3 * 0x40 + 4], &5u32.to_le_bytes(), "the title's store is made");
        assert_eq!(slab_of(0, obj).and_then(|t| t.link(3)), Some(5), "and told to the table");
        // pop of index 3 (rax head 3, rdx 3 * 0x40): memory and table agree.
        k[reg::RAX] = 3;
        k[reg::RDX] = 3 * 0x40;
        let before = N[0][DIFFERS].load(Relaxed);
        slab_pop(&mut k, 0);
        assert_eq!(k[reg::R9], 5);
        assert_eq!(N[0][DIFFERS].load(Relaxed), before);
    }
    /// The walk's hooks over nodes of the test's own: what the creators were told is what the
    /// reads give, and a node whose memory says otherwise is a difference (`check`).
    #[test]
    fn the_node_hooks_give_back_what_they_were_told() {
        let mut block = vec![0u64; 16];
        let p = block.as_mut_ptr();
        let at = |i: usize| p as u64 + 8 * i as u64;
        // SAFETY: (all of it) the test's own vector, written through its pointer as the
        // title's stores would write it.
        let set = |i: usize, v: u64| unsafe { p.add(i).write(v) };
        let (a, b) = (at(0), at(4));
        // node a: the first of its block (next 0), owner 0xa0, stamp 1; node b in front of it.
        for (node, next, owner, stamp) in [(a, 0u64, 0xa0u64, 1u32), (b, a, 0xb0, 2)] {
            let mut k = [0usize; 15];
            k[reg::RBX] = node as usize;
            k[reg::RDX] = next as usize;
            node_link_g(&mut k, 0);
            k[reg::R14] = owner as usize;
            k[reg::RAX] = stamp as usize;
            node_owner_g(&mut k, 0);
            // The tails' stores, as the title makes them.
            let i = ((node - at(0)) / 8) as usize;
            set(i, next);
            set(i + 1, owner);
            set(i + 2, stamp as u64);
        }
        let before = N[6][DIFFERS].load(Relaxed) + N[7][DIFFERS].load(Relaxed);
        let mut k = [0usize; 15];
        k[reg::R15] = b as usize;
        let mut seen = Vec::new();
        while k[reg::R15] != 0 {
            node_read_g(&mut k, 0);
            seen.push((k[reg::RCX], k[reg::RDX]));
            node_next_g(&mut k, 0);
        }
        assert_eq!(seen, vec![(0xb0, 2), (0xa0, 1)]);
        assert_eq!(N[6][DIFFERS].load(Relaxed) + N[7][DIFFERS].load(Relaxed), before, "memory and table agree");
        // The end node of a block take; then its memory is changed behind the hooks' back.
        let mut k = [0usize; 15];
        k[reg::R14] = at(8) as usize;
        k[reg::RBX] = 0xc0;
        k[reg::RAX] = 3;
        node_end_g(&mut k, 0);
        set(8, 0);
        set(9, 0xc1);
        set(10, 3);
        k[reg::R15] = at(8) as usize;
        node_read_g(&mut k, 0);
        assert_eq!(k[reg::RCX], 0xc1, "check mode answers from memory");
        assert_eq!(N[6][DIFFERS].load(Relaxed) + N[7][DIFFERS].load(Relaxed), before + 1, "and counts the difference");
        drop(block);
    }

    /// The fixed-size pool's hooks over a pool of the test's own inside a buffer range the test
    /// names: made, taken, given back; the link the take reads agrees with the table.
    #[test]
    fn the_pool_hooks_keep_a_pool_in_the_buffer() {
        let mut elements = vec![0u64; 4 * 6]; // 6 elements of 32 bytes
        let e = elements.as_mut_ptr();
        let base = e as u64;
        let _ = BUFFER_AT.set((base, base + 32 * 6));
        if buffer() != Some((base, base + 32 * 6)) {
            return; // another test named the range first (none does today)
        }
        // SAFETY: (all of it) the test's own memory, written through its pointers as the
        // title's instructions would write it.
        let put = |p: *mut u64, i: usize, v: u64| unsafe { p.add(i).write(v) };
        let get = |p: *mut u64, i: usize| unsafe { p.add(i).read() };
        for i in 0..6 {
            put(e, 4 * i, if i < 5 { base + 32 * (i as u64 + 1) } else { 0 });
        }
        // The pool object: +0x10 base, +0x18 count, +0x20 free, +0x28 element, +0x30 head.
        let mut object = vec![0u64; 8];
        let o = object.as_mut_ptr();
        for (i, v) in [(2, base), (3, 6), (4, 6), (5, 32), (6, base)] {
            put(o, i, v);
        }
        let obj = o as u64;
        let mut k = [0usize; 15];
        k[reg::RCX] = obj as usize;
        pool_made(&mut k, 0);
        assert_eq!(POOLS.get(obj).map(|t| t.count), Some(6));
        let differs_before = N[16][DIFFERS].load(Relaxed);
        // Take: rax the head, rdx its link; the title then stores rdx as the head.
        pool_take(&mut k, 0);
        assert_eq!((k[reg::RAX] as u64, k[reg::RDX] as u64), (base, base + 32));
        put(o, 6, k[reg::RDX] as u64);
        // Give it back: the tail stores the head into the element, then the element is the head.
        let mut g = [0usize; 15];
        g[reg::RCX] = obj as usize;
        g[reg::RDX] = base as usize;
        pool_give(&mut g, 0);
        put(e, 0, get(o, 6));
        put(o, 6, base);
        pool_take(&mut k, 0);
        assert_eq!((k[reg::RAX] as u64, k[reg::RDX] as u64), (base, base + 32));
        assert_eq!(N[16][DIFFERS].load(Relaxed), differs_before);
        // A pool outside the buffer: no table, the link read where it lies.
        let mut far = vec![0x1234u64, 0];
        let mut other = vec![0u64; 8];
        put(other.as_mut_ptr(), 6, far.as_mut_ptr() as u64);
        k[reg::RCX] = other.as_mut_ptr() as usize;
        let outside = N[16][OUTSIDE].load(Relaxed);
        pool_take(&mut k, 0);
        assert_eq!(k[reg::RDX], 0x1234);
        assert_eq!(N[16][OUTSIDE].load(Relaxed), outside + 1);
        drop((elements, object, far, other));
    }
}
