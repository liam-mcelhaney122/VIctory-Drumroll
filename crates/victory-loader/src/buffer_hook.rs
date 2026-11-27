//! The title's buffer objects, told to the layer where the title makes and
//! ends them (`victory_gpu::port_classes`, `VICTORY_PORT_CLASSES`).
//!
//! Read in the title's image (game_scarlett_master.exe 1.0.2.1, image
//! offsets; `tools/title/dis.py`, the notes are `re_notes/classes.md`):
//!
//! - title+0x6dc20 makes every buffer: `rcx` is the title's buffer object,
//!   `rdx` an optional initialiser (`[rdx]` data to copy in, `[rdx+8]` its
//!   bytes, `[rdx+0x10]` memory to use instead of allocating). It begins with
//!   six pushes and `sub rsp, 0x98` and has one way out, at title+0x6de4c
//!   (`mov eax, ebx` / `add rsp, 0x98` / the six pops / `ret`), which three
//!   jumps of the routine come to and none lands inside of: there `rsi` is
//!   the object, `bl` whether it was made, and the object holds its memory
//!   (+0x18). Buffers the title gives no resource object (title+0x55ac2b0
//!   says no: a vertex, index, constant or shader-resource buffer that is
//!   nothing else) come through here like the others and never reach the
//!   device, which is why the layer cannot learn of them there.
//! - title+0x4fafd60 is the buffer object's destructor (the two classes'
//!   deleting destructors at title+0x56a6910 and title+0x6b9aa0 call it, and
//!   25 other places call or jump to it for objects they hold in line):
//!   `rcx` is the object, still whole.
//!
//! Each patch takes whole instructions that read no address of their own
//! away to a stub near the routine and leaves a jump to the stub in their
//! place. The stub keeps every general register, hands the layer the kept
//! registers and the stack pointer as it was at that place, puts everything
//! back, does the instructions taken away and jumps back behind them. The
//! flags are not kept: at a routine's first instruction they hold nothing,
//! and the way out sets them anew (`add rsp`). Nor the vector registers the
//! calling convention lets a callee change: no argument of these routines
//! comes in one, and nothing is in them at the way out.

pub use crate::descriptor_sites::Hooked;

/// A place of the title's where the layer is told: where it is, the bytes
/// there, and how many of them (whole instructions) go to the stub.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    pub at: usize,
    pub bytes: &'static [u8],
    pub taken: usize,
    pub what: &'static str,
    /// Whether the stack pointer is a multiple of 16 there (a way out, behind
    /// the routine's own frame) and not 8 more (a routine's first
    /// instruction).
    pub even: bool,
}

/// The creation begins: `push r15` / `push r14` / `push rsi` (taken) /
/// `push rdi` / `push rbp` / `push rbx` / `sub rsp, 0x98`.
pub const MAKING: Entry =
    Entry { at: 0x6dc20, bytes: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xec, 0x98, 0x00, 0x00, 0x00], taken: 5, what: "buffer creation begins", even: false };

/// The creation's way out: `mov eax, ebx` / `add rsp, 0x98` (taken) /
/// `pop rbx` / `pop rbp` / `pop rdi` / `pop rsi` / `pop r14` / `pop r15` /
/// `ret`.
pub const MADE: Entry = Entry {
    at: 0x6de4c,
    bytes: &[0x89, 0xd8, 0x48, 0x81, 0xc4, 0x98, 0x00, 0x00, 0x00, 0x5b, 0x5d, 0x5f, 0x5e, 0x41, 0x5e, 0x41, 0x5f, 0xc3],
    taken: 9,
    what: "buffer creation ends",
    even: true,
};

/// The destructor begins: `push rsi` / `sub rsp, 0x20` (taken) /
/// `lea rax, [the base class's table]`.
pub const GONE: Entry =
    Entry { at: 0x4fafd60, bytes: &[0x56, 0x48, 0x83, 0xec, 0x20, 0x48, 0x8d, 0x05, 0xe4, 0x05, 0x23, 0x01], taken: 5, what: "buffer object ends", even: false };

/// The registers the stub keeps, in the order the hook finds them at its
/// first argument (64 bits each).
pub const KEPT: [&str; 15] = ["r15", "r14", "r13", "r12", "rdi", "rsi", "rbp", "rbx", "r11", "r10", "r9", "r8", "rdx", "rcx", "rax"];

