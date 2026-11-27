//! Constants as addresses (`VICTORY_ROOT_CONSTANTS=1` or `2`; off by default): the constant
//! buffers of the title's descriptor tables bound as root views, and what that lets a table be.
//!
//! What the title does (game_scarlett_master.exe 1.0.2.1, read in `re_notes/rootcb.md`): before
//! a draw whose bindings changed it takes a new table from its frame allocator and writes every
//! record of it; a constant buffer is a record that names an address in its ring of constants,
//! new for nearly every draw, where the other records name the same views draw after draw. What
//! the layer did: a table that holds a constant buffer was made afresh for every draw, all its
//! views copied again, because translated shaders read the constant buffer out of the view heap
//! at the table's base, and the view must be of a copy on 256 bytes that is the list's own.
//!
//! What is done here: the translator reads such a constant buffer through a register of its own
//! (`victory_shader::emit::table_constants_root`), the host's root signature has a root view for
//! each ([`root_split`]), and a draw binds the address of the copy there
//! (`HostList::root_constants`, `State::table_constant` in `crate::draw`). The copy is made as
//! before, when the list is submitted, once for each buffer a list reads however many draws
//! read it. So a table is its views ([`tables_on`]): one that lies in the host's own slots of the
//! title's heap is read where the title has it, and one that does not is made once for the list
//! by what its views are, wherever the title wrote it.
//!
//! Where the bytes live. Form 1 binds a root constant buffer, whose address must lie on 256
//! bytes: always a copy. Form 2 reads raw bytes through a root view of a buffer, which may start
//! on any 4 bytes: the address may then be the title's bytes wherever the card already has them
//! ([`placed`]: nothing tells of such a place yet; the work on the title's allocator blocks will).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether the translation is the one with tables' constant buffers as root views.
pub(crate) fn on() -> bool {
    victory_shader::emit::table_constants_root()
}

/// Whether a table whose constant buffers are all root views is taken for its views alone
/// (`VICTORY_ROOT_TABLES`, on with the translation; `0`: every table as before, its constant
/// buffers' slots made too though no shader reads them). With `VICTORY_AB` on and off while the
/// title runs: the control for a run with the new translation.
pub(crate) fn tables_on() -> bool {
    on() && crate::toggled!("VICTORY_ROOT_TABLES")
}

/// Whether, while tables are taken for their views alone, one that lies in the host's own slots
/// of the title's heap is made for the list by what its views are as well, like those past them
/// (`VICTORY_ROOT_FRESH=1`; off by default: it is read where the title has it, each slot made
/// when the title has written it). With `VICTORY_AB` on and off while the title runs.
///
/// Which is cheaper is for a run to say: the title writes a new table for every draw whose
/// bindings changed, so its own slots are made anew each time, a view each, where a table made by
/// its views is a copy of views the list has, and none at all if the list made the same before.
pub(crate) fn fresh_on() -> bool {
    crate::opted!("VICTORY_ROOT_FRESH")
}

/// Whether a root constant's copy is made when the draw is recorded, by the thread that records
/// the list, instead of by a step of the submitting thread (`VICTORY_ROOT_EARLY=1`; off by
/// default). With `VICTORY_AB` on and off while the title runs.
///
/// What it leans on, read in the title by the allocator's work (`re_notes/alloc.md` 1.3, 1.4): a
/// draw's constants are copied into a block of the title's frame allocator before the view that
/// names them is written, a block is written only by the context that holds it, and it is not
/// taken again before the card has passed the fence of the submission that carried the lists
/// recorded from it. So the bytes are final when the draw is recorded and the same when the list
/// is submitted. **Not checked here for a constant buffer that lies elsewhere** (one the title
/// keeps and rewrites in place would be read as it is at the recording, where the step read it as
/// it is at the submission): what share of them the allocator's blocks hold is that work's census.
pub(crate) fn early_on() -> bool {
    crate::opted!("VICTORY_ROOT_EARLY")
}

/// What is counted since the last frame line.
#[derive(Clone, Copy)]
pub(crate) enum Count {
    /// Root views of tables' constant buffers bound by draws.
    Bound,
    /// Of them, a copy the list had made already.
    Again,
    /// Of them, with no constant buffer in the table there: zeros.
    Missing,
    /// Of them, read further than the title's view says the buffer is long: zeros past it.
    Short,
    /// Of them, bound through a table of views (no room in the root signature).
    Rest,
    /// Of them, bound where the card has the title's bytes ([`placed`]): no copy.
    Placed,
    /// Tables made for their views alone that the list had made for another table of the title's
    /// with the same views.
    Elsewhere,
    /// Bytes of the copies made.
    Bytes,
    /// Copies made when the draw was recorded ([`early_on`]): no step of the submitting thread.
    Early,
}

