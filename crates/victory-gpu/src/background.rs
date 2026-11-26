//! The host's background shader work: how much processor time it takes,
//! and asking the driver to finish it at once.
//!
//! D3D12 runs threads named "D3D Background Thread N" on which the driver
//! compiles pipelines again (re-optimises them) after they are made or
//! loaded, for the first runs of a program. On the user's PC (RTX 3080 Ti,
//! driver 621.14) four of them took about 3,000 ms of processor time per
//! frame in the first run of every new `victory.exe`. The device can be
//! asked to commit its measurements (at high priority only with Windows'
//! Developer Mode on)
//! (`SetBackgroundProcessingMode(ALLOWED, COMMIT_RESULTS_HIGH_PRIORITY)`),
//! signalling an event when done; that is done here in the warm-up
//! (`victory warm`) and once in the title, and the threads' processor time
//! is measured so the log says when the work ends.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{BOOL, Interface};

/// The host's background threads found so far: thread id and a handle
/// kept open to read its times. Written by [`refresh`] only (the watcher
/// thread, or a warm-up before it waits); read by every
/// [`host_background_cpu`].
static KNOWN: std::sync::Mutex<Vec<(u32, usize)>> = std::sync::Mutex::new(Vec::new());

/// The processor time, in milliseconds, of this process's threads named
/// "D3D Background Thread ..." found so far (user + kernel; an ended
/// thread keeps its total), and how many there are. Cheap: one
/// `GetThreadTimes` per thread on handles kept open. The threads are
/// found by a watcher thread ([`watch`], started by the first call): the
/// look over every thread of the system took a thread snapshot on the
/// thread that presents, inside the frame (3 of 26 samples of it).
pub fn host_background_cpu() -> (u64, usize) {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetThreadTimes;
    watch();
    let ms = |t: FILETIME| ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) / 10_000;
    let known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let mut total = 0u64;
    for &(_, thread) in known.iter() {
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut a, mut b, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: a thread handle kept open by `refresh`; four out pointers.
        if unsafe { GetThreadTimes(thread as _, &mut a, &mut b, &mut kernel, &mut user) } != 0 {
            total += ms(kernel) + ms(user);
        }
    }
    (total, known.len())
}

/// Starts, once, the thread that looks for the host's background threads:
/// every second for the first minute, then every ten seconds (the host
/// makes them with its device and may make more later). Lowest priority.
pub fn watch() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let made = std::thread::Builder::new().name("victory-driver-threads".into()).spawn(|| {
            crate::priority::enter(crate::priority::Role::Census);
            for round in 0u64.. {
                refresh();
                std::thread::sleep(Duration::from_secs(if round < 60 { 1 } else { 10 }));
            }
        });
        if let Err(error) = made {
            tracing::warn!(%error, "no thread to find the host's background threads");
        }
    });
}

/// One look over this process's threads: the background threads not known
/// yet are added to [`KNOWN`] with a handle kept open.
pub fn refresh() {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE, LocalFree};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcessId, GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
    };
    let known: Vec<u32> = KNOWN.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|k| k.0).collect();
    let mut found = Vec::new();
    // SAFETY: plain calls; the snapshot handle is closed below.
    let (process, snapshot) = unsafe { (GetCurrentProcessId(), CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)) };
    if snapshot == INVALID_HANDLE_VALUE {
        return;
    }
    // SAFETY: plain data for which all zeros is valid.
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<THREADENTRY32>() as u32;
    // SAFETY: `entry` has its size set, and the snapshot is ours.
    let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == process && !known.contains(&entry.th32ThreadID) {
            // SAFETY: a thread of this process; kept or closed below.
            let thread = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, entry.th32ThreadID) };
            if !thread.is_null() {
                let mut text: *mut u16 = std::ptr::null_mut();
                let mut keep = false;
                // SAFETY: on success `text` is a NUL-terminated string we free.
                if unsafe { GetThreadDescription(thread, &mut text) } >= 0 && !text.is_null() {
                    // SAFETY: NUL terminated, as the call returns it.
                    let name = unsafe {
                        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
                        String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
                    };
                    // SAFETY: allocated by the call for us.
                    unsafe { LocalFree(text.cast()) };
                    keep = name.starts_with("D3D Background Thread");
                }
                if keep {
                    found.push((entry.th32ThreadID, thread as usize));
                } else {
                    // SAFETY: opened above, not kept.
                    unsafe { CloseHandle(thread) };
                }
            }
        }
        // SAFETY: as for the first.
        more = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
    }
    // SAFETY: made above.
    unsafe { CloseHandle(snapshot) };
    if !found.is_empty() {
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        for f in found {
            if known.iter().any(|k| k.0 == f.0) {
                // SAFETY: a duplicate handle we opened.
                unsafe { CloseHandle(f.1 as _) };
            } else {
                known.push(f);
            }
        }
    }
}

