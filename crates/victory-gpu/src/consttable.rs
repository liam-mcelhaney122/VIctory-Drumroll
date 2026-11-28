//! The title's two constants tables over card memory of ours (`VICTORY_CONSTANTS_TABLE=1`; off
//! by default; read once, when the title makes the tables).
//!
//! What the title does (read in the decompiled C and the disassembly of build 1.0.2.1, image
//! offsets; `re_notes/rootlayout.md` 16.1):
//!
//! - title+0x15e3f90, called with 2, makes two buffer objects that are globals of the image:
//!   title+0x8492dd0 (0xd6 elements of 16 bytes) and title+0x849ac40 (0x7e3 elements of 16
//!   bytes). Each is made through title+0xb69420 with usage 0x104 and an initialiser that
//!   names bytes to copy in and no memory, so the creation (title+0x6dc20, reached by the jump
//!   at title+0x4ec54f0) takes memory of the title's general heaps for it;
//! - title+0x545bfa0 fills two arrays of the image (title+0x8492070 and title+0x8492e10) and
//!   sends each whole to its object: an update of kind 1 through title+0x52dd400 and
//!   title+0x4f4210, which copies the array into a block of the transient pool and records the
//!   list's buffer copy (method 0x78) out of the pool's resource into the object's;
//! - passes bind the objects as constant buffers (title+0x50cfe60 and 14 others).
//!
//! Nothing of the title's found by the objects' names reads or writes their memory on the
//! processor: the bytes come by the list's copy and go by the binds. The title's own copy is
//! the two arrays in the image.
//!
//! What it cost (measured, run `place1`, 15.11): the larger table is bound about 430 times a
//! frame through the table of views, read at offsets the programs compute, and each bind took a
//! copy of its 0x7e30 bytes out of title memory: 13.4 of the 14.1 MB of constants copied a
//! frame.
//!
//! What the switch does:
//!
//! 1. **The creation is answered with memory of ours.** At the creation's first instruction
//!    (the hook `victory_loader::buffer_hook::MAKING` hands `crate::port_classes::making` the
//!    registers; that calls [`making`]) the initialiser's third word, "memory to use instead of
//!    allocating", is set to a place in a buffer of ours in card memory the processor maps
//!    (`crate::ownbuf::mapped_beside`, made as `B` is). The title's routine then places its
//!    resource there by its own code (read: with memory brought it copies no bytes in and does
//!    not own the memory, so its destructor frees none; the bytes it would have copied in are a
//!    block of title+0x15e3f90's stack that nothing wrote, so none are lost, and the buffer of
//!    ours starts as zeros). No instruction of the title's is
//!    changed for this beyond the creation's hook, which is the classes' and byte-checked there;
//!    the two creations are known by the object in `rcx` (a global of the image), their
//!    elements, their usage and where the creation returns to, and the image is checked once
//!    to be the build read ([`build_checked`]).
//! 2. **The title's copy into a table is done on the card, at its place in the list**
//!    ([`copy`], from `crate::list`'s buffer copy): out of the title's graphics buffer on the
//!    card where the pool's block lies there (the redirect), else out of the list's upload
//!    memory filled at submission. That is the order the console has: a view ahead of the copy
//!    reads the old bytes, one behind it the new ones, and lists sent earlier are not changed
//!    under the card. A copy done by the processor at submission would write the table while
//!    earlier lists still read it.
//! 3. **A view of a table is bound in the buffer of ours** ([`bind`], [`slot`]): at the card's
//!    address of its first byte, for a translation that reads the table as raw bytes
//!    (`crate::constplace::decide` decides, as for the title's own buffer). Nothing is copied,
//!    no fill is queued.
//!
//! What stays as it was: with the switch off, without the creation's hook (the launcher places
//! it for this switch, as it does for `VICTORY_PORT_CLASSES` and `VICTORY_OWN_RESOURCES`; it is
//! not placed where the creation's bytes differ), on another build, without card
//! memory the processor maps, or with a translation that reads tables' constants through
//! constant buffer views, the creation is left alone and nothing here acts.
//!
//! What it leans on, and what shows when it does not hold:
//! - nothing reads the tables' memory on the processor. A reader would get the bytes the card
//!   has (slowly: card memory through the bus), one frame late at most while the copy of its
//!   own frame has not run. A view this module refuses is such a reader (its copy is filled
//!   from the mapping at submission): counted in the line, and to be 0;
//! - the switch does not change while the title runs: where the table lies is decided when
//!   the title makes it.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::constplace::{Buffer, Place, decide};

