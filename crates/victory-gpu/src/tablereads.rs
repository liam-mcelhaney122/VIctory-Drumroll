//! Reads our layer makes of the title's table memory, by site
//! (`VICTORY_TABLE_READS=1`; diagnostics builds; off by default).
//!
//! The title's descriptor tables lie in its view heap (the one renderer port
//! 2 adopts, `crate::port_descriptors::marked_heap`); its pool is that heap's
//! slots 360,448 to 1,245,183 (read by the `ownbuffer` agent, its notes'
//! "STAGE 4"). When that memory is the card's, mapped for the processor, a
//! write through the mapping costs nothing and a read 0.8-3.4 µs a load
//! (measured there). This counts, per frame and per site, the records and
//! bytes our layer reads inside the adopted heap, so a run can show which
//! sites still read it.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Where the layer read table memory.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Site {
    /// `crate::bindholders` at the fill: records read from the table.
    Fill,
    /// `crate::bindholders` at the fill, the check: the table read to compare.
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    FillCheck,
    /// `crate::bindholders` at a bind: the run's records compared.
    Bind,
    /// `draw::State::own_table`.
    OwnTable,
    /// `draw::State::still_shown`.
    StillShown,
    /// `crate::descriptor::record_at`.
    RecordAt,
    /// `crate::descriptor::view`.
    View,
    /// `crate::tablefill` notes.
    TableFill,
    /// `draw::State::tables`, a table made afresh: its records hashed or
    /// copied.
    MadeAfresh,
    /// `crate::descriptor::sync_heaps`.
    SyncHeaps,
}

const SITES: usize = Site::SyncHeaps as usize + 1;
const NAMES: [&str; SITES] = ["fill", "fill (check)", "bind", "own_table", "still_shown", "record_at", "view", "tablefill", "made afresh", "sync_heaps"];

/// Whether reads are counted.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| cfg!(feature = "diagnostics") && crate::switch::on("VICTORY_TABLE_READS"))
}

static SUMS: [[AtomicU64; 2]; SITES] = [const { [AtomicU64::new(0), AtomicU64::new(0)] }; SITES];

thread_local! {
    static OWN: std::cell::RefCell<([[u64; 2]; SITES], u32)> = const { std::cell::RefCell::new(([[0; 2]; SITES], 0)) };
}

/// The layer read `bytes` at `address` at `site` (counted if it lies in the
/// adopted view heap: as records of 32 bytes, and bytes).
#[inline]
pub(crate) fn read(site: Site, address: u64, bytes: u64) {
    if !on() {
        return;
    }
    let Some((start, len)) = crate::port_descriptors::marked_heap() else {
        return;
    };
    if address.wrapping_sub(start) >= len {
        return;
    }
    OWN.with(|own| {
        let Ok(mut own) = own.try_borrow_mut() else { return };
        let (sums, laps) = &mut *own;
        sums[site as usize][0] += bytes.div_ceil(32);
        sums[site as usize][1] += bytes;
        *laps += 1;
        if *laps >= 4096 {
            flush(sums);
            *laps = 0;
        }
    });
}

/// [`read`], also counted by the line of the code that asked
/// (`record_at`'s and `view`'s callers: `#[track_caller]`).
#[inline]
pub(crate) fn read_by(site: Site, address: u64, bytes: u64, caller: &'static std::panic::Location<'static>) {
    if !on() {
        return;
    }
    let Some((start, len)) = crate::port_descriptors::marked_heap() else {
        return;
    };
    if address.wrapping_sub(start) >= len {
        return;
    }
    read(site, address, bytes);
    BY_CALLER.with(|by| {
        let Ok(mut by) = by.try_borrow_mut() else { return };
        let key = (site as usize, caller.file(), caller.line());
        *by.0.entry(key).or_insert(0) += 1;
        by.1 += 1;
        if by.1 >= 4096 {
            let mut all = CALLERS.lock().unwrap_or_else(|e| e.into_inner());
            let all = all.get_or_insert_with(Callers::new);
            for (k, n) in by.0.drain() {
                *all.entry(k).or_insert(0) += n;
            }
            by.1 = 0;
        }
    });
}

type Callers = std::collections::HashMap<(usize, &'static str, u32), u64>;

thread_local! {
    static BY_CALLER: std::cell::RefCell<(Callers, u32)> = std::cell::RefCell::new((Callers::new(), 0));
}

static CALLERS: std::sync::Mutex<Option<Callers>> = std::sync::Mutex::new(None);

fn flush(sums: &mut [[u64; 2]; SITES]) {
    for (sum, n) in SUMS.iter().zip(sums.iter_mut()) {
        for (s, v) in sum.iter().zip(n.iter_mut()) {
            if *v != 0 {
                s.fetch_add(std::mem::take(v), Relaxed);
            }
        }
    }
}

/// With the frame line: per frame over `frames`, each site's records and KiB.
pub(crate) fn line(frames: f64) {
    if !on() || frames <= 0.0 {
        return;
    }
    OWN.with(|own| {
        if let Ok(mut own) = own.try_borrow_mut() {
            flush(&mut own.0);
            own.1 = 0;
        }
    });
    let parts: Vec<String> = SUMS
        .iter()
        .zip(NAMES)
        .map(|(s, name)| format!("{name} {:.0} ({:.1} KiB)", s[0].swap(0, Relaxed) as f64 / frames, s[1].swap(0, Relaxed) as f64 / frames / 1024.0))
        .collect();
    tracing::info!("reads of table memory by the layer per frame, records (KiB), VICTORY_TABLE_READS: {}", parts.join(", "));
    BY_CALLER.with(|by| {
        if let Ok(mut by) = by.try_borrow_mut() {
            let mut all = CALLERS.lock().unwrap_or_else(|e| e.into_inner());
            let all = all.get_or_insert_with(Callers::new);
            for (k, n) in by.0.drain() {
                *all.entry(k).or_insert(0) += n;
            }
            by.1 = 0;
        }
    });
    let mut all: Vec<((usize, &'static str, u32), u64)> = CALLERS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default().into_iter().collect();
    all.sort_unstable_by(|a, b| b.1.cmp(&a.1));
    let parts: Vec<String> = all.iter().take(12).map(|((site, file, line), n)| format!("{} {}:{} {:.0}", NAMES[*site], file.rsplit(['/', '\\']).next().unwrap_or(file), line, *n as f64 / frames)).collect();
    tracing::info!("reads of table memory per frame by caller (record_at, view), the twelve largest, VICTORY_TABLE_READS: {}", parts.join(", "));
}
