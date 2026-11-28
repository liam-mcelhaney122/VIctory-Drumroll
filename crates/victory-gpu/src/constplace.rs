//! A table's constant buffer bound where the title wrote it (`VICTORY_CONSTANTS_IN_PLACE=1`; off
//! by default; acts only with the redirect, `VICTORY_OWN_BUFFER_REDIRECT=1`).
//!
//! Under the redirect (`crate::ownbuf`, `re_notes/ownbuffer.md` 27) the title's graphics
//! reservation lies on the mapping of a buffer of ours in card memory, `B`: a byte the title's
//! processor stores there is in card memory, at `B`'s card address plus the byte's offset. The
//! title's frame allocator, which holds the constants of nearly every draw, lies there. So a
//! constant buffer a draw's table names in that memory needs no copy and no fill: the root view
//! is bound at the card address of its first byte ([`decide`]), and nothing is kept for it (`B`
//! stands for good).
//!
//! Which view can name it. A root view is an address on the card; the debug layer validates of
//! it (Direct3D 12 documentation, "Indirect Drawing", of the addresses of root views; found by a
//! search of learn.microsoft.com on 2026-11-28, the page not read in full here): a constant
//! buffer view's "must be a multiple of 256 bytes", a raw view's "a multiple of 4 bytes", a
//! structured view's a multiple of its stride. `D3D12_CONSTANT_BUFFER_DATA_PLACEMENT_ALIGNMENT`
//! is 256 in this PC's `d3d12.h` (read). The title's constants lie on 16 bytes
//! (`re_notes/rootcb.md` 1; run 23 counted 102 of 1,022 pool constants a frame on 256). So only
//! a translation that reads a table's constant buffer as raw bytes can be bound in place:
//! `VICTORY_ROOT_CONSTANTS=2`, or the fixed layouts' `VICTORY_TITLE_ROOTS_CBV=1`; the two are one
//! lowering (`victory_shader::emit::table_constants_form` 2) and one bind
//! (`crate::draw::State::table_constant`), so the switch serves both. With form 1 nothing can be
//! bound in place, and the line says so (`the translation's form`).
//!
//! What it costs on the card (measured, `re_notes/rootlayout.md` 13.5 and `re_notes/rootcb.md` 7):
//! a raw read is not folded as a constant buffer's is (32 reads of one place 3.3-3.6 ms against
//! 0.72 ms for 268 million threads); by the replay of one frame form 2 costs the card what the
//! heap's constant buffers cost and form 1 about 1 ms a frame less.
//!
//! What stays a copy is counted by where its bytes lie ([`Region`]) and why ([`Why`]), root
//! views and the table of views apart, with the copies made, their bytes, and how many of
//! those bytes the programs read at most (a copy is as long as the title's view says the
//! buffer is; a program read through a root view reads `TableCbv::bytes` of it at most): the
//! line `constants in place per frame` is the table of what is left.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// `B` as far as a bind needs it: the title memory it is (the pool's start, where the fourth
/// and the fifth placeholder begin, the end) and the card's address of the first byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Buffer {
    pub(crate) start: u64,
    pub(crate) p4: u64,
    pub(crate) p5: u64,
    pub(crate) end: u64,
    pub(crate) gpu: u64,
}

/// Where a constant buffer's bytes lie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Region {
    /// `B`: the pool of the frame allocator's blocks.
    Pool,
    /// `B`: the fourth placeholder.
    Fourth,
    /// `B`: the fifth placeholder.
    Fifth,
    /// The tiled heap's processor side, and its card side (`crate::ownres::side_of`: known
    /// only while owned resources work).
    TilesProcessor,
    TilesCard,
    /// Title memory below 4 GiB, by its top four bits (`0x9.......` is band 9).
    Band(u8),
    /// At or above 4 GiB and not `B` (the reservation's first two parts among it).
    High,
}

const REGIONS: usize = 22;
const BANDS: [&str; 16] = [
    "0x0.......", "0x1.......", "0x2.......", "0x3.......", "0x4.......", "0x5.......", "0x6.......", "0x7.......", "0x8.......", "0x9.......",
    "0xa.......", "0xb.......", "0xc.......", "0xd.......", "0xe.......", "0xf.......",
];

