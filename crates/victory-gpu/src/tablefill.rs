//! Descriptor tables learnt of where the title fills them
//! (`VICTORY_TABLE_FILL`; off by default).
//!
//! The title takes a new table from its frame allocator whenever a binding
//! of the table's class changed, fills it with one call, and never writes it
//! again before the allocator's block comes round, which is after the card
//! has run the lists recorded from it (`re_notes/tablefill.md`, from
//! `re_notes/rootcb.md` and `alloc.md`). `victory_loader::table_fill` makes
//! that call tell [`filled`] what it filled: the layer notes the table there,
//! once, while its records are still in the processor's cache: how many
//! slots, and a number that stands for its views (its records, a constant
//! buffer's counting only as "a constant buffer here": with
//! `VICTORY_ROOT_CONSTANTS` those are root views, not read from the table).
//!
//! A draw that binds such a table then needs neither its records read nor
//! hashed to know it ([`note`]), and a list that already brought a table of
//! the same views up to date, at the same epoch, for the same reader, binds
//! that table's slots for it and does nothing else
//! (`crate::draw::State::tables`). What is still done per bind is what the
//! fill cannot know: which list binds it, what that list made readable
//! already, and whether its epoch moved since (a texture changed state, the
//! list wrote title memory).
//!
//! The patch is installed when the switch is set at start (any value, or named
//! in `VICTORY_AB`); whether draws use the notes is [`used`], which `VICTORY_AB`
//! turns on and off inside a run. With the patch absent, or port 2's heap not
//! adopted, nothing is noted and every draw goes the old way.
//!
//! Correctness first: a note is taken only for a table that starts at a
//! slot of the heap port 2 adopted, lies in it whole, and whose first record
//! is still the one noted (a check of 32 bits); a table bound from outside the
//! fill (`+0x4fa8620`, the title's persistent table objects) has no note of
//! its own and goes the old way, unless a note left at its address by an
//! earlier fill also matches its first record (assumed rare; the census,
//! `VICTORY_TABLE_FILL_CENSUS=1`, hashes every noted table again at every
//! bind and counts those that differ).

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};

/// Whether the patch is asked for (at start): for itself, or for the draw
/// census (`crate::drawcensus`), which it tells too.
pub fn wanted() -> bool {
    own_wanted() || crate::drawcensus::wanted() || crate::bindholders::wanted() || crate::tablesfill::wanted()
}

/// Whether the table fill itself is asked for (at start).
fn own_wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var_os("VICTORY_TABLE_FILL").is_some()
            || std::env::var("VICTORY_AB").is_ok_and(|ab| ab.split([',', '+']).any(|s| s.trim() == "VICTORY_TABLE_FILL"))
    })
}

/// Whether draws use the notes (with `VICTORY_AB` on and off in a run).
pub(crate) fn used() -> bool {
    WORKING.load(Relaxed) && crate::opted!("VICTORY_TABLE_FILL")
}

/// Whether every bind of a noted table checks the note against its records.
pub(crate) fn census() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_TABLE_FILL_CENSUS"))
}

static WORKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static IMAGE: AtomicUsize = AtomicUsize::new(0);

/// Told by the launcher: `patched` of the title's three filler calls tell
/// [`filled`], in the image at `base`. The notes are used only with all three
/// (a table of a call not patched would keep an older table's note).
pub fn hooked(base: usize, patched: usize, of: usize) {
    IMAGE.store(base, Relaxed);
    let all = patched == of && patched > 0;
    WORKING.store(all, Relaxed);
    crate::bindholders::hooked(all);
    crate::tablesfill::fills_hooked(all);
    if own_wanted() {
        if all {
            tracing::info!(patched, "table fill: the title's table filler tells the layer what it filled (VICTORY_TABLE_FILL)");
        } else {
            tracing::warn!(patched, of, "table fill: not working, not every call of the title's table filler is as expected");
        }
    }
}

/// The title's image base (0 until hooked).
pub(crate) fn image() -> usize {
    IMAGE.load(Relaxed)
}