const COUNTS: usize = 9;
static COUNTED: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

thread_local! {
    static COUNTING: std::cell::Cell<[u64; COUNTS]> = const { std::cell::Cell::new([0; COUNTS]) };
}

pub(crate) fn count(what: Count) {
    add(what, 1);
}

/// Adds to a count: kept on the thread, handed over every 1,024 root views bound.
pub(crate) fn add(what: Count, n: u64) {
    COUNTING.with(|c| {
        let mut counts = c.get();
        counts[what as usize] += n;
        if counts[Count::Bound as usize] >= 1024 {
            for (total, n) in COUNTED.iter().zip(counts) {
                total.fetch_add(n, Relaxed);
            }
            counts = [0; COUNTS];
        }
        c.set(counts);
    });
}

/// With the frame line: what constants as root views did per frame over `frames`.
pub(crate) fn line(frames: f64) {
    if !on() {
        return;
    }
    let c = COUNTED.each_ref().map(|t| t.swap(0, Relaxed) as f64 / frames);
    let at = |what: Count| c[what as usize];
    tracing::info!(
        "constants as root views per frame (VICTORY_ROOT_CONSTANTS={}, VICTORY_ROOT_TABLES now {}): {:.0} bound by draws, {:.0} of them \
         a copy the list had already ({:.0} copies made, {:.1} KB, {:.0} of them at the recording: VICTORY_ROOT_EARLY now {}), {:.1} with \
         no constant buffer there (zeros), {:.1} read past the buffer's size, {:.1} through a table of views, {:.0} where the card \
         has the bytes; {:.0} tables found by their views at another place of the title's",
        victory_shader::emit::table_constants_form(),
        if tables_on() { "on" } else { "off" },
        at(Count::Bound),
        at(Count::Again),
        (at(Count::Bound) - at(Count::Again) - at(Count::Placed)).max(0.0),
        at(Count::Bytes) / 1024.0,
        at(Count::Early),
        if early_on() { "on" } else { "off" },
        at(Count::Missing),
        at(Count::Short),
        at(Count::Rest),
        at(Count::Placed),
        at(Count::Elsewhere),
    );
}

/// How many of each stage's constant buffers of tables become root views, two dwords each, when
/// `room` dwords of the host's root signature are left. `needs`, by stage: how many could be
/// (those read only at offsets the code names), and whether the stage has a table of views
/// anyway (for those read at offsets the program computes), which is a dword. All of them where
/// they fit; else each stage that has some gets such a table for those that do not, and stages in
/// their order take root views while there is room, a stage whose buffers all fit giving the
/// dword of a table it would not need back. `None`: not even the tables fit.
pub(crate) fn root_split(room: u32, needs: &[(u32, bool)]) -> Option<Vec<u32>> {
    let fixed = needs.iter().filter(|n| n.1).count() as u32;
    let room = room.checked_sub(fixed)?;
    let total: u32 = needs.iter().map(|n| n.0).sum();
    if total.checked_mul(2).is_some_and(|dwords| dwords <= room) {
        return Some(needs.iter().map(|n| n.0).collect());
    }
    let tables = needs.iter().filter(|n| n.0 > 0 && !n.1).count() as u32;
    let mut left = room.checked_sub(tables)?;
    let mut out = vec![0; needs.len()];
    for (take, &(n, table)) in out.iter_mut().zip(needs) {
        if n == 0 {
            continue;
        }
        let back = u32::from(!table);
        if 2 * n <= left + back {
            *take = n;
            left = left + back - 2 * n;
        } else {
            // (Without a table of its own anyway, one at least stays in the table made for it.)
            *take = (left / 2).min(if table { n } else { n - 1 });
            left -= 2 * *take;
        }
    }
    Some(out)
}

/// A range of title memory whose bytes the card has, somewhere that a root view of a buffer may
/// point at: told by whoever uploads it ([`tell`]).
#[derive(Clone)]
struct Place {
    from: u64,
    to: u64,
    /// The host address of the byte at `from`.
    gpu: u64,
    /// What keeps the memory at `gpu` alive: a list that binds an address in it holds it.
    buffer: windows::Win32::Graphics::Direct3D12::ID3D12Resource,
    /// The frame it was told in: gone when the frame after the next begins ([`placed`]), unless
    /// told again.
    frame: u64,
}

