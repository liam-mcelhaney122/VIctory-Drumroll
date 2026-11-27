//! What a list's epoch change throws away, narrowed to what it concerns
//! (`VICTORY_MOVED_ONLY=1`; off by default; with `VICTORY_AB` on and off
//! while the title runs). Notes: `re_notes/readiness.md`.
//!
//! A list's epoch ([`crate::host::HostList::epoch`]) moves at every change
//! that bringing a draw's views up to date depends on, and a texture view a
//! list made readable (`crate::listcost::Known`) and a table of the title's
//! own slots it went through (`draw::OwnTables`) were ready only at the same
//! epoch. The epoch moves at:
//!
//! 1. a title texture's first use in the list (`HostList::transition`, its
//!    host copy not yet in the list's states): no view the list made
//!    readable before depends on it, since making a texture view readable
//!    puts its textures in the list's states (`ensure_state`);
//! 2. a change of a texture's state in the list (`HostList::transition`):
//!    concerns the views of that texture (by its host copy) and of textures
//!    read through it (a cast's source);
//! 3. a change of what the list does with a depth texture's colour twin
//!    (`HostList::twin_use`, `twins_written`): concerns that depth texture;
//! 4. a texture of ours moved (`HostList::settle`: twins, copies back):
//!    taken as concerning every texture;
//! 5. a write of title memory (`defer_copy`, `defer`, a placed copy):
//!    concerns buffer views only, which go by `HostList::writes` already; a
//!    texture view's upload is done once a list (`HostList::first_use`,
//!    which a title write does not forget);
//! 6. the list's reset (`HostList::release`): everything ([`Moves`] and the
//!    list's life start again).
//!
//! So the list keeps, beside the epoch, the stamp of the last move of each
//! texture (2, 3), of all textures (4) and of its life (6), and a texture view
//! keeps its readiness while none of its own textures moved; a table while
//! none of its views' textures moved and the list wrote no title memory.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether lists keep their moves ([`Moves`]): the switch is set, or named
/// in `VICTORY_AB` (then in both phases, so that a phase that turns it on
/// finds the moves of the list complete).
pub(crate) fn wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        crate::switch::on("VICTORY_MOVED_ONLY")
            || std::env::var("VICTORY_AB").is_ok_and(|ab| ab.split([',', '+']).any(|s| s.trim() == "VICTORY_MOVED_ONLY"))
    })
}

/// Whether readiness is kept across epochs that do not concern it.
pub(crate) fn used() -> bool {
    wanted() && crate::opted!("VICTORY_MOVED_ONLY")
}

/// Whether at every view or table kept by [`used`] where the epoch alone
/// would not keep it, the old work is done all the same and checked to change
/// nothing (`VICTORY_MOVED_CENSUS=1`; diagnostics).
pub(crate) fn census() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| cfg!(feature = "diagnostics") && crate::switch::on("VICTORY_MOVED_CENSUS"))
}

/// The host textures (by host copy, as the list's states key them) that
/// making one view readable depends on; `bound`: not known, the view goes by
/// the epoch as before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct Deps {
    keys: [usize; 2],
    bound: bool,
}

impl Deps {
    /// Nothing of a texture (a buffer view, a constant buffer's, a sampler's).
    pub(crate) const NONE: Deps = Deps { keys: [0; 2], bound: false };
    /// By the epoch alone.
    pub(crate) const BOUND: Deps = Deps { keys: [0; 2], bound: true };

    /// Of texture `key` (0: no host copy, so by the epoch).
    pub(crate) fn of(key: usize) -> Deps {
        if key == 0 { Deps::BOUND } else { Deps { keys: [key, 0], bound: false } }
    }

    /// And of texture `key` too (0: nothing).
    pub(crate) fn with(self, key: usize) -> Deps {
        if key == 0 || self.bound || self.keys.contains(&key) {
            return self;
        }
        match self.keys.iter().position(|k| *k == 0) {
            Some(free) => {
                let mut keys = self.keys;
                keys[free] = key;
                Deps { keys, bound: false }
            }
            None => Deps::BOUND,
        }
    }

    pub(crate) fn bound(&self) -> bool {
        self.bound
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        self.keys.iter().copied().filter(|k| *k != 0)
    }

    /// Its keys, 0 where there is none (which never moves).
    pub(crate) fn slice(&self) -> [usize; 2] {
        self.keys
    }
}

/// The most textures a table's readiness is kept by; more, and it goes by the
/// epoch.
pub(crate) const TABLE_TEXTURES: usize = 8;

/// The textures of the views of a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct TableDeps {
    keys: [usize; TABLE_TEXTURES],
    n: u8,
    bound: bool,
}

impl TableDeps {
    pub(crate) const BOUND: TableDeps = TableDeps { keys: [0; TABLE_TEXTURES], n: 0, bound: true };

    /// The textures of one more view.
    pub(crate) fn add(&mut self, deps: Deps) {
        if self.bound {
            return;
        }
        if deps.bound {
            *self = TableDeps::BOUND;
            return;
        }
        for key in deps.keys() {
            if self.keys[..usize::from(self.n)].contains(&key) {
                continue;
            }
            if usize::from(self.n) == TABLE_TEXTURES {
                *self = TableDeps::BOUND;
                return;
            }
            self.keys[usize::from(self.n)] = key;
            self.n += 1;
        }
    }

    /// Both tables' textures.
    pub(crate) fn join(&mut self, other: &TableDeps) {
        if other.bound {
            *self = TableDeps::BOUND;
            return;
        }
        for &key in other.keys() {
            self.add(Deps::of(key));
        }
    }

    pub(crate) fn bound(&self) -> bool {
        self.bound
    }

