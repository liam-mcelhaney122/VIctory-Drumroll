//! Priorities of the runtime's own helper threads beside the title's.
//!
//! The title's threads run at the priorities the title gives them (its
//! `SetThreadPriority` reaches Windows unchanged); ours start at normal. On
//! a six-core PC the title's threads, ours and the driver's shader compiler
//! threads together want more cores than there are for stretches of a
//! frame, and then Windows shares them out by priority.
//! `VICTORY_HELPER_PRIORITY` says how ours are placed:
//! - `0`: all at normal, as before;
//! - `1` (default): threads nothing waits for ([`Role::Census`]: the
//!   memory map walk, the card accounting walk; [`Role::Background`]: the
//!   pipeline library's trim, the window caption, the overlay) below the
//!   title's, so they take a core only when one is idle;
//! - `2`: as `1`, and the threads a frame waits for ([`Role::Frame`]: the
//!   copy-back relay, the thread that settles submissions, the copy
//!   workers) above normal. An experiment: they then also go before the
//!   title's own normal threads (game logic, audio) when cores are short.

use std::sync::OnceLock;

/// What a helper thread is to the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// A census for the log, which may come late.
    Census,
    /// Housekeeping that may wait for an idle core.
    Background,
    /// Work a submission or present waits for.
    Frame,
}

/// `THREAD_PRIORITY_*` values.
const LOWEST: i32 = -2;
const BELOW_NORMAL: i32 = -1;
const ABOVE_NORMAL: i32 = 1;

/// The switch's value: 0, 1 or 2 (default 1).
pub fn mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    *MODE.get_or_init(|| parse(std::env::var("VICTORY_HELPER_PRIORITY").ok().as_deref()))
}

fn parse(text: Option<&str>) -> u8 {
    match text.map(str::trim) {
        Some("0") => 0,
        Some("2") => 2,
        _ => 1,
    }
}

/// The priority a thread of `role` gets in `mode`; `None` leaves it normal.
fn level(mode: u8, role: Role) -> Option<i32> {
    match (mode, role) {
        (0, _) => None,
        (_, Role::Census) => Some(LOWEST),
        (_, Role::Background) => Some(BELOW_NORMAL),
        (2, Role::Frame) => Some(ABOVE_NORMAL),
        (_, Role::Frame) => None,
    }
}

/// Sets the calling thread's priority for `role` (call it first thing on
/// the thread).
pub fn enter(role: Role) {
    let Some(priority) = level(mode(), role) else {
        return;
    };
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority};
        // SAFETY: a plain call on the calling thread's pseudo handle.
        unsafe { SetThreadPriority(GetCurrentThread(), priority) };
    }
    #[cfg(not(windows))]
    let _ = priority;
}

/// What is done about the host runtime's own background threads.
///
/// D3D12 starts threads named "D3D Background Thread N" on which the driver
/// compiles shaders again, for the first several runs of a program and
/// after pipelines are made or loaded. On the six-core PC this was measured
/// on (an RTX 3080 Ti, driver 621.14) four of them stood in the driver's
/// compiler in every stack sample of a run's first minutes: such runs spent
/// 3,800 to 4,700 ms of CPU a frame and drew 0.8 to 1.2 frames a second,
/// against 1,100 ms and 3.5 to 4.3 once that work was over (the same
/// program, the same save, runs of 2026-11-25).
/// `VICTORY_D3D12_BACKGROUND`:
/// - unset (default, this tree's as before): left as the host starts them;
/// - `0`: the host is asked to switch the work off
///   (`SetBackgroundProcessingMode`, which Windows grants only with its
///   Developer Mode on; on the user's PC it answers 0x887a002d); where it
///   refuses, as `low` (our earlier line's default, perf/main 1a0c0e905);
/// - `low`: the threads run at the lowest priority, so they get a core
///   only when the title's and our own threads leave one;
/// - `pin`: as `low`, and all of them on the last two logical processors
///   (one core);
/// - `1`: left as the host starts them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostBackground {
    Off,
    Low,
    Pin,
    Untouched,
}

