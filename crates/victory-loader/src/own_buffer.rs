//! The title's 174 MB graphics buffer owned by the layer
//! (`victory_gpu::ownbuf`, `VICTORY_OWN_BUFFER=1`): the places of the
//! title's code that say when bytes of it are for the card, and the globals
//! that say where it and its parts lie.
//!
//! Read in the title's image (game_scarlett_master.exe 1.0.2.1, image
//! offsets; `tools/title/dis.py`, `riprefs.py`; notes
//! `re_notes/writers-buffer.md`, `re_notes/ownbuffer.md`):
//!
//! - title+0x24749d0 and title+0x1f75eb0 give a submitted list's frame blocks
//!   back to the pool (ecx the queue, rdx the list's blocks still held, next
//!   at +0x30, r8 its retired blocks, next at +0x38, r9 the submission's
//!   fence), under the pool's lock, before the title's submission of that
//!   list reaches the layer. +0x24749d0 puts the fence on every retired
//!   block; +0x1f75eb0 only on those whose +0x54 bit 0 is set and frees the
//!   others at once (read).
//! - title+0x4e4b670(address rcx, size rdx) is a `clwb` loop over the range,
//!   a leaf of two arguments; the title calls it for the bottom ends of
//!   arenas 1-3 and its slab tail once a frame (from title+0x2678250, a job
//!   queued by title+0x624cb0) and for the top-end users of the arenas right
//!   after they write (read).
//! - title+0x1e86440 makes the buffer: the pool at [title+0x75df140] (also
//!   [title+0x75df138]), then the fourth placeholder at [title+0x75df148] and
//!   the fifth at [title+0x75df150]; the shutdown routine title+0x2473090
//!   reads their sizes at [title+0x75df168], [title+0x75df170],
//!   [title+0x75df178] (read; the sizes come from settings at run time).
//! - title+0x26784b0 moves each arena to its next slice: slice bases at
//!   title+0x77ae1d0 (three qwords an arena), slice bytes at title+0x77ae260
//!   (a dword an arena), slice counts at title+0x77ae280, the current base at
//!   title+0x77ae310, bottom and top packed at title+0x77ae340 (read);
//!   title+0x2678250 names the slab tail at [title+0x77ae390] of
//!   [title+0x77ae398] bytes.
//! - title+0xcc0f80 sets the slabs up: 24 objects of 0x30 bytes (+0x10 the
//!   elements' base, +0x20 an element's bytes, +0x24 how many), their count
//!   at title+0x8f23604 and their pointers from title+0x8f23608, out of the
//!   slab tail; and one more at [title+0x8f237c8] (+0xcc1385), whose memory
//!   lies in the fourth placeholder (measured, run `ownbuf-check2`: the card
//!   reads it, nothing writes it back).
//! - title+0xcc8170 (the arenas' set-up) gives a range of the fourth
//!   placeholder, behind arenas 4 and 5, to a heap of 16-byte units with a
//!   bitmap: at title+0xcc884e it stores the range's bytes at
//!   [title+0x77ae388] and its base at [title+0x77ae380] and calls
//!   title+0x5acf0e0, which calls title+0x5acf100(base rcx, bytes rdx):
//!   that stores them at [title+0x760e158] and [title+0x760e160] (read, with
//!   the decompiled C of the heap's users: title+0xf9f00 takes units,
//!   title+0x4fb0330 frees them, title+0x4f966a0 gives each material a block
//!   for each of its constant buffers and one of the descriptor slot numbers
//!   of its textures, title+0x4f96890, title+0x4f669b0 and title+0x249a790
//!   store into them when a parameter or a texture is set). The bitmap is
//!   the object at title+0x760e170 (a pointer to dwords, their count at +8,
//!   the units at +0xc: read in title+0x1d2c900, which sets every unit's bit
//!   at the set-up); a unit's bit is set while it is free: title+0x4fb0330
//!   frees with `lock or [bitmap + (unit >> 5) * 4], 1 << unit` (read), the
//!   unit being `(address - [title+0x760e158]) >> 4`. The memory is
//!   write-combined: the title writes nothing back, so no code of its tells
//!   of these stores (measured, run `ownbuf-check4-fills`: 10-42 KB a frame
//!   written there by title+0x4f66a2d and the C runtime's copy).
//!
//! The patches are entry hooks in the form of `crate::buffer_hook`: whole
//! instructions that read no address of their own go to a stub that keeps
//! every general register, tells the layer (the kept registers, the stack
//! pointer as it was: its first word is the return address), puts them back,
//! runs the instructions and jumps back. Every site's bytes are compared
//! before anything is written; a site that differs is left alone and said
//! so. The globals are only read, after the instructions that name them
//! were found as expected.

pub use crate::descriptor_sites::Hooked;
pub use crate::buffer_hook::Entry;

/// The give-back of a submitted list's blocks: `push r14` / `push rsi` /
/// `push rdi` / `push rbp` (taken) / `push rbx` / `sub rsp, 0x20`.
pub const GIVE_BACK: Entry =
    Entry { at: 0x24749d0, bytes: &[0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x20], taken: 5, what: "the give-back of a list's frame blocks", even: false };

/// The other give-back: `push r15` / `push r14` / `push rsi` (taken) /
/// `push rdi` / `push rbx` / `sub rsp, 0x20`.
pub const GIVE_BACK_2: Entry = Entry {
    at: 0x1f75eb0,
    bytes: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20],
    taken: 5,
    what: "the other give-back of a list's frame blocks",
    even: false,
};

/// The write-back: `lea rax, [rdx+rcx-1]` (taken) / `and rcx, -0x40` /
/// `nop` / `clwb [rcx]`.
pub const WRITE_BACK: Entry = Entry {
    at: 0x4e4b670,
    bytes: &[0x48, 0x8d, 0x44, 0x0a, 0xff, 0x48, 0x83, 0xe1, 0xc0, 0x0f, 0x1f, 0x80, 0x00, 0x00, 0x00, 0x00, 0x66, 0x0f, 0xae, 0x31],
    taken: 5,
    what: "the write-back of a range for the card (clwb)",
    even: false,
};

/// The material heap's four writers (each takes the material in `rcx`; read:
/// `mov rax, [rcx+0x30]` and `mov rax, [rcx]` in each): the pushes they begin
/// with go to the stub.
///
/// title+0x4f966a0 gives a material its blocks: `push r15` / `push r14` /
/// `push r13` (taken) / `push r12` / `push rsi` / `push rdi` / `push rbp` /
/// `push rbx` / `sub rsp, 0x38`.
pub const HEAP_MAKE: Entry = Entry {
    at: 0x4f966a0,
    bytes: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x38],
    taken: 6,
    what: "a material gets its blocks in the heap",
    even: false,
};

/// title+0x4f96890 sets a material's parameter: `push r15` / `push r14` /
/// `push r13` (taken) / `push r12` / `push rsi` / `push rdi` / `push rbx` /
/// `sub rsp, 0x40`.
pub const HEAP_SET: Entry = Entry {
    at: 0x4f96890,
    bytes: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x40],
    taken: 6,
    what: "a material's parameter is set",
    even: false,
};

/// title+0x4f669b0 sets a material's texture: `push r15` / `push r14` /
/// `push r12` (taken) / `push rsi` / `push rdi` / `push rbx` / `sub rsp,
/// 0x48`.
pub const HEAP_TEXTURE: Entry = Entry {
    at: 0x4f669b0,
    bytes: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x48],
    taken: 6,
    what: "a material's texture is set",
    even: false,
};

/// title+0x249a790 builds a material's slot numbers anew: `push rbp` / `push
/// r15` / `push r14` (taken) / `push r13` / `push r12` / `push rsi` / `push
/// rdi` / `push rbx` / `sub rsp, 0x68`.
pub const HEAP_SLOTS: Entry = Entry {
    at: 0x249a790,
    bytes: &[0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x68],
    taken: 5,
    what: "a material's slot numbers are built anew",
    even: false,
};

pub const HEAP_WRITERS: [Entry; 4] = [HEAP_MAKE, HEAP_SET, HEAP_TEXTURE, HEAP_SLOTS];

