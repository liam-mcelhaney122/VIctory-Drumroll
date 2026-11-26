//! The title's buffer lock and unlock: where they are, and the patches that
//! make each call the layer first (`victory_gpu::port_locks`, the lock
//! census, `VICTORY_LOCK_CENSUS=1`).
//!
//! Read in the title's image (build 1.0.2.1; `tools/title/dis.py`,
//! `tools/title/callers.py`):
//!
//! - title+0x5121690 is the lock: its one argument is a record of 0x40 bytes
//!   whose field at +0x30 is the title's description of the buffer. For a
//!   buffer with a resource (the description's field at +0x20) it calls the
//!   resource's method at +0x40 (`Map`) with a read range of the whole
//!   buffer and the record itself as the place for the pointer, and then
//!   writes the buffer's bytes at +0x18 and the resource at +0x10; for one
//!   without it writes the address from the description at +0 and 0 at
//!   +0x10. 24 direct calls, and the jump that ends the rotating lock at
//!   title+0x5121550 (which picks one of the two or three buffers of a set by
//!   the frame and is what title+0x4db7900, with 92 direct calls, jumps to).
//! - title+0x4e8abe0 is the unlock: it returns at once if the record's field
//!   at +0x10 is 0, else jumps to that resource's method at +0x48 (`Unmap`)
//!   with the subresource from +0x38 and the range at +0x20 (null if the
//!   field at +0x28 is 0). 23 direct calls, and the jump at title+0x4e8abd0
//!   with 115.
//!
//! Each patch takes instructions of the routine (whole ones, that read no
//! address of their own, and that no jump of the routine lands inside of)
//! away to a stub near it and leaves a jump to the stub in their place. The
//! stub calls the layer, does the instructions taken away and jumps back
//! behind them; the routine goes on as before.
//!
//! - The unlock is taken where it begins: the layer gets the record (`rcx`,
//!   kept across the call; the routine reads no other register before it
//!   writes it) and the routine's return address.
//! - The lock is taken where it ends, at title+0x512172c, the one place all
//!   its ways out come to (`add rsp, 0x6f8`, then the pops and `ret`): there
//!   the record is filled (`rsi` holds it) and `al` says whether the lock
//!   succeeded. The layer gets both; `rax` is kept across the call.

pub use crate::descriptor_sites::Hooked;

/// The beginning of a routine of the title's: its place, the bytes there, and
/// how many of them (whole instructions) go to the stub.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    pub at: usize,
    pub bytes: &'static [u8],
    pub taken: usize,
    pub what: &'static str,
    /// Whether it is the routine's way out ([`LOCK`]) and not its beginning.
    pub out: bool,
}

/// `mov r8, rcx` / `mov rcx, [rcx+0x10]` (taken) / `test rcx, rcx` / `jne +1`
/// / `ret`.
pub const UNLOCK: Entry =
    Entry { at: 0x4e8abe0, bytes: &[0x49, 0x89, 0xc8, 0x48, 0x8b, 0x49, 0x10, 0x48, 0x85, 0xc9, 0x75, 0x01, 0xc3], taken: 7, what: "unlock", out: false };

/// The lock's way out: `add rsp, 0x6f8` (taken) / `pop rbx` / `pop rbp` /
/// `pop rdi` / `pop rsi` / `pop r12` / `pop r13` / `pop r14` / `pop r15` /
/// `ret`. (The routine begins at title+0x5121690 with those eight pushes and
/// `sub rsp, 0x6f8`: the stack is even here.)
pub const LOCK: Entry = Entry {
    at: 0x512172c,
    bytes: &[0x48, 0x81, 0xc4, 0xf8, 0x06, 0x00, 0x00, 0x5b, 0x5d, 0x5f, 0x5e, 0x41, 0x5c, 0x41, 0x5d, 0x41, 0x5e, 0x41, 0x5f, 0xc3],
    taken: 7,
    what: "lock",
    out: true,
};

/// The stub at `to` for instructions `taken` of a routine which goes on at
/// `back`. For a beginning: `hook(rcx as it came, the routine's return
/// address)` is called and `rcx` kept. For a way out (`out`, the stack
/// even): `hook(rsi, al)` is called and `rax` kept. Then the instructions,
/// then the jump back.
fn stub(to: usize, hook: usize, taken: &[u8], back: usize, out: bool) -> Option<Vec<u8>> {
    let mut code = if out {
        vec![
            0x50, // push rax
            0x48, 0x83, 0xec, 0x28, // sub rsp, 0x28 (the stack is even again)
            0x48, 0x89, 0xf1, // mov rcx, rsi
            0x0f, 0xb6, 0xd0, // movzx edx, al
            0x48, 0xb8, // mov rax, hook
        ]
    } else {
        vec![
            0x51, // push rcx (the stack is even again)
            0x48, 0x83, 0xec, 0x20, // sub rsp, 0x20
            0x48, 0x8b, 0x54, 0x24, 0x28, // mov rdx, [rsp+0x28]: the return address
            0x48, 0xb8, // mov rax, hook
        ]
    };
    code.extend((hook as u64).to_le_bytes());
    code.extend([0xff, 0xd0]); // call rax
    if out {
        code.extend([0x48, 0x83, 0xc4, 0x28, 0x58]); // add rsp, 0x28 / pop rax
    } else {
        code.extend([0x48, 0x83, 0xc4, 0x20, 0x59]); // add rsp, 0x20 / pop rcx
    }
    code.extend(taken);
    let end = to + code.len();
    code.extend(crate::console_insn::jump(end, back)?);
    Some(code)
}

