//! The title's wait for a queue fence (`VICTORY_FENCE_WAIT`;
//! `victory_gpu::fencewait`): its `Sleep(0)` poll becomes a call of the layer's.
//!
//! Read in the title's image (game_scarlett_master.exe 1.0.2.1, image offsets;
//! notes `re_notes/fencewait.md`):
//!
//! - `+0x4fb0ad0(fence, target, &predicate, spin)` takes the address of the
//!   fence's 64-bit word from the fence's method `0x60` (into `rdi`), the token
//!   value (56 bits, in `rsi`), a context (`r14`, 0 for every caller read) and a
//!   predicate (`r12`; `+0x10a330`, `sub rcx,rdx / bt rcx,0x37`, for every
//!   caller read). Every caller passes `spin` = 1 (`+0x4fb0a90` from
//!   `+0x4fb0a50`, whose callers `+0x2474740` (the frame advance),
//!   `+0x9796d0`, `+0x5eb2a00` all pass 1).
//! - The spin loop (`+0x4fb0bd0`): `monitorx` on the word, check, `mwaitx`
//!   with its timer (`ebx`: 100 us counted in performance-counter ticks, which
//!   the instruction counts as processor cycles), check, then
//!   `call +0x4fb0e90` at `+0x4fb0c22`, which is `xor ecx,ecx / jmp [Sleep]`:
//!   `Sleep(0)`, returning to `+0x4fb0c27`, then a watchdog call and back to
//!   the top. The loop leaves only when the word meets the target (or is -1,
//!   the device lost); what is in volatile registers after the `Sleep` is not
//!   read (`mov rcx,r15` next, and the top reloads everything).
//!
//! Patched: the five bytes of that call become a call of a stub of ours, which
//! passes `rdi`, `rsi`, `r14`, `r12` as the four arguments of the layer's
//! `extern "system" fn(word, target, context, predicate)` and jumps to it; it
//! returns to `+0x4fb0c27` as `Sleep` did. The layer either waits until the
//! word can meet the target or sleeps as before; the title's loop decides,
//! as before, whether to leave. Every byte of the loop and of the `Sleep`
//! stub is compared first; nothing is written unless all are as read, and
//! nothing of the image has run when this is applied.

pub use crate::descriptor_sites::Hooked;

/// The spin loop from its head to the jump back (`+0x4fb0bd0`..`+0x4fb0c31`).
pub const LOOP: usize = 0x4fb0bd0;
pub const LOOP_BYTES: &[u8] = &[
    0x48, 0x89, 0xf8, 0x31, 0xc9, 0x31, 0xd2, 0x0f, 0x01, 0xfa, 0x48, 0x8b, 0x17, 0x48, 0x83, 0xfa, 0xff, 0x74, 0x4e,
    0x4d, 0x85, 0xf6, 0x75, 0x5f, 0x49, 0x39, 0xec, 0x75, 0x6c, 0x48, 0x29, 0xf2, 0x4c, 0x85, 0xea, 0x0f, 0x84, 0x42,
    0xff, 0xff, 0xff, 0xb9, 0x02, 0x00, 0x00, 0x00, 0x31, 0xc0, 0x0f, 0x01, 0xfb, 0x48, 0x8b, 0x17, 0x48, 0x83, 0xfa,
    0xff, 0x74, 0x58, 0x4d, 0x85, 0xf6, 0x75, 0x69, 0x49, 0x39, 0xec, 0x75, 0x76, 0x48, 0x29, 0xf2, 0x4c, 0x85, 0xea,
    0x0f, 0x84, 0x19, 0xff, 0xff, 0xff, 0xe8, 0x69, 0x02, 0x00, 0x00, 0x4c, 0x89, 0xf9, 0xe8, 0x91, 0x94, 0x15, 0xfb,
    0xeb, 0x9f,
];
/// The `call +0x4fb0e90` (`Sleep(0)`) inside it.
pub const CALL: usize = 0x4fb0c22;
/// `xor ecx,ecx / jmp [rip+0x17e2cff]` (the import `Sleep`).
pub const SLEEP0: usize = 0x4fb0e90;
pub const SLEEP0_BYTES: &[u8] = &[0x31, 0xc9, 0x48, 0xff, 0x25, 0xff, 0x2c, 0x7e, 0x01];
/// The slot of the import `Sleep` that `+0x4fb0e90` jumps through
/// (`jmp [rip+0x17e2cff]` at `+0x4fb0e92`: `+0x4fb0e99 + 0x17e2cff`).
pub const SLEEP_IAT: usize = 0x6793b98;
/// The predicate every caller passes (`sub rcx,rdx / bt rcx,0x37`).
pub const PREDICATE: usize = 0x10a330;
pub const PREDICATE_BYTES: &[u8] = &[0x48, 0x29, 0xd1, 0x48, 0x0f, 0xba, 0xe1, 0x37];

/// The stub: `mov rcx,rdi / mov rdx,rsi / mov r8,r14 / mov r9,r12 /
/// mov rax,hook / jmp rax`.
pub fn stub(hook: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0x89, 0xf9, 0x48, 0x89, 0xf2, 0x4d, 0x89, 0xf0, 0x4d, 0x89, 0xe1, 0x48, 0xb8];
    code.extend((hook as u64).to_le_bytes());
    code.extend([0xff, 0xe0]);
    code
}

fn rel32(from_end: usize, to: usize) -> Option<[u8; 4]> {
    Some(i32::try_from(to as i64 - from_end as i64).ok()?.to_le_bytes())
}

