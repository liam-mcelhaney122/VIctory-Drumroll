//! A census of the descriptor tables draws have made afresh
//! (`VICTORY_TABLE_CENSUS=1`, off by default): what of such a table really
//! differs from the last one, which is what says how they can be found instead
//! of made (`crate::draw::State::tables`).
//!
//! A table holding a constant buffer is made afresh for its draw, in dynamic
//! slots of the host heap, by its address and the records it holds. The
//! census says, per frame: how many of those tables there are and how many
//! lists made them; how many are another list's table again (same address, same
//! records); how many are an address written again with other records in the
//! same frame, and of those how many while the list that read the old records
//! had not run yet; how many distinct sets of views they hold once their
//! constant buffers are left out; how many distinct constant buffers; and how
//! many frames lie between two different tables at one address.
//!
//! One lock for all of it: a census run is not a timing run.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether the census is taken.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_TABLE_CENSUS"))
}

/// Nanoseconds in [`crate::draw::State::tables`], and of them in the making of
/// tables afresh; tables of the title's own slots (no constant buffer) asked.
static NS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

pub(crate) fn took(all: u64, making: u64, plain: u64) {
    NS[0].fetch_add(all, Relaxed);
    NS[1].fetch_add(making, Relaxed);
    NS[2].fetch_add(plain, Relaxed);
}

#[derive(Default)]
struct Census {
    frame: u64,
    frames: u64,
    /// This frame: the tables made, by address: records' hash, the list.
    here: HashMap<u64, (u64, u64)>,
    lists: HashSet<u64>,
    views: HashSet<u64>,
    views_by_list: HashSet<(u64, u64)>,
    constants: HashSet<(u64, u32)>,
    view_words: HashSet<[u32; 3]>,
    /// Since the last line.
    sums: Sums,
    /// The last table made at an address: frame, records' hash, list.
    last: HashMap<u64, (u64, u64, u64)>,
    /// Lists that made tables and have not given their slots back.
    live: HashSet<u64>,
    /// The frame a set of views (a table's records without its constant
    /// buffers) was last made a table of.
    views_last: HashMap<u64, u64>,
}

#[derive(Default)]
struct Sums {
    made: u64,
    again: u64,
    lists: u64,
    another_lists: u64,
    rewritten: u64,
    rewritten_live: u64,
    views: u64,
    views_by_list: u64,
    constants: u64,
    constant_slots: u64,
    constant_bytes: u64,
    aligned: u64,
    per_table: [u64; 4],
    sizes: [u64; 6],
    past_host: u64,
    /// Tables whose own slots all show their records; those where only
    /// buffer views do not; the slots that do not, by kind.
    shown: u64,
    shown_but_buffers: u64,
    unshown: [u64; 3],
    view_makes: u64,
    view_words: u64,
    /// A table at an address that held another one: frames since (0 to 4 and more).
    other_after: [u64; 5],
    other_after_live: u64,
    /// The same table again: frames since (1 to 4 and more; index 0 unused).
    same_after: [u64; 5],
    /// A table whose set of views a table was made of before: in the same
    /// frame, 1, 2, 3, 4 and more frames before; index 5: never (in the 64
    /// frames kept).
    views_after: [u64; 6],
}

static CENSUS: Mutex<Option<Census>> = Mutex::new(None);

impl Census {
    fn turn(&mut self, frame: u64) {
        if frame == self.frame {
            return;
        }
        self.sums.lists += self.lists.len() as u64;
        self.sums.views += self.views.len() as u64;
        self.sums.views_by_list += self.views_by_list.len() as u64;
        self.sums.constants += self.constants.len() as u64;
        self.sums.view_words += self.view_words.len() as u64;
        self.here.clear();
        self.lists.clear();
        self.views.clear();
        self.views_by_list.clear();
        self.constants.clear();
        self.view_words.clear();
        self.frames += 1;
        self.frame = frame;
        // (Addresses not used for a while: the title's tables move on.)
        if self.last.len() > 1 << 18 {
            self.last.retain(|_, l| l.0 + 8 >= frame);
        }
        if self.views_last.len() > 1 << 18 {
            self.views_last.retain(|_, before| *before + 64 >= frame);
        }
    }
}

/// Of tables read in place (`VICTORY_TABLES_IN_PLACE`): slots found showing
/// their record already; of those, buffer views and texture views that show
/// another host copy than a making now would find.
static SHOWN: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// A slot of a table read in place was found showing its record;
/// `elsewhere`: it shows another host copy than a making now would find, of a
/// buffer (true) or a texture.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn found_shown(elsewhere: Option<bool>) {
    SHOWN[0].fetch_add(1, Relaxed);
    if let Some(buffer) = elsewhere {
        SHOWN[if buffer { 1 } else { 2 }].fetch_add(1, Relaxed);
    }
}

