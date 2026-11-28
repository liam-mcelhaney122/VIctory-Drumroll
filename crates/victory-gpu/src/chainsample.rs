//! Diagnostics: where the title's own threads are, sample by sample.
//! `VICTORY_CHAIN_SAMPLE=<Hz>` starts a thread that looks at every thread
//! of the title's that often (threads that started in the title's image,
//! and the one named `title-main`): the thread is stopped, its registers,
//! its processor cycles and up to 64 KiB of its stack are taken, and it
//! runs on; the stack is then unwound on the copy with the modules' own
//! unwind tables. The time since the thread's sample before goes to what it
//! was found at:
//!
//! - title code, by function, with what the instruction it stood at reads
//!   or writes (the moved reservation's parts, the tiled heap's sides, the
//!   general heaps: [`region`]);
//! - our code, by function and the frames above it;
//! - the system, by the exported function nearest below the instruction
//!   (a wait or another call) and the first frames of ours or the title's
//!   above it.
//!
//! Each with the processor cycles the thread used in that time, so that a
//! thread standing in title code without running (not given a processor, or
//! in the kernel for a fault) shows as wall time without cycles.
//!
//! `VICTORY_CHAIN_SAMPLE_FILE=<file>` gets the whole table every ten
//! seconds, each time all of it since the start (`tools/bench/ownbuf/chain.py`
//! takes two of them apart). While a timeline records, every sample goes
//! into it as well, and its summary says what the samples in the chain's
//! parts outside our spans were. Guard faults are counted here by the
//! faulting instruction and the region ([`fault`]).
//!
//! Nothing between the stop and the going on of a thread allocates or takes
//! a lock: the thread stopped may hold either.

use std::collections::HashMap;
use std::ffi::c_void;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::System::Diagnostics::Debug::CONTEXT;

use crate::timeline::ticks;

mod operand;

/// Bytes of a thread's stack taken, from its stack pointer on.
const COPY: usize = 64 << 10;
/// Zeroes behind them: a frame that reaches past the copy reads these.
const SLACK: usize = 1 << 20;
/// Frames unwound at most.
const DEEP: usize = 64;
/// Frames above the innermost one that a sample is told apart by.
const SITES: usize = 3;
/// Seconds between two tables in the file.
const EVERY: u64 = 10;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryThreadCycleTime(thread: *mut c_void, cycles: *mut u64) -> i32;
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationThread(thread: *mut c_void, class: i32, out: *mut c_void, len: u32, returned: *mut u32) -> i32;
    fn NtWaitForSingleObject(handle: *mut c_void, alertable: u8, timeout: *const i64) -> i32;
    fn NtReadVirtualMemory(process: *mut c_void, at: *const c_void, to: *mut c_void, size: usize, done: *mut usize) -> i32;
}

/// What was asked for.
struct Asked {
    hz: u32,
    file: Option<PathBuf>,
    /// `VICTORY_CHAIN_SAMPLE_THREADS=<offset>+<offset>..`: only the title's
    /// threads that run one of these functions (image offsets, hex) are
    /// sampled; empty: all of them. Run 25: 51 threads at 1,000 Hz came to
    /// 250-300 Hz each.
    threads: Vec<usize>,
    /// `VICTORY_CHAIN_SAMPLE_AFTER=<seconds>`: nothing is sampled (no
    /// thread is stopped) until that long after the first present.
    after: f64,
}

/// The image offsets of `a+b` or `a,b` (hex, with or without `0x`).
fn offsets(text: &str) -> Vec<usize> {
    text.split(['+', ','])
        .filter_map(|t| {
            let t = t.trim();
            usize::from_str_radix(t.strip_prefix("0x").or(t.strip_prefix("0X")).unwrap_or(t), 16).ok()
        })
        .collect()
}

fn asked() -> Option<&'static Asked> {
    static ASKED: OnceLock<Option<Asked>> = OnceLock::new();
    ASKED
        .get_or_init(|| {
            let hz = std::env::var("VICTORY_CHAIN_SAMPLE").ok()?.trim().parse::<u32>().ok().filter(|hz| *hz != 0)?;
            let file = std::env::var_os("VICTORY_CHAIN_SAMPLE_FILE").filter(|f| !f.is_empty()).map(PathBuf::from);
            let threads = std::env::var("VICTORY_CHAIN_SAMPLE_THREADS").map(|t| offsets(&t)).unwrap_or_default();
            let after = std::env::var("VICTORY_CHAIN_SAMPLE_AFTER").ok().and_then(|s| s.trim().parse::<f64>().ok()).filter(|s| s.is_finite() && *s > 0.0).unwrap_or(0.0);
            Some(Asked { hz: hz.clamp(10, 4000), file, threads, after })
        })
        .as_ref()
}

/// Whether the title's threads are sampled.
pub(crate) fn on() -> bool {
    asked().is_some()
}

fn frequency() -> u64 {
    static TICKS: OnceLock<u64> = OnceLock::new();
    *TICKS.get_or_init(|| {
        let mut ticks = 0;
        // SAFETY: a valid out pointer.
        unsafe { windows_sys::Win32::System::Performance::QueryPerformanceFrequency(&mut ticks) };
        ticks.max(1) as u64
    })
}

/// Frames presented, and what the sampler did since the last line of the
/// log: by where the thread was (the title's code, ours, the system's, no
/// module's) the ticks and the cycles, the samples, the ticks it worked.
static FRAMES: AtomicU64 = AtomicU64::new(0);
static WALL: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static CYCLES: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static SAMPLES: AtomicU64 = AtomicU64::new(0);
static WORKED: AtomicU64 = AtomicU64::new(0);
static LOST: AtomicU64 = AtomicU64::new(0);
static THREADS: AtomicUsize = AtomicUsize::new(0);
/// Processor cycles in a tick of the performance counter, as a float's bits.
static CYCLES_A_TICK: AtomicU64 = AtomicU64::new(0);

/// The processor's clock.
fn clock() -> u64 {
    // SAFETY: an instruction every processor this runs on has.
    #[allow(unused_unsafe)]
    unsafe {
        std::arch::x86_64::_rdtsc()
    }
}

fn cycles_a_tick() -> f64 {
    f64::from_bits(CYCLES_A_TICK.load(Relaxed)).max(1e-9)
}

/// The title's present came back.
pub(crate) fn frame() {
    let Some(asked) = asked() else {
        return;
    };
    static STARTED: AtomicBool = AtomicBool::new(false);
    FRAMES.fetch_add(1, Relaxed);
    if !STARTED.swap(true, Relaxed) {
        match std::thread::Builder::new().name("victory-chain-sample".into()).spawn(move || run(asked)) {
            Ok(_) => tracing::info!(
                hz = asked.hz,
                file = ?asked.file,
                after_seconds = asked.after,
                only = ?asked.threads.iter().map(|t| format!("title+{t:#x}")).collect::<Vec<_>>(),
                "the title's threads are sampled (VICTORY_CHAIN_SAMPLE); after that many seconds, and only those that run these functions (none named: all)"
            ),
            Err(_) => tracing::warn!("no thread to sample the title's threads"),
        }
    }
}

/// For the frame-rate line.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let f = frames.max(1e-9);
    let ms = |ticks: u64| ticks as f64 * 1e3 / frequency() as f64 / f;
    let wall: Vec<f64> = WALL.iter().map(|w| ms(w.swap(0, Relaxed))).collect();
    let ran: Vec<f64> = CYCLES.iter().map(|c| ms((c.swap(0, Relaxed) as f64 / cycles_a_tick()) as u64)).collect();
    tracing::info!(
        "chain sample per frame (ms where the title's threads were, of it on a processor): {:.1} samples of {} threads; title code {:.2} ({:.2}); \
         our code {:.2} ({:.2}); the system {:.2} ({:.2}); no module {:.2} ({:.2}); not counted (the sampler late) {:.2}; the sampler worked {:.2} ms",
        SAMPLES.swap(0, Relaxed) as f64 / f,
        THREADS.load(Relaxed),
        wall[0],
        ran[0],
        wall[1],
        ran[1],
        wall[2],
        ran[2],
        wall[3],
        ran[3],
        ms(LOST.swap(0, Relaxed)),
        ms(WORKED.swap(0, Relaxed)),
    );
}

