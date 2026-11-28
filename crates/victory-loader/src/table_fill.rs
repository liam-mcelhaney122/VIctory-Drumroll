//! The title's descriptor tables, told to the layer when the title has
//! filled them (`victory_gpu::tablefill`, `VICTORY_TABLE_FILL`).
//!
//! Read in the title's image (game_scarlett_master.exe 1.0.2.1, image
//! offsets; `tools/title/dis.py`, `callers.py`; notes `re_notes/tablefill.md`):
//!
//! - Per draw (+0x248c2a0, and +0x32130, another graphics path) and per
//!   dispatch (+0x248c6b0), for each of four table classes whose dirty bits
//!   (`>> k & 0x1011`) are set and for which no table is given from outside,
//!   the title takes a new table from its frame allocator (+0x2484aa0,
//!   +0x248ca60: `count * [image+0x75e7000]` bytes) and fills it by one call:
//!   `mov rcx, rsi` / `mov rdx, r12` (the table's layout) / `mov r8, <the
//!   table>` / `call` the filler's entry (+0x4d9efc0 for graphics, which adds
//!   0x12780 to `rcx` and goes on at +0x4d9efd0; +0x4eec8d0 for compute,
//!   0x12300 and +0x4eec8e0). Behind the call the table's address is made the
//!   card's (`add <the table>, [image+0x75e73b0]`) and written into the
//!   title's command buffer as the class's root table.
//! - These three calls are the only direct calls of the two entries
//!   (`callers.py`), and the filler's six record stores are the only stores
//!   of that form in `.text` (`descriptor_sites`).
//!
//! The patch: the call's five bytes become a call of a stub near the title's
//! code. The stub keeps the three arguments, calls the filler's entry as the
//! title did (same registers, its own 32 bytes of home space, the stack
//! aligned as at the title's call), then calls the layer with (table, layout,
//! context, kind) and returns to the title behind the call. What the title
//! expects there is what a call of the filler leaves: the registers a callee
//! keeps (the layer's function keeps them too) and nothing in the others
//! (the instruction behind the call sets the flags and reads only `r15` or
//! `r13`, which a callee keeps). The filler's return value is not used
//! (read: nothing reads `rax` before it is written again).
//!
//! Each site's bytes (the three moves, the call and the two bytes behind it)
//! and the call's target are compared before anything is written; a site
//! that differs is left alone and said so.

pub use crate::descriptor_sites::Hooked;

/// A call of the table filler: its offset in the image, the bytes from the
/// first move to behind the call, where the call lies among them, the
/// filler entry it must reach, and what fills (0 graphics, 1 compute).
#[derive(Debug, Clone, Copy)]
pub struct Site {
    pub window: usize,
    pub bytes: &'static [u8],
    pub call: usize,
    pub target: usize,
    pub kind: u32,
    pub what: &'static str,
}

/// game_scarlett_master.exe 1.0.2.1.
pub const SITES: [Site; 3] = [
    // mov rcx, rsi / mov rdx, r12 / mov r8, r15 / call +0x4d9efc0 / add r15, ...
    Site {
        window: 0x248c40a,
        bytes: &[0x48, 0x89, 0xf1, 0x4c, 0x89, 0xe2, 0x4d, 0x89, 0xf8, 0xe8, 0xa8, 0x2b, 0x91, 0x02, 0x4c, 0x03],
        call: 9,
        target: 0x4d9efc0,
        kind: 0,
        what: "a draw's table filled",
    },
    // mov rcx, rsi / mov rdx, r12 / mov r8, r13 / call +0x4d9efc0 / add r13, ...
    Site {
        window: 0x321ca,
        bytes: &[0x48, 0x89, 0xf1, 0x4c, 0x89, 0xe2, 0x4d, 0x89, 0xe8, 0xe8, 0xe8, 0xcd, 0xd6, 0x04, 0x4c, 0x03],
        call: 9,
        target: 0x4d9efc0,
        kind: 0,
        what: "a draw's table filled (second path)",
    },
    // mov rcx, rsi / mov rdx, r12 / mov r8, r15 / call +0x4eec8d0 / add r15, ...
    Site {
        window: 0x248c7ca,
        bytes: &[0x48, 0x89, 0xf1, 0x4c, 0x89, 0xe2, 0x4d, 0x89, 0xf8, 0xe8, 0xf8, 0x00, 0xa6, 0x02, 0x4c, 0x03],
        call: 9,
        target: 0x4eec8d0,
        kind: 1,
        what: "a dispatch's table filled",
    },
];