/// The stub at `to` for instructions `taken` of a routine which goes on at
/// `back`: `hook(the kept registers, the stack pointer as it was)` is
/// called, the registers put back, then the instructions, then the jump
/// back.
pub(crate) fn stub(to: usize, hook: usize, taken: &[u8], back: usize, even: bool) -> Option<Vec<u8>> {
    // What makes the stack even at the call: fifteen pushes are 120 bytes.
    let room: u8 = if even { 0x28 } else { 0x20 };
    let mut code = vec![
        0x50, // push rax
        0x51, // push rcx
        0x52, // push rdx
        0x41, 0x50, // push r8
        0x41, 0x51, // push r9
        0x41, 0x52, // push r10
        0x41, 0x53, // push r11
        0x53, // push rbx
        0x55, // push rbp
        0x56, // push rsi
        0x57, // push rdi
        0x41, 0x54, // push r12
        0x41, 0x55, // push r13
        0x41, 0x56, // push r14
        0x41, 0x57, // push r15
        0x48, 0x89, 0xe1, // mov rcx, rsp
        0x48, 0x8d, 0x54, 0x24, 0x78, // lea rdx, [rsp+0x78]
        0x48, 0x83, 0xec, room, // sub rsp, room
        0x48, 0xb8, // mov rax, hook
    ];
    code.extend((hook as u64).to_le_bytes());
    code.extend([0xff, 0xd0]); // call rax
    code.extend([0x48, 0x83, 0xc4, room]); // add rsp, room
    code.extend([
        0x41, 0x5f, // pop r15
        0x41, 0x5e, // pop r14
        0x41, 0x5d, // pop r13
        0x41, 0x5c, // pop r12
        0x5f, // pop rdi
        0x5e, // pop rsi
        0x5d, // pop rbp
        0x5b, // pop rbx
        0x41, 0x5b, // pop r11
        0x41, 0x5a, // pop r10
        0x41, 0x59, // pop r9
        0x41, 0x58, // pop r8
        0x5a, // pop rdx
        0x59, // pop rcx
        0x58, // pop rax
    ]);
    code.extend(taken);
    let end = to + code.len();
    code.extend(crate::console_insn::jump(end, back)?);
    Some(code)
}

/// Makes the place `entry` of the image of `size` bytes at `base` tell
/// `hook`, if its bytes are the ones expected.
///
/// # Safety
/// `base` is the mapped image, nothing of which runs yet; `hook` is an
/// `extern "system" fn(*const [usize; 15], usize)` that stays loaded.
pub unsafe fn apply(base: usize, size: usize, hook: usize, entry: &Entry) -> Hooked {
    // SAFETY: as this function's.
    let done = unsafe { patch(base, size, hook, entry) };
    let offset = format_args!("{:#x}", entry.at);
    match done {
        Hooked::Done => tracing::info!(site = %offset, what = entry.what, "buffer classes: the title's code at title+site tells the layer (VICTORY_PORT_CLASSES)"),
        Hooked::Differs => tracing::warn!(site = %offset, what = entry.what, "buffer classes: not patched, the title's bytes there are not the ones expected (another build?)"),
        Hooked::Failed(why) => tracing::warn!(site = %offset, what = entry.what, why, "buffer classes: not patched"),
    }
    done
}

