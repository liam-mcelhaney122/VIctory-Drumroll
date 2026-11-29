//! The streaming lag line (`VICTORY_STREAM_LAG=1`; unset or `0`: off, and
//! nothing below runs but one cached check per call). Once a second, at
//! info level, what the title's DirectStorage requests met in that second:
//!
//! - requests finished, their bytes (destination and source), failures;
//! - time from the title's submit to completion, from submit to a worker's
//!   start, and from start to done (median, 95th percentile, worst);
//! - requests outstanding (submitted, not done) at each of the title's
//!   submits (median, worst) and at the line;
//! - from a status entry written to the title's first look at it;
//! - the workers' time by step (read, inflate, BCPack, the rest) and by
//!   worker, with the share of it they were on a processor;
//! - the title's mapping calls (`xmem::map_costs`, when the streaming log is
//!   off: that log takes them otherwise);
//! - read-ahead ([`super::ahead`]) when on: queued, dropped, done, and its
//!   reads' times;
//! - file reads issued by the workers (merged reads, [`super::merge`]:
//!   joined and single), their bytes against the bytes the requests asked
//!   for, failed joined reads; the submits made with merging on and the
//!   joins they planned; submit to done of the requests served from a joined
//!   read and of the others;
//! - the machine: this process's file reads and writes, the drive's (all
//!   physical disks) reads and writes with their average times and queue,
//!   hard faults in and pages written out by the system, processor time of
//!   other processes (logical processors busy outside this one).
//!
//! `VICTORY_STREAM_LAG=2` adds a second line naming the three processes that
//! read and the three that wrote the most bytes in that second (a look at
//! every process the user may open, about 300, once a second).
//!
//! Counts and times only: nothing of the title's data is read.

