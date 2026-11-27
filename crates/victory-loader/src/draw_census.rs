//! The draw census (`VICTORY_DRAW_CENSUS=1`, diagnostics; `victory_gpu::drawcensus`):
//! hooks that only count, on the title's draw path above the graphics API.
//!
//! Read in the title's image (game_scarlett_master.exe 1.0.2.1, image offsets;
//! scratch `dis.py`, `xrefs.py`; notes `re_notes/drawcmds.md`, `drawcensus.md`):
//!
//! - The pass dispatcher (+0x43c3890) is the whole function `mov edx,[rcx+0x18]
//!   / mov rax,[rcx+8] / mov rcx,[rcx+0x10] / rex jmp rax` (14 bytes): a pass is
//!   `fn(arg, param)`. Its only direct callers are the scheduler's inline path
//!   (+0x43c3f6e) and the recording worker (+0x43c458c); neither reads what it
//!   returns (both write `eax` next). Patched: a jump to a stub that tells the
//!   layer the pass begins, calls the pass as the dispatcher would, and tells
//!   the layer it ended.
//! - The draw loop's dispatch (+0x139ed2: `mov rax,[r13] / call [rax+0x30]`,
//!   7 bytes, no jump lands inside them; `rcx` is the entity, `rdx` the
//!   parameters). Patched: a jump to a stub that tells the layer the entity
//!   (and its vtable), makes the same call with the same stack, tells the
//!   layer it returned, and jumps back behind the call (+0x139ed9). Nothing
//!   behind the call reads what the handler left in volatile registers
//!   (`mov cl,1 / mov eax,ebx`, then reloads from the stack).
//! - Entries of functions whose first bytes are pushes of registers (position
//!   independent, no jump into them: `xrefs.py` finds only calls and one tail
//!   jump of the entry itself): the draw loop (+0x139bb0), three draw
//!   wrappers, eight indirect-execute wrappers, the constant copy (+0x4d9f200)
//!   and the buffer view made anew (+0x4d9f510). Patched: the first whole
//!   pushes (6 bytes) move to a stub that first tells the layer (site, return
//!   address, the four argument registers), restores every argument register
//!   (`rcx`, `rdx`, `r8`, `r9`, `xmm0`-`xmm3`) and `rax`, `r10`, `r11`, runs
//!   the moved pushes and jumps back.
//!
//! Every site's bytes are compared before anything is written; a site that
//! differs is left alone and said so. Nothing is written unless every site is
//! as expected (a census with holes would count wrongly), and nothing of the
//! image has run when this is applied.

pub use crate::descriptor_sites::Hooked;

/// An entry patched to tell the layer: its offset, the bytes expected there
/// (more than are moved, for identity), how many are moved, what it is.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    pub at: usize,
    pub bytes: &'static [u8],
    pub moved: usize,
    pub site: u32,
    pub what: &'static str,
}

/// What an entry site is, for the layer (`victory_gpu::drawcensus::Site`).
pub mod site {
    pub const LOOP: u32 = 0;
    pub const DRAW_INDEXED_A: u32 = 1;
    pub const DRAW_INDEXED_B: u32 = 2;
    pub const DRAW_EITHER: u32 = 3;
    /// Eight indirect wrappers: `INDIRECT + k`.
    pub const INDIRECT: u32 = 4;
    pub const CONSTANT_COPY: u32 = 12;
    pub const VIEW_MADE: u32 = 13;
    /// A table given from outside the fill (+0x4fa8620).
    pub const GIVEN: u32 = 14;
    pub const COUNT: u32 = 15;
}

const PUSH_4: &[u8] = &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57]; // r15 r14 r13 r12 rsi rdi
const PUSH_3: &[u8] = &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48]; // r15 r14 r12 rsi rdi rbx, rex.w