/// Patches the image at `base` (`size` bytes) so that its fence wait calls
/// `hook` in place of `Sleep(0)`.
///
/// # Safety
/// `base` is the mapped title image of `size` bytes, nothing of which runs;
/// `hook` is an `extern "system" fn(u64, u64, u64, u64)` that lives as long.
pub unsafe fn apply(base: usize, size: usize, hook: usize) -> Hooked {
    let read = |at: usize, len: usize| -> Option<&[u8]> {
        // SAFETY: inside the mapped image (checked).
        (at.checked_add(len)? <= size).then(|| unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) })
    };
    let expected = [(LOOP, LOOP_BYTES), (SLEEP0, SLEEP0_BYTES), (PREDICATE, PREDICATE_BYTES)];
    if let Some(&(at, _)) = expected.iter().find(|(at, bytes)| read(*at, bytes.len()) != Some(*bytes)) {
        tracing::warn!(at = format_args!("{at:#x}"), "fence wait: the title's bytes are not the ones expected (another build?): not patched");
        return Hooked::Differs;
    }
    let Some(room) = crate::console_insn::near(base) else {
        tracing::warn!("fence wait: no room for code near the title's: not patched");
        return Hooked::Failed("no room for code near the title's");
    };
    let code = stub(hook);
    let at = base + CALL;
    let Some(to) = rel32(at + 5, room) else {
        return Hooked::Failed("out of reach");
    };
    let mut call = vec![0xe8];
    call.extend(to);
    // SAFETY: our own code memory, which nothing runs yet; then the title's
    // five bytes, whose page is made writable for them and put back.
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
        use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        std::ptr::copy_nonoverlapping(code.as_ptr(), room as *mut u8, code.len());
        FlushInstructionCache(GetCurrentProcess(), room as *const _, code.len());
        let mut old = 0;
        if VirtualProtect(at as *const _, 5, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return Hooked::Failed("Windows would not make it writable");
        }
        std::ptr::copy_nonoverlapping(call.as_ptr(), at as *mut u8, 5);
        VirtualProtect(at as *const _, 5, old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), at as *const _, 5);
    }
    tracing::info!(stub = format_args!("{room:#x}"), "fence wait: the title's Sleep(0) poll (+0x4fb0c22) calls the layer (VICTORY_FENCE_WAIT)");
    Hooked::Done
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};

    static SEEN: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

    extern "system" fn hook(word: u64, target: u64, context: u64, predicate: u64) {
        for (s, v) in SEEN.iter().zip([word, target, context, predicate]) {
            s.store(v, Relaxed);
        }
    }

    /// A fake image with the read bytes in place: the patch is applied, the
    /// patched call reaches the hook with `rdi`, `rsi`, `r14`, `r12` as its
    /// arguments, the registers the title keeps are kept, and control comes
    /// back behind the call. A byte off anywhere leaves the image alone.
    #[test]
    fn the_poll_calls_the_layer_with_the_loops_registers() {
        let size = SLEEP0 + 0x100;
        // SAFETY: fresh memory of the test's own, run only as written here.
        unsafe {
            let base = VirtualAlloc(std::ptr::null(), size, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(base, 0);
            let put = |at: usize, bytes: &[u8]| std::ptr::copy_nonoverlapping(bytes.as_ptr(), (base + at) as *mut u8, bytes.len());
            put(LOOP, LOOP_BYTES);
            put(SLEEP0, SLEEP0_BYTES);
            put(PREDICATE, PREDICATE_BYTES);
            // One byte off: nothing written.
            put(LOOP + 3, &[0x90]);
            assert_eq!(apply(base, size, hook as usize), Hooked::Differs);
            assert_eq!(std::slice::from_raw_parts((base + CALL) as *const u8, 5), &LOOP_BYTES[CALL - LOOP..][..5]);
            put(LOOP, LOOP_BYTES);
            assert_eq!(apply(base, size, hook as usize), Hooked::Done);
            assert_eq!(*((base + CALL) as *const u8), 0xe8);
            // A caller of the patched call: sets the four registers as the
            // loop has them, keeps what Win64 asks to keep, returns behind.
            put(CALL + 5, &[0xc3]); // (in place of `mov rcx,r15`: back to the caller)
            let entry = base + 0x100;
            let mut code = vec![
                0x57, 0x56, 0x41, 0x54, 0x41, 0x56, // push rdi, rsi, r12, r14
                0x48, 0x83, 0xec, 0x08, // sub rsp,8
                0x48, 0x89, 0xcf, // mov rdi,rcx
                0x48, 0x89, 0xd6, // mov rsi,rdx
                0x4d, 0x89, 0xc6, // mov r14,r8
                0x4d, 0x89, 0xcc, // mov r12,r9
                0x48, 0xb8, // mov rax, the patched call
            ];
            code.extend(((base + CALL) as u64).to_le_bytes());
            code.extend([
                0xff, 0xd0, // call rax
                0x48, 0x89, 0xf8, // mov rax,rdi (still the word?)
                0x48, 0x83, 0xc4, 0x08, // add rsp,8
                0x41, 0x5e, 0x41, 0x5c, 0x5e, 0x5f, // pop r14, r12, rsi, rdi
                0xc3,
            ]);
            put(0x100, &code);
            let run: extern "system" fn(u64, u64, u64, u64) -> u64 = std::mem::transmute(entry);
            let back = run(0x1111, 0x2222, 0, (base + PREDICATE) as u64);
            assert_eq!(back, 0x1111, "rdi kept");
            assert_eq!(SEEN.each_ref().map(|s| s.load(Relaxed)), [0x1111, 0x2222, 0, (base + PREDICATE) as u64]);
            VirtualFree(base as *mut _, 0, MEM_RELEASE);
        }
    }
}
