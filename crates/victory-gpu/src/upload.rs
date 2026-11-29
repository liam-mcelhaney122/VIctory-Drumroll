//! Memory `allocate_upload` (`list.rs`) hands out: the title's CPU writes
//! it and its shaders read it at the same address (the structure builder's
//! instance descriptions lie there).
//!
//! The console's GPU addresses have 40 bits, and a translated shader that
//! reads by address has no more (`victory_shader`'s `Lower::memory`): memory
//! from the process heap lies above 2^40 and was read at another address, as
//! zeros. So this memory is taken in blocks of 64 KiB out of arenas in
//! [4 GiB, 2^37), as upstream VIctory 0f637570 and 6d021fe3 place it (there
//! an allocation of its own each). An arena is a title buffer to the host
//! copies ([`crate::shadow`]) and lives as long as the process: the directory
//! of memory by address ([`crate::memory`]) keeps the copy it found at an
//! address for good, so the same addresses must stay the same copy.
//! `VICTORY_UPLOAD_LOW=0`: from the process heap, as before.
//!
//! `VICTORY_UPLOAD_OWN` (off by default) makes an arena what a PC renderer
//! hands out for this: upload memory the processor writes and the card reads
//! where it lies, with nothing watched or refreshed. The arena is allocated
//! without the write watch and opened as a host heap on its own pages
//! (`OpenExistingHeapFromAddress`, `crate::inplace`); the host copy of it
//! (`crate::shadow`, where every draw, dispatch and the directory of memory by
//! address find title buffers) is a buffer placed over the arena, the form
//! `crate::port` uses for the 32-bit heap. The address the title gets is the
//! same processor address in [4 GiB, 2^37); what it writes there the card
//! reads at the list's run, as the console's card does (a copy took the bytes
//! at the submission instead). `1`: so. `check`: in place, but the arenas
//! keep the write watch: an asking of them stays an ordinary one, so a run
//! tells "in place reads right" (the picture, `arena_refreshes` 0 on the port
//! line) apart from "unwatched" (the tripwire, `unwatched_asks`). An arena the
//! host will not open stays a copy; with `1` its askings are the tripwire's
//! and are answered "all written" (counted, named, never silent).

use std::sync::{Mutex, OnceLock};

/// What blocks are cut on: a page of the directory of memory by address.
const BLOCK: usize = 64 << 10;
/// An arena's size, if one request does not need more.
const ARENA: usize = 4 << 20;

struct Arena {
    at: usize,
    /// Per block whether it is handed out.
    taken: Vec<bool>,
}

static ARENAS: Mutex<Vec<Arena>> = Mutex::new(Vec::new());

/// Every arena's range, looked up without a lock (the port line's arena
/// figures, [`place_for`]).
pub(crate) static ARENA_RANGES: crate::portline::Ranges = crate::portline::Ranges::new();
/// Every allocation [`reserve_with`] made: the arenas and `crate::memory`'s.
pub(crate) static OURS: crate::portline::Ranges = crate::portline::Ranges::new();

/// `VICTORY_UPLOAD_OWN`: 0 off (unset), 1 arenas in place and unwatched,
/// 2 (`check`) in place and watched.
pub(crate) fn own() -> u8 {
    static OWN: OnceLock<u8> = OnceLock::new();
    *OWN.get_or_init(|| own_of(std::env::var("VICTORY_UPLOAD_OWN").ok().as_deref()))
}

/// [`own`] of the switch's value.
fn own_of(value: Option<&str>) -> u8 {
    match value.map(str::trim) {
        Some("1") => 1,
        Some("check") => 2,
        _ => 0,
    }
}