/// What a table made afresh holds, for [`made`].
pub(crate) struct Table {
    pub(crate) list: u64,
    pub(crate) address: u64,
    pub(crate) slots: u32,
    /// Of all its records.
    pub(crate) hash: u64,
    /// Of its records that are no constant buffer's, and their places.
    pub(crate) views: u64,
    /// Its constant buffers: address, size.
    pub(crate) constants: Vec<(u64, u32)>,
    /// It lies in slots the host heap has.
    pub(crate) in_host: bool,
    /// Of its slots that hold no constant buffer, those whose own host slot
    /// (the title's, not the dynamic one) does not show the slot's record
    /// now: texture views, buffer views, others (no view where one was).
    pub(crate) unshown: [u32; 3],
}

/// A table was made afresh.
pub(crate) fn made(t: Table) {
    let frame = crate::frame::current();
    let mut census = CENSUS.lock().unwrap_or_else(|e| e.into_inner());
    census.get_or_insert_with(Census::default).made(frame, t);
}

impl Census {
    fn made(&mut self, frame: u64, t: Table) {
        let c = self;
        c.turn(frame);
        c.sums.made += 1;
        c.lists.insert(t.list);
        c.live.insert(t.list);
        match c.here.get(&t.address) {
            Some(&(hash, list)) if hash == t.hash => c.sums.another_lists += u64::from(list != t.list),
            Some(&(_, list)) => {
                c.sums.rewritten += 1;
                c.sums.rewritten_live += u64::from(list != t.list && c.live.contains(&list));
            }
            None => {}
        }
        c.here.insert(t.address, (t.hash, t.list));
        if let Some(&(before, hash, list)) = c.last.get(&t.address) {
            let after = (frame.saturating_sub(before)).min(4) as usize;
            if hash != t.hash {
                c.sums.other_after[after] += 1;
                c.sums.other_after_live += u64::from(list != t.list && c.live.contains(&list));
            } else if after > 0 {
                c.sums.same_after[after] += 1;
            }
        }
        c.last.insert(t.address, (frame, t.hash, t.list));
        c.views.insert(t.views);
        c.views_by_list.insert((t.list, t.views));
        let seen = match c.views_last.insert(t.views, frame) {
            Some(before) if before + 64 >= frame => frame.saturating_sub(before).min(4) as usize,
            _ => 5,
        };
        c.sums.views_after[seen] += 1;
        c.sums.per_table[t.constants.len().min(3)] += 1;
        for &(address, size) in &t.constants {
            c.constants.insert((address, size));
            c.sums.constant_slots += 1;
            c.sums.constant_bytes += u64::from(size);
            c.sums.aligned += u64::from(address.is_multiple_of(256));
        }
        let size = match t.slots {
            0..=1 => 0,
            2..=4 => 1,
            5..=8 => 2,
            9..=16 => 3,
            17..=64 => 4,
            _ => 5,
        };
        c.sums.sizes[size] += 1;
        c.sums.past_host += u64::from(!t.in_host);
        if t.in_host {
            c.sums.shown += u64::from(t.unshown == [0; 3]);
            c.sums.shown_but_buffers += u64::from(t.unshown[1] > 0 && t.unshown[0] + t.unshown[2] == 0);
            for (sum, n) in c.sums.unshown.iter_mut().zip(t.unshown) {
                *sum += u64::from(n);
            }
        }
    }
}

/// A table made afresh was the list's own again.
pub(crate) fn again() {
    let mut census = CENSUS.lock().unwrap_or_else(|e| e.into_inner());
    census.get_or_insert_with(Census::default).sums.again += 1;
}

/// A list made a view for its tables (`HostHeap::make_listed`).
pub(crate) fn view_made(words: [u32; 3]) {
    let frame = crate::frame::current();
    let mut census = CENSUS.lock().unwrap_or_else(|e| e.into_inner());
    let c = census.get_or_insert_with(Census::default);
    c.turn(frame);
    c.sums.view_makes += 1;
    c.view_words.insert(words);
}

/// A list gave its tables' slots back: it has run, or never will.
pub(crate) fn list_done(list: u64) {
    if list == 0 {
        return;
    }
    let mut census = CENSUS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = census.as_mut() {
        c.live.remove(&list);
    }
}

