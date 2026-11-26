//! The title's scheduling requests: the processors it asks for its threads,
//! and whether Windows may boost them (ported from perf/main a596b9894;
//! thread priorities are `kernel::SetThreadPriority`'s, with
//! `VICTORY_TITLE_PRIORITIES`, and logged there).
//!
//! The title was built for the console's eight cores and sets its threads'
//! processors (`SetThreadGroupAffinity`) and the process's priority boost
//! itself; on the host these reach Windows. On a PC with fewer cores than
//! the console (six here) a pinned thread may share its processor with
//! others while processors stay idle. Each request is logged (the first
//! [`LOGGED`] of each kind) and passed on unchanged, so a run shows what
//! the title asks for; switches let a run leave a kind out:
//! - `VICTORY_TITLE_AFFINITY=0`: processor requests are answered as done
//!   (with the thread's present processors as the previous ones) and not
//!   made, so the title's threads run on any processor;
//! - `VICTORY_TITLE_PRIORITY_BOOST=0`: the process's priority boost is
//!   left as Windows has it (on), whatever the title asks.
//!
//! Left out, a request's later query (`GetThreadGroupAffinity`) answers
//! what Windows has, not what was asked.
#![allow(non_snake_case)]
// Title code calls these through its import table, passing pointers the real
// API would trust.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use crate::HleModule;
use crate::hle_export;

/// Requests logged per kind.
const LOGGED: u32 = 64;

/// Whether the title's requests of a kind reach Windows (`VICTORY_<name>`;
/// only `0` turns it off).
fn passes(name: &str, cell: &'static OnceLock<bool>) -> bool {
    *cell.get_or_init(|| std::env::var_os(name).is_none_or(|v| v != "0"))
}

fn affinity_passes() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    passes("VICTORY_TITLE_AFFINITY", &ON)
}

fn boost_passes() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    passes("VICTORY_TITLE_PRIORITY_BOOST", &ON)
}

/// Whether the `n`th request of a kind (counted in `count`) is logged.
fn log_next(count: &AtomicU32) -> bool {
    count.fetch_add(1, Relaxed) < LOGGED
}

/// `GROUP_AFFINITY`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct GroupAffinity {
    pub mask: usize,
    pub group: u16,
    pub reserved: [u16; 3],
}

pub extern "system" fn SetThreadGroupAffinity(
    thread: *mut c_void,
    affinity: *const GroupAffinity,
    previous: *mut GroupAffinity,
) -> i32 {
    static SEEN: AtomicU32 = AtomicU32::new(0);
    let pass = affinity_passes();
    if log_next(&SEEN) && !affinity.is_null() {
        // SAFETY: the title's structure, checked for null.
        let asked = unsafe { *affinity };
        tracing::info!(
            thread = host::thread_id(thread),
            group = asked.group,
            mask = format_args!("{:#x}", asked.mask),
            processors = host::processors(),
            passed = pass,
            "title thread affinity"
        );
    }
    if pass {
        host::set_thread_group_affinity(thread, affinity, previous)
    } else {
        host::get_thread_group_affinity(thread, previous)
    }
}

pub extern "system" fn SetProcessPriorityBoost(process: *mut c_void, disable: i32) -> i32 {
    static SEEN: AtomicU32 = AtomicU32::new(0);
    let pass = boost_passes();
    if log_next(&SEEN) {
        tracing::info!(disable, passed = pass, "title process priority boost");
    }
    if pass { host::set_process_priority_boost(process, disable) } else { 1 }
}

/// Whether the title's `Sleep(0)` returns at once after work of the thread's
/// own (`VICTORY_TITLE_YIELD=quick`; otherwise every call is the host's).
///
/// `Sleep(0)` gives the rest of the time slice to another thread that is ready
/// for the same processor. On the console the title's busy threads have a core
/// each and the call returns at once; on a PC of six cores with the title's
/// threads and ours all wanting them there nearly always is such a thread.
/// The title's streaming thread, which its main thread waits for every frame,
/// calls it between pieces of work some fifty times a frame: in the frame
/// timeline of 2026-11-26 (opening cutscene, steady stretch, 61.6 ms a frame)
/// those calls took 0.17 to 0.50 ms each and 7.7 ms a frame of the chain a
/// present came out of.
///
/// Measured the same day and left off: no gain. The thread's calls
/// (title+0x4fb0c27) are a spin on the title's own job workers, not yields
/// between work: with the switch it asked about three times as often (244
/// host yields a frame against 92) and stood 31.8 ms a frame in them against
/// 12.8, and frame times were the same within run-to-run noise.
fn quick_yield() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_TITLE_YIELD").is_some_and(|v| v == "quick"))
}