// ---------------------------------------------------------------------------
// Where title memory lies, for the sampler.

/// The sampler's regions of title memory: the ten the account had before
/// its rows followed the title's declared regions (`crate::declared`). A
/// fault cell's key and a sample's word hold a region in four bits, and
/// [`PLACES`] names them, so the sampler keeps the ten; it also asks no
/// lock, which the declared regions' table would.
const REGIONS: usize = 10;

/// The region of `at`: a part of the moved graphics reservation (0 to 3:
/// its first two parts, the pool, the fourth and the fifth placeholder),
/// below 4 GiB (4), the tiled heap's processor or card side (5, 6), the
/// general heaps (`0x9........`, 7), the transient pool (`0xa........`, 8),
/// other (9).
#[inline]
fn region(at: usize) -> usize {
    match crate::ownbuf::redirect_part(at) {
        Some(part) => part,
        None => region_outside(at, crate::ownres::side_of(at)),
    }
}

/// [`region`] outside the reservation: `tiled` is 1 for the tiled heap's
/// processor side, 2 for its card side. Pure.
fn region_outside(at: usize, tiled: u8) -> usize {
    match tiled {
        1 => 5,
        2 => 6,
        _ if (at as u64) < 1 << 32 => 4,
        _ => match (at as u64) >> 32 {
            9 => 7,
            0xa => 8,
            _ => REGIONS - 1,
        },
    }
}

// ---------------------------------------------------------------------------
// Guard faults, by the faulting instruction and the region.

struct FaultCell {
    /// The instruction, shifted by four, and the region; plus one (0: free).
    key: AtomicU64,
    count: AtomicU64,
    ticks: AtomicU64,
}

const FAULT_CELLS: usize = 4096;
static FAULT: [FaultCell; FAULT_CELLS] = [const {
    FaultCell {
        key: AtomicU64::new(0),
        count: AtomicU64::new(0),
        ticks: AtomicU64::new(0),
    }
}; FAULT_CELLS];
/// Faults there was no cell for.
static FAULT_OVER: AtomicU64 = AtomicU64::new(0);

/// A write of the instruction `ip` to `at` faulted on a guarded block, and
/// the handler was entered at `entered` ([`ticks`]): called where the
/// handler is done with it. No lock and no allocation.
pub(crate) fn fault(at: usize, ip: usize, entered: u64) {
    if !on() {
        return;
    }
    let took = ticks().saturating_sub(entered);
    let key = ((ip as u64) << 4 | region(at) as u64) + 1;
    let first = (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 52) as usize;
    for i in 0..32 {
        let cell = &FAULT[(first + i) % FAULT_CELLS];
        let mine = match cell.key.load(Relaxed) {
            0 => match cell.key.compare_exchange(0, key, Relaxed, Relaxed) {
                Ok(_) => true,
                Err(taken) => taken == key,
            },
            there => there == key,
        };
        if mine {
            cell.count.fetch_add(1, Relaxed);
            cell.ticks.fetch_add(took, Relaxed);
            return;
        }
    }
    FAULT_OVER.fetch_add(1, Relaxed);
}

/// What a write fault that nothing is done about costs on this machine,
/// from the instruction to the instruction behind it (nanoseconds): the
/// kernel's part and the way through the handlers, which a handler cannot
/// time from inside. A page of our own, read-only, is written 2,000 times,
/// and a handler put in front of all others for that long goes on behind
/// the store.
fn fault_round_trip() -> u64 {
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, NTSTATUS};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
        RemoveVectoredExceptionHandler,
    };
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READONLY, VirtualAlloc, VirtualFree};
    static PAGE: AtomicUsize = AtomicUsize::new(0);
    static BEHIND: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "system" fn skip(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched.
        let r = unsafe { &*(*info).ExceptionRecord };
        let page = PAGE.load(Relaxed);
        if page != 0
            && r.ExceptionCode == EXCEPTION_ACCESS_VIOLATION as NTSTATUS
            && r.NumberParameters >= 2
            && r.ExceptionInformation[1] == page
        {
            // SAFETY: the faulting thread's context, to go on from.
            unsafe { (*(*info).ContextRecord).Rip = BEHIND.load(Relaxed) as u64 };
            return EXCEPTION_CONTINUE_EXECUTION;
        }
        EXCEPTION_CONTINUE_SEARCH
    }
    const TIMES: u64 = 2000;
    // SAFETY: a page of our own and a handler that takes its faults alone;
    // the store says where to go on before it faults.
    unsafe {
        let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READONLY);
        if page.is_null() {
            return 0;
        }
        let handler = AddVectoredExceptionHandler(1, Some(skip));
        if handler.is_null() {
            VirtualFree(page, 0, MEM_RELEASE);
            return 0;
        }
        PAGE.store(page as usize, Relaxed);
        let store = || {
            std::arch::asm!(
                "lea {t}, [rip + 2f]",
                "mov qword ptr [{behind}], {t}",
                "mov byte ptr [{page}], 1",
                "2:",
                t = out(reg) _,
                behind = in(reg) BEHIND.as_ptr(),
                page = in(reg) page,
                options(nostack),
            );
        };
        for _ in 0..100 {
            store();
        }
        let began = ticks();
        for _ in 0..TIMES {
            store();
        }
        let took = ticks() - began;
        PAGE.store(0, Relaxed);
        RemoveVectoredExceptionHandler(handler);
        VirtualFree(page, 0, MEM_RELEASE);
        took.saturating_mul(1_000_000_000) / frequency() / TIMES
    }
}

// ---------------------------------------------------------------------------
// Names: what an address is.

/// What is known of a function.
#[derive(Clone, Copy, Debug)]
struct Known {
    /// 0: the title's, 1: ours, 2: a system module's, 3: no module's.
    class: u8,
    /// Not shown among the frames above (the system's, the standard
    /// library's, the wrappers').
    skip: bool,
    /// The system's entry for exceptions: a fault is being handled.
    dispatch: bool,
    /// What it counts as: the function's beginning, or the exported
    /// function nearest below.
    norm: usize,
}

struct Module {
    base: usize,
    end: usize,
    name: String,
    /// Its exported functions by where they begin (asked for when wanted).
    exports: Option<Vec<(u32, String)>>,
}

#[derive(Default)]
struct Names {
    modules: Vec<Module>,
    /// When the modules were listed last ([`ticks`]).
    listed: u64,
    known: HashMap<usize, Known>,
    text: HashMap<usize, String>,
}

/// The exported functions of the module at `base`, by where they begin.
///
/// # Safety
/// A module of `size` bytes is loaded at `base` and stays.
unsafe fn exports(base: usize, size: usize) -> Vec<(u32, String)> {
    let word = |at: usize| match at.checked_add(4) {
        // SAFETY: inside the module.
        Some(end) if end <= size => unsafe { ((base + at) as *const u32).read_unaligned() },
        _ => 0,
    };
    let half = |at: usize| word(at) as u16;
    let pe = word(0x3c) as usize;
    let optional = pe + 24;
    if word(pe) != 0x4550 || half(optional) != 0x20b {
        return Vec::new();
    }
    let (table, table_size) = (word(optional + 112) as usize, word(optional + 116) as usize);
    if table == 0 {
        return Vec::new();
    }
    let (functions_n, names_n) = (word(table + 0x14) as usize, (word(table + 0x18) as usize).min(100_000));
    let (functions, names, ordinals) = (word(table + 0x1c) as usize, word(table + 0x20) as usize, word(table + 0x24) as usize);
    let mut out = Vec::with_capacity(names_n);
    for i in 0..names_n {
        let (name, ordinal) = (word(names + 4 * i) as usize, usize::from(half(ordinals + 2 * i)));
        if ordinal >= functions_n || name == 0 || name >= size {
            continue;
        }
        let begins = word(functions + 4 * ordinal);
        // (An entry inside the table is another module's function by name.)
        if begins == 0 || (begins as usize >= table && (begins as usize) < table + table_size) {
            continue;
        }
        let len = (0..(size - name).min(96)).take_while(|&k|
            // SAFETY: inside the module.
            unsafe { *((base + name + k) as *const u8) } != 0).count();
        // SAFETY: as above.
        let text = unsafe { std::slice::from_raw_parts((base + name) as *const u8, len) };
        out.push((begins, String::from_utf8_lossy(text).into_owned()));
    }
    out.sort();
    out.dedup_by_key(|e| e.0);
    out
}

