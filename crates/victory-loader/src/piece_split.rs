//! Processor-part pieces on pages of their own (`victory_gpu::piecesplit`,
//! `VICTORY_PIECE_SPLIT`): three places of the title's piece allocator.
//!
//! Read in the image of build 1.0.2.1 (notes `re_notes/ownres.md` 14.3 and
//! 18.2):
//!
//! - title+0x52384c0(heap `rcx`, bytes `dx`, kind `r8b`) is called only by
//!   the chunk allocator (title+0x14c73b), under its lock (title+0x71bfad8),
//!   with `r8b = 0` for the parts of the first count (the processor's) and 1
//!   for the others (the card's). At title+0x52384d0 (`mov edx, r8d` / `add
//!   r14d, 0xfff`, 10 bytes, taken) the kind is still in `r8b`: the layer
//!   notes it for this thread ([`KIND`]).
//! - title+0x5238590(units `ecx`, kind `dl`), called only from title+0x52384e2,
//!   picks a page from the lists of pages by free units
//!   (`[title+0x71bfb08] + 0x74 + 4 * units`, 16 heads, link in record bits
//!   41-61, `0x1fffff` none). At title+0x52385b6 (`test dl, dl` / `jne`, 8
//!   bytes) the two kinds part: kind 0 takes the first list's head, the other
//!   walks for a page whose record has bit 63 (mapped on the card's side).
//!   [`WALK`] goes to the layer's thunk instead: the layer picks and unlinks
//!   the page, and the thunk goes on where both paths meet (title+0x52385fe,
//!   with `rbx = rdi =` the page and `eax = -1`, as both paths have them), or,
//!   with none, to the routine's way out with `eax = -1` (title+0x52386be),
//!   which sends title+0x52384c0 to a new page.
//! - At title+0x5238566 (`mov rcx, rsi` / `xor edx, edx`, 5 bytes, taken) a
//!   new page has just been put into the lists (title+0x3ab6e0) and is about
//!   to be mapped (operation 0, both sides, left as it is); `ebx` is the page.
//!   The layer notes whose page it is by the kind of the piece it is for.

pub use crate::buffer_hook::Entry;
pub use crate::descriptor_sites::Hooked;

/// `mov edx, r8d` / `add r14d, 0xfff` (taken, 10 bytes) / `mov edi, r14d`.
/// Four pushes and `sub rsp, 0x28` after the call: the stack is even.
pub const KIND: Entry = Entry {
    at: 0x52384d0,
    bytes: &[0x44, 0x89, 0xc2, 0x41, 0x81, 0xc6, 0xff, 0x0f, 0x00, 0x00, 0x44, 0x89, 0xf7],
    taken: 10,
    what: "piece allocation: its kind",
    even: true,
};

/// `mov rcx, rsi` / `xor edx, edx` (taken, 5 bytes) / `shl rdi, 0x10`.
pub const NEW_PAGE: Entry = Entry { at: 0x5238566, bytes: &[0x48, 0x89, 0xf1, 0x31, 0xd2, 0x48, 0xc1, 0xe7, 0x10], taken: 5, what: "piece allocation: a new page", even: true };

/// `mov r8d, ecx` / `test dl, dl` / `jne title+0x52386cd`; the place is the
/// `test` (title+0x52385b6), 8 bytes replaced.
pub const WALK_AT: usize = 0x52385b6;
pub const WALK_BYTES: &[u8] = &[0x41, 0x89, 0xc8, 0x84, 0xd2, 0x0f, 0x85, 0x0f, 0x01, 0x00, 0x00];
/// Where [`WALK_BYTES`] begin (the `mov r8d, ecx` before the place).
pub const WALK_CHECK_AT: usize = 0x52385b3;
pub const WALK_LEN: usize = 8;
/// Where both paths meet (`mov r14, [rip+...]`), and the way out (`add rsp, 0x20`).
pub const MEET: usize = 0x52385fe;
pub const MEET_BYTES: &[u8] = &[0x4c, 0x8b, 0x35, 0x03, 0x75, 0xf8, 0x01];
pub const OUT: usize = 0x52386be;
pub const OUT_BYTES: &[u8] = &[0x48, 0x83, 0xc4, 0x20];
/// The stack at title+0x52385b6: seven pushes and `sub rsp, 0x20`: even.
const WALK_EVEN: bool = true;

