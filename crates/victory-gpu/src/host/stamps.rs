//! Diagnostics: when each submission began and ended on the card, for the
//! timeline (`crate::timeline`). Lists made ahead, each a timestamp and its
//! way into memory the PC reads, go ahead of and behind every submission
//! while the timeline records.

use std::sync::atomic::{AtomicUsize, Ordering};

use windows::core::Interface;

use super::*;

/// Submissions stamped (three frames have some hundred and twenty).
const MOST: usize = 1024;

struct Stamps {
    /// The first half the lists that go ahead, then those that go behind.
    lists: Vec<ID3D12CommandList>,
    /// The mapping of what they write, a tick count each.
    back: usize,
    /// Keeps it all.
    _kept: (ID3D12CommandAllocator, ID3D12QueryHeap, ID3D12Resource),
    /// The card's ticks and the PC's counter at one moment.
    calibrated: (u64, u64),
}

// SAFETY: free-threaded objects, and a mapping only read.
unsafe impl Send for Stamps {}
// SAFETY: as above.
unsafe impl Sync for Stamps {}

static STAMPS: OnceLock<Option<Stamps>> = OnceLock::new();
static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Makes the lists, before the recording begins.
pub(crate) fn timeline_ready() {
    let Some(host) = host() else {
        return;
    };
    STAMPS.get_or_init(|| match host.make_stamps() {
        Ok(stamps) => Some(stamps),
        Err(e) => {
            tracing::warn!(error = %e, "the timeline is without the card's times");
            None
        }
    });
}

/// The place of the next submission's stamps, if the timeline records.
pub(super) fn take() -> Option<usize> {
    if !crate::timeline::on() || STAMPS.get()?.is_none() {
        return None;
    }
    let at = NEXT.fetch_add(1, Ordering::Relaxed);
    (at < MOST).then_some(at)
}

/// The list that goes ahead of the submission at `at`, and the one behind.
pub(super) fn lists(at: usize) -> Option<(ID3D12CommandList, ID3D12CommandList)> {
    let stamps = STAMPS.get()?.as_ref()?;
    Some((stamps.lists[at].clone(), stamps.lists[MOST + at].clone()))
}

/// By place, from when to when a submission ran on the card, in ticks of
/// the PC's counter. Once the card has run them.
pub(crate) fn timeline_stamps() -> Vec<(u64, u64)> {
    times(NEXT.load(Ordering::Relaxed).min(MOST))
}

/// The stamps are used from the first again, for the next timeline.
pub(crate) fn timeline_restart() {
    if let Some(Some(stamps)) = STAMPS.get() {
        // SAFETY: the mapping holds twice `MOST` tick counts; the card wrote
        // them some frames ago.
        unsafe { std::ptr::write_bytes(stamps.back as *mut u8, 0, 16 * MOST) };
    }
    NEXT.store(0, Ordering::Relaxed);
}

/// The first `taken` of them.
fn times(taken: usize) -> Vec<(u64, u64)> {
    let (Some(Some(stamps)), Some(host)) = (STAMPS.get(), host()) else {
        return Vec::new();
    };
    let (mut card, mut pc) = (0, 0);
    // SAFETY: plain queries; the mapping holds twice `MOST` tick counts.
    let (frequency, back) = unsafe {
        if host.queue.GetClockCalibration(&mut card, &mut pc).is_err() {
            return Vec::new();
        }
        let frequency = host.queue.GetTimestampFrequency().unwrap_or(0);
        (frequency, std::slice::from_raw_parts(stamps.back as *const u64, 2 * MOST))
    };
    if frequency == 0 {
        return Vec::new();
    }
    // By the two calibrations, the card's clock as it ran between them.
    let (card0, pc0) = stamps.calibrated;
    let rate = match card.saturating_sub(card0) {
        0 => 1e7 / frequency as f64,
        passed => pc.saturating_sub(pc0) as f64 / passed as f64,
    };
    let place = |ticks: u64| (pc0 as f64 + (ticks as f64 - card0 as f64) * rate) as u64;
    (0..taken)
        .map(|at| match (back[at], back[MOST + at]) {
            (0, _) | (_, 0) => (0, 0),
            (from, to) => (place(from), place(to)),
        })
        .collect()
}

/// What runs on the drawing queue from a mark ([`mark`]) to the next one: the
/// card's time of a submission split by what its lists are
/// (`VICTORY_TIMELINE_SPLIT=1`, with the timeline). `What::Idle` marks the end
/// of what was sent, so the time from it to the next mark is the queue's own
/// idle time, not anyone's work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum What {
    Idle = 0,
    /// The title's lists as translated (with the clamps and hash passes in them).
    Title = 1,
    /// A run's prelude: refreshes of the host copies its commands read.
    Prelude = 2,
    /// Ours in front of the lists: the steps done on the card.
    Steps = 3,
    /// The compare of copies in the card's memory, behind the lists.
    Compare = 4,
    /// What changed on copies' CPU sides going to their card sides, and its rehash.
    CardUp = 5,
    /// The compare ahead of what goes up to card sides.
    CardAhead = 6,
    /// Pieces shaders wrote, fetched from card sides.
    Fetch = 7,
    /// Anything else of ours sent with a submission.
    Other = 8,
}

