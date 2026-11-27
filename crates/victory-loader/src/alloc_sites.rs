//! The title's frame allocator: where the description of its pool of blocks
//! lies, checked against the image's bytes (`victory_gpu::port_alloc`, the
//! allocator census, `VICTORY_ALLOC_CENSUS=1`). Nothing is patched.
//!
//! Read in the title's image (build 1.0.2.1; `tools/title/dis.py`,
//! `tools/title/riprefs.py`):
//!
//! - title+0x247ac20 sets the pool up from (base, blocks, bytes of a block):
//!   it stores them at title+0x75df1b8, +0x75df1c8 and +0x75df1cc, makes an
//!   array of one record of 0x58 bytes per block, stores its address at
//!   title+0x75df1c0, and fills each record: the block's address at +0x10
//!   (base + index * bytes of a block), -1 at +0x18 (free), 0 at +0x20.
//! - title+0x5c280 takes a block for a render context (under the pool's lock
//!   at title+0x75df198): it walks the list of records that were given back,
//!   oldest first, for one whose word at +0x18 is -1 or a fence the card has
//!   passed (title+0x4dad000), unlinks it, stores the context at +0x40 and
//!   adds one to the dword at +0x24. Its callers (title+0x4e9b480 for the
//!   allocator at context+0x12780, title+0x50b8970 for the one at
//!   context+0x12300) hand out the block's address from +0x10; title+0x49b0
//!   then stores -2 at +0x18 (in use) and 1 at +0x20.
//! - title+0x4da9f80 retires a block: it takes one from the dword at +0x20
//!   and at zero clears the owner at +0x40 and links the record (by +0x38)
//!   into the context's list at context+0x12200.
//! - title+0x24749d0 and title+0x1f75eb0 give a list's retired blocks back to
//!   the pool when the list is submitted, with the submission's fence at
//!   +0x18 (callers: title+0x2a42d0, title+0x607530, title+0x1f6130).
//! - title+0x4d9f510 ("set constants for a slot") takes the allocation's
//!   offset from the pool's base at title+0x75df1b8 and names the bytes to the
//!   card at that offset from the base at title+0x75df138.

/// Bytes of the title's that say where one of the pool's facts lies.
#[derive(Debug, Clone, Copy)]
pub struct Site {
    pub at: usize,
    pub bytes: &'static [u8],
    pub what: &'static str,
}

/// The pool's set-up: `mov eax, r8d` / `mov [rip+..], rcx` (the base, at
/// title+0x75df1b8) / `mov [rip+..], edx` (the blocks, +0x75df1c8) /
/// `mov [rip+..], r8d` (the bytes of a block, +0x75df1cc) / `mov rsi, rcx` /
/// `mov ebx, r8d` / `imul eax, edx` / `mov [rip+..], rax` (+0x75df1d0).
pub const SET_UP: Site = Site {
    at: 0x247ac27,
    bytes: &[
        0x44, 0x89, 0xc0, 0x48, 0x89, 0x0d, 0x87, 0x45, 0x16, 0x05, 0x89, 0x15, 0x91, 0x45, 0x16, 0x05, 0x44, 0x89, 0x05, 0x8e, 0x45, 0x16, 0x05, 0x48, 0x89, 0xce,
        0x44, 0x89, 0xc3, 0x0f, 0xaf, 0xc2, 0x48, 0x89, 0x05, 0x82, 0x45, 0x16, 0x05,
    ],
    what: "the pool's set-up",
};

/// `mov [rip+..], rax`: the array of records, at title+0x75df1c0.
pub const RECORDS: Site = Site { at: 0x247ac75, bytes: &[0x48, 0x89, 0x05, 0x44, 0x45, 0x16, 0x05], what: "the records' array" };

/// The take: `mov [rsi+0x40], rdi` (the context) / `vxorps xmm0, xmm0, xmm0`
/// / the unlinking / `vmovups [rsi], xmm0` / `inc dword [rsi+0x24]` /
/// `mov qword [rsi+0x50], 0` / `vmovups [rsi+0x30], xmm0`.
pub const TAKE: Site = Site {
    at: 0x5c2e4,
    bytes: &[
        0x48, 0x89, 0x7e, 0x40, 0xc5, 0xf8, 0x57, 0xc0, 0x48, 0x8b, 0x06, 0x48, 0x8b, 0x4e, 0x08, 0x48, 0x89, 0x48, 0x08, 0x48, 0x89, 0x01, 0xc5, 0xf8, 0x11, 0x06,
        0xff, 0x46, 0x24, 0x48, 0xc7, 0x46, 0x50, 0x00, 0x00, 0x00, 0x00, 0xc5, 0xf8, 0x11, 0x46, 0x30,
    ],
    what: "the take of a block",
};