/// The host buffer over the arena that starts at `start` and holds `len`
/// bytes, opened on the arena's own pages, if [`own`] and the host opens it.
/// (No lock of ours: the caller holds the copies' map, which
/// [`Upload::new`] takes under [`ARENAS`].)
pub(crate) fn place_for(start: u64, len: u64) -> Option<crate::inplace::Placed> {
    if own() == 0 {
        return None;
    }
    let (arena, whole) = ARENA_RANGES.overlap(start, start + len.max(1))?;
    if !whole || arena.0 != start {
        return None;
    }
    let host = crate::host::host()?;
    let opened = crate::inplace::open(&host.device, crate::inplace::From::Region(start as usize))
        .and_then(|heap| Ok((crate::inplace::place(&host.device, &heap, 0, arena.1 - arena.0)?, heap)));
    match opened {
        Ok((buffer, heap)) => {
            // SAFETY: a live buffer.
            let gpu = unsafe { buffer.GetGPUVirtualAddress() };
            tracing::info!(
                at = format_args!("{start:#x}"),
                bytes = arena.1 - arena.0,
                gpu = format_args!("{gpu:#x}"),
                watched = own() == 2,
                "an upload arena in place: the card reads it where the title writes it (VICTORY_UPLOAD_OWN)"
            );
            Some(crate::inplace::Placed { buffer, heap, gpu, bias: 0 })
        }
        Err(error) => {
            tracing::warn!(at = format_args!("{start:#x}"), %error, "an upload arena could not be opened as a host heap: a copy, as before");
            None
        }
    }
}

/// Upload memory of one request, zeroed, given back when dropped.
pub(crate) struct Upload(Kind);

enum Kind {
    /// Address, bytes.
    Low(usize, usize),
    Heap(Vec<u8>),
}

fn low() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_UPLOAD_LOW").is_none_or(|v| v != "0"))
}

/// The first place of `n` free blocks side by side.
fn gap(taken: &[bool], n: usize) -> Option<usize> {
    let mut free = 0;
    for (i, &t) in taken.iter().enumerate() {
        free = if t { 0 } else { free + 1 };
        if free == n {
            return Some(i + 1 - n);
        }
    }
    None
}

/// [`reserve_with`] for memory every writer of which announces its writes
/// (`crate::watch::announce`; `crate::memory`'s): not watched with
/// `VICTORY_MEMORY_ANNOUNCED=1`, and noted as announced memory with it on.
pub(crate) fn reserve_announced(len: usize) -> Option<usize> {
    let mode = crate::watch::announced_mode();
    let at = reserve_with(len, mode != 1)?;
    if mode == 2 {
        settle(at, len);
    }
    if mode != 0 {
        crate::watch::ANNOUNCED.insert(at as u64, (at + len) as u64);
    }
    Some(at)
}

/// Every page of fresh watched memory `[at, at + len)` touched once and the
/// watch reset after: the kernel reports a page as written when it is first
/// touched, by a read too (measured on this PC: a fresh 4 MiB region read
/// whole is reported written whole, `the_first_touch_of_fresh_memory_is_reported_written`),
/// so the first asking of announced memory in the check form found its zero
/// pages "written" with nothing announced (combined6: the directory's and the
/// first arena's first askings). Settled, the check compares writes only.
/// (The pages are made resident here, where the first refresh would have.)
fn settle(at: usize, len: usize) {
    use windows_sys::Win32::System::Memory::ResetWriteWatch;
    for offset in (0..len).step_by(4096) {
        // SAFETY: our own committed memory.
        unsafe { ((at + offset) as *const u8).read_volatile() };
    }
    // SAFETY: as above, a whole allocation of ours.
    unsafe { ResetWriteWatch(at as *const _, len) };
}

/// Fresh zeroed memory in [4 GiB, 2^37) (where the directory of memory by
/// address reaches, `MEMORY_PAGES`), write-watched if `watched`, as the
/// title's own pools are (copies then take only written pages).
fn reserve_with(len: usize, watched: bool) -> Option<usize> {
    use windows_sys::Win32::System::Memory::{
        MEM_ADDRESS_REQUIREMENTS, MEM_COMMIT, MEM_EXTENDED_PARAMETER, MEM_RESERVE, MemExtendedParameterAddressRequirements,
        PAGE_READWRITE, VirtualAlloc2,
    };
    const MEM_WRITE_WATCH: u32 = 0x20_0000;
    let mut requirements = MEM_ADDRESS_REQUIREMENTS {
        LowestStartingAddress: (1usize << 32) as *mut _,
        HighestEndingAddress: ((1usize << 37) - 1) as *mut _,
        Alignment: 0,
    };
    let mut parameter = MEM_EXTENDED_PARAMETER::default();
    parameter.Anonymous1._bitfield = MemExtendedParameterAddressRequirements as u64;
    parameter.Anonymous2.Pointer = (&raw mut requirements).cast();
    // SAFETY: a fresh allocation; the parameter points at `requirements`,
    // which outlives the call.
    let at = unsafe {
        VirtualAlloc2(
            std::ptr::null_mut(),
            std::ptr::null(),
            len,
            MEM_RESERVE | MEM_COMMIT | if watched { MEM_WRITE_WATCH } else { 0 },
            PAGE_READWRITE,
            &mut parameter,
            1,
        )
    } as usize;
    if at != 0 {
        OURS.insert(at as u64, (at + len) as u64);
    }
    (at != 0).then_some(at)
}