impl Region {
    fn index(self) -> usize {
        match self {
            Region::Pool => 0,
            Region::Fourth => 1,
            Region::Fifth => 2,
            Region::TilesProcessor => 3,
            Region::TilesCard => 4,
            Region::Band(b) => 5 + usize::from(b & 15),
            Region::High => 21,
        }
    }

    fn name(index: usize) -> &'static str {
        match index {
            0 => "the pool",
            1 => "the fourth placeholder",
            2 => "the fifth placeholder",
            3 => "the tiled heap's processor side",
            4 => "the tiled heap's card side",
            5..=20 => BANDS[index - 5],
            _ => "above 4 GiB, not the buffer",
        }
    }
}

/// Where the byte at `address` lies: in `b` by its part, else on a side of the tiled heap
/// (`side`: 1 the processor's, 2 the card's, 0 neither or not known), else by its address.
pub(crate) fn region(b: Option<&Buffer>, side: u8, address: u64) -> Region {
    if let Some(b) = b
        && address >= b.start
        && address < b.end
    {
        return if address >= b.p5 {
            Region::Fifth
        } else if address >= b.p4 {
            Region::Fourth
        } else {
            Region::Pool
        };
    }
    match side {
        1 => Region::TilesProcessor,
        2 => Region::TilesCard,
        _ if address < 1 << 32 => Region::Band((address >> 28) as u8),
        _ => Region::High,
    }
}

/// Why a constant buffer is not bound in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
    /// No constant buffer in the table there: the copy is zeros.
    Empty,
    /// The translation reads it through a constant buffer view (form 1), whose address must
    /// lie on 256 bytes.
    Form,
    /// Its bytes do not lie wholly in `B` (or there is no `B`).
    Elsewhere,
    /// The program reads further than the title's view says the buffer is long: the copy has
    /// zeros there, the memory behind the title's bytes has not.
    Past,
    /// In `B`, at a card address off 4 bytes.
    Off4,
}

const WHYS: usize = 5;
const WHY_NAMES: [&str; WHYS] = ["no constant buffer there", "the translation's form (a constant buffer view: 256 bytes)", "elsewhere", "read past the title's view", "off 4 bytes"];

/// Where a root view of a table's constant buffer is bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// At this address of the card's: the title's own bytes in `B`. Nothing is copied, no fill
    /// is queued, nothing is kept.
    Card(u64),
    /// At a copy made for the list, as before.
    Copy(Why),
}

/// Where the root view of the `size` bytes of title memory at `address` (the title's view of a
/// constant buffer), of which the program reads `reads`, is bound: in `b` at the card address
/// of its first byte if the translation reads raw bytes (`raw`), all of the view lies in `b`,
/// the program stays inside the view and the address is on 4 bytes.
pub(crate) fn decide(b: Option<&Buffer>, address: u64, size: u32, reads: u32, raw: bool) -> Place {
    if size == 0 {
        return Place::Copy(Why::Empty);
    }
    if !raw {
        return Place::Copy(Why::Form);
    }
    let Some(at) = b.and_then(|b| crate::rootlayout::within((b.start, b.end - b.start, b.gpu), address, u64::from(size))) else {
        return Place::Copy(Why::Elsewhere);
    };
    if reads > size {
        return Place::Copy(Why::Past);
    }
    if !at.is_multiple_of(4) {
        return Place::Copy(Why::Off4);
    }
    Place::Card(at)
}

