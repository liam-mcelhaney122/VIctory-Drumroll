//! Whose call this is: the return addresses above the layer's own code, for
//! what is decided or recorded by the place in the title that asked
//! (`crate::bufsites`, `crate::port_buffers`).
//!
//! The title's image is a module of the process with its unwind tables
//! registered (`victory-loader`), so the system's stack walk goes through its
//! frames; the launcher names the image ([`title_image`]) so that an address
//! in it reads as `title+<offset>`, the offset the image's own tools use.

use std::sync::OnceLock;

/// The title's image: where it is mapped, and its bytes.
static TITLE: OnceLock<(usize, usize)> = OnceLock::new();

/// Told by the launcher before the title runs: its image is mapped at `base`
/// (`size` bytes). The first telling stays.
pub fn title_image(base: usize, size: usize) {
    let _ = TITLE.set((base, size));
}

/// The TLS index of the title's image (its thread-local block is entry
/// `index` of a thread's TLS array).
static TITLE_TLS: OnceLock<u32> = OnceLock::new();

/// Told by the launcher once the image is mapped: the TLS index the system
/// gave it (`victory-loader` sets the image's own `_tls_index` to 0).
pub fn title_tls(index: u32) {
    let _ = TITLE_TLS.set(index);
}

/// The title's thread-local block on this thread, if its index was told and
/// the thread has one (a thread the title made, or one of ours that runs its
/// code; null on others).
pub(crate) fn title_tls_block() -> Option<usize> {
    let index = *TITLE_TLS.get()?;
    let array: *const usize;
    // SAFETY: reads TEB.ThreadLocalStoragePointer of this thread.
    unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(nostack, readonly)) };
    if array.is_null() {
        return None;
    }
    // SAFETY: the system made the array with room for every index it gave
    // out; an entry of a thread made before the image has none (null).
    let block = unsafe { array.add(index as usize).read() };
    (block != 0).then_some(block)
}

/// The bytes of the title's thread-local block (its TLS directory's raw data
/// and zero fill), if the image is told and has one.
pub(crate) fn title_tls_size() -> Option<usize> {
    let (base, size) = title()?;
    let read32 = |at: usize| -> Option<u32> {
        // SAFETY: inside the mapped image (checked), whose headers are readable.
        (at + 4 <= size).then(|| unsafe { ((base + at) as *const u32).read_unaligned() })
    };
    let read64 = |at: usize| -> Option<u64> {
        // SAFETY: as above.
        (at + 8 <= size).then(|| unsafe { ((base + at) as *const u64).read_unaligned() })
    };
    let pe = read32(0x3c)? as usize;
    // PE32+ (0x20b): the data directories start 112 bytes into the optional
    // header; the TLS directory is the tenth.
    if read32(pe)? != 0x4550 || (read32(pe + 24)? & 0xffff) != 0x20b {
        return None;
    }
    let directory = read32(pe + 24 + 112 + 9 * 8)? as usize;
    if directory == 0 {
        return None;
    }
    let (start, end, zero_fill) = (read64(directory)?, read64(directory + 8)?, read32(directory + 32)?);
    usize::try_from(end.checked_sub(start)?).ok()?.checked_add(zero_fill as usize)
}

/// The title's image as `(base, size)`, if told.
pub(crate) fn title() -> Option<(usize, usize)> {
    TITLE.get().copied()
}

/// `at` as an offset in the title's image, if it lies there.
pub(crate) fn in_title(at: usize) -> Option<usize> {
    let (base, size) = title()?;
    (base <= at && at - base < size).then(|| at - base)
}

/// `[base, end)` of the module that holds `at`.
fn module_of(at: usize) -> Option<(usize, usize)> {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleHandleExW,
    };
    use windows_sys::Win32::System::ProcessStatus::{K32GetModuleInformation, MODULEINFO};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut module = std::ptr::null_mut();
    // SAFETY: looks up the module holding the address, without a reference.
    let found = unsafe {
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, at as *const u16, &mut module)
    };
    if found == 0 {
        return None;
    }
    // SAFETY: plain data the query fills in.
    let mut info: MODULEINFO = unsafe { std::mem::zeroed() };
    // SAFETY: a module handle just found and room for its information.
    let known = unsafe { K32GetModuleInformation(GetCurrentProcess(), module, &mut info, size_of::<MODULEINFO>() as u32) };
    let base = module as usize;
    Some((base, base + if known != 0 { info.SizeOfImage as usize } else { 1 }))
}