use std::sync::atomic::{AtomicI64, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// 0 off, 1 the line, 2 with the process census.
pub(crate) fn level() -> u8 {
    static LEVEL: OnceLock<u8> = OnceLock::new();
    *LEVEL.get_or_init(|| {
        let level = parse_level(std::env::var("VICTORY_STREAM_LAG").ok().as_deref());
        if level > 0 {
            start();
        }
        level
    })
}

pub(crate) fn on() -> bool {
    level() > 0
}

fn parse_level(text: Option<&str>) -> u8 {
    match text.map(str::trim) {
        Some("1") => 1,
        Some("2") => 2,
        _ => 0,
    }
}

/// A histogram of whole numbers (microseconds, or counts): exact below 8,
/// then four buckets per power of two (the quantiles it gives are the
/// buckets' upper ends, at most a quarter above the value, and never above
/// the worst seen).
#[derive(Clone)]
pub(crate) struct Hist {
    counts: Vec<u64>,
    n: u64,
    max: u64,
}

const BUCKETS: usize = 4 * 63 + 4;

impl Default for Hist {
    fn default() -> Self {
        Hist { counts: vec![0; BUCKETS], n: 0, max: 0 }
    }
}

fn bucket(v: u64) -> usize {
    if v < 8 {
        return v as usize;
    }
    let e = 63 - v.leading_zeros() as usize;
    (e - 1) * 4 + ((v >> (e - 2)) & 3) as usize
}

fn upper(i: usize) -> u64 {
    if i < 8 {
        return i as u64;
    }
    let (e, sub) = (i / 4 + 1, (i % 4) as u64);
    let lower = (4 + sub) << (e - 2);
    lower + (1u64 << (e - 2)) - 1
}

impl Hist {
    pub(crate) fn add(&mut self, v: u64) {
        self.counts[bucket(v)] += 1;
        self.n += 1;
        self.max = self.max.max(v);
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> u64 {
        self.n
    }

    /// The value at quantile `q` (0 to 1): the upper end of its bucket, at
    /// most the worst seen; 0 when empty.
    pub(crate) fn quantile(&self, q: f64) -> u64 {
        if self.n == 0 {
            return 0;
        }
        let rank = ((q * self.n as f64).ceil() as u64).clamp(1, self.n);
        let mut seen = 0;
        for (i, &c) in self.counts.iter().enumerate() {
            seen += c;
            if seen >= rank {
                return upper(i).min(self.max);
            }
        }
        self.max
    }

    #[cfg(test)]
    pub(crate) fn max(&self) -> u64 {
        self.max
    }

    /// `p50/p95/max`, microseconds shown as milliseconds.
    fn ms3(&self) -> String {
        if self.n == 0 {
            return "-".into();
        }
        format!("{:.1}/{:.1}/{:.1}", self.quantile(0.5) as f64 / 1e3, self.quantile(0.95) as f64 / 1e3, self.max as f64 / 1e3)
    }

    fn count2(&self) -> String {
        if self.n == 0 {
            return "-".into();
        }
        format!("{}/{}", self.quantile(0.5), self.max)
    }
}

/// Workers counted apart (more share the last).
const WORKERS: usize = 16;

/// One second's counts.
#[derive(Default)]
struct Second {
    done: u64,
    failed: u64,
    bytes_out: u64,
    bytes_in: u64,
    latency: Hist,
    wait: Hist,
    run: Hist,
    seen: Hist,
    depth: Hist,
    submits: u64,
    submitted: u64,
    /// Nanoseconds: read, inflate, BCPack, all of the requests' wall time.
    steps: [u64; 4],
    /// Per worker: wall nanoseconds, cycles.
    workers: Vec<(u64, u64)>,
    ahead_queued: u64,
    ahead_dropped: u64,
    ahead_done: u64,
    ahead_bytes: u64,
    ahead_read: Hist,
    /// File read commands the workers issued: joined, single; their bytes;
    /// joined reads that failed (their requests read alone).
    reads_joined: u64,
    reads_single: u64,
    bytes_joined: u64,
    bytes_single: u64,
    joined_failed: u64,
    read_joined: Hist,
    read_single: Hist,
    /// Submits with merging on, of all; joins planned, requests in them.
    submits_merging: u64,
    joins: u64,
    joined: u64,
    /// Submit to done of requests served from a joined read, and the rest.
    latency_joined: Hist,
    latency_alone: Hist,
}

static SECOND: Mutex<Option<Second>> = Mutex::new(None);
/// Requests submitted and not finished.
static OUTSTANDING: AtomicI64 = AtomicI64::new(0);
/// The counter rate of `QueryThreadCycleTime` measured at start (cycles a
/// nanosecond), for the share of the wall a worker ran.
static CYCLES_PER_NS: AtomicU64 = AtomicU64::new(0);

fn with(f: impl FnOnce(&mut Second)) {
    let mut s = SECOND.lock().unwrap_or_else(|e| e.into_inner());
    f(s.get_or_insert_with(Second::default));
}

fn us(d: std::time::Duration) -> u64 {
    d.as_micros().min(u128::from(u64::MAX)) as u64
}

/// The title submitted `n` requests at once.
pub(crate) fn submitted(n: u64) {
    if n == 0 {
        return;
    }
    let before = OUTSTANDING.fetch_add(n as i64, Relaxed).max(0) as u64;
    with(|s| {
        s.submits += 1;
        s.submitted += n;
        s.depth.add(before + n);
    });
}

/// A worker started a request submitted at `submitted` (None: unknown).
pub(crate) fn started(submitted: Option<Instant>, at: Instant) {
    if let Some(t) = submitted {
        let wait = us(at.saturating_duration_since(t));
        with(|s| s.wait.add(wait));
    }
}

/// What a worker did for one request.
pub(crate) struct Finished {
    pub submitted: Option<Instant>,
    pub started: Instant,
    pub failed: bool,
    pub bytes_out: u64,
    pub bytes_in: u64,
    pub worker: usize,
    pub wall_ns: u64,
    pub cycles: u64,
    /// Read, inflate, BCPack nanoseconds.
    pub steps: [u64; 3],
    /// Its source came from a joined read.
    pub joined: bool,
    /// It belongs to a planned join (served from its read or not).
    pub in_join: bool,
}

/// Totals since the last [`take_totals`] (for the replay test): submit to
/// done of joined and single requests, file reads and those under 50 us.
#[derive(Default)]
pub(crate) struct Totals {
    pub joined: Hist,
    pub alone: Hist,
    pub reads: u64,
    pub fast_reads: u64,
    pub read_bytes: u64,
    pub failed: u64,
    pub all: Hist,
}

static TOTALS: Mutex<Option<Totals>> = Mutex::new(None);

fn totals(f: impl FnOnce(&mut Totals)) {
    let mut t = TOTALS.lock().unwrap_or_else(|e| e.into_inner());
    f(t.get_or_insert_with(Totals::default));
}

pub(crate) fn take_totals() -> Totals {
    TOTALS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default()
}

pub(crate) fn finished(f: Finished) {
    OUTSTANDING.fetch_sub(1, Relaxed);
    if let Some(t) = f.submitted {
        let latency = us(Instant::now().saturating_duration_since(t));
        totals(|s| {
            if f.in_join {
                s.joined.add(latency);
            } else {
                s.alone.add(latency);
            }
            s.failed += u64::from(f.failed);
            s.all.add(latency);
        });
    }
    let now = Instant::now();
    with(|s| {
        s.done += 1;
        s.failed += u64::from(f.failed);
        s.bytes_out += f.bytes_out;
        s.bytes_in += f.bytes_in;
        if let Some(t) = f.submitted {
            let latency = us(now.saturating_duration_since(t));
            s.latency.add(latency);
            if f.joined {
                s.latency_joined.add(latency);
            } else {
                s.latency_alone.add(latency);
            }
        }
        s.run.add(us(now.saturating_duration_since(f.started)));
        for k in 0..3 {
            s.steps[k] += f.steps[k];
        }
        s.steps[3] += f.wall_ns;
        let w = f.worker.min(WORKERS - 1);
        if s.workers.len() <= w {
            s.workers.resize(w + 1, (0, 0));
        }
        s.workers[w].0 += f.wall_ns;
        s.workers[w].1 += f.cycles;
    });
}

/// A worker's file read command of `bytes`: a joined read or a single one.
pub(crate) fn file_read(bytes: u64, joined: bool, took: std::time::Duration, ok: bool) {
    totals(|s| {
        s.reads += 1;
        s.read_bytes += bytes;
        s.fast_reads += u64::from(took < std::time::Duration::from_micros(50));
    });
    with(|s| {
        if joined {
            s.reads_joined += 1;
            s.bytes_joined += bytes;
            s.joined_failed += u64::from(!ok);
            s.read_joined.add(us(took));
        } else {
            s.reads_single += 1;
            s.bytes_single += bytes;
            s.read_single.add(us(took));
        }
    });
}

/// A submit: whether merging was on, the joins it planned and the requests
/// in them.
pub(crate) fn merging(on: bool, reads: u64, joins: u64, joined: u64) {
    if reads == 0 {
        return; // as `submitted`: a submit of no requests is not counted
    }
    with(|s| {
        s.submits_merging += u64::from(on);
        s.joins += joins;
        s.joined += joined;
    });
}

/// Requests dropped unstarted when a queue closed.
pub(crate) fn dropped(n: u64) {
    OUTSTANDING.fetch_sub(n as i64, Relaxed);
}

/// The title saw a status entry `ms` after it was written.
pub(crate) fn seen(ms: u64) {
    with(|s| s.seen.add(ms.saturating_mul(1000)));
}

pub(crate) fn ahead_queued(n: u64, dropped: u64) {
    with(|s| {
        s.ahead_queued += n;
        s.ahead_dropped += dropped;
    });
}

pub(crate) fn ahead_done(bytes: u64, took: std::time::Duration) {
    with(|s| {
        s.ahead_done += 1;
        s.ahead_bytes += bytes;
        s.ahead_read.add(us(took));
    });
}

/// The machine's counters between two lines.
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub(crate) struct Machine {
    /// This process: file bytes read and written, MB/s.
    pub own_read_mb: f64,
    pub own_write_mb: f64,
    /// All physical disks: MB/s read and written, average ms a read and a
    /// write, requests queued now.
    pub disk_read_mb: f64,
    pub disk_write_mb: f64,
    pub disk_read_ms: f64,
    pub disk_write_ms: f64,
    pub disk_queue: f64,
    /// Pages read in by hard faults and written out by the system, a second.
    pub pages_in: f64,
    pub pages_out: f64,
    /// Logical processors busy: all, and outside this process.
    pub busy: f64,
    pub busy_others: f64,
}

/// The second line's text from its parts (pure, for the tests).
fn line_text(s: &Second, outstanding: i64, seconds: f64, m: &Machine, mapping: Option<&str>, ahead_on: bool, cycles_per_ns: f64) -> String {
    let mb = |b: u64| b as f64 / 1e6 / seconds.max(1e-3);
    let secs = |ns: u64| ns as f64 / 1e9;
    let rest = s.steps[3].saturating_sub(s.steps[0] + s.steps[1] + s.steps[2]);
    let workers: Vec<String> = s
        .workers
        .iter()
        .map(|&(wall, cycles)| {
            let ran = if wall > 0 && cycles_per_ns > 0.0 { cycles as f64 / cycles_per_ns / wall as f64 * 100.0 } else { 0.0 };
            format!("{:.2}s/{ran:.0}%", secs(wall))
        })
        .collect();
    let mapping = mapping.map_or_else(|| "-".to_string(), |m| m.split('\t').take(5).collect::<Vec<_>>().join("/"));
    let ahead = if ahead_on || s.ahead_queued > 0 || s.ahead_done > 0 {
        format!(
            "{} queued, {} dropped, {} done ({:.1} MB/s), read ms {}",
            s.ahead_queued,
            s.ahead_dropped,
            s.ahead_done,
            mb(s.ahead_bytes),
            s.ahead_read.ms3()
        )
    } else {
        "off".into()
    };
    format!(
        "{} done ({} failed), {:.1} MB/s out, {:.1} MB/s in; submit to done ms {}, to start ms {}, start to done ms {}; \
         submits {} of {} requests, outstanding at a submit {}, now {}; status seen after ms {}; \
         workers s: read {:.2} inflate {:.2} bcpack {:.2} rest {:.2}; by worker (wall/on a processor) [{}]; \
         title mapping (calls/pages/ms/longest ms/ms waiting) {}; read-ahead: {}; \
         file reads {} ({} joined {:.1} MB, {} single {:.1} MB; {} joined failed), {:.1} MB read for {:.1} MB asked, read ms joined {} single {}; \
         merging in {} of {} submits, {} joins of {} requests; submit to done ms joined {} alone {}; \
         machine: ours read {:.1} write {:.1} MB/s; disks read {:.1} MB/s at {:.1} ms, write {:.1} MB/s at {:.1} ms, queue {:.1}; \
         hard-fault pages in {:.0}/s, pages written out {:.0}/s; processors busy {:.2}, outside this process {:.2}",
        s.done,
        s.failed,
        mb(s.bytes_out),
        mb(s.bytes_in),
        s.latency.ms3(),
        s.wait.ms3(),
        s.run.ms3(),
        s.submits,
        s.submitted,
        s.depth.count2(),
        outstanding,
        s.seen.ms3(),
        secs(s.steps[0]),
        secs(s.steps[1]),
        secs(s.steps[2]),
        secs(rest),
        workers.join(" "),
        mapping,
        ahead,
        s.reads_joined + s.reads_single,
        s.reads_joined,
        s.bytes_joined as f64 / 1e6,
        s.reads_single,
        s.bytes_single as f64 / 1e6,
        s.joined_failed,
        (s.bytes_joined + s.bytes_single) as f64 / 1e6,
        s.bytes_in as f64 / 1e6,
        s.read_joined.ms3(),
        s.read_single.ms3(),
        s.submits_merging,
        s.submits,
        s.joins,
        s.joined,
        s.latency_joined.ms3(),
        s.latency_alone.ms3(),
        m.own_read_mb,
        m.own_write_mb,
        m.disk_read_mb,
        m.disk_read_ms,
        m.disk_write_mb,
        m.disk_write_ms,
        m.disk_queue,
        m.pages_in,
        m.pages_out,
        m.busy,
        m.busy_others,
    )
}

/// The `n` largest of `(name, bytes)` by bytes, largest first, those above 0.
pub(crate) fn top(mut all: Vec<(String, u64)>, n: usize) -> Vec<(String, u64)> {
    all.retain(|(_, b)| *b > 0);
    all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    all.truncate(n);
    all
}

fn start() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("victory-stream-lag".into()).spawn(report);
    });
}