impl What {
    pub(crate) const ALL: [What; 9] =
        [What::Idle, What::Title, What::Prelude, What::Steps, What::Compare, What::CardUp, What::CardAhead, What::Fetch, What::Other];

    pub(crate) fn name(self) -> &'static str {
        match self {
            What::Idle => "the queue idle (nothing sent)",
            What::Title => "the title's lists",
            What::Prelude => "the runs' preludes (refreshes of host copies)",
            What::Steps => "the steps done on the card",
            What::Compare => "the compare behind the lists",
            What::CardUp => "card sides brought up to date (copies and rehash)",
            What::CardAhead => "the compare ahead of what goes up",
            What::Fetch => "pieces fetched from card sides",
            What::Other => "other lists of ours",
        }
    }
}

/// Marks a submission's lists may carry (some 150 a frame; a timeline of
/// eight frames takes 1,200).
const MARKS: usize = 8192;

struct Marks {
    lists: Vec<ID3D12CommandList>,
    /// What each mark begins.
    what: Vec<std::sync::atomic::AtomicU8>,
    back: usize,
    _kept: (ID3D12CommandAllocator, ID3D12QueryHeap, ID3D12Resource),
    calibrated: (u64, u64),
}

// SAFETY: as for `Stamps`.
unsafe impl Send for Marks {}
// SAFETY: as above.
unsafe impl Sync for Marks {}

static MARKS_MADE: OnceLock<Option<Marks>> = OnceLock::new();
static MARK_NEXT: AtomicUsize = AtomicUsize::new(0);

/// Whether submissions carry marks between their kinds of lists
/// (`VICTORY_TIMELINE_SPLIT=1`; only while the timeline records).
pub(crate) fn split_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_TIMELINE_SPLIT").is_some_and(|v| v == "1")) && crate::timeline::on()
}

fn marks() -> Option<&'static Marks> {
    MARKS_MADE
        .get_or_init(|| {
            let host = host()?;
            match host.make_marks() {
                Ok(m) => Some(m),
                Err(e) => {
                    tracing::warn!(error = %e, "the timeline is without the split of the card's time");
                    None
                }
            }
        })
        .as_ref()
}

/// Makes the marks before the timeline records (they take a moment).
pub(crate) fn marks_ready() {
    if std::env::var_os("VICTORY_TIMELINE_SPLIT").is_some_and(|v| v == "1") {
        let _ = marks();
    }
}

/// A list that marks where `what` begins on the drawing queue, if the split
/// is on and a mark is left.
pub(crate) fn mark(what: What) -> Option<ID3D12CommandList> {
    if !split_on() {
        return None;
    }
    let m = marks()?;
    let at = MARK_NEXT.fetch_add(1, Ordering::Relaxed);
    if at >= MARKS {
        return None;
    }
    m.what[at].store(what as u8, Ordering::Relaxed);
    Some(m.lists[at].clone())
}

/// `lists` with a mark of `what` ahead and one of [`What::Idle`] behind
/// (as they are without the split).
pub(crate) fn marked(what: What, lists: &[Option<ID3D12CommandList>]) -> Vec<Option<ID3D12CommandList>> {
    let mut out = Vec::with_capacity(lists.len() + 2);
    if let Some(m) = mark(what) {
        out.push(Some(m));
    }
    out.extend_from_slice(lists);
    if let Some(m) = mark(What::Idle) {
        out.push(Some(m));
    }
    out
}

/// The marks the card has run: when (the PC's counter) and what began there,
/// in the card's order. For the timeline's report.
pub(crate) fn timeline_marks() -> Vec<(u64, What)> {
    let taken = MARK_NEXT.load(Ordering::Relaxed).min(MARKS);
    let (Some(Some(m)), Some(host)) = (MARKS_MADE.get(), host()) else {
        return Vec::new();
    };
    let (mut card, mut pc) = (0, 0);
    // SAFETY: plain queries; the mapping holds `MARKS` tick counts.
    let (frequency, back) = unsafe {
        if host.queue.GetClockCalibration(&mut card, &mut pc).is_err() {
            return Vec::new();
        }
        (host.queue.GetTimestampFrequency().unwrap_or(0), std::slice::from_raw_parts(m.back as *const u64, MARKS))
    };
    if frequency == 0 {
        return Vec::new();
    }
    let (card0, pc0) = m.calibrated;
    let rate = match card.saturating_sub(card0) {
        0 => 1e7 / frequency as f64,
        passed => pc.saturating_sub(pc0) as f64 / passed as f64,
    };
    let mut out: Vec<(u64, u64, What)> = (0..taken)
        .filter(|&at| back[at] != 0)
        .map(|at| {
            let what = What::ALL.get(usize::from(m.what[at].load(Ordering::Relaxed))).copied().unwrap_or(What::Other);
            (back[at], (pc0 as f64 + (back[at] as f64 - card0 as f64) * rate) as u64, what)
        })
        .collect();
    out.sort_by_key(|o| o.0);
    out.into_iter().map(|(_, t, what)| (t, what)).collect()
}