/// game_scarlett_master.exe 1.0.2.1 (all read; `drawcensus.md` section 2).
pub const ENTRIES: [Entry; 14] = [
    Entry { at: 0x139bb0, bytes: PUSH_4, moved: 6, site: site::LOOP, what: "the draw loop" },
    Entry { at: 0x248ce00, bytes: PUSH_4, moved: 6, site: site::DRAW_INDEXED_A, what: "draw indexed (+0x248ce00)" },
    Entry { at: 0x274750, bytes: PUSH_4, moved: 6, site: site::DRAW_INDEXED_B, what: "draw indexed (+0x274750)" },
    Entry { at: 0xbfa70, bytes: PUSH_4, moved: 6, site: site::DRAW_EITHER, what: "draw or draw indexed (+0xbfa70)" },
    Entry { at: 0x248ca90, bytes: PUSH_4, moved: 6, site: site::INDIRECT, what: "execute indirect (+0x248ca90)" },
    Entry { at: 0x248cbe0, bytes: PUSH_4, moved: 6, site: site::INDIRECT + 1, what: "execute indirect (+0x248cbe0)" },
    Entry { at: 0x248d000, bytes: PUSH_4, moved: 6, site: site::INDIRECT + 2, what: "execute indirect (+0x248d000)" },
    Entry { at: 0x248d1b0, bytes: PUSH_3, moved: 6, site: site::INDIRECT + 3, what: "execute indirect (+0x248d1b0)" },
    Entry { at: 0x248d350, bytes: PUSH_4, moved: 6, site: site::INDIRECT + 4, what: "execute indirect (+0x248d350)" },
    Entry { at: 0x248d500, bytes: PUSH_3, moved: 6, site: site::INDIRECT + 5, what: "execute indirect (+0x248d500)" },
    Entry { at: 0x4e33e10, bytes: PUSH_4, moved: 6, site: site::INDIRECT + 6, what: "execute indirect (+0x4e33e10)" },
    Entry { at: 0x555e800, bytes: PUSH_3, moved: 6, site: site::INDIRECT + 7, what: "execute indirect (+0x555e800)" },
    Entry { at: 0x4d9f200, bytes: PUSH_3, moved: 6, site: site::CONSTANT_COPY, what: "constant buffer made from bytes (+0x4d9f200)" },
    Entry { at: 0x4d9f510, bytes: PUSH_3, moved: 6, site: site::VIEW_MADE, what: "buffer view made from bytes (+0x4d9f510)" },
];

/// A table given to the context from outside the fill (+0x4fa8620, 46
/// bytes: `test r8,r8 / je +0x4fa8632 / ...`, then the table's card address
/// into `[ctx+0x32160+k*8]` and the class's dirty bits; read; callers
/// +0x4d5880 and +0x4fa7ad0). Its first five bytes hold a short branch: the
/// stub runs `test r8,r8` and the branch as `je rel32` to the same target.
pub const GIVEN: usize = 0x4fa8620;
pub const GIVEN_BYTES: &[u8] = &[0x4d, 0x85, 0xc0, 0x74, 0x0d, 0x48, 0x8b, 0x05];
/// Where its branch goes.
pub const GIVEN_TAKEN: usize = 0x4fa8632;

/// The pass dispatcher, whole.
pub const DISPATCHER: usize = 0x43c3890;
pub const DISPATCHER_BYTES: &[u8] = &[0x8b, 0x51, 0x18, 0x48, 0x8b, 0x41, 0x08, 0x48, 0x8b, 0x49, 0x10, 0x48, 0xff, 0xe0, 0xcc, 0xcc];

/// The draw loop's virtual call and what lies around it (from +0x139eca:
/// `mov rdx,[rsp+0x78] / mov [rsi+0x34],eax / mov rax,[r13] / call [rax+0x30]
/// / mov cl,1`).
pub const DISPATCH_WINDOW: usize = 0x139eca;
pub const DISPATCH_BYTES: &[u8] = &[0x48, 0x8b, 0x54, 0x24, 0x78, 0x89, 0x46, 0x34, 0x49, 0x8b, 0x45, 0x00, 0xff, 0x50, 0x30, 0xb1, 0x01];
/// Where in the window the patched seven bytes start, and how many.
pub const DISPATCH_AT: usize = 8;
pub const DISPATCH_LEN: usize = 7;

/// The layer's functions the stubs call.
#[derive(Debug, Clone, Copy)]
pub struct Hooks {
    /// `extern "system" fn(site: u32, ret: u64, regs: *const [u64; 4])`,
    /// `regs` = [r9, r8, rdx, rcx].
    pub entry: usize,
    /// `extern "system" fn(pass: u64) -> u64` (a token).
    pub pass_begin: usize,
    /// `extern "system" fn(token: u64)`.
    pub pass_end: usize,
    /// `extern "system" fn(entity: u64, vtable: u64)`.
    pub entity_begin: usize,
    /// `extern "system" fn()`.
    pub entity_end: usize,
}

