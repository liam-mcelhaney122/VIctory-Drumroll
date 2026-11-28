//! The title's bookkeeping inside the 174 MB graphics buffer (`victory_gpu::gfxalloc`,
//! `VICTORY_GFX_ALLOC`; `re_notes/gfxalloc.md`): the instructions of its allocators that read
//! or write their links and nodes there, and the patches that hand each to the layer.
//!
//! Every address is an image offset of build 1.0.2.1 (`game_scarlett_master.exe`, the identity
//! of [`crate::own_resources::STAMP`] / [`crate::own_resources::SIZE_OF_IMAGE`]); each row was
//! read with the disassembler over that file and its bytes read again for this table. Nothing
//! is patched unless the mapped image is that build and **every** row holds its bytes; a patch
//! that cannot be made takes back those made before it.
//!
//! A row is a run of whole instructions (`bytes`, five or more, none reading an address of its
//! own, nothing jumping into them past their first byte) that a jump to a stub takes the place
//! of. The stub keeps the fifteen general registers on the stack, calls the layer's hook with a
//! pointer to them and the stack pointer as it was (`crate::buffer_hook`'s stub), puts the
//! registers back **as the hook left them**, does the row's `tail` and jumps to `back`. So a
//! hook does the row's memory access itself (from title memory, or from a table of its own) and
//! writes the register the instruction would have written: that is how one patch serves every
//! mode of the switch. The flags are not kept: at every row they are written again by the tail
//! or by the next instruction before anything reads them (checked per row below).
//!
//! | row | place | instructions taken (tail in brackets) | the hook |
//! |---|---|---|---|
//! | [`SLAB_POP`] | title+0x4f3f9cf in the pop of the 24 slabs | `mov r9d,[rdi+rdx]` [`and r9d,0x1ffff`] | loads `r9`: the free link of element `rax & 0x1ffff` of slab `rcx` |
//! | [`SLAB_POP_AGAIN`] | title+0x4f3fa7f (the pop's locked try) | `mov r9d,[r8+rdx]` [`and`] | the same, base `r8` |
//! | [`SECOND_POP`] | title+0x4f3fb2f in the 48-byte slab's pop | `mov r8d,[rdi+rdx]` [`and r8d,0x1ffff`] | loads `r8` |
//! | [`SECOND_POP_AGAIN`] | title+0x4f3fbaf | `mov r9d,[r8+rdx]` [`and`] | loads `r9` |
//! | [`SLAB_PUSH`] | title+0x5244e6d in the frame's push | `mov [r14],ebp` [`lea rdx,[r12+rdx+0x20000]`] | stores `ebp` as the link of element `r14` (index `ecx`) of slab `r15` |
//! | [`SECOND_PUSH`] | title+0x5244f39 | `mov [rbx],ebp` [`lea rdx,[r14+rdx+0x20000]`] | the same, element `rbx`, slab `rdi` |
//! | [`NODE_READ`] | title+0x4e9b4b2 in the graphics block take | `mov rcx,[r15+8]` / `mov edx,[r15+0x10]` | loads the node's owner and stamp |
//! | [`NODE_NEXT`] | title+0x4e9b4bf | `mov r15,[r15]` [`test r15,r15`] | loads the next node |
//! | [`NODE_END`] | title+0x4e9b4f2 | [`add r15,-0x18` / `mov [r14+0x10],eax`] | told: node `r14`, owner `rbx`, stamp `eax`, no next |
//! | [`NODE_READ_C`], [`NODE_NEXT_C`], [`NODE_END_C`] | title+0x50b89a2, +0x50b89af, +0x50b89df, the compute take | as above; the next's `jmp` is the stub's way back | as above |
//! | [`NODE_LINK`] | title+0x18849c, the graphics first owner | [`mov [rbx],rdx` / `mov [rcx+rax+0x48],rbx`] | told: node `rbx`, next `rdx` |
//! | [`NODE_OWNER`] | title+0x18850d | [`mov [rbx+0x10],eax` / `mov [rdi+8],r14`] | told: node `rbx`, owner `r14`, stamp `eax` |
//! | [`NODE_LINK_C`], [`NODE_OWNER_C`] | title+0x2474afc, +0x2474b6d, the compute first owner | as above | as above |
//! | [`POOL_TAKE`] | title+0x1377f2 in the fixed-size pool's take | `mov rax,[rcx+0x30]` / `mov rdx,[rax]` | loads the head and its link |
//! | [`POOL_GIVE`] | title+0x4ea5b85 in its give-back | [`mov rax,[rcx+0x30]` / `mov [rdx],rax`] | told: element `rdx` of pool `rcx` |
//! | [`POOL_MADE`] | title+0x15dd8c0, its chain is built | [`mov rdx,[rcx+0x10]` / `mov rax,[rcx+0x18]`] | told: pool `rcx` |
//! | [`HEAP_MOVE`] | title+0x4f66a8e in a material's texture set | `call memcpy` [`mov rdi,r15`] | the copy of `r8` bytes from `rdx` to `rcx` (material `rbx`) |

