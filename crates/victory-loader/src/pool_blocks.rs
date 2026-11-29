//! The title's frame allocator pool made smaller, so that its ring of
//! per-draw descriptor tables fits the host's view heap one slot for one
//! (`victory_gpu::tablesfill`, `VICTORY_TABLES_AT_FILL=1`; notes
//! `re_notes/tablesfill.md` 1.2).
//!
//! Read in the title's image (game_scarlett_master.exe 1.0.2.1, image
//! offsets; the decompiled export and this build's bytes):
//!
//! - `+0x5c5ff00` (called once, from the graphics set-up `+0x2478440`) reads
//!   the pool's bytes a block from `[image+0xa943910]` (at `+0x5c5ff34`, into
//!   `edx`; 0: 256 KiB) and its blocks from `[image+0xa943914]` (at
//!   `+0x5c5ff62`, into `eax`; 0: 32), rounds a block up to 64 KiB and passes
//!   blocks times bytes as the third of the five sizes of `+0x1e86440`, the
//!   one reservation of graphics memory split into views, samplers, the pool
//!   and two more parts that follow the pool. The pool is set up from the
//!   same two numbers (`+0x247ac20`), and the title's shader-visible view heap
//!   is made over views, samplers and pool together (`+0x5cabb00`: its count
//!   is their bytes over the descriptor size), so a smaller pool is a smaller
//!   heap: nothing of the heap lies past it.
//! - `[image+0xa943914]` is read again only in `+0x247af60`, which
//!   `+0x2478440` calls after `+0x5c5ff00`: copied (if not 0) into
//!   `[image+0x6cee310]`, whose half is each render context's budget of
//!   blocks, read by `+0x4e88f60` from some 400 places. The patch writes the
//!   smaller count back, so that budget is the one a title set for that many
//!   blocks would have. (`[image+0x6cee310]` has one more writer, `+0x43c38a0`,
//!   which copies `[image+0x9c3d7f0]` into it: not followed.)
//! - A context that finds no block free waits for the card's fence and takes
//!   one then (`+0x49b0`, `re_notes/alloc.md` 1.3): a smaller pool means a
//!   wait sooner when the card is behind, not a failure.
//!
//! The patch: the six bytes of `mov eax, [rip+...]` at `+0x5c5ff62` become a
//! call of a stub near the title's code and a `nop`. The stub loads the same
//! dword, notes it and the block's bytes (`edx`) for the layer, and only if a
//! block is 128 KiB (the build this was measured on: 216 blocks of 128 KiB,
//! `alloc.md` 3.1) and the count is above `most`, hands `most` back instead
//! and stores it into `[image+0xa943914]`. Every other register and the
//! stack are as the title had them (`rcx` is pushed and popped; the flags
//! are set again by the title before it reads them). The window of 86 bytes
//! around it (the `edx` load to the `cmovne` that takes the count) is
//! compared before anything is written; a window that differs is left alone.

pub use crate::descriptor_sites::Hooked;

