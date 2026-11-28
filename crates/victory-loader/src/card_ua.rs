//! Unordered-access buffers the title never reads back, in card memory of
//! the layer's (`victory_gpu::cardua`, `VICTORY_CARD_UA`): the two places of
//! the title's code that allocate and free a buffer object's own memory.
//!
//! Read in the image of build 1.0.2.1 (`game_scarlett_master.exe`,
//! TimeDateStamp `0x6af783d4`, SizeOfImage `0xb06d000`; `tools/title/dis.py`,
//! notes `re_notes/ownres.md` 11.5 and 18):
//!
//! - title+0x6dc20 makes every buffer object. At title+0x6dce2 it allocates
//!   the object's memory: `call title+0x2474690` with `cl` = memory flags bits
//!   3-4, `dl` = bits 0-1 (which allocator), `r8d` = bytes, `r9d` = 0x10 (the
//!   alignment); `rsi` is the object, `ebp` its usage word, `rbx` the
//!   initialiser (or null). A null result fails the creation (title+0x6dcea);
//!   anything else is the memory: `[obj+0x10] |= 4` (the object owns it), the
//!   initialiser's bytes are copied in (title+0x6dd0b), and the device is
//!   handed the same address (title+0x6dd20..: outside the title's one
//!   translated window, the address itself).
//! - title+0x1086b0 frees such memory: `cl` the flags, `rdx` the memory. Its
//!   callers: the creation's failure (title+0x6de1a), the buffer object's
//!   memory release title+0x4fafe10 (title+0x4fafe3b), the texture creation's
//!   failure (title+0x193e30b), and two jumps (title+0x4fb0567,
//!   title+0x4ec54f0). It begins `push rsi` / `push rbx` / `sub rsp, 0x28`
//!   (6 bytes, nothing relative to the instruction pointer), and no jump of
//!   the routine lands inside them.
//!
//! The patches:
//!
//! - **The allocation**: the call at title+0x6dce2 is pointed at a thunk of
//!   ours. The thunk keeps the fifteen general registers (the stub of
//!   `crate::buffer_hook`), hands them and the stack pointer to the layer's
//!   hook, which writes the memory it gives into the kept `rax` (0: none),
//!   puts them back, and then returns that memory to the creation, or, for
//!   0, jumps to title+0x2474690 with the title's own arguments as they came.
//!   The flags are not kept: after a call nothing reads them (title+0x6dce7
//!   tests `rax`).
//! - **The free**: title+0x1086b0's six first bytes go to a thunk that
//!   compares `rdx` with the layer's range `[cell[0], cell[1])` (two words the
//!   layer writes when its memory exists; `cell[1] == 0`: nothing is ours).
//!   Inside it the layer's hook is called (the same stub) and the thunk
//!   returns to the free's caller; outside, the six bytes run and the routine
//!   goes on at title+0x1086b6.
//!
//! Nothing is patched unless the image is that build and both places hold
//! the bytes below; if the second cannot be made, the first is taken back.

pub use crate::descriptor_sites::Hooked;

/// A place of the title's: where, the bytes expected there, what it is.
#[derive(Debug, Clone, Copy)]
pub struct Site {
    pub at: usize,
    pub bytes: &'static [u8],
    pub what: &'static str,
}

/// `and cl, 3` / `call title+0x2474690` (at title+0x6dce2) / `test rax, rax`.
pub const ALLOCATION: Site = Site { at: 0x6dcdf, bytes: &[0x80, 0xe1, 0x03, 0xe8, 0xa9, 0x69, 0x40, 0x02, 0x48, 0x85, 0xc0], what: "buffer memory allocated" };
/// Where the call is in [`ALLOCATION`]'s bytes, and what it calls.
pub const CALL_AT: usize = 0x6dce2;
pub const ALLOCATOR: usize = 0x2474690;

/// `push rsi` / `push rbx` / `sub rsp, 0x28` (taken, 6 bytes) / `mov ebx, ecx`
/// / `mov rcx, rdx` / `mov rsi, rdx` / `call title+0x2472e80`.
pub const FREE: Site = Site { at: 0x1086b0, bytes: &[0x56, 0x53, 0x48, 0x83, 0xec, 0x28, 0x89, 0xcb, 0x48, 0x89, 0xd1, 0x48, 0x89, 0xd6, 0xe8], what: "buffer memory freed" };
/// The bytes of [`FREE`] the thunk runs in their place.
pub const FREE_TAKEN: usize = 6;