/// With the frame line.
pub(crate) fn line() {
    if !on() {
        return;
    }
    let (sums, frames, live) = {
        let mut census = CENSUS.lock().unwrap_or_else(|e| e.into_inner());
        let Some(c) = census.as_mut() else { return };
        (std::mem::take(&mut c.sums), std::mem::replace(&mut c.frames, 0), c.live.len())
    };
    let [all, making, plain] = NS.each_ref().map(|n| n.swap(0, Relaxed));
    let shown = SHOWN.each_ref().map(|n| n.swap(0, Relaxed));
    if frames == 0 {
        return;
    }
    if shown[0] > 0 {
        tracing::info!(
            "table census per frame, tables read in place: {:.0} slots found showing their record already; of them {:.1} buffer views \
             and {:.1} texture views show another host copy than a making now would find",
            shown[0] as f64 / frames as f64,
            shown[1] as f64 / frames as f64,
            shown[2] as f64 / frames as f64,
        );
    }
    let f = frames as f64;
    let per = |n: u64| n as f64 / f;
    tracing::info!(
        "table census per frame ({frames} frames): {:.0} tables made afresh in {:.0} lists, {:.0} the list's own again; \
         {:.0} another list's table again (same address and records), {:.0} at an address that held other records this frame \
         ({:.0} of them while the list that read those had not run); without their constant buffers {:.0} distinct sets of views \
         ({:.0} counted per list); {:.0} constant buffer slots, {:.0} distinct, {:.1} KB, {:.0} on 256 bytes; tables holding 0/1/2/3+ \
         constant buffers {:.0}/{:.0}/{:.0}/{:.0}; of 1/2-4/5-8/9-16/17-64/65+ slots {:.0}/{:.0}/{:.0}/{:.0}/{:.0}/{:.0}; {:.0} past the host heap's slots",
        per(sums.made),
        per(sums.lists),
        per(sums.again),
        per(sums.another_lists),
        per(sums.rewritten),
        per(sums.rewritten_live),
        per(sums.views),
        per(sums.views_by_list),
        per(sums.constant_slots),
        per(sums.constants),
        per(sums.constant_bytes) / 1024.0,
        per(sums.aligned),
        per(sums.per_table[0]),
        per(sums.per_table[1]),
        per(sums.per_table[2]),
        per(sums.per_table[3]),
        per(sums.sizes[0]),
        per(sums.sizes[1]),
        per(sums.sizes[2]),
        per(sums.sizes[3]),
        per(sums.sizes[4]),
        per(sums.sizes[5]),
        per(sums.past_host),
    );
    tracing::info!(
        "table census per frame, addresses over frames: a table where another was 0/1/2/3/4+ frames before {:.0}/{:.0}/{:.0}/{:.0}/{:.0} \
         ({:.1} while the list that read the other had not run; {live} lists hold tables now); the same table again 1/2/3/4+ frames later \
         {:.0}/{:.0}/{:.0}/{:.0}; views made for lists {:.0}, {:.0} distinct; in State::tables {:.2} ms (all threads), {:.2} ms of it making tables \
         afresh; {:.0} tables of the title's own slots asked; of the tables made afresh {:.0} whose own slots all show their records          already and {:.0} more but for buffer views; own slots that do not show their record: {:.0} texture views, {:.0} buffer or unordered views, {:.0} others",
        per(sums.other_after[0]),
        per(sums.other_after[1]),
        per(sums.other_after[2]),
        per(sums.other_after[3]),
        per(sums.other_after[4]),
        per(sums.other_after_live),
        per(sums.same_after[1]),
        per(sums.same_after[2]),
        per(sums.same_after[3]),
        per(sums.same_after[4]),
        per(sums.view_makes),
        per(sums.view_words),
        per(all) / 1e6,
        per(making) / 1e6,
        per(plain),
        per(sums.shown),
        per(sums.shown_but_buffers),
        per(sums.unshown[0]),
        per(sums.unshown[1]),
        per(sums.unshown[2]),
    );
    tracing::info!(
        "table census per frame, sets of views over frames: of the tables made afresh, a table of the same views (constant buffers left          out) was made earlier in the same frame {:.0}, 1/2/3/4+ frames before {:.0}/{:.0}/{:.0}/{:.0}, never in the last 64 frames {:.0}",
        per(sums.views_after[0]),
        per(sums.views_after[1]),
        per(sums.views_after[2]),
        per(sums.views_after[3]),
        per(sums.views_after[4]),
        per(sums.views_after[5]),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(list: u64, address: u64, hash: u64) -> Table {
        Table { list, address, slots: 8, hash, views: hash >> 1, constants: vec![(0x1000, 64)], in_host: true, unshown: [0, 2, 0] }
    }

    #[test]
    fn a_table_written_again_while_its_reader_has_not_run_is_told() {
        let mut c = Census::default();
        c.made(5, table(1, 0x100, 7));
        // Another list's table again.
        c.made(5, table(2, 0x100, 7));
        // Other records there, list 2 still to run.
        c.made(5, table(3, 0x100, 9));
        c.live.remove(&3);
        // And when it has run.
        c.made(5, table(4, 0x100, 11));
        let s = &c.sums;
        assert_eq!((s.made, s.another_lists, s.rewritten, s.rewritten_live), (4, 1, 2, 1));
        assert_eq!(s.constant_slots, 4);
        assert_eq!((s.shown, s.shown_but_buffers, s.unshown), (0, 4, [0, 8, 0]));
        // Two frames on, other records again; then the same once more a frame later.
        c.made(7, table(5, 0x100, 13));
        c.made(8, table(6, 0x100, 13));
        assert_eq!((c.sums.other_after[2], c.sums.same_after[1]), (1, 1));
        // (The frame turned: what the frames before held is summed up.)
        assert_eq!(c.frames, 3);
    }
}