/// The window, from `mov edx, [rip+0x4ce39d6]` (the block's bytes) to the
/// `cmovne r14d, eax` that takes the count, game_scarlett_master.exe 1.0.2.1.
pub const WINDOW: usize = 0x5c5ff34;
pub const BYTES: [u8; 86] = [
    0x8b, 0x15, 0xd6, 0x39, 0xce, 0x04, // mov edx, [rip+0x4ce39d6]   ([image+0xa943910])
    0xc4, 0xe2, 0x79, 0x59, 0x05, 0xe5, 0xc2, 0x4f, 0x00, // vpbroadcastq xmm0, [rip+0x4fc2e5]
    0x48, 0xc7, 0xc1, 0x00, 0x00, 0xff, 0xff, // mov rcx, 0xffffffffffff0000
    0x41, 0xbe, 0x20, 0x00, 0x00, 0x00, // mov r14d, 0x20
    0x41, 0xbf, 0x00, 0x00, 0x04, 0x00, // mov r15d, 0x40000
    0xc5, 0xf1, 0xef, 0xc9, // vpxor xmm1, xmm1, xmm1
    0x48, 0x0f, 0xaf, 0xf0, // imul rsi, rax
    0x48, 0x0f, 0xaf, 0xf8, // imul rdi, rax
    0x8b, 0x05, 0xac, 0x39, 0xce, 0x04, // mov eax, [rip+0x4ce39ac]   ([image+0xa943914])
    0xc5, 0xf9, 0xd4, 0x05, 0xa8, 0x39, 0xce, 0x04, // vpaddq xmm0, xmm0, [rip+0x4ce39a8]
    0x48, 0x81, 0xc6, 0xff, 0xff, 0x00, 0x00, // add rsi, 0xffff
    0x48, 0x81, 0xc7, 0xff, 0xff, 0x00, 0x00, // add rdi, 0xffff
    0x48, 0x21, 0xce, // and rsi, rcx
    0x48, 0x21, 0xcf, // and rdi, rcx
    0x85, 0xc0, // test eax, eax
    0x44, 0x0f, 0x45, 0xf0, // cmovne r14d, eax
];
/// Where in [`BYTES`] the load of the count lies (six bytes).
pub const LOAD: usize = 0x2e;
/// The pool's blocks, an image offset (a dword).
pub const BLOCKS: usize = 0xa943914;
/// The pool's bytes a block (a dword).
pub const BLOCK_BYTES: usize = 0xa943910;
/// The bytes a block must have for the count to be lowered.
pub const EXPECTED_BLOCK_BYTES: u32 = 0x2_0000;

/// Where the `[rip+disp32]` of the instruction at window offset `at` (of
/// `len` bytes, its displacement in bytes `at + 2 .. at + 6`) lands.
pub fn rip_target(at: usize, len: usize) -> usize {
    let d = &BYTES[at + 2..at + 6];
    let disp = i32::from_le_bytes([d[0], d[1], d[2], d[3]]) as isize;
    (WINDOW + at + len).wrapping_add_signed(disp)
}

/// The stub: `eax` = the count at `blocks` (an absolute address), lowered to
/// `most` if a block (`edx`) is [`EXPECTED_BLOCK_BYTES`] and the count is
/// above it, then stored back; the count and the block's bytes asked for are
/// noted at `seen` (two dwords) either way.
pub fn stub(blocks: u64, seen: u64, most: u32) -> Vec<u8> {
    let mut code = vec![0x51]; // push rcx
    code.extend([0x48, 0xb9]); // mov rcx, seen
    code.extend(seen.to_le_bytes());
    code.extend([0x48, 0xb8]); // mov rax, blocks
    code.extend(blocks.to_le_bytes());
    code.extend([0x8b, 0x00]); // mov eax, [rax]
    code.extend([0x89, 0x01]); // mov [rcx], eax
    code.extend([0x89, 0x51, 0x04]); // mov [rcx+4], edx
    code.extend([0x81, 0xfa]); // cmp edx, EXPECTED_BLOCK_BYTES
    code.extend(EXPECTED_BLOCK_BYTES.to_le_bytes());
    code.extend([0x75, 0x00]); // jne done
    let jne = code.len() - 1;
    code.push(0x3d); // cmp eax, most
    code.extend(most.to_le_bytes());
    code.extend([0x76, 0x00]); // jbe done
    let jbe = code.len() - 1;
    code.push(0xb8); // mov eax, most
    code.extend(most.to_le_bytes());
    code.extend([0x48, 0xb9]); // mov rcx, blocks
    code.extend(blocks.to_le_bytes());
    code.extend([0x89, 0x01]); // mov [rcx], eax
    let done = code.len();
    code[jne] = (done - jne - 1) as u8;
    code[jbe] = (done - jbe - 1) as u8;
    code.push(0x59); // pop rcx
    code.push(0xc3); // ret
    code
}

/// `call rel32` at `at` to `to`, then a `nop`: the six bytes of the load.
fn call_to(at: usize, to: usize) -> Option<[u8; 6]> {
    let rel = i32::try_from(to as i64 - (at as i64 + 5)).ok()?;
    let mut out = [0xe8, 0, 0, 0, 0, 0x90];
    out[1..5].copy_from_slice(&rel.to_le_bytes());
    Some(out)
}