#[cfg(windows)]
fn report() {
    use std::time::Duration;
    CYCLES_PER_NS.store((measure_cycles_per_ns() * 1000.0) as u64, Relaxed);
    let mut machine = sys::Sampler::new();
    let mut census = (level() >= 2).then(sys::Census::default);
    let mut last = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let now = Instant::now();
        let seconds = (now - last).as_secs_f64();
        last = now;
        let s = SECOND.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
        let m = machine.sample(seconds);
        let mapping = if super::stream_log::on() { None } else { super::super::xmem::map_costs() };
        let text = line_text(
            &s,
            OUTSTANDING.load(Relaxed),
            seconds,
            &m,
            mapping.as_deref(),
            super::ahead::on_now(),
            CYCLES_PER_NS.load(Relaxed) as f64 / 1000.0,
        );
        tracing::info!("streaming lag a second (VICTORY_STREAM_LAG): {text}");
        if let Some(census) = &mut census {
            let (read, written) = census.sample();
            let fmt = |v: Vec<(String, u64)>| {
                v.iter().map(|(n, b)| format!("{n} {:.1} MB", *b as f64 / 1e6)).collect::<Vec<_>>().join(", ")
            };
            tracing::info!(
                "streaming lag a second (VICTORY_STREAM_LAG=2): most read by [{}], most written by [{}]",
                fmt(read),
                fmt(written)
            );
        }
    }
}