impl Names {
    /// Lists the process's modules (those known keep what was read of them).
    fn list(&mut self) {
        use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
        use windows_sys::Win32::System::ProcessStatus::{K32EnumProcessModules, K32GetModuleInformation, MODULEINFO};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        self.listed = ticks();
        let mut handles = vec![std::ptr::null_mut(); 2048];
        let mut needed = 0u32;
        // SAFETY: a buffer of the size given; plain queries of our own process.
        unsafe {
            let process = GetCurrentProcess();
            if K32EnumProcessModules(process, handles.as_mut_ptr(), (handles.len() * 8) as u32, &mut needed) == 0 {
                return;
            }
            for &module in &handles[..(needed as usize / 8).min(handles.len())] {
                let base = module as usize;
                if self.modules.iter().any(|m| m.base == base) {
                    continue;
                }
                let mut info: MODULEINFO = std::mem::zeroed();
                if K32GetModuleInformation(process, module, &mut info, size_of::<MODULEINFO>() as u32) == 0 {
                    continue;
                }
                let mut path = [0u16; 512];
                let n = GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) as usize;
                let path = String::from_utf16_lossy(&path[..n.min(path.len())]);
                let file = path.rsplit(['\\', '/']).next().unwrap_or("?");
                let name = file.strip_suffix(".dll").or_else(|| file.strip_suffix(".DLL")).unwrap_or(file).to_string();
                self.modules.push(Module {
                    base,
                    end: base + info.SizeOfImage as usize,
                    name,
                    exports: None,
                });
            }
        }
    }

    fn module(&mut self, at: usize) -> Option<&mut Module> {
        let find = |modules: &[Module]| modules.iter().position(|m| m.base <= at && at < m.end);
        let mut found = find(&self.modules);
        if found.is_none() && (self.listed == 0 || ticks() - self.listed > frequency()) {
            self.list();
            found = find(&self.modules);
        }
        found.map(|i| &mut self.modules[i])
    }

    fn look(&mut self, anchor: usize) -> Known {
        if crate::callers::in_title(anchor).is_some() {
            return Known { class: 0, skip: false, dispatch: false, norm: anchor };
        }
        let own = crate::callers::own();
        if own.0 <= anchor && anchor < own.1 {
            let name = crate::timeline::name_of(anchor + 1);
            let plain = name.trim_start_matches('<').trim_start_matches("impl$").trim_start_matches(|c: char| c.is_ascii_digit());
            let skip = ["std::", "core::", "alloc::", "windows_core::", "windows::"].iter().any(|p| plain.starts_with(p))
                || ["timeline::hooks::", "timeline::record::"].iter().any(|p| name.contains(p));
            self.text.insert(anchor, name.replace("victory_gpu::", "").replace("victory_hle::", "hle::"));
            return Known { class: 1, skip, dispatch: false, norm: anchor };
        }
        let Some(module) = self.module(anchor) else {
            return Known { class: 3, skip: true, dispatch: false, norm: anchor & !0xfff };
        };
        let (base, end) = (module.base, module.end);
        // SAFETY: a module of the process's list; the system's and the
        // drivers' stay loaded.
        let table = module.exports.get_or_insert_with(|| unsafe { exports(base, end - base) });
        let place = (anchor - base) as u32;
        let (norm, text) = match table[..table.partition_point(|e| e.0 <= place)].last() {
            Some((begins, name)) if place - begins <= 0x200 => (base + *begins as usize, format!("{}!{name}", module.name)),
            // Far from an exported function: one of the module's own.
            Some((begins, name)) => (anchor, format!("{}!{name}+{:#x}", module.name, place - begins)),
            None => (anchor, format!("{}+{place:#x}", module.name)),
        };
        let dispatch = text.contains("KiUserExceptionDispatch");
        self.text.insert(norm, text);
        Known { class: 2, skip: true, dispatch, norm }
    }

    fn known(&mut self, anchor: usize) -> Known {
        if let Some(known) = self.known.get(&anchor) {
            return *known;
        }
        let known = self.look(anchor);
        self.known.insert(anchor, known);
        known
    }

    /// The text for what a function counts as.
    fn text(&self, norm: usize) -> String {
        match (crate::callers::in_title(norm), self.text.get(&norm)) {
            (Some(offset), _) => format!("title+{offset:#x}"),
            (None, Some(text)) => text.clone(),
            (None, None) if norm == 0 => String::new(),
            (None, None) => format!("{norm:#x}"),
        }
    }

    /// What a walk comes to: what it is told apart by (the innermost
    /// function and the first frames above that are shown), the innermost
    /// function, and whether an exception is being dispatched.
    fn key(&mut self, frames: &[Frame]) -> ([u64; 5], Known, bool) {
        let mut key = [0u64; 5];
        let Some(first) = frames.first() else {
            return (key, Known { class: 3, skip: true, dispatch: false, norm: 0 }, false);
        };
        let leaf = self.known(first.start);
        key[0] = leaf.norm as u64;
        let (mut n, mut dispatch) = (1, leaf.dispatch);
        for frame in &frames[1..] {
            let known = self.known(frame.start);
            dispatch |= known.dispatch;
            if !known.skip && n <= SITES {
                key[n] = known.norm as u64;
                n += 1;
            }
        }
        (key, leaf, dispatch)
    }

    /// The function a thread of the title's runs: where the walk, come to
    /// its end, leaves the title's image, the function called from there.
    fn root(&mut self, frames: &[Frame]) -> Option<(usize, usize)> {
        let outer = frames.iter().rposition(|f| crate::callers::in_title(f.start).is_some())?;
        if frames[outer + 1..].iter().any(|f| self.known(f.start).class == 0) {
            return None;
        }
        let entry = frames[outer].start;
        let called = outer.checked_sub(1).map(|i| frames[i].start).filter(|s| crate::callers::in_title(*s).is_some());
        Some((entry, called.unwrap_or(entry)))
    }
}

fn names<R>(with: impl FnOnce(&mut Names) -> R) -> R {
    static NAMES: Mutex<Option<Names>> = Mutex::new(None);
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    with(names.get_or_insert_with(Names::default))
}

// ---------------------------------------------------------------------------
// What a sample says of itself: one word.

/// The word's parts: where the thread was (0..3, [`Known::class`]), what
/// the instruction touched ([`PLACES`], shifted by 4), how (shifted by 8:
/// [`operand::Access`]), a register pointing into the mapping (bit 10), an
/// exception being dispatched (bit 11); from bit 32 on, of the sample's
/// time the thousandths the thread was on a processor.
const POINTS: u64 = 1 << 10;
const DISPATCH: u64 = 1 << 11;

/// What an instruction's memory operand lies in: nothing, the regions of
/// [`region`] (in its order), and what is no title memory.
const PLACES: [&str; 15] = [
    "",
    "res-low",
    "res-pool",
    "res-p4",
    "res-p5",
    "below-4g",
    "tiled-cpu",
    "tiled-card",
    "heaps-9",
    "pool-a",
    "other",
    "the image",
    "the stack",
    "the thread's block",
    "not decoded",
];
const IMAGE: u8 = 11;
const STACK: u8 = 12;
const BLOCK: u8 = 13;
const UNDECODED: u8 = 14;
const HOW: [&str; 4] = ["touches", "reads", "writes", "reads and writes"];

/// Whether a place lies on the mapping (the pool, the fourth and the fifth
/// placeholder of the moved reservation).
fn mapped(place: u8) -> bool {
    (2..=4).contains(&place)
}

/// Where the instruction beginning `code` touches memory, and how; `stack`:
/// the thread's stack.
fn touched(code: &[u8], regs: &[u64; 16], stack: (u64, u64)) -> (u8, u8) {
    use operand::{Access, Operand};
    let place = |at: u64| {
        if stack.0 <= at && at < stack.1 {
            STACK
        } else if crate::callers::in_title(at as usize).is_some() {
            IMAGE
        } else {
            region(at as usize) as u8 + 1
        }
    };
    match operand::operand(code, regs) {
        Operand::None => (0, 0),
        Operand::Image(access) => (IMAGE, access as u8),
        Operand::Thread => (BLOCK, 0),
        Operand::Unknown => (UNDECODED, 0),
        Operand::At(at, access) => (place(at), access as u8),
        Operand::String(read, write) => match (read.map(place), write.map(place)) {
            (Some(read), _) if mapped(read) => (read, Access::Read as u8),
            (_, Some(write)) => (write, Access::Write as u8),
            (Some(read), None) => (read, Access::Read as u8),
            (None, None) => (0, 0),
        },
    }
}