impl Upload {
    pub(crate) fn new(len: usize) -> Option<Upload> {
        if !low() {
            return Some(Upload(Kind::Heap(vec![0; len])));
        }
        let n = len.max(1).div_ceil(BLOCK);
        let mut arenas = ARENAS.lock().unwrap_or_else(|e| e.into_inner());
        let found = arenas.iter().enumerate().find_map(|(a, arena)| Some((a, gap(&arena.taken, n)?)));
        let (a, first) = match found {
            Some(place) => place,
            None => {
                let blocks = n.max(ARENA / BLOCK);
                let unwatched = own() == 1;
                let at = reserve_with(blocks * BLOCK, !unwatched)?;
                ARENA_RANGES.insert(at as u64, (at + blocks * BLOCK) as u64);
                if unwatched {
                    crate::watch::UNWATCHED.insert(at as u64, (at + blocks * BLOCK) as u64);
                }
                crate::shadow::register(at, at as u64, (blocks * BLOCK) as u64);
                tracing::info!(at = format_args!("{at:#x}"), bytes = blocks * BLOCK, watched = !unwatched, "memory for lists' uploads, where shaders reach it by address");
                arenas.push(Arena { at, taken: vec![false; blocks] });
                (arenas.len() - 1, 0)
            }
        };
        let arena = &mut arenas[a];
        arena.taken[first..first + n].fill(true);
        let at = arena.at + first * BLOCK;
        // SAFETY: the blocks are the arena's and nobody else's now.
        unsafe { std::ptr::write_bytes(at as *mut u8, 0, len) };
        Some(Upload(Kind::Low(at, len)))
    }

    pub(crate) fn start(&mut self) -> *mut u8 {
        match &mut self.0 {
            Kind::Low(at, _) => *at as *mut u8,
            Kind::Heap(block) => block.as_mut_ptr(),
        }
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        let Kind::Low(at, len) = self.0 else { return };
        let mut arenas = ARENAS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(arena) = arenas.iter_mut().find(|a| (a.at..a.at + a.taken.len() * BLOCK).contains(&at)) {
            let first = (at - arena.at) / BLOCK;
            arena.taken[first..first + len.max(1).div_ceil(BLOCK)].fill(false);
        }
    }
}