pub fn host_background() -> HostBackground {
    static MODE: OnceLock<HostBackground> = OnceLock::new();
    *MODE.get_or_init(|| parse_background(std::env::var("VICTORY_D3D12_BACKGROUND").ok().as_deref()))
}

fn parse_background(text: Option<&str>) -> HostBackground {
    match text.map(str::trim) {
        Some("0") => HostBackground::Off,
        Some("low") => HostBackground::Low,
        Some("pin") => HostBackground::Pin,
        _ => HostBackground::Untouched,
    }
}

/// Whether a thread of this description is one of the host's background
/// threads.
fn is_host_background(description: &str) -> bool {
    description.starts_with("D3D Background Thread")
}

/// The processors `pin` leaves the host's background threads: the last two
/// logical ones (one core where two threads share a core), or the last one
/// of fewer than four.
fn pin_mask(logical: usize) -> usize {
    match logical.min(usize::BITS as usize) {
        0 | 1 => 1,
        n @ 2..=3 => 1 << (n - 1),
        n => 0b11 << (n - 2),
    }
}

/// Starts the thread that finds the host's background threads and lowers
/// them (`low`, `pin`). The host makes them after its device and may make
/// more later, so the look is repeated: every second for the first minute,
/// then every ten.
pub fn tame_host_background(mode: HostBackground) {
    if !matches!(mode, HostBackground::Low | HostBackground::Pin) {
        return;
    }
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let made = std::thread::Builder::new()
            .name("victory-host-background".into())
            .spawn(move || {
                enter(Role::Background);
                let mut seen = std::collections::HashSet::new();
                let mut lowered = 0usize;
                for round in 0u64.. {
                    let before = lowered;
                    lowered += lower_host_background(mode, &mut seen);
                    if lowered != before {
                        tracing::info!(
                            threads = lowered,
                            ?mode,
                            "the host's background shader threads run below everything else (VICTORY_D3D12_BACKGROUND)"
                        );
                    }
                    let pause = if round < 60 { 1 } else { 10 };
                    std::thread::sleep(std::time::Duration::from_secs(pause));
                }
            });
        if let Err(error) = made {
            tracing::warn!(%error, "no thread to lower the host's background threads");
        }
    });
}

/// One look over this process's threads; returns how many were lowered.
#[cfg(windows)]
fn lower_host_background(mode: HostBackground, seen: &mut std::collections::HashSet<u32>) -> usize {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE, LocalFree};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcessId, GetThreadDescription, OpenThread, SetThreadAffinityMask, SetThreadPriority,
        THREAD_QUERY_LIMITED_INFORMATION, THREAD_SET_INFORMATION,
    };

    // SAFETY: plain calls; the snapshot handle is closed below.
    let (process, snapshot) = unsafe { (GetCurrentProcessId(), CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)) };
    if snapshot == INVALID_HANDLE_VALUE {
        return 0;
    }
    // SAFETY: a plain-data structure for which all zeros is a valid value.
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<THREADENTRY32>() as u32;
    let mut lowered = 0;
    // SAFETY: `entry` has its size set, and the snapshot is ours.
    let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == process && seen.insert(entry.th32ThreadID) {
            // SAFETY: a thread of this process; the handle is closed below.
            let thread =
                unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION | THREAD_SET_INFORMATION, 0, entry.th32ThreadID) };
            if thread.is_null() {
                seen.remove(&entry.th32ThreadID);
            } else {
                let mut text: *mut u16 = std::ptr::null_mut();
                // SAFETY: on success `text` is a NUL-terminated string that we free.
                let named = unsafe { GetThreadDescription(thread, &mut text) } >= 0 && !text.is_null();
                if named {
                    // SAFETY: NUL terminated, as the call returns it.
                    let description = unsafe {
                        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
                        String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
                    };
                    // SAFETY: the string the call allocated for us.
                    unsafe { LocalFree(text.cast()) };
                    if description.is_empty() {
                        // Named later, perhaps: look at it again.
                        seen.remove(&entry.th32ThreadID);
                    } else if is_host_background(&description) {
                        // SAFETY: plain calls on a thread handle we may set.
                        unsafe {
                            SetThreadPriority(thread, LOWEST);
                            if mode == HostBackground::Pin {
                                let logical = std::thread::available_parallelism().map_or(1, usize::from);
                                SetThreadAffinityMask(thread, pin_mask(logical));
                            }
                        }
                        lowered += 1;
                    }
                }
                // SAFETY: opened above.
                unsafe { CloseHandle(thread) };
            }
        }
        // SAFETY: as for the first.
        more = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
    }
    // SAFETY: made above.
    unsafe { CloseHandle(snapshot) };
    lowered
}