/// [`apply`] without a word in the log (the caller says what came of it).
///
/// # Safety
/// As [`apply`]'s.
pub(crate) unsafe fn patch(base: usize, size: usize, hook: usize, entry: &Entry) -> Hooked {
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
        let (Some(body), Some(jump)) = (stub(to, hook, &entry.bytes[..entry.taken], at + entry.taken, entry.even), crate::console_insn::jump(at, to)) else {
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
            // (Never run: the stub jumps back behind them.)
            std::ptr::write_bytes((at + 5) as *mut u8, 0x90, entry.taken - 5);
            VirtualProtect(at as *const _, entry.taken, old, &mut old);
            FlushInstructionCache(GetCurrentProcess(), at as *const _, entry.taken);
        }
        Hooked::Done
    })();
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};

    /// What the entries say of the title's bytes: whole instructions are
    /// taken, five bytes or more, and none of them reads an address of its
    /// own.
    #[test]
    fn the_instructions_taken_are_whole_and_stand_anywhere() {
        // push r15 (2) / push r14 (2) / push rsi (1); push rdi follows.
        assert_eq!(&MAKING.bytes[..MAKING.taken], &[0x41, 0x57, 0x41, 0x56, 0x56]);
        assert_eq!(MAKING.bytes[MAKING.taken], 0x57);
        // mov eax, ebx (2) / add rsp, 0x98 (7); the six pops and ret follow.
        assert_eq!(&MADE.bytes[..MADE.taken], &[0x89, 0xd8, 0x48, 0x81, 0xc4, 0x98, 0x00, 0x00, 0x00]);
        assert_eq!(&MADE.bytes[MADE.taken..], &[0x5b, 0x5d, 0x5f, 0x5e, 0x41, 0x5e, 0x41, 0x5f, 0xc3]);
        // push rsi (1) / sub rsp, 0x20 (4); a lea of an address of its own follows and is left.
        assert_eq!(&GONE.bytes[..GONE.taken], &[0x56, 0x48, 0x83, 0xec, 0x20]);
        assert_eq!(&GONE.bytes[GONE.taken..GONE.taken + 3], &[0x48, 0x8d, 0x05]);
        assert!(MADE.even && !MAKING.even && !GONE.even);
        // The way out lies in the routine that begins at the creation.
        assert!(MADE.at > MAKING.at && MADE.at < MAKING.at + 574);
    }

    static SEEN: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];
    extern "system" fn seen(kept: *const [usize; 15], stack: usize) {
        // SAFETY: the stub's kept registers.
        let kept = unsafe { *kept };
        SEEN[0].fetch_add(1, Relaxed);
        SEEN[1].store(kept[13], Relaxed); // rcx
        SEEN[2].store(kept[12], Relaxed); // rdx
        SEEN[3].store(kept[5], Relaxed); // rsi
        SEEN[4].store(kept[7], Relaxed); // rbx
        SEEN[5].store(stack, Relaxed);
    }

    /// A routine built as the title's creation is (its first bytes, a body
    /// that leaves the object in `rsi` and a result in `bl`, its way out):
    /// patched at both places, it tells the layer its arguments first and
    /// the object and result last, and returns what it returned before.
    #[test]
    fn a_patched_routine_tells_and_does_what_it_did() {
        // SAFETY: (all of the test) code of its own in memory of its own.
        unsafe {
            let image = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(image, 0);
            let mut code: Vec<u8> = MAKING.bytes.to_vec();
            code.extend([0x48, 0x89, 0xce]); // mov rsi, rcx
            code.extend([0x8b, 0x1a]); // mov ebx, [rdx]
            let out = code.len();
            code.extend(MADE.bytes);
            std::ptr::copy_nonoverlapping(code.as_ptr(), (image + 0x100) as *mut u8, code.len());
            let hook = seen as *const () as usize;
            // Other bytes: left alone.
            let other = Entry { at: 0x100, bytes: &[0x41, 0x57, 0x41, 0x56, 0x57, 0x57], ..MAKING };
            assert_eq!(apply(image, 0x1000, hook, &other), Hooked::Differs);
            assert_eq!(std::slice::from_raw_parts((image + 0x100) as *const u8, code.len()), &code[..]);
            assert!(matches!(apply(image, 0x104, hook, &Entry { at: 0x100, ..MAKING }), Hooked::Failed(_)), "past the image's end");

            assert_eq!(apply(image, 0x1000, hook, &Entry { at: 0x100, ..MAKING }), Hooked::Done);
            assert_eq!(apply(image, 0x1000, hook, &Entry { at: 0x100 + out, ..MADE }), Hooked::Done);
            let routine: extern "system" fn(usize, *const u32) -> u32 = std::mem::transmute(image + 0x100);
            let value = 0x1234_5601u32;
            assert_eq!(routine(0xabc0, &value), 0x1234_5601, "the result comes back whole");
            assert_eq!(SEEN[0].load(Relaxed), 2);
            // The last telling: at the way out, the object in rsi and the result in rbx.
            assert_eq!([SEEN[3].load(Relaxed), SEEN[4].load(Relaxed) & 0xffff_ffff], [0xabc0, 0x1234_5601]);
            assert_eq!(routine(0xdef0, &value), 0x1234_5601);
            assert_eq!(SEEN[0].load(Relaxed), 4);
            assert_ne!(SEEN[5].load(Relaxed), 0, "the stack pointer as it was");
            let _ = (SEEN[1].load(Relaxed), SEEN[2].load(Relaxed));
        }
    }

    /// The stub: the fifteen registers kept, the call with the stack even
    /// either way, the registers back, the instructions taken, the jump back.
    #[test]
    fn the_stub_keeps_the_registers_and_goes_back() {
        for (even, room) in [(false, 0x20u8), (true, 0x28)] {
            let code = stub(0x7000_0000, 0x1122_3344_5566_7788, &GONE.bytes[..GONE.taken], 0x7100_0005, even).unwrap();
            assert_eq!(&code[..23], &[0x50, 0x51, 0x52, 0x41, 0x50, 0x41, 0x51, 0x41, 0x52, 0x41, 0x53, 0x53, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57]);
            assert_eq!(&code[23..37], &[0x48, 0x89, 0xe1, 0x48, 0x8d, 0x54, 0x24, 0x78, 0x48, 0x83, 0xec, room, 0x48, 0xb8]);
            assert_eq!(&code[37..45], &0x1122_3344_5566_7788u64.to_le_bytes());
            assert_eq!(&code[45..51], &[0xff, 0xd0, 0x48, 0x83, 0xc4, room]);
            // Fifteen pops in the pushes' order backwards.
            assert_eq!(&code[51..74], &[0x41, 0x5f, 0x41, 0x5e, 0x41, 0x5d, 0x41, 0x5c, 0x5f, 0x5e, 0x5d, 0x5b, 0x41, 0x5b, 0x41, 0x5a, 0x41, 0x59, 0x41, 0x58, 0x5a, 0x59, 0x58]);
            assert_eq!(&code[74..79], &GONE.bytes[..5]);
            assert_eq!(code[79], 0xe9);
            let rel = i32::from_le_bytes([code[80], code[81], code[82], code[83]]);
            assert_eq!((0x7000_0000usize + 84).wrapping_add_signed(rel as isize), 0x7100_0005);
        }
        assert!(stub(0x7000_0000, 1, &[], 0x1_7000_0000_0000, false).is_none(), "out of reach");
        assert_eq!(KEPT.len(), 15);
    }
}