/// `B`, once it is made (asked for once; `B` stands for good). `address`, `size`: what is
/// being bound, which lets the owned buffer make `B` if it has not yet.
pub(crate) fn buffer(address: u64, size: u64) -> Option<&'static Buffer> {
    static B: OnceLock<Buffer> = OnceLock::new();
    if let Some(b) = B.get() {
        return Some(b);
    }
    if !crate::ownbuf::on() {
        return None;
    }
    let extent = match crate::ownbuf::extent() {
        Some(extent) => extent,
        None => {
            crate::ownbuf::lookup(address, size)?;
            crate::ownbuf::extent()?
        }
    };
    let copy = crate::ownbuf::lookup(extent.start, 1)?;
    Some(B.get_or_init(|| {
        let b = Buffer { start: extent.start, p4: extent.p4, p5: extent.p5, end: extent.end, gpu: copy.gpu(extent.start) };
        tracing::info!(
            start = format_args!("{:#x}", b.start),
            bytes = b.end - b.start,
            redirected = crate::ownbuf::redirected(),
            "constant buffers of tables: the owned buffer is there; a raw root view of bytes in it can be bound in it (VICTORY_CONSTANTS_IN_PLACE with the redirect, VICTORY_TITLE_ROOTS_CBV_OWN without)"
        );
        b
    }))
}

/// `B` itself and the offset in it of the `size` bytes at `address`, for a view written into
/// a slot (the table of views, `crate::draw::State::table_constants_rest`); `None` as
/// [`decide`] says, or without the switch.
pub(crate) fn slot_source(address: u64, size: u32, reads: u32, raw: bool) -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Resource, u64)> {
    if !on() {
        return None;
    }
    let b = buffer(address, u64::from(size))?;
    let Place::Card(_) = decide(Some(b), address, size, reads, raw) else {
        return None;
    };
    // (`HostHeap::raw_at` asks for an offset on 16 bytes: its own rule, taken as it stands.
    // The title's constants lie on 16 bytes.)
    let offset = address - b.start;
    if !offset.is_multiple_of(16) {
        return None;
    }
    let copy = crate::ownbuf::lookup(address, u64::from(size))?;
    Some((copy.buffer.clone(), offset))
}

/// Whether the switch was asked for (`VICTORY_CONSTANTS_IN_PLACE`, or `VICTORY_AB` naming it):
/// the counts run, whatever else is missing. Says once what is missing.
pub(crate) fn asked() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| {
        let named = std::env::var("VICTORY_AB").is_ok_and(|v| v.split([',', '+']).any(|s| s.trim() == "VICTORY_CONSTANTS_IN_PLACE"));
        let asked = crate::switch::on("VICTORY_CONSTANTS_IN_PLACE") || named;
        if asked {
            let raw = victory_shader::emit::table_constants_raw() || crate::rootlayout::table_views();
            if !crate::ownbuf::redirect_mapped() {
                tracing::warn!(
                    "VICTORY_CONSTANTS_IN_PLACE needs VICTORY_OWN_BUFFER_REDIRECT=1 (the title's reservation on the mapping of a buffer of ours): nothing is bound in place; the counts by region run"
                );
            } else if !raw {
                tracing::warn!(
                    "VICTORY_CONSTANTS_IN_PLACE needs a translation that reads tables' constant buffers as raw bytes (VICTORY_ROOT_CONSTANTS=2, or VICTORY_TITLE_ROOTS=1 with VICTORY_TITLE_ROOTS_CBV=1): a constant buffer view's address must lie on 256 bytes and the title's lie on 16; nothing is bound in place; the counts by region run"
                );
            } else {
                tracing::warn!(
                    "constants in place (VICTORY_CONSTANTS_IN_PLACE): a table's constant buffer whose bytes lie in the title's graphics buffer on the card's mapping is bound at the card address of its first byte; nothing is copied or filled for it"
                );
            }
        }
        asked
    })
}

/// Whether binds go in place now: the switch (with `VICTORY_AB` on and off while the title
/// runs), and the title's buffer on `B`'s mapping.
pub(crate) fn on() -> bool {
    asked() && crate::opted!("VICTORY_CONSTANTS_IN_PLACE") && crate::ownbuf::redirected()
}

// ---- Counts ----------------------------------------------------------------------------------

/// A count's place: root views bound in place by part (binds, bytes named); copies by region
/// and by the kind of bind (0 a root view, 1 the table of views) as binds, copies made, bytes
/// copied, bytes of them the programs read at most; reasons.
const IN_PLACE: usize = 0;
const COPIES: usize = IN_PLACE + 3 * 2;
/// The counts of a region and kind.
const EACH: usize = 4;
const REASONS: usize = COPIES + REGIONS * 2 * EACH;
const COUNTS: usize = REASONS + WHYS;

