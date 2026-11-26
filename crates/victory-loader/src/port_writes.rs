//! Renderer port for the title's own writes (`VICTORY_PORT_WRITES=1`, read in `victory-gpu`'s
//! `port_writes`): the flags the title raises in its objects at every use are raised only when
//! they are not set.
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

/// The code at `to` for the store `store` at `at`: the store as it was while the byte at
/// `enabled` is 0, else the store only if it would change its byte; then back behind it.
fn stub(store: &[u8], at: usize, to: usize, enabled: usize) -> Option<Vec<u8>> {
    let mut out = vec![0x50]; // push rax
    out.extend([0x48, 0xb8]); // mov rax, enabled
    out.extend((enabled as u64).to_le_bytes());
    out.extend([0x80, 0x38, 0x00]); // cmp byte [rax], 0
    out.push(0x58); // pop rax (the flags stay; the store, or what stands for it, sets them)
    out.extend([0x75, u8::try_from(store.len() + 5).ok()?]); // jne the look
    out.extend(store);
    out.extend(crate::console_insn::jump(to + out.len(), at + store.len())?);
    let (len, look) = crate::write_sites::or_stub(store, at, to + out.len())?;
    if len != store.len() {
        return None;
    }
    out.extend(look);
    Some(out)
}

/// Changes `sites` in the image of `size` bytes at `base`; their code reads the byte at
/// `enabled`. What became of each, said in the log too.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet; `enabled` stays valid for as long as
/// the image runs.
pub unsafe fn apply(base: usize, size: usize, enabled: usize, sites: &[Site]) -> Vec<Hooked> {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut room: Option<(usize, usize)> = None;
    let mut out = Vec::new();
    for site in sites {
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
            let (Some(body), Some(jump)) = (stub(site.bytes, at, to, enabled), crate::console_insn::jump(at, to)) else {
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
                assert_eq!(apply(place, 0x10000, enabled as usize, &mine), [Hooked::Done]);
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

    #[test]
    fn other_bytes_are_left_alone() {
        // SAFETY: fresh memory of our own.
        unsafe {
            let place = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as *mut u8;
            // or byte ptr [r9+9Fh], 1: another field.
            let bytes = [0x41u8, 0x80, 0x89, 0x9f, 0x00, 0x00, 0x00, 0x01];
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), place.add(0x100), bytes.len());
            let mine = [Site { offset: 0x100, bytes: SITES[0].bytes }];
            assert_eq!(apply(place as usize, 0x10000, 0x1000, &mine), [Hooked::Differs]);
            assert_eq!(std::slice::from_raw_parts(place.add(0x100), bytes.len()), &bytes[..]);
            let outside = [Site { offset: 0xfffc, bytes: SITES[0].bytes }];
            assert!(matches!(apply(place as usize, 0x10000, 0x1000, &outside)[..], [Hooked::Failed(_)]));
        }
    }
}