/// The routine that makes the buffer (title+0x1e86440; its five sizes in
/// `rcx`, `rdx`, `r8`, `r9` and the fifth argument's place on the stack,
/// read: it adds them and asks `XMemVirtualAlloc` for the sum with kind
/// 0x42000 and flags 7 at title+0x1e8649a): `push rbp` / `push r15` / `push
/// r14` (taken) / `push r13` / `push r12` / `push rsi` / `push rdi` / `push
/// rbx` / `sub rsp, 0x98`. Bytes read in the image of build 1.0.2.1.
///
/// For `VICTORY_OWN_BUFFER_REDIRECT`: the layer learns the sizes before the
/// reservation is asked for, and nothing else of the title is patched for it.
pub const MAKE: Entry = Entry {
    at: 0x1e86440,
    bytes: &[0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x81, 0xec, 0x98, 0x00, 0x00, 0x00],
    taken: 5,
    what: "the graphics buffer's making",
    even: false,
};

/// The routines of the title's that read allocator bookkeeping lying in the
/// buffer back on the processor (which routines: `re_notes/gfxalloc.md` of
/// `fast/gfxalloc`, read there in the decompiled C; the bytes here read in
/// the image of build 1.0.2.1), for counts of their calls when the buffer is
/// a mapping of card memory (`VICTORY_OWN_BUFFER_ALLOC_COUNT`):
///
/// - title+0x4f3f960, a slab's pop (reads a free element's first dword):
///   `push r15` / `push r14` / `push r12` (taken) / `push rsi` / `push rdi` /
///   `push rbx` / `sub rsp, 0x28`;
/// - title+0x4f3fad0, the second slab's pop: `push r14` / `push rsi` / `push
///   rdi` / `push rbx` (taken) / `sub rsp, 0x28`;
/// - title+0x4e9b480 and title+0x50b8970, the takes of a pool block (walk
///   the block's old nodes, 0x18 bytes each): `push r15` / `push r14` /
///   `push rsi` (taken) / `push rdi` / `push rbx` / `sub rsp, 0x20`;
/// - title+0x1377e0, a fixed-size pool's take (the pool object in `rcx`,
///   its elements' base at `[rcx+0x10]`; reads the free head's first qword):
///   `cmp qword ptr [rcx+0x20], 0` (taken) / `jne +1` / `int3`. A leaf with
///   no frame; the compare runs in the stub after the hook, so the jump that
///   follows sees its flags.
pub const ALLOC_READERS: [Entry; 5] = [
    Entry { at: 0x4f3f960, bytes: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x28], taken: 6, what: "a slab's pop", even: false },
    Entry { at: 0x4f3fad0, bytes: &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x28], taken: 5, what: "the second slab's pop", even: false },
    Entry { at: 0x4e9b480, bytes: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20], taken: 5, what: "a pool block's take", even: false },
    Entry { at: 0x50b8970, bytes: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20], taken: 5, what: "the other take of a pool block", even: false },
    Entry { at: 0x1377e0, bytes: &[0x48, 0x83, 0x79, 0x20, 0x00, 0x75, 0x01, 0xcc], taken: 5, what: "a fixed-size pool's take", even: false },
];

/// Where a taken pool block's base is known, in the two takes of a pool block
/// (title+0x4e9b480 and title+0x50b8970; read in the image of build 1.0.2.1,
/// file bytes compared; the routine that picks the block, title+0x5c280, has
/// these two callers and no other): behind `mov rax, [rdi + 0x10]` (the
/// block's base) / `mov r15d, [the block size, title+0x75df1cc]`
/// ([`BLOCK_TAKEN_AHEAD`]) the place `mov [r14], rax` / `test rbx, rbx`
/// (taken: six bytes that name no address), with `je +0x22` behind it, which
/// sees the flags of the `test` the stub runs last. The stack is even there
/// (the return address, five pushes, `sub rsp, 0x20`); no jump of either
/// routine lands in the six bytes; both called title+0x5c280 before, so no
/// caller keeps anything in a register a call may change. The hook finds the
/// base in `rax` and the block size in `r15` among the kept registers.
pub const BLOCK_TAKEN: [Entry; 2] = [
    Entry { at: 0x4e9b4d2, bytes: &[0x49, 0x89, 0x06, 0x48, 0x85, 0xdb, 0x74, 0x22], taken: 6, what: "a pool block taken: its base", even: true },
    Entry { at: 0x50b89bf, bytes: &[0x49, 0x89, 0x06, 0x48, 0x85, 0xdb, 0x74, 0x22], taken: 6, what: "a pool block taken the other way: its base", even: true },
];

/// The two instructions ahead of each place of [`BLOCK_TAKEN`], which load
/// what the hook reads: compared before either place is patched.
pub const BLOCK_TAKEN_AHEAD: [Site; 2] = [
    Site { at: 0x4e9b4c7, bytes: &[0x48, 0x8b, 0x47, 0x10, 0x44, 0x8b, 0x3d, 0xfa, 0x3c, 0x74, 0x02], what: "a pool block's take: its base and the block size loaded" },
    Site { at: 0x50b89b4, bytes: &[0x48, 0x8b, 0x47, 0x10, 0x44, 0x8b, 0x3d, 0x0d, 0x68, 0x52, 0x02], what: "the other take of a pool block: its base and the block size loaded" },
];

/// The global both name: the pool's block size (32 bits).
pub const BLOCK_SIZE: usize = 0x75df1cc;

/// The routine that queues nothing but is queued once a frame: the bulk
/// write-back (its return addresses tell a bulk telling from another).
pub const BULK: std::ops::Range<usize> = 0x2678250..0x26782a9;

/// Bytes of the title's that name globals: where they are, the bytes.
#[derive(Debug, Clone, Copy)]
pub struct Site {
    pub at: usize,
    pub bytes: &'static [u8],
    pub what: &'static str,
}

/// In the shutdown routine (title+0x2473090): `mov rsi, [the fifth's ..]` /
/// `test` / `je` / `mov r14, [P5 size]` / `mov rbx, [..]` / `mov rdi, [pool
/// size]` / `mov r15, [P4 size]` / `mov rcx, [P5 base]` / `xor` / four
/// shifts / `mov rdx, r14` / `call` / `mov rcx, [P4 base]` / `mov rdx, r15`
/// / `xor` / `call` / `mov rcx, [pool base]`.
pub const EXTENT: Site = Site {
    at: 0x24730a0,
    bytes: &[
        0x48, 0x8b, 0x35, 0xd9, 0xc0, 0x16, 0x05, 0x48, 0x85, 0xf6, 0x0f, 0x84, 0x90, 0x00, 0x00, 0x00, 0x4c, 0x8b, 0x35, 0xc1, 0xc0, 0x16, 0x05, 0x48, 0x8b, 0x1d,
        0xd2, 0xc0, 0x16, 0x05, 0x48, 0x8b, 0x3d, 0xa3, 0xc0, 0x16, 0x05, 0x4c, 0x8b, 0x3d, 0xa4, 0xc0, 0x16, 0x05, 0x48, 0x8b, 0x0d, 0x7d, 0xc0, 0x16, 0x05, 0x45,
        0x31, 0xc0, 0x49, 0xc1, 0xee, 0x10, 0x48, 0xc1, 0xeb, 0x10, 0x48, 0xc1, 0xef, 0x10, 0x49, 0xc1, 0xef, 0x10, 0x4c, 0x89, 0xf2, 0xe8, 0xf2, 0xcb, 0xac, 0x03,
        0x48, 0x8b, 0x0d, 0x53, 0xc0, 0x16, 0x05, 0x4c, 0x89, 0xfa, 0x45, 0x31, 0xc0, 0xe8, 0xe0, 0xcb, 0xac, 0x03, 0x48, 0x8b, 0x0d, 0x39, 0xc0, 0x16, 0x05,
    ],
    what: "the buffer's parts named at its shutdown",
};