/// What the timeline's summary says of a sample.
pub(crate) struct Label {
    /// Its place in [`KINDS`].
    pub(crate) kind: usize,
    /// The innermost function.
    pub(crate) leaf: String,
    /// The frames above it that are shown.
    pub(crate) site: String,
    /// What the instruction touched (title code).
    pub(crate) touched: String,
    /// Whether that lies on the mapping, and whether a register pointed
    /// into it.
    pub(crate) mapped: bool,
    pub(crate) points: bool,
}

/// Of a sample's time, the part its thread was on a processor.
pub(crate) fn share(what: u64) -> f64 {
    ((what >> 32 & 0x7ff) as f64 / 1000.0).min(1.0)
}

pub(crate) const KINDS: [&str; 6] = [
    "title code",
    "our code",
    "the system, in a wait",
    "the system, another call",
    "code of no module",
    "an exception being dispatched (a fault)",
];

/// Whether an exported function of the system's waits.
fn waits(name: &str) -> bool {
    ["NtWait", "ZwWait", "NtDelayExecution", "NtRemoveIoCompletion", "NtSignalAndWait", "NtYieldExecution", "NtUserMsgWait", "NtUserGetMessage"]
        .iter()
        .any(|w| name.contains(w))
}

/// What the sample with the word `what` and the functions `frames` (the
/// innermost first) is.
pub(crate) fn label(what: u64, frames: &[usize]) -> Label {
    let text: Vec<String> = names(|n| frames.iter().take(1 + SITES).map(|f| n.text(*f)).collect());
    let leaf = text.first().cloned().unwrap_or_default();
    let site: Vec<&str> = text.iter().skip(1).filter(|t| !t.is_empty()).map(String::as_str).collect();
    let (place, how) = ((what >> 4 & 15) as usize, (what >> 8 & 3) as usize);
    let kind = match what & 3 {
        _ if what & DISPATCH != 0 => 5,
        0 => 0,
        1 => 1,
        2 if waits(&leaf) => 2,
        2 => 3,
        _ => 4,
    };
    Label {
        kind,
        leaf,
        site: site.join(" < "),
        touched: match place {
            0 => String::new(),
            _ => format!("{} {}", HOW[how], PLACES[place.min(PLACES.len() - 1)]),
        },
        mapped: mapped(place as u8),
        points: what & POINTS != 0,
    }
}

// ---------------------------------------------------------------------------
// Taking a sample.

/// `GetThreadContext` and the unwind want a 16-byte aligned context.
#[repr(C, align(16))]
struct Aligned(CONTEXT);

/// A frame of a walk: where the function its instruction (the innermost)
/// or its return address lies in begins; the address itself where the
/// module has no unwind data for it.
#[derive(Clone, Copy, Debug)]
struct Frame {
    start: usize,
}

/// What a thread was found at last.
struct Last {
    rip: u64,
    rsp: u64,
    /// In a system module: found again with the same instruction and stack
    /// pointer, the thread is where it was.
    system: bool,
    cell: usize,
    what: u64,
    frames: [usize; 1 + SITES],
}

struct Thread {
    id: u32,
    handle: *mut c_void,
    /// Its block: the stack's base is its second word.
    block: usize,
    name: String,
    /// When it was looked at last (0: never), and its cycles then.
    t: u64,
    cycles: u64,
    last: Option<Last>,
    /// Where its walk leaves the title's image, and the function called
    /// from there (0: not seen yet).
    root: (usize, usize),
    wall: u64,
    ran: u64,
    samples: u64,
    gone: bool,
    /// Whether it is one of the threads asked for (`None`: its function is
    /// not seen yet; it is looked at now and then until it is).
    picked: Option<bool>,
    /// Samples by what the scheduler said of it just before it was stopped
    /// (on a processor, ready for one, waiting, other), and its context
    /// switches since it is sampled.
    states: [u64; 4],
    switches: u64,
    switched: Option<u32>,
}

/// `SYSTEM_THREAD_INFORMATION`, as `NtQueryInformationThread` gives it for
/// one thread (class 40, `ThreadSystemThreadInformation`).
#[repr(C)]
struct Scheduled {
    kernel: i64,
    user: i64,
    made: i64,
    wait_time: u32,
    start: usize,
    client: [usize; 2],
    priority: i32,
    base_priority: i32,
    switches: u32,
    state: u32,
    reason: u32,
}

/// How the scheduler has the thread now (0 on a processor, 1 ready for
/// one, 2 waiting, 3 other: the kernel's states 2 running; 1 ready, 3
/// standby, 7 deferred ready; 5 waiting), and its context switches so far. `None`: the system does not
/// say (the class is not documented; [`scheduler_says`] tries it once).
fn scheduled(handle: *mut c_void) -> Option<(usize, u32)> {
    // SAFETY: a sized out structure of plain numbers.
    let (s, got) = unsafe {
        let mut s: Scheduled = std::mem::zeroed();
        let mut got = 0u32;
        if NtQueryInformationThread(handle, 40, (&raw mut s).cast(), size_of::<Scheduled>() as u32, &mut got) < 0 {
            return None;
        }
        (s, got)
    };
    if got as usize != size_of::<Scheduled>() {
        return None;
    }
    let state = match s.state {
        2 => 0,
        1 | 3 | 7 => 1,
        5 => 2,
        _ => 3,
    };
    Some((state, s.switches))
}

/// Whether [`scheduled`] can be believed here: it answers for the calling
/// thread, and says it runs.
fn scheduler_says() -> bool {
    // SAFETY: this thread's own handle.
    let me = unsafe { windows_sys::Win32::System::Threading::GetCurrentThread() };
    (0..8).filter(|_| matches!(scheduled(me), Some((0, _)))).count() == 8
}

/// What was taken of a thread while it stood.
struct Taken {
    context: Aligned,
    t: u64,
    cycles: u64,
    /// The stack's base, and the bytes copied from the stack pointer on.
    base: usize,
    copied: usize,
    /// Where it was found last, a system call: nothing was copied.
    same: bool,
}

/// Opens the thread `id` for sampling.
fn open(id: u32, name: String) -> Option<Thread> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenThread, THREAD_GET_CONTEXT, THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME};
    /// `ThreadBasicInformation`.
    #[repr(C)]
    struct Basic {
        status: i32,
        block: usize,
        client: [usize; 2],
        affinity: usize,
        priority: i32,
        base_priority: i32,
    }
    // SAFETY: a thread of our own process; a sized out structure.
    unsafe {
        let handle = OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, 0, id);
        if handle.is_null() {
            return None;
        }
        let mut basic: Basic = std::mem::zeroed();
        if NtQueryInformationThread(handle, 0, (&raw mut basic).cast(), size_of::<Basic>() as u32, std::ptr::null_mut()) < 0 || basic.block == 0 {
            CloseHandle(handle);
            return None;
        }
        Some(Thread {
            id,
            handle,
            block: basic.block,
            name,
            t: 0,
            cycles: 0,
            last: None,
            root: (0, 0),
            wall: 0,
            ran: 0,
            samples: 0,
            gone: false,
            picked: Some(true),
            states: [0; 4],
            switches: 0,
            switched: None,
        })
    }
}