/// Whether the second filler's calls are to be patched too (at start): for
/// `crate::bindholders`' runs of the tables given from outside.
pub fn outside_wanted() -> bool {
    crate::bindholders::wanted()
}

/// Told by the launcher: whether all calls of the second filler tell
/// [`filled`] (kind 2), all or none.
pub fn outside_hooked(all: bool) {
    crate::bindholders::outside_hooked(all);
}

/// Where the hook is, for `victory_loader::table_fill::apply`.
pub fn hook() -> usize {
    filled as *const () as usize
}

/// A 64-bit number for a run of records ([`fold_record`] each, in order).
#[derive(Default, Clone, Copy)]
pub(crate) struct Views(pub(crate) u64);

impl Views {
    pub(crate) fn add(&mut self, k: u32, words: [u32; 3]) {
        // A constant buffer's view counts as "one here", whatever it shows.
        let words = if crate::descriptor::constant_record(words).is_some() { [k, u32::MAX, 0] } else { words };
        self.0 = fold_record(self.0, words);
    }
}

/// Two multiplications a record, as `crate::draw`'s record hash.
pub(crate) fn fold_record(h: u64, [a, b, c]: [u32; 3]) -> u64 {
    let fold = |x: u64, y: u64| {
        let p = u128::from(x) * u128::from(y);
        p as u64 ^ (p >> 64) as u64
    };
    let words = u64::from(a) << 32 | u64::from(b);
    let first = fold(h ^ words ^ 0x2d35_8dcc_aa6c_78a5, 0x8bb8_4b93_962e_acc9 ^ u64::from(c));
    fold(first ^ 0x4b33_a62e_d433_d4a3, 0x4d5a_2da5_1de1_aa47 ^ h.rotate_left(23)) ^ first
}

/// 32 bits that stand for a table's first record.
fn check_of(words: [u32; 3]) -> u32 {
    let h = fold_record(0x9e37_79b9_7f4a_7c15, words);
    (h ^ h >> 32) as u32 | 1
}

/// What is noted of a table: its slots and its views.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Note {
    pub(crate) slots: u32,
    pub(crate) views: u64,
}

/// The second word of a note: slots (16 bits), the check (32 bits). 0: none.
fn packed(slots: u32, check: u32) -> u64 {
    u64::from(slots) << 48 | u64::from(check)
}

fn unpacked(word: u64) -> (u32, u32) {
    ((word >> 48) as u32, word as u32)
}

/// The notes: two words for each slot of the heap port 2 adopted.
struct Notes {
    start: u64,
    count: u32,
    words: &'static [[AtomicU64; 2]],
}

static NOTES: std::sync::OnceLock<Option<Notes>> = std::sync::OnceLock::new();

/// The notes, once port 2 has adopted its heap.
fn notes() -> Option<&'static Notes> {
    if let Some(notes) = NOTES.get() {
        return notes.as_ref();
    }
    let (start, len) = crate::port_descriptors::marked_heap()?;
    NOTES
        .get_or_init(|| {
            let count = u32::try_from(len / 32).ok()?;
            // (Never freed: a fill may be noting while anything goes; 16
            // bytes a slot, 20 MB for the title's 1,245,184.)
            let words: &'static [[AtomicU64; 2]] = Box::leak((0..count).map(|_| [AtomicU64::new(0), AtomicU64::new(0)]).collect());
            tracing::info!(start = format_args!("{start:#x}"), count, "table fill: tables are noted in the title's view heap");
            Some(Notes { start, count, words })
        })
        .as_ref()
}

/// The most slots of a noted table (the title's largest seen: 185).
const MOST: u32 = 1024;

/// Counters: per kind fills, slots; fills not noted; and at binds: noted,
/// not noted, check failed, too short, rewritten (census).
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Count {
    Graphics,
    Compute,
    Slots,
    Outside,
    Found,
    Missing,
    Stale,
    Short,
    Rewritten,
    /// A table taken for one the list brought up to date (another place,
    /// or the same again).
    Redirected,
    Same,
    /// Brought up to date, and noted for later tables.
    Learnt,
    /// A table made afresh known by its note.
    FreshKeyed,
    Cycles,
}

