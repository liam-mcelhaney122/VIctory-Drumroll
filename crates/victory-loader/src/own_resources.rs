//! The title's resources owned by the layer (`victory_gpu::ownres`,
//! `VICTORY_OWN_RESOURCES`): the places of the title's code that make,
//! fill, finish and end its loaded and streamed buffers and textures, and the
//! patches that make each tell the layer.
//!
//! Every address here is an offset in the image of build 1.0.2.1
//! (`game_scarlett_master.exe`, TimeDateStamp `0x6af783d4`, SizeOfImage
//! `0xb06d000`, both read from the file's header). Each row was read with a
//! disassembler over that file (`re_notes/writers-resources.md`,
//! `re_notes/writers-windows.md`, `re_notes/ownres.md`), and its bytes were
//! read again from the file for this table. Nothing is patched unless the
//! mapped image is that build and **every** row's bytes are the ones below;
//! one patch that cannot be made takes back those made before it.
//!
//! The hooks (all through `crate::buffer_hook`'s stub: the fifteen general
//! registers kept and handed over with the stack pointer as it was):
//!
//! | row | place | what it tells |
//! |---|---|---|
//! | [`TEXTURE_MAKING`] | title+0x193de10, the texture creation's first instruction | `rcx` the texture object, `rdx` its initialiser |
//! | [`TEXTURE_MADE`] | title+0x193e2ea, its one way out (`add rsp, 0xe0`) | `al` made; the object is kept from the beginning (`rsi` is not the object on the device path) |
//! | [`TEXTURE_GIVEN`] | title+0x56f7fc0 | `rcx` a texture given a resource over its memory later |
//! | [`TEXTURE_GONE`] | title+0x4fb0460, the texture release | `rcx` the texture, whole |
//! | [`CHUNKS`] | title+0x14c7fc in the chunk allocator title+0x14c640 | `rsi` the resource map, every chunk's address set |
//! | [`CHUNKS_FREE`] | title+0x4f8ed40, the chunk free | `rdx` the resource map, chunks still mapped |
//! | [`PAGES`] | title+0x4f65910, the streamed pages' count | `ecx` the pages (`count << 21 \| first`), `dl` 1 being written / 0 written |
//! | [`VIDEO`] | title+0x532f140, the video frame's write-back | `rcx` the movie (counted only) |
//! | [`DONE`] | title+0x50f75c0, the resource's write-back (not patched) | its 31 callers are taken instead ([`DONE_CALLS`]) |
//!
//! **The "done" point, by its callers and not by itself.** title+0x50f75c0
//! begins with two loads relative to the instruction pointer (`mov rax,
//! [rip+...]` / `cmp rax, [rip+...]`, 14 bytes), has no unwind entry (it is a
//! leaf), and is reached only by the 31 direct `call rel32` of
//! [`DONE_CALLS`] (a byte scan of the code found no jump to it and no
//! pointer). So each call is pointed at one thunk of ours that tells the
//! layer and then jumps to the routine: nothing of the routine is moved, no
//! instruction is re-made at another address, each call is checked by itself
//! (an `e8` whose target is the routine), and the thunk sees the call's
//! return address, which names the place routine that finished.

pub use crate::buffer_hook::Entry;
pub use crate::descriptor_sites::Hooked;

/// The build's identity, read from the header of `game_scarlett_master.exe`
/// 1.0.2.1 (file header TimeDateStamp, optional header SizeOfImage).
pub const STAMP: u32 = 0x6af7_83d4;
pub const SIZE_OF_IMAGE: u32 = 0x0b06_d000;

/// `push r15` / `push r14` / `push r12` (taken, 6 bytes) / `push rsi` /
/// `push rdi` / `push rbp` / `push rbx` / `sub rsp, 0xe0`.
pub const TEXTURE_MAKING: Entry = Entry {
    at: 0x193de10,
    bytes: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81],
    taken: 6,
    what: "texture creation begins",
    even: false,
};

/// `add rsp, 0xe0` (taken, 7 bytes) / `pop rbx` / `pop rbp` / `pop rdi` /
/// `pop rsi` / `pop r12` ... The routine's jumps come to title+0x193e2e8
/// (`mov al, 1`) and title+0x193e2ea, none inside the five bytes after it.
/// Seven pushes and `sub rsp, 0xe0`: the stack is even here.
pub const TEXTURE_MADE: Entry = Entry {
    at: 0x193e2ea,
    bytes: &[0x48, 0x81, 0xc4, 0xe0, 0x00, 0x00, 0x00, 0x5b, 0x5d, 0x5f, 0x5e, 0x41],
    taken: 7,
    what: "texture creation ends",
    even: true,
};