/// Stops `thread`, takes its registers, its cycles and (unless it is where
/// it was) its stack into `stack` (room for [`COPY`] bytes), and lets it go
/// on. `None`: it could not be stopped or asked (it has ended).
///
/// # Safety
/// `thread` is open and not the calling thread; `stack` has the room.
unsafe fn take(thread: &Thread, stack: *mut u8) -> Option<Taken> {
    use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT_CONTROL_AMD64, CONTEXT_INTEGER_AMD64, GetThreadContext};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, ResumeThread, SuspendThread};
    // SAFETY: zeroed is a valid context.
    let mut taken = Taken {
        context: Aligned(unsafe { std::mem::zeroed() }),
        t: 0,
        cycles: 0,
        base: 0,
        copied: 0,
        same: false,
    };
    taken.context.0.ContextFlags = CONTEXT_CONTROL_AMD64 | CONTEXT_INTEGER_AMD64;
    // SAFETY: the thread is another one of this process. Until it goes on
    // nothing here allocates or locks: system calls alone (the kernel's
    // read by its own name: the timeline wraps the one our import table
    // names), and its memory is read by the kernel (a stack pointer that
    // points nowhere fails the read, no more).
    unsafe {
        if SuspendThread(thread.handle) == u32::MAX {
            return None;
        }
        let known = GetThreadContext(thread.handle, &mut taken.context.0) != 0;
        QueryThreadCycleTime(thread.handle, &mut taken.cycles);
        taken.t = ticks();
        if known {
            let c = &taken.context.0;
            taken.same = thread.last.as_ref().is_some_and(|l| l.system && l.rip == c.Rip && l.rsp == c.Rsp);
            if !taken.same {
                let process = GetCurrentProcess();
                let (mut base, mut got) = (0usize, 0usize);
                let sp = c.Rsp as usize & !7;
                if NtReadVirtualMemory(process, (thread.block + 8) as *const c_void, (&raw mut base).cast(), 8, &mut got) >= 0
                    && sp < base
                    && base - sp <= 1 << 30
                {
                    got = 0;
                    NtReadVirtualMemory(process, sp as *const c_void, stack.cast(), (base - sp).min(COPY), &mut got);
                    (taken.base, taken.copied) = (base, got.min(COPY) & !7);
                }
            }
        }
        ResumeThread(thread.handle);
        known.then_some(taken)
    }
}

/// The sixteen general registers of a context, in the encoding's order.
fn registers(context: &CONTEXT) -> [u64; 16] {
    // SAFETY: they lie in the context one behind the other, from `Rax`.
    unsafe { (&raw const *context).cast::<u8>().add(std::mem::offset_of!(CONTEXT, Rax)).cast::<[u64; 16]>().read_unaligned() }
}

/// Unwinds what was taken, on the copy of the stack at `stack`: the frames
/// into `out`, the innermost first. Whether the walk came to its end (the
/// thread's first function).
///
/// # Safety
/// `stack` holds the copy `taken` names and [`SLACK`] zeroed bytes behind
/// [`COPY`].
unsafe fn walk(taken: &mut Taken, stack: *const u8, out: &mut Vec<Frame>) -> bool {
    use windows_sys::Win32::System::Diagnostics::Debug::{RtlLookupFunctionEntry, RtlVirtualUnwind, UNW_FLAG_NHANDLER};
    out.clear();
    let copied = taken.copied as u64;
    let c = &mut taken.context.0;
    // Where the copy lay, and where it lies: what points into the first is
    // moved into the second before each step, so that every read of the
    // unwind goes to the copy (the stack itself changes while we look).
    let low = c.Rsp & !7;
    let high = low + copied;
    let copy = stack as u64;
    let moved = |v: u64| if low <= v && v < high { v - low + copy } else { v };
    let inside = |v: u64| copy <= v && v.saturating_add(8) <= copy + copied;
    for depth in 0..DEEP {
        let rip = c.Rip;
        if rip == 0 {
            return true;
        }
        let mut image = 0u64;
        // SAFETY: a lookup in the loaded modules' function tables.
        let entry = unsafe { RtlLookupFunctionEntry(rip, &mut image, std::ptr::null_mut()) };
        let start = match entry.is_null() {
            true => rip,
            // SAFETY: the entry lies in a loaded module.
            false => image + u64::from(unsafe { (*entry).BeginAddress }),
        };
        out.push(Frame { start: start as usize });
        c.Rsp = moved(c.Rsp);
        for register in [&mut c.Rbx, &mut c.Rbp, &mut c.Rsi, &mut c.Rdi, &mut c.R12, &mut c.R13, &mut c.R14, &mut c.R15] {
            *register = moved(*register);
        }
        if !inside(c.Rsp) || c.Rsp % 8 != 0 {
            return false;
        }
        if entry.is_null() {
            // A function without unwind data moves no stack: its caller's
            // address lies at the stack pointer. Believed of the innermost
            // frame alone.
            if depth != 0 {
                return false;
            }
            // SAFETY: inside the copy (checked above).
            c.Rip = unsafe { *(c.Rsp as *const u64) };
            c.Rsp += 8;
            continue;
        }
        // SAFETY: the entry and its unwind data lie in a loaded module.
        let data = unsafe { (*entry).Anonymous.UnwindData };
        if data & 1 != 0 {
            return false;
        }
        // The unwind data's fourth byte names a frame register (low four
        // bits; 0: none) that the unwind reads the stack through.
        // SAFETY: as above.
        let register = unsafe { *((image + u64::from(data) + 3) as *const u8) } & 15;
        if register != 0 && !inside(registers(c)[usize::from(register)] & !7) {
            return false;
        }
        let (mut handler, mut frame) = (std::ptr::null_mut(), 0u64);
        // SAFETY: the context and the entry found for its instruction; what
        // the unwind reads through was checked to lie in the copy (and a
        // frame larger than the copy's rest reads the zeroes behind it).
        unsafe { RtlVirtualUnwind(UNW_FLAG_NHANDLER, image, rip, entry, c, &mut handler, &mut frame, std::ptr::null_mut()) };
    }
    false
}

// ---------------------------------------------------------------------------
// The sampler.

struct Cell {
    key: [u64; 5],
    wall: u64,
    cycles: u64,
    samples: u64,
    /// Of the samples, those that found the thread where it was.
    same: u64,
}

struct Sampler {
    threads: Vec<Thread>,
    /// Threads that are not the title's.
    others: std::collections::HashSet<u32>,
    stack: Vec<u64>,
    /// Bytes of the stack's copy that may hold an older copy's.
    filled: usize,
    frames: Vec<Frame>,
    cells: Vec<Cell>,
    index: HashMap<[u64; 5], usize>,
    /// Instructions of the title's that touched the mapping: by the
    /// instruction, the place and how; ticks, cycles, samples.
    touching: HashMap<(usize, u8, u8), [u64; 3]>,
    /// A time longer than this between two samples of a thread is not
    /// counted (ticks).
    most: u64,
    /// The functions whose threads are sampled (image offsets; empty: all).
    only: &'static [usize],
    /// Whether the scheduler is asked about a thread before it is stopped.
    states: bool,
}