pub use crate::descriptor_sites::Hooked;

/// A run of the title's instructions handed to a hook (see the module's head).
#[derive(Debug, Clone, Copy)]
pub struct Row {
    pub at: usize,
    /// The bytes taken, all of them covered by the jump (and `nop`s after it).
    pub bytes: &'static [u8],
    /// What the stub does after the hook (whole instructions that stand anywhere).
    pub tail: &'static [u8],
    /// Where the stub goes back to.
    pub back: usize,
    /// Whether the stack pointer is a multiple of 16 at the row.
    pub even: bool,
    pub what: &'static str,
}

/// `and r9d, 0x1ffff`.
const AND_R9: &[u8] = &[0x41, 0x81, 0xe1, 0xff, 0xff, 0x01, 0x00];

pub const SLAB_POP: Row = Row {
    at: 0x4f3f9cf,
    bytes: &[0x44, 0x8b, 0x0c, 0x17, 0x41, 0x81, 0xe1, 0xff, 0xff, 0x01, 0x00],
    tail: AND_R9,
    back: 0x4f3f9da,
    even: true,
    what: "slab pop reads a free link",
};
pub const SLAB_POP_AGAIN: Row = Row {
    at: 0x4f3fa7f,
    bytes: &[0x45, 0x8b, 0x0c, 0x10, 0x41, 0x81, 0xe1, 0xff, 0xff, 0x01, 0x00],
    tail: AND_R9,
    back: 0x4f3fa8a,
    even: true,
    what: "slab pop (locked try) reads a free link",
};
pub const SECOND_POP: Row = Row {
    at: 0x4f3fb2f,
    bytes: &[0x44, 0x8b, 0x04, 0x17, 0x41, 0x81, 0xe0, 0xff, 0xff, 0x01, 0x00],
    tail: &[0x41, 0x81, 0xe0, 0xff, 0xff, 0x01, 0x00],
    back: 0x4f3fb3a,
    even: true,
    what: "48-byte slab pop reads a free link",
};
pub const SECOND_POP_AGAIN: Row = Row {
    at: 0x4f3fbaf,
    bytes: &[0x45, 0x8b, 0x0c, 0x10, 0x41, 0x81, 0xe1, 0xff, 0xff, 0x01, 0x00],
    tail: AND_R9,
    back: 0x4f3fbba,
    even: true,
    what: "48-byte slab pop (locked try) reads a free link",
};
pub const SLAB_PUSH: Row = Row {
    at: 0x5244e6d,
    bytes: &[0x41, 0x89, 0x2e, 0x49, 0x8d, 0x94, 0x14, 0x00, 0x00, 0x02, 0x00],
    tail: &[0x49, 0x8d, 0x94, 0x14, 0x00, 0x00, 0x02, 0x00],
    back: 0x5244e78,
    even: true,
    what: "slab push writes a free link",
};
pub const SECOND_PUSH: Row = Row {
    at: 0x5244f39,
    bytes: &[0x89, 0x2b, 0x49, 0x8d, 0x94, 0x16, 0x00, 0x00, 0x02, 0x00],
    tail: &[0x49, 0x8d, 0x94, 0x16, 0x00, 0x00, 0x02, 0x00],
    back: 0x5244f43,
    even: true,
    what: "48-byte slab push writes a free link",
};
/// `mov rcx,[r15+8]` / `mov edx,[r15+0x10]`.
const NODE_LOADS: &[u8] = &[0x49, 0x8b, 0x4f, 0x08, 0x41, 0x8b, 0x57, 0x10];
/// `add r15,-0x18` / `mov [r14+0x10],eax`.
const NODE_END_BYTES: &[u8] = &[0x49, 0x83, 0xc7, 0xe8, 0x41, 0x89, 0x46, 0x10];
/// `mov [rbx],rdx` / `mov [rcx+rax+0x48],rbx`.
const NODE_LINK_BYTES: &[u8] = &[0x48, 0x89, 0x13, 0x48, 0x89, 0x5c, 0x01, 0x48];
/// `mov [rbx+0x10],eax` / `mov [rdi+8],r14`.
const NODE_OWNER_BYTES: &[u8] = &[0x89, 0x43, 0x10, 0x4c, 0x89, 0x77, 0x08];