/// One of the two tables as the title's code has it (build 1.0.2.1, read).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Table {
    /// The buffer object: a global of the image.
    pub(crate) object: u32,
    /// Its elements and the bytes of one (the arguments of title+0xb69420).
    pub(crate) count: u32,
    pub(crate) size: u16,
    /// Where `lea rcx, [the object]` and `call title+0xb69420` stand in title+0x15e3f90.
    pub(crate) lea: u32,
    pub(crate) call: u32,
    /// Where the table lies in the buffer of ours.
    pub(crate) at: u32,
}

impl Table {
    pub(crate) const fn bytes(&self) -> u64 {
        self.count as u64 * self.size as u64
    }
}

/// The two tables: the larger first.
pub(crate) const TABLES: [Table; 2] = [
    Table { object: 0x849_ac40, count: 0x7e3, size: 0x10, lea: 0x15e_407e, call: 0x15e_40a1, at: 0 },
    Table { object: 0x849_2dd0, count: 0xd6, size: 0x10, lea: 0x15e_402e, call: 0x15e_4051, at: 0x8000 },
];

/// The routine both creations go through, the call of the creation in it and where that call
/// returns to; the jump the call goes to, and the creation it jumps to.
const MAKER: u32 = 0xb6_9420;
const MAKER_CALL: u32 = 0xb6_94ca;
const MAKER_RETURN: u32 = 0xb6_94cf;
const CREATION_JUMP: u32 = 0x4ec_54f0;
const CREATION: u32 = 0x6_dc20;
/// The usage both are made with (the sixth argument of title+0xb69420).
const USAGE: u16 = 0x104;
/// The buffer of ours: one tile of 64 KiB holds both.
pub(crate) const ROOM: u64 = 64 << 10;

/// Where `lea rcx, [rip + d]` at `at` points (`48 8d 0d` and 32 bits).
pub(crate) fn lea_rcx_target(bytes: &[u8], at: u64) -> Option<u64> {
    (bytes.len() >= 7 && bytes[..3] == [0x48, 0x8d, 0x0d]).then(|| (at + 7).wrapping_add_signed(i64::from(i32::from_le_bytes([bytes[3], bytes[4], bytes[5], bytes[6]]))))
}

/// Where the jump or call of `opcode` (`e8` call, `e9` jump) and 32 bits at `at` goes.
pub(crate) fn branch_target(bytes: &[u8], at: u64, opcode: u8) -> Option<u64> {
    (bytes.len() >= 5 && bytes[0] == opcode).then(|| (at + 5).wrapping_add_signed(i64::from(i32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]))))
}

/// Whether the image is the build the offsets above were read in: both objects are loaded
/// into `rcx` and made by a call of title+0xb69420 where read, that routine calls the jump to
/// the creation where read, and the jump goes to the creation. `read` gives the image's bytes
/// at an offset (false: not there).
pub(crate) fn build_checked(read: impl Fn(u32, &mut [u8]) -> bool) -> Result<(), String> {
    let lea = |at: u32| {
        let mut b = [0u8; 7];
        read(at, &mut b).then(|| lea_rcx_target(&b, u64::from(at))).flatten()
    };
    let branch = |at: u32, opcode: u8| {
        let mut b = [0u8; 5];
        read(at, &mut b).then(|| branch_target(&b, u64::from(at), opcode)).flatten()
    };
    for t in &TABLES {
        if lea(t.lea) != Some(u64::from(t.object)) {
            return Err(format!("title+{:#x} does not load the object title+{:#x} into rcx", t.lea, t.object));
        }
        if branch(t.call, 0xe8) != Some(u64::from(MAKER)) {
            return Err(format!("title+{:#x} does not call title+{MAKER:#x}", t.call));
        }
    }
    if branch(MAKER_CALL, 0xe8) != Some(u64::from(CREATION_JUMP)) {
        return Err(format!("title+{MAKER_CALL:#x} does not call title+{CREATION_JUMP:#x}"));
    }
    if branch(CREATION_JUMP, 0xe9) != Some(u64::from(CREATION)) {
        return Err(format!("title+{CREATION_JUMP:#x} does not jump to the creation title+{CREATION:#x}"));
    }
    Ok(())
}

/// Whether the tables lie in the room apart, each on 256 bytes (a constant buffer view's
/// address and a raw view's both stand there).
pub(crate) fn laid_out(tables: &[Table], room: u64) -> bool {
    tables.iter().enumerate().all(|(i, t)| {
        let (from, to) = (u64::from(t.at), u64::from(t.at) + t.bytes());
        t.bytes() != 0
            && from.is_multiple_of(256)
            && to <= room
            && tables.iter().enumerate().all(|(j, o)| i == j || to <= u64::from(o.at) || u64::from(o.at) + o.bytes() <= from)
    })
}

