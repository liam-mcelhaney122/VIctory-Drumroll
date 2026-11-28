//! Renderer port for the title's own writes (`VICTORY_PORT_WRITES=1`, read in `victory-gpu`'s
//! `port_writes`): the title's code writes only what changes, where it wrote what was there
//! already. Two things, each with a cell of its own in `victory-gpu`:
//!
//! 1. The copy of a table into its locked buffer ([`COPY`]; with the switch). The function at
//!    image +0xb5c7b0 (238 bytes) enters a lock, locks a buffer object (`+0x4db7900`: the object
//!    from `[image+0x983c140]`, a lock record on its stack that comes back with the buffer's
//!    address at its start), copies `[image+0x983c150]` records of 64 bytes from the array at
//!    `[image+0x983c148]` with one `memcpy`, unlocks (`+0x4e8abd0`) and leaves the lock. That is
//!    a renderer's "lock, write, unlock" as a PC title has it, and it writes all of the table
//!    every time: two buffers of 0x177000 bytes in turn, 750 KB a frame each second frame, of
//!    which next to nothing differs from what the buffer holds (0.0 KB a frame in 40 frames, a
//!    few bytes in 3 or 4 of the 20 frames each was written in; run writes-ab-1). To the layer
//!    every page of it is written: 366 of the ~5,000 pages a frame the write watch finds, 1.5 MB
//!    a frame taken again and sent to the card. The call of `memcpy` is turned to code of ours
//!    that asks `victory-gpu` to do the copy; with the cell on it copies only the 4 KiB pages
//!    whose bytes differ, so the others are never written, and with it off the title's own
//!    `memcpy` is called as before.
//! 2. The flags the title raises in its objects at every use ([`SITES`]; only with
//!    `VICTORY_PORT_WRITES_FLAGS=1`: measured at nothing, see below).
//!
//! What the title does (game_scarlett_master.exe 1.0.2.1): the function at image +0x4e9d290
//! takes an object as its fourth argument and begins with `or byte ptr [r9+9Eh], 1`; the code it
//! calls with that object, at +0x4e9d800, walks four lists of objects the first one holds and
//! does `or byte ptr [obj+31h], 80h` on each. The bytes are written whether the bits are set or
//! not. These objects lie in memory the card also reads (the same 64 KiB blocks hold bytes that
//! copies for the card are kept of), so each such write is a write fault on a guarded block, the
//! block's bytes taken and sent up again, and a guard again: 49 of a frame's 157 write faults
//! were at these five instructions (fault book of run faultbook-s-1, three windows of 40
//! frames). A renderer written for a PC would not dirty a buffer to store what it holds.
//! Measured (run writes-ab-1, the patch on and off in turn): 176 write faults a frame without it,
//! 165 with it, inside what the scene changes them by: the bits are mostly not set when these
//! stores fault. Kept behind a switch of its own, off.
//!
//! Each store becomes a jump to code of ours. With the switch's cell at 0 that code does the
//! store as it was. With it at 1 it reads the byte first and does the store only if a bit would
//! change (`write_sites::or_stub`: the registers and the flags come out as the store leaves
//! them). The cell is `victory-gpu`'s, so one run can have both (`VICTORY_AB`).
//!
//! Each site's bytes are compared before anything is written; a site whose bytes differ is left
//! alone and said so (another build of the title).

pub use crate::descriptor_sites::Hooked;

/// A store of the title's: its offset in the image and its bytes.
pub struct Site {
    pub offset: usize,
    pub bytes: &'static [u8],
}

/// The five flag stores (game_scarlett_master.exe 1.0.2.1, image offsets).
pub const SITES: [Site; 5] = [
    // +0x4e9d290, its second instruction: or byte ptr [r9+9Eh], 1
    Site { offset: 0x4e9d2ae, bytes: &[0x41, 0x80, 0x89, 0x9e, 0x00, 0x00, 0x00, 0x01] },
    // +0x4e9d800, the lists at +50h, +58h, +60h of the object: or byte ptr [r9+31h], 80h
    Site { offset: 0x4e9d821, bytes: &[0x41, 0x80, 0x49, 0x31, 0x80] },
    Site { offset: 0x4e9d84f, bytes: &[0x41, 0x80, 0x49, 0x31, 0x80] },
    Site { offset: 0x4e9d87d, bytes: &[0x41, 0x80, 0x49, 0x31, 0x80] },
    // the fourth list: or byte ptr [r8+31h], 80h
    Site { offset: 0x4e9d8aa, bytes: &[0x41, 0x80, 0x48, 0x31, 0x80] },
];