#[cfg(not(windows))]
fn lower_host_background(_: HostBackground, _: &mut std::collections::HashSet<u32>) -> usize {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_reads_its_three_values() {
        assert_eq!(parse(None), 1);
        assert_eq!(parse(Some("0")), 0);
        assert_eq!(parse(Some(" 2 ")), 2);
        assert_eq!(parse(Some("yes")), 1);
    }

    #[test]
    fn roles_get_their_priorities() {
        for role in [Role::Census, Role::Background, Role::Frame] {
            assert_eq!(level(0, role), None, "{role:?}");
        }
        assert_eq!(level(1, Role::Census), Some(LOWEST));
        assert_eq!(level(1, Role::Background), Some(BELOW_NORMAL));
        assert_eq!(level(1, Role::Frame), None);
        assert_eq!(level(2, Role::Frame), Some(ABOVE_NORMAL));
    }

    #[cfg(windows)]
    #[test]
    fn a_thread_takes_its_priority() {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};
        let got = std::thread::spawn(|| {
            enter(Role::Census);
            // SAFETY: the calling thread's pseudo handle.
            unsafe { GetThreadPriority(GetCurrentThread()) }
        })
        .join()
        .unwrap();
        let want = level(mode(), Role::Census).unwrap_or(0);
        assert_eq!(got, want);
    }

    #[test]
    fn the_background_switch_reads_its_values() {
        assert_eq!(parse_background(None), HostBackground::Untouched);
        assert_eq!(parse_background(Some("0")), HostBackground::Off);
        assert_eq!(parse_background(Some("1")), HostBackground::Untouched);
        assert_eq!(parse_background(Some(" low ")), HostBackground::Low);
        assert_eq!(parse_background(Some("pin")), HostBackground::Pin);
    }

    #[test]
    fn pinning_leaves_the_last_core() {
        assert_eq!(pin_mask(12), 0b1100_0000_0000);
        assert_eq!(pin_mask(4), 0b1100);
        assert_eq!(pin_mask(2), 0b10);
        assert_eq!(pin_mask(1), 1);
        assert!(is_host_background("D3D Background Thread 3"));
        assert!(!is_host_background("title-main"));
    }

    /// A thread named like the host's is found and lowered; others are left.
    #[cfg(windows)]
    #[test]
    fn a_thread_named_like_the_hosts_is_lowered() {
        use std::sync::mpsc;
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority, SetThreadDescription};
        fn named(name: &'static str, ready: mpsc::Sender<()>, done: mpsc::Receiver<()>) -> std::thread::JoinHandle<i32> {
            std::thread::spawn(move || {
                let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
                // SAFETY: a NUL-terminated name for the calling thread.
                unsafe { SetThreadDescription(GetCurrentThread(), wide.as_ptr()) };
                ready.send(()).unwrap();
                let _ = done.recv();
                // SAFETY: the calling thread's pseudo handle.
                unsafe { GetThreadPriority(GetCurrentThread()) }
            })
        }
        let (ready, is_ready) = mpsc::channel();
        let (done, is_done) = mpsc::channel::<()>();
        let (other_done, other_is_done) = mpsc::channel::<()>();
        let theirs = named("D3D Background Thread 9", ready.clone(), is_done);
        let ours = named("victory-test-other", ready, other_is_done);
        is_ready.recv().unwrap();
        is_ready.recv().unwrap();
        let mut seen = std::collections::HashSet::new();
        assert!(lower_host_background(HostBackground::Low, &mut seen) >= 1);
        assert_eq!(lower_host_background(HostBackground::Low, &mut seen), 0, "each thread once");
        drop(done);
        drop(other_done);
        assert_eq!(theirs.join().unwrap(), LOWEST);
        assert_eq!(ours.join().unwrap(), 0);
    }
}