const COUNTS: usize = 14;
static SUMS: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

thread_local! {
    static OWN: std::cell::Cell<([u64; COUNTS], u32)> = const { std::cell::Cell::new(([0; COUNTS], 0)) };
}

pub(crate) fn count(what: Count, n: u64) {
    OWN.with(|own| {
        let (mut sums, mut laps) = own.get();
        sums[what as usize] += n;
        laps += 1;
        if laps >= 512 {
            for (sum, n) in SUMS.iter().zip(sums) {
                if n != 0 {
                    sum.fetch_add(n, Relaxed);
                }
            }
            (sums, laps) = ([0; COUNTS], 0);
        }
        own.set((sums, laps));
    });
}

/// The title's descriptor size, read from its image when the first table is
/// filled (`[image+0x75e7000]`, set by the title itself): the notes assume 32.
pub(crate) fn descriptor_size_ok() -> bool {
    static OK: AtomicU32 = AtomicU32::new(0);
    match OK.load(Relaxed) {
        1 => true,
        2 => false,
        _ => {
            let base = IMAGE.load(Relaxed);
            // SAFETY: a dword of the mapped image's data.
            let size = if base == 0 { 0 } else { unsafe { ((base + 0x75e_7000) as *const u32).read_volatile() } };
            if size == 0 {
                // (Not set yet: asked again.)
                return false;
            }
            let ok = size == 32;
            OK.store(if ok { 1 } else { 2 }, Relaxed);
            if !ok {
                tracing::warn!(size, "table fill: the title's descriptor size is not 32 bytes; nothing is noted");
            }
            ok
        }
    }
}

/// The title has filled the table at `table` by the layout at `layout`
/// (graphics: `kind` 0, compute: 1). Called on the title's thread, right
/// after the filler returned.
extern "system" fn filled(table: u64, layout: u64, context: u64, kind: u32) {
    // The second filler (`victory_loader::table_fill::OUTSIDE_SITES`): its
    // call passes the context and the object (`layout` here).
    if kind == 2 {
        crate::bindholders::filled_outside(layout, context);
        return;
    }
    let began = census().then(cycles);
    if own_wanted() {
        note_now(table, layout, kind);
    }
    // (First: the host table is written while the title's records are still
    // in the processor's cache.)
    crate::tablesfill::filled(table, layout, kind);
    crate::drawcensus::filled(table, layout, context, kind);
    crate::bindholders::filled(table, layout, context, kind);
    if let Some(began) = began {
        count(Count::Cycles, cycles().wrapping_sub(began));
    }
}

fn note_now(table: u64, layout: u64, kind: u32) {
    count(if kind == 0 { Count::Graphics } else { Count::Compute }, 1);
    if !WORKING.load(Relaxed) || layout == 0 || !descriptor_size_ok() {
        return;
    }
    let Some(notes) = notes() else {
        return;
    };
    // SAFETY: the title's table layout, whose word at +8 the title has just
    // read for the allocation (`+0x248c3f4`).
    let slots = u32::from(unsafe { ((layout + 8) as *const u16).read_unaligned() });
    // SAFETY: the table the title has just filled, `slots` records of 32
    // bytes in its heap (checked there).
    if unsafe { note_into(notes, table, slots) } {
        count(Count::Slots, u64::from(slots));
    } else {
        count(Count::Outside, 1);
    }
}

/// Notes the table of `slots` records at `table` in `notes`: whether it lies
/// in their heap whole, on a slot.
///
/// # Safety
/// If it lies in the heap, its `slots` records can be read.
unsafe fn note_into(notes: &Notes, table: u64, slots: u32) -> bool {
    let at = table.wrapping_sub(notes.start);
    let first = at / 32;
    if slots == 0 || slots > MOST || at % 32 != 0 || first + u64::from(slots) > u64::from(notes.count) {
        return false;
    }
    let mut views = Views::default();
    let mut check = 0;
    for k in 0..slots {
        crate::tablereads::read(crate::tablereads::Site::TableFill, table + u64::from(k) * 32, 12);
        // SAFETY: a slot of the table the title has just filled, in its heap.
        let words = crate::ownbuf::record_words(table + u64::from(k) * 32);
        if k == 0 {
            check = check_of(words);
        }
        views.add(k, words);
    }
    let cell = &notes.words[first as usize];
    // (The second word last and with release: a reader that finds it finds
    // the first.)
    cell[1].store(0, Relaxed);
    cell[0].store(views.0, Relaxed);
    cell[1].store(packed(slots, check), Release);
    true
}