/// What a creation is to this module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Creation {
    /// Not one of the two objects.
    NotOurs,
    /// One of the two (its place in [`TABLES`]), made as read: its memory is brought.
    Table(usize),
    /// One of the two objects, but not made as read: left alone, and why.
    Differs(&'static str),
}

/// What the creation of the buffer object at image offset `object` (`None`: not in the image)
/// is: with `count` elements of `size` bytes and `usage` in the object, the initialiser's
/// three words `init` (bytes to copy in, how many, memory to use; `None`: no initialiser or
/// not readable), returning to image offset `returns`.
pub(crate) fn creation(object: Option<u32>, count: u32, size: u16, usage: u16, init: Option<[u64; 3]>, returns: Option<u32>) -> Creation {
    let Some(k) = object.and_then(|o| TABLES.iter().position(|t| t.object == o)) else {
        return Creation::NotOurs;
    };
    let t = &TABLES[k];
    if count != t.count || size != t.size {
        return Creation::Differs("its elements are not the ones read");
    }
    if usage != USAGE {
        return Creation::Differs("its usage is not the one read");
    }
    let Some(init) = init else {
        return Creation::Differs("it has no initialiser to name memory in");
    };
    if init[2] != 0 {
        return Creation::Differs("its initialiser names memory already");
    }
    if init[1] != t.bytes() {
        return Creation::Differs("its initialiser's bytes are not the table's");
    }
    if returns != Some(MAKER_RETURN) {
        return Creation::Differs("it is not made through title+0xb69420");
    }
    Creation::Table(k)
}

/// Where in the room of `room` bytes at `start` a copy of `len` bytes to `to` lies, if all of
/// it does.
pub(crate) fn copy_place(start: u64, room: u64, to: u64, len: u64) -> Option<u64> {
    (len != 0 && to >= start && to.checked_add(len)? <= start + room).then(|| to - start)
}

// ---- The switch and the buffer of ours ------------------------------------------------------

/// `VICTORY_CONSTANTS_TABLE=1`, read once.
pub(crate) fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_CONSTANTS_TABLE"))
}

/// The buffer of ours: itself, where the processor writes it, the card's address of its first
/// byte.
struct Held {
    buffer: ID3D12Resource,
    place: Buffer,
}

// SAFETY: D3D12 resources are free-threaded; the rest is numbers.
unsafe impl Send for Held {}
// SAFETY: as above.
unsafe impl Sync for Held {}

/// The buffer, once a creation asked for it (`None` inside: it could not be made, or the
/// image, the translation or the system is not what this needs; said once).
static HELD: OnceLock<Option<Held>> = OnceLock::new();
/// Where it starts for the processor (0 until made): the quick look of every bind and copy.
static START: AtomicU64 = AtomicU64::new(0);
/// Which of the two tables were made over it.
static BROUGHT: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];

fn held_now() -> Option<&'static Held> {
    HELD.get()?.as_ref()
}

/// The buffer, made at the first creation that is one of the two.
fn held() -> Option<&'static Held> {
    HELD.get_or_init(|| {
        if !laid_out(&TABLES, ROOM) {
            tracing::error!("constants table: the two tables do not fit the buffer as laid out; nothing is brought");
            return None;
        }
        let Some((base, size)) = crate::callers::title() else {
            tracing::warn!("constants table (VICTORY_CONSTANTS_TABLE): no title image is known; nothing is brought");
            return None;
        };
        let read = |at: u32, out: &mut [u8]| {
            let at = at as usize;
            if at.checked_add(out.len()).is_none_or(|end| end > size) {
                return false;
            }
            // SAFETY: inside the title's mapped image (checked above); its code is readable.
            out.copy_from_slice(unsafe { std::slice::from_raw_parts((base + at) as *const u8, out.len()) });
            true
        };
        if let Err(why) = build_checked(read) {
            tracing::warn!(why, "constants table (VICTORY_CONSTANTS_TABLE): the title's code is not the build read (1.0.2.1); nothing is brought");
            return None;
        }
        if !(victory_shader::emit::table_constants_raw() || crate::rootlayout::table_views()) {
            tracing::warn!(
                "constants table (VICTORY_CONSTANTS_TABLE) needs a translation that reads tables' constant buffers as raw bytes (VICTORY_ROOT_CONSTANTS=2, or VICTORY_TITLE_ROOTS=1 with VICTORY_TITLE_ROOTS_CBV=1); nothing is brought"
            );
            return None;
        }
        let Some((buffer, start, gpu)) = crate::ownbuf::mapped_beside(ROOM) else {
            tracing::warn!("constants table (VICTORY_CONSTANTS_TABLE): no buffer of ours in card memory the processor maps (no host yet, or no such memory here); nothing is brought");
            return None;
        };
        crate::host::name(&buffer, || "the title's constants tables, ours".into());
        let start = start as u64;
        let end = start + ROOM;
        START.store(start, Relaxed);
        tracing::warn!(
            at = format_args!("{start:#x}"),
            card = format_args!("{gpu:#x}"),
            bytes = ROOM,
            "constants table (VICTORY_CONSTANTS_TABLE): a buffer of ours in card memory the processor maps stands for the title's two constants tables; \
             the title's copies into them run on the card at their place in the list, their views are bound there, nothing is copied for a bind"
        );
        Some(Held { buffer, place: Buffer { start, p4: end, p5: end, end, gpu } })
    })
    .as_ref()
}