/// `Sleep(0)` calls closer together than this have no work of the thread's own
/// between them: a spin on something another thread must do.
const SPIN_GAP: std::time::Duration = std::time::Duration::from_micros(20);

/// So many calls of a spin return at once; from then on each is the host's
/// yield, as before, so that a thread that waits does not hold a processor.
const SPIN_PATIENCE: u32 = 32;

/// The run of close calls after one more, `gap` after the one before it.
fn spin_run(run: u32, gap: Option<std::time::Duration>) -> u32 {
    match gap {
        Some(gap) if gap < SPIN_GAP => run.saturating_add(1),
        _ => 0,
    }
}

/// Whether the calling thread is spinning on `Sleep(0)` ([`SPIN_PATIENCE`]).
fn spinning() -> bool {
    use std::cell::Cell;
    use std::time::Instant;
    thread_local! {
        static LAST: Cell<(Option<Instant>, u32)> = const { Cell::new((None, 0)) };
    }
    let now = Instant::now();
    LAST.with(|last| {
        let (at, run) = last.get();
        let run = spin_run(run, at.map(|at| now.duration_since(at)));
        last.set((Some(now), run));
        run >= SPIN_PATIENCE
    })
}

/// The title's `Sleep` ([`quick_yield`]); any other length is the host's.
pub extern "system" fn Sleep(milliseconds: u32) {
    if milliseconds == 0 && quick_yield() && !spinning() {
        std::hint::spin_loop();
        return;
    }
    host::sleep(milliseconds)
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "threads",
        dlls: &[
            "kernel32.dll",
            "kernelbase.dll",
            "api-ms-win-core-processthreads-*",
            "api-ms-win-core-processtopology-*",
            "api-ms-win-core-synch-*",
        ],
        exports: vec![
            hle_export!(SetThreadGroupAffinity),
            hle_export!(SetProcessPriorityBoost),
            hle_export!(Sleep),
        ],
    }
}