static COUNTED: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

thread_local! {
    static LOCAL: [Cell<u64>; COUNTS] = const { [const { Cell::new(0) }; COUNTS] };
    static ASKS: Cell<u32> = const { Cell::new(0) };
}

fn add(at: usize, n: u64) {
    LOCAL.with(|l| l[at].set(l[at].get() + n));
}

/// Hands a thread's counts over every 1,024 binds.
fn bind_counted() {
    let asks = ASKS.get() + 1;
    if asks < 1024 {
        ASKS.set(asks);
        return;
    }
    ASKS.set(0);
    LOCAL.with(|l| {
        for (total, mine) in COUNTED.iter().zip(l) {
            let n = mine.replace(0);
            if n != 0 {
                total.fetch_add(n, Relaxed);
            }
        }
    });
}

fn side_of(address: u64) -> u8 {
    crate::ownres::side_of(address as usize)
}

/// A root view (or with `table` a slot of the table of views) was bound in `B` at the title's
/// `size` bytes at `address`.
pub(crate) fn bound(address: u64, size: u32) {
    if !asked() {
        return;
    }
    let part = region(buffer(address, u64::from(size)), 0, address).index().min(2);
    add(IN_PLACE + part * 2, 1);
    add(IN_PLACE + part * 2 + 1, u64::from(size));
    bind_counted();
}

/// A bind of the title's `size` bytes at `address`, of which the program reads `reads`, took
/// a copy (`fresh`: made for this bind, `bytes` copied; else one the list had): a root view,
/// or with `table` a slot of the table of views.
pub(crate) fn copied(address: u64, size: u32, reads: u32, raw: bool, table: bool, fresh: bool) {
    if !asked() {
        return;
    }
    let b = buffer(address, u64::from(size));
    // (A view in the table of views is read at offsets the program computes: all of it.)
    let read = if table { size } else { size.min(reads) };
    let count = |at: usize| {
        add(at, 1);
        if fresh {
            add(at + 1, 1);
            add(at + 2, u64::from(size));
            add(at + 3, u64::from(read));
        }
    };
    let Place::Copy(why) = decide(b, address, size, reads, raw) else {
        // (In `B` and bindable, but the switch is off now, or `B` came a moment ago.)
        count(COPIES + (region(b, 0, address).index() * 2 + usize::from(table)) * EACH);
        bind_counted();
        return;
    };
    add(REASONS + why as usize, 1);
    if why != Why::Empty {
        count(COPIES + (region(b, side_of(address), address).index() * 2 + usize::from(table)) * EACH);
    }
    bind_counted();
}

/// The copies' part of the line from the counts `c` (a frame): by region, root views and the
/// table of views apart, as `binds/copies made/KB copied/KB of them the programs read at
/// most`; regions without a bind left out.
pub(crate) fn copies_text(c: &[f64]) -> String {
    let mut out = Vec::new();
    for r in 0..REGIONS {
        let at = |table: usize, k: usize| c[COPIES + (r * 2 + table) * EACH + k];
        if at(0, 0) + at(1, 0) == 0.0 {
            continue;
        }
        let one = |table: usize| format!("{:.0}/{:.0}/{:.1}/{:.1}", at(table, 0), at(table, 1), at(table, 2) / 1024.0, at(table, 3) / 1024.0);
        out.push(format!("{}: root views {}, table of views {}", Region::name(r), one(0), one(1)));
    }
    if out.is_empty() { "none".to_owned() } else { out.join("; ") }
}