/// The block handed out that holds `address`: its start and bytes (whole
/// [`BLOCK`]s).
pub(crate) fn block(address: usize) -> Option<(usize, usize)> {
    let arenas = ARENAS.lock().unwrap_or_else(|e| e.into_inner());
    let arena = arenas.iter().find(|a| (a.at..a.at + a.taken.len() * BLOCK).contains(&address))?;
    let first = (address - arena.at) / BLOCK;
    let n = arena.taken[first..].iter().take_while(|t| **t).count();
    (n > 0).then_some((arena.at + first * BLOCK, n * BLOCK))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_lie_below_40_bits_and_are_used_again_zeroed() {
        let mut a = Upload::new(100).unwrap();
        let mut b = Upload::new(BLOCK + 1).unwrap();
        let (pa, pb) = (a.start(), b.start());
        assert!((pa as usize) >= 1 << 32 && (pb as usize) + 2 * BLOCK <= 1 << 40);
        assert!((pa as usize).is_multiple_of(BLOCK) && pa != pb);
        // SAFETY: 100 bytes were handed out.
        unsafe { pa.write_bytes(0xab, 100) };
        drop(a);
        // The lowest free place (another test may have taken it meanwhile;
        // zeroed either way).
        let mut c = Upload::new(100).unwrap();
        // SAFETY: as above.
        assert!(unsafe { std::slice::from_raw_parts(c.start(), 100) }.iter().all(|&x| x == 0));
        // More than an arena.
        let mut d = Upload::new(ARENA + 1).unwrap();
        // SAFETY: the bytes were handed out.
        unsafe { d.start().add(ARENA).write(1) };
        drop(b);
    }

    /// Pages of `[at, at + len)` the kernel reports written (no reset).
    fn reported(at: usize, len: usize) -> usize {
        use windows_sys::Win32::System::Memory::GetWriteWatch;
        let mut found = vec![0usize; len / 4096];
        let (mut count, mut granularity) = (found.len(), 0u32);
        // SAFETY: our own memory; the answer buffer holds `count`.
        assert_eq!(unsafe { GetWriteWatch(0, at as *const _, len, found.as_mut_ptr().cast(), &mut count, &mut granularity) }, 0);
        count
    }

    fn read_whole(at: usize, len: usize) -> u64 {
        // SAFETY: our own memory.
        (0..len).step_by(4096).map(|o| u64::from(unsafe { ((at + o) as *const u8).read_volatile() })).sum()
    }

    #[test]
    fn the_first_touch_of_fresh_memory_is_reported_written() {
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
        let len = 4 << 20;
        let a = reserve_with(len, true).unwrap();
        assert_eq!(reported(a, len), 0, "untouched");
        // Read, never written: the kernel says every page was.
        assert_eq!(read_whole(a, len), 0);
        assert_eq!(reported(a, len), len / 4096, "this PC's kernel reports a first read as a write");
        // Settled, a read reports nothing and a write its page.
        let b = reserve_with(len, true).unwrap();
        settle(b, len);
        assert_eq!(reported(b, len), 0);
        assert_eq!(read_whole(b, len), 0);
        assert_eq!(reported(b, len), 0, "settled: reads are not writes");
        // SAFETY: as above.
        unsafe { ((b + 5 * 4096 + 7) as *mut u8).write_volatile(1) };
        assert_eq!(reported(b, len), 1);
        // SAFETY: both ours, nothing else names them.
        unsafe {
            VirtualFree(a as *mut _, 0, MEM_RELEASE);
            VirtualFree(b as *mut _, 0, MEM_RELEASE);
        }
    }

    #[test]
    fn the_switch_names_off_on_and_check() {
        assert_eq!(own_of(None), 0);
        assert_eq!(own_of(Some("0")), 0);
        assert_eq!(own_of(Some(" 1 ")), 1);
        assert_eq!(own_of(Some("check")), 2);
        assert_eq!(own_of(Some("yes")), 0);
    }

    #[test]
    fn an_unwatched_arena_is_refused_by_the_write_watch() {
        use windows_sys::Win32::System::Memory::{GetWriteWatch, MEM_RELEASE, VirtualFree};
        let at = reserve_with(BLOCK, false).unwrap();
        assert!((at as u64) >= 1 << 32);
        let (mut found, mut count, mut granularity) = ([0usize; 16], 16usize, 0u32);
        // SAFETY: our own fresh memory; the answer buffer holds `count`.
        let refused = unsafe { GetWriteWatch(0, at as *const _, BLOCK, found.as_mut_ptr().cast(), &mut count, &mut granularity) } != 0;
        assert!(refused, "the kernel refuses memory allocated without the watch");
        let watched = reserve_with(BLOCK, true).unwrap();
        count = 16;
        // SAFETY: as above.
        let answered = unsafe { GetWriteWatch(0, watched as *const _, BLOCK, found.as_mut_ptr().cast(), &mut count, &mut granularity) } == 0;
        assert!(answered);
        // SAFETY: both ours, nothing else names them.
        unsafe {
            VirtualFree(at as *mut _, 0, MEM_RELEASE);
            VirtualFree(watched as *mut _, 0, MEM_RELEASE);
        }
    }

    #[test]
    fn a_gap_is_blocks_side_by_side() {
        assert_eq!(gap(&[true, false, true, false, false, true], 1), Some(1));
        assert_eq!(gap(&[true, false, true, false, false, true], 2), Some(3));
        assert_eq!(gap(&[true, false, true, false, false, true], 3), None);
    }
}