/// The image offsets of the allocator's globals the layer reads: the record
/// table's pointer (the list heads lie at +0x74 of it), the pages' bytes in
/// use and their limit (title+0x5238518 compares them).
pub const RECORDS: usize = 0x71bfb08;
pub const HEADS: usize = RECORDS + 0x74;
pub const USED: usize = 0x98d26d8;
pub const LIMIT: usize = 0x9c3e060;

/// The walk's thunk at `to`: the stub calling `hook` (which writes the page
/// into the kept `rbx` and `rdi` and 1 into the kept `r11`, or 0 into `r11`),
/// then `mov eax, -1` / `test r11, r11` / `jz` the way out / `jmp meet`.
pub fn walk_thunk(to: usize, hook: usize, meet: usize, out: usize) -> Option<Vec<u8>> {
    let probe = crate::buffer_hook::stub(to, hook, &[], to, WALK_EVEN)?;
    let mut code = crate::buffer_hook::stub(to, hook, &[], to + probe.len(), WALK_EVEN)?;
    // (The stub's jump to the next byte: dropped.)
    code.truncate(code.len() - 5);
    code.extend([0xb8, 0xff, 0xff, 0xff, 0xff]); // mov eax, -1
    code.extend([0x4d, 0x85, 0xdb]); // test r11, r11
    code.extend([0x74, 0x05]); // jz +5
    let at = to + code.len();
    code.extend(crate::console_insn::jump(at, meet)?);
    let at = to + code.len();
    code.extend(crate::console_insn::jump(at, out)?);
    Some(code)
}

/// Whether every place holds its bytes in the image (`read(offset, len)`) of
/// `size` bytes, and it is the build's.
pub fn check(size: usize, read: &dyn Fn(usize, usize) -> Option<Vec<u8>>) -> Result<(), String> {
    use crate::own_resources::{SIZE_OF_IMAGE, STAMP, identity_of};
    let header = read(0, 0x400).ok_or("the image's header cannot be read")?;
    match identity_of(&header) {
        Some((stamp, image)) if stamp == STAMP && image == SIZE_OF_IMAGE && image as usize == size => {}
        Some((stamp, image)) => return Err(format!("another image: TimeDateStamp {stamp:#x} SizeOfImage {image:#x}")),
        None => return Err("the image's header is not a PE header".into()),
    }
    for (at, bytes, what) in [
        (KIND.at, KIND.bytes, KIND.what),
        (NEW_PAGE.at, NEW_PAGE.bytes, NEW_PAGE.what),
        (WALK_CHECK_AT, WALK_BYTES, "piece allocation: the kinds part"),
        (MEET, MEET_BYTES, "piece allocation: the paths meet"),
        (OUT, OUT_BYTES, "piece allocation: its way out"),
    ] {
        if read(at, bytes.len()).as_deref() != Some(bytes) {
            return Err(format!("title+{at:#x} ({what}): the bytes there are not the ones expected"));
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

/// Checks the image of `size` bytes at `base` and patches the three places,
/// or none (a later one that cannot be made takes back the earlier ones).
/// The hooks are `extern "system" fn(*const [usize; 15], usize)`.
///
/// # Safety
/// `base` is the mapped image, nothing of which runs yet; the hooks stay
/// loaded.
pub unsafe fn apply(base: usize, size: usize, kind: usize, walk: usize, new_page: usize) -> Result<(), String> {
    let read = |offset: usize, len: usize| -> Option<Vec<u8>> {
        // SAFETY: inside the mapped image (checked against its size).
        (offset.checked_add(len)? <= size).then(|| unsafe { std::slice::from_raw_parts((base + offset) as *const u8, len) }.to_vec())
    };
    let outcome = (|| {
        check(size, &read)?;
        if kind == 0 || walk == 0 || new_page == 0 {
            return Err("a hook of the layer is missing".to_owned());
        }
        let mut made: Vec<(usize, Vec<u8>)> = Vec::new();
        let undo = |made: &[(usize, Vec<u8>)]| {
            for (at, bytes) in made.iter().rev() {
                // SAFETY: the same place, its own bytes back; nothing runs yet.
                unsafe { write_code(base + at, bytes) };
            }
        };
        for (entry, hook) in [(&KIND, kind), (&NEW_PAGE, new_page)] {
            // SAFETY: as this function's.
            let done = unsafe { crate::buffer_hook::patch(base, size, hook, entry) };
            if done != Hooked::Done {
                undo(&made);
                return Err(format!("title+{:#x} ({}) could not be patched: {done:?}; nothing is", entry.at, entry.what));
            }
            made.push((entry.at, entry.bytes[..entry.taken].to_vec()));
        }
        let at = base + WALK_AT;
        let thunk = crate::console_insn::near(at).and_then(|to| walk_thunk(to, walk, base + MEET, base + OUT).map(|code| (to, code)));
        let Some((to, code)) = thunk else {
            undo(&made);
            return Err("no room for the walk's thunk near the title's code; nothing is patched".into());
        };
        let Some(jump) = crate::console_insn::jump(at, to) else {
            undo(&made);
            return Err("the walk's thunk is out of reach; nothing is patched".into());
        };
        // SAFETY: our own fresh code memory of 64 KiB; nothing runs it yet.
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), to as *mut u8, code.len()) };
        let mut bytes = [0x90u8; WALK_LEN];
        bytes[..5].copy_from_slice(&jump);
        // SAFETY: the place checked above; nothing runs yet.
        if !unsafe { write_code(at, &bytes) } {
            undo(&made);
            return Err("Windows would not make the walk's place writable; nothing is patched".into());
        }
        Ok(())
    })();
    match &outcome {
        Ok(()) => tracing::info!("piece split: the title's piece allocator keeps processor-part pieces on pages of their own (VICTORY_PIECE_SPLIT)"),
        Err(why) => tracing::warn!(why = why.as_str(), "piece split: nothing patched (VICTORY_PIECE_SPLIT)"),
    }
    outcome
}