/// The call of `memcpy` in the function at image +0xb5c7b0 (game_scarlett_master.exe 1.0.2.1):
/// the bytes from `mov r8d, [count]` to the end of the call, where the call's opcode lies in
/// them, and the image offset it calls (the import thunk of `memcpy`).
pub struct TableCopy {
    pub window: usize,
    pub call: usize,
    pub target: usize,
    pub bytes: &'static [u8],
}

/// `mov r8d, [rip+..]` ; `mov rdx, [rip+..]` ; `shl r8, 6` ; `call +0x5f40560`.
pub const COPY: TableCopy = TableCopy {
    window: 0xb5c83d,
    call: 18,
    target: 0x5f40560,
    bytes: &[0x44, 0x8b, 0x05, 0x0c, 0xf9, 0xcd, 0x08, 0x48, 0x8b, 0x15, 0xfd, 0xf8, 0xcd, 0x08, 0x49, 0xc1, 0xe0, 0x06, 0xe8, 0x0c, 0x3d, 0x3e, 0x05],
};

/// The code at `to` that stands for a call of `memcpy` (the one at `target`): `copier` is asked
/// first, with the call's three arguments (`extern "system" fn(*mut u8, *const u8, usize) ->
/// u8`); if it answers 0 the call goes on to `target` with them, else the destination is
/// returned as `memcpy` returns it.
fn copy_stub(to: usize, copier: usize, target: usize) -> Option<Vec<u8>> {
    let mut out = vec![0x51, 0x52, 0x41, 0x50]; // push rcx ; push rdx ; push r8
    out.extend([0x48, 0x83, 0xec, 0x20]); // sub rsp, 20h (the callee's room; the stack is aligned by the three pushes)
    out.extend([0x48, 0xb8]); // mov rax, copier
    out.extend((copier as u64).to_le_bytes());
    out.extend([0xff, 0xd0]); // call rax
    out.extend([0x48, 0x83, 0xc4, 0x20]); // add rsp, 20h
    out.extend([0x41, 0x58, 0x5a, 0x59]); // pop r8 ; pop rdx ; pop rcx
    out.extend([0x84, 0xc0]); // test al, al
    out.extend([0x75, 0x05]); // jnz done
    out.extend(crate::console_insn::jump(to + out.len(), target)?); // jmp memcpy: it returns to the title
    out.extend([0x48, 0x89, 0xc8]); // done: mov rax, rcx
    out.push(0xc3); // ret
    Some(out)
}