/// Makes the pool's count at most `most` blocks in the image of `size` bytes
/// at `base`, if its bytes are the ones expected; the stub notes the count
/// and the block's bytes asked for at `seen` (two dwords that stay).
///
/// # Safety
/// `base` is the mapped image, nothing of which runs yet; `seen` is the
/// address of two dwords that stay valid for the process.
pub unsafe fn apply(base: usize, size: usize, most: u32, seen: usize) -> Hooked {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let done = (|| {
        if WINDOW.checked_add(BYTES.len()).is_none_or(|end| end > size) || BLOCKS + 4 > size {
            return Hooked::Failed("outside the image");
        }
        let window = base + WINDOW;
        // SAFETY: inside the mapped image (checked above).
        let there = unsafe { std::slice::from_raw_parts(window as *const u8, BYTES.len()) };
        if there != BYTES {
            return Hooked::Differs;
        }
        let at = window + LOAD;
        let Some(to) = crate::console_insn::near(at) else {
            return Hooked::Failed("no room for code near the title's");
        };
        let body = stub((base + BLOCKS) as u64, seen as u64, most);
        let Some(call) = call_to(at, to) else {
            return Hooked::Failed("out of reach");
        };
        let mut old = 0;
        // SAFETY: our own code memory, which nothing runs yet; then the
        // load's six bytes, made writable for them and put back, which
        // nothing runs either.
        unsafe {
            std::ptr::copy_nonoverlapping(body.as_ptr(), to as *mut u8, body.len());
            if VirtualProtect(at as *const _, 6, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
                return Hooked::Failed("Windows would not make it writable");
            }
            std::ptr::copy_nonoverlapping(call.as_ptr(), at as *mut u8, 6);
            VirtualProtect(at as *const _, 6, old, &mut old);
            FlushInstructionCache(GetCurrentProcess(), at as *const _, 6);
        }
        Hooked::Done
    })();
    let offset = format_args!("{:#x}", WINDOW + LOAD);
    match done {
        Hooked::Done => tracing::info!(site = %offset, most, "pool blocks: the title's frame allocator pool is at most {most} blocks of 128 KiB (VICTORY_TABLES_AT_FILL)"),
        Hooked::Differs => tracing::warn!(site = %offset, "pool blocks: not patched, the title's bytes there are not the ones expected (another build?); the pool is as the title sets it"),
        Hooked::Failed(why) => tracing::warn!(site = %offset, why, "pool blocks: not patched; the pool is as the title sets it"),
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};

    #[test]
    fn the_window_loads_the_block_bytes_and_the_count_from_their_globals() {
        assert_eq!(BYTES.len(), 0x5c5ff8a - WINDOW);
        assert_eq!(&BYTES[..2], &[0x8b, 0x15], "mov edx, [rip+disp32]");
        assert_eq!(rip_target(0, 6), BLOCK_BYTES);
        assert_eq!(&BYTES[LOAD..LOAD + 2], &[0x8b, 0x05], "mov eax, [rip+disp32]");
        assert_eq!(WINDOW + LOAD, 0x5c5ff62);
        assert_eq!(rip_target(LOAD, 6), BLOCKS);
        // The count is taken by `test eax, eax` / `cmovne r14d, eax`, the
        // window's end; the defaults are the two moves before.
        assert_eq!(&BYTES[BYTES.len() - 6..], &[0x85, 0xc0, 0x44, 0x0f, 0x45, 0xf0]);
        assert_eq!(&BYTES[0x16..0x1c], &[0x41, 0xbe, 0x20, 0, 0, 0], "32 blocks unless set");
    }

    /// The stub run as the title's code would run it: `edx` the block's
    /// bytes, the count in its global; `eax` back, the global, the notes,
    /// and every other register as before.
    #[test]
    fn the_stub_lowers_only_a_count_of_128_kib_blocks_above_most() {
        // SAFETY: fresh memory for code and data, written before it runs.
        unsafe {
            let place = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(place, 0);
            let global = place + 0x8000;
            let seen = place + 0x8010;
            let code = stub(global as u64, seen as u64, 144);
            std::ptr::copy_nonoverlapping(code.as_ptr(), (place + 0x1000) as *mut u8, code.len());
            // A caller: rcx and rdx as the title has them, call the stub,
            // return eax in the low half and rcx's survival in the high.
            // mov rdx, rcx(block bytes) ; mov rcx, 0x1234 ; call stub ;
            // cmp rcx, 0x1234 ; sete dl? (kept simple: return rcx in rdx's
            // place by `shl rcx, 32 ; or rax, rcx`).
            let mut caller: Vec<u8> = vec![
                0x48, 0x89, 0xca, // mov rdx, rcx
                0xb9, 0x34, 0x12, 0x00, 0x00, // mov ecx, 0x1234
                0x48, 0x83, 0xec, 0x28, // sub rsp, 0x28
            ];
            let call_at = place + 0x100 + caller.len();
            let rel = (place + 0x1000) as i64 - (call_at as i64 + 5);
            caller.push(0xe8);
            caller.extend((rel as i32).to_le_bytes());
            caller.extend([0x48, 0x83, 0xc4, 0x28]); // add rsp, 0x28
            caller.extend([0x48, 0xc1, 0xe1, 0x20]); // shl rcx, 32
            caller.extend([0x48, 0x09, 0xc8]); // or rax, rcx
            caller.push(0xc3);
            std::ptr::copy_nonoverlapping(caller.as_ptr(), (place + 0x100) as *mut u8, caller.len());
            type F = unsafe extern "system" fn(u64) -> u64;
            let f: F = std::mem::transmute(place + 0x100);
            let run = |count: u32, bytes: u32| {
                (global as *mut u32).write(count);
                let back = f(u64::from(bytes));
                assert_eq!(back >> 32, 0x1234, "rcx kept");
                let seen = [(seen as *const u32).read(), ((seen + 4) as *const u32).read()];
                (back as u32, (global as *const u32).read(), seen)
            };
            assert_eq!(run(216, 0x2_0000), (144, 144, [216, 0x2_0000]), "lowered and stored back");
            assert_eq!(run(144, 0x2_0000), (144, 144, [144, 0x2_0000]), "at most already");
            assert_eq!(run(100, 0x2_0000), (100, 100, [100, 0x2_0000]), "below");
            assert_eq!(run(0, 0x2_0000), (0, 0, [0, 0x2_0000]), "the title's default");
            assert_eq!(run(216, 0x4_0000), (216, 216, [216, 0x4_0000]), "another block size: left as it is");
            assert_eq!(run(216, 0), (216, 216, [216, 0]), "the default block size: left as it is");
        }
    }

    #[test]
    fn another_build_is_left_alone() {
        // SAFETY: fresh memory standing in for an image, nothing runs.
        unsafe {
            // (Reserved as large as the image's offsets need; only the
            // window's pages committed.)
            let size = (WINDOW + BYTES.len()).max(BLOCKS + 0x10);
            let place = VirtualAlloc(std::ptr::null(), size, MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(place, 0);
            let page = (place + WINDOW) & !0xfff;
            assert_ne!(VirtualAlloc(page as *const _, 0x2000, MEM_COMMIT, PAGE_EXECUTE_READWRITE) as usize, 0);
            let mut bytes = BYTES;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), (place + WINDOW) as *mut u8, bytes.len());
            bytes[LOAD + 2] ^= 1;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), (place + WINDOW) as *mut u8, bytes.len());
            let seen = Box::leak(Box::new([0u32; 2]));
            assert_eq!(apply(place, size, 144, seen.as_ptr() as usize), Hooked::Differs);
            let there = std::slice::from_raw_parts((place + WINDOW) as *const u8, BYTES.len());
            assert_eq!(there, &bytes[..], "untouched");
            // As expected: patched, a call and a nop where the load was.
            std::ptr::copy_nonoverlapping(BYTES.as_ptr(), (place + WINDOW) as *mut u8, BYTES.len());
            assert_eq!(apply(place, size, 144, seen.as_ptr() as usize), Hooked::Done);
            let there = std::slice::from_raw_parts((place + WINDOW + LOAD) as *const u8, 6);
            assert_eq!((there[0], there[5]), (0xe8, 0x90));
        }
    }
}