/// The retire: `mov eax, [rdx+0x20]` / `dec eax` / `mov [rdx+0x20], eax` /
/// `je` / `test eax, eax` / `sete al` / `ret` / `mov qword [rdx+0x40], 0` /
/// `mov r8, [rcx+0x12200]` / `mov [r8], rdx` / `add rdx, 0x38` /
/// `mov [rcx+0x12200], rdx` / `inc dword [rcx+0x12208]` / `jmp`.
pub const RETIRE: Site = Site {
    at: 0x4da9f80,
    bytes: &[
        0x8b, 0x42, 0x20, 0xff, 0xc8, 0x89, 0x42, 0x20, 0x74, 0x06, 0x85, 0xc0, 0x0f, 0x94, 0xc0, 0xc3, 0x48, 0xc7, 0x42, 0x40, 0x00, 0x00, 0x00, 0x00, 0x4c, 0x8b,
        0x81, 0x00, 0x22, 0x01, 0x00, 0x49, 0x89, 0x10, 0x48, 0x83, 0xc2, 0x38, 0x48, 0x89, 0x91, 0x00, 0x22, 0x01, 0x00, 0xff, 0x81, 0x08, 0x22, 0x01, 0x00, 0xeb,
        0xd5,
    ],
    what: "the retiring of a block",
};

/// In "set constants for a slot": `sub r14, [rip+..]` (the pool's base,
/// title+0x75df1b8) / `mov rdx, [rip+..]` (the base the card is told,
/// title+0x75df138).
pub const NAMED: Site = Site { at: 0x4d9f569, bytes: &[0x4c, 0x2b, 0x35, 0x48, 0xfc, 0x83, 0x02, 0x48, 0x8b, 0x15, 0xc1, 0xfb, 0x83, 0x02], what: "the base the card is told" };

pub const SITES: [Site; 5] = [SET_UP, RECORDS, TAKE, RETIRE, NAMED];

/// Where the pool's facts lie, as image offsets: the base the title writes
/// at (a pointer), the records' array (a pointer), the blocks and the bytes
/// of a block (dwords), the base the card is told (a pointer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Globals {
    pub base: usize,
    pub records: usize,
    pub blocks: usize,
    pub block_bytes: usize,
    pub card_base: usize,
}

/// What the instructions of [`SITES`] name (each is `at + length + disp32`
/// of its instruction; the test works them out from the bytes).
pub const GLOBALS: Globals = Globals { base: 0x75df1b8, records: 0x75df1c0, blocks: 0x75df1c8, block_bytes: 0x75df1cc, card_base: 0x75df138 };

/// Where an instruction of `site`, which begins `skip` bytes into it and
/// ends `len` bytes later with its displacement `tail` bytes before the
/// end, points.
#[cfg(test)]
fn named(site: &Site, skip: usize, len: usize, tail: usize) -> usize {
    let end = skip + len;
    let disp = i32::from_le_bytes(site.bytes[end - tail - 4..end - tail].try_into().unwrap());
    (site.at + end).wrapping_add_signed(disp as isize)
}

/// The image offsets of the pool's facts in the image of `size` bytes at
/// `base`, if every site holds the bytes expected; else what differs.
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
    if [g.base, g.records, g.blocks, g.block_bytes, g.card_base].iter().any(|&at| at.checked_add(8).is_none_or(|end| end > size)) {
        return Err("a global past the image's end");
    }
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The offsets in [`GLOBALS`] are what the checked instructions name.
    #[test]
    fn the_globals_are_the_ones_the_instructions_name() {
        // mov [rip+d], rcx (3..10) / mov [rip+d], edx (10..16) /
        // mov [rip+d], r8d (16..23).
        assert_eq!(named(&SET_UP, 3, 7, 0), GLOBALS.base);
        assert_eq!(named(&SET_UP, 10, 6, 0), GLOBALS.blocks);
        assert_eq!(named(&SET_UP, 16, 7, 0), GLOBALS.block_bytes);
        assert_eq!(named(&RECORDS, 0, 7, 0), GLOBALS.records);
        // sub r14, [rip+d] / mov rdx, [rip+d].
        assert_eq!(named(&NAMED, 0, 7, 0), GLOBALS.base);
        assert_eq!(named(&NAMED, 7, 7, 0), GLOBALS.card_base);
    }

    /// An image that holds the bytes is found; one byte off, and it is not.
    #[test]
    fn the_sites_are_compared_before_anything_is_believed() {
        let size = 0x75e0000;
        let mut image = vec![0u8; size];
        for site in &SITES {
            image[site.at..site.at + site.bytes.len()].copy_from_slice(site.bytes);
        }
        // SAFETY: the vector stands for the image.
        unsafe {
            assert_eq!(find(image.as_ptr() as usize, size), Ok(GLOBALS));
            assert_eq!(find(image.as_ptr() as usize, 0x1000), Err(SET_UP.what), "past the image's end");
            image[TAKE.at + 28] = 0x28;
            assert_eq!(find(image.as_ptr() as usize, size), Err(TAKE.what));
        }
    }
}