/// Turns the call of `copy` in the image of `size` bytes at `base` to code that asks `copier`
/// first ([`copy_stub`]). What became of it, said in the log too.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet; `copier` is such a function and
/// stays for as long as the image runs.
pub unsafe fn apply_copy(base: usize, size: usize, copier: usize, copy: &TableCopy) -> Hooked {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let done = (|| {
        if copy.window.checked_add(copy.bytes.len()).is_none_or(|end| end > size) || copy.call + 5 > copy.bytes.len() || copy.target >= size {
            return Hooked::Failed("outside the image");
        }
        let window = base + copy.window;
        // SAFETY: inside the mapped image (checked above).
        let there = unsafe { std::slice::from_raw_parts(window as *const u8, copy.bytes.len()) };
        let at = window + copy.call;
        // The bytes, and that the call in them is one of the thunk.
        let rel = i32::from_le_bytes([copy.bytes[copy.call + 1], copy.bytes[copy.call + 2], copy.bytes[copy.call + 3], copy.bytes[copy.call + 4]]);
        if there != copy.bytes || copy.bytes[copy.call] != 0xe8 || (copy.window + copy.call + 5).wrapping_add_signed(rel as isize) != copy.target {
            return Hooked::Differs;
        }
        let Some(to) = crate::console_insn::near(at) else {
            return Hooked::Failed("no room for code near the title's");
        };
        let (Some(body), Some(jump)) = (copy_stub(to, copier, base + copy.target), crate::console_insn::jump(at, to)) else {
            return Hooked::Failed("out of reach");
        };
        let mut old = 0;
        // SAFETY: our own code memory, which nothing runs yet; then the call's four bytes of
        // distance, whose page is made writable for them and put back, and which nothing runs
        // either.
        unsafe {
            std::ptr::copy_nonoverlapping(body.as_ptr(), to as *mut u8, body.len());
            if VirtualProtect(at as *const _, 5, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
                return Hooked::Failed("Windows would not make it writable");
            }
            // (A call still: only where it goes changes.)
            std::ptr::copy_nonoverlapping(jump[1..].as_ptr(), (at + 1) as *mut u8, 4);
            VirtualProtect(at as *const _, 5, old, &mut old);
            FlushInstructionCache(GetCurrentProcess(), at as *const _, 5);
        }
        Hooked::Done
    })();
    let offset = format_args!("{:#x}", copy.window + copy.call);
    match done {
        Hooked::Done => tracing::info!(site = %offset, "renderer port for writes: the title's copy of its table at title+site copies only the pages that differ while the switch is on (VICTORY_PORT_WRITES)"),
        Hooked::Differs => tracing::warn!(site = %offset, "renderer port for writes: not patched, the title's bytes there are not the ones expected (another build?)"),
        Hooked::Failed(why) => tracing::warn!(site = %offset, why, "renderer port for writes: not patched"),
    }
    done
}

/// What counts the look of a store (`counts` not 0): `[counts]` += 1 (reached), and
/// `[counts + 8]` += 1 when every bit it sets is set already (the store is left out). The flags
/// and every register come out as they went in (`pushfq` ... `popfq`).
fn count_look(store: &[u8], counts: usize) -> Option<Vec<u8>> {
    let (_, rex, modrm, rest, constant) = crate::write_sites::or_byte(store)?;
    let mut out = vec![0x9c, 0x50, 0x51]; // pushfq ; push rax ; push rcx
    // movzx eax, byte [m] (the store's own address: its base register is not the stack)
    if rex & 0x43 != 0 {
        out.push(rex & 0x43);
    }
    out.extend([0x0f, 0xb6, modrm & 0xc7]);
    out.extend(rest);
    out.extend([0x48, 0xb9]); // mov rcx, counts
    out.extend((counts as u64).to_le_bytes());
    out.extend([0xf0, 0x48, 0xff, 0x01]); // lock inc qword [rcx]
    out.extend([0x24, constant]); // and al, constant
    out.extend([0x3c, constant]); // cmp al, constant
    out.extend([0x75, 0x05]); // jne past the next
    out.extend([0xf0, 0x48, 0xff, 0x41, 0x08]); // lock inc qword [rcx+8]
    out.extend([0x59, 0x58, 0x9d]); // pop rcx ; pop rax ; popfq
    Some(out)
}

/// The code at `to` for the store `store` at `at`: the store as it was while the byte at
/// `enabled` is 0, else the store only if it would change its byte; then back behind it. With
/// `counts` (not 0), the look counts itself ([`count_look`]).
fn stub(store: &[u8], at: usize, to: usize, enabled: usize, counts: usize) -> Option<Vec<u8>> {
    let mut out = vec![0x50]; // push rax
    out.extend([0x48, 0xb8]); // mov rax, enabled
    out.extend((enabled as u64).to_le_bytes());
    out.extend([0x80, 0x38, 0x00]); // cmp byte [rax], 0
    out.push(0x58); // pop rax (the flags stay; the store, or what stands for it, sets them)
    out.extend([0x75, u8::try_from(store.len() + 5).ok()?]); // jne the look
    out.extend(store);
    out.extend(crate::console_insn::jump(to + out.len(), at + store.len())?);
    if counts != 0 {
        out.extend(count_look(store, counts)?);
    }
    let (len, look) = crate::write_sites::or_stub(store, at, to + out.len())?;
    if len != store.len() {
        return None;
    }
    out.extend(look);
    Some(out)
}