impl Sampler {
    /// Finds the title's threads: those that started in its image, and its
    /// main one by its name.
    fn list(&mut self) {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE, LocalFree};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        };
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcessId, GetCurrentThreadId, GetExitCodeThread, GetThreadDescription, OpenThread, THREAD_QUERY_INFORMATION,
        };
        /// `ThreadQuerySetWin32StartAddress`.
        const START: i32 = 9;
        /// `STILL_ACTIVE`.
        const ACTIVE: u32 = 259;
        // SAFETY: handles of our own, closed here or kept; a snapshot walked
        // with a sized entry; the name is the system's, freed as asked.
        unsafe {
            for thread in self.threads.iter_mut().filter(|t| !t.gone) {
                let mut code = 0u32;
                if GetExitCodeThread(thread.handle, &mut code) == 0 || code != ACTIVE {
                    thread.gone = true;
                    CloseHandle(thread.handle);
                }
            }
            let (own, me) = (GetCurrentProcessId(), GetCurrentThreadId());
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return;
            }
            let mut entry = THREADENTRY32 {
                dwSize: size_of::<THREADENTRY32>() as u32,
                ..Default::default()
            };
            let mut more = Thread32First(snapshot, &mut entry) != 0;
            while more {
                let (id, process) = (entry.th32ThreadID, entry.th32OwnerProcessID);
                more = Thread32Next(snapshot, &mut entry) != 0;
                if process != own || id == me || self.others.contains(&id) || self.threads.iter().any(|t| t.id == id && !t.gone) {
                    continue;
                }
                let asking = OpenThread(THREAD_QUERY_INFORMATION, 0, id);
                if asking.is_null() {
                    continue;
                }
                let (mut start, mut name) = (0usize, std::ptr::null_mut());
                NtQueryInformationThread(asking, START, (&raw mut start).cast(), 8, std::ptr::null_mut());
                let mut text = String::new();
                if GetThreadDescription(asking, &mut name) >= 0 && !name.is_null() {
                    let len = (0..).take_while(|&i| *name.add(i) != 0).count();
                    text = String::from_utf16_lossy(std::slice::from_raw_parts(name, len));
                    LocalFree(name.cast());
                }
                CloseHandle(asking);
                let titles = crate::callers::in_title(start).is_some() || text == "title-main";
                let name = if text.is_empty() { crate::callers::name(start) } else { text };
                match titles.then(|| open(id, name)).flatten() {
                    Some(mut thread) => {
                        if !self.only.is_empty() {
                            thread.picked = None;
                        }
                        self.threads.push(thread);
                    }
                    None => {
                        self.others.insert(id);
                    }
                }
            }
            CloseHandle(snapshot);
        }
        THREADS.store(self.threads.iter().filter(|t| !t.gone).count(), Relaxed);
    }

    /// Looks at the thread at `i`.
    fn one(&mut self, i: usize) {
        let Sampler {
            threads,
            stack,
            filled,
            frames,
            cells,
            index,
            touching,
            most,
            only,
            states,
            others,
            ..
        } = self;
        let thread = &mut threads[i];
        if thread.gone {
            return;
        }
        // The scheduler's word first: stopping the thread changes it.
        let said = if *states { scheduled(thread.handle) } else { None };
        let copy = stack.as_mut_ptr().cast::<u8>();
        // SAFETY: an open thread that is not this one; the copy has the room.
        let Some(mut taken) = (unsafe { take(thread, copy) }) else {
            return;
        };
        let (since, ran) = match thread.t {
            0 => (0, 0),
            before => (taken.t.saturating_sub(before), taken.cycles.saturating_sub(thread.cycles)),
        };
        (thread.t, thread.cycles) = (taken.t, taken.cycles);
        if !taken.same {
            // What an older, longer copy left behind this one is no stack.
            if taken.copied < *filled {
                // SAFETY: inside the copy's room.
                unsafe { std::ptr::write_bytes(copy.add(taken.copied), 0, *filled - taken.copied) };
            }
            *filled = taken.copied;
            let c = &taken.context.0;
            let (rip, rsp, base) = (c.Rip, c.Rsp, taken.base as u64);
            let regs = registers(c);
            // SAFETY: the copy just taken, zeroes behind it.
            let whole = unsafe { walk(&mut taken, copy, frames) };
            let (key, leaf, dispatch, root) = names(|n| {
                let (key, leaf, dispatch) = n.key(frames);
                let root = (whole && thread.root.0 == 0).then(|| n.root(frames)).flatten();
                (key, leaf, dispatch, root)
            });
            if let Some(root) = root {
                thread.root = root;
                if thread.picked.is_none() {
                    let picked = crate::callers::in_title(root.1).is_some_and(|f| only.contains(&f));
                    thread.picked = Some(picked);
                    if !picked {
                        // Not one of those asked for: let go for good.
                        thread.gone = true;
                        others.insert(thread.id);
                        // SAFETY: the handle opened for it, used no more.
                        unsafe { windows_sys::Win32::Foundation::CloseHandle(thread.handle) };
                        THREADS.fetch_sub(1, Relaxed);
                        return;
                    }
                }
            }
            let mut what = u64::from(leaf.class);
            if leaf.class == 0 {
                if let Some((image, size)) = crate::callers::title()
                    && (rip as usize).wrapping_sub(image) + 16 <= size
                {
                    // SAFETY: sixteen bytes of the title's image, which
                    // stays loaded.
                    let code = unsafe { std::slice::from_raw_parts(rip as *const u8, 16) };
                    let (place, how) = touched(code, &regs, (rsp.saturating_sub(0x1_0000), base.max(rsp)));
                    what |= u64::from(place) << 4 | u64::from(how) << 8;
                }
                let points = regs.iter().enumerate().any(|(r, v)| r != 4 && matches!(region(*v as usize), 1..=3));
                if points {
                    what |= POINTS;
                }
            }
            if dispatch {
                what |= DISPATCH;
            }
            let mut key = key;
            key[4] = what;
            let cell = *index.entry(key).or_insert_with(|| {
                cells.push(Cell {
                    key,
                    wall: 0,
                    cycles: 0,
                    samples: 0,
                    same: 0,
                });
                cells.len() - 1
            });
            thread.last = Some(Last {
                rip,
                rsp,
                system: leaf.class == 2,
                cell,
                what,
                frames: [key[0] as usize, key[1] as usize, key[2] as usize, key[3] as usize],
            });
        }
        if let Some((state, switches)) = said {
            thread.states[state] += 1;
            thread.switches += u64::from(thread.switched.map_or(0, |before| switches.wrapping_sub(before)));
            thread.switched = Some(switches);
        }
        let Some(last) = &thread.last else {
            return;
        };
        if since == 0 {
            return;
        }
        if since > *most {
            LOST.fetch_add(since, Relaxed);
            LOST_ALL.fetch_add(since, Relaxed);
            return;
        }
        let cell = &mut cells[last.cell];
        (cell.wall, cell.cycles, cell.samples, cell.same) = (cell.wall + since, cell.cycles + ran, cell.samples + 1, cell.same + u64::from(taken.same));
        (thread.wall, thread.ran, thread.samples) = (thread.wall + since, thread.ran + ran, thread.samples + 1);
        let class = (last.what & 3) as usize;
        WALL[class].fetch_add(since, Relaxed);
        CYCLES[class].fetch_add(ran, Relaxed);
        SAMPLES.fetch_add(1, Relaxed);
        let place = (last.what >> 4 & 15) as u8;
        if class == 0 && mapped(place) {
            let sum = touching.entry((last.rip as usize, place, (last.what >> 8 & 3) as u8)).or_default();
            *sum = [sum[0] + since, sum[1] + ran, sum[2] + 1];
        }
        if crate::timeline::on() {
            let share = ((ran as f64 / cycles_a_tick() / since as f64) * 1000.0).clamp(0.0, 1000.0) as u64;
            crate::timeline::sampled(thread.id, (taken.t - since, taken.t), last.rip, last.what | share << 32, &last.frames);
        }
    }

    /// The whole table since the start, behind what the file holds.
    fn write(&self, file: &std::path::Path, n: u64, began: u64, clock: (u64, u64), round_trip: u64, phase: u32) {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread, GetProcessTimes};
        let now = ticks();
        // SAFETY: plain queries of our own process and thread.
        let (process, own) = unsafe {
            let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
            let [made, ended, kernel, user] = &mut times;
            GetProcessTimes(GetCurrentProcess(), made, ended, kernel, user);
            let both = |t: &FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
            let mut own = 0u64;
            QueryThreadCycleTime(GetCurrentThread(), &mut own);
            (both(&times[2]) + both(&times[3]), own)
        };
        let rate = (crate::chainsample::clock() - clock.0) as f64 / (now - clock.1).max(1) as f64;
        CYCLES_A_TICK.store(rate.to_bits(), Relaxed);
        let mut text = String::new();
        // S: the table's number, seconds since the sampler began, frames
        // presented, the counter and its ticks a second, cycles a tick, the
        // process's processor time (100 ns), ticks not counted, the
        // sampler's own cycles, a fault's round trip (ns), faults without a
        // cell, and the switches of `VICTORY_AB` that were on since the
        // table before this one (a bit each; `-`: none change).
        let _ = writeln!(
            text,
            "S\t{n}\t{:.3}\t{}\t{now}\t{}\t{rate:.6}\t{process}\t{}\t{own}\t{round_trip}\t{}\t{}",
            (now - began) as f64 / frequency() as f64,
            FRAMES.load(Relaxed),
            frequency(),
            LOST_ALL.load(Relaxed),
            FAULT_OVER.load(Relaxed),
            if phase == u32::MAX { "-".to_string() } else { phase.to_string() },
        );
        names(|names| {
            // T: a thread: ticks, cycles, samples, its name, where it
            // leaves the title's image, its function.
            for t in &self.threads {
                let _ = writeln!(
                    text,
                    "T\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    t.id,
                    t.wall,
                    t.ran,
                    t.samples,
                    t.name,
                    names.text(t.root.0),
                    names.text(t.root.1),
                    u8::from(t.gone)
                );
            }
            // R: a thread by the scheduler's word just before each sample
            // (on a processor, ready for one, waiting, other: samples), and
            // its context switches while sampled.
            for t in self.threads.iter().filter(|t| t.states.iter().any(|s| *s != 0)) {
                let _ = writeln!(text, "R\t{}\t{}\t{}\t{}\t{}\t{}", t.id, t.states[0], t.states[1], t.states[2], t.states[3], t.switches);
            }
            // K: a kind of sample: where (0 title, 1 ours, 2 system, 3 no
            // module), what the instruction touched and how, a register in
            // the mapping, an exception being dispatched; ticks, cycles,
            // samples, of them found where it was; the innermost function
            // and the frames above.
            for c in &self.cells {
                let what = c.key[4];
                let _ = writeln!(
                    text,
                    "K\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    what & 3,
                    PLACES[(what >> 4 & 15) as usize % PLACES.len()],
                    HOW[(what >> 8 & 3) as usize],
                    u8::from(what & POINTS != 0),
                    u8::from(what & DISPATCH != 0),
                    c.wall,
                    c.cycles,
                    c.samples,
                    c.same,
                    names.text(c.key[0] as usize),
                    names.text(c.key[1] as usize),
                    names.text(c.key[2] as usize),
                    names.text(c.key[3] as usize),
                );
            }
            // B: an instruction of the title's that touched the mapping.
            for ((at, place, how), sum) in &self.touching {
                let _ = writeln!(
                    text,
                    "B\t{}\t{}\t{}\t{}\t{}\t{}",
                    names.text(*at),
                    PLACES[usize::from(*place) % PLACES.len()],
                    HOW[usize::from(*how) & 3],
                    sum[0],
                    sum[1],
                    sum[2]
                );
            }
            // F: guard faults of an instruction in a region: how many, the
            // ticks in the handler.
            for cell in &FAULT {
                let key = cell.key.load(Relaxed);
                if key != 0 {
                    let (ip, region) = (((key - 1) >> 4) as usize, ((key - 1) & 15) as usize);
                    let name = match crate::callers::in_title(ip) {
                        Some(offset) => format!("title+{offset:#x}"),
                        None => {
                            let known = names.known(ip);
                            match known.class {
                                1 | 2 => names.text(known.norm),
                                _ => format!("{ip:#x}"),
                            }
                        }
                    };
                    let _ = writeln!(text, "F\t{name}\t{}\t{}\t{}", PLACES[(region + 1) % PLACES.len()], cell.count.load(Relaxed), cell.ticks.load(Relaxed));
                }
            }
        });
        text.push_str("E\n");
        let written = std::fs::OpenOptions::new().create(true).append(true).open(file).and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()));
        if written.is_err() {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(file = %file.display(), "chain sample: the table could not be written");
            }
        }
    }
}