/// The build these are read in (`crate::own_resources`).
pub use crate::own_resources::{SIZE_OF_IMAGE, STAMP};

/// The thunk of the allocation at `to`: the stub calling `hook`, then
/// `test rax, rax` / `je` (to the title's allocator at `allocator`) / `ret`.
pub fn allocation_thunk(to: usize, hook: usize, allocator: usize) -> Option<Vec<u8>> {
    // The stub's own length is known only once made: made once to learn it.
    let probe = crate::buffer_hook::stub(to, hook, &[], to, false)?;
    let back = to + probe.len() - 5;
    let mut code = crate::buffer_hook::stub(to, hook, &[], back + 5, false)?;
    // The stub ends with a jump to `back + 5`, where the code below goes on:
    // it is the five bytes before it; dropped, nothing jumps there then.
    code.truncate(code.len() - 5);
    debug_assert_eq!(to + code.len(), back);
    code.extend([0x48, 0x85, 0xc0]); // test rax, rax
    code.extend([0x74, 0x01]); // je +1
    code.push(0xc3); // ret
    let at = to + code.len();
    code.extend(crate::console_insn::jump(at, allocator)?);
    Some(code)
}

/// The thunk of the free at `to`: `rdx` inside `[cell[0], cell[1])` calls
/// `hook` and returns; outside, `taken` and a jump to `back`.
pub fn free_thunk(to: usize, hook: usize, cell: usize, taken: &[u8], back: usize) -> Option<Vec<u8>> {
    let mut code = vec![0x48, 0xb8]; // mov rax, cell
    code.extend((cell as u64).to_le_bytes());
    code.extend([0x48, 0x3b, 0x10]); // cmp rdx, [rax]
    let below = code.len();
    code.extend([0x0f, 0x82, 0, 0, 0, 0]); // jb outside
    code.extend([0x48, 0x3b, 0x50, 0x08]); // cmp rdx, [rax+8]
    let above = code.len();
    code.extend([0x0f, 0x83, 0, 0, 0, 0]); // jae outside
    let stub_at = to + code.len();
    let probe = crate::buffer_hook::stub(stub_at, hook, &[], stub_at, false)?;
    let ret_at = stub_at + probe.len();
    code.extend(crate::buffer_hook::stub(stub_at, hook, &[], ret_at, false)?);
    // The stub jumps to the `ret` right behind it.
    code.push(0xc3);
    let outside = code.len();
    for at in [below, above] {
        let rel = i32::try_from(outside as i64 - (at as i64 + 6)).ok()?;
        code[at + 2..at + 6].copy_from_slice(&rel.to_le_bytes());
    }
    code.extend(taken);
    let at = to + code.len();
    code.extend(crate::console_insn::jump(at, back)?);
    Some(code)
}