fn rel32(from_end: usize, to: usize) -> Option<[u8; 4]> {
    Some(i32::try_from(to as i64 - from_end as i64).ok()?.to_le_bytes())
}

fn mov_rax(code: &mut Vec<u8>, value: usize) {
    code.extend([0x48, 0xb8]);
    code.extend((value as u64).to_le_bytes());
}

/// The stub of an entry placed at `stub`: tell `hook`, then the moved bytes,
/// then back to `back`.
fn entry_stub(stub: usize, site: u32, hook: usize, moved: &[u8], je_to: Option<usize>, back: usize) -> Option<Vec<u8>> {
    // At the stub the stack is 8 past a multiple of 16 (the caller's call).
    let mut code = vec![
        0x51, // push rcx
        0x52, // push rdx
        0x41, 0x50, // push r8
        0x41, 0x51, // push r9
        0x50, // push rax
        0x41, 0x52, // push r10
        0x41, 0x53, // push r11: seven pushes, a multiple of 16 now
        0x48, 0x83, 0xec, 0x60, // sub rsp, 0x60: home space and xmm0-3
        0x0f, 0x11, 0x44, 0x24, 0x20, // movups [rsp+0x20], xmm0
        0x0f, 0x11, 0x4c, 0x24, 0x30, // movups [rsp+0x30], xmm1
        0x0f, 0x11, 0x54, 0x24, 0x40, // movups [rsp+0x40], xmm2
        0x0f, 0x11, 0x5c, 0x24, 0x50, // movups [rsp+0x50], xmm3
        0xb9, // mov ecx, site
    ];
    code.extend(site.to_le_bytes());
    code.extend([0x48, 0x8b, 0x94, 0x24, 0x98, 0x00, 0x00, 0x00]); // mov rdx, [rsp+0x98]: the return address
    code.extend([0x4c, 0x8d, 0x44, 0x24, 0x78]); // lea r8, [rsp+0x78]: r9, r8, rdx, rcx as pushed
    mov_rax(&mut code, hook);
    code.extend([0xff, 0xd0]); // call rax
    code.extend([
        0x0f, 0x10, 0x44, 0x24, 0x20, // movups xmm0, [rsp+0x20]
        0x0f, 0x10, 0x4c, 0x24, 0x30, // movups xmm1, [rsp+0x30]
        0x0f, 0x10, 0x54, 0x24, 0x40, // movups xmm2, [rsp+0x40]
        0x0f, 0x10, 0x5c, 0x24, 0x50, // movups xmm3, [rsp+0x50]
        0x48, 0x83, 0xc4, 0x60, // add rsp, 0x60
        0x41, 0x5b, 0x41, 0x5a, 0x58, 0x41, 0x59, 0x41, 0x58, 0x5a, 0x59, // pop r11 r10 rax r9 r8 rdx rcx
    ]);
    code.extend_from_slice(moved);
    if let Some(taken) = je_to {
        code.extend([0x0f, 0x84]); // je rel32
        let end = stub + code.len() + 4;
        code.extend(rel32(end, taken)?);
    }
    code.push(0xe9);
    let end = stub + code.len() + 4;
    code.extend(rel32(end, back)?);
    Some(code)
}