/// The bulk write-back (title+0x2678250), whole: the bottom of arena 1 and
/// its base, of arenas 2 and 3, the slab tail's bytes and base, each written
/// back by a call of title+0x4e4b670.
pub const BULK_SITE: Site = Site {
    at: 0x2678250,
    bytes: &[
        0x48, 0x83, 0xec, 0x28, 0x8b, 0x15, 0xee, 0x60, 0x13, 0x05, 0x48, 0x8b, 0x0d, 0xb7, 0x60, 0x13, 0x05, 0xe8, 0x0a, 0x34, 0x7d, 0x02, 0x8b, 0x15, 0xe4, 0x60,
        0x13, 0x05, 0x48, 0x8b, 0x0d, 0xad, 0x60, 0x13, 0x05, 0xe8, 0xf8, 0x33, 0x7d, 0x02, 0x8b, 0x15, 0xda, 0x60, 0x13, 0x05, 0x48, 0x8b, 0x0d, 0xa3, 0x60, 0x13,
        0x05, 0xe8, 0xe6, 0x33, 0x7d, 0x02, 0x48, 0x8b, 0x15, 0x07, 0x61, 0x13, 0x05, 0x48, 0x8b, 0x0d, 0xf8, 0x60, 0x13, 0x05, 0xe8, 0xd3, 0x33, 0x7d, 0x02, 0xe8,
        0xfe, 0x33, 0xdd, 0xfd, 0xb0, 0x01, 0x48, 0x83, 0xc4, 0x28, 0xc3,
    ],
    what: "the bulk write-back",
};

/// The arenas' move to their next slice (title+0x26784b0), its first 160
/// bytes: the slice index, the slice bases, the counts, the current base,
/// then (arenas 1-3) the sizes and the packed bottom and top.
pub const RESET: Site = Site {
    at: 0x26784b0,
    bytes: &[
        0x0f, 0xb6, 0x05, 0x4d, 0x5e, 0x13, 0x05, 0x31, 0xd2, 0x48, 0x8d, 0x0d, 0x10, 0x5d, 0x13, 0x05, 0xff, 0xc0, 0xf7, 0x35, 0xb8, 0x5d, 0x13, 0x05, 0x88, 0x15,
        0x36, 0x5e, 0x13, 0x05, 0x81, 0xe2, 0xff, 0x00, 0x00, 0x00, 0x48, 0x8b, 0x04, 0xd1, 0x31, 0xd2, 0x48, 0x89, 0x05, 0x2f, 0x5e, 0x13, 0x05, 0x0f, 0xb6, 0x05,
        0x1d, 0x5e, 0x13, 0x05, 0xff, 0xc0, 0xf7, 0x35, 0x94, 0x5d, 0x13, 0x05, 0x88, 0x15, 0x0f, 0x5e, 0x13, 0x05, 0x81, 0xe2, 0xff, 0x00, 0x00, 0x00, 0x48, 0x8b,
        0x44, 0xd1, 0x18, 0x31, 0xd2, 0x48, 0x89, 0x05, 0x0e, 0x5e, 0x13, 0x05, 0x0f, 0xb6, 0x05, 0xf5, 0x5d, 0x13, 0x05, 0xff, 0xc0, 0xf7, 0x35, 0x6f, 0x5d, 0x13,
        0x05, 0xc4, 0xe2, 0x7d, 0x35, 0x05, 0x3e, 0x5d, 0x13, 0x05, 0x88, 0x15, 0xde, 0x5d, 0x13, 0x05, 0x81, 0xe2, 0xff, 0x00, 0x00, 0x00, 0x48, 0x8b, 0x44, 0xd1,
        0x30, 0x31, 0xd2, 0x48, 0x89, 0x05, 0xe4, 0x5d, 0x13, 0x05, 0x0f, 0xb6, 0x05, 0xc4, 0x5d, 0x13, 0x05, 0xc5, 0xfd, 0x73, 0xf0, 0x20, 0xc5, 0xfd, 0x7f, 0x05,
        0xf0, 0x5d, 0x13, 0x05,
    ],
    what: "the arenas' move to their next slice",
};

/// In the slabs' set-up (title+0xcc0f80): `mov eax, [count]` / `inc r14d` /
/// `lea rdx, [the table - 8]` / `imul r14d, ebp` / `lea ecx, [rax+1]` /
/// `add rsi, r14` / `mov [count], ecx`.
pub const SLABS: Site = Site {
    at: 0xcc108a,
    bytes: &[
        0x8b, 0x05, 0x74, 0x25, 0x26, 0x08, 0x41, 0xff, 0xc6, 0x48, 0x8d, 0x15, 0x66, 0x25, 0x26, 0x08, 0x44, 0x0f, 0xaf, 0xf5, 0x8d, 0x48, 0x01, 0x4c, 0x01, 0xf6,
        0x89, 0x0d, 0x5a, 0x25, 0x26, 0x08,
    ],
    what: "the slabs' table",
};

/// `mov [the second slab], rsi` (title+0xcc1385).
pub const SLAB_2: Site = Site { at: 0xcc1385, bytes: &[0x48, 0x89, 0x35, 0x3c, 0x24, 0x26, 0x08], what: "the second slab" };

/// The material heap's set-up (title+0x5acf100), its first 32 bytes: `push
/// rsi` / `push rdi` / `sub rsp, 0x28` / `lea rsi, [the bitmap]` / `mov
/// [base], rcx` / `mov edi, 3` / `mov [bytes], rdx`.
pub const HEAP: Site = Site {
    at: 0x5acf100,
    bytes: &[
        0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x48, 0x8d, 0x35, 0x63, 0xf0, 0xb3, 0x01, 0x48, 0x89, 0x0d, 0x44, 0xf0, 0xb3, 0x01, 0xbf, 0x03, 0x00, 0x00, 0x00, 0x48,
        0x89, 0x15, 0x40, 0xf0, 0xb3, 0x01,
    ],
    what: "the material heap's set-up",
};

/// Its caller (title+0x5acf0e0): `sub rsp, 0x28` / `call title+0x5acf100`.
pub const HEAP_CALL: Site = Site { at: 0x5acf0e0, bytes: &[0x48, 0x83, 0xec, 0x28, 0xe8, 0x17, 0x00, 0x00, 0x00], what: "the material heap's set-up, its caller" };

/// In the arenas' set-up (title+0xcc8170): `lea rcx, [r15+rbp]` / `mov [the
/// range's bytes], rdx` / `mov [the range's base], rcx` / `vzeroupper` /
/// `call title+0x5acf0e0`.
pub const HEAP_RANGE: Site = Site {
    at: 0xcc884e,
    bytes: &[
        0x49, 0x8d, 0x0c, 0x2f, 0x48, 0x89, 0x15, 0x2f, 0x5b, 0xae, 0x06, 0x48, 0x89, 0x0d, 0x20, 0x5b, 0xae, 0x06, 0xc5, 0xf8, 0x77, 0xe8, 0x78, 0x68, 0xe0, 0x04,
    ],
    what: "the material heap's range in the fourth placeholder",
};

/// In the heap's free (title+0x4fb0330), from title+0x4fb0348: `sub ecx,
/// [base]` / `movsxd rax, ecx` / `mov ecx, 1` / `shr rax, 4` / `add r8d, eax`
/// / `nop` / `mov r9, [the bitmap's dwords]` / `mov r10d, eax` / `shlx edx,
/// ecx, eax` / `inc eax` / `shr r10d, 5` / `lock or [r9+r10*4], edx` / `cmp
/// eax, r8d` / `jl` / `ret`: a freed unit's bit is set.
pub const HEAP_FREE: Site = Site {
    at: 0x4fb0348,
    bytes: &[
        0x2b, 0x0d, 0x0a, 0xde, 0x65, 0x02, 0x48, 0x63, 0xc1, 0xb9, 0x01, 0x00, 0x00, 0x00, 0x48, 0xc1, 0xe8, 0x04, 0x41, 0x01, 0xc0, 0x0f, 0x1f, 0x00, 0x4c, 0x8b,
        0x0d, 0x09, 0xde, 0x65, 0x02, 0x41, 0x89, 0xc2, 0xc4, 0xe2, 0x79, 0xf7, 0xd1, 0xff, 0xc0, 0x41, 0xc1, 0xea, 0x05, 0xf0, 0x43, 0x09, 0x14, 0x91, 0x44, 0x39,
        0xc0, 0x7c, 0xe1, 0xc3,
    ],
    what: "the material heap's free",
};

pub const SITES: [Site; 9] = [EXTENT, BULK_SITE, RESET, SLABS, SLAB_2, HEAP, HEAP_CALL, HEAP_RANGE, HEAP_FREE];