/// The registers' places in what the creation's hook hands over
/// (`victory_loader::buffer_hook::KEPT`).
const RDX: usize = 12;
const RCX: usize = 13;

/// The title's buffer creation begins (`crate::port_classes::making` calls this first): `rcx`
/// is the object, `rdx` the initialiser, `stack` the stack pointer, where the creation returns
/// to. For one of the two tables made as read, the initialiser is given memory of ours.
pub(crate) fn making(kept: &[usize; 15], stack: usize) {
    if !wanted() {
        return;
    }
    let (object, init_at) = (kept[RCX], kept[RDX]);
    let Some(offset) = crate::callers::in_title(object) else {
        return;
    };
    if !TABLES.iter().any(|t| t.object as usize == offset) {
        return;
    }
    // The object's words the creation itself reads: +8 elements, +0xc (12 bits) the bytes of
    // one, +0xe the usage.
    let mut words = [0u8; 0x10];
    let read = crate::host::read_into(object as *const u8, &mut words);
    let count = u32::from_le_bytes([words[8], words[9], words[10], words[11]]);
    let size = u16::from_le_bytes([words[0xc], words[0xd]]) & 0xfff;
    let usage = u16::from_le_bytes([words[0xe], words[0xf]]);
    let mut init = None;
    let mut three = [0u8; 24];
    if init_at != 0 && crate::host::read_into(init_at as *const u8, &mut three) {
        init = Some([0, 8, 16].map(|i| u64::from_le_bytes(three[i..i + 8].try_into().unwrap_or_default())));
    }
    let mut back = [0u8; 8];
    let returns = (stack != 0 && crate::host::read_into(stack as *const u8, &mut back))
        .then(|| crate::callers::in_title(u64::from_le_bytes(back) as usize))
        .flatten()
        .map(|r| r as u32);
    let what = if read { creation(Some(offset as u32), count, size, usage, init, returns) } else { Creation::Differs("the object is not readable") };
    match what {
        Creation::NotOurs => {}
        Creation::Differs(why) => {
            tracing::warn!(object = format_args!("title+{offset:#x}"), why, "constants table (VICTORY_CONSTANTS_TABLE): this table is not made as read; it is left in the title's memory");
        }
        Creation::Table(k) => {
            let Some(held) = held() else {
                return;
            };
            let t = &TABLES[k];
            let at = held.place.start + u64::from(t.at);
            // SAFETY: the initialiser's third word, in the frame of the title's routine on
            // this thread's stack (its three words were read just above); the creation has
            // not read it yet (its first instruction has not run).
            unsafe { ((init_at + 0x10) as *mut u64).write_unaligned(at) };
            BROUGHT[k].store(true, Relaxed);
            tracing::warn!(
                object = format_args!("title+{:#x}", t.object),
                elements = t.count,
                bytes = t.bytes(),
                at = format_args!("{at:#x}"),
                card = format_args!("{:#x}", held.place.gpu + u64::from(t.at)),
                "constants table (VICTORY_CONSTANTS_TABLE): the title makes this table over card memory of ours (its creation is told the memory to use)"
            );
        }
    }
}

// ---- Binds and copies -------------------------------------------------------------------------

const BOUND_ROOT: usize = 0;
const BOUND_SLOT: usize = 1;
const BOUND_BYTES: usize = 2;
/// Refused binds by `crate::constplace::Why` (5), in its order.
const REFUSED: usize = 3;
const CARD_OWN: usize = 8;
const CARD_UPLOAD: usize = 9;
const CARD_BYTES: usize = 10;
const LEFT: usize = 11;
const LEFT_BYTES: usize = 12;
const COUNTS: usize = 13;
static COUNTED: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// Whether `address` lies in the buffer of ours (and so in a table's room).
#[inline]
pub(crate) fn holds(address: u64) -> bool {
    let start = START.load(Relaxed);
    start != 0 && address >= start && address < start + ROOM
}