/// The dispatcher's stub: begin, the pass, end, return.
fn dispatcher_stub(begin: usize, end: usize) -> Vec<u8> {
    let mut code = vec![
        0x53, // push rbx
        0x56, // push rsi
        0x48, 0x83, 0xec, 0x28, // sub rsp, 0x28: a multiple of 16 with the return address
        0x48, 0x89, 0xcb, // mov rbx, rcx: the pass record
    ];
    mov_rax(&mut code, begin);
    code.extend([0xff, 0xd0]); // call rax
    code.extend([
        0x48, 0x89, 0xc6, // mov rsi, rax: the token
        0x8b, 0x53, 0x18, // mov edx, [rbx+0x18]
        0x48, 0x8b, 0x43, 0x08, // mov rax, [rbx+8]
        0x48, 0x8b, 0x4b, 0x10, // mov rcx, [rbx+0x10]
        0xff, 0xd0, // call rax: the pass
        0x48, 0x89, 0xc3, // mov rbx, rax: what it returned
        0x48, 0x89, 0xf1, // mov rcx, rsi
    ]);
    mov_rax(&mut code, end);
    code.extend([0xff, 0xd0]); // call rax
    code.extend([
        0x48, 0x89, 0xd8, // mov rax, rbx
        0x48, 0x83, 0xc4, 0x28, // add rsp, 0x28
        0x5e, 0x5b, // pop rsi ; pop rbx
        0xc3, // ret
    ]);
    code
}

/// The draw loop's dispatch stub placed at `stub`, back to `back`.
fn dispatch_stub(stub: usize, begin: usize, end: usize, back: usize) -> Option<Vec<u8>> {
    // The stack is as at the loop's call: a multiple of 16.
    let mut code = vec![
        0x51, // push rcx: the entity
        0x52, // push rdx: the parameters
        0x48, 0x83, 0xec, 0x20, // sub rsp, 0x20
        0x48, 0x8b, 0x11, // mov rdx, [rcx]: the vtable
    ];
    mov_rax(&mut code, begin);
    code.extend([0xff, 0xd0]); // call rax
    code.extend([
        0x48, 0x83, 0xc4, 0x20, // add rsp, 0x20
        0x5a, 0x59, // pop rdx ; pop rcx
        0x49, 0x8b, 0x45, 0x00, // mov rax, [r13]
        0xff, 0x50, 0x30, // call [rax+0x30]
        0x48, 0x83, 0xec, 0x20, // sub rsp, 0x20
    ]);
    mov_rax(&mut code, end);
    code.extend([0xff, 0xd0]); // call rax
    code.extend([0x48, 0x83, 0xc4, 0x20]); // add rsp, 0x20
    code.push(0xe9);
    let end_at = stub + code.len() + 4;
    code.extend(rel32(end_at, back)?);
    Some(code)
}

/// What [`apply`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// Whether every site was patched (nothing is, otherwise).
    pub done: bool,
    /// The sites whose bytes differ (by offset).
    pub differs: Vec<usize>,
    pub why: Option<&'static str>,
}