/// The note of the table at `table` (heap slot `index` of the heap at
/// `start`), if its first record is still the one noted.
pub(crate) fn note(start: u64, index: u32, table: u64) -> Option<Note> {
    // SAFETY: a table of a bound heap, in title memory.
    unsafe { note_from(notes()?, start, index, table) }
}

/// [`note`] in `notes`.
///
/// # Safety
/// `table` is slot `index` of the heap at `start`, whose records up to the
/// noted slots can be read if it is `notes`' heap.
unsafe fn note_from(notes: &Notes, start: u64, index: u32, table: u64) -> Option<Note> {
    if notes.start != start || index >= notes.count {
        return None;
    }
    let cell = &notes.words[index as usize];
    let (slots, check) = unpacked(cell[1].load(Acquire));
    if slots == 0 {
        count(Count::Missing, 1);
        return None;
    }
    let views = cell[0].load(Relaxed);
    crate::tablereads::read(crate::tablereads::Site::TableFill, table, 12);
    // SAFETY: a slot of a bound heap, in title memory.
    let first = crate::ownbuf::record_words(table);
    if check_of(first) != check {
        count(Count::Stale, 1);
        return None;
    }
    let note = Note { slots, views };
    if census() {
        let mut again = Views::default();
        for k in 0..slots {
            // SAFETY: as above, the table's slots.
            let words = crate::ownbuf::record_words(table + u64::from(k) * 32);
            again.add(k, words);
        }
        if again.0 != views {
            count(Count::Rewritten, 1);
            return None;
        }
    }
    count(Count::Found, 1);
    Some(note)
}