/// `push r14` / `push rsi` / `push rdi` / `push rbx` (taken, 5 bytes) /
/// `sub rsp, 0x78` / `cmp qword [rcx+0x20], 0`.
pub const TEXTURE_GIVEN: Entry = Entry {
    at: 0x56f7fc0,
    bytes: &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x78, 0x48, 0x83, 0x79],
    taken: 5,
    what: "texture given a resource",
    even: false,
};

/// `push rsi` / `sub rsp, 0x40` (taken, 5 bytes) / `test byte [rcx+0x44],
/// 0x40` / `mov rsi, rcx`.
pub const TEXTURE_GONE: Entry = Entry {
    at: 0x4fb0460,
    bytes: &[0x56, 0x48, 0x83, 0xec, 0x40, 0xf6, 0x41, 0x44, 0x40, 0x48, 0x89, 0xce],
    taken: 5,
    what: "texture released",
    even: false,
};

/// `mov rax, [rsi+0x18]` / `mov [rsi+8], rax` (taken, 8 bytes) / `mov sil,
/// 1`. The `jae` at title+0x14c7f3 comes to title+0x14c7fc itself, nothing to
/// title+0x14c800 or title+0x14c804. Four pushes and `sub rsp, 0x28`: even.
/// The title holds its lock of the tiled heap here: the hook only records.
pub const CHUNKS: Entry = Entry {
    at: 0x14c7fc,
    bytes: &[0x48, 0x8b, 0x46, 0x18, 0x48, 0x89, 0x46, 0x08, 0x40, 0xb6, 0x01],
    taken: 8,
    what: "a loaded resource's chunks have their addresses",
    even: true,
};

/// `push r15` / `push r14` / `push r13` (taken, 6 bytes) / `push r12` /
/// `push rsi` / `push rdi` / `push rbp` / `push rbx`.
pub const CHUNKS_FREE: Entry = Entry {
    at: 0x4f8ed40,
    bytes: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53],
    taken: 6,
    what: "a loaded resource's chunks are given back",
    even: false,
};

/// `push rsi` / `push rdi` / `push rbx` / `sub rsp, 0x20` (taken, 7 bytes) /
/// `cmp ecx, 0x200000`.
pub const PAGES: Entry = Entry {
    at: 0x4f65910,
    bytes: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x81, 0xf9, 0x00, 0x00, 0x20, 0x00],
    taken: 7,
    what: "streamed pages being written or written",
    even: false,
};

/// `push rsi` / `push rdi` / `push rbx` / `sub rsp, 0x20` (taken, 7 bytes) /
/// `cmp byte [rcx+0x198], ...`.
pub const VIDEO: Entry = Entry {
    at: 0x532f140,
    bytes: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x80, 0xb9, 0x98, 0x01, 0x00],
    taken: 7,
    what: "a video frame is final",
    even: false,
};

/// The resource's write-back: `mov rax, [rip+0x4d264f9]` / `cmp rax,
/// [rip+0x4d26502]` / `je +1` / `ret`. Checked, never patched.
pub const DONE: Entry = Entry {
    at: 0x50f75c0,
    bytes: &[0x48, 0x8b, 0x05, 0xf9, 0x64, 0xd2, 0x04, 0x48, 0x3b, 0x05, 0x02, 0x65, 0xd2, 0x04, 0x74, 0x01, 0xc3],
    taken: 0,
    what: "a loaded resource is placed (its write-back)",
    even: false,
};

/// The 31 `call` of [`DONE`] (`e8 rel32`), every one in the code section.
pub const DONE_CALLS: [usize; 31] = [
    0x23c424, 0x4659ed, 0x4b2194, 0x54bcd7, 0x7946c7, 0x88abd4, 0x935923, 0xcdf787, 0x10389c4, 0x12e82e4, 0x157c9c4, 0x1621437, 0x1697cf4, 0x1855660, 0x1fca973, 0x2221581,
    0x23c5047, 0x23c55c3, 0x23c6ac4, 0x23cd6a4, 0x2994ad7, 0x2baec84, 0x4e8b2af, 0x50ea7f3, 0x582eabb, 0x583ed40, 0x58c1b00, 0x591ad00, 0x5966dc0, 0x5ad030a, 0x5aeb5ad,
];

