//! The title's memory regions by its own declaration: every `XMemVirtualAlloc` the title makes,
//! with its `XMemFlags` and page protection (`victory_hle::modules::xmem` tells each one), so
//! that what the layer still does for title memory can be counted per declared region
//! (`crate::ownbuf::account`'s rows).
//!
//! Names from the console kit (`xmem.h:59-89`; `xmemvirtualalloc.md`, protections 127-137): the
//! region's kind is what its two declarations say of how each processor reaches it:
//! - `cpu`: `XMEM_CPU`, processor memory only;
//! - `cpu-wc`: the same, `PAGE_WRITECOMBINE`;
//! - `gfx-coherent`: `XMEM_GRAPHICS`, `PAGE_GRAPHICS_COHERENT` (processor-cached, card-coherent);
//! - `gfx-wc`: `XMEM_GRAPHICS`, `PAGE_WRITECOMBINE` (the processor writes and reads slowly);
//! - `gfx-cached`: `XMEM_GRAPHICS`, neither (processor-cached, not coherent);
//! - `gfx-reserved`: `XMEM_GRAPHICS` with no access yet (pages mapped into it later).
//!
//! A region of [`BIG`] or more gets a row of its own, named by its base and kind (`x900000000-
//! gfx-coherent`), while there are rows left; the others share one row per kind (`small-cpu`).
//! A later declaration over the same addresses replaces what was there.

use std::sync::RwLock;

/// Rows: [`BIG_ROWS`] of their own, then one per kind.
pub(crate) const ROWS: usize = BIG_ROWS + KINDS;
const BIG_ROWS: usize = 22;
const KINDS: usize = 6;
const KIND: [&str; KINDS] = ["cpu", "cpu-wc", "gfx-coherent", "gfx-wc", "gfx-cached", "gfx-reserved"];
/// The size from which a region has a row of its own.
const BIG: u64 = 16 << 20;

/// The kind of a region the title declared with `flags` and `protect`. Pure.
pub(crate) fn kind_of(flags: u64, protect: u32) -> usize {
    const WRITECOMBINE: u32 = 0x400;
    const GRAPHICS_NOACCESS: u32 = 0x800;
    const GRAPHICS_COHERENT: u32 = 0x2_0000;
    let graphics = flags & 0x3 == 0x3;
    match (graphics, protect & WRITECOMBINE != 0) {
        (false, false) => 0,
        (false, true) => 1,
        (true, true) => 3,
        (true, false) if protect & GRAPHICS_COHERENT != 0 => 2,
        (true, false) if protect & GRAPHICS_NOACCESS != 0 => 5,
        (true, false) => 4,
    }
}

/// The regions, by start: (start, end, row); and the rows' names.
struct Table {
    regions: Vec<(u64, u64, u8)>,
    names: Vec<String>,
    /// Rows of their own given so far.
    big_given: usize,
}

static TABLE: RwLock<Table> = RwLock::new(Table { regions: Vec::new(), names: Vec::new(), big_given: 0 });

/// Each row's kind ([`KIND`] number; `u8::MAX`: no region yet), for lookups
/// without the table's lock (`crate::askcensus`).
static ROW_KIND: [std::sync::atomic::AtomicU8; ROWS] = [const { std::sync::atomic::AtomicU8::new(u8::MAX) }; ROWS];

/// The kind of row `row`'s region ([`KIND`] number), if it has one.
pub(crate) fn row_kind(row: usize) -> Option<usize> {
    if row >= BIG_ROWS {
        return (row < ROWS).then_some(row - BIG_ROWS);
    }
    let k = ROW_KIND[row].load(std::sync::atomic::Ordering::Relaxed);
    (k != u8::MAX).then_some(k as usize)
}

/// The title declared `[at, at + size)` with `flags` and `protect` (xmem, after its own call
/// succeeded).
pub fn title_memory_declared(at: usize, size: usize, flags: u64, protect: u32) {
    if size == 0 {
        return;
    }
    let mut t = TABLE.write().unwrap_or_else(|e| e.into_inner());
    if t.names.is_empty() {
        t.names = (0..ROWS).map(|r| if r < BIG_ROWS { String::new() } else { format!("small-{}", KIND[r - BIG_ROWS]) }).collect();
    }
    insert(&mut t, at as u64, size as u64, kind_of(flags, protect));
}