fn cycles() -> u64 {
    // SAFETY: every x86-64 processor has it.
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// With the frame line: what was noted and used, per frame over `frames`.
pub(crate) fn line(frames: f64) {
    if !own_wanted() || frames <= 0.0 {
        return;
    }
    OWN.with(|own| {
        let (sums, _) = own.get();
        for (sum, n) in SUMS.iter().zip(sums) {
            sum.fetch_add(n, Relaxed);
        }
        own.set(([0; COUNTS], 0));
    });
    let n: Vec<f64> = SUMS.iter().map(|s| s.swap(0, Relaxed) as f64 / frames).collect();
    let fills = n[Count::Graphics as usize] + n[Count::Compute as usize];
    tracing::info!(
        "table fill per frame (VICTORY_TABLE_FILL now {}): {:.0} tables filled ({:.0} for dispatches), {:.0} slots, {:.0} not noted; \
         binds: {:.0} found by their note, {:.0} without one, {:.0} whose first record changed, {:.0} longer than noted, {:.0} rewritten after the fill (census); \
         {:.0} taken for a table of the same views the list brought up to date ({:.0} of them the same table), {:.0} brought up to date and noted, \
         {:.0} made afresh keyed by their note; {:.3} ms of the title's threads in the hook (census)",
        if used() { "on" } else { "off" },
        fills,
        n[Count::Compute as usize],
        n[Count::Slots as usize],
        n[Count::Outside as usize],
        n[Count::Found as usize],
        n[Count::Missing as usize],
        n[Count::Stale as usize],
        n[Count::Short as usize],
        n[Count::Rewritten as usize],
        n[Count::Redirected as usize],
        n[Count::Same as usize],
        n[Count::Learnt as usize],
        n[Count::FreshKeyed as usize],
        n[Count::Cycles as usize] / per_ms(),
    );
}

/// Counter cycles a millisecond.
fn per_ms() -> f64 {
    static PER: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *PER.get_or_init(|| {
        let (t, c) = (std::time::Instant::now(), cycles());
        std::thread::sleep(std::time::Duration::from_millis(20));
        (cycles().wrapping_sub(c)) as f64 / (t.elapsed().as_secs_f64() * 1000.0)
    })
}

/// What a list knows of the tables it brought up to date, by their views:
/// (views, slots, the group of entries read) → the title's slot of the table
/// that was brought up to date, the list's epoch then, and the readers with
/// whether each read the tested depth target and which of its entries (by
/// their place in the group, 64 at most) were texture views. Cleared with
/// the list's tables.
pub(crate) struct ByViews<R>(std::collections::HashMap<(u64, u32, usize), (u32, u64, Vec<(R, bool, u64)>), std::hash::BuildHasherDefault<crate::host::AddressHash>>);

impl<R> Default for ByViews<R> {
    fn default() -> Self {
        Self(Default::default())
    }
}

impl<R: Copy + PartialEq> ByViews<R> {
    /// The slot of a table of `note`'s views read by `group` that `reader`
    /// brought up to date at `epoch`, and whether it read the tested depth
    /// target, and which of the group's entries were texture views.
    pub(crate) fn ready(&self, note: Note, group: usize, epoch: u64, reader: R) -> Option<(u32, bool, u64)> {
        let (first, at, readers) = self.0.get(&(note.views, note.slots, group))?;
        if *at != epoch {
            return None;
        }
        readers.iter().find(|(r, ..)| *r == reader).map(|&(_, depth, textures)| (*first, depth, textures))
    }

    /// `reader` brought the table at slot `first` up to date at `epoch`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn note(&mut self, note: Note, group: usize, first: u32, epoch: u64, reader: R, depth: bool, textures: u64) {
        let (at_first, at, readers) = self.0.entry((note.views, note.slots, group)).or_insert_with(|| (first, epoch, Vec::new()));
        if *at != epoch {
            (*at_first, *at) = (first, epoch);
            readers.clear();
        }
        if *at_first != first {
            // (Another table of the same views at this epoch: the first one
            // stays the one bound, the readers are its.)
            if readers.iter().any(|(r, ..)| *r == reader) {
                return;
            }
            *at_first = first;
            readers.clear();
        }
        if readers.len() < 16 && !readers.iter().any(|(r, ..)| *r == reader) {
            readers.push((reader, depth, textures));
        }
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: u32 = crate::descriptor::VIEW_TAG;

    #[test]
    fn views_tell_tables_apart_by_their_views_not_their_constant_buffers() {
        let cbv = |at: u32| {
            // A constant buffer view's record, as the title's device makes it
            // (`crate::descriptor` builds them; any one it reads back as one).
            crate::descriptor::constant_words_for_test(u64::from(at) * 256, 256)
        };
        let view = |i: u32| [VIEW, i, 1];
        let hash = |records: &[[u32; 3]]| {
            let mut v = Views::default();
            for (k, r) in records.iter().enumerate() {
                v.add(k as u32, *r);
            }
            v.0
        };
        let a = hash(&[cbv(1), view(5), view(6)]);
        assert_eq!(a, hash(&[cbv(2), view(5), view(6)]), "another constant buffer, the same views");
        assert_ne!(a, hash(&[cbv(1), view(6), view(5)]), "the views in another order");
        assert_ne!(a, hash(&[view(5), cbv(1), view(6)]), "the constant buffer elsewhere");
        assert_ne!(a, hash(&[cbv(1), view(5), view(6), view(7)]), "one more");
        assert_ne!(check_of(view(5)), check_of(view(6)));
        assert_ne!(check_of([0; 3]), 0);
    }

    /// A heap of 64 slots in a test's memory, notes over it, tables noted
    /// and found again as the fill and a draw would.
    #[test]
    fn a_noted_table_is_found_until_its_first_record_changes() {
        let mut heap = vec![[0u32; 8]; 64];
        let start = heap.as_ptr() as u64;
        let words: &'static [[AtomicU64; 2]] = Box::leak((0..64).map(|_| [AtomicU64::new(0), AtomicU64::new(0)]).collect());
        let notes = Notes { start, count: 64, words };
        let put = |heap: &mut Vec<[u32; 8]>, at: usize, words: [u32; 3]| heap[at][..3].copy_from_slice(&words);
        put(&mut heap, 8, [VIEW, 5, 1]);
        put(&mut heap, 9, crate::descriptor::constant_words_for_test(0x1000, 256));
        put(&mut heap, 10, [VIEW, 6, 1]);
        let at = |slot: u64| start + slot * 32;
        // SAFETY: the test's heap, every read inside it.
        unsafe {
            assert!(note_into(&notes, at(8), 3));
            let found = note_from(&notes, start, 8, at(8)).expect("noted");
            assert_eq!(found.slots, 3);
            // Another table of the same views (another constant buffer) has the same number.
            put(&mut heap, 20, [VIEW, 5, 1]);
            put(&mut heap, 21, crate::descriptor::constant_words_for_test(0x2000, 512));
            put(&mut heap, 22, [VIEW, 6, 1]);
            assert!(note_into(&notes, at(20), 3));
            assert_eq!(note_from(&notes, start, 20, at(20)), Some(found));
            // Not noted: a slot no fill started at; another heap.
            assert_eq!(note_from(&notes, start, 9, at(9)), None);
            assert_eq!(note_from(&notes, start + 32, 7, at(8)), None);
            // Its first record written by someone else: not taken.
            put(&mut heap, 8, [VIEW, 7, 1]);
            assert_eq!(note_from(&notes, start, 8, at(8)), None);
            // Outside the heap, past its end, not on a slot, too long: not noted.
            assert!(!note_into(&notes, start - 32, 1));
            assert!(!note_into(&notes, at(62), 3));
            assert!(!note_into(&notes, at(8) + 4, 1));
            assert!(!note_into(&notes, at(0), 0));
        }
    }

    #[test]
    fn a_packed_note_comes_back() {
        assert_eq!(unpacked(packed(185, 0xdead_beef)), (185, 0xdead_beef));
        assert_eq!(unpacked(0), (0, 0));
    }

    #[test]
    fn tables_of_the_same_views_are_one_for_a_reader_at_an_epoch() {
        let mut by = ByViews::<u8>::default();
        let note = Note { slots: 4, views: 77 };
        let other = Note { slots: 4, views: 78 };
        assert_eq!(by.ready(note, 1, 10, 0), None);
        by.note(note, 1, 500, 10, 0, false, 0b10);
        assert_eq!(by.ready(note, 1, 10, 0), Some((500, false, 0b10)));
        assert_eq!(by.ready(note, 1, 10, 1), None, "another reader");
        assert_eq!(by.ready(note, 2, 10, 0), None, "another group of entries");
        assert_eq!(by.ready(other, 1, 10, 0), None, "other views");
        assert_eq!(by.ready(Note { slots: 5, ..note }, 1, 10, 0), None, "other slots");
        assert_eq!(by.ready(note, 1, 11, 0), None, "the list's epoch moved");
        // A second reader of the same table at the same epoch.
        by.note(note, 1, 500, 10, 1, true, 0);
        assert_eq!(by.ready(note, 1, 10, 1), Some((500, true, 0)));
        // Another table of the same views brought up to date by a reader
        // already noted: the first stays.
        by.note(note, 1, 900, 10, 0, false, 0);
        assert_eq!(by.ready(note, 1, 10, 0), Some((500, false, 0b10)));
        // By a reader not noted yet: that table, and only that reader.
        by.note(note, 1, 900, 10, 2, false, 1);
        assert_eq!(by.ready(note, 1, 10, 2), Some((900, false, 1)));
        assert_eq!(by.ready(note, 1, 10, 0), None);
        // At a later epoch: the readers start again.
        by.note(note, 1, 700, 12, 0, false, 0);
        assert_eq!(by.ready(note, 1, 12, 0), Some((700, false, 0)));
        assert_eq!(by.ready(note, 1, 12, 2), None);
        by.clear();
        assert_eq!(by.ready(note, 1, 12, 0), None);
    }
}