/// The decision for a view of `size` bytes at `address` of which the program reads `reads`:
/// the card's address in the buffer of ours, counted; `None` outside the buffer, and where
/// `crate::constplace::decide` refuses (counted by why: such a view is copied as before, out
/// of card memory).
fn placed(address: u64, size: u32, reads: u32, raw: bool) -> Option<(&'static Held, u64)> {
    if !holds(address) {
        return None;
    }
    let held = held_now()?;
    match decide(Some(&held.place), address, size, reads, raw) {
        Place::Card(at) => Some((held, at)),
        Place::Copy(why) => {
            COUNTED[REFUSED + why as usize].fetch_add(1, Relaxed);
            None
        }
    }
}

/// The card's address a root view of the `size` bytes of title memory at `address` is bound
/// to, if they are a table's in the buffer of ours.
pub(crate) fn bind(address: u64, size: u32, reads: u32, raw: bool) -> Option<u64> {
    let (_, at) = placed(address, size, reads, raw)?;
    COUNTED[BOUND_ROOT].fetch_add(1, Relaxed);
    COUNTED[BOUND_BYTES].fetch_add(u64::from(size), Relaxed);
    Some(at)
}

/// [`bind`] for a slot of the table of views: the buffer of ours and the offset in it.
pub(crate) fn slot(address: u64, size: u32, reads: u32, raw: bool) -> Option<(ID3D12Resource, u64)> {
    let (held, _) = placed(address, size, reads, raw)?;
    let offset = address - held.place.start;
    // (`HostHeap::raw_at` asks for an offset on 16 bytes; the tables lie on 256.)
    if !offset.is_multiple_of(16) {
        COUNTED[REFUSED + crate::constplace::Why::Off4 as usize].fetch_add(1, Relaxed);
        return None;
    }
    COUNTED[BOUND_SLOT].fetch_add(1, Relaxed);
    COUNTED[BOUND_BYTES].fetch_add(u64::from(size), Relaxed);
    Some((held.buffer.clone(), offset))
}

/// The title's buffer copy of `len` bytes from `from` to `to`, recorded in `list`: done on the
/// card at this place of the list if `to` is a table's memory in the buffer of ours. False:
/// not this module's, or it could not be recorded (the copy then goes the old way, by the
/// processor at submission, and is counted).
pub(crate) fn copy(list: &crate::host::HostList, to: usize, from: usize, len: usize) -> bool {
    if !holds(to as u64) {
        return false;
    }
    let Some(held) = held_now() else {
        return false;
    };
    let left = || {
        COUNTED[LEFT].fetch_add(1, Relaxed);
        COUNTED[LEFT_BYTES].fetch_add(len as u64, Relaxed);
        false
    };
    let Some(at) = copy_place(held.place.start, ROOM, to as u64, len as u64) else {
        return left();
    };
    // Under the redirect the pool's block the title copied its array into lies in the title's
    // graphics buffer on the card already: the card copies out of that.
    let own = if crate::ownbuf::redirected() { crate::ownbuf::lookup(from as u64, len as u64) } else { None };
    let done = match &own {
        Some(copy) => list.table_copy(&held.buffer, at, Some((&copy.buffer, copy.offset(from as u64))), from, len),
        None => list.table_copy(&held.buffer, at, None, from, len),
    };
    if !done {
        return left();
    }
    COUNTED[if own.is_some() { CARD_OWN } else { CARD_UPLOAD }].fetch_add(1, Relaxed);
    COUNTED[CARD_BYTES].fetch_add(len as u64, Relaxed);
    true
}