/// Where the facts lie, as image offsets (each a qword unless said).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Globals {
    pub pool_base: usize,
    pub pool_size: usize,
    pub p4_base: usize,
    pub p4_size: usize,
    pub p5_base: usize,
    pub p5_size: usize,
    /// Arena slice bases: three qwords for each of the six arenas.
    pub slices: usize,
    /// Slice bytes, slice counts: a dword for each arena.
    pub slice_bytes: usize,
    pub slice_counts: usize,
    /// The current slice's base, a qword for each arena.
    pub current: usize,
    /// Bottom (low dword) and top (high dword), from the current base, a
    /// qword for each arena.
    pub packed: usize,
    /// The slab tail: its base and its bytes.
    pub tail: usize,
    pub tail_bytes: usize,
    /// The slabs: their count (a dword), the table of pointers to them, the
    /// pointer to the second slab.
    pub slab_count: usize,
    pub slab_table: usize,
    pub slab_2: usize,
    /// The material heap: its base and its bytes as the heap keeps them, and
    /// as the arenas' set-up keeps them (the same two values).
    pub heap_base: usize,
    pub heap_bytes: usize,
    pub heap_range: usize,
    pub heap_range_bytes: usize,
    /// The heap's bitmap object: a pointer to its dwords, their count (a
    /// dword at +8), the units (a dword at +0xc). A set bit is a free unit.
    pub heap_bitmap: usize,
}

/// What the instructions of [`SITES`] name (the test works each out from the
/// bytes).
pub const GLOBALS: Globals = Globals {
    pool_base: 0x75df140,
    pool_size: 0x75df168,
    p4_base: 0x75df148,
    p4_size: 0x75df170,
    p5_base: 0x75df150,
    p5_size: 0x75df178,
    slices: 0x77ae1d0,
    slice_bytes: 0x77ae260,
    slice_counts: 0x77ae280,
    current: 0x77ae310,
    packed: 0x77ae340,
    tail: 0x77ae390,
    tail_bytes: 0x77ae398,
    slab_count: 0x8f23604,
    slab_table: 0x8f23608,
    slab_2: 0x8f237c8,
    heap_base: 0x760e158,
    heap_bytes: 0x760e160,
    heap_range: 0x77ae380,
    heap_range_bytes: 0x77ae388,
    heap_bitmap: 0x760e170,
};

/// The globals' image offsets in the image of `size` bytes at `base`, if
/// every site holds the bytes expected; else what differs.
///
/// # Safety
/// `base` is the mapped image.
pub unsafe fn find(base: usize, size: usize) -> Result<Globals, &'static str> {
    for site in &SITES {
        if site.at.checked_add(site.bytes.len()).is_none_or(|end| end > size) {
            return Err(site.what);
        }
        // SAFETY: inside the mapped image (checked above).
        let there = unsafe { std::slice::from_raw_parts((base + site.at) as *const u8, site.bytes.len()) };
        if there != site.bytes {
            return Err(site.what);
        }
    }
    let g = GLOBALS;
    let last = [g.pool_base, g.pool_size, g.p4_base, g.p4_size, g.p5_base, g.p5_size, g.slices + 6 * 0x18, g.slice_bytes + 0x18, g.slice_counts + 0x18, g.current + 0x30, g.packed + 0x30, g.tail, g.tail_bytes, g.slab_count, g.slab_table + 64 * 8, g.slab_2, g.heap_base, g.heap_bytes, g.heap_range, g.heap_range_bytes, g.heap_bitmap + 8];
    if last.iter().any(|&at| at.checked_add(8).is_none_or(|end| end > size)) {
        return Err("a global past the image's end");
    }
    Ok(g)
}

/// Makes the place `entry` of the image of `size` bytes at `base` tell
/// `hook` (`extern "system" fn(*const [usize; 15], usize)`, the kept
/// registers in `crate::buffer_hook::KEPT`'s order and the stack pointer at
/// the place), if its bytes are the ones expected.
///
/// # Safety
/// `base` is the mapped image, nothing of which runs yet; `hook` stays
/// loaded.
pub unsafe fn apply(base: usize, size: usize, hook: usize, entry: &Entry) -> Hooked {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let done = (|| {
        if entry.at.checked_add(entry.bytes.len()).is_none_or(|end| end > size) || entry.taken < 5 || entry.taken > entry.bytes.len() {
            return Hooked::Failed("outside the image");
        }
        let at = base + entry.at;
        // SAFETY: inside the mapped image (checked above).
        let there = unsafe { std::slice::from_raw_parts(at as *const u8, entry.bytes.len()) };
        if there != entry.bytes {
            return Hooked::Differs;
        }
        let Some(to) = crate::console_insn::near(at) else {
            return Hooked::Failed("no room for code near the title's");
        };
        let (Some(body), Some(jump)) = (crate::buffer_hook::stub(to, hook, &entry.bytes[..entry.taken], at + entry.taken, entry.even), crate::console_insn::jump(at, to)) else {
            return Hooked::Failed("out of reach");
        };
        let mut old = 0;
        // SAFETY: our own code memory, which nothing runs yet; then the
        // place's first bytes, whose page is made writable for them and put
        // back, and which nothing runs either.
        unsafe {
            std::ptr::copy_nonoverlapping(body.as_ptr(), to as *mut u8, body.len());
            if VirtualProtect(at as *const _, entry.taken, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
                return Hooked::Failed("Windows would not make it writable");
            }
            std::ptr::copy_nonoverlapping(jump.as_ptr(), at as *mut u8, 5);
            std::ptr::write_bytes((at + 5) as *mut u8, 0x90, entry.taken - 5);
            VirtualProtect(at as *const _, entry.taken, old, &mut old);
            FlushInstructionCache(GetCurrentProcess(), at as *const _, entry.taken);
        }
        Hooked::Done
    })();
    let offset = format_args!("{:#x}", entry.at);
    match done {
        Hooked::Done => tracing::info!(site = %offset, what = entry.what, "own buffer: the title's code at title+site tells the layer (VICTORY_OWN_BUFFER)"),
        Hooked::Differs => tracing::warn!(site = %offset, what = entry.what, "own buffer: not patched, the title's bytes there are not the ones expected (another build?)"),
        Hooked::Failed(why) => tracing::warn!(site = %offset, what = entry.what, why, "own buffer: not patched"),
    }
    done
}

/// Makes both places of [`BLOCK_TAKEN`] tell `hook` (as [`apply`]), or
/// neither: every byte of both places and of what stands ahead of them is
/// compared first; if the second cannot be patched after the first was, the
/// first gets its bytes back.
///
/// # Safety
/// As [`apply`].
pub unsafe fn apply_block_taken(base: usize, size: usize, hook: usize) -> bool {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let holds = |at: usize, bytes: &[u8]| {
        at.checked_add(bytes.len()).is_some_and(|end| end <= size)
            // SAFETY: inside the mapped image (checked just before).
            && unsafe { std::slice::from_raw_parts((base + at) as *const u8, bytes.len()) } == bytes
    };
    for (entry, ahead) in BLOCK_TAKEN.iter().zip(&BLOCK_TAKEN_AHEAD) {
        if !holds(ahead.at, ahead.bytes) || !holds(entry.at, entry.bytes) {
            let site = format_args!("{:#x}", entry.at);
            tracing::warn!(site = %site, what = entry.what, "own buffer: the pool blocks' takes are not patched, the title's bytes there are not the ones expected (another build?)");
            return false;
        }
    }
    // SAFETY: the caller's.
    if unsafe { apply(base, size, hook, &BLOCK_TAKEN[0]) } != Hooked::Done {
        return false;
    }
    // SAFETY: the caller's.
    if unsafe { apply(base, size, hook, &BLOCK_TAKEN[1]) } == Hooked::Done {
        return true;
    }
    let first = &BLOCK_TAKEN[0];
    let (at, mut old) = (base + first.at, 0);
    // SAFETY: the first place's bytes, which nothing runs yet, put back as
    // they were compared above.
    unsafe {
        if VirtualProtect(at as *const _, first.taken, PAGE_EXECUTE_READWRITE, &mut old) != 0 {
            std::ptr::copy_nonoverlapping(first.bytes.as_ptr(), at as *mut u8, first.taken);
            VirtualProtect(at as *const _, first.taken, old, &mut old);
            FlushInstructionCache(GetCurrentProcess(), at as *const _, first.taken);
            tracing::warn!("own buffer: the first take of a pool block has its bytes back, the other could not be patched");
        } else {
            tracing::error!("own buffer: the first take of a pool block stays patched alone (Windows would not make it writable again); the other is not");
        }
    }
    false
}

/// The arena door for a bottom allocation, title+0x4e333d0 (`size ecx, kind
/// edx, align r8, arena r9d`; the address comes back in `rax`).
pub const ARENA_DOOR: usize = 0x4e333d0;