/// R5's writers, told at the write (`VICTORY_OWN_RESOURCES_TOLD=1`;
/// `re_notes/ownres.md` 10.F): the instance lists the title edits in place.

/// In `+0xa124e0` (hide or show one prop instance by adding +-1700.0):
/// `mov rax, [rax+0x110]` (taken, 7 bytes) / `mov rax, [rax+0x90]`. There
/// `rax` is the parent definition, `rcx` the instance's index (not
/// negative); the item is `[[rax+0x110]+0x90] + rcx*0x40`. Taken here, not at
/// the store: below this the constant to add is in `xmm0`, which the hook may
/// change. A leaf with no frame: the stack is as at its entry.
pub const R5_HIDE: Entry = Entry {
    at: 0xa12529,
    bytes: &[0x48, 0x8b, 0x80, 0x10, 0x01, 0x00, 0x00, 0x48, 0x8b, 0x80, 0x90, 0x00],
    taken: 7,
    what: "a prop instance hidden or shown",
    even: false,
};

/// In `+0x55c76f0` (one instance's half float from an entity): `shl rax, 6`
/// / `vcvtsi2ss xmm0, xmm0, ecx` (taken, 8 bytes) / `vcvtps2ph`. There `rdx`
/// is the item array, `rax` the index; the item is `rdx + rax*0x40`. Only
/// the lowest lane of `xmm0` is used below, which the taken instruction
/// writes. A leaf: the stack is as at its entry.
pub const R5_TINT: Entry = Entry {
    at: 0x55c772e,
    bytes: &[0x48, 0xc1, 0xe0, 0x06, 0xc5, 0xfa, 0x2a, 0xc1, 0xc4, 0xe3, 0x79, 0x1d],
    taken: 8,
    what: "an instance's field set from its entity",
    even: false,
};

/// `+0x4f14830(out, in)`, a 3x4 matrix stored at `rcx` (48 bytes): the way
/// in of `+0x4fbbec0` (an instance's transform), `+0x5000690`, `+0x66d780`
/// and four others. `vbroadcastss xmm0, [rdx+4]` (taken, 6 bytes).
pub const MATRIX_STORE: Entry = Entry {
    at: 0x4f14830,
    bytes: &[0xc4, 0xe2, 0x79, 0x18, 0x42, 0x04, 0xc5, 0xf8, 0x14, 0x42, 0x30, 0xc5],
    taken: 6,
    what: "a 3x4 matrix stored (an instance's transform among others)",
    even: false,
};

/// The R5 writers' places, in the order the hooks are given.
pub const TOLD: [Entry; 3] = [R5_HIDE, R5_TINT, MATRIX_STORE];

/// Patches `entries` with `hooks` in the image of `size` bytes at `base`, if
/// it is the build `identity` names ((TimeDateStamp, SizeOfImage): [`STAMP`],
/// [`SIZE_OF_IMAGE`] for 1.0.2.1) and every place holds its bytes; else
/// nothing. One that cannot be made takes back those made before it.
///
/// # Safety
/// As [`apply`]'s; the hooks are of the form [`Hooks`] says.
pub unsafe fn apply_entries(base: usize, size: usize, identity: (u32, u32), entries: &[Entry], hooks: &[usize]) -> Result<usize, String> {
    let read = |offset: usize, len: usize| -> Option<Vec<u8>> {
        // SAFETY: inside the mapped image (checked against its size).
        (offset.checked_add(len)? <= size).then(|| unsafe { std::slice::from_raw_parts((base + offset) as *const u8, len) }.to_vec())
    };
    let outcome = (|| {
        let header = read(0, 0x400).ok_or("the image's header cannot be read")?;
        match identity_of(&header) {
            Some((stamp, image)) if (stamp, image) == identity && image as usize == size => {}
            _ => return Err("another image".to_owned()),
        }
        if entries.len() != hooks.len() || hooks.contains(&0) {
            return Err("a hook of the layer is missing".to_owned());
        }
        for e in entries {
            if read(e.at, e.bytes.len()).as_deref() != Some(e.bytes) || e.taken < 5 || e.taken > e.bytes.len() {
                return Err(format!("title+{:#x} ({}): the bytes there are not the ones expected", e.at, e.what));
            }
        }
        let mut made: Vec<&Entry> = Vec::new();
        for (e, &hook) in entries.iter().zip(hooks) {
            // SAFETY: as this function's.
            let done = unsafe { crate::buffer_hook::patch(base, size, hook, e) };
            if done != Hooked::Done {
                for m in made.iter().rev() {
                    // SAFETY: the same place, its own bytes back; nothing runs yet.
                    unsafe { write_code(base + m.at, &m.bytes[..m.taken]) };
                }
                return Err(format!("title+{:#x} ({}) could not be patched: {done:?}; nothing is", e.at, e.what));
            }
            made.push(e);
        }
        Ok(made.len())
    })();
    match &outcome {
        Ok(n) => tracing::info!(places = n, "own resources: the title's writers of R5's instance lists tell the layer (VICTORY_OWN_RESOURCES_TOLD)"),
        Err(why) => tracing::warn!(why = why.as_str(), "own resources: R5's writers not patched (VICTORY_OWN_RESOURCES_TOLD)"),
    }
    outcome
}