/// Changes `sites` in the image of `size` bytes at `base`; their code reads the byte at
/// `enabled`. With `counts` (not 0: two `u64` a site, in the sites' order), each look counts
/// itself and the stores it leaves out. What became of each, said in the log too.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet; `enabled` and `counts` stay valid
/// for as long as the image runs.
pub unsafe fn apply(base: usize, size: usize, enabled: usize, counts: usize, sites: &[Site]) -> Vec<Hooked> {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut room: Option<(usize, usize)> = None;
    let mut out = Vec::new();
    for (i, site) in sites.iter().enumerate() {
        let counts = if counts == 0 { 0 } else { counts + 16 * i };
        let done = (|| {
            if site.bytes.len() < 5 || site.offset.checked_add(site.bytes.len()).is_none_or(|end| end > size) {
                return Hooked::Failed("outside the image");
            }
            let at = base + site.offset;
            // SAFETY: inside the mapped image (checked above).
            let there = unsafe { std::slice::from_raw_parts(at as *const u8, site.bytes.len()) };
            if there != site.bytes {
                return Hooked::Differs;
            }
            if room.is_none() {
                room = crate::console_insn::near(at).map(|place| (place, 0));
            }
            let Some((place, used)) = room.as_mut() else {
                return Hooked::Failed("no room for code near the title's");
            };
            let to = *place + *used;
            let (Some(body), Some(jump)) = (stub(site.bytes, at, to, enabled, counts), crate::console_insn::jump(at, to)) else {
                return Hooked::Failed("not a store of the expected form, or out of reach");
            };
            if *used + body.len() > crate::console_insn::STUBS_LEN {
                return Hooked::Failed("no room for code near the title's");
            }
            let mut old = 0;
            // SAFETY: our own code memory, which nothing runs yet; then the store, whose page is
            // made writable for it and put back, and which nothing runs either.
            unsafe {
                std::ptr::copy_nonoverlapping(body.as_ptr(), to as *mut u8, body.len());
                if VirtualProtect(at as *const _, site.bytes.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
                    return Hooked::Failed("Windows would not make it writable");
                }
                std::ptr::write_bytes(at as *mut u8, 0x90, site.bytes.len());
                std::ptr::copy_nonoverlapping(jump.as_ptr(), at as *mut u8, jump.len());
                VirtualProtect(at as *const _, site.bytes.len(), old, &mut old);
                FlushInstructionCache(GetCurrentProcess(), at as *const _, site.bytes.len());
            }
            *used += body.len().next_multiple_of(16);
            Hooked::Done
        })();
        let offset = format_args!("{:#x}", site.offset);
        match done {
            Hooked::Done => tracing::info!(site = %offset, "renderer port for writes: the title's flag store at title+site looks first while the switch is on (VICTORY_PORT_WRITES)"),
            Hooked::Differs => tracing::warn!(site = %offset, "renderer port for writes: not patched, the title's bytes there are not the ones expected (another build?)"),
            Hooked::Failed(why) => tracing::warn!(site = %offset, why, "renderer port for writes: not patched"),
        }
        out.push(done);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READONLY, PAGE_READWRITE, VirtualAlloc, VirtualProtect};

    /// What the code leaves: the flags, rax (less the object's address), rcx, r8, r9 (less it).
    type Out = [u64; 5];
    type F = unsafe extern "system" fn(*mut u8, *mut Out);

    /// Code of a test's around a site's store: the object's address in the store's register and
    /// in rax, a constant in rcx, the flags cleared; then the store; then what it leaves.
    fn around(site: &Site) -> (Vec<u8>, usize) {
        // mov rax, rcx ; mov r9, rcx ; mov r8, rcx ; mov rcx, 1234h ; xor r10, r10
        let mut code = vec![0x48, 0x89, 0xc8, 0x49, 0x89, 0xc9, 0x49, 0x89, 0xc8, 0x48, 0xc7, 0xc1, 0x34, 0x12, 0, 0, 0x4d, 0x31, 0xd2];
        let at = code.len();
        code.extend(site.bytes);
        // pushfq ; pop r10 ; mov [rdx], r10 ; mov [rdx+8], rax ; mov [rdx+16], rcx ; mov [rdx+24], r8 ; mov [rdx+32], r9 ; ret
        code.extend([0x9c, 0x41, 0x5a, 0x4c, 0x89, 0x12, 0x48, 0x89, 0x42, 0x08, 0x48, 0x89, 0x4a, 0x10, 0x4c, 0x89, 0x42, 0x18, 0x4c, 0x89, 0x4a, 0x20, 0xc3]);
        (code, at)
    }

    #[test]
    fn the_sites_are_flag_stores_of_five_bytes_or_more() {
        for site in &SITES {
            assert!(site.bytes.len() >= 5);
            let (len, body) = crate::write_sites::or_stub(site.bytes, 0x1000, 0x2000).unwrap();
            assert_eq!(len, site.bytes.len());
            assert!(!body.is_empty());
        }
        // The displacement of each is where the flag's byte lies.
        assert_eq!(SITES[0].bytes[3], 0x9e);
        assert!(SITES[1..].iter().all(|s| s.bytes[3] == 0x31 && s.bytes[4] == 0x80));
    }

    /// Each site's store in code of a test's, twice, one copy changed, both run for every value
    /// the byte may have, with the switch off and on: the byte, the registers and the flags are
    /// what the store makes of them unchanged. With the switch on, a store that would change
    /// nothing writes nothing (its byte's page is read-only); with it off it writes.
    #[test]
    fn a_changed_store_does_what_it_did_and_looks_first_only_when_asked() {
        for site in &SITES {
            let (code, at) = around(site);
            let flag = site.bytes[3] as usize;
            let bits = *site.bytes.last().unwrap();
            // SAFETY: fresh memory for code and data, one copy of the code changed before it runs.
            unsafe {
                let place = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
                assert_ne!(place, 0);
                let (plain, changed) = (place, place + 0x1000);
                std::ptr::copy_nonoverlapping(code.as_ptr(), plain as *mut u8, code.len());
                std::ptr::copy_nonoverlapping(code.as_ptr(), changed as *mut u8, code.len());
                let enabled = Box::leak(Box::new(0u8)) as *mut u8;
                let mine = [Site { offset: 0x1000 + at, bytes: site.bytes }];
                let counts = Box::leak(Box::new([0u64; 2]));
                assert_eq!(apply(place, 0x10000, enabled as usize, counts.as_mut_ptr() as usize, &mine), [Hooked::Done]);
                assert_eq!(std::ptr::read((changed + at) as *const u8), 0xe9);
                let (plain, changed): (F, F) = (std::mem::transmute::<usize, F>(plain), std::mem::transmute::<usize, F>(changed));
                for on in [0u8, 1] {
                    enabled.write_volatile(on);
                    for was in 0..=255u8 {
                        let mut objects = [[0u8; 0x100]; 2];
                        objects[0][flag] = was;
                        objects[1][flag] = was;
                        let mut out: [Out; 2] = [[0; 5]; 2];
                        plain(objects[0].as_mut_ptr(), &mut out[0]);
                        changed(objects[1].as_mut_ptr(), &mut out[1]);
                        assert_eq!(objects[0], objects[1], "{was:x} | {bits:x}, switch {on}");
                        assert_eq!(objects[1][flag], was | bits);
                        for (o, object) in out.iter_mut().zip(&objects) {
                            // (AF is left as it likes.)
                            o[0] &= 0x8c5;
                            for i in [1, 3, 4] {
                                o[i] = o[i].wrapping_sub(object.as_ptr() as u64);
                            }
                        }
                        assert_eq!(out[0], out[1], "{was:x} | {bits:x}, switch {on}");
                    }
                }
                // The looks counted: 256 values with the switch on, and those of them with
                // every bit set already left out.
                let set = (0..=255u8).filter(|v| v & bits == bits).count() as u64;
                assert_eq!(counts[0], 256, "{:#x}", site.offset);
                assert_eq!(counts[1], set);
                // An object on a page of its own, its flag set, the page read-only: with the
                // switch on the changed code writes nothing (a write would end the test).
                let data = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as *mut u8;
                data.add(flag).write(bits | 0x22);
                let mut old = 0;
                VirtualProtect(data.cast(), 0x1000, PAGE_READONLY, &mut old);
                enabled.write_volatile(1);
                let mut out: Out = [0; 5];
                changed(data, &mut out);
                assert_eq!(data.add(flag).read(), bits | 0x22);
                VirtualProtect(data.cast(), 0x1000, PAGE_READWRITE, &mut old);
            }
        }
    }

    /// What a test's copier was asked, and what it is to answer.
    static ASKED: std::sync::Mutex<Vec<(usize, usize, usize)>> = std::sync::Mutex::new(Vec::new());
    static ANSWER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    extern "system" fn copier(to: *mut u8, from: *const u8, n: usize) -> u8 {
        ASKED.lock().unwrap().push((to as usize, from as usize, n));
        ANSWER.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The window's bytes in code of a test's, with its two loads pointed at the test's own
    /// count and source and its call at a routine of the test's that stands for `memcpy`
    /// (it copies, and counts its calls): changed, the copier is asked with the call's
    /// arguments; answered 0, the routine is called with them as before; answered 1 it is not,
    /// and the destination comes back as `memcpy` returns it.
    #[test]
    fn the_copy_asks_first_and_goes_on_to_memcpy_or_not() {
        use std::sync::atomic::Ordering::Relaxed;
        // SAFETY: fresh memory for code and data of the test's own.
        unsafe {
            let place = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(place, 0);
            // The stand-in for memcpy at +0x800: count its call at [+0x900], then
            // push rsi ; push rdi ; mov rax, rcx ; mov rdi, rcx ; mov rsi, rdx ; mov rcx, r8 ; rep movsb ; pop rdi ; pop rsi ; ret
            let thunk = [0xff, 0x05, 0xfa, 0x00, 0x00, 0x00, 0x56, 0x57, 0x48, 0x89, 0xc8, 0x48, 0x89, 0xcf, 0x48, 0x89, 0xd6, 0x4c, 0x89, 0xc1, 0xf3, 0xa4, 0x5f, 0x5e, 0xc3];
            std::ptr::copy_nonoverlapping(thunk.as_ptr(), (place + 0x800) as *mut u8, thunk.len());
            let calls = (place + 0x900) as *mut u32;
            // fn(dst: rcx) -> rax, at +0x100: sub rsp, 28h ; the window ; add rsp, 28h ; ret
            let mut code: Vec<u8> = vec![0x48, 0x83, 0xec, 0x28];
            let at = 0x100 + code.len();
            let mut window = COPY.bytes.to_vec();
            // mov r8d, [rip+..]: the count at +0xa00; mov rdx, [rip+..]: the source's address at +0xa08.
            window[3..7].copy_from_slice(&((0xa00 - (at + 7)) as i32).to_le_bytes());
            window[10..14].copy_from_slice(&((0xa08 - (at + 14)) as i32).to_le_bytes());
            window[19..23].copy_from_slice(&((0x800 - (at + 23)) as i32).to_le_bytes());
            code.extend(&window);
            code.extend([0x48, 0x83, 0xc4, 0x28, 0xc3]);
            std::ptr::copy_nonoverlapping(code.as_ptr(), (place + 0x100) as *mut u8, code.len());
            let source: Vec<u8> = (0..192u32).map(|i| i as u8 ^ 0x5a).collect();
            ((place + 0xa00) as *mut u32).write(3);
            ((place + 0xa08) as *mut usize).write(source.as_ptr() as usize);
            let bytes: &'static [u8] = Box::leak(window.into_boxed_slice());
            let mine = TableCopy { window: at, call: COPY.call, target: 0x800, bytes };
            let f: unsafe extern "system" fn(*mut u8) -> *mut u8 = std::mem::transmute::<usize, _>(place + 0x100);
            // As it is: the stand-in copies 3 * 64 bytes.
            let mut plain = [0u8; 200];
            assert_eq!(f(plain.as_mut_ptr()), plain.as_mut_ptr());
            assert_eq!((&plain[..192], &plain[192..], calls.read()), (&source[..], &[0u8; 8][..], 1));
            // Changed, the copier answering 0: asked, and copied by the stand-in as before.
            assert_eq!(apply_copy(place, 0x10000, copier as *const () as usize, &mine), Hooked::Done);
            assert_eq!(std::ptr::read((place + at + mine.call) as *const u8), 0xe8, "a call still");
            let mut dst = [0u8; 200];
            assert_eq!(f(dst.as_mut_ptr()), dst.as_mut_ptr());
            assert_eq!((&dst[..192], calls.read()), (&source[..], 2));
            assert_eq!(ASKED.lock().unwrap().pop(), Some((dst.as_ptr() as usize, source.as_ptr() as usize, 192)));
            // Answering 1: asked, the stand-in not called, the destination returned.
            ANSWER.store(1, Relaxed);
            let mut left = [7u8; 200];
            assert_eq!(f(left.as_mut_ptr()), left.as_mut_ptr());
            assert_eq!((left, calls.read()), ([7u8; 200], 2));
            assert_eq!(ASKED.lock().unwrap().pop(), Some((left.as_ptr() as usize, source.as_ptr() as usize, 192)));
            ANSWER.store(0, Relaxed);
            // Other bytes: left alone.
            let mut other = mine.bytes.to_vec();
            other[17] = 5; // shl r8, 5
            let other = TableCopy { window: mine.window, call: mine.call, target: mine.target, bytes: Box::leak(other.into_boxed_slice()) };
            assert_eq!(apply_copy(place, 0x10000, copier as *const () as usize, &other), Hooked::Differs);
            // A call of something else than the thunk named: left alone.
            let before = std::slice::from_raw_parts((place + at) as *const u8, 23).to_vec();
            let again = TableCopy { window: mine.window, call: mine.call, target: 0x810, bytes: Box::leak(before.clone().into_boxed_slice()) };
            assert_eq!(apply_copy(place, 0x10000, copier as *const () as usize, &again), Hooked::Differs);
            assert_eq!(std::slice::from_raw_parts((place + at) as *const u8, 23), &before[..]);
        }
    }

    #[test]
    fn the_copy_site_is_a_call_of_the_memcpy_thunk() {
        assert_eq!(COPY.bytes[COPY.call], 0xe8);
        let rel = i32::from_le_bytes(COPY.bytes[COPY.call + 1..COPY.call + 5].try_into().unwrap());
        assert_eq!((COPY.window + COPY.call + 5).wrapping_add_signed(rel as isize), COPY.target);
        // shl r8, 6 ahead of it: records of 64 bytes.
        assert_eq!(&COPY.bytes[14..18], &[0x49, 0xc1, 0xe0, 0x06]);
    }

    #[test]
    fn other_bytes_are_left_alone() {
        // SAFETY: fresh memory of our own.
        unsafe {
            let place = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as *mut u8;
            // or byte ptr [r9+9Fh], 1: another field.
            let bytes = [0x41u8, 0x80, 0x89, 0x9f, 0x00, 0x00, 0x00, 0x01];
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), place.add(0x100), bytes.len());
            let mine = [Site { offset: 0x100, bytes: SITES[0].bytes }];
            assert_eq!(apply(place as usize, 0x10000, 0x1000, 0, &mine), [Hooked::Differs]);
            assert_eq!(std::slice::from_raw_parts(place.add(0x100), bytes.len()), &bytes[..]);
            let outside = [Site { offset: 0xfffc, bytes: SITES[0].bytes }];
            assert!(matches!(apply(place as usize, 0x10000, 0x1000, 0, &outside)[..], [Hooked::Failed(_)]));
        }
    }
}