/// The title's flag that a tiled-heap allocation failed (title+0x98d26d0, one byte), and the three
/// stores that set it (read, `riprefs.py`): the chunk allocator's own check against the page limit
/// (title+0x14c6db in title+0x14c640), and two more in title+0x221c0c0 (+0x221c101) and
/// title+0x4f9a3d0 (+0x4f9a5dc). Each is `mov byte [rip+disp32], 1`, 7 bytes, one instruction
/// nothing jumps into; title+0x220ffbd and +0x2279a60 clear it. The bytes are each store and the
/// two after it.
pub const FAILED_FLAG: usize = 0x98d26d0;
pub const FAILED_AT: [(usize, &[u8]); 3] = [
    (0x14c6db, &[0xc6, 0x05, 0xee, 0x5f, 0x78, 0x09, 0x01, 0x31, 0xf6]),
    (0x221c101, &[0xc6, 0x05, 0xc8, 0x65, 0x6b, 0x07, 0x01, 0x48, 0x39]),
    (0x4f9a5dc, &[0xc6, 0x05, 0xed, 0x80, 0x93, 0x04, 0x01, 0x31, 0xc0]),
];
const FAILED_LEN: usize = 7;

/// A stub that does the store at `flag` and counts it in the `u64` at `counter`, flags and `rax`
/// kept, then jumps to `back`: `pushfq` / `push rax` / `mov rax, flag` / `mov byte [rax], 1` /
/// `mov rax, counter` / `lock inc qword [rax]` / `pop rax` / `popfq` / `jmp back`.
pub fn failed_stub(to: usize, flag: usize, counter: usize, back: usize) -> Option<Vec<u8>> {
    let mut code = vec![0x9c, 0x50, 0x48, 0xb8];
    code.extend((flag as u64).to_le_bytes());
    code.extend([0xc6, 0x00, 0x01]);
    code.extend([0x48, 0xb8]);
    code.extend((counter as u64).to_le_bytes());
    code.extend([0xf0, 0x48, 0xff, 0x00, 0x58, 0x9d]);
    let at = to + code.len();
    code.extend(crate::console_insn::jump(at, back)?);
    Some(code)
}