/// The line's text for the counts `c` a frame and how many tables were brought.
pub(crate) fn line_text(c: &[f64], brought: usize) -> String {
    let refused: f64 = c[REFUSED..REFUSED + 5].iter().sum();
    let why: Vec<String> = (0..5).filter(|&i| c[REFUSED + i] > 0.0).map(|i| format!("{} {:.1}", crate::constplace::why_name(i), c[REFUSED + i])).collect();
    format!(
        "constants table per frame (VICTORY_CONSTANTS_TABLE, {brought} of {} tables over card memory of ours): {:.1} views bound in it ({:.1} root views, {:.1} slots of the table of views; {:.0} KB named, none copied, no fill); \
         {:.1} views refused and copied out of card memory by the processor [{}]; the title's copies into it: {:.2} on the card at their place ({:.2} out of the title's buffer on the card, {:.2} through upload memory; {:.1} KB), \
         {:.2} left to the processor at submission ({:.1} KB)",
        TABLES.len(),
        c[BOUND_ROOT] + c[BOUND_SLOT],
        c[BOUND_ROOT],
        c[BOUND_SLOT],
        c[BOUND_BYTES] / 1024.0,
        refused,
        why.join(", "),
        c[CARD_OWN] + c[CARD_UPLOAD],
        c[CARD_OWN],
        c[CARD_UPLOAD],
        c[CARD_BYTES] / 1024.0,
        c[LEFT],
        c[LEFT_BYTES] / 1024.0,
    )
}

/// The frame line's own (`crate::constplace::line` calls it): the counts a frame since the
/// last line, if the switch is set.
pub(crate) fn line(frames: f64) {
    if !wanted() {
        return;
    }
    let brought = BROUGHT.iter().filter(|b| b.load(Relaxed)).count();
    let c: Vec<f64> = COUNTED.iter().map(|c| c.swap(0, Relaxed) as f64 / frames.max(1.0)).collect();
    if brought == 0 {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                "constants table (VICTORY_CONSTANTS_TABLE): no table was made over memory of ours so far (the title's buffer creation must tell the layer: the launcher says at the start whether it patched it; or see the lines above)"
            );
        });
    }
    tracing::info!("{}", line_text(&c, brought));
}