    pub(crate) fn keys(&self) -> &[usize] {
        &self.keys[..usize::from(self.n)]
    }
}

/// A list's moves since its life began: the stamp (a number of the list's
/// epoch counter) of each texture's last move, and of the last move of all.
#[derive(Default)]
pub(crate) struct Moves {
    last: std::collections::HashMap<usize, u64, std::hash::BuildHasherDefault<crate::host::AddressHash>>,
    all: u64,
}

impl Moves {
    /// Texture `key` moved at `stamp`.
    pub(crate) fn moved(&mut self, key: usize, stamp: u64) {
        self.last.insert(key, stamp);
    }

    /// Every texture moved at `stamp`.
    pub(crate) fn all_moved(&mut self, stamp: u64) {
        self.all = stamp;
    }

    pub(crate) fn clear(&mut self) {
        self.last.clear();
        self.all = 0;
    }

    /// Whether none of `keys` moved after `at`.
    pub(crate) fn unmoved(&self, at: u64, keys: &[usize]) -> bool {
        self.all <= at && keys.iter().all(|k| self.last.get(k).is_none_or(|s| *s <= at))
    }
}

/// Counted, per frame: `Kept*` by the moves where the epoch would not have;
/// `Census*` what the census found.
#[derive(Clone, Copy)]
pub(crate) enum Count {
    /// Texture views of `Known` kept.
    ViewsKept,
    /// Own tables kept.
    TablesKept,
    /// Own tables asked again with the reader's note at another epoch, not kept.
    TablesMoved,
    /// Census: views, tables checked; of them, where the old work changed something.
    CensusViews,
    CensusViewsChanged,
    CensusTables,
    CensusTablesChanged,
    /// Moves of the lists: of one texture; of all; epoch moves of nothing a
    /// texture view depends on (first uses, title writes).
    MovedOne,
    MovedAll,
    MovedNone,
    /// Slots of own tables made together (`VICTORY_OWN_SLOTS_BATCH`).
    SlotsBatched,
}

const COUNTS: usize = 11;
static COUNTED: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

thread_local! {
    static COUNTING: std::cell::Cell<([u64; COUNTS], u32)> = const { std::cell::Cell::new(([0; COUNTS], 0)) };
}

pub(crate) fn count(what: Count, n: u64) {
    COUNTING.with(|c| {
        let (mut counts, mut times) = c.get();
        counts[what as usize] += n;
        times += 1;
        if times >= 1024 {
            for (total, n) in COUNTED.iter().zip(counts) {
                total.fetch_add(n, Relaxed);
            }
            (counts, times) = ([0; COUNTS], 0);
        }
        c.set((counts, times));
    });
}

/// With the frame line: what was kept per frame over `frames`.
pub(crate) fn line(frames: f64) {
    if !wanted() && !crate::switch::on("VICTORY_OWN_SLOTS_BATCH") && !std::env::var("VICTORY_AB").is_ok_and(|ab| ab.contains("VICTORY_OWN_SLOTS_BATCH")) {
        return;
    }
    let n = COUNTED.each_ref().map(|t| t.swap(0, Relaxed) as f64 / frames);
    tracing::info!(
        "readiness kept by moves per frame (VICTORY_MOVED_ONLY now {}): texture views kept {:.0}; own tables kept {:.0}, \
         asked again at another epoch and not kept {:.0}; census: views {:.0} changed {:.1}, tables {:.0} changed {:.1}; \
         list moves: one texture {:.0}, all {:.0}, none that a texture view depends on {:.0}; own slots made together {:.0}",
        if used() { "on" } else { "off" },
        n[Count::ViewsKept as usize],
        n[Count::TablesKept as usize],
        n[Count::TablesMoved as usize],
        n[Count::CensusViews as usize],
        n[Count::CensusViewsChanged as usize],
        n[Count::CensusTables as usize],
        n[Count::CensusTablesChanged as usize],
        n[Count::MovedOne as usize],
        n[Count::MovedAll as usize],
        n[Count::MovedNone as usize],
        n[Count::SlotsBatched as usize],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_depends_on_its_textures() {
        assert!(Deps::of(0).bound());
        let d = Deps::of(5).with(7).with(5);
        assert_eq!(d.keys().collect::<Vec<_>>(), [5, 7]);
        assert!(d.with(9).bound());
        assert_eq!(Deps::NONE.keys().count(), 0);
        assert!(!Deps::NONE.bound());
    }

    #[test]
    fn a_table_depends_on_its_views_textures() {
        let mut t = TableDeps::default();
        t.add(Deps::NONE);
        t.add(Deps::of(3));
        t.add(Deps::of(3).with(4));
        assert_eq!(t.keys(), [3, 4]);
        let mut u = t;
        u.add(Deps::BOUND);
        assert!(u.bound());
        // More than it holds: by the epoch.
        let mut many = TableDeps::default();
        for k in 1..=TABLE_TEXTURES {
            many.add(Deps::of(k));
        }
        assert!(!many.bound());
        many.add(Deps::of(100));
        assert!(many.bound());
        let mut j = TableDeps::default();
        j.join(&t);
        assert_eq!(j.keys(), [3, 4]);
        j.join(&TableDeps::BOUND);
        assert!(j.bound());
    }

    #[test]
    fn only_the_textures_that_moved_are_concerned() {
        let mut m = Moves::default();
        m.moved(10, 5);
        assert!(m.unmoved(5, &[10]));
        assert!(!m.unmoved(4, &[10]));
        assert!(m.unmoved(4, &[11]));
        assert!(m.unmoved(1, &[]));
        m.all_moved(8);
        assert!(!m.unmoved(7, &[11]));
        assert!(m.unmoved(8, &[10, 11]));
        m.clear();
        assert!(m.unmoved(0, &[10]));
    }
}