pub const NODE_READ: Row = Row { at: 0x4e9b4b2, bytes: NODE_LOADS, tail: &[], back: 0x4e9b4ba, even: true, what: "graphics block take reads a node" };
pub const NODE_NEXT: Row = Row {
    at: 0x4e9b4bf,
    bytes: &[0x4d, 0x8b, 0x3f, 0x4d, 0x85, 0xff],
    tail: &[0x4d, 0x85, 0xff],
    back: 0x4e9b4c5,
    even: true,
    what: "graphics block take reads a node's next",
};
pub const NODE_END: Row = Row { at: 0x4e9b4f2, bytes: NODE_END_BYTES, tail: NODE_END_BYTES, back: 0x4e9b4fa, even: true, what: "graphics block take writes its end node" };
pub const NODE_READ_C: Row = Row { at: 0x50b89a2, bytes: NODE_LOADS, tail: &[], back: 0x50b89aa, even: true, what: "compute block take reads a node" };
/// `mov r15,[r15]` / `jmp title+0x50b899d` (`eb e9`): the stub goes back to the jump's target.
pub const NODE_NEXT_C: Row =
    Row { at: 0x50b89af, bytes: &[0x4d, 0x8b, 0x3f, 0xeb, 0xe9], tail: &[], back: 0x50b899d, even: true, what: "compute block take reads a node's next" };