/// For card tests: a buffer made as the tables' is, where the processor writes it and the
/// card's address of its first byte. It is nobody's: nothing here knows of it.
#[cfg(test)]
pub(crate) fn made_for_test() -> Option<(ID3D12Resource, usize, u64)> {
    crate::ownbuf::mapped_beside(ROOM)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image of the build read, as far as [`build_checked`] looks: the instructions at
    /// their places, each pointing where it was read to point.
    fn image() -> std::collections::HashMap<u32, Vec<u8>> {
        let rel = |at: u32, len: u32, to: u32| (i64::from(to) - i64::from(at + len)) as i32;
        let mut m = std::collections::HashMap::new();
        for t in &TABLES {
            let mut lea = vec![0x48, 0x8d, 0x0d];
            lea.extend(rel(t.lea, 7, t.object).to_le_bytes());
            m.insert(t.lea, lea);
            let mut call = vec![0xe8];
            call.extend(rel(t.call, 5, MAKER).to_le_bytes());
            m.insert(t.call, call);
        }
        let mut call = vec![0xe8];
        call.extend(rel(MAKER_CALL, 5, CREATION_JUMP).to_le_bytes());
        m.insert(MAKER_CALL, call);
        let mut jump = vec![0xe9];
        jump.extend(rel(CREATION_JUMP, 5, CREATION).to_le_bytes());
        m.insert(CREATION_JUMP, jump);
        m
    }

    fn reader(m: &std::collections::HashMap<u32, Vec<u8>>) -> impl Fn(u32, &mut [u8]) -> bool + '_ {
        |at, out| match m.get(&at) {
            Some(b) if b.len() >= out.len() => {
                out.copy_from_slice(&b[..out.len()]);
                true
            }
            _ => false,
        }
    }

    /// The instructions as the disassembly of build 1.0.2.1 has them (read): the two loads of
    /// the objects and the calls behind them, with the displacements written there.
    #[test]
    fn the_instructions_read_point_where_they_were_read_to_point() {
        // 0x15e407e  lea rcx, [rip + 0x6eb6bbb]  ; image+0x849ac40
        assert_eq!(lea_rcx_target(&[0x48, 0x8d, 0x0d, 0xbb, 0x6b, 0xeb, 0x06], 0x15e_407e), Some(0x849_ac40));
        // 0x15e402e  lea rcx, [rip + 0x6eaed9b]  ; image+0x8492dd0
        assert_eq!(lea_rcx_target(&[0x48, 0x8d, 0x0d, 0x9b, 0xed, 0xea, 0x06], 0x15e_402e), Some(0x849_2dd0));
        // Another register or too few bytes: not that instruction.
        assert_eq!(lea_rcx_target(&[0x48, 0x8d, 0x15, 0xbb, 0x6b, 0xeb, 0x06], 0x15e_407e), None);
        assert_eq!(lea_rcx_target(&[0x48, 0x8d, 0x0d, 0xbb], 0x15e_407e), None);
        // A call back to title+0xb69420 from title+0x15e40a1 and a jump forward.
        let back = (0xb6_9420i64 - 0x15e_40a6) as i32;
        let mut call = vec![0xe8];
        call.extend(back.to_le_bytes());
        assert_eq!(branch_target(&call, 0x15e_40a1, 0xe8), Some(0xb6_9420));
        assert_eq!(branch_target(&call, 0x15e_40a1, 0xe9), None, "a call is not a jump");
        assert_eq!(branch_target(&[0xe9, 0x10, 0, 0, 0], 0x100, 0xe9), Some(0x115));
        assert_eq!(branch_target(&[0xe9, 0x10], 0x100, 0xe9), None);
    }

    #[test]
    fn the_build_is_known_by_the_two_creations_and_the_way_to_the_creation() {
        let whole = image();
        assert_eq!(build_checked(reader(&whole)), Ok(()));
        // Any one of the six instructions another, or not there: not the build.
        for &at in whole.keys() {
            let mut other = whole.clone();
            other.get_mut(&at).unwrap()[1] ^= 0x40;
            assert!(build_checked(reader(&other)).is_err(), "another displacement at {at:#x}");
            let mut other = whole.clone();
            other.get_mut(&at).unwrap()[0] = 0x90;
            assert!(build_checked(reader(&other)).is_err(), "another instruction at {at:#x}");
            let mut other = whole.clone();
            other.remove(&at);
            assert!(build_checked(reader(&other)).is_err(), "nothing readable at {at:#x}");
        }
        assert!(build_checked(|_, _| false).is_err());
    }

    #[test]
    fn the_tables_lie_apart_in_the_room_on_256_bytes() {
        assert!(laid_out(&TABLES, ROOM));
        assert_eq!(TABLES[0].bytes(), 0x7e30);
        assert_eq!(TABLES[1].bytes(), 0xd60);
        // Not: over one another, past the end, off 256, or of nothing.
        let t = TABLES[0];
        assert!(!laid_out(&[t, Table { at: 0x7e00, ..TABLES[1] }], ROOM));
        assert!(!laid_out(&[t, Table { at: 0xf800, ..TABLES[1] }], ROOM));
        assert!(!laid_out(&[t, Table { at: 0x8010, ..TABLES[1] }], ROOM));
        assert!(!laid_out(&[Table { count: 0, ..t }], ROOM));
        assert!(laid_out(&[t], 0x7e30) && !laid_out(&[t], 0x7e2f));
    }

    #[test]
    fn only_the_two_creations_made_as_read_are_brought() {
        let t = TABLES[0];
        let init = Some([0x1000, t.bytes(), 0]);
        let made = |object, count, size, usage, init, returns| creation(object, count, size, usage, init, returns);
        assert_eq!(made(Some(t.object), t.count, t.size, USAGE, init, Some(MAKER_RETURN)), Creation::Table(0));
        let s = TABLES[1];
        assert_eq!(made(Some(s.object), s.count, s.size, USAGE, Some([0x1000, s.bytes(), 0]), Some(MAKER_RETURN)), Creation::Table(1));
        // Any other buffer object: nothing to do with this, whatever else it is.
        assert_eq!(made(Some(t.object + 0x10), t.count, t.size, USAGE, init, Some(MAKER_RETURN)), Creation::NotOurs);
        assert_eq!(made(None, t.count, t.size, USAGE, init, Some(MAKER_RETURN)), Creation::NotOurs);
        // The object, but not as read: left alone, each for its reason.
        let differs = |c: Creation| matches!(c, Creation::Differs(_));
        assert!(differs(made(Some(t.object), t.count + 1, t.size, USAGE, init, Some(MAKER_RETURN))));
        assert!(differs(made(Some(t.object), t.count, 0x20, USAGE, init, Some(MAKER_RETURN))));
        assert!(differs(made(Some(t.object), t.count, t.size, 0x4, init, Some(MAKER_RETURN))));
        assert!(differs(made(Some(t.object), t.count, t.size, USAGE, None, Some(MAKER_RETURN))));
        assert!(differs(made(Some(t.object), t.count, t.size, USAGE, Some([0x1000, t.bytes(), 0x9_9571_aa00]), Some(MAKER_RETURN))), "memory brought by the title");
        assert!(differs(made(Some(t.object), t.count, t.size, USAGE, Some([0x1000, 0x100, 0]), Some(MAKER_RETURN))));
        assert!(differs(made(Some(t.object), t.count, t.size, USAGE, init, Some(0x4ec_5496))), "made from another place");
        assert!(differs(made(Some(t.object), t.count, t.size, USAGE, init, None)));
        // The sister's elements in the larger table's object: not as read.
        assert!(differs(made(Some(t.object), s.count, s.size, USAGE, Some([0x1000, s.bytes(), 0]), Some(MAKER_RETURN))));
    }

    #[test]
    fn a_copy_is_taken_only_wholly_inside_the_room() {
        let start = 0x1eb_69ef_0000u64;
        assert_eq!(copy_place(start, ROOM, start, 0x7e30), Some(0));
        assert_eq!(copy_place(start, ROOM, start + 0x8000, 0xd60), Some(0x8000));
        assert_eq!(copy_place(start, ROOM, start + ROOM - 16, 16), Some(ROOM - 16));
        assert_eq!(copy_place(start, ROOM, start + ROOM - 16, 17), None, "past the end");
        assert_eq!(copy_place(start, ROOM, start - 1, 16), None);
        assert_eq!(copy_place(start, ROOM, start + ROOM, 16), None);
        assert_eq!(copy_place(start, ROOM, start, 0), None, "a copy of nothing");
        assert_eq!(copy_place(start, ROOM, u64::MAX - 4, 16), None);
    }

    /// A table's view in the buffer of ours is bound as a view in the title's own buffer is:
    /// at the card's address of its first byte, for a raw read that stays inside the view.
    #[test]
    fn a_tables_view_is_bound_at_the_cards_address_of_its_first_byte() {
        let (start, gpu) = (0x1eb_69ef_0000u64, 0x7_0000_0000u64);
        let end = start + ROOM;
        let place = Buffer { start, p4: end, p5: end, end, gpu };
        for t in &TABLES {
            let (at, bytes) = (start + u64::from(t.at), t.bytes() as u32);
            assert_eq!(decide(Some(&place), at, bytes, bytes, true), Place::Card(gpu + u64::from(t.at)));
            assert!((gpu + u64::from(t.at)).is_multiple_of(256));
            // Read at computed offsets (the bound is the view's length): the same.
            assert_eq!(decide(Some(&place), at, bytes, 0, true), Place::Card(gpu + u64::from(t.at)));
            // Through a constant buffer view, or read past the view: a copy, as before.
            assert!(matches!(decide(Some(&place), at, bytes, bytes, false), Place::Copy(_)));
            assert!(matches!(decide(Some(&place), at, bytes, bytes + 16, true), Place::Copy(_)));
        }
    }

    #[test]
    fn the_line_says_what_is_bound_and_what_is_left() {
        let mut c = vec![0.0; COUNTS];
        c[BOUND_SLOT] = 430.0;
        c[BOUND_ROOT] = 12.5;
        c[BOUND_BYTES] = 430.0 * 32304.0;
        c[CARD_OWN] = 2.0;
        c[CARD_BYTES] = 35728.0;
        let text = line_text(&c, 2);
        assert!(text.starts_with("constants table per frame (VICTORY_CONSTANTS_TABLE, 2 of 2 tables over card memory of ours): 442.5 views bound in it (12.5 root views, 430.0 slots of the table of views; 13565 KB named, none copied, no fill)"), "{text}");
        assert!(text.contains("0.0 views refused and copied out of card memory by the processor []"), "{text}");
        assert!(text.contains("2.00 on the card at their place (2.00 out of the title's buffer on the card, 0.00 through upload memory; 34.9 KB), 0.00 left to the processor at submission (0.0 KB)"), "{text}");
        c[REFUSED + crate::constplace::Why::Past as usize] = 3.0;
        c[LEFT] = 1.0;
        c[LEFT_BYTES] = 3424.0;
        let text = line_text(&c, 1);
        assert!(text.contains("1 of 2 tables"), "{text}");
        assert!(text.contains("3.0 views refused and copied out of card memory by the processor [read past the title's view 3.0]"), "{text}");
        assert!(text.contains("1.00 left to the processor at submission (3.3 KB)"), "{text}");
    }

    /// Without the switch nothing is looked at: no buffer is made and no address is in it.
    #[test]
    fn without_the_switch_nothing_is_brought_or_bound() {
        if std::env::var_os("VICTORY_CONSTANTS_TABLE").is_some() {
            return;
        }
        assert!(!wanted());
        let kept = [0usize; 15];
        making(&kept, 0);
        assert!(HELD.get().is_none());
        assert_eq!(bind(0x9_9571_aa00, 0x7e30, 0x7e30, true), None);
        assert!(slot(0x9_9571_aa00, 0x7e30, 0x7e30, true).is_none());
        assert_eq!(COUNTED.iter().map(|c| c.load(Relaxed)).sum::<u64>(), 0);
    }
}