/// How a commit of the driver's measurements ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Commit {
    /// The device refused the request (its HRESULT).
    Refused(i32),
    /// The event came: the driver says it is done.
    Done,
    /// The time limit passed first.
    TimedOut,
}

/// Asks the device to commit what its background work has measured (at
/// high priority where allowed, else at normal), and waits up to `limit` for the event that says it is
/// done, with a progress line every ten seconds (the background threads'
/// processor time so far). `what` names the caller in the lines.
pub fn commit_now(device: &ID3D12Device, what: &str, limit: Duration) -> Commit {
    let started = Instant::now();
    refresh();
    let (cpu_before, _) = host_background_cpu();
    let Ok(device6) = device.cast::<ID3D12Device6>() else {
        tracing::info!(what, "the host's background shader work: no ID3D12Device6, nothing asked");
        return Commit::Refused(windows::Win32::Foundation::E_NOINTERFACE.0);
    };
    // SAFETY: a plain auto-reset event, closed when this returns.
    let Ok(event) = (unsafe { CreateEventW(None, false, false, None) }) else {
        return Commit::Refused(windows::Win32::Foundation::E_FAIL.0);
    };
    let _close = Close(event);
    let mut further = BOOL(0);
    // At high priority where the device allows it; on the user's PC
    // (Developer Mode off) it answers 0x887a002d to that and to every
    // DISABLE_* mode, and takes COMMIT_RESULTS (the probe test's table).
    let mut ask = |action| {
        // SAFETY: a live device; the event and the out value outlive the call.
        unsafe {
            device6.SetBackgroundProcessingMode(
                D3D12_BACKGROUND_PROCESSING_MODE_ALLOWED,
                action,
                Some(event),
                Some(&raw mut further),
            )
        }
    };
    let mut priority = "high";
    let mut asked = ask(D3D12_MEASUREMENTS_ACTION_COMMIT_RESULTS_HIGH_PRIORITY);
    if asked.is_err() {
        priority = "normal";
        asked = ask(D3D12_MEASUREMENTS_ACTION_COMMIT_RESULTS);
    }
    if let Err(e) = asked {
        tracing::info!(what, hresult = format_args!("{:#010x}", e.code().0), "the host's background shader work: commit refused");
        return Commit::Refused(e.code().0);
    }
    tracing::info!(
        what,
        priority,
        further_measurements_desired = further.as_bool(),
        limit_s = limit.as_secs(),
        "the host's background shader work: asked to commit its results; waiting for it"
    );
    let outcome = loop {
        let left = limit.saturating_sub(started.elapsed());
        if left.is_zero() {
            break Commit::TimedOut;
        }
        let step = left.min(Duration::from_secs(10));
        // SAFETY: our own event.
        if unsafe { WaitForSingleObject(event, step.as_millis() as u32) } == WAIT_OBJECT_0 {
            break Commit::Done;
        }
        let (cpu, threads) = host_background_cpu();
        tracing::info!(
            what,
            seconds = started.elapsed().as_secs(),
            threads,
            cpu_ms = cpu.saturating_sub(cpu_before),
            "the host's background shader work: still committing"
        );
    };
    let (cpu, threads) = host_background_cpu();
    tracing::info!(
        what,
        ?outcome,
        seconds = format_args!("{:.1}", started.elapsed().as_secs_f64()),
        threads,
        cpu_ms = cpu.saturating_sub(cpu_before),
        "the host's background shader work: commit ended"
    );
    outcome
}