/// Where the title keeps the address of an object's array of 0x40-byte
/// records, fresh from an arena: `mov [rsi+0x298], rax` (taken: seven bytes
/// that name no address), right behind the call of [`ARENA_DOOR`] with
/// `count << 6` bytes. Read in the image (`re_notes/ownbuffer.md` section
/// 36): title+0x4f13a50 takes the array from arena 1 at two places (the count
/// from `[rsi+0x364]`, from `[rsi+0x358]`), title+0x792d0 from arena 2; both
/// stored the count at `[rsi+0x228]` just before. The hook finds the arena's
/// address in `rax` and the object in `rsi` among the kept registers, and
/// what it leaves in the kept `rax` is what the title stores and goes on
/// with (`rax` is read again behind the third place only: as the destination
/// of the copy that fills the array). The stack is even at all three (eight
/// pushes and `sub rsp, 0xf8`; eight pushes and `sub rsp, 0x68`, the
/// `sub rsp, 0x20` around the call taken back); no jump of either routine
/// lands on them; each stands behind a call, so no register a call may
/// change holds anything.
pub const RECORDS_MADE: [Entry; 3] = [
    Entry {
        at: 0x4f140af,
        bytes: &[0x48, 0x89, 0x86, 0x98, 0x02, 0x00, 0x00, 0x48, 0xc7, 0x86, 0xa0, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        taken: 7,
        what: "an object's record array taken from arena 1 (its parts counted at +0x364)",
        even: true,
    },
    Entry {
        at: 0x4f14395,
        bytes: &[0x48, 0x89, 0x86, 0x98, 0x02, 0x00, 0x00, 0x40, 0xf6, 0xc5, 0x1c, 0x0f, 0x84, 0xa2, 0x02, 0x00, 0x00],
        taken: 7,
        what: "an object's record array taken from arena 1 (its parts counted at +0x358)",
        even: true,
    },
    Entry {
        at: 0x793c7,
        bytes: &[0x48, 0x89, 0x86, 0x98, 0x02, 0x00, 0x00, 0x48, 0x8b, 0x8f, 0x10, 0x01, 0x00, 0x00],
        taken: 7,
        what: "an object's record array taken from arena 2",
        even: true,
    },
];

/// What stands ahead of each place of [`RECORDS_MADE`], up to it: the count
/// stored at `[rsi+0x228]`, `shl .., 6`, the door's arguments where they are
/// loaded here, the call of the door. Compared before any place is patched.
pub const RECORDS_MADE_AHEAD: [Site; 3] = [
    Site {
        at: 0x4f14098,
        bytes: &[0x8b, 0x8e, 0x64, 0x03, 0x00, 0x00, 0x89, 0x8e, 0x28, 0x02, 0x00, 0x00, 0xc1, 0xe1, 0x06, 0xe8, 0x24, 0xf3, 0xf1, 0xff, 0x4c, 0x89, 0xf9],
        what: "the record array's count and its allocation (arena 1, +0x364)",
    },
    Site {
        at: 0x4f14381,
        bytes: &[0x8b, 0x8e, 0x58, 0x03, 0x00, 0x00, 0x89, 0x8e, 0x28, 0x02, 0x00, 0x00, 0xc1, 0xe1, 0x06, 0xe8, 0x3b, 0xf0, 0xf1, 0xff],
        what: "the record array's count and its allocation (arena 1, +0x358)",
    },
    Site {
        at: 0x7939b,
        bytes: &[
            0x44, 0x89, 0xa6, 0x28, 0x02, 0x00, 0x00, 0x41, 0xc1, 0xe4, 0x06, 0x48, 0x83, 0xec, 0x20, 0x41, 0xb8, 0x01, 0x00, 0x00, 0x00, 0x4c, 0x89, 0xe1, 0xba, 0x04,
            0x00, 0x00, 0x00, 0x41, 0xb9, 0x02, 0x00, 0x00, 0x00, 0xe8, 0x0d, 0xa0, 0xdb, 0x04, 0x48, 0x83, 0xc4, 0x20,
        ],
        what: "the record array's count and its allocation (arena 2)",
    },
];

/// Where the object keeps the array's count (a dword), for the hooks.
pub const RECORDS_COUNT: usize = 0x228;

/// Makes the three places of [`RECORDS_MADE`] tell `hooks` (one each, as
/// [`apply`]), or none: every byte of the places and of what stands ahead of
/// them is compared first; if one cannot be patched after others were, those
/// get their bytes back.
///
/// # Safety
/// As [`apply`].
pub unsafe fn apply_records_made(base: usize, size: usize, hooks: [usize; 3]) -> bool {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let holds = |at: usize, bytes: &[u8]| {
        at.checked_add(bytes.len()).is_some_and(|end| end <= size)
            // SAFETY: inside the mapped image (checked just before).
            && unsafe { std::slice::from_raw_parts((base + at) as *const u8, bytes.len()) } == bytes
    };
    for (entry, ahead) in RECORDS_MADE.iter().zip(&RECORDS_MADE_AHEAD) {
        if !holds(ahead.at, ahead.bytes) || !holds(entry.at, entry.bytes) {
            let site = format_args!("{:#x}", entry.at);
            tracing::warn!(site = %site, what = entry.what, "own buffer: the record arrays' allocations are not patched, the title's bytes there are not the ones expected (another build?)");
            return false;
        }
    }
    for (i, (entry, hook)) in RECORDS_MADE.iter().zip(hooks).enumerate() {
        // SAFETY: the caller's.
        if unsafe { apply(base, size, hook, entry) } == Hooked::Done {
            continue;
        }
        for first in &RECORDS_MADE[..i] {
            let (at, mut old) = (base + first.at, 0);
            // SAFETY: an earlier place's bytes, which nothing runs yet, put
            // back as they were compared above.
            unsafe {
                if VirtualProtect(at as *const _, first.taken, PAGE_EXECUTE_READWRITE, &mut old) != 0 {
                    std::ptr::copy_nonoverlapping(first.bytes.as_ptr(), at as *mut u8, first.taken);
                    VirtualProtect(at as *const _, first.taken, old, &mut old);
                    FlushInstructionCache(GetCurrentProcess(), at as *const _, first.taken);
                    tracing::warn!(site = %format_args!("{:#x}", first.at), "own buffer: a record array's allocation has its bytes back, another could not be patched");
                } else {
                    tracing::error!(site = %format_args!("{:#x}", first.at), "own buffer: a record array's allocation stays patched (Windows would not make it writable again) though another is not");
                }
            }
        }
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};

    /// The record arrays' places: each begins with `mov [rsi+0x298], rax`,
    /// taken whole; what stands ahead ends where the place begins, stores the
    /// count at `[rsi+0x228]` and calls the arena door.
    #[test]
    fn the_record_arrays_places_stand_behind_the_door() {
        for (entry, ahead) in RECORDS_MADE.iter().zip(&RECORDS_MADE_AHEAD) {
            assert_eq!(&entry.bytes[..entry.taken], &[0x48, 0x89, 0x86, 0x98, 0x02, 0x00, 0x00]);
            assert!(entry.even && entry.bytes.len() > entry.taken);
            let call = ahead.bytes.iter().rposition(|&b| b == 0xe8).unwrap();
            assert_eq!(called(ahead, call), ARENA_DOOR, "{}", ahead.what);
            // Behind the call: nothing, `mov rcx, r15`, or `add rsp, 0x20`.
            assert!(matches!(&ahead.bytes[call + 5..], [] | [0x4c, 0x89, 0xf9] | [0x48, 0x83, 0xc4, 0x20]));
            assert_eq!(ahead.at + ahead.bytes.len(), entry.at);
            // `mov [rsi+0x228], ecx` or `mov [rsi+0x228], r12d`.
            let count = (RECORDS_COUNT as u32).to_le_bytes();
            assert!(ahead.bytes.windows(6).any(|w| w[..2] == [0x89, 0x8e] && w[2..] == count) || ahead.bytes.windows(7).any(|w| w[..3] == [0x44, 0x89, 0xa6] && w[3..] == count));
        }
        // The arena each asks for: `mov r9d, 2` only at the third.
        assert!(RECORDS_MADE_AHEAD[2].bytes.windows(6).any(|w| w == [0x41, 0xb9, 0x02, 0x00, 0x00, 0x00]));
    }

    static MOVED: AtomicUsize = AtomicUsize::new(0);
    extern "system" fn moved(kept: *const [usize; 15], _stack: usize) {
        // SAFETY: the stub's kept registers, which it puts back from there.
        let kept = unsafe { &mut *(kept as *mut [usize; 15]) };
        MOVED.store(kept[14], Relaxed);
        kept[14] += 0x1000;
    }

    /// A routine built as the title's third place is (the door called, the
    /// address stored in the object and handed on in `rax`): patched, the
    /// hook's answer is what the object holds and what the routine goes on
    /// with; with other bytes ahead nothing is patched.
    #[test]
    fn a_patched_place_stores_what_the_hook_answers() {
        // SAFETY: (all of the test) code of its own in memory of its own.
        unsafe {
            let size = 0x800_0000usize;
            let image = VirtualAlloc(std::ptr::null(), size, MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(image, 0);
            for at in [0x79000usize, 0x4e33000, 0x4f14000] {
                assert!(!VirtualAlloc((image + at) as *const _, 0x1000, MEM_COMMIT, PAGE_EXECUTE_READWRITE).is_null());
            }
            // The door: mov eax, 0x5000 / ret.
            std::ptr::copy_nonoverlapping([0xb8u8, 0x00, 0x50, 0x00, 0x00, 0xc3].as_ptr(), (image + ARENA_DOOR) as *mut u8, 6);
            let write = |site: &Site| std::ptr::copy_nonoverlapping(site.bytes.as_ptr(), (image + site.at) as *mut u8, site.bytes.len());
            for (entry, ahead) in RECORDS_MADE.iter().zip(&RECORDS_MADE_AHEAD) {
                write(ahead);
                std::ptr::copy_nonoverlapping(entry.bytes.as_ptr(), (image + entry.at) as *mut u8, entry.bytes.len());
            }
            let hook = moved as *const () as usize;
            // Another byte ahead of the second place: none is patched.
            *((image + RECORDS_MADE_AHEAD[1].at) as *mut u8) ^= 1;
            assert!(!apply_records_made(image, size, [hook; 3]));
            assert_eq!(*((image + RECORDS_MADE[0].at) as *const u8), 0x48);
            *((image + RECORDS_MADE_AHEAD[1].at) as *mut u8) ^= 1;
            assert!(apply_records_made(image, size, [hook; 3]));
            assert_eq!(*((image + RECORDS_MADE[0].at) as *const u8), 0xe9);
            // Behind the third place's store: ret (in place of the load that follows in the title).
            *((image + RECORDS_MADE[2].at + 7) as *mut u8) = 0xc3;
            // The third place's code from its `sub rsp, 0x20` on, entered with
            // the object in rsi: a caller that sets rsi and r12 and calls it.
            let mut object = [0u8; 0x2a8];
            // (The stack is even in the place's code, as in the title's: 8 at
            // the caller's entry, two pushes, 0x20, the call's return address.)
            let mut caller: Vec<u8> = vec![0x56, 0x41, 0x54, 0x48, 0x83, 0xec, 0x20]; // push rsi / push r12 / sub rsp, 0x20
            caller.extend([0x48, 0xbe]); // mov rsi, object
            caller.extend((object.as_mut_ptr() as u64).to_le_bytes());
            caller.extend([0x41, 0xbc, 0x03, 0x00, 0x00, 0x00]); // mov r12d, 3
            caller.extend([0xe8, 0, 0, 0, 0]); // call the place's code
            let from = image + 0x79000 + caller.len();
            let rel = ((image + RECORDS_MADE_AHEAD[2].at) as isize - from as isize) as i32;
            let n = caller.len();
            caller[n - 4..].copy_from_slice(&rel.to_le_bytes());
            caller.extend([0x48, 0x83, 0xc4, 0x20, 0x41, 0x5c, 0x5e, 0xc3]); // add rsp, 0x20 / pop r12 / pop rsi / ret
            std::ptr::copy_nonoverlapping(caller.as_ptr(), (image + 0x79000) as *mut u8, caller.len());
            let routine: extern "system" fn() -> usize = std::mem::transmute(image + 0x79000);
            assert_eq!(routine(), 0x6000, "the routine goes on with the hook's answer");
            assert_eq!(MOVED.load(Relaxed), 0x5000, "the hook saw the door's answer");
            assert_eq!(u64::from_le_bytes(object[0x298..0x2a0].try_into().unwrap()), 0x6000, "the object holds the hook's answer");
            assert_eq!(u32::from_le_bytes(object[RECORDS_COUNT..RECORDS_COUNT + 4].try_into().unwrap()), 3, "the count the place stored");
        }
    }

    /// Where an instruction of `site`, `len` bytes from `skip` on, with its
    /// displacement `tail` bytes before its end, points.
    fn named(site: &Site, skip: usize, len: usize, tail: usize) -> usize {
        let end = skip + len;
        let disp = i32::from_le_bytes(site.bytes[end - tail - 4..end - tail].try_into().unwrap());
        (site.at + end).wrapping_add_signed(disp as isize)
    }

    /// Where the `call rel32` at `skip` of `site` goes.
    fn called(site: &Site, skip: usize) -> usize {
        assert_eq!(site.bytes[skip], 0xe8);
        named(site, skip, 5, 0)
    }

    /// The offsets in [`GLOBALS`] are what the checked instructions name.
    #[test]
    fn the_globals_are_the_ones_the_instructions_name() {
        // mov r14, [P5 size] (16..23), mov rdi, [pool size] (30..37), mov r15,
        // [P4 size] (37..44), mov rcx, [P5 base] (44..51), mov rcx, [P4 base]
        // (78..85), mov rcx, [pool base] (96..103).
        assert_eq!(named(&EXTENT, 16, 7, 0), GLOBALS.p5_size);
        assert_eq!(named(&EXTENT, 30, 7, 0), GLOBALS.pool_size);
        assert_eq!(named(&EXTENT, 37, 7, 0), GLOBALS.p4_size);
        assert_eq!(named(&EXTENT, 44, 7, 0), GLOBALS.p5_base);
        assert_eq!(named(&EXTENT, 78, 7, 0), GLOBALS.p4_base);
        assert_eq!(named(&EXTENT, 96, 7, 0), GLOBALS.pool_base);
        // The bulk write-back: mov edx, [arena 1's packed] (4..10), mov rcx,
        // [arena 1's base] (10..17), the same for arenas 2 and 3, then mov
        // rdx, [tail bytes] (58..65), mov rcx, [tail] (65..72); each a call
        // of the write-back.
        assert_eq!(named(&BULK_SITE, 4, 6, 0), GLOBALS.packed + 8);
        assert_eq!(named(&BULK_SITE, 10, 7, 0), GLOBALS.current + 8);
        assert_eq!(named(&BULK_SITE, 22, 6, 0), GLOBALS.packed + 0x10);
        assert_eq!(named(&BULK_SITE, 28, 7, 0), GLOBALS.current + 0x10);
        assert_eq!(named(&BULK_SITE, 40, 6, 0), GLOBALS.packed + 0x18);
        assert_eq!(named(&BULK_SITE, 46, 7, 0), GLOBALS.current + 0x18);
        assert_eq!(named(&BULK_SITE, 58, 7, 0), GLOBALS.tail_bytes);
        assert_eq!(named(&BULK_SITE, 65, 7, 0), GLOBALS.tail);
        for call in [17, 35, 53, 72] {
            assert_eq!(called(&BULK_SITE, call), WRITE_BACK.at);
        }
        assert_eq!(BULK.start, BULK_SITE.at);
        assert_eq!(BULK.end, BULK_SITE.at + BULK_SITE.bytes.len());
        // The reset: lea rcx, [slices] (9..16), div [counts] (18..24),
        // mov [current], rax (42..49), vpmovzxdq ymm0, [sizes] (105..114),
        // vmovdqa [packed], ymm0 (152..160).
        assert_eq!(named(&RESET, 9, 7, 0), GLOBALS.slices);
        assert_eq!(named(&RESET, 18, 6, 0), GLOBALS.slice_counts);
        assert_eq!(named(&RESET, 42, 7, 0), GLOBALS.current);
        assert_eq!(named(&RESET, 105, 9, 0), GLOBALS.slice_bytes);
        assert_eq!(named(&RESET, 152, 8, 0), GLOBALS.packed);
        // The slabs: mov eax, [count] (0..6), lea rdx, [table - 8] (9..16),
        // mov [count], ecx (26..32); mov [second], rsi.
        assert_eq!(named(&SLABS, 0, 6, 0), GLOBALS.slab_count);
        assert_eq!(named(&SLABS, 9, 7, 0) + 8, GLOBALS.slab_table);
        assert_eq!(named(&SLABS, 26, 6, 0), GLOBALS.slab_count);
        assert_eq!(named(&SLAB_2, 0, 7, 0), GLOBALS.slab_2);
        // The material heap: mov [base], rcx (13..20), mov [bytes], rdx
        // (25..32); its caller's call (4..9); in the arenas' set-up mov [the
        // range's bytes], rdx (4..11), mov [the range's base], rcx (11..18),
        // the call of the caller (21..26).
        assert_eq!(named(&HEAP, 13, 7, 0), GLOBALS.heap_base);
        assert_eq!(named(&HEAP, 25, 7, 0), GLOBALS.heap_bytes);
        assert_eq!(called(&HEAP_CALL, 4), HEAP.at);
        assert_eq!(named(&HEAP_RANGE, 4, 7, 0), GLOBALS.heap_range_bytes);
        assert_eq!(named(&HEAP_RANGE, 11, 7, 0), GLOBALS.heap_range);
        assert_eq!(called(&HEAP_RANGE, 21), HEAP_CALL.at);
        // The bitmap: lea rsi, [the bitmap] (6..13) in the set-up; in the
        // free sub ecx, [base] (0..6) and mov r9, [the bitmap's dwords]
        // (24..31), then lock or [r9+r10*4], edx (45..50).
        assert_eq!(named(&HEAP, 6, 7, 0), GLOBALS.heap_bitmap);
        assert_eq!(named(&HEAP_FREE, 0, 6, 0), GLOBALS.heap_base);
        assert_eq!(named(&HEAP_FREE, 24, 7, 0), GLOBALS.heap_bitmap);
        assert_eq!(&HEAP_FREE.bytes[45..50], &[0xf0, 0x43, 0x09, 0x14, 0x91]);
    }

    /// Whole instructions are taken, five bytes or more, none reads an
    /// address of its own.
    #[test]
    fn the_instructions_taken_are_whole_and_stand_anywhere() {
        // push r14 (2) / push rsi / push rdi / push rbp; push rbx follows.
        assert_eq!(&GIVE_BACK.bytes[..GIVE_BACK.taken], &[0x41, 0x56, 0x56, 0x57, 0x55]);
        assert_eq!(GIVE_BACK.bytes[GIVE_BACK.taken], 0x53);
        // push r15 (2) / push r14 (2) / push rsi; push rdi follows.
        assert_eq!(&GIVE_BACK_2.bytes[..GIVE_BACK_2.taken], &[0x41, 0x57, 0x41, 0x56, 0x56]);
        assert_eq!(GIVE_BACK_2.bytes[GIVE_BACK_2.taken], 0x57);
        // lea rax, [rdx+rcx-1] (5: REX.W 8d, SIB, disp8 -1); and rcx, -0x40 follows.
        assert_eq!(&WRITE_BACK.bytes[..WRITE_BACK.taken], &[0x48, 0x8d, 0x44, 0x0a, 0xff]);
        assert_eq!(&WRITE_BACK.bytes[WRITE_BACK.taken..WRITE_BACK.taken + 4], &[0x48, 0x83, 0xe1, 0xc0]);
        // clwb [rcx].
        assert_eq!(&WRITE_BACK.bytes[16..20], &[0x66, 0x0f, 0xae, 0x31]);
        assert!([GIVE_BACK, GIVE_BACK_2, WRITE_BACK].iter().all(|e| !e.even));
        // The heap's writers: pushes only (0x41 0x5x for r8-r15, 0x5x), the
        // next instruction a push too, and no two at one place.
        for e in &HEAP_WRITERS {
            let taken = &e.bytes[..e.taken];
            let mut at = 0;
            while at < taken.len() {
                let rex = taken[at] == 0x41;
                assert!((0x50..=0x57).contains(&taken[at + usize::from(rex)]), "{}: a push", e.what);
                at += 1 + usize::from(rex);
            }
            assert_eq!(at, e.taken, "{}: whole instructions", e.what);
            assert!(e.taken >= 5 && !e.even);
            assert!(matches!(e.bytes[e.taken], 0x41 | 0x50..=0x57), "{}: a push follows", e.what);
        }
        let mut places: Vec<usize> = HEAP_WRITERS.iter().map(|e| e.at).collect();
        places.dedup();
        assert_eq!(places.len(), 4);
        // The making: push rbp / push r15 (2) / push r14 (2); push r13
        // follows, and the frame's `sub rsp, 0x98` after the pushes.
        assert_eq!(&MAKE.bytes[..MAKE.taken], &[0x55, 0x41, 0x57, 0x41, 0x56]);
        assert_eq!(&MAKE.bytes[MAKE.taken..MAKE.taken + 2], &[0x41, 0x55]);
        assert_eq!(&MAKE.bytes[12..], &[0x48, 0x81, 0xec, 0x98, 0x00, 0x00, 0x00]);
        assert!(!MAKE.even);
        // The allocators' readers: the first four take pushes only and a
        // push or the frame's `sub rsp` follows; the fifth takes one compare
        // of five bytes (REX.W 83 /7, [rcx+disp8], imm8) and a short jump
        // follows it.
        for e in &ALLOC_READERS[..4] {
            let taken = &e.bytes[..e.taken];
            let mut at = 0;
            while at < taken.len() {
                let rex = taken[at] == 0x41;
                assert!((0x50..=0x57).contains(&taken[at + usize::from(rex)]), "{}: a push", e.what);
                at += 1 + usize::from(rex);
            }
            assert_eq!(at, e.taken, "{}: whole instructions", e.what);
            assert!(e.taken >= 5 && !e.even);
            assert!(matches!(e.bytes[e.taken], 0x41 | 0x48 | 0x50..=0x57), "{}: a push or the frame follows", e.what);
        }
        let take = &ALLOC_READERS[4];
        assert_eq!(&take.bytes[..take.taken], &[0x48, 0x83, 0x79, 0x20, 0x00]);
        assert_eq!(take.bytes[take.taken], 0x75);
        let mut places: Vec<usize> = ALLOC_READERS.iter().map(|e| e.at).collect();
        places.sort_unstable();
        places.dedup();
        assert_eq!(places.len(), 5);
    }

    /// An image that holds the bytes is found; one byte off, and it is not.
    #[test]
    fn the_sites_are_compared_before_anything_is_believed() {
        let size = 0x8f24000;
        let mut image = vec![0u8; size];
        for site in &SITES {
            image[site.at..site.at + site.bytes.len()].copy_from_slice(site.bytes);
        }
        // SAFETY: the vector stands for the image.
        unsafe {
            assert_eq!(find(image.as_ptr() as usize, size), Ok(GLOBALS));
            assert_eq!(find(image.as_ptr() as usize, 0x1000), Err(EXTENT.what), "past the image's end");
            image[RESET.at + 13] ^= 1;
            assert_eq!(find(image.as_ptr() as usize, size), Err(RESET.what), "another build");
        }
    }

    static SEEN: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];
    extern "system" fn seen(kept: *const [usize; 15], stack: usize) {
        // SAFETY: the stub's kept registers, and the stack at the place.
        let (kept, back) = unsafe { (*kept, *(stack as *const usize)) };
        SEEN[0].fetch_add(1, Relaxed);
        SEEN[1].store(kept[13], Relaxed); // rcx
        SEEN[2].store(kept[12], Relaxed); // rdx
        SEEN[3].store(kept[11], Relaxed); // r8
        SEEN[4].store(kept[10], Relaxed); // r9
        SEEN[5].store(back, Relaxed);
    }

    /// The write-back as the title has it, and a give-back's first bytes
    /// with a body: patched, each tells the layer its arguments and the
    /// return address first, and then does what it did; a wrong image is
    /// left alone.
    #[test]
    fn a_patched_routine_tells_then_does_what_it_did() {
        // SAFETY: (all of the test) code of its own in memory of its own.
        unsafe {
            let image = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(image, 0);
            // The write-back at +0x100 (clwb and all, then ret: it returns rax).
            let mut code = WRITE_BACK.bytes.to_vec();
            code.extend([0x48, 0x83, 0xc1, 0x40, 0x48, 0x39, 0xc1, 0x76, 0xf3, 0xc3]); // add rcx,0x40 / cmp rcx,rax / jbe clwb (29 - 13 = 16) / ret
            std::ptr::copy_nonoverlapping(code.as_ptr(), (image + 0x100) as *mut u8, code.len());
            // A give-back at +0x300: its pushes and frame, rax = r9 + r8 + rdx + ecx, the frame undone, ret.
            let mut give: Vec<u8> = GIVE_BACK.bytes.to_vec();
            give.extend([0x4c, 0x89, 0xc8, 0x4c, 0x01, 0xc0, 0x48, 0x01, 0xd0, 0x01, 0xc8]); // mov rax,r9 / add rax,r8 / add rax,rdx / add eax,ecx
            give.extend([0x48, 0x83, 0xc4, 0x20, 0x5b, 0x5d, 0x5f, 0x5e, 0x41, 0x5e, 0xc3]);
            std::ptr::copy_nonoverlapping(give.as_ptr(), (image + 0x300) as *mut u8, give.len());
            let hook = seen as *const () as usize;
            let other = Entry { at: 0x100, bytes: &[0x48, 0x8d, 0x44, 0x0a, 0xfe, 0x48], ..WRITE_BACK };
            assert_eq!(apply(image, 0x1000, hook, &other), Hooked::Differs);
            assert_eq!(std::slice::from_raw_parts((image + 0x100) as *const u8, code.len()), &code[..], "left as it was");
            assert_eq!(apply(image, 0x1000, hook, &Entry { at: 0x100, ..WRITE_BACK }), Hooked::Done);
            assert_eq!(apply(image, 0x1000, hook, &Entry { at: 0x300, ..GIVE_BACK }), Hooked::Done);
            let line = [0u8; 256];
            let write_back: extern "system" fn(usize, usize) -> usize = std::mem::transmute(image + 0x100);
            let address = line.as_ptr() as usize + 64;
            assert_eq!(write_back(address, 100), address + 99, "the loop's end, as before");
            assert_eq!(SEEN[0].load(Relaxed), 1);
            assert_eq!([SEEN[1].load(Relaxed), SEEN[2].load(Relaxed)], [address, 100]);
            assert_ne!(SEEN[5].load(Relaxed), 0, "the return address");
            let give_back: extern "system" fn(u32, usize, usize, usize) -> usize = std::mem::transmute(image + 0x300);
            assert_eq!(give_back(3, 0x10, 0x200, 0x4000) & 0xffff_ffff, 0x4213);
            assert_eq!(SEEN[0].load(Relaxed), 2);
            assert_eq!([SEEN[1].load(Relaxed) & 0xffff_ffff, SEEN[2].load(Relaxed), SEEN[3].load(Relaxed), SEEN[4].load(Relaxed)], [3, 0x10, 0x200, 0x4000]);
        }
    }
    static TAKEN: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
    extern "system" fn taken(kept: *const [usize; 15], _stack: usize) {
        // SAFETY: the stub's kept registers.
        let kept = unsafe { *kept };
        TAKEN[0].fetch_add(1, Relaxed);
        TAKEN[1].store(kept[14], Relaxed); // rax
        TAKEN[2].store(kept[0], Relaxed); // r15
    }

    /// The takes' places: the six bytes taken are `mov [r14], rax` / `test
    /// rbx, rbx`, a short `je` follows, and the load ahead names the block
    /// size's global in both.
    #[test]
    fn the_block_takes_places_are_what_was_read() {
        assert_eq!(crate::buffer_hook::KEPT[14], "rax");
        assert_eq!(crate::buffer_hook::KEPT[0], "r15");
        for (entry, ahead) in BLOCK_TAKEN.iter().zip(&BLOCK_TAKEN_AHEAD) {
            assert_eq!(&entry.bytes[..entry.taken], &[0x49, 0x89, 0x06, 0x48, 0x85, 0xdb]);
            assert_eq!(&entry.bytes[entry.taken..], &[0x74, 0x22]);
            assert!(entry.even);
            assert_eq!(ahead.at + ahead.bytes.len(), entry.at, "what stands ahead ends where the place begins");
            assert_eq!(&ahead.bytes[..4], &[0x48, 0x8b, 0x47, 0x10], "mov rax, [rdi + 0x10]");
            assert_eq!(&ahead.bytes[4..7], &[0x44, 0x8b, 0x3d], "mov r15d, [rip + ..]");
            assert_eq!(named(ahead, 4, 7, 0), BLOCK_SIZE);
        }
    }

    /// Both takes as the title has them from the load on, with a frame around
    /// them: patched, each tells the layer the base and the block size and
    /// then does what it did, on both ways of its jump. An image with one
    /// byte off in what stands ahead of the second leaves both alone.
    #[test]
    fn a_taken_block_tells_its_base_and_size() {
        // The routine: (base in rcx, block size in edx, where to put the base
        // in r8, what goes to rbx in r9) -> 1 if rbx is not 0, else 2. Its
        // frame and register moves, a jump over the title's two loads (which
        // are compared, not run), the place, and both ways out.
        let blob = |entry: &Entry, ahead: &Site| {
            let mut code: Vec<u8> = vec![0x41, 0x57, 0x41, 0x56, 0x53, 0x48, 0x83, 0xec, 0x20]; // push r15 / push r14 / push rbx / sub rsp, 0x20
            code.extend([0x4d, 0x89, 0xc6, 0x48, 0x89, 0xc8, 0x41, 0x89, 0xd7, 0x4c, 0x89, 0xcb]); // mov r14, r8 / mov rax, rcx / mov r15d, edx / mov rbx, r9
            code.extend([0xeb, ahead.bytes.len() as u8]);
            let start = ahead.at - code.len();
            code.extend(ahead.bytes);
            code.extend(entry.bytes);
            code.extend([0xb8, 0x01, 0x00, 0x00, 0x00, 0xeb, 0x20]); // mov eax, 1 / jmp to the way out
            code.extend([0x90; 0x1b]);
            code.extend([0xb8, 0x02, 0x00, 0x00, 0x00]); // (the je's target) mov eax, 2
            code.extend([0x48, 0x83, 0xc4, 0x20, 0x5b, 0x41, 0x5e, 0x41, 0x5f, 0xc3]);
            (start, code)
        };
        // SAFETY: (all of the test) code of its own in memory of its own.
        unsafe {
            let size = 0x50b9000;
            let image = VirtualAlloc(std::ptr::null(), size, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(image, 0);
            let blobs: Vec<(usize, Vec<u8>)> = BLOCK_TAKEN.iter().zip(&BLOCK_TAKEN_AHEAD).map(|(e, a)| blob(e, a)).collect();
            for (start, code) in &blobs {
                std::ptr::copy_nonoverlapping(code.as_ptr(), (image + start) as *mut u8, code.len());
            }
            let hook = taken as *const () as usize;
            // One byte off ahead of the second place: neither is patched.
            let off = (image + BLOCK_TAKEN_AHEAD[1].at + 8) as *mut u8;
            *off ^= 1;
            assert!(!apply_block_taken(image, size, hook));
            *off ^= 1;
            for (start, code) in &blobs {
                assert_eq!(std::slice::from_raw_parts((image + start) as *const u8, code.len()), &code[..], "left as it was");
            }
            assert!(!apply_block_taken(image, 0x1000, hook), "past the image's end");
            assert!(apply_block_taken(image, size, hook));
            for ((start, _), entry) in blobs.iter().zip(&BLOCK_TAKEN) {
                let routine: extern "system" fn(usize, u32, *mut usize, usize) -> u32 = std::mem::transmute(image + start);
                let before = TAKEN[0].load(Relaxed);
                let mut out = 0usize;
                assert_eq!(routine(0x1234_5000, 0x20000, &mut out, 7), 1, "{}", entry.what);
                assert_eq!(out, 0x1234_5000);
                assert_eq!([TAKEN[0].load(Relaxed) - before, TAKEN[1].load(Relaxed), TAKEN[2].load(Relaxed)], [1, 0x1234_5000, 0x20000]);
                assert_eq!(routine(0x7777_0000, 0x10000, &mut out, 0), 2, "{}", entry.what);
                assert_eq!(out, 0x7777_0000);
                assert_eq!([TAKEN[0].load(Relaxed) - before, TAKEN[1].load(Relaxed), TAKEN[2].load(Relaxed)], [2, 0x7777_0000, 0x10000]);
            }
        }
    }
}