fn insert(t: &mut Table, start: u64, size: u64, kind: usize) {
    let end = start.saturating_add(size);
    t.regions.retain(|&(s, e, _)| e <= start || s >= end);
    let row = if size >= BIG && t.big_given < BIG_ROWS {
        let r = t.big_given;
        t.big_given += 1;
        t.names[r] = format!("x{start:x}-{}", KIND[kind]);
        ROW_KIND[r].store(kind as u8, std::sync::atomic::Ordering::Relaxed);
        r
    } else {
        BIG_ROWS + kind
    };
    let at = t.regions.partition_point(|&(s, _, _)| s < start);
    t.regions.insert(at, (start, end, row as u8));
}

/// The row of the declared region holding `at`, if any.
pub(crate) fn row(at: usize) -> Option<usize> {
    let at = at as u64;
    let t = TABLE.read().unwrap_or_else(|e| e.into_inner());
    let i = t.regions.partition_point(|&(s, _, _)| s <= at);
    let &(s, e, r) = t.regions.get(i.checked_sub(1)?)?;
    (s <= at && at < e).then_some(r as usize)
}

/// A row's name (empty for a row of its own not given yet).
pub(crate) fn name(row: usize) -> String {
    TABLE.read().unwrap_or_else(|e| e.into_inner()).names.get(row).cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_the_title_s_declarations() {
        // From ownres-check-ua-split's log: (flags, protection) of the heap regions.
        assert_eq!(KIND[kind_of(0x183, 0x22004)], "gfx-coherent");
        assert_eq!(KIND[kind_of(0x283, 0x2404)], "gfx-wc");
        assert_eq!(KIND[kind_of(0x283, 0x42404)], "gfx-wc");
        assert_eq!(KIND[kind_of(0x23, 0x2004)], "gfx-cached");
        assert_eq!(KIND[kind_of(0x3, 0x801)], "gfx-reserved");
        assert_eq!(KIND[kind_of(0x21, 0x4)], "cpu");
        assert_eq!(KIND[kind_of(0x181, 0x404)], "cpu-wc");
        assert_eq!(KIND[kind_of(0x7, 0x1)], "gfx-cached", "the 32-bit graphics kind, no graphics protection yet");
    }

    #[test]
    fn regions_are_found_named_and_replaced() {
        let mut t = Table { regions: Vec::new(), names: (0..ROWS).map(|r| if r < BIG_ROWS { String::new() } else { format!("small-{}", KIND[r - BIG_ROWS]) }).collect(), big_given: 0 };
        insert(&mut t, 0x9_0000_0000, 1162 << 20, 2);
        insert(&mut t, 0x9_48a0_0000, 1277 << 20, 3);
        insert(&mut t, 0x9_9871_0000, 0x10000, 0);
        let find = |t: &Table, at: u64| {
            let i = t.regions.partition_point(|&(s, _, _)| s <= at);
            i.checked_sub(1).map(|i| t.regions[i]).filter(|&(s, e, _)| s <= at && at < e).map(|r| r.2 as usize)
        };
        assert_eq!(find(&t, 0x9_0000_1000), Some(0));
        assert_eq!(t.names[0], "x900000000-gfx-coherent");
        assert_eq!(find(&t, 0x9_48a0_0000), Some(1));
        assert_eq!(t.names[1], "x948a00000-gfx-wc");
        assert_eq!(find(&t, 0x9_9871_8000), Some(BIG_ROWS), "small: the kind's shared row");
        assert_eq!(t.names[BIG_ROWS], "small-cpu");
        assert_eq!(find(&t, 0x8_ffff_ffff), None);
        assert_eq!(find(&t, 0x9_9872_0000), None, "the end is outside");
        // Declared again over part of the first: the old one goes.
        insert(&mut t, 0x9_0000_0000, 0x1000, 0);
        assert_eq!(find(&t, 0x9_0000_2000), None);
        assert_eq!(find(&t, 0x9_0000_0000), Some(BIG_ROWS));
    }
}