/// The marks are used from the first again, for the next timeline.
pub(crate) fn timeline_marks_restart() {
    if let Some(Some(m)) = MARKS_MADE.get() {
        // SAFETY: the mapping holds `MARKS` tick counts; the card wrote them
        // some frames ago.
        unsafe { std::ptr::write_bytes(m.back as *mut u8, 0, 8 * MARKS) };
    }
    MARK_NEXT.store(0, Ordering::Relaxed);
}

impl Host {
    fn make_stamps(&self) -> windows::core::Result<Stamps> {
        let Some((buffer, back)) = self.shared_buffer(16 * MOST as u64) else {
            return Err(windows::core::Error::from(windows::Win32::Foundation::E_OUTOFMEMORY));
        };
        // SAFETY: plain object creation; a fresh mapping of that size.
        unsafe {
            std::ptr::write_bytes(back, 0, 16 * MOST);
            let mut heap: Option<ID3D12QueryHeap> = None;
            self.device.CreateQueryHeap(
                &D3D12_QUERY_HEAP_DESC {
                    Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
                    Count: 2 * MOST as u32,
                    NodeMask: 0,
                },
                &mut heap,
            )?;
            let heap = heap.ok_or_else(windows::core::Error::empty)?;
            let allocator: ID3D12CommandAllocator = self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
            let mut lists = Vec::with_capacity(2 * MOST);
            for at in 0..2 * MOST as u32 {
                let list: ID3D12GraphicsCommandList =
                    self.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, at);
                list.ResolveQueryData(&heap, D3D12_QUERY_TYPE_TIMESTAMP, at, 1, &buffer, u64::from(at) * 8);
                list.Close()?;
                lists.push(list.cast()?);
            }
            let (mut card, mut pc) = (0, 0);
            self.queue.GetClockCalibration(&mut card, &mut pc)?;
            Ok(Stamps {
                lists,
                back: back as usize,
                _kept: (allocator, heap, buffer),
                calibrated: (card, pc),
            })
        }
    }
}

impl Host {
    fn make_marks(&self) -> windows::core::Result<Marks> {
        let Some((buffer, back)) = self.shared_buffer(8 * MARKS as u64) else {
            return Err(windows::core::Error::from(windows::Win32::Foundation::E_OUTOFMEMORY));
        };
        // SAFETY: plain object creation; a fresh mapping of that size.
        unsafe {
            std::ptr::write_bytes(back, 0, 8 * MARKS);
            let mut heap: Option<ID3D12QueryHeap> = None;
            self.device.CreateQueryHeap(
                &D3D12_QUERY_HEAP_DESC {
                    Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
                    Count: MARKS as u32,
                    NodeMask: 0,
                },
                &mut heap,
            )?;
            let heap = heap.ok_or_else(windows::core::Error::empty)?;
            let allocator: ID3D12CommandAllocator = self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
            let mut lists = Vec::with_capacity(MARKS);
            for at in 0..MARKS as u32 {
                let list: ID3D12GraphicsCommandList =
                    self.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, at);
                list.ResolveQueryData(&heap, D3D12_QUERY_TYPE_TIMESTAMP, at, 1, &buffer, u64::from(at) * 8);
                list.Close()?;
                lists.push(list.cast()?);
            }
            let (mut card, mut pc) = (0, 0);
            self.queue.GetClockCalibration(&mut card, &mut pc)?;
            Ok(Marks {
                lists,
                what: (0..MARKS).map(|_| std::sync::atomic::AtomicU8::new(0)).collect(),
                back: back as usize,
                _kept: (allocator, heap, buffer),
                calibrated: (card, pc),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What goes ahead of and behind a submission says when it ran, by the
    /// PC's own counter.
    #[test]
    fn a_submissions_times_are_the_pcs() {
        let Some(host) = host() else {
            return;
        };
        timeline_ready();
        let Some((ahead, behind)) = lists(5) else {
            return;
        };
        let sent = crate::timeline::ticks();
        {
            let mut submitted = host.submitted.lock().unwrap_or_else(|e| e.into_inner());
            *submitted += 1;
            // SAFETY: closed lists; the fence and event are the host's, under
            // its lock.
            unsafe {
                host.queue.ExecuteCommandLists(&[Some(ahead), Some(behind)]);
                host.queue.Signal(&host.fence, *submitted).unwrap();
                host.fence.SetEventOnCompletion(*submitted, host.event).unwrap();
                WaitForSingleObject(host.event, INFINITE);
            }
        }
        let done = crate::timeline::ticks();
        let times = times(6);
        assert_eq!(times[4], (0, 0), "not run");
        let (from, to) = times[5];
        // (The two clocks agree to some tens of microseconds.)
        let near = 2_000;
        assert!(from <= to && from + near >= sent && to <= done + near, "{sent} {from} {to} {done}");
    }
}