/// A table of places: what [`apply`] checks and patches.
#[derive(Debug, Clone, Copy)]
pub struct Table {
    pub stamp: u32,
    pub size_of_image: u32,
    /// In the order of [`Hooks::entries`].
    pub entries: [Entry; 8],
    pub done: Entry,
    pub done_calls: &'static [usize],
}

/// The table of build 1.0.2.1.
pub const TABLE: Table = Table {
    stamp: STAMP,
    size_of_image: SIZE_OF_IMAGE,
    entries: [TEXTURE_MAKING, TEXTURE_MADE, TEXTURE_GIVEN, TEXTURE_GONE, CHUNKS, CHUNKS_FREE, PAGES, VIDEO],
    done: DONE,
    done_calls: &DONE_CALLS,
};

/// The layer's functions, each an `extern "system" fn(*const [usize; 15],
/// usize)` (`crate::buffer_hook::KEPT`, the stack pointer as it was).
#[derive(Debug, Clone, Copy, Default)]
pub struct Hooks {
    pub texture_making: usize,
    pub texture_made: usize,
    pub texture_given: usize,
    pub texture_gone: usize,
    pub chunks: usize,
    pub chunks_free: usize,
    pub pages: usize,
    pub video: usize,
    /// Called by the thunk before the write-back; `rcx` the map, and the
    /// stack pointer's word the call's return address.
    pub done: usize,
}

impl Hooks {
    /// In the order of [`Table::entries`].
    pub fn entries(&self) -> [usize; 8] {
        [self.texture_making, self.texture_made, self.texture_given, self.texture_gone, self.chunks, self.chunks_free, self.pages, self.video]
    }
}

/// The image's TimeDateStamp and SizeOfImage from its headers (the first
/// page of a PE image as mapped), if they are there.
pub fn identity_of(header: &[u8]) -> Option<(u32, u32)> {
    let word = |at: usize| header.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if header.get(..2)? != b"MZ" {
        return None;
    }
    let pe = word(0x3c)? as usize;
    if header.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    Some((word(pe + 8)?, word(pe + 0x18 + 0x38)?))
}

/// The target of the `call rel32` at `site` whose five bytes are `code`.
pub fn call_target(site: usize, code: &[u8]) -> Option<usize> {
    let &[0xe8, a, b, c, d] = code else {
        return None;
    };
    Some((site + 5).wrapping_add_signed(i32::from_le_bytes([a, b, c, d]) as isize))
}

/// The five bytes of a `call rel32` at `site` to `to`, if it reaches.
pub fn call_to(site: usize, to: usize) -> Option<[u8; 5]> {
    let rel = i32::try_from(to as i64 - (site as i64 + 5)).ok()?;
    let [a, b, c, d] = rel.to_le_bytes();
    Some([0xe8, a, b, c, d])
}