/// Makes the routine at `entry` of the image of `size` bytes at `base` call
/// `hook` first, if its bytes are the ones expected.
///
/// # Safety
/// `base` is the mapped image, nothing of which runs yet; `hook` is an
/// `extern "system" fn` of the two arguments the stub gives (see [`stub`])
/// that stays loaded.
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
        let (Some(body), Some(jump)) = (stub(to, hook, &entry.bytes[..entry.taken], at + entry.taken, entry.out), crate::console_insn::jump(at, to)) else {
            return Hooked::Failed("out of reach");
        };
        let mut old = 0;
        // SAFETY: our own code memory, which nothing runs yet; then the
        // routine's first bytes, whose page is made writable for them and put
        // back, and which nothing runs either.
        unsafe {
            std::ptr::copy_nonoverlapping(body.as_ptr(), to as *mut u8, body.len());
            if VirtualProtect(at as *const _, entry.taken, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
                return Hooked::Failed("Windows would not make it writable");
            }
            std::ptr::copy_nonoverlapping(jump.as_ptr(), at as *mut u8, 5);
            // (Never run: the stub jumps back behind them.)
            std::ptr::write_bytes((at + 5) as *mut u8, 0x90, entry.taken - 5);
            VirtualProtect(at as *const _, entry.taken, old, &mut old);
            FlushInstructionCache(GetCurrentProcess(), at as *const _, entry.taken);
        }
        Hooked::Done
    })();
    let offset = format_args!("{:#x}", entry.at);
    match done {
        Hooked::Done => tracing::info!(site = %offset, what = entry.what, "lock census: the title's routine at title+site tells the layer first (VICTORY_LOCK_CENSUS)"),
        Hooked::Differs => tracing::warn!(site = %offset, what = entry.what, "lock census: not patched, the title's bytes there are not the ones expected (another build?)"),
        Hooked::Failed(why) => tracing::warn!(site = %offset, what = entry.what, why, "lock census: not patched"),
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};

    /// What the entries say of the title's bytes: whole instructions are
    /// taken, five bytes or more, and none of them reads an address of its
    /// own (no ModRM of the `[rip+disp]` form, no relative branch).
    #[test]
    fn the_instructions_taken_are_whole_and_stand_anywhere() {
        // mov r8, rcx (3) / mov rcx, [rcx+0x10] (4).
        assert_eq!(&UNLOCK.bytes[..UNLOCK.taken], &[0x49, 0x89, 0xc8, 0x48, 0x8b, 0x49, 0x10]);
        assert_eq!(&UNLOCK.bytes[UNLOCK.taken..], &[0x48, 0x85, 0xc9, 0x75, 0x01, 0xc3], "test rcx, rcx / jne +1 / ret follow");
        // add rsp, 0x6f8.
        assert_eq!(&LOCK.bytes[..LOCK.taken], &[0x48, 0x81, 0xc4, 0xf8, 0x06, 0x00, 0x00]);
        assert_eq!(&LOCK.bytes[LOCK.taken..], &[0x5b, 0x5d, 0x5f, 0x5e, 0x41, 0x5c, 0x41, 0x5d, 0x41, 0x5e, 0x41, 0x5f, 0xc3], "the eight pops and ret follow");
        assert!(LOCK.out && !UNLOCK.out);
    }

    static SEEN: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
    extern "system" fn seen(record: usize, caller: usize) {
        SEEN[0].fetch_add(1, Relaxed);
        SEEN[1].store(record, Relaxed);
        SEEN[2].store(caller, Relaxed);
    }

    /// The unlock's own bytes, patched and run with a record that holds no
    /// resource (the routine returns at its `ret`): the hook is told the
    /// record and where the routine returns to. And a routine that ends as
    /// the lock does, with its stack as the lock has it there: the hook is
    /// told what `rsi` holds and the result, and the result comes back.
    #[test]
    fn a_patched_routine_tells_first_and_does_what_it_did() {
        // SAFETY: (all of the test) code of its own in memory of its own.
        unsafe {
            let image = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(image, 0);
            // At +0x100 the unlock; at +0x200 a routine with the lock's way
            // out: push rsi / push rdi / sub rsp, 0x6f8 / mov rsi, rcx /
            // mov eax, 0x5a01 / add rsp, 0x6f8 / pop rdi / pop rsi / ret.
            std::ptr::copy_nonoverlapping(UNLOCK.bytes.as_ptr(), (image + 0x100) as *mut u8, UNLOCK.bytes.len());
            let like_lock: &'static [u8] = &[
                0x56, 0x57, 0x48, 0x81, 0xec, 0xf8, 0x06, 0x00, 0x00, 0x48, 0x89, 0xce, 0xb8, 0x01, 0x5a, 0x00, 0x00, 0x48, 0x81, 0xc4, 0xf8, 0x06, 0x00, 0x00, 0x5f, 0x5e,
                0xc3,
            ];
            std::ptr::copy_nonoverlapping(like_lock.as_ptr(), (image + 0x200) as *mut u8, like_lock.len());
            let hook = seen as *const () as usize;
            // Other bytes: left alone.
            let other = Entry { at: 0x100, bytes: &[0x49, 0x89, 0xc8, 0x48, 0x8b, 0x49, 0x18, 0x48], taken: 7, what: "unlock", out: false };
            assert_eq!(apply(image, 0x1000, hook, &other), Hooked::Differs);
            assert_eq!(std::slice::from_raw_parts((image + 0x100) as *const u8, UNLOCK.bytes.len()), UNLOCK.bytes);
            assert!(matches!(apply(image, 0x104, hook, &Entry { at: 0x100, ..UNLOCK }), Hooked::Failed(_)), "past the image's end");

            assert_eq!(apply(image, 0x1000, hook, &Entry { at: 0x100, ..UNLOCK }), Hooked::Done);
            assert_eq!(*((image + 0x100) as *const u8), 0xe9);
            let record = [0usize; 8];
            let unlock: extern "system" fn(*const usize) = std::mem::transmute(image + 0x100);
            unlock(record.as_ptr());
            assert_eq!([SEEN[0].load(Relaxed), SEEN[1].load(Relaxed)], [1, record.as_ptr() as usize]);
            assert_ne!(SEEN[2].load(Relaxed), 0, "where it returns to");

            assert_eq!(apply(image, 0x1000, hook, &Entry { at: 0x200 + 17, bytes: &like_lock[17..], taken: 7, what: "lock", out: true }), Hooked::Done);
            let value = [0usize];
            let lock: extern "system" fn(*const usize) -> u32 = std::mem::transmute(image + 0x200);
            assert_eq!(lock(value.as_ptr()), 0x5a01, "the result comes back whole");
            assert_eq!([SEEN[0].load(Relaxed), SEEN[1].load(Relaxed), SEEN[2].load(Relaxed)], [2, value.as_ptr() as usize, 1], "what rsi held, and al");
        }
    }

    /// The stub: the call of the hook with the stack even, the instructions
    /// taken, the jump back.
    #[test]
    fn the_stub_calls_the_hook_and_goes_back() {
        let code = stub(0x7000_0000, 0x1122_3344_5566_7788, &UNLOCK.bytes[..UNLOCK.taken], 0x7100_0007, false).unwrap();
        assert_eq!(&code[..12], &[0x51, 0x48, 0x83, 0xec, 0x20, 0x48, 0x8b, 0x54, 0x24, 0x28, 0x48, 0xb8]);
        assert_eq!(&code[12..20], &0x1122_3344_5566_7788u64.to_le_bytes());
        assert_eq!(&code[20..27], &[0xff, 0xd0, 0x48, 0x83, 0xc4, 0x20, 0x59]);
        assert_eq!(&code[27..34], &UNLOCK.bytes[..7]);
        assert_eq!(code[34], 0xe9);
        let rel = i32::from_le_bytes([code[35], code[36], code[37], code[38]]);
        assert_eq!((0x7000_0000usize + 39).wrapping_add_signed(rel as isize), 0x7100_0007);
        assert!(stub(0x7000_0000, 1, &[], 0x1_7000_0000_0000, false).is_none(), "out of reach");
        // The way out: rax kept, rsi and al given.
        let code = stub(0x7000_0000, 0x1122_3344_5566_7788, &LOCK.bytes[..LOCK.taken], 0x7100_0007, true).unwrap();
        assert_eq!(&code[..13], &[0x50, 0x48, 0x83, 0xec, 0x28, 0x48, 0x89, 0xf1, 0x0f, 0xb6, 0xd0, 0x48, 0xb8]);
        assert_eq!(&code[21..28], &[0xff, 0xd0, 0x48, 0x83, 0xc4, 0x28, 0x58]);
        assert_eq!(&code[28..35], &LOCK.bytes[..7]);
        assert_eq!(code[35], 0xe9);
    }
}