/// Points the three stores of the failure flag at stubs that count them into `counts` (three
/// `u64`), each only if its bytes are the ones expected (a store whose bytes differ is left and
/// said). How many were patched.
///
/// # Safety
/// `base` is the mapped image, nothing of which runs yet; `counts` stays for the process's life.
pub unsafe fn apply_failures(base: usize, size: usize, counts: usize) -> usize {
    let mut done = 0;
    for (i, &(at, bytes)) in FAILED_AT.iter().enumerate() {
        // SAFETY: inside the mapped image (checked against its size).
        let there = (at + bytes.len() <= size).then(|| unsafe { std::slice::from_raw_parts((base + at) as *const u8, bytes.len()) });
        if there != Some(bytes) {
            tracing::warn!(site = format_args!("{at:#x}"), "piece split: a store of the failure flag is not as expected; not counted");
            continue;
        }
        let Some(to) = crate::console_insn::near(base + at) else {
            continue;
        };
        let (Some(stub), Some(jump)) = (failed_stub(to, base + FAILED_FLAG, counts + 8 * i, base + at + FAILED_LEN), crate::console_insn::jump(base + at, to)) else {
            continue;
        };
        // SAFETY: our own fresh code memory; then the store, checked above; nothing runs yet.
        unsafe { std::ptr::copy_nonoverlapping(stub.as_ptr(), to as *mut u8, stub.len()) };
        let mut patch = [0x90u8; FAILED_LEN];
        patch[..5].copy_from_slice(&jump);
        // SAFETY: as above.
        if unsafe { write_code(base + at, &patch) } {
            done += 1;
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};

    #[test]
    fn the_places_hold_for_the_build_s_file() {
        let path = std::env::var("VICTORY_TITLE_EXE").unwrap_or_else(|_| "C:/Users/Liam/Downloads/GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe".into());
        let Ok(file) = std::fs::read(&path) else {
            eprintln!("skipped: {path} is not here");
            return;
        };
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let pe = word(0x3c);
        let sections = u16::from_le_bytes([file[pe + 6], file[pe + 7]]) as usize;
        let table_at = pe + 0x18 + u16::from_le_bytes([file[pe + 0x14], file[pe + 0x15]]) as usize;
        let read = |offset: usize, len: usize| -> Option<Vec<u8>> {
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
        };
        assert_eq!(check(crate::own_resources::SIZE_OF_IMAGE as usize, &read), Ok(()));
        // The jne at the place goes where the card's walk begins.
        assert_eq!(WALK_AT + WALK_LEN + i32::from_le_bytes([WALK_BYTES[7], WALK_BYTES[8], WALK_BYTES[9], WALK_BYTES[10]]) as usize, 0x52386cd);
    }

    #[test]
    fn the_bytes_taken_stand_anywhere() {
        // mov edx, r8d (3) / add r14d, 0xfff (7).
        assert_eq!(&KIND.bytes[..3], &[0x44, 0x89, 0xc2]);
        assert_eq!(&KIND.bytes[3..10], &[0x41, 0x81, 0xc6, 0xff, 0x0f, 0, 0]);
        // mov rcx, rsi (3) / xor edx, edx (2).
        assert_eq!(&NEW_PAGE.bytes[..5], &[0x48, 0x89, 0xf1, 0x31, 0xd2]);
        assert!(KIND.even && NEW_PAGE.even);
    }

    /// The failure stub sets the flag, counts once, and leaves the flags and `rax` as they were.
    #[test]
    fn the_failure_stub_stores_counts_and_keeps_flags() {
        // SAFETY: fresh executable memory of ours, run on this thread only.
        unsafe {
            let code = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(code, 0);
            let flag: &'static mut u8 = Box::leak(Box::new(0u8));
            let count: &'static mut u64 = Box::leak(Box::new(0u64));
            // The routine: mov rax, 0x1234 / stc / jmp stub; back: setc dl / movzx edx, dl /
            // shl rax, 8 / or rax, rdx / ret.
            let routine = code + 0x1000;
            let back = code + 0x2000;
            let mut r = vec![0x48, 0xc7, 0xc0, 0x34, 0x12, 0, 0, 0xf9];
            let jump_at = routine + r.len();
            let stub_at = code + 0x3000;
            r.extend(crate::console_insn::jump(jump_at, stub_at).unwrap());
            std::ptr::copy_nonoverlapping(r.as_ptr(), routine as *mut u8, r.len());
            let b = [0x0f, 0x92, 0xc2, 0x0f, 0xb6, 0xd2, 0x48, 0xc1, 0xe0, 0x08, 0x48, 0x09, 0xd0, 0xc3];
            std::ptr::copy_nonoverlapping(b.as_ptr(), back as *mut u8, b.len());
            let stub = failed_stub(stub_at, flag as *mut u8 as usize, count as *mut u64 as usize, back).unwrap();
            std::ptr::copy_nonoverlapping(stub.as_ptr(), stub_at as *mut u8, stub.len());
            let call: extern "system" fn() -> u64 = std::mem::transmute(routine);
            assert_eq!(call(), 0x1234 << 8 | 1, "rax and the carry as they were");
            assert_eq!((std::ptr::read_volatile(flag), std::ptr::read_volatile(count)), (1, 1));
            call();
            assert_eq!(std::ptr::read_volatile(count), 2);
            VirtualFree(code as *mut _, 0, MEM_RELEASE);
        }
    }

    #[test]
    fn the_failure_stores_hold_for_the_build_s_file() {
        let path = std::env::var("VICTORY_TITLE_EXE").unwrap_or_else(|_| "C:/Users/Liam/Downloads/GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe".into());
        let Ok(file) = std::fs::read(&path) else {
            eprintln!("skipped: {path} is not here");
            return;
        };
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let pe = word(0x3c);
        let sections = u16::from_le_bytes([file[pe + 6], file[pe + 7]]) as usize;
        let table_at = pe + 0x18 + u16::from_le_bytes([file[pe + 0x14], file[pe + 0x15]]) as usize;
        for &(at, bytes) in &FAILED_AT {
            let raw = (0..sections)
                .map(|i| {
                    let s = table_at + 40 * i;
                    (word(s + 12), word(s + 8).max(word(s + 16)), word(s + 20))
                })
                .find(|&(va, n, _)| at >= va && at + bytes.len() <= va + n)
                .map(|(va, _, raw)| raw + at - va)
                .unwrap();
            assert_eq!(&file[raw..raw + bytes.len()], bytes, "title+{at:#x}");
            // The store's own target is the flag.
            let disp = i32::from_le_bytes(bytes[2..6].try_into().unwrap());
            assert_eq!((at + FAILED_LEN).wrapping_add_signed(disp as isize), FAILED_FLAG);
        }
    }

    static ANSWER: AtomicUsize = AtomicUsize::new(0);

    extern "system" fn walking(kept: *const [usize; 15], _stack: usize) {
        // SAFETY: the stub's kept registers.
        let kept = unsafe { &mut *(kept as *mut [usize; 15]) };
        let page = ANSWER.load(Relaxed);
        kept[8] = usize::from(page != 0); // r11
        kept[7] = page; // rbx
        kept[4] = page; // rdi
    }

    /// The thunk goes to the meeting place with the page in `rbx` and `rdi`
    /// and `eax = -1`, or to the way out with `eax = -1`.
    #[test]
    fn the_walk_thunk_runs() {
        // SAFETY: fresh executable memory of ours, run on this thread only.
        unsafe {
            let code = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(code, 0);
            // A stand-in routine around the place: it pushes as the title's
            // does (seven registers, sub rsp, 0x20) and jumps to the thunk;
            // the meeting place returns (rbx << 32 | eax), the way out eax.
            let meet = code + 0x8000;
            let out = code + 0x9000;
            // meet: mov rdx, rbx / shl rdx, 32 / mov eax, eax / or rax, rdx /
            // add rsp, 0x20 / the seven pops / ret.
            let tail = [0x5b, 0x5d, 0x5f, 0x5e, 0x41, 0x5c, 0x41, 0x5e, 0x41, 0x5f, 0xc3];
            let mut m = vec![0x48, 0x89, 0xda, 0x48, 0xc1, 0xe2, 0x20, 0x89, 0xc0, 0x48, 0x09, 0xd0, 0x48, 0x83, 0xc4, 0x20];
            m.extend(tail);
            std::ptr::copy_nonoverlapping(m.as_ptr(), meet as *mut u8, m.len());
            let mut o = vec![0x48, 0x83, 0xc4, 0x20];
            o.extend(tail);
            std::ptr::copy_nonoverlapping(o.as_ptr(), out as *mut u8, o.len());
            let thunk_at = code;
            let thunk = walk_thunk(thunk_at, walking as *const () as usize, meet, out).unwrap();
            std::ptr::copy_nonoverlapping(thunk.as_ptr(), thunk_at as *mut u8, thunk.len());
            // The routine: push rbx, rbp, rdi, rsi, r12, r14, r15 / sub rsp, 0x20 / jmp thunk.
            let routine = code + 0xa000;
            let mut r = vec![0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x20];
            let jump_at = routine + r.len();
            r.extend(crate::console_insn::jump(jump_at, thunk_at).unwrap());
            std::ptr::copy_nonoverlapping(r.as_ptr(), routine as *mut u8, r.len());
            let call: extern "system" fn() -> u64 = std::mem::transmute(routine);
            ANSWER.store(0x1234, Relaxed);
            assert_eq!(call(), 0x1234_u64 << 32 | 0xffff_ffff, "the page in rbx, eax = -1");
            ANSWER.store(0, Relaxed);
            assert_eq!(call() as u32, u32::MAX, "none: the way out with eax = -1");
            VirtualFree(code as *mut _, 0, MEM_RELEASE);
        }
    }
}