/// The calls of the title's second table filler, `+0x4fd29e0(context,
/// object)`: it fills an object's table (`[object+0x10]`) from the same
/// holders, and `+0x4fa8620` binds that object's table to a draw (the tables
/// "given from outside" the fill). Read (`dis.py`, the image's bytes): its only
/// callers are `+0x102830`, `+0x123950`, `+0x4d5880`, each by `mov rcx,
/// [r13|r14]` / `mov rdx, rbx|rdi` / `call`; behind each call the title reads
/// only a register a callee keeps (`ebp`) or its stack. The stub (as for
/// [`SITES`]) tells the layer `(r8, rdx, rcx, 2)`: the object in the second
/// argument, the context in the third.
pub const OUTSIDE_SITES: [Site; 3] = [
    // mov rcx, [r13] / mov rdx, rbx / call +0x4fd29e0 / test ebp, ebp
    Site {
        window: 0x1029cb,
        bytes: &[0x49, 0x8b, 0x4d, 0x00, 0x48, 0x89, 0xda, 0xe8, 0x09, 0x00, 0xed, 0x04, 0x85, 0xed],
        call: 7,
        target: 0x4fd29e0,
        kind: 2,
        what: "an object's table filled (+0x102830)",
    },
    // mov rcx, [r14] / mov rdx, rdi / call +0x4fd29e0 / bt ebp, 0x10
    Site {
        window: 0x123abd,
        bytes: &[0x49, 0x8b, 0x0e, 0x48, 0x89, 0xfa, 0xe8, 0x18, 0xef, 0xea, 0x04, 0x0f, 0xba],
        call: 6,
        target: 0x4fd29e0,
        kind: 2,
        what: "an object's table filled (+0x123950)",
    },
    // mov rcx, [r13] / mov rdx, rbx / call +0x4fd29e0 / cmp dword [rsp+0x24], 0
    Site {
        window: 0x4d5a10,
        bytes: &[0x49, 0x8b, 0x4d, 0x00, 0x48, 0x89, 0xda, 0xe8, 0xc4, 0xcf, 0xaf, 0x04, 0x83, 0x7c],
        call: 7,
        target: 0x4fd29e0,
        kind: 2,
        what: "an object's table filled (+0x4d5880)",
    },
];

/// Puts the call of `site` back as the title had it (after [`apply`] made it
/// a call of a stub): for patches applied all or none.
///
/// # Safety
/// As [`apply`]; nothing of the image runs yet.
pub unsafe fn undo(base: usize, size: usize, site: &Site) {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    if site.window.checked_add(site.bytes.len()).is_none_or(|end| end > size) {
        return;
    }
    let at = base + site.window + site.call;
    let mut old = 0;
    // SAFETY: the call's five bytes in the mapped image, which nothing runs.
    unsafe {
        if VirtualProtect(at as *const _, 5, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return;
        }
        std::ptr::copy_nonoverlapping(site.bytes[site.call..site.call + 5].as_ptr(), at as *mut u8, 5);
        VirtualProtect(at as *const _, 5, old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), at as *const _, 5);
    }
}

/// Applies every site of `sites` or none: a site that differs puts back the
/// ones patched before it. Whether all are patched.
///
/// # Safety
/// As [`apply`].
pub unsafe fn apply_all(base: usize, size: usize, hook: usize, sites: &[Site]) -> bool {
    for (n, site) in sites.iter().enumerate() {
        // SAFETY: the caller's.
        if unsafe { apply(base, size, hook, site) } != Hooked::Done {
            for done in &sites[..n] {
                // SAFETY: the caller's; patched just now.
                unsafe { undo(base, size, done) };
            }
            return false;
        }
    }
    !sites.is_empty()
}