/// Waits until the background threads have used less than `quiet_ms` of
/// processor time over each of three seconds in a row, or `limit` passes;
/// logs how long that took. Returns the seconds waited and whether they
/// went quiet.
pub fn wait_quiet(what: &str, quiet_ms: u64, limit: Duration) -> (f64, bool) {
    let started = Instant::now();
    let (first, _) = host_background_cpu();
    let (mut last, mut calm) = (first, 0);
    let quiet = loop {
        if started.elapsed() >= limit {
            break false;
        }
        std::thread::sleep(Duration::from_secs(1));
        let (now, _) = host_background_cpu();
        calm = if now.saturating_sub(last) < quiet_ms { calm + 1 } else { 0 };
        last = now;
        if calm >= 3 {
            break true;
        }
    };
    let seconds = started.elapsed().as_secs_f64();
    tracing::info!(
        what,
        quiet,
        seconds = format_args!("{seconds:.0}"),
        cpu_ms = last.saturating_sub(first),
        "the host's background shader work: {}",
        if quiet { "gone quiet (the driver's warm-up is over)" } else { "still busy at the time limit" }
    );
    (seconds, quiet)
}

/// In the title, once: when the pipeline workers first run out of work
/// after starting the library's early pipelines, commits the measurements
/// and logs when the background threads go quiet. On a
/// thread of its own; `VICTORY_D3D12_COMMIT=0` leaves it out.
pub fn commit_in_title(device: ID3D12Device) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if std::env::var_os("VICTORY_D3D12_COMMIT").is_some_and(|v| v == "0") {
        return;
    }
    ONCE.call_once(move || {
        let device = SendDevice(device);
        let spawned = std::thread::Builder::new().name("victory-driver-warmup".into()).spawn(move || {
            crate::priority::enter(crate::priority::Role::Background);
            let device = device;
            commit_now(&device.0, "title", Duration::from_secs(300));
            wait_quiet("title", 100, Duration::from_secs(900));
        });
        if let Err(error) = spawned {
            tracing::warn!(%error, "no thread to commit the host's background shader work");
        }
    });
}

/// The warm-up's end (`victory warm`): after the pipelines are made or
/// loaded, commits the driver's measurements and waits for the background
/// threads to go quiet, so the driver's caches hold the re-optimised code
/// before the title runs. Nothing if no device was made.
pub fn warm_up_driver(limit: Duration) {
    let Some(host) = crate::host::host() else {
        tracing::info!("the host's background shader work: no device in this warm-up, nothing to commit");
        return;
    };
    commit_now(&host.device, "warm", limit);
    wait_quiet("warm", 100, limit);
}

/// The end of one `victory warm` process (its pipelines made): the
/// driver's results committed, waited for up to `limit`. Without the
/// quiet wait: the processes follow each other, and the next one's
/// pipelines would keep the threads busy anyway.
pub fn commit_made(limit: Duration) {
    if let Some(host) = crate::host::host() {
        commit_now(&host.device, "warm", limit);
    }
}

/// D3D12 devices are free-threaded.
struct SendDevice(ID3D12Device);
// SAFETY: see above.
unsafe impl Send for SendDevice {}