#[cfg(not(windows))]
fn report() {}

/// The rate of the thread cycle counter, cycles a nanosecond: a short spin
/// on this thread, timed by the wall clock.
#[cfg(windows)]
fn measure_cycles_per_ns() -> f64 {
    let c0 = super::steps::thread_cycles();
    let t0 = Instant::now();
    while t0.elapsed() < std::time::Duration::from_millis(20) {
        std::hint::spin_loop();
    }
    let c1 = super::steps::thread_cycles();
    (c1.saturating_sub(c0)) as f64 / t0.elapsed().as_nanos().max(1) as f64
}

#[cfg(windows)]
mod sys {
    use super::Machine;
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Performance::{
        PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW, PdhCollectQueryData,
        PdhGetFormattedCounterValue, PdhOpenQueryW,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessIoCounters, GetProcessTimes, GetSystemTimes, IO_COUNTERS, OpenProcess,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    fn ft(t: FILETIME) -> u64 {
        (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
    }

    /// The counters, in this order.
    const COUNTERS: [&str; 7] = [
        "\\PhysicalDisk(_Total)\\Disk Read Bytes/sec",
        "\\PhysicalDisk(_Total)\\Disk Write Bytes/sec",
        "\\PhysicalDisk(_Total)\\Avg. Disk sec/Read",
        "\\PhysicalDisk(_Total)\\Avg. Disk sec/Write",
        "\\PhysicalDisk(_Total)\\Current Disk Queue Length",
        "\\Memory\\Pages Input/sec",
        "\\Memory\\Pages Output/sec",
    ];

    pub(super) struct Sampler {
        query: PDH_HQUERY,
        counters: Vec<PDH_HCOUNTER>,
        io: (u64, u64),
        times: (u64, u64, u64, u64),
        processors: f64,
    }

    // SAFETY: the query's handles are used by the one thread that owns it.
    unsafe impl Send for Sampler {}

    impl Sampler {
        pub(super) fn new() -> Sampler {
            let mut query: PDH_HQUERY = std::ptr::null_mut();
            let mut counters = Vec::new();
            // SAFETY: plain calls; out pointers are ours.
            unsafe {
                if PdhOpenQueryW(std::ptr::null(), 0, &mut query) == 0 {
                    for path in COUNTERS {
                        let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
                        let mut counter: PDH_HCOUNTER = std::ptr::null_mut();
                        if PdhAddEnglishCounterW(query, wide.as_ptr(), 0, &mut counter) != 0 {
                            counter = std::ptr::null_mut();
                        }
                        counters.push(counter);
                    }
                    PdhCollectQueryData(query);
                } else {
                    tracing::warn!("streaming lag: the system's disk counters could not be opened; their columns stay 0");
                }
            }
            let processors = std::thread::available_parallelism().map_or(1, usize::from) as f64;
            let mut s = Sampler { query, counters, io: (0, 0), times: (0, 0, 0, 0), processors };
            s.io = own_io();
            s.times = times();
            s
        }

        pub(super) fn sample(&mut self, seconds: f64) -> Machine {
            let mut values = [0.0f64; 7];
            if !self.query.is_null() {
                // SAFETY: our query and counters.
                unsafe {
                    PdhCollectQueryData(self.query);
                    for (i, &c) in self.counters.iter().enumerate() {
                        if c.is_null() {
                            continue;
                        }
                        let mut v: PDH_FMT_COUNTERVALUE = std::mem::zeroed();
                        if PdhGetFormattedCounterValue(c, PDH_FMT_DOUBLE, std::ptr::null_mut(), &mut v) == 0 {
                            values[i] = v.Anonymous.doubleValue;
                        }
                    }
                }
            }
            let io = own_io();
            let t = times();
            let d = |a: u64, b: u64| a.saturating_sub(b) as f64;
            let (idle, kernel, user, ours) = (d(t.0, self.times.0), d(t.1, self.times.1), d(t.2, self.times.2), d(t.3, self.times.3));
            // System kernel time includes idle time.
            let all = (kernel + user - idle).max(0.0);
            let per = seconds.max(1e-3) * 1e7;
            let m = Machine {
                own_read_mb: d(io.0, self.io.0) / 1e6 / seconds.max(1e-3),
                own_write_mb: d(io.1, self.io.1) / 1e6 / seconds.max(1e-3),
                disk_read_mb: values[0] / 1e6,
                disk_write_mb: values[1] / 1e6,
                disk_read_ms: values[2] * 1e3,
                disk_write_ms: values[3] * 1e3,
                disk_queue: values[4],
                pages_in: values[5],
                pages_out: values[6],
                busy: (all / per).min(self.processors),
                busy_others: ((all - ours).max(0.0) / per).min(self.processors),
            };
            self.io = io;
            self.times = t;
            m
        }
    }

    fn own_io() -> (u64, u64) {
        let mut c: IO_COUNTERS = unsafe { std::mem::zeroed() };
        // SAFETY: our own process; a plain out value.
        if unsafe { GetProcessIoCounters(GetCurrentProcess(), &mut c) } == 0 {
            return (0, 0);
        }
        (c.ReadTransferCount, c.WriteTransferCount)
    }

    /// System idle, kernel, user; this process's kernel + user (100 ns).
    fn times() -> (u64, u64, u64, u64) {
        let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut idle, mut kernel, mut user) = (z, z, z);
        let (mut c, mut e, mut k, mut u) = (z, z, z, z);
        // SAFETY: plain out values.
        unsafe {
            GetSystemTimes(&mut idle, &mut kernel, &mut user);
            GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
        }
        (ft(idle), ft(kernel), ft(user), ft(k) + ft(u))
    }

    /// Every process's read and written bytes since the last look.
    #[derive(Default)]
    pub(super) struct Census {
        last: std::collections::HashMap<u32, (String, u64, u64)>,
    }

    impl Census {
        /// The three that read and the three that wrote the most.
        pub(super) fn sample(&mut self) -> (Vec<(String, u64)>, Vec<(String, u64)>) {
            let mut now = std::collections::HashMap::new();
            // SAFETY: a snapshot we close below; entries are plain data.
            unsafe {
                let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
                if snap == INVALID_HANDLE_VALUE {
                    return (Vec::new(), Vec::new());
                }
                let mut e: PROCESSENTRY32W = std::mem::zeroed();
                e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
                let mut more = Process32FirstW(snap, &mut e) != 0;
                while more {
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, e.th32ProcessID);
                    if !h.is_null() {
                        let mut c: IO_COUNTERS = std::mem::zeroed();
                        if GetProcessIoCounters(h, &mut c) != 0 {
                            let len = e.szExeFile.iter().position(|&ch| ch == 0).unwrap_or(e.szExeFile.len());
                            let name = String::from_utf16_lossy(&e.szExeFile[..len]);
                            now.insert(e.th32ProcessID, (name, c.ReadTransferCount, c.WriteTransferCount));
                        }
                        CloseHandle(h);
                    }
                    more = Process32NextW(snap, &mut e) != 0;
                }
                CloseHandle(snap);
            }
            let mut read = Vec::new();
            let mut written = Vec::new();
            for (pid, (name, r, w)) in &now {
                if let Some((_, r0, w0)) = self.last.get(pid) {
                    read.push((format!("{name}:{pid}"), r.saturating_sub(*r0)));
                    written.push((format!("{name}:{pid}"), w.saturating_sub(*w0)));
                }
            }
            self.last = now;
            (super::top(read, 3), super::top(written, 3))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_reads_its_levels() {
        assert_eq!(parse_level(None), 0);
        assert_eq!(parse_level(Some("0")), 0);
        assert_eq!(parse_level(Some(" 1 ")), 1);
        assert_eq!(parse_level(Some("2")), 2);
        assert_eq!(parse_level(Some("yes")), 0);
    }

    #[test]
    fn buckets_are_exact_below_eight_and_a_quarter_wide_above() {
        for v in 0..8 {
            assert_eq!(bucket(v), v as usize);
            assert_eq!(upper(bucket(v)), v);
        }
        for v in [8u64, 9, 15, 16, 100, 1_000, 145_000, 14_316_000, u64::MAX / 2] {
            let i = bucket(v);
            assert!(upper(i) >= v, "{v} in a bucket ending at {}", upper(i));
            assert!((upper(i) as f64) < v as f64 * 1.25 + 1.0, "{v}: bucket too wide ({})", upper(i));
            if i > 0 {
                assert!(upper(i - 1) < v, "{v} also fits the bucket before");
            }
        }
        assert!(bucket(u64::MAX) < BUCKETS);
    }

    #[test]
    fn quantiles_come_from_the_buckets_and_never_pass_the_worst() {
        let mut h = Hist::default();
        assert_eq!((h.quantile(0.5), h.max(), h.len()), (0, 0, 0));
        for v in 1..=100u64 {
            h.add(v * 1000);
        }
        let (p50, p95) = (h.quantile(0.5), h.quantile(0.95));
        assert!((50_000..=62_500).contains(&p50), "{p50}");
        assert!((95_000..=100_000).contains(&p95), "{p95}");
        assert_eq!(h.quantile(1.0), 100_000);
        assert_eq!(h.max(), 100_000);
        let mut one = Hist::default();
        one.add(145_000);
        assert_eq!(one.quantile(0.5), 145_000, "one value: the quantiles are it");
    }

    #[test]
    fn the_line_reads_as_its_parts() {
        let mut s = Second::default();
        s.done = 2;
        s.bytes_out = 2_000_000;
        s.bytes_in = 1_000_000;
        s.latency.add(5_000);
        s.latency.add(145_000);
        s.steps = [1_000_000_000, 500_000_000, 0, 2_000_000_000];
        s.workers = vec![(1_000_000_000, 37_000_000)];
        let m = Machine { disk_read_mb: 20.0, disk_read_ms: 150.0, busy_others: 2.5, ..Machine::default() };
        let text = line_text(&s, 7, 1.0, &m, Some("3\t40\t12\t5\t1\t0"), false, 3.7);
        assert!(text.starts_with("2 done (0 failed), 2.0 MB/s out, 1.0 MB/s in; submit to done ms "), "{text}");
        assert!(text.contains("now 7;"), "{text}");
        assert!(text.contains("rest 0.50;"), "{text}");
        assert!(text.contains("[1.00s/1%]"), "a worker that ran 1% of its wall: {text}");
        assert!(text.contains("title mapping (calls/pages/ms/longest ms/ms waiting) 3/40/12/5/1;"), "{text}");
        assert!(text.contains("read-ahead: off;"), "{text}");
        assert!(text.contains("file reads 0 (0 joined 0.0 MB, 0 single 0.0 MB; 0 joined failed), 0.0 MB read for 1.0 MB asked"), "{text}");
        assert!(text.contains("merging in 0 of 0 submits, 0 joins of 0 requests; submit to done ms joined - alone -;"), "{text}");
        assert!(text.contains("disks read 20.0 MB/s at 150.0 ms"), "{text}");
        assert!(text.contains("outside this process 2.50"), "{text}");
    }

    #[test]
    fn the_census_names_the_largest_first() {
        let all = vec![("a:1".to_string(), 5), ("b:2".to_string(), 0), ("c:3".to_string(), 9), ("d:4".to_string(), 5), ("e:5".to_string(), 1)];
        assert_eq!(top(all, 3), vec![("c:3".to_string(), 9), ("a:1".to_string(), 5), ("d:4".to_string(), 5)]);
    }
}
