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

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "threads",
        dlls: &[
            "kernel32.dll",
            "kernelbase.dll",
            "api-ms-win-core-processthreads-*",
            "api-ms-win-core-processtopology-*",
        ],
        exports: vec![
            hle_export!(SetThreadGroupAffinity),
            hle_export!(SetProcessPriorityBoost),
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