/// Where the `call rel32` at `at` (its five bytes `call`) goes.
fn call_target(at: usize, call: &[u8]) -> Option<usize> {
    let [0xe8, a, b, c, d] = *call else {
        return None;
    };
    let rel = i32::from_le_bytes([a, b, c, d]) as isize;
    (at + 5).checked_add_signed(rel)
}

/// The stub at `to`: the filler at `filler` called as the title calls it,
/// then `hook(table, layout, context, kind)`, then back to the title.
fn stub(filler: usize, hook: usize, kind: u32) -> Vec<u8> {
    // At the stub's first instruction the stack is 8 past a multiple of 16
    // (the title's call pushed its return): three pushes and 0x20 of home
    // space make it a multiple again for both calls.
    let mut code = vec![
        0x51, // push rcx (the context)
        0x52, // push rdx (the layout)
        0x41, 0x50, // push r8 (the table)
        0x48, 0x83, 0xec, 0x20, // sub rsp, 0x20
        0x48, 0xb8, // mov rax, filler
    ];
    code.extend((filler as u64).to_le_bytes());
    code.extend([0xff, 0xd0]); // call rax
    code.extend([0x48, 0x8b, 0x4c, 0x24, 0x20]); // mov rcx, [rsp+0x20]: the table
    code.extend([0x48, 0x8b, 0x54, 0x24, 0x28]); // mov rdx, [rsp+0x28]: the layout
    code.extend([0x4c, 0x8b, 0x44, 0x24, 0x30]); // mov r8, [rsp+0x30]: the context
    code.extend([0x41, 0xb9]); // mov r9d, kind
    code.extend(kind.to_le_bytes());
    code.extend([0x48, 0xb8]); // mov rax, hook
    code.extend((hook as u64).to_le_bytes());
    code.extend([0xff, 0xd0]); // call rax
    code.extend([0x48, 0x83, 0xc4, 0x38]); // add rsp, 0x38
    code.push(0xc3); // ret
    code
}

/// `call rel32` at `at` to `to`.
fn call_to(at: usize, to: usize) -> Option<[u8; 5]> {
    let rel = i32::try_from(to as i64 - (at as i64 + 5)).ok()?;
    let mut out = [0xe8, 0, 0, 0, 0];
    out[1..].copy_from_slice(&rel.to_le_bytes());
    Some(out)
}