/// Whether every place of `table` holds its bytes in the image of `size`
/// bytes whose bytes `read(offset, len)` gives, and the image is the build's.
/// The first that does not, said.
pub fn check(table: &Table, size: usize, read: &dyn Fn(usize, usize) -> Option<Vec<u8>>) -> Result<(), String> {
    let header = read(0, 0x400).ok_or("the image's header cannot be read")?;
    match identity_of(&header) {
        Some((stamp, image)) if stamp == table.stamp && image == table.size_of_image && image as usize == size => {}
        Some((stamp, image)) => {
            return Err(format!(
                "another image: TimeDateStamp {stamp:#x} SizeOfImage {image:#x} (mapped {size:#x}), not {:#x} / {:#x}",
                table.stamp, table.size_of_image
            ));
        }
        None => return Err("the image's header is not a PE header".into()),
    }
    for entry in table.entries.iter().chain([&table.done]) {
        if entry.at.checked_add(entry.bytes.len()).is_none_or(|end| end > size) {
            return Err(format!("title+{:#x} ({}) lies outside the image", entry.at, entry.what));
        }
        if read(entry.at, entry.bytes.len()).as_deref() != Some(entry.bytes) {
            return Err(format!("title+{:#x} ({}): the bytes there are not the ones expected", entry.at, entry.what));
        }
        if entry.at != table.done.at && (entry.taken < 5 || entry.taken > entry.bytes.len()) {
            return Err(format!("title+{:#x}: the row takes {} bytes", entry.at, entry.taken));
        }
    }
    for &site in table.done_calls {
        let code = read(site, 5).ok_or_else(|| format!("title+{site:#x} lies outside the image"))?;
        if call_target(site, &code) != Some(table.done.at) {
            return Err(format!("title+{site:#x}: no call of title+{:#x} there", table.done.at));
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
    // SAFETY: the page is made writable for these bytes and put back; nothing
    // runs them yet.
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

/// What [`apply`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// The calls of the write-back taken to the thunk.
    pub done_calls: usize,
}

/// Checks `table` against the image of `size` bytes at `base` and, if all
/// of it holds, patches every row and every call of the write-back; else
/// nothing. A patch that cannot be made (no room for code near the title's,
/// out of reach) takes back those made before it.
///
/// # Safety
/// `base` is the mapped image, nothing of which runs yet; the hooks are
/// functions of the forms [`Hooks`] says, which stay loaded.
pub unsafe fn apply(base: usize, size: usize, hooks: &Hooks, table: &Table) -> Result<Applied, String> {
    let read = |offset: usize, len: usize| -> Option<Vec<u8>> {
        // SAFETY: inside the mapped image (checked against its size).
        (offset.checked_add(len)? <= size).then(|| unsafe { std::slice::from_raw_parts((base + offset) as *const u8, len) }.to_vec())
    };
    let outcome = (|| {
        check(table, size, &read)?;
        let hooks_of = hooks.entries();
        if hooks_of.iter().any(|&h| h == 0) || hooks.done == 0 {
            return Err("a hook of the layer is missing".to_owned());
        }
        // (offset, the bytes there before) of everything patched so far.
        let mut made: Vec<(usize, Vec<u8>)> = Vec::new();
        let undo = |made: &[(usize, Vec<u8>)]| {
            for (at, bytes) in made.iter().rev() {
                // SAFETY: the same place, its own bytes back; nothing runs yet.
                unsafe { write_code(base + at, bytes) };
            }
        };
        for (entry, &hook) in table.entries.iter().zip(&hooks_of) {
            // SAFETY: as this function's.
            let done = unsafe { crate::buffer_hook::patch(base, size, hook, entry) };
            if done != Hooked::Done {
                undo(&made);
                return Err(format!("title+{:#x} ({}) could not be patched: {done:?}; nothing is", entry.at, entry.what));
            }
            made.push((entry.at, entry.bytes[..entry.taken].to_vec()));
        }
        let routine = base + table.done.at;
        let thunk = crate::console_insn::near(routine).and_then(|to| crate::buffer_hook::stub(to, hooks.done, &[], routine, false).map(|code| (to, code)));
        let Some((to, code)) = thunk else {
            undo(&made);
            return Err("no room for the write-back's thunk near the title's code; nothing is patched".into());
        };
        // SAFETY: our own fresh code memory, of 64 KiB.
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), to as *mut u8, code.len()) };
        for &site in table.done_calls {
            let original = read(site, 5).unwrap_or_default();
            let Some(call) = call_to(base + site, to) else {
                undo(&made);
                return Err(format!("title+{site:#x}: the thunk is out of reach; nothing is patched"));
            };
            // SAFETY: a call of the title's, checked above; nothing runs yet.
            if !unsafe { write_code(base + site, &call) } {
                undo(&made);
                return Err(format!("title+{site:#x}: Windows would not make it writable; nothing is patched"));
            }
            made.push((site, original));
        }
        Ok(Applied { done_calls: table.done_calls.len() })
    })();
    match &outcome {
        Ok(applied) => tracing::info!(
            calls = applied.done_calls,
            "own resources: the title's texture creation and release, its loaded resources' chunks and their write-back, and its streamed pages tell the layer (VICTORY_OWN_RESOURCES)"
        ),
        Err(why) => tracing::warn!(why = why.as_str(), "own resources: nothing patched (VICTORY_OWN_RESOURCES)"),
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};

    /// Each row takes whole instructions, five bytes or more, of which none
    /// reads an address of its own; the stack's parity is the one read.
    #[test]
    fn the_rows_take_whole_instructions_that_stand_anywhere() {
        // push r15 / push r14 / push r12 (2+2+2); push rsi follows.
        assert_eq!(&TEXTURE_MAKING.bytes[..6], &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54]);
        assert_eq!(TEXTURE_MAKING.bytes[6], 0x56);
        // add rsp, 0xe0 (7); pop rbx follows.
        assert_eq!(&TEXTURE_MADE.bytes[..7], &[0x48, 0x81, 0xc4, 0xe0, 0, 0, 0]);
        assert_eq!(TEXTURE_MADE.bytes[7], 0x5b);
        // push r14 / push rsi / push rdi / push rbx (2+1+1+1).
        assert_eq!(&TEXTURE_GIVEN.bytes[..5], &[0x41, 0x56, 0x56, 0x57, 0x53]);
        // push rsi / sub rsp, 0x40 (1+4).
        assert_eq!(&TEXTURE_GONE.bytes[..5], &[0x56, 0x48, 0x83, 0xec, 0x40]);
        // mov rax, [rsi+0x18] / mov [rsi+8], rax (4+4); mov sil, 1 follows.
        assert_eq!(&CHUNKS.bytes[..8], &[0x48, 0x8b, 0x46, 0x18, 0x48, 0x89, 0x46, 0x08]);
        assert_eq!(&CHUNKS.bytes[8..], &[0x40, 0xb6, 0x01]);
        // push r15 / push r14 / push r13.
        assert_eq!(&CHUNKS_FREE.bytes[..6], &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55]);
        // push rsi / push rdi / push rbx / sub rsp, 0x20 (1+1+1+4), both.
        for e in [PAGES, VIDEO] {
            assert_eq!(&e.bytes[..7], &[0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20]);
        }
        assert!(TEXTURE_MADE.even && CHUNKS.even);
        assert!(!TEXTURE_MAKING.even && !TEXTURE_GIVEN.even && !TEXTURE_GONE.even && !CHUNKS_FREE.even && !PAGES.even && !VIDEO.even);
        // The way out lies in the routine that begins at the creation (1,481 bytes).
        assert!(TEXTURE_MADE.at > TEXTURE_MAKING.at && TEXTURE_MADE.at < TEXTURE_MAKING.at + 1481);
        // The write-back's first instructions read addresses of their own: never taken.
        assert_eq!(&DONE.bytes[..3], &[0x48, 0x8b, 0x05]);
        let mut sorted = DONE_CALLS.to_vec();
        sorted.dedup();
        assert_eq!(sorted.len(), 31);
    }

    /// The table against the build's own file, if it is on this machine
    /// (`VICTORY_TITLE_EXE`, or the place it is usually at): read only, by
    /// its sections, nothing kept. Another file is refused.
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
        assert_eq!(check(&TABLE, SIZE_OF_IMAGE as usize, &read), Ok(()));
        // The same file taken for another build: refused.
        let other = Table { stamp: STAMP + 1, ..TABLE };
        assert!(check(&other, SIZE_OF_IMAGE as usize, &read).unwrap_err().contains("another image"));
        // One call site moved by a byte: refused, named.
        static MOVED: [usize; 1] = [0x23c425];
        let shifted = Table { done_calls: &MOVED, ..TABLE };
        assert!(check(&shifted, SIZE_OF_IMAGE as usize, &read).unwrap_err().contains("0x23c425"));
    }

    /// R5's writers' rows take whole instructions with no address of their
    /// own, and hold the build's bytes; a patched one tells and goes on.
    #[test]
    fn r5_writers_rows_and_patches() {
        assert_eq!(&R5_HIDE.bytes[..7], &[0x48, 0x8b, 0x80, 0x10, 0x01, 0x00, 0x00]);
        assert_eq!(&R5_TINT.bytes[..8], &[0x48, 0xc1, 0xe0, 0x06, 0xc5, 0xfa, 0x2a, 0xc1]);
        assert_eq!(&MATRIX_STORE.bytes[..6], &[0xc4, 0xe2, 0x79, 0x18, 0x42, 0x04]);
        assert!(TOLD.iter().all(|e| !e.even));
        // Against the build's own file, if it is here.
        let path = std::env::var("VICTORY_TITLE_EXE").unwrap_or_else(|_| "C:/Users/Liam/Downloads/GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe".into());
        if let Ok(file) = std::fs::read(&path) {
            let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
            let pe = word(0x3c);
            let sections = u16::from_le_bytes([file[pe + 6], file[pe + 7]]) as usize;
            let table_at = pe + 0x18 + u16::from_le_bytes([file[pe + 0x14], file[pe + 0x15]]) as usize;
            for e in TOLD {
                let at = (0..sections)
                    .map(|i| table_at + 40 * i)
                    .map(|s| (word(s + 12), word(s + 8).max(word(s + 16)), word(s + 20)))
                    .find(|&(va, n, _)| e.at >= va && e.at + e.bytes.len() <= va + n)
                    .map(|(va, _, raw)| raw + e.at - va)
                    .unwrap();
                assert_eq!(&file[at..at + e.bytes.len()], e.bytes, "title+{:#x}", e.at);
            }
        }
        // A routine laid out as a row is patched; another stamp patches nothing.
        let table = rows_for_test(&table());
        let img = image(&table, STAMP);
        let row = Entry { at: table.entries[1].at, ..TEXTURE_GIVEN };
        // SAFETY: an image of our own.
        unsafe {
            assert_eq!(apply_entries(img.base, img.size, (STAMP, SIZE as u32), &[row], &[nothing as *const () as usize]), Ok(1));
            assert_eq!(*((img.base + row.at) as *const u8), 0xe9);
            let other = image(&table, STAMP ^ 2);
            assert!(apply_entries(other.base, other.size, (STAMP, SIZE as u32), &[row], &[nothing as *const () as usize]).is_err());
            assert_eq!(*((other.base + row.at) as *const u8), row.bytes[0], "left alone");
        }
    }

    #[test]
    fn calls_are_read_and_made() {
        let call = call_to(0x1000, 0x5000).unwrap();
        assert_eq!(call_target(0x1000, &call), Some(0x5000));
        assert_eq!(call_target(0x5000, &call_to(0x5000, 0x1000).unwrap()), Some(0x1000));
        assert_eq!(call_target(0x1000, &[0xe9, 0, 0, 0, 0]), None);
        assert!(call_to(0x1000, 0x1_0000_1000).is_none(), "out of reach");
    }

    /// A small image of our own: a PE header with the build's identity,
    /// routines laid out as the table says, and calls of the write-back.
    struct Image {
        base: usize,
        size: usize,
    }

    impl Drop for Image {
        fn drop(&mut self) {
            // SAFETY: our own allocation.
            unsafe { VirtualFree(self.base as *mut _, 0, MEM_RELEASE) };
        }
    }

    const SIZE: usize = 0x10000;

    /// Its rows: every entry ends in `ret` after its bytes (the routine
    /// returns what `rcx` was), the write-back is a routine that returns
    /// `rcx + 1` and two calls of it.
    fn table() -> Table {
        let at = |i: usize| 0x1000 + i * 0x100;
        let entry = |i: usize, e: Entry| Entry { at: at(i), ..e };
        Table {
            stamp: STAMP,
            size_of_image: SIZE as u32,
            entries: [
                entry(0, TEXTURE_MAKING),
                entry(1, TEXTURE_GIVEN),
                entry(2, TEXTURE_GIVEN),
                entry(3, TEXTURE_GONE),
                entry(4, TEXTURE_GIVEN),
                entry(5, CHUNKS_FREE),
                entry(6, PAGES),
                entry(7, VIDEO),
            ],
            done: Entry { at: 0x2000, bytes: &[0x48, 0x8d, 0x41, 0x01, 0xc3], taken: 0, what: "write-back", even: false },
            done_calls: &[0x3000, 0x3100],
        }
    }

    fn image(table: &Table, stamp: u32) -> Image {
        // SAFETY: (all of it) memory of our own.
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
            // Entries: their bytes, then (their own instructions never run
            // here past the taken ones) the routine: `mov rax, rcx` / `ret`
            // right after the taken bytes would break their bytes, so each
            // is called at a little routine of its own that jumps over them.
            for e in &table.entries {
                std::ptr::copy_nonoverlapping(e.bytes.as_ptr(), (base + e.at) as *mut u8, e.bytes.len());
            }
            let d = &table.done;
            std::ptr::copy_nonoverlapping(d.bytes.as_ptr(), (base + d.at) as *mut u8, d.bytes.len());
            for &call in table.done_calls {
                // A routine 4 bytes before the call: sub rsp, 0x28 / call
                // write-back / add rsp, 0x28 / ret.
                let mut code = vec![0x48, 0x83, 0xec, 0x28];
                code.extend(call_to(call, d.at).unwrap());
                code.extend([0x48, 0x83, 0xc4, 0x28, 0xc3]);
                std::ptr::copy_nonoverlapping(code.as_ptr(), (base + call - 4) as *mut u8, code.len());
            }
            Image { base, size: SIZE }
        }
    }

    static DONE_SEEN: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
    extern "system" fn done_hook(kept: *const [usize; 15], stack: usize) {
        // SAFETY: the stub's kept registers and the stack as it was.
        let (kept, back) = unsafe { (*kept, *(stack as *const usize)) };
        DONE_SEEN[0].fetch_add(1, Relaxed);
        DONE_SEEN[1].store(kept[13], Relaxed); // rcx
        DONE_SEEN[2].store(back, Relaxed);
    }
    extern "system" fn nothing(_: *const [usize; 15], _: usize) {}

    fn hooks() -> Hooks {
        let n = nothing as *const () as usize;
        Hooks {
            texture_making: n,
            texture_made: n,
            texture_given: n,
            texture_gone: n,
            chunks: n,
            chunks_free: n,
            pages: n,
            video: n,
            done: done_hook as *const () as usize,
        }
    }

    /// Built for the table's layout: the calls sit at 0x3000 + 4 and 0x3100 + 4.
    fn rows_for_test(table: &Table) -> Table {
        Table { done_calls: &[0x3004, 0x3104], ..*table }
    }

    #[test]
    fn a_wrong_image_or_one_wrong_byte_patches_nothing() {
        let table = rows_for_test(&table());
        // Another build: refused before anything is looked at.
        let other = image(&table, STAMP ^ 1);
        // SAFETY: (all of it) images of our own.
        let refused = unsafe { apply(other.base, other.size, &hooks(), &table) };
        assert!(refused.unwrap_err().contains("another image"));
        // The size the launcher maps must be the header's too.
        let same = image(&table, STAMP);
        assert!(unsafe { apply(same.base, same.size - 0x1000, &hooks(), &table) }.is_err());
        // One byte of one row differs: nothing anywhere is patched.
        let before: Vec<u8> = unsafe { std::slice::from_raw_parts(same.base as *const u8, SIZE) }.to_vec();
        unsafe { *((same.base + table.entries[6].at + 1) as *mut u8) ^= 0xff };
        let err = unsafe { apply(same.base, same.size, &hooks(), &table) }.unwrap_err();
        assert!(err.contains(&format!("{:#x}", table.entries[6].at)), "{err}");
        let after: Vec<u8> = unsafe { std::slice::from_raw_parts(same.base as *const u8, SIZE) }.to_vec();
        let changed: Vec<usize> = (0..SIZE).filter(|&i| before[i] != after[i]).collect();
        assert_eq!(changed, vec![table.entries[6].at + 1], "only the byte the test changed");
        // A call that is no call of the write-back: refused too.
        let calls = image(&table, STAMP);
        unsafe { *((calls.base + 0x3104) as *mut u8) = 0xe9 };
        assert!(unsafe { apply(calls.base, calls.size, &hooks(), &table) }.unwrap_err().contains("no call"));
    }

    #[test]
    fn the_calls_of_the_write_back_tell_first_and_do_what_they_did() {
        let table = rows_for_test(&table());
        let img = image(&table, STAMP);
        // SAFETY: an image of our own; the routines are called as the test built them.
        unsafe {
            let applied = apply(img.base, img.size, &hooks(), &table).unwrap();
            assert_eq!(applied.done_calls, 2);
            // The entries begin with a jump now.
            for e in &table.entries {
                assert_eq!(*((img.base + e.at) as *const u8), 0xe9);
            }
            // The routine itself is as it was.
            assert_eq!(std::slice::from_raw_parts((img.base + 0x2000) as *const u8, 5), table.done.bytes);
            for site in [0x3000usize, 0x3100] {
                let caller: extern "system" fn(usize) -> usize = std::mem::transmute(img.base + site);
                let before = DONE_SEEN[0].load(Relaxed);
                assert_eq!(caller(0x41), 0x42, "the write-back ran and returned");
                assert_eq!(DONE_SEEN[0].load(Relaxed), before + 1);
                assert_eq!(DONE_SEEN[1].load(Relaxed), 0x41, "rcx: the map");
                assert_eq!(DONE_SEEN[2].load(Relaxed), img.base + site + 4 + 5, "where the call returns: the place routine");
            }
        }
    }
}