pub const NODE_END_C: Row = Row { at: 0x50b89df, bytes: NODE_END_BYTES, tail: NODE_END_BYTES, back: 0x50b89e7, even: true, what: "compute block take writes its end node" };
pub const NODE_LINK: Row = Row { at: 0x18849c, bytes: NODE_LINK_BYTES, tail: NODE_LINK_BYTES, back: 0x1884a4, even: true, what: "graphics context's first owner: node and its next" };
pub const NODE_OWNER: Row = Row { at: 0x18850d, bytes: NODE_OWNER_BYTES, tail: NODE_OWNER_BYTES, back: 0x188514, even: true, what: "graphics context's first owner: node's owner and stamp" };
pub const NODE_LINK_C: Row = Row { at: 0x2474afc, bytes: NODE_LINK_BYTES, tail: NODE_LINK_BYTES, back: 0x2474b04, even: true, what: "compute context's first owner: node and its next" };
pub const NODE_OWNER_C: Row = Row { at: 0x2474b6d, bytes: NODE_OWNER_BYTES, tail: NODE_OWNER_BYTES, back: 0x2474b74, even: true, what: "compute context's first owner: node's owner and stamp" };
pub const POOL_TAKE: Row = Row {
    at: 0x1377f2,
    bytes: &[0x48, 0x8b, 0x41, 0x30, 0x48, 0x8b, 0x10],
    tail: &[],
    back: 0x1377f9,
    even: false,
    what: "fixed-size pool take reads its head's link",
};
pub const POOL_GIVE: Row = Row {
    at: 0x4ea5b85,
    bytes: &[0x48, 0x8b, 0x41, 0x30, 0x48, 0x89, 0x02],
    tail: &[0x48, 0x8b, 0x41, 0x30, 0x48, 0x89, 0x02],
    back: 0x4ea5b8c,
    even: false,
    what: "fixed-size pool give-back writes a link",
};
pub const POOL_MADE: Row = Row {
    at: 0x15dd8c0,
    bytes: &[0x48, 0x8b, 0x51, 0x10, 0x48, 0x8b, 0x41, 0x18],
    tail: &[0x48, 0x8b, 0x51, 0x10, 0x48, 0x8b, 0x41, 0x18],
    back: 0x15dd8c8,
    even: false,
    what: "fixed-size pool builds its chain",
};
/// `call title+0x5f40560` (the C runtime's copy) / `mov rdi, r15`.
pub const HEAP_MOVE: Row = Row {
    at: 0x4f66a8e,
    bytes: &[0xe8, 0xcd, 0x9a, 0xfd, 0x00, 0x4c, 0x89, 0xff],
    tail: &[0x4c, 0x89, 0xff],
    back: 0x4f66a96,
    even: true,
    what: "a material's slot block moves (its old bytes copied)",
};

/// The number of rows.
pub const ROWS: usize = 20;

/// The rows in the order of the layer's hooks (`victory_gpu::gfxalloc::hook_addresses`).
pub const TABLE: [Row; ROWS] = [
    SLAB_POP,
    SLAB_POP_AGAIN,
    SECOND_POP,
    SECOND_POP_AGAIN,
    SLAB_PUSH,
    SECOND_PUSH,
    NODE_READ,
    NODE_NEXT,
    NODE_END,
    NODE_READ_C,
    NODE_NEXT_C,
    NODE_END_C,
    NODE_LINK,
    NODE_OWNER,
    NODE_LINK_C,
    NODE_OWNER_C,
    POOL_TAKE,
    POOL_GIVE,
    POOL_MADE,
    HEAP_MOVE,
];

/// Whether every row holds in the image of `size` bytes whose bytes `read(offset, len)` gives,
/// and the image is the build's; the first that does not, said.
pub fn check(table: &[Row], stamp: u32, size_of_image: u32, size: usize, read: &dyn Fn(usize, usize) -> Option<Vec<u8>>) -> Result<(), String> {
    let header = read(0, 0x400).ok_or("the image's header cannot be read")?;
    match crate::own_resources::identity_of(&header) {
        Some((s, image)) if s == stamp && image == size_of_image && image as usize == size => {}
        Some((s, image)) => {
            return Err(format!("another image: TimeDateStamp {s:#x} SizeOfImage {image:#x} (mapped {size:#x}), not {stamp:#x} / {size_of_image:#x}"));
        }
        None => return Err("the image's header is not a PE header".into()),
    }
    for row in table {
        if row.bytes.len() < 5 || row.tail.len() > row.bytes.len() {
            return Err(format!("title+{:#x} ({}): the row takes {} bytes", row.at, row.what, row.bytes.len()));
        }
        if row.at.checked_add(row.bytes.len()).is_none_or(|end| end > size) || row.back >= size {
            return Err(format!("title+{:#x} ({}) lies outside the image", row.at, row.what));
        }
        if read(row.at, row.bytes.len()).as_deref() != Some(row.bytes) {
            return Err(format!("title+{:#x} ({}): the bytes there are not the ones expected", row.at, row.what));
        }
    }
    Ok(())
}