/// Patches every site of the census in the image of `size` bytes at `base`
/// to call `hooks`, if every site's bytes are the ones expected; else none.
///
/// # Safety
/// `base` is the mapped image, nothing of which runs yet; the hooks are
/// functions of the signatures in [`Hooks`] that stay loaded.
pub unsafe fn apply(base: usize, size: usize, hooks: Hooks) -> Applied {
    let mut differs = Vec::new();
    let read = |at: usize, len: usize| -> Option<&[u8]> {
        // SAFETY: inside the mapped image (checked).
        (at.checked_add(len)? <= size).then(|| unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) })
    };
    for e in &ENTRIES {
        if read(e.at, e.bytes.len()) != Some(e.bytes) || e.moved > e.bytes.len() || e.moved < 5 {
            differs.push(e.at);
        }
    }
    if read(GIVEN, GIVEN_BYTES.len()) != Some(GIVEN_BYTES) {
        differs.push(GIVEN);
    }
    if read(DISPATCHER, DISPATCHER_BYTES.len()) != Some(DISPATCHER_BYTES) {
        differs.push(DISPATCHER);
    }
    if read(DISPATCH_WINDOW, DISPATCH_BYTES.len()) != Some(DISPATCH_BYTES) {
        differs.push(DISPATCH_WINDOW);
    }
    let fail = |differs: Vec<usize>, why: &'static str| {
        tracing::warn!(differs = ?differs.iter().map(|d| format!("{d:#x}")).collect::<Vec<_>>(), why, "draw census: not patched");
        Applied { done: false, differs, why: Some(why) }
    };
    if !differs.is_empty() {
        return fail(differs, "the title's bytes are not the ones expected (another build?)");
    }
    let Some(room) = crate::console_insn::near(base) else {
        return fail(differs, "no room for code near the title's");
    };
    // Every stub in one block of our own near the image; built first, written
    // after, then the title's bytes.
    let mut stubs: Vec<u8> = Vec::new();
    let mut jumps: Vec<(usize, Vec<u8>)> = Vec::new();
    let place = |stubs: &mut Vec<u8>, build: &dyn Fn(usize) -> Option<Vec<u8>>| -> Option<usize> {
        while stubs.len() % 16 != 0 {
            stubs.push(0xcc);
        }
        let at = room + stubs.len();
        stubs.extend(build(at)?);
        Some(at)
    };
    let jump = |from: usize, to: usize, len: usize| -> Option<Vec<u8>> {
        let mut out = vec![0xe9];
        out.extend(rel32(from + 5, to)?);
        out.resize(len, 0xcc);
        Some(out)
    };
    for e in &ENTRIES {
        let at = base + e.at;
        let built = place(&mut stubs, &|s| entry_stub(s, e.site, hooks.entry, &e.bytes[..e.moved], None, at + e.moved));
        let Some(stub) = built else {
            return fail(differs, "out of reach");
        };
        let Some(j) = jump(at, stub, e.moved) else {
            return fail(differs, "out of reach");
        };
        jumps.push((at, j));
    }
    {
        let at = base + GIVEN;
        let Some(stub) = place(&mut stubs, &|s| entry_stub(s, site::GIVEN, hooks.entry, &GIVEN_BYTES[..3], Some(base + GIVEN_TAKEN), at + 5)) else {
            return fail(differs, "out of reach");
        };
        let Some(j) = jump(at, stub, 5) else {
            return fail(differs, "out of reach");
        };
        jumps.push((at, j));
    }
    {
        let at = base + DISPATCHER;
        let Some(stub) = place(&mut stubs, &|_| Some(dispatcher_stub(hooks.pass_begin, hooks.pass_end))) else {
            return fail(differs, "out of reach");
        };
        let Some(j) = jump(at, stub, 5) else {
            return fail(differs, "out of reach");
        };
        jumps.push((at, j));
    }
    {
        let at = base + DISPATCH_WINDOW + DISPATCH_AT;
        let back = at + DISPATCH_LEN;
        let Some(stub) = place(&mut stubs, &|s| dispatch_stub(s, hooks.entity_begin, hooks.entity_end, back)) else {
            return fail(differs, "out of reach");
        };
        let Some(j) = jump(at, stub, DISPATCH_LEN) else {
            return fail(differs, "out of reach");
        };
        jumps.push((at, j));
    }
    if stubs.len() > crate::console_insn::STUBS_LEN {
        return fail(differs, "the stubs do not fit");
    }
    // SAFETY: our own code memory, which nothing runs yet; then the title's
    // bytes, whose pages are made writable for them and put back, and which
    // nothing runs either.
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
        use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        std::ptr::copy_nonoverlapping(stubs.as_ptr(), room as *mut u8, stubs.len());
        FlushInstructionCache(GetCurrentProcess(), room as *const _, stubs.len());
        for (at, bytes) in &jumps {
            let mut old = 0;
            if VirtualProtect(*at as *const _, bytes.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
                // (Nothing of the image runs yet: what was written stays
                // harmless; the layer is told the census is off.)
                return fail(differs, "Windows would not make it writable");
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), *at as *mut u8, bytes.len());
            VirtualProtect(*at as *const _, bytes.len(), old, &mut old);
            FlushInstructionCache(GetCurrentProcess(), *at as *const _, bytes.len());
        }
    }
    tracing::info!(sites = jumps.len(), stubs = stubs.len(), "draw census: the pass dispatcher, the draw loop's dispatch and {} entries tell the layer (VICTORY_DRAW_CENSUS)", ENTRIES.len());
    Applied { done: true, differs, why: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};

    #[test]
    fn the_sites_are_as_read() {
        for e in &ENTRIES {
            assert!(e.moved >= 5 && e.moved <= e.bytes.len(), "{}", e.what);
            // Whole pushes: each `41 5x` is two bytes, so the moved part ends
            // on an instruction.
            assert_eq!(&e.bytes[..6], &[0x41, 0x57, 0x41, 0x56, 0x41, e.bytes[5]]);
            assert!(matches!(e.bytes[5], 0x55 | 0x54));
            assert!(e.site < site::COUNT);
        }
        let mut sites: Vec<u32> = ENTRIES.iter().map(|e| e.site).collect();
        sites.sort_unstable();
        sites.dedup();
        assert_eq!(sites.len(), ENTRIES.len());
        assert_eq!(&DISPATCH_BYTES[DISPATCH_AT..DISPATCH_AT + DISPATCH_LEN], &[0x49, 0x8b, 0x45, 0x00, 0xff, 0x50, 0x30]);
    }

    static SEEN: Mutex<Vec<(u32, u64, [u64; 4])>> = Mutex::new(Vec::new());
    static PASSES: AtomicU64 = AtomicU64::new(0);
    static ENDS: AtomicU64 = AtomicU64::new(0);
    static ENTITY: AtomicU64 = AtomicU64::new(0);
    static ENTITY_ENDS: AtomicU64 = AtomicU64::new(0);

    extern "system" fn entry(site: u32, ret: u64, regs: *const [u64; 4]) {
        // SAFETY: the stub passes its saved registers.
        let regs = unsafe { *regs };
        SEEN.lock().unwrap().push((site, ret, regs));
    }
    extern "system" fn pass_begin(pass: u64) -> u64 {
        PASSES.store(pass, Relaxed);
        0x77
    }
    extern "system" fn pass_end(token: u64) {
        ENDS.fetch_add(token, Relaxed);
    }
    extern "system" fn entity_begin(entity: u64, vtable: u64) {
        ENTITY.store(entity ^ vtable, Relaxed);
    }
    extern "system" fn entity_end() {
        ENTITY_ENDS.fetch_add(1, Relaxed);
    }

    /// An image of a test's: every site's expected bytes at its offset;
    /// patched, each function still does what it did, and the layer is told.
    #[test]
    fn a_patched_image_runs_as_before_and_tells() {
        let size = 0x560_0000;
        // SAFETY: fresh memory, written before anything of it runs.
        unsafe {
            let base = VirtualAlloc(std::ptr::null(), size, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(base, 0);
            let put = |at: usize, bytes: &[u8]| std::ptr::copy_nonoverlapping(bytes.as_ptr(), (base + at) as *mut u8, bytes.len());
            for e in &ENTRIES {
                put(e.at, e.bytes);
            }
            put(DISPATCHER, DISPATCHER_BYTES);
            put(GIVEN, GIVEN_BYTES);
            put(DISPATCH_WINDOW, DISPATCH_BYTES);
            let hooks = Hooks {
                entry: entry as *const () as usize,
                pass_begin: pass_begin as *const () as usize,
                pass_end: pass_end as *const () as usize,
                entity_begin: entity_begin as *const () as usize,
                entity_end: entity_end as *const () as usize,
            };
            // Another build first: nothing written.
            put(0x248d500 + 2, &[0x90]);
            let other = apply(base, size, hooks);
            assert!(!other.done);
            assert_eq!(other.differs, vec![0x248d500]);
            assert_eq!(std::slice::from_raw_parts((base + 0x139bb0) as *const u8, 6), &ENTRIES[0].bytes[..6]);
            put(0x248d500, PUSH_3);
            let done = apply(base, size, hooks);
            assert!(done.done, "{done:?}");
            for e in &ENTRIES {
                // Behind the moved pushes: pop them, return rcx+rdx+r8+r9 in
                // rax and xmm0+xmm1 in xmm0.
                let mut tail: Vec<u8> = if e.bytes[5] == 0x55 { vec![0x41, 0x5d, 0x41, 0x5e, 0x41, 0x5f] } else { vec![0x41, 0x5c, 0x41, 0x5e, 0x41, 0x5f] };
                tail.extend([0x48, 0x8d, 0x04, 0x11, 0x4c, 0x01, 0xc0, 0x4c, 0x01, 0xc8, 0xf3, 0x0f, 0x58, 0xc1, 0xc3]);
                put(e.at + 6, &tail);
                type F = unsafe extern "system" fn(u64, u64, u64, u64) -> u64;
                let f: F = std::mem::transmute(base + e.at);
                SEEN.lock().unwrap().clear();
                assert_eq!(f(1, 20, 300, 4000), 4321, "{}", e.what);
                let seen = SEEN.lock().unwrap().clone();
                assert_eq!(seen.len(), 1);
                assert_eq!(seen[0].0, e.site);
                assert_eq!(seen[0].2, [4000, 300, 20, 1]);
                type G = unsafe extern "system" fn(f32, f32, u64, u64) -> f32;
                let g: G = std::mem::transmute(base + e.at);
                assert_eq!(g(1.5, 2.0, 3, 4), 3.5, "xmm arguments kept: {}", e.what);
            }
            // The given table: behind the moved part `mov eax, 1 ; ret`, at
            // the branch's target `xor eax, eax ; ret`.
            put(GIVEN + 5, &[0xb8, 0x01, 0x00, 0x00, 0x00, 0xc3]);
            put(GIVEN_TAKEN, &[0x31, 0xc0, 0xc3]);
            type T3 = unsafe extern "system" fn(u64, u64, u64) -> u64;
            let given: T3 = std::mem::transmute(base + GIVEN);
            SEEN.lock().unwrap().clear();
            assert_eq!(given(1, 2, 0x1000), 1);
            assert_eq!(given(1, 2, 0), 0, "the branch is taken through the stub");
            let seen = SEEN.lock().unwrap().clone();
            assert_eq!(seen.len(), 2);
            assert!(seen.iter().all(|s| s.0 == site::GIVEN));
            assert_eq!(&seen[0].2[1..], &[0x1000, 2, 1]);
            // The dispatcher: a pass whose function returns 4 * arg + param.
            put(0x100, &[0x48, 0x8d, 0x04, 0x49, 0x48, 0x01, 0xc8, 0x48, 0x01, 0xd0, 0xc3]);
            let record: [u64; 4] = [0, (base + 0x100) as u64, 10, 7 | 0x55 << 32];
            type D = unsafe extern "system" fn(*const u64) -> u64;
            let d: D = std::mem::transmute(base + DISPATCHER);
            assert_eq!(d(record.as_ptr()), 47);
            assert_eq!(PASSES.load(Relaxed), record.as_ptr() as u64);
            assert_eq!(ENDS.load(Relaxed), 0x77);
            // The draw loop's window inside a function of ours: r13 and rcx
            // the entity, rdx the parameters kept at [rsp+0x78], rsi a place
            // for the window's store; it returns ebx (9) as the loop's
            // `mov eax, ebx` behind the window does.
            let lead: &[u8] = &[
                0x41, 0x55, 0x53, 0x56, // push r13 ; push rbx ; push rsi
                0x48, 0x81, 0xec, 0x80, 0x00, 0x00, 0x00, // sub rsp, 0x80
                0x49, 0x89, 0xcd, // mov r13, rcx
                0xbb, 0x09, 0x00, 0x00, 0x00, // mov ebx, 9
                0x48, 0x89, 0x54, 0x24, 0x78, // mov [rsp+0x78], rdx
                0x48, 0x89, 0xe6, // mov rsi, rsp
            ];
            let start = DISPATCH_WINDOW - lead.len();
            put(start, lead);
            put(DISPATCH_WINDOW + DISPATCH_BYTES.len(), &[0x89, 0xd8, 0x48, 0x81, 0xc4, 0x80, 0x00, 0x00, 0x00, 0x5e, 0x5b, 0x41, 0x5d, 0xc3]);
            // The entity's handler (vtable at +0x300, slot 0x30 -> +0x400):
            // returns 0x1234 and clobbers rcx, rdx, r8.
            put(0x400, &[0xb8, 0x34, 0x12, 0, 0, 0x31, 0xc9, 0x31, 0xd2, 0x4d, 0x31, 0xc0, 0xc3]);
            *((base + 0x330) as *mut u64) = (base + 0x400) as u64;
            let entity: [u64; 2] = [(base + 0x300) as u64, 0];
            type W = unsafe extern "system" fn(*const u64, u64) -> u64;
            let w: W = std::mem::transmute(base + start);
            assert_eq!(w(entity.as_ptr(), 0xabc), 9);
            assert_eq!(ENTITY.load(Relaxed), entity.as_ptr() as u64 ^ (base + 0x300) as u64);
            assert_eq!(ENTITY_ENDS.load(Relaxed), 1);
        }
    }
}