/// Whether both places hold their bytes in the image whose bytes
/// `read(offset, len)` gives, of `size` bytes, and the image is the build's.
pub fn check(size: usize, read: &dyn Fn(usize, usize) -> Option<Vec<u8>>) -> Result<(), String> {
    let header = read(0, 0x400).ok_or("the image's header cannot be read")?;
    match crate::own_resources::identity_of(&header) {
        Some((stamp, image)) if stamp == STAMP && image == SIZE_OF_IMAGE && image as usize == size => {}
        Some((stamp, image)) => return Err(format!("another image: TimeDateStamp {stamp:#x} SizeOfImage {image:#x}, not {STAMP:#x} / {SIZE_OF_IMAGE:#x}")),
        None => return Err("the image's header is not a PE header".into()),
    }
    for site in [ALLOCATION, FREE] {
        if read(site.at, site.bytes.len()).as_deref() != Some(site.bytes) {
            return Err(format!("title+{:#x} ({}): the bytes there are not the ones expected", site.at, site.what));
        }
    }
    let call = read(CALL_AT, 5).unwrap_or_default();
    if crate::own_resources::call_target(CALL_AT, &call) != Some(ALLOCATOR) {
        return Err(format!("title+{CALL_AT:#x}: no call of title+{ALLOCATOR:#x} there"));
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
    // SAFETY: the page is made writable for these bytes and put back.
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

/// Checks the image of `size` bytes at `base` and patches both places, or
/// neither. `allocating` and `freeing` are `extern "system" fn(*const [usize;
/// 15], usize)`; `allocating` writes the memory it gives into the kept `rax`
/// (index 14 of `crate::buffer_hook::KEPT`), 0 for none. `cell` is two `u64`
/// of the layer's, the range of its memory.
///
/// # Safety
/// `base` is the mapped image, nothing of which runs yet; the hooks and the
/// cell stay for the life of the process.
pub unsafe fn apply(base: usize, size: usize, allocating: usize, freeing: usize, cell: usize) -> Result<(), String> {
    let read = |offset: usize, len: usize| -> Option<Vec<u8>> {
        // SAFETY: inside the mapped image (checked against its size).
        (offset.checked_add(len)? <= size).then(|| unsafe { std::slice::from_raw_parts((base + offset) as *const u8, len) }.to_vec())
    };
    let outcome = (|| {
        check(size, &read)?;
        if allocating == 0 || freeing == 0 || cell == 0 {
            return Err("a hook of the layer is missing".to_owned());
        }
        let call_at = base + CALL_AT;
        let to = crate::console_insn::near(call_at).ok_or("no room for code near the title's")?;
        let alloc = allocation_thunk(to, allocating, base + ALLOCATOR).ok_or("the allocation's thunk is out of reach")?;
        let free_at = to + alloc.len().next_multiple_of(16);
        let free_back = base + FREE.at + FREE_TAKEN;
        let free = free_thunk(free_at, freeing, cell, &FREE.bytes[..FREE_TAKEN], free_back).ok_or("the free's thunk is out of reach")?;
        let call = crate::own_resources::call_to(call_at, to).ok_or("the thunk is out of reach of the call")?;
        let jump = crate::console_insn::jump(base + FREE.at, free_at).ok_or("the free's thunk is out of reach")?;
        // SAFETY: our own fresh code memory of 64 KiB; nothing runs it yet.
        unsafe {
            std::ptr::copy_nonoverlapping(alloc.as_ptr(), to as *mut u8, alloc.len());
            std::ptr::copy_nonoverlapping(free.as_ptr(), free_at as *mut u8, free.len());
        }
        // SAFETY: the call checked above; nothing runs yet.
        if !unsafe { write_code(call_at, &call) } {
            return Err("Windows would not make the allocation's call writable".into());
        }
        let mut entry = [0x90u8; FREE_TAKEN];
        entry[..5].copy_from_slice(&jump);
        // SAFETY: the free's first bytes, checked above; nothing runs yet.
        if !unsafe { write_code(base + FREE.at, &entry) } {
            // SAFETY: the call's own bytes back.
            unsafe { write_code(call_at, &ALLOCATION.bytes[3..8]) };
            return Err("Windows would not make the free's first bytes writable; the allocation's call is taken back".into());
        }
        Ok(())
    })();
    match &outcome {
        Ok(()) => tracing::info!("card UA buffers: the title's buffer memory allocation (title+0x6dce2) and its free (title+0x1086b0) go through the layer (VICTORY_CARD_UA)"),
        Err(why) => tracing::warn!(why = why.as_str(), "card UA buffers: nothing patched (VICTORY_CARD_UA)"),
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};

    fn file_reader() -> Option<impl Fn(usize, usize) -> Option<Vec<u8>>> {
        let path = std::env::var("VICTORY_TITLE_EXE").unwrap_or_else(|_| "C:/Users/Liam/Downloads/GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe".into());
        let file = std::fs::read(&path).ok()?;
        Some(move |offset: usize, len: usize| -> Option<Vec<u8>> {
            let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
            let pe = word(0x3c);
            let sections = u16::from_le_bytes([file[pe + 6], file[pe + 7]]) as usize;
            let table_at = pe + 0x18 + u16::from_le_bytes([file[pe + 0x14], file[pe + 0x15]]) as usize;
            let at = if offset < 0x1000 {
                offset
            } else {
                (0..sections)
                    .map(|i| {
                        let s = table_at + 40 * i;
                        (word(s + 12), word(s + 8).max(word(s + 16)), word(s + 20))
                    })
                    .find(|&(va, n, _)| offset >= va && offset + len <= va + n)
                    .map(|(va, _, raw)| raw + offset - va)?
            };
            file.get(at..at + len).map(<[u8]>::to_vec)
        })
    }

    /// Both places against the build's own file, if it is on this machine:
    /// read only, nothing kept.
    #[test]
    fn the_places_hold_for_the_build_s_file() {
        let Some(read) = file_reader() else {
            eprintln!("skipped: the build's file is not here");
            return;
        };
        assert_eq!(check(SIZE_OF_IMAGE as usize, &read), Ok(()));
        assert!(check(SIZE_OF_IMAGE as usize + 0x1000, &read).unwrap_err().contains("another image"));
    }

    /// The six bytes taken are whole instructions that read no address of
    /// their own; the call is one `e8` to the allocator.
    #[test]
    fn the_bytes_taken_stand_anywhere() {
        // push rsi / push rbx / sub rsp, 0x28 (1+1+4); mov ebx, ecx follows.
        assert_eq!(&FREE.bytes[..FREE_TAKEN], &[0x56, 0x53, 0x48, 0x83, 0xec, 0x28]);
        assert_eq!(&FREE.bytes[FREE_TAKEN..FREE_TAKEN + 2], &[0x89, 0xcb]);
        assert_eq!(crate::own_resources::call_target(CALL_AT, &ALLOCATION.bytes[3..8]), Some(ALLOCATOR));
    }

    static SEEN: AtomicUsize = AtomicUsize::new(0);
    static GIVE: AtomicUsize = AtomicUsize::new(0);
    static FREED: AtomicUsize = AtomicUsize::new(0);

    extern "system" fn allocating(kept: *const [usize; 15], _stack: usize) {
        // SAFETY: the stub's kept registers.
        let kept = unsafe { &mut *(kept as *mut [usize; 15]) };
        SEEN.store(kept[11], Relaxed); // r8: the bytes
        kept[14] = GIVE.load(Relaxed);
    }

    extern "system" fn freeing(kept: *const [usize; 15], _stack: usize) {
        // SAFETY: the stub's kept registers.
        FREED.store(unsafe { (*kept)[12] }, Relaxed); // rdx
    }

    /// The thunks run: the allocation's gives the hook's memory, or the
    /// title's allocator's with the arguments as they came; the free's calls
    /// the hook inside the range and runs the taken bytes outside it.
    #[test]
    fn the_thunks_run() {
        // SAFETY: fresh executable memory of ours, run on this thread only.
        unsafe {
            let code = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(code, 0);
            // A stand-in allocator: `lea rax, [r8 + 0x1000]` / `ret`.
            let allocator = code + 0x8000;
            std::ptr::copy_nonoverlapping([0x49, 0x8d, 0x80, 0x00, 0x10, 0x00, 0x00, 0xc3].as_ptr(), allocator as *mut u8, 8);
            let thunk = allocation_thunk(code, allocating as *const () as usize, allocator).unwrap();
            std::ptr::copy_nonoverlapping(thunk.as_ptr(), code as *mut u8, thunk.len());
            let call: extern "system" fn(usize, usize, usize, usize) -> usize = std::mem::transmute(code);
            GIVE.store(0x1234_5000, Relaxed);
            assert_eq!(call(1, 2, 0x40, 0x10), 0x1234_5000);
            assert_eq!(SEEN.load(Relaxed), 0x40);
            GIVE.store(0, Relaxed);
            assert_eq!(call(1, 2, 0x40, 0x10), 0x1040, "the title's allocator, with its own arguments");

            // The free: a stand-in routine after the taken bytes, `add rsp,
            // 0x28` / `pop rbx` / `pop rsi` / `mov rax, rdx` / `ret`.
            let routine_rest = code + 0x9000;
            std::ptr::copy_nonoverlapping([0x48, 0x83, 0xc4, 0x28, 0x5b, 0x5e, 0x48, 0x89, 0xd0, 0xc3].as_ptr(), routine_rest as *mut u8, 10);
            let cell: &'static mut [u64; 2] = Box::leak(Box::new([0x7000_0000, 0x7100_0000]));
            let free_at = code + 0x4000;
            let thunk = free_thunk(free_at, freeing as *const () as usize, cell.as_ptr() as usize, &FREE.bytes[..FREE_TAKEN], routine_rest).unwrap();
            std::ptr::copy_nonoverlapping(thunk.as_ptr(), free_at as *mut u8, thunk.len());
            let free: extern "system" fn(usize, usize) -> usize = std::mem::transmute(free_at);
            FREED.store(0, Relaxed);
            free(4, 0x7000_0100);
            assert_eq!(FREED.load(Relaxed), 0x7000_0100, "inside: the hook");
            FREED.store(0, Relaxed);
            assert_eq!(free(4, 0x6fff_ff00), 0x6fff_ff00, "outside: the routine, with rdx as it came");
            assert_eq!(free(4, 0x7100_0000), 0x7100_0000, "the range's end is outside");
            assert_eq!(FREED.load(Relaxed), 0);
            cell[1] = 0;
            free(4, 0x7000_0100);
            assert_eq!(FREED.load(Relaxed), 0, "no range: nothing is ours");
            VirtualFree(code as *mut _, 0, MEM_RELEASE);
        }
    }
}