/// Writes `bytes` over the title's code at `at`.
///
/// # Safety
/// `at` is code of the title's that nothing runs yet.
unsafe fn write_code(at: usize, bytes: &[u8]) -> bool {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut old = 0;
    // SAFETY: the page is made writable for these bytes and put back; nothing runs them yet.
    unsafe {
        if VirtualProtect(at as *const _, bytes.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len());
        VirtualProtect(at as *const _, bytes.len(), old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), at as *const _, bytes.len());
    }
    true
}

/// Checks `table` against the image of `size` bytes at `base` and, if all of it holds, patches
/// every row to its hook (`hooks[i]` for `table[i]`, each an `extern "system" fn(*mut [usize;
/// 15], usize)`); else nothing. Returns the rows patched.
///
/// # Safety
/// `base` is the mapped image, nothing of which runs yet; the hooks stay loaded.
pub unsafe fn apply(base: usize, size: usize, hooks: &[usize], table: &[Row], stamp: u32, size_of_image: u32) -> Result<usize, String> {
    let read = |offset: usize, len: usize| -> Option<Vec<u8>> {
        // SAFETY: inside the mapped image (checked against its size).
        (offset.checked_add(len)? <= size).then(|| unsafe { std::slice::from_raw_parts((base + offset) as *const u8, len) }.to_vec())
    };
    let outcome = (|| {
        check(table, stamp, size_of_image, size, &read)?;
        if hooks.len() != table.len() || hooks.iter().any(|&h| h == 0) {
            return Err("a hook of the layer is missing".to_owned());
        }
        // One room for every stub, near the middle of the image (each stub is about 100 bytes).
        let room = crate::console_insn::near(base + size / 2).ok_or("no room for code near the title's")?;
        let mut used = 0usize;
        let mut made: Vec<(usize, Vec<u8>)> = Vec::new();
        let undo = |made: &[(usize, Vec<u8>)]| {
            for (at, bytes) in made.iter().rev() {
                // SAFETY: the same place, its own bytes back; nothing runs yet.
                unsafe { write_code(base + at, bytes) };
            }
        };
        for (row, &hook) in table.iter().zip(hooks) {
            let at = base + row.at;
            let to = room + used;
            let (Some(body), Some(jump)) = (crate::buffer_hook::stub(to, hook, row.tail, base + row.back, row.even), crate::console_insn::jump(at, to)) else {
                undo(&made);
                return Err(format!("title+{:#x} ({}): out of reach; nothing is patched", row.at, row.what));
            };
            if used + body.len() > crate::console_insn::STUBS_LEN {
                undo(&made);
                return Err("the room for stubs is full; nothing is patched".into());
            }
            // SAFETY: our own fresh code memory, inside its length (checked).
            unsafe { std::ptr::copy_nonoverlapping(body.as_ptr(), to as *mut u8, body.len()) };
            used += (body.len() + 15) & !15;
            let mut code = jump.to_vec();
            code.resize(row.bytes.len(), 0x90);
            // SAFETY: a row of the title's, checked above; nothing runs yet.
            if !unsafe { write_code(at, &code) } {
                undo(&made);
                return Err(format!("title+{:#x}: Windows would not make it writable; nothing is patched", row.at));
            }
            made.push((row.at, row.bytes.to_vec()));
        }
        Ok(made.len())
    })();
    match &outcome {
        Ok(rows) => tracing::info!(rows, "gfx alloc: the title's slab, pool-node, fixed-pool and slot-block bookkeeping goes through the layer (VICTORY_GFX_ALLOC)"),
        Err(why) => tracing::warn!(why = why.as_str(), "gfx alloc: nothing patched (VICTORY_GFX_ALLOC)"),
    }
    outcome
}