struct Close(HANDLE);
impl Drop for Close {
    fn drop(&mut self) {
        // SAFETY: an event we made.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// One cell of [`probe`]: mode, action, the HRESULT with an event and an
/// out value, whether further measurements were desired, whether the event
/// came within two seconds, and the HRESULT with neither.
pub type ProbeRow = (&'static str, &'static str, i32, bool, Option<bool>, i32);

/// Calls `SetBackgroundProcessingMode` with every mode and measurement
/// action on `device` and returns what each answered, then leaves the
/// device at ALLOWED with KEEP_ALL. For the probe test (and `victory warm
/// --probe-background`), never in a run.
pub fn probe(device: &ID3D12Device) -> Vec<ProbeRow> {
    let Ok(device6) = device.cast::<ID3D12Device6>() else {
        return Vec::new();
    };
    let modes = [
        ("ALLOWED", D3D12_BACKGROUND_PROCESSING_MODE_ALLOWED),
        ("ALLOW_INTRUSIVE_MEASUREMENTS", D3D12_BACKGROUND_PROCESSING_MODE_ALLOW_INTRUSIVE_MEASUREMENTS),
        ("DISABLE_BACKGROUND_WORK", D3D12_BACKGROUND_PROCESSING_MODE_DISABLE_BACKGROUND_WORK),
        ("DISABLE_PROFILING_BY_SYSTEM", D3D12_BACKGROUND_PROCESSING_MODE_DISABLE_PROFILING_BY_SYSTEM),
    ];
    let actions = [
        ("KEEP_ALL", D3D12_MEASUREMENTS_ACTION_KEEP_ALL),
        ("COMMIT_RESULTS", D3D12_MEASUREMENTS_ACTION_COMMIT_RESULTS),
        ("COMMIT_RESULTS_HIGH_PRIORITY", D3D12_MEASUREMENTS_ACTION_COMMIT_RESULTS_HIGH_PRIORITY),
        ("DISCARD_PREVIOUS", D3D12_MEASUREMENTS_ACTION_DISCARD_PREVIOUS),
    ];
    let mut rows = Vec::new();
    for (mode_name, mode) in modes {
        for (action_name, action) in actions {
            // SAFETY: a plain auto-reset event, closed below.
            let event = unsafe { CreateEventW(None, false, false, None) }.ok();
            let _close = event.map(Close);
            let mut further = BOOL(0);
            // SAFETY: a live device; the event and out value outlive the call.
            let hr = unsafe { device6.SetBackgroundProcessingMode(mode, action, event, Some(&raw mut further)) }
                .map_or_else(|e| e.code().0, |()| 0);
            // SAFETY: our own event.
            let signalled = (hr >= 0)
                .then(|| event.map(|e| unsafe { WaitForSingleObject(e, 2000) } == WAIT_OBJECT_0))
                .flatten();
            // SAFETY: as above, without an event or out value.
            let bare = unsafe { device6.SetBackgroundProcessingMode(mode, action, None, None) }
                .map_or_else(|e| e.code().0, |()| 0);
            rows.push((mode_name, action_name, hr, further.as_bool(), signalled, bare));
        }
    }
    // SAFETY: as above, without an event.
    let _ = unsafe {
        device6.SetBackgroundProcessingMode(
            D3D12_BACKGROUND_PROCESSING_MODE_ALLOWED,
            D3D12_MEASUREMENTS_ACTION_KEEP_ALL,
            None,
            None,
        )
    };
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table of what this PC's device answers, on the real adapter:
    /// `cargo test --release -p victory-gpu background_probe -- --ignored --nocapture`.
    #[test]
    #[ignore = "a probe on the real card: run it by name with --ignored --nocapture"]
    fn background_probe() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: the default adapter; the out value is ours.
        unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.unwrap();
        let device = device.unwrap();
        println!("{:<30} {:<30} {:>10}  further  event        {:>10}", "mode", "action", "hresult", "bare");
        for (mode, action, hr, further, signalled, bare) in probe(&device) {
            println!("{mode:<30} {action:<30} {hr:#010x}  {further:<7}  {signalled:<11?}  {bare:#010x}");
        }
        let (cpu, threads) = host_background_cpu();
        println!("background threads {threads}, {cpu} ms so far");
    }

    /// A thread named like the host's is found by a look and its time is
    /// then read from the kept handle, which goes on counting after the
    /// thread has ended.
    #[test]
    fn a_background_thread_is_found_once_and_timed() {
        // (Other tests name threads so too: this one is told by its id.)
        let (tell, id) = std::sync::mpsc::channel();
        let busy = std::thread::Builder::new()
            .name("D3D Background Thread 77".into())
            .spawn(move || {
                // SAFETY: a plain query of the calling thread.
                tell.send(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }).unwrap();
                // Busy for 150 ms of its own processor time (not of the
                // clock: other tests share the processors).
                let own = || {
                    use windows_sys::Win32::Foundation::FILETIME;
                    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
                    let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
                    let (mut a, mut b, mut k, mut u) = (z, z, z, z);
                    // SAFETY: the calling thread; four out pointers.
                    unsafe { GetThreadTimes(GetCurrentThread(), &mut a, &mut b, &mut k, &mut u) };
                    let ms = |t: FILETIME| ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) / 10_000;
                    ms(k) + ms(u)
                };
                let mut x = 0u64;
                while own() < 150 {
                    for _ in 0..10_000 {
                        x = std::hint::black_box(x.wrapping_add(1));
                    }
                }
            })
            .unwrap();
        let id = id.recv().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        refresh();
        refresh();
        let ours = || KNOWN.lock().unwrap().iter().filter(|k| k.0 == id).count();
        assert_eq!(ours(), 1, "found once");
        let (before, _) = host_background_cpu();
        busy.join().unwrap();
        let (after, _) = host_background_cpu();
        assert_eq!(ours(), 1);
        assert!(after >= before && after >= 100, "its time is read after it ended: {after} ms");
    }
}