/// With the frame lines: constants in place over `frames`.
pub(crate) fn line(frames: f64) {
    if !asked() {
        return;
    }
    let c: Vec<f64> = COUNTED.iter().map(|t| t.swap(0, Relaxed) as f64 / frames.max(1e-9)).collect();
    let part = |p: usize, k: usize| c[IN_PLACE + p * 2 + k];
    let binds: f64 = (0..3).map(|p| part(p, 0)).sum();
    let named: f64 = (0..3).map(|p| part(p, 1)).sum();
    let copies = |k: usize| -> f64 { (0..REGIONS * 2).map(|i| c[COPIES + i * EACH + k]).sum() };
    let reasons: Vec<String> = (0..WHYS).filter(|&w| c[REASONS + w] != 0.0).map(|w| format!("{} {:.0}", WHY_NAMES[w], c[REASONS + w])).collect();
    tracing::info!(
        "constants in place per frame (VICTORY_CONSTANTS_IN_PLACE now {}): {:.0} views bound in the buffer where the title wrote them ({:.0} in the pool, {:.0} in the fourth \
         placeholder, {:.0} in the fifth; {:.1} KB named, none copied, no fill); left as copies: {:.0} binds, {:.0} copies made, {:.1} KB copied, {:.1} KB of them read by the programs at most; by where the bytes lie \
         (binds/copies made/KB copied/KB read at most): [{}]; why not in place: [{}]",
        if on() { "on" } else if crate::ownbuf::redirected() { "off" } else { "off: no redirect" },
        binds,
        part(0, 0),
        part(1, 0),
        part(2, 0),
        named / 1024.0,
        copies(0),
        copies(1),
        copies(2) / 1024.0,
        copies(3) / 1024.0,
        copies_text(&c),
        reasons.join(", "),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A buffer as the redirect gives it: above 4 GiB, the pool, then the two placeholders.
    fn b() -> Buffer {
        Buffer { start: 0x169_cf04_0000, p4: 0x169_d0b4_0000, p5: 0x169_d2b4_0000, end: 0x169_d9e4_0000, gpu: 0x7_1000_0000 }
    }

    /// The switch's rule: a constant buffer in the redirected buffer is bound at the card
    /// address of its first byte (the decision is the whole of the in-place path: the caller
    /// returns that address before any copy or fill is asked for); anything else is a copy,
    /// with its reason.
    #[test]
    fn a_constant_buffer_in_the_buffer_is_bound_at_the_card_address_of_its_first_byte() {
        let b = b();
        // In each part, on 16 bytes and not on 256: the card's address of that byte.
        for (address, part) in [(b.start + 0x350, Region::Pool), (b.p4 + 0x1_2350, Region::Fourth), (b.p5 + 0x54a_ee80, Region::Fifth)] {
            assert_eq!(decide(Some(&b), address, 0x120, 0x120, true), Place::Card(b.gpu + (address - b.start)));
            assert_eq!(region(Some(&b), 0, address), part);
            assert_ne!((b.gpu + (address - b.start)) % 256, 0);
        }
        // The buffer's first and last bytes.
        assert_eq!(decide(Some(&b), b.start, 16, 16, true), Place::Card(b.gpu));
        assert_eq!(decide(Some(&b), b.end - 64, 64, 48, true), Place::Card(b.gpu + (b.end - b.start) - 64));
        // Across its end, across its start, before it: elsewhere.
        assert_eq!(decide(Some(&b), b.end - 64, 80, 16, true), Place::Copy(Why::Elsewhere));
        assert_eq!(decide(Some(&b), b.start - 16, 64, 16, true), Place::Copy(Why::Elsewhere));
        assert_eq!(decide(Some(&b), 0x9123_4560, 64, 64, true), Place::Copy(Why::Elsewhere));
        assert_eq!(decide(Some(&b), u64::MAX - 8, 64, 64, true), Place::Copy(Why::Elsewhere));
        // No buffer (no redirect, or not made yet): elsewhere.
        assert_eq!(decide(None, b.start + 0x350, 0x120, 0x120, true), Place::Copy(Why::Elsewhere));
        // A constant buffer view cannot name it (form 1), wherever it lies.
        assert_eq!(decide(Some(&b), b.start + 0x350, 0x120, 0x120, false), Place::Copy(Why::Form));
        assert_eq!(decide(Some(&b), b.start + 0x400, 0x100, 0x100, false), Place::Copy(Why::Form));
        // The program reads past the title's view: the copy's zeros are wanted.
        assert_eq!(decide(Some(&b), b.start + 0x350, 0x120, 0x130, true), Place::Copy(Why::Past));
        // Off 4 bytes; no constant buffer there.
        assert_eq!(decide(Some(&b), b.start + 0x352, 0x120, 0x120, true), Place::Copy(Why::Off4));
        assert_eq!(decide(Some(&b), 0, 0, 16, true), Place::Copy(Why::Empty));
        assert_eq!(decide(Some(&b), b.start + 0x350, 0, 16, true), Place::Copy(Why::Empty));
    }

    #[test]
    fn what_is_left_is_told_by_where_its_bytes_lie() {
        let b = b();
        assert_eq!(region(Some(&b), 0, b.start), Region::Pool);
        assert_eq!(region(Some(&b), 0, b.p4 - 1), Region::Pool);
        assert_eq!(region(Some(&b), 0, b.p4), Region::Fourth);
        assert_eq!(region(Some(&b), 0, b.p5), Region::Fifth);
        assert_eq!(region(Some(&b), 0, b.end - 1), Region::Fifth);
        // The buffer comes first: a side of the tiled heap is asked only outside it.
        assert_eq!(region(Some(&b), 1, b.start + 16), Region::Pool);
        // Outside it: the tiled heap's sides where known, else the address.
        assert_eq!(region(Some(&b), 1, 0x4_2000_0000), Region::TilesProcessor);
        assert_eq!(region(Some(&b), 2, 0x9000_0000), Region::TilesCard);
        assert_eq!(region(Some(&b), 0, 0x9123_4560), Region::Band(9));
        assert_eq!(region(Some(&b), 0, 0xa000_0000), Region::Band(10));
        assert_eq!(region(Some(&b), 0, 0xffff_fff0), Region::Band(15));
        assert_eq!(region(Some(&b), 0, 0x1000), Region::Band(0));
        assert_eq!(region(Some(&b), 0, b.end), Region::High);
        assert_eq!(region(Some(&b), 0, b.start - 0xb0_0000), Region::High, "the reservation's first two parts");
        assert_eq!(region(None, 0, b.start + 16), Region::High, "without the buffer its memory is only an address");
        // Every region has a place of its own in the counts and a name.
        let all: Vec<Region> = [Region::Pool, Region::Fourth, Region::Fifth, Region::TilesProcessor, Region::TilesCard, Region::High]
            .into_iter()
            .chain((0..16).map(Region::Band))
            .collect();
        let mut seen = std::collections::HashSet::new();
        for r in &all {
            assert!(r.index() < REGIONS && seen.insert(r.index()), "{r:?}");
        }
        assert_eq!(seen.len(), REGIONS);
        assert_eq!(Region::name(Region::Band(9).index()), "0x9.......");
        assert_eq!(Region::name(Region::High.index()), "above 4 GiB, not the buffer");
    }

    #[test]
    fn the_line_lists_the_copies_by_region_and_kind() {
        let mut c = vec![0.0; COUNTS];
        assert_eq!(copies_text(&c), "none");
        let at = |r: Region, table: usize| COPIES + (r.index() * 2 + table) * EACH;
        c[at(Region::Band(9), 0)] = 1200.0;
        c[at(Region::Band(9), 0) + 1] = 800.0;
        c[at(Region::Band(9), 0) + 2] = 8192.0 * 1024.0;
        c[at(Region::Band(9), 0) + 3] = 256.5 * 1024.0;
        c[at(Region::Fifth, 1)] = 40.0;
        c[at(Region::Fifth, 1) + 1] = 40.0;
        c[at(Region::Fifth, 1) + 2] = 20.0 * 1024.0;
        c[at(Region::Fifth, 1) + 3] = 20.0 * 1024.0;
        assert_eq!(
            copies_text(&c),
            "the fifth placeholder: root views 0/0/0.0/0.0, table of views 40/40/20.0/20.0; 0x9.......: root views 1200/800/8192.0/256.5, table of views 0/0/0.0/0.0"
        );
        assert_eq!(COUNTS, 6 + REGIONS * 2 * EACH + WHYS);
    }

    /// Without the switch nothing is asked of anyone: no counts, no bind in place.
    #[test]
    fn without_the_switch_nothing_goes_in_place() {
        assert!(!asked());
        assert!(!on());
        assert!(slot_source(0x169_cf04_0350, 0x120, 0x120, true).is_none());
    }
}