/// The kept registers' places in the array a hook gets (`crate::buffer_hook::KEPT`).
pub mod reg {
    pub const R15: usize = 0;
    pub const R14: usize = 1;
    pub const R13: usize = 2;
    pub const R12: usize = 3;
    pub const RDI: usize = 4;
    pub const RSI: usize = 5;
    pub const RBP: usize = 6;
    pub const RBX: usize = 7;
    pub const R11: usize = 8;
    pub const R10: usize = 9;
    pub const R9: usize = 10;
    pub const R8: usize = 11;
    pub const RDX: usize = 12;
    pub const RCX: usize = 13;
    pub const RAX: usize = 14;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::own_resources::{SIZE_OF_IMAGE, STAMP};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};

    /// What the rows say of the title's code: the tail is the end of the bytes taken (or
    /// nothing), the way back is behind them except where the bytes end in a jump, and the
    /// registers' places agree with the stub's.
    #[test]
    fn the_rows_are_whole_and_go_back_where_they_should() {
        for row in TABLE {
            assert!(row.bytes.len() >= 5, "{}", row.what);
            if row.tail.is_empty() {
                assert!(row.back == row.at + row.bytes.len() || row.at == NODE_NEXT_C.at, "{}", row.what);
            } else {
                assert!(row.bytes.ends_with(row.tail) || row.at == HEAP_MOVE.at, "{}", row.what);
                assert_eq!(row.back, row.at + row.bytes.len(), "{}", row.what);
            }
        }
        // The compute walk's next ends in `jmp rel8` (eb e9): its target is the way back.
        let jmp_end = NODE_NEXT_C.at + 5;
        assert_eq!(jmp_end.wrapping_add_signed(0xe9u8 as i8 as isize), NODE_NEXT_C.back);
        // The slot block's copy: a call of the C runtime's copy at title+0x5f40560.
        assert_eq!(crate::own_resources::call_target(HEAP_MOVE.at, &HEAP_MOVE.bytes[..5]), Some(0x5f40560));
        assert_eq!(HEAP_MOVE.tail, &HEAP_MOVE.bytes[5..]);
        // Leaves (no push) are odd; rows inside framed routines are even.
        for row in [POOL_TAKE, POOL_GIVE, POOL_MADE] {
            assert!(!row.even);
        }
        assert_eq!(crate::buffer_hook::KEPT[reg::R9], "r9");
        assert_eq!(crate::buffer_hook::KEPT[reg::R15], "r15");
        assert_eq!(crate::buffer_hook::KEPT[reg::RBX], "rbx");
        assert_eq!(crate::buffer_hook::KEPT[reg::RAX], "rax");
        assert_eq!(crate::buffer_hook::KEPT[reg::R14], "r14");
        assert_eq!(crate::buffer_hook::KEPT[reg::RBP], "rbp");
        let mut ats: Vec<usize> = TABLE.iter().map(|r| r.at).collect();
        ats.sort_unstable();
        ats.dedup();
        assert_eq!(ats.len(), ROWS);
    }

    /// The table against the build's own file, if it is on this machine (read only, by its
    /// sections, nothing kept); another identity is refused.
    #[test]
    fn the_table_holds_for_the_build_s_file() {
        let path = std::env::var("VICTORY_TITLE_EXE").unwrap_or_else(|_| "C:/Users/Liam/Downloads/GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe".into());
        let Ok(file) = std::fs::read(&path) else {
            eprintln!("skipped: {path} is not here");
            return;
        };
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let pe = word(0x3c);
        let sections = u16::from_le_bytes([file[pe + 6], file[pe + 7]]) as usize;
        let table_at = pe + 0x18 + u16::from_le_bytes([file[pe + 0x14], file[pe + 0x15]]) as usize;
        let section = |i: usize| {
            let s = table_at + 40 * i;
            (word(s + 12), word(s + 8).max(word(s + 16)), word(s + 20))
        };
        let read = |offset: usize, len: usize| -> Option<Vec<u8>> {
            let at = if offset < 0x1000 {
                offset
            } else {
                (0..sections).map(section).find(|&(va, n, _)| offset >= va && offset + len <= va + n).map(|(va, _, raw)| raw + offset - va)?
            };
            file.get(at..at + len).map(<[u8]>::to_vec)
        };
        assert_eq!(check(&TABLE, STAMP, SIZE_OF_IMAGE, SIZE_OF_IMAGE as usize, &read), Ok(()));
        assert!(check(&TABLE, STAMP ^ 1, SIZE_OF_IMAGE, SIZE_OF_IMAGE as usize, &read).unwrap_err().contains("another image"));
        let moved = [Row { at: SLAB_POP.at + 1, ..SLAB_POP }];
        assert!(check(&moved, STAMP, SIZE_OF_IMAGE, SIZE_OF_IMAGE as usize, &read).unwrap_err().contains("0x4f3f9d0"));
    }

    struct Image {
        base: usize,
    }
    impl Drop for Image {
        fn drop(&mut self) {
            // SAFETY: our own allocation.
            unsafe { VirtualFree(self.base as *mut _, 0, MEM_RELEASE) };
        }
    }
    const SIZE: usize = 0x10000;

    /// An image of our own with the build's identity in its header and `code` at 0x1000.
    fn image(code: &[u8], stamp: u32) -> Image {
        // SAFETY: memory of our own.
        unsafe {
            let base = VirtualAlloc(std::ptr::null(), SIZE, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(base, 0);
            let mut header = vec![0u8; 0x200];
            header[..2].copy_from_slice(b"MZ");
            header[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
            header[0x80..0x84].copy_from_slice(b"PE\0\0");
            header[0x88..0x8c].copy_from_slice(&stamp.to_le_bytes());
            header[0x80 + 0x18 + 0x38..0x80 + 0x18 + 0x3c].copy_from_slice(&(SIZE as u32).to_le_bytes());
            std::ptr::copy_nonoverlapping(header.as_ptr(), base as *mut u8, header.len());
            std::ptr::copy_nonoverlapping(code.as_ptr(), (base + 0x1000) as *mut u8, code.len());
            Image { base }
        }
    }

    static CALLS: AtomicUsize = AtomicUsize::new(0);
    /// Does the slab pop's load from a table of its own: r9 = 0x4242 + the index in rax.
    extern "system" fn load_hook(kept: *mut [usize; 15], _stack: usize) {
        CALLS.fetch_add(1, Relaxed);
        // SAFETY: the stub's kept registers.
        let kept = unsafe { &mut *kept };
        kept[reg::R9] = 0x4242 + (kept[reg::RAX] & 0x1ffff);
    }
    /// Does the load as the title would (from memory at rdi+rdx).
    extern "system" fn memory_hook(kept: *mut [usize; 15], _stack: usize) {
        CALLS.fetch_add(1, Relaxed);
        // SAFETY: the stub's kept registers; the address is the test's own memory.
        let kept = unsafe { &mut *kept };
        kept[reg::R9] = unsafe { ((kept[reg::RDI] + (kept[reg::RDX] & 0xffff_ffff)) as *const u32).read_unaligned() } as usize;
    }

    /// A routine with the slab pop's row inside: `mov rax, rcx` / `mov rdi, rdx` / `mov edx, r8d`
    /// / the row / `mov rax, r9` / `ret`. Patched, the hook's register is the one the tail and
    /// what follows see; another byte or another identity patches nothing.
    #[test]
    fn a_patched_row_hands_its_register_to_the_hook_and_goes_on() {
        let mut code = vec![0x48, 0x89, 0xc8, 0x48, 0x89, 0xd7, 0x44, 0x89, 0xc2];
        let row_at = 0x1000 + code.len();
        code.extend(SLAB_POP.bytes);
        code.extend([0x4c, 0x89, 0xc8, 0xc3]); // mov rax, r9 / ret
        let row = Row { at: row_at, back: row_at + SLAB_POP.bytes.len(), ..SLAB_POP };
        let memory: [u32; 4] = [0, 0x1_2345, 0xfff_ffff, 7];
        for (hook, want) in [(load_hook as *const () as usize, [0x4242 + 5, 0x4242 + 9]), (memory_hook as *const () as usize, [0x1_2345 & 0x1ffff, 0xfff_ffff & 0x1ffff])] {
            let img = image(&code, STAMP);
            // SAFETY: (all of it) an image of our own; the routine is called as built.
            unsafe {
                let before: Vec<u8> = std::slice::from_raw_parts(img.base as *const u8, SIZE).to_vec();
                // Another identity: nothing.
                assert!(apply(img.base, SIZE, &[hook], &[row], STAMP ^ 1, SIZE as u32).unwrap_err().contains("another image"));
                // A byte of the row differs: nothing.
                let other = Row { bytes: &[0x44, 0x8b, 0x0c, 0x17, 0x41, 0x81, 0xe1, 0xff, 0xff, 0x01, 0x01], ..row };
                assert!(apply(img.base, SIZE, &[hook], &[row, other], STAMP, SIZE as u32).is_err());
                assert_eq!(std::slice::from_raw_parts(img.base as *const u8, SIZE), &before[..], "nothing changed");
                assert_eq!(apply(img.base, SIZE, &[hook], &[row], STAMP, SIZE as u32), Ok(1));
                assert_eq!(*((img.base + row_at) as *const u8), 0xe9);
                assert_eq!(std::slice::from_raw_parts((img.base + row_at + 5) as *const u8, 6), &[0x90; 6]);
                let routine: extern "system" fn(usize, usize, u32) -> usize = std::mem::transmute(img.base + 0x1000);
                let n = CALLS.load(Relaxed);
                assert_eq!(routine(0x40_0005, memory.as_ptr() as usize, 4), want[0]);
                assert_eq!(routine(0x60_0009, memory.as_ptr() as usize, 8), want[1]);
                assert_eq!(CALLS.load(Relaxed), n + 2);
            }
        }
    }

    /// A row whose bytes end in a jump goes back to the jump's target; flags written by the tail
    /// are the ones the code after sees.
    #[test]
    fn the_way_back_and_the_tail_s_flags() {
        // xor eax, eax / mov r15, rcx / [mov r15,[r15] / test r15,r15] / jne +3 / mov eax,1 / ret
        //                                                               / (nz) mov eax,2 / ret
        let mut code = vec![0x31, 0xc0, 0x49, 0x89, 0xcf];
        let row_at = 0x1000 + code.len();
        code.extend(NODE_NEXT.bytes);
        code.extend([0x75, 0x06, 0xb8, 0x01, 0, 0, 0, 0xc3, 0xb8, 0x02, 0, 0, 0, 0xc3]);
        let row = Row { at: row_at, back: row_at + NODE_NEXT.bytes.len(), ..NODE_NEXT };
        extern "system" fn next_hook(kept: *mut [usize; 15], _stack: usize) {
            // SAFETY: the stub's kept registers.
            let kept = unsafe { &mut *kept };
            kept[reg::R15] = if kept[reg::R15] == 1 { 0 } else { 0x77 };
        }
        let img = image(&code, STAMP);
        // SAFETY: an image of our own.
        unsafe {
            assert_eq!(apply(img.base, SIZE, &[next_hook as *const () as usize], &[row], STAMP, SIZE as u32), Ok(1));
            let routine: extern "system" fn(usize) -> u32 = std::mem::transmute(img.base + 0x1000);
            assert_eq!(routine(1), 1, "r15 zero: the test sets ZF, no jump");
            assert_eq!(routine(2), 2, "r15 not zero: the jump is taken");
        }
    }
}