/// Ticks not counted since the start (the log's line empties [`LOST`]).
static LOST_ALL: AtomicU64 = AtomicU64::new(0);

/// The sampler's thread.
fn run(asked: &'static Asked) {
    use windows_sys::Win32::System::Threading::{
        CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, GetCurrentThread, SetThreadPriority, SetWaitableTimer,
        THREAD_PRIORITY_HIGHEST, TIMER_ALL_ACCESS,
    };
    let hz = frequency();
    let period = hz / u64::from(asked.hz);
    // SAFETY: this thread; a timer of our own.
    let timer = unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        CreateWaitableTimerExW(std::ptr::null(), std::ptr::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS)
    };
    // Nothing is stopped, measured or listed before the time asked for.
    if asked.after > 0.0 {
        std::thread::sleep(std::time::Duration::from_secs_f64(asked.after));
    }
    let clock = (clock(), ticks());
    let round_trip = fault_round_trip();
    let states = scheduler_says();
    // The processor's clock against the counter's: a first value now, a
    // better one with every table.
    std::thread::sleep(std::time::Duration::from_millis(50));
    let rate = (crate::chainsample::clock() - clock.0) as f64 / (ticks() - clock.1).max(1) as f64;
    CYCLES_A_TICK.store(rate.to_bits(), Relaxed);
    tracing::info!(
        hz = asked.hz,
        fault_round_trip_ns = round_trip,
        cycles_a_second = rate * hz as f64,
        scheduler_states = states,
        "chain sample: begins; a write fault nothing is done about takes that long from the instruction to the one behind it; \
         whether the scheduler says of each thread what it has it at (on a processor, ready, waiting)"
    );
    let mut sampler = Sampler {
        threads: Vec::new(),
        others: std::collections::HashSet::new(),
        stack: vec![0u64; (COPY + SLACK) / 8],
        filled: 0,
        frames: Vec::with_capacity(DEEP),
        cells: Vec::new(),
        index: HashMap::new(),
        touching: HashMap::new(),
        most: (period * 20).max(hz / 50),
        only: &asked.threads,
        states,
    };
    let began = ticks();
    let (mut list_at, mut write_at, mut written) = (0u64, began + EVERY * hz, 0u64);
    // The phase of `VICTORY_AB` under way: a table is written when it ends,
    // so that what lies between two tables lies in one phase.
    let mut phase = crate::ab::now();
    for round in 0u64.. {
        let t0 = ticks();
        if t0 >= list_at {
            sampler.list();
            list_at = t0 + 2 * hz;
        }
        for i in 0..sampler.threads.len() {
            // (A thread whose function is not seen yet: every sixteenth
            // time, so that the others are looked at as often as asked.)
            if sampler.threads[i].picked == Some(true) || round % 16 == 0 {
                sampler.one(i);
            }
        }
        let t1 = ticks();
        WORKED.fetch_add(t1 - t0, Relaxed);
        let now = crate::ab::now();
        if t1 >= write_at || now.1 != phase.1 {
            if let Some(file) = &asked.file {
                sampler.write(file, written, began, clock, round_trip, phase.0);
            }
            written += 1;
            write_at = ticks() + EVERY * hz;
            phase = now;
        }
        let left = (t0 + period).saturating_sub(ticks());
        if left == 0 {
            continue;
        }
        if timer.is_null() {
            std::thread::sleep(std::time::Duration::from_nanos(left * 1_000_000_000 / hz));
            continue;
        }
        let due = -((left.saturating_mul(10_000_000) / hz).max(1) as i64);
        // SAFETY: the timer made above; a wait of this thread's own (asked
        // of the system directly: the timeline wraps the functions our
        // import table names, and this wait is nobody's business).
        unsafe {
            SetWaitableTimer(timer, &due, 0, None, std::ptr::null(), 0);
            NtWaitForSingleObject(timer, 0, std::ptr::null());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU32;

    #[test]
    fn the_functions_asked_for_are_read_as_offsets() {
        assert_eq!(offsets("0x43c4140+2481e90, 0X10"), [0x43c4140, 0x2481e90, 0x10]);
        assert!(offsets("").is_empty());
        assert!(offsets("workers").is_empty());
    }

    /// The scheduler's word on a thread: the calling thread runs; a thread
    /// that sleeps is found waiting, and its context switches go up.
    #[test]
    fn the_scheduler_says_what_a_thread_is_at() {
        assert_eq!(size_of::<Scheduled>(), 0x50);
        assert!(scheduler_says(), "the class is answered here, and this thread runs");
        let (stop, id) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)));
        let sleeper = {
            let (stop, id) = (stop.clone(), id.clone());
            std::thread::spawn(move || {
                // SAFETY: a plain query.
                id.store(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }, Relaxed);
                while !stop.load(Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            })
        };
        while id.load(Relaxed) == 0 {
            std::thread::yield_now();
        }
        let thread = open(id.load(Relaxed), "sleeper".into()).expect("a thread of our own");
        assert_eq!(thread.picked, Some(true));
        let before = scheduled(thread.handle).expect("answered").1;
        let found: Vec<usize> = (0..200)
            .filter_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(1));
                scheduled(thread.handle).map(|s| s.0)
            })
            .collect();
        assert_eq!(found.len(), 200);
        assert!(found.iter().filter(|s| **s == 2).count() > 150, "mostly waiting: {found:?}");
        assert!(scheduled(thread.handle).expect("answered").1 > before, "it woke in between");
        stop.store(true, Relaxed);
        sleeper.join().unwrap();
    }

    #[inline(never)]
    fn spins(stop: &AtomicBool, id: &AtomicU32) -> u64 {
        // SAFETY: a plain query.
        id.store(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }, Relaxed);
        let mut n = 0u64;
        while !stop.load(Relaxed) {
            n = std::hint::black_box(n + 1);
        }
        n
    }

    #[inline(never)]
    fn sleeps(stop: &AtomicBool, id: &AtomicU32) {
        // SAFETY: a plain query.
        id.store(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }, Relaxed);
        while !stop.load(Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        std::hint::black_box(());
    }

    /// Where the function `at` lies in begins, by the module's own table.
    fn begins(at: usize) -> usize {
        let mut image = 0u64;
        // SAFETY: a lookup in the loaded modules' function tables.
        unsafe {
            let entry = windows_sys::Win32::System::Diagnostics::Debug::RtlLookupFunctionEntry(at as u64, &mut image, std::ptr::null_mut());
            assert!(!entry.is_null());
            image as usize + (*entry).BeginAddress as usize
        }
    }

    fn started(run: impl FnOnce(&AtomicBool, &AtomicU32) + Send + 'static) -> (Arc<AtomicBool>, Thread, std::thread::JoinHandle<()>) {
        let (stop, id) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)));
        let (stop_there, id_there) = (stop.clone(), id.clone());
        let handle = std::thread::spawn(move || run(&stop_there, &id_there));
        while id.load(Relaxed) == 0 {
            std::thread::yield_now();
        }
        let thread = open(id.load(Relaxed), "a test's".into()).expect("a thread of our own");
        (stop, thread, handle)
    }

    #[test]
    fn a_running_thread_is_found_in_its_function_and_walked_to_its_start() {
        let (stop, thread, handle) = started(|stop, id| {
            spins(stop, id);
        });
        let mut stack = vec![0u64; (COPY + SLACK) / 8];
        let mut frames = Vec::new();
        let mut found = false;
        for _ in 0..200 {
            // SAFETY: an open thread that is not this one; room for the copy.
            let mut taken = unsafe { take(&thread, stack.as_mut_ptr().cast()) }.expect("a live thread");
            assert!(!taken.same && taken.copied != 0 && taken.cycles != 0);
            // SAFETY: the copy just taken.
            let whole = unsafe { walk(&mut taken, stack.as_ptr().cast(), &mut frames) };
            stack.fill(0);
            // (A sample may find it between the store of its number and the loop.)
            if whole && frames.first().is_some_and(|f| f.start == begins(spins as *const () as usize)) {
                assert!(frames.len() >= 3, "{frames:x?}");
                let (key, leaf, dispatch) = names(|n| n.key(&frames));
                assert_eq!((leaf.class, dispatch), (1, false));
                assert_eq!(key[0] as usize, frames[0].start);
                // (With the program's symbols beside it, by its name.)
                let text = names(|n| n.text(leaf.norm));
                assert!(text.contains("spins") || !text.contains("::"), "{text}");
                found = true;
                break;
            }
        }
        stop.store(true, Relaxed);
        handle.join().expect("the thread ends");
        assert!(found, "never found in its loop: {frames:x?}");
    }

    #[test]
    fn a_waiting_thread_is_found_in_the_systems_wait_and_then_where_it_was() {
        let (stop, mut thread, handle) = started(|stop, id| {
            sleeps(stop, id);
            std::hint::black_box(());
        });
        let mut stack = vec![0u64; (COPY + SLACK) / 8];
        let mut frames = Vec::new();
        let mut seen = false;
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            // SAFETY: as in the test above.
            let mut taken = unsafe { take(&thread, stack.as_mut_ptr().cast()) }.expect("a live thread");
            let (rip, rsp) = (taken.context.0.Rip, taken.context.0.Rsp);
            // SAFETY: the copy just taken.
            unsafe { walk(&mut taken, stack.as_ptr().cast(), &mut frames) };
            stack.fill(0);
            let (key, leaf, _) = names(|n| n.key(&frames));
            if leaf.class != 2 {
                continue;
            }
            let said = label(2, &[key[0] as usize, key[1] as usize, key[2] as usize, key[3] as usize]);
            assert_eq!(said.kind, 2, "{} | {}", said.leaf, said.site);
            assert!(said.leaf.starts_with("ntdll!Nt"), "{}", said.leaf);
            // The frames above the wait that are shown are the test's own.
            assert!(!said.site.is_empty() && !said.site.contains("ntdll"), "{}", said.site);
            thread.last = Some(Last {
                rip,
                rsp,
                system: true,
                cell: 0,
                what: 2,
                frames: [0; 1 + SITES],
            });
            // SAFETY: as above.
            let again = unsafe { take(&thread, stack.as_mut_ptr().cast()) }.expect("a live thread");
            // (Unless it woke in between.)
            if again.same {
                assert_eq!(again.copied, 0);
                seen = true;
                break;
            }
            thread.last = None;
        }
        stop.store(true, Relaxed);
        handle.join().expect("the thread ends");
        assert!(seen);
    }

    #[test]
    fn a_fault_nothing_is_done_about_has_a_price() {
        let ns = fault_round_trip();
        assert!(ns > 100 && ns < 1_000_000, "{ns} ns");
    }

    #[test]
    fn what_an_instruction_touches_is_placed() {
        let mut regs = [0u64; 16];
        regs[4] = 0x7000_1000;
        // mov rax, [rsp+0x20]: the stack.
        assert_eq!(touched(&[0x48, 0x8b, 0x44, 0x24, 0x20], &regs, (0x7000_0000, 0x7001_0000)), (STACK, 1));
        // mov rax, gs:[0x58]; an instruction not decoded; one without memory.
        assert_eq!(touched(&[0x65, 0x48, 0x8b, 0x04, 0x25, 0x58, 0, 0, 0], &regs, (0, 0)), (BLOCK, 0));
        assert_eq!(touched(&[0x62, 0, 0, 0, 0, 0], &regs, (0, 0)), (UNDECODED, 0));
        assert_eq!(touched(&[0x48, 0x89, 0xc8], &regs, (0, 0)), (0, 0));
        assert!(mapped(2) && mapped(4) && !mapped(1) && !mapped(5));
    }

    /// The places follow the sampler's own ten regions, one behind (place 0
    /// is "nothing"), and a region fits the four bits a fault cell's key and
    /// a sample's word give it.
    #[test]
    fn the_places_are_the_samplers_regions() {
        assert_eq!(usize::from(IMAGE), REGIONS + 1);
        assert!(REGIONS <= 16 && PLACES.len() <= 16);
        let name = |at: usize, tiled: u8| PLACES[region_outside(at, tiled) + 1];
        assert_eq!(name(0x2000_0000, 0), "below-4g");
        assert_eq!(name(0x9_1234_0000, 1), "tiled-cpu");
        assert_eq!(name(0x2000_0000, 2), "tiled-card");
        assert_eq!(name(0x9_1234_0000, 0), "heaps-9");
        assert_eq!(name(0xa_0000_1000, 0), "pool-a");
        assert_eq!(name(0x169_ce54_0000, 0), "other");
        assert_eq!(&PLACES[1..5], ["res-low", "res-pool", "res-p4", "res-p5"], "the reservation's parts, 0 to 3");
        for at in [0usize, 0x2000_0000, 0x9_0000_0000, 0xa_0000_0000, 0x169_ce54_0000] {
            for tiled in 0..3 {
                assert!(region_outside(at, tiled) < REGIONS);
            }
        }
    }

    #[test]
    fn a_word_says_what_a_sample_is() {
        assert_eq!(label(0, &[]).kind, 0);
        assert_eq!(label(1, &[]).kind, 1);
        assert_eq!(label(3, &[]).kind, 4);
        assert_eq!(label(DISPATCH | 1, &[]).kind, 5);
        // Title code that reads the pool's part of the mapping, a register
        // pointing into it, half of the time on a processor.
        let said = label(2 << 4 | 1 << 8 | POINTS | 500 << 32, &[]);
        assert_eq!((said.kind, said.touched.as_str(), said.mapped, said.points), (0, "reads res-pool", true, true));
        assert_eq!(share(2 << 4 | 500 << 32 | 1 << 63), 0.5);
        assert!(waits("ntdll!NtWaitForSingleObject") && waits("ntdll!NtDelayExecution") && !waits("ntdll!NtProtectVirtualMemory"));
    }
}