static PLACES: std::sync::RwLock<Vec<Place>> = std::sync::RwLock::new(Vec::new());
/// Whether any place was ever told (so that nothing is locked while none is).
static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The card has the bytes of title memory `[from, from + len)` as the title's lists of frame
/// `frame` are to read them, at `gpu` of `buffer`. For the work that uploads the title's
/// allocator blocks once a frame: a root view of a constant buffer in such a block then needs no
/// copy ([`placed`]). The caller answers for the bytes: they must be there before a list
/// recorded after this call runs, and stay until the lists of `frame` and of the frame after it
/// have run.
#[allow(dead_code)]
pub(crate) fn tell(from: u64, len: u64, buffer: &windows::Win32::Graphics::Direct3D12::ID3D12Resource, gpu: u64, frame: u64) {
    let mut places = PLACES.write().unwrap_or_else(|e| e.into_inner());
    places.retain(|p| p.frame + 1 >= frame && !(p.from < from + len && from < p.to));
    places.push(Place { from, to: from + len, gpu, buffer: buffer.clone(), frame });
    TOLD.store(true, Relaxed);
}

/// Where the card has the `need` bytes of title memory from `address` on, if a place told of
/// holds all of them and a root view may start there: `raw` (form 2) on 4 bytes, else on 256.
/// With the buffer a list must hold while it names the address.
pub(crate) fn placed(address: u64, need: u32, raw: bool, frame: u64) -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Resource, u64)> {
    if !TOLD.load(Relaxed) {
        return None;
    }
    let places = PLACES.read().unwrap_or_else(|e| e.into_inner());
    let p = places.iter().find(|p| p.frame + 1 >= frame && p.from <= address && address + u64::from(need) <= p.to)?;
    let gpu = p.gpu + (address - p.from);
    gpu.is_multiple_of(if raw { 4 } else { 256 }).then(|| (p.buffer.clone(), gpu))
}

#[cfg(test)]
mod tests {
    use super::root_split;

    /// Everything as root views while two dwords each fit; then a table a stage, root views in
    /// the stages' order, and never more dwords than there is room for.
    #[test]
    fn root_views_fit_the_room_or_go_into_a_table() {
        let plain = |room: u32, needs: &[u32]| root_split(room, &needs.iter().map(|&n| (n, false)).collect::<Vec<_>>());
        assert_eq!(plain(64, &[]), Some(vec![]));
        assert_eq!(plain(8, &[2, 2]), Some(vec![2, 2]));
        assert_eq!(plain(0, &[0, 0]), Some(vec![0, 0]));
        // One dword short of all four: the first stage's both, the second's one and a table.
        assert_eq!(plain(7, &[2, 2]), Some(vec![2, 1]));
        assert_eq!(plain(5, &[2, 2]), Some(vec![2, 0]));
        assert_eq!(plain(4, &[2, 2]), Some(vec![1, 0]));
        assert_eq!(plain(3, &[2, 2]), Some(vec![0, 0]));
        assert_eq!(plain(2, &[2, 2]), Some(vec![0, 0]));
        assert_eq!(plain(1, &[2, 2]), None);
        assert_eq!(plain(1, &[0, 3]), Some(vec![0, 0]));
        assert_eq!(plain(0, &[1]), None);
        // A stage with a table anyway: its dword first, and what does not fit goes there.
        assert_eq!(root_split(5, &[(2, true)]), Some(vec![2]));
        assert_eq!(root_split(4, &[(2, true)]), Some(vec![1]));
        assert_eq!(root_split(1, &[(2, true)]), Some(vec![0]));
        assert_eq!(root_split(0, &[(0, true)]), None);
        assert_eq!(root_split(1, &[(0, true), (0, false)]), Some(vec![0, 0]));
        for room in 0..40u32 {
            for a in 0..6u32 {
                for b in 0..6u32 {
                    for tables in 0..4u32 {
                        let needs = [(a, tables & 1 != 0), (b, tables & 2 != 0)];
                        let least = needs.iter().filter(|n| n.1 || n.0 > 0).count() as u32;
                        let Some(split) = root_split(room, &needs) else {
                            assert!(room < least, "{room} {needs:?}");
                            continue;
                        };
                        let used: u32 = split.iter().zip(needs).map(|(&r, n)| 2 * r + u32::from(n.1 || r < n.0)).sum();
                        assert!(used <= room, "{room} {needs:?}: {split:?}");
                        assert!(split[0] <= a && split[1] <= b);
                        if 2 * (a + b) + needs.iter().filter(|n| n.1).count() as u32 <= room {
                            assert_eq!(split, [a, b]);
                        }
                    }
                }
            }
        }
    }
}