/// The module this code is in (the runtime's executable): `[base, end)`.
pub(crate) fn own() -> (usize, usize) {
    static OWN: OnceLock<(usize, usize)> = OnceLock::new();
    *OWN.get_or_init(|| module_of(own as *const () as usize).unwrap_or((0, 0)))
}

/// Of `frames` (return addresses, innermost first) the first `N` that do not
/// lie in `[own.0, own.1)`, in order; zeros where there are no more.
pub(crate) fn outside_of<const N: usize>(frames: &[usize], own: (usize, usize)) -> [usize; N] {
    let mut out = [0usize; N];
    let theirs = frames.iter().copied().filter(|&f| f != 0 && !(own.0 <= f && f < own.1));
    for (slot, frame) in out.iter_mut().zip(theirs) {
        *slot = frame;
    }
    out
}

/// The return addresses of the calls that led here, innermost first, without
/// the frames of the runtime's own code: for a method the title called, the
/// first is the instruction after the title's call. Zeros where the stack
/// ends before `N`.
#[inline(never)]
pub(crate) fn outside<const N: usize>() -> [usize; N] {
    let mut frames = [0usize; 32];
    // SAFETY: room for as many return addresses as asked for.
    let n = unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace(
            1,
            frames.len() as u32,
            frames.as_mut_ptr().cast(),
            std::ptr::null_mut(),
        )
    };
    outside_of(&frames[..usize::from(n).min(frames.len())], own())
}

/// `title+<offset>` for an address in the title's image, else `<module
/// file>+<offset>`, for logs.
#[cfg(feature = "diagnostics")]
pub(crate) fn name(at: usize) -> String {
    use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
    if let Some(offset) = in_title(at) {
        return format!("title+{offset:#x}");
    }
    let Some((base, _)) = module_of(at) else {
        return format!("{at:#x} (no module)");
    };
    let mut path = [0u16; 512];
    // SAFETY: the handle of a module of this process and a buffer of that length.
    let n = unsafe { GetModuleFileNameW(base as *mut _, path.as_mut_ptr(), path.len() as u32) } as usize;
    let path = String::from_utf16_lossy(&path[..n.min(path.len())]);
    let file = path.rsplit(['\\', '/']).next().unwrap_or(&path);
    format!("{file}+{:#x}", at - base)
}

/// A stack as [`name`]s, innermost first, to its first zero.
#[cfg(feature = "diagnostics")]
pub(crate) fn names(stack: &[usize]) -> String {
    let named: Vec<String> = stack.iter().take_while(|&&f| f != 0).map(|&f| name(f)).collect();
    if named.is_empty() { "no caller outside the runtime".to_owned() } else { named.join(" < ") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_of_the_runtime_are_left_out() {
        let own = (0x1000, 0x2000);
        // The layer's method and its helpers first, then the title's frames,
        // a callback through the runtime between them, the thread's start last.
        let frames = [0x1010, 0x1ff0, 0x7000_0010, 0x7000_0020, 0x1800, 0x7000_0030, 0x9000_0000];
        assert_eq!(outside_of::<3>(&frames, own), [0x7000_0010, 0x7000_0020, 0x7000_0030]);
        // A stack shorter than asked for ends in zeros; an empty one is all zeros.
        assert_eq!(outside_of::<6>(&frames, own), [0x7000_0010, 0x7000_0020, 0x7000_0030, 0x9000_0000, 0, 0]);
        assert_eq!(outside_of::<2>(&[], own), [0, 0]);
        // The end of the module is not in it.
        assert_eq!(outside_of::<2>(&[0x0fff, 0x2000], own), [0x0fff, 0x2000]);
    }

    /// In a test the caller is this module's own: every frame of the test
    /// binary is left out, and what is left is the system's thread start.
    #[test]
    fn the_walk_names_modules() {
        let (base, end) = own();
        assert!(base != 0 && base < end);
        let here = the_walk_names_modules as *const () as usize;
        assert!(base <= here && here < end);
        let stack = outside::<4>();
        assert!(stack.iter().all(|&f| f == 0 || !(base <= f && f < end)));
        #[cfg(feature = "diagnostics")]
        {
            assert!(name(here).contains('+'));
            assert_eq!(names(&[0, 5]), "no caller outside the runtime");
        }
    }
}