mod host {
    use super::GroupAffinity;
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        #[link_name = "SetThreadGroupAffinity"]
        fn set_group(thread: *mut c_void, affinity: *const GroupAffinity, previous: *mut GroupAffinity) -> i32;
        #[link_name = "GetThreadGroupAffinity"]
        fn get_group(thread: *mut c_void, affinity: *mut GroupAffinity) -> i32;
        #[link_name = "SetProcessPriorityBoost"]
        fn set_boost(process: *mut c_void, disable: i32) -> i32;
        #[link_name = "GetThreadId"]
        fn get_thread_id(thread: *mut c_void) -> u32;
        #[link_name = "GetActiveProcessorCount"]
        fn active_processors(group: u16) -> u32;
        #[link_name = "Sleep"]
        fn host_sleep(milliseconds: u32);
    }

    pub(super) fn sleep(milliseconds: u32) {
        // SAFETY: a plain call.
        unsafe { host_sleep(milliseconds) }
    }

    // SAFETY (every function): the title's own arguments, passed to the
    // host function of the same contract.

    pub(super) fn set_thread_group_affinity(
        thread: *mut c_void,
        affinity: *const GroupAffinity,
        previous: *mut GroupAffinity,
    ) -> i32 {
        // SAFETY: see above.
        unsafe { set_group(thread, affinity, previous) }
    }

    /// Answers a request that is not made: success, with the thread's
    /// present processors as the previous ones if asked for.
    pub(super) fn get_thread_group_affinity(thread: *mut c_void, previous: *mut GroupAffinity) -> i32 {
        if previous.is_null() {
            return 1;
        }
        // SAFETY: see above.
        unsafe { get_group(thread, previous) }
    }

    pub(super) fn set_process_priority_boost(process: *mut c_void, disable: i32) -> i32 {
        // SAFETY: see above.
        unsafe { set_boost(process, disable) }
    }

    pub(super) fn thread_id(thread: *mut c_void) -> u32 {
        // SAFETY: see above (0 for a handle that is not a thread's).
        unsafe { get_thread_id(thread) }
    }

    /// Logical processors of group 0.
    pub(super) fn processors() -> u32 {
        // SAFETY: a plain query.
        unsafe { active_processors(0) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The calling thread's pseudo handle.
    fn me() -> *mut c_void {
        -2isize as *mut c_void
    }

    #[test]
    fn requests_resolve_to_ours_by_every_name_the_title_uses() {
        for (dll, name) in [
            ("api-ms-win-core-processtopology-l1-1-0.dll", "SetThreadGroupAffinity"),
            ("api-ms-win-core-processthreads-l1-1-2.dll", "SetProcessPriorityBoost"),
            ("kernel32.dll", "SetThreadGroupAffinity"),
        ] {
            assert!(crate::registry::lookup(dll, name).is_some(), "{dll}!{name}");
        }
        // Their neighbours still go to the host.
        assert!(crate::registry::lookup("api-ms-win-core-processtopology-l1-1-0.dll", "GetThreadGroupAffinity").is_none());
        for dll in ["api-ms-win-core-synch-l1-2-0.dll", "api-ms-win-core-synch-l1-1-0.dll", "kernel32.dll"] {
            assert!(crate::registry::lookup(dll, "Sleep").is_some(), "{dll}!Sleep");
        }
        assert!(crate::registry::lookup("api-ms-win-core-synch-l1-2-0.dll", "WaitForSingleObject").is_none());
    }

    /// Work between two `Sleep(0)` calls starts the count again; calls with
    /// nothing between them add up to a spin.
    #[test]
    fn a_spin_is_calls_with_nothing_between_them() {
        let us = std::time::Duration::from_micros;
        assert_eq!(spin_run(0, None), 0);
        assert_eq!(spin_run(7, Some(us(150))), 0);
        assert_eq!(spin_run(7, Some(SPIN_GAP)), 0);
        assert_eq!(spin_run(7, Some(us(3))), 8);
        assert_eq!(spin_run(u32::MAX, Some(us(0))), u32::MAX);
        // A thread that only calls: the first calls are quick, then it spins.
        std::thread::spawn(move || {
            let quick = (0..10_000).take_while(|_| !spinning()).count();
            assert!(quick >= SPIN_PATIENCE as usize && quick < 10_000, "{quick}");
            // Work of its own between calls, and it is no spin any more.
            std::thread::sleep(us(500));
            assert!(!spinning());
            // Any length is slept, and none is not an error.
            Sleep(0);
            let began = std::time::Instant::now();
            Sleep(3);
            assert!(began.elapsed() >= us(2_000));
        })
        .join()
        .unwrap();
    }

    /// Passed on, a request is made and the previous processors come back.
    #[test]
    fn a_passed_request_is_made() {
        std::thread::spawn(|| {
            let mut now = GroupAffinity::default();
            assert_ne!(host::get_thread_group_affinity(me(), &mut now), 0);
            let one = GroupAffinity { mask: now.mask & now.mask.wrapping_neg(), group: now.group, reserved: [0; 3] };
            let mut previous = GroupAffinity::default();
            assert_ne!(host::set_thread_group_affinity(me(), &one, &mut previous), 0);
            assert_eq!(previous.mask, now.mask);
            let mut after = GroupAffinity::default();
            host::get_thread_group_affinity(me(), &mut after);
            assert_eq!(after.mask, one.mask);
        })
        .join()
        .unwrap();
    }

    /// Left out, a request answers success and changes nothing.
    #[test]
    fn a_request_left_out_changes_nothing() {
        std::thread::spawn(|| {
            let mut now = GroupAffinity::default();
            host::get_thread_group_affinity(me(), &mut now);
            let mut previous = GroupAffinity::default();
            assert_ne!(host::get_thread_group_affinity(me(), &mut previous), 0);
            assert_eq!(previous.mask, now.mask);
            assert_ne!(host::get_thread_group_affinity(me(), std::ptr::null_mut()), 0);
        })
        .join()
        .unwrap();
    }
}