/// Makes the call `site` of the image of `size` bytes at `base` tell `hook`
/// after the filler has run, if the site's bytes are the ones expected.
///
/// # Safety
/// `base` is the mapped image, nothing of which runs yet; `hook` is an
/// `extern "system" fn(u64, u64, u64, u32)` that stays loaded and keeps the
/// registers a callee keeps.
pub unsafe fn apply(base: usize, size: usize, hook: usize, site: &Site) -> Hooked {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let done = (|| {
        if site.window.checked_add(site.bytes.len()).is_none_or(|end| end > size) || site.call + 5 > site.bytes.len() || site.target >= size {
            return Hooked::Failed("outside the image");
        }
        let window = base + site.window;
        // SAFETY: inside the mapped image (checked above).
        let there = unsafe { std::slice::from_raw_parts(window as *const u8, site.bytes.len()) };
        let at = window + site.call;
        if there != site.bytes || call_target(at, &there[site.call..site.call + 5]) != Some(base + site.target) {
            return Hooked::Differs;
        }
        let Some(to) = crate::console_insn::near(at) else {
            return Hooked::Failed("no room for code near the title's");
        };
        let body = stub(base + site.target, hook, site.kind);
        let Some(call) = call_to(at, to) else {
            return Hooked::Failed("out of reach");
        };
        let mut old = 0;
        // SAFETY: our own code memory, which nothing runs yet; then the
        // call's five bytes, whose page is made writable for them and put
        // back, and which nothing runs either.
        unsafe {
            std::ptr::copy_nonoverlapping(body.as_ptr(), to as *mut u8, body.len());
            if VirtualProtect(at as *const _, 5, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
                return Hooked::Failed("Windows would not make it writable");
            }
            std::ptr::copy_nonoverlapping(call.as_ptr(), at as *mut u8, 5);
            VirtualProtect(at as *const _, 5, old, &mut old);
            FlushInstructionCache(GetCurrentProcess(), at as *const _, 5);
        }
        Hooked::Done
    })();
    let offset = format_args!("{:#x}", site.window + site.call);
    match done {
        Hooked::Done => tracing::info!(site = %offset, what = site.what, "table fill: the title's call of its table filler at title+site tells the layer (VICTORY_TABLE_FILL)"),
        Hooked::Differs => tracing::warn!(site = %offset, what = site.what, "table fill: not patched, the title's bytes there are not the ones expected (another build?)"),
        Hooked::Failed(why) => tracing::warn!(site = %offset, what = site.what, why, "table fill: not patched"),
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};

    #[test]
    fn the_sites_are_three_moves_and_a_call_of_the_filler() {
        for s in &SITES {
            // mov rcx, rsi / mov rdx, r12 / mov r8, r15 or r13.
            assert_eq!(&s.bytes[..6], &[0x48, 0x89, 0xf1, 0x4c, 0x89, 0xe2]);
            assert_eq!(&s.bytes[6..8], &[0x4d, 0x89]);
            assert!(matches!(s.bytes[8], 0xf8 | 0xe8));
            assert_eq!(s.call, 9);
            let at = s.window + s.call;
            assert_eq!(call_target(at, &s.bytes[9..14]), Some(s.target), "{}", s.what);
            // add r15/r13, [rip+...] behind it (REX.WR).
            assert_eq!(&s.bytes[14..], &[0x4c, 0x03]);
        }
        assert_eq!(SITES.iter().filter(|s| s.kind == 1).count(), 1);
    }

    #[test]
    fn the_second_fillers_calls_pass_the_context_and_the_object() {
        for s in &OUTSIDE_SITES {
            assert_eq!(s.kind, 2);
            let at = s.window + s.call;
            assert_eq!(call_target(at, &s.bytes[s.call..s.call + 5]), Some(0x4fd29e0), "{}", s.what);
            // mov rcx, [r13] or [r14], then mov rdx, rbx or rdi.
            assert_eq!(&s.bytes[..2], &[0x49, 0x8b]);
            assert_eq!(&s.bytes[s.call - 3..s.call - 1], &[0x48, 0x89]);
            assert!(matches!(s.bytes[s.call - 1], 0xda | 0xfa));
        }
    }

    /// All or none: a site of another build puts back the ones patched.
    #[test]
    fn sites_applied_all_or_none() {
        // SAFETY: fresh memory for code, changed before it runs.
        unsafe {
            let place = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(place, 0);
            let site = |window: usize, target: usize| {
                let mut bytes = vec![0x49, 0x8b, 0x4d, 0x00, 0x48, 0x89, 0xda];
                bytes.extend(call_to(place + window + 7, place + 0x800).unwrap());
                bytes.extend([0x85, 0xed]);
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), (place + window) as *mut u8, bytes.len());
                let bytes: &'static [u8] = Box::leak(bytes.into_boxed_slice());
                Site { window, bytes, call: 7, target, kind: 2, what: "test" }
            };
            let read = |at: usize| -> Vec<u8> { (0..14).map(|i| *((place + at + i) as *const u8)).collect() };
            let a = site(0x100, 0x800);
            let b = site(0x200, 0x800);
            // The third's call goes elsewhere than expected (another build).
            let c = site(0x300, 0x900);
            assert!(!apply_all(place, 0x10000, told as *const () as usize, &[a, b, c]));
            assert_eq!(read(0x100), a.bytes, "the first site put back");
            assert_eq!(read(0x200), b.bytes, "the second site put back");
            // All as expected: all patched.
            let c = site(0x300, 0x800);
            assert!(apply_all(place, 0x10000, told as *const () as usize, &[a, b, c]));
            assert_ne!(read(0x100), a.bytes);
            assert_ne!(read(0x300), c.bytes);
        }
    }

    static SEEN: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

    extern "system" fn told(table: u64, layout: u64, context: u64, kind: u32) {
        SEEN[0].store(table, Relaxed);
        SEEN[1].store(layout, Relaxed);
        SEEN[2].store(context, Relaxed);
        SEEN[3].store(u64::from(kind), Relaxed);
        SEEN[4].fetch_add(1, Relaxed);
    }

    /// A window as the title has it, in code of a test's: a function that
    /// takes (context, layout, table) in (rcx, rdx, r8), puts them where
    /// the title has them (rsi, r12, r15), and calls a "filler" that writes
    /// a word into the table and returns rcx + 1; behind the call it
    /// returns r15 as the title's `add r15` reads it. Hooked, the filler
    /// still runs with the same registers and the layer is told.
    #[test]
    fn a_hooked_call_fills_then_tells() {
        // SAFETY: fresh memory for code, changed before it runs.
        unsafe {
            let place = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(place, 0);
            // The filler at +0x800: mov [r8], rdx ; lea rax, [rcx+1] ; ret
            let filler = [0x49, 0x89, 0x10, 0x48, 0x8d, 0x41, 0x01, 0xc3];
            std::ptr::copy_nonoverlapping(filler.as_ptr(), (place + 0x800) as *mut u8, filler.len());
            // The caller at +0x100.
            let mut code: Vec<u8> = vec![
                0x56, // push rsi
                0x41, 0x54, // push r12
                0x41, 0x57, // push r15
                0x48, 0x83, 0xec, 0x20, // sub rsp, 0x20 (8 + 24 + 32: even at the call)
                0x48, 0x89, 0xce, // mov rsi, rcx
                0x49, 0x89, 0xd4, // mov r12, rdx
                0x4d, 0x89, 0xc7, // mov r15, r8
                0x48, 0x31, 0xc9, // xor rcx, rcx
                0x48, 0x31, 0xd2, // xor rdx, rdx
                0x4d, 0x31, 0xc0, // xor r8, r8
            ];
            let window = code.len();
            code.extend(SITES[0].bytes[..9].iter());
            let call_at = place + 0x100 + code.len();
            code.extend(call_to(call_at, place + 0x800).unwrap());
            code.extend([0x4c, 0x89, 0xf8]); // mov rax, r15
            code.extend([0x48, 0x83, 0xc4, 0x20, 0x41, 0x5f, 0x41, 0x5c, 0x5e, 0xc3]); // add rsp ; pop r15 ; pop r12 ; pop rsi ; ret
            std::ptr::copy_nonoverlapping(code.as_ptr(), (place + 0x100) as *mut u8, code.len());
            let mut bytes = SITES[0].bytes[..14].to_vec();
            bytes[9..14].copy_from_slice(&code[window + 9..window + 14]);
            let bytes: &'static [u8] = Box::leak(bytes.into_boxed_slice());
            let site = Site { window: 0x100 + window, bytes, call: 9, target: 0x800, kind: 1, what: "test" };
            assert_eq!(apply(place, 0x10000, told as *const () as usize, &site), Hooked::Done);
            type F = unsafe extern "system" fn(u64, u64, *mut u64) -> u64;
            let f: F = std::mem::transmute(place + 0x100);
            let mut table = [0u64; 4];
            let back = f(0x1234, 0x5678, table.as_mut_ptr());
            assert_eq!(back, table.as_ptr() as u64, "r15 kept across the stub");
            assert_eq!(table[0], 0x5678, "the filler ran with the layout in rdx");
            assert_eq!(SEEN[0].load(Relaxed), table.as_ptr() as u64);
            assert_eq!(SEEN[1].load(Relaxed), 0x5678);
            assert_eq!(SEEN[2].load(Relaxed), 0x1234);
            assert_eq!(SEEN[3].load(Relaxed), 1);
            assert_eq!(SEEN[4].load(Relaxed), 1);
            // Another build: left alone.
            let other = Site { target: 0x900, ..site };
            assert_eq!(apply(place, 0x10000, told as *const () as usize, &other), Hooked::Differs);
        }
    }
}
